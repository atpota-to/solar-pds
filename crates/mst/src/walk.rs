//! Reading a stored tree: looking up one key, and walking all of it.

use crate::node::{Node, NodeError, key_layer};
use crate::store::BlockStore;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::Cid;

/// What can go wrong reading a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error<E> {
    /// The store failed.
    Store(E),
    /// The tree links to a node the store does not have.
    MissingNode(Cid),
    /// A node's bytes do not hash to the CID that names it.
    HashMismatch(Cid),
    /// A node's bytes are not a valid node.
    Node(Cid, NodeError),
    /// A node holds a key that belongs on a different layer, or sits on a
    /// layer other than the one directly below its parent.
    WrongLayer(Cid),
    /// A node with no keys in a place where that is not allowed: at the top
    /// of a tree that is not empty, at the bottom, or with nothing below it.
    EmptyNode(Cid),
    /// A key that is not after the key before it in the tree as a whole.
    KeyOrder(Cid),
    /// A key to insert that is empty or longer than
    /// [`MAX_KEY_LEN`](crate::MAX_KEY_LEN).
    InvalidKey,
    /// The change would leave a node with more than
    /// [`MAX_NODE_ENTRIES`](crate::MAX_NODE_ENTRIES) keys. Nothing could read
    /// such a node back, so it is never written. Only a repo whose keys were
    /// chosen to land on one layer can get here.
    NodeTooWide,
    /// The caller's visitor asked to stop.
    Stopped,
    /// An earlier operation on this [`Tree`](crate::Tree) failed part way, so
    /// it can no longer be trusted. Open a new one.
    Failed,
    /// The tree's own bookkeeping did not add up. This is a bug in this
    /// crate, or a stored tree whose shape breaks rules that reading one
    /// node at a time cannot catch. It is reported as an error so that a
    /// server never panics on it.
    Internal,
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Store(e) => write!(f, "block store: {e}"),
            Error::MissingNode(cid) => write!(f, "tree node {cid} is missing"),
            Error::HashMismatch(cid) => write!(f, "tree node {cid} does not match its hash"),
            Error::Node(cid, e) => write!(f, "tree node {cid}: {e}"),
            Error::WrongLayer(cid) => write!(f, "tree node {cid} is on the wrong layer"),
            Error::EmptyNode(cid) => write!(f, "tree node {cid} is empty where it may not be"),
            Error::KeyOrder(cid) => write!(f, "tree node {cid} has a key out of order"),
            Error::InvalidKey => f.write_str("key is empty or too long"),
            Error::NodeTooWide => f.write_str("the change would make a tree node too wide"),
            Error::Stopped => f.write_str("stopped by the caller"),
            Error::Failed => f.write_str("an earlier operation on this tree failed"),
            Error::Internal => f.write_str("tree bookkeeping is inconsistent"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> core::error::Error for Error<E> {}

/// Reads and decodes one node. `buf` is scratch space, reused between calls.
pub(crate) fn load<S: BlockStore>(
    store: &mut S,
    cid: &Cid,
    buf: &mut Vec<u8>,
    check_hash: bool,
) -> Result<Node, Error<S::Error>> {
    if !store.get(cid, buf).map_err(Error::Store)? {
        return Err(Error::MissingNode(*cid));
    }
    if check_hash && !cid.matches(buf) {
        return Err(Error::HashMismatch(*cid));
    }
    Node::decode(buf).map_err(|e| Error::Node(*cid, e))
}

/// Looks up one key in the tree rooted at `root`, reading only the nodes on
/// the way down to it.
///
/// This trusts the store: it does not re-hash what it reads.
pub fn get<S: BlockStore>(
    store: &mut S,
    root: &Cid,
    key: &[u8],
) -> Result<Option<Cid>, Error<S::Error>> {
    let mut buf = Vec::new();
    let mut next = Some(*root);
    // Each step goes down one layer, and there are at most 128 layers, so
    // this always ends. The bound makes that true for a malformed tree too.
    for _ in 0..=MAX_LAYERS {
        let Some(cid) = next else {
            return Ok(None);
        };
        let node = load(store, &cid, &mut buf, false)?;
        let at = node.entries.partition_point(|e| e.key.as_slice() < key);
        if let Some(entry) = node.entries.get(at)
            && entry.key == key
        {
            return Ok(Some(entry.value));
        }
        next = gap(&node, at);
    }
    Err(Error::WrongLayer(*root))
}

/// A SHA-256 hash has 256 bits and a layer uses two, so no key can sit above
/// layer 128.
const MAX_LAYERS: u32 = 128;

/// The subtree in the gap just before entry `at` of a stored node.
fn gap(node: &Node, at: usize) -> Option<Cid> {
    match at.checked_sub(1) {
        None => node.left,
        Some(i) => node.entries.get(i).and_then(|e| e.right),
    }
}

/// Which edge of a subtree to follow down.
#[derive(Clone, Copy)]
enum Edge {
    First,
    Last,
}

/// Collects the nodes that show what the tree holds at `key` and on either
/// side of it: the nodes on the way down to where the key is or would be,
/// and, if the key is present, the nodes on the way to the key just before it
/// and the key just after it.
///
/// A commit event has to carry these for every path it changes, taken from
/// the tree as it is after the change. They are what lets a reader undo the
/// change and arrive at the previous root. The rule matches what the
/// reference implementation sends and what the official commit fixtures
/// list.
///
/// CIDs are appended to `out` in the order they are read, skipping any
/// already there.
pub fn covering_proof<S: BlockStore>(
    store: &mut S,
    root: &Cid,
    key: &[u8],
    out: &mut Vec<Cid>,
) -> Result<(), Error<S::Error>> {
    let mut buf = Vec::new();
    let mut next = Some(*root);
    // One layer down per step, as in `get`.
    for _ in 0..=MAX_LAYERS {
        let Some(cid) = next else {
            return Ok(());
        };
        let node = load(store, &cid, &mut buf, false)?;
        if !out.contains(&cid) {
            out.push(cid);
        }
        let at = node.entries.partition_point(|e| e.key.as_slice() < key);
        if let Some(entry) = node.entries.get(at)
            && entry.key == key
        {
            // The key is here. Its neighbours are at the near edges of the
            // subtrees on either side of it.
            edge(store, gap(&node, at), Edge::Last, &mut buf, out)?;
            return edge(store, entry.right, Edge::First, &mut buf, out);
        }
        next = gap(&node, at);
    }
    Err(Error::WrongLayer(*root))
}

/// Follows one edge of a subtree to the bottom, collecting the nodes passed.
fn edge<S: BlockStore>(
    store: &mut S,
    start: Option<Cid>,
    side: Edge,
    buf: &mut Vec<u8>,
    out: &mut Vec<Cid>,
) -> Result<(), Error<S::Error>> {
    let mut next = start;
    for _ in 0..=MAX_LAYERS {
        let Some(cid) = next else {
            return Ok(());
        };
        let node = load(store, &cid, buf, false)?;
        if !out.contains(&cid) {
            out.push(cid);
        }
        next = match side {
            Edge::First => node.left,
            Edge::Last => gap(&node, node.entries.len()),
        };
    }
    Err(Error::Internal)
}

/// Something [`walk`] found.
#[derive(Debug)]
pub enum Visit<'a> {
    /// A tree node, before anything inside it.
    Node {
        /// Its CID.
        cid: &'a Cid,
        /// The layer it sits on. Leaves of the tree are layer 0.
        layer: u32,
        /// Its bytes as stored.
        bytes: &'a [u8],
        /// The same, decoded.
        node: &'a Node,
    },
    /// A key and the record it maps to. These arrive in key order.
    Leaf {
        /// The key.
        key: &'a [u8],
        /// The record's CID.
        value: &'a Cid,
    },
}

/// Options for [`walk`].
#[derive(Debug, Clone, Copy)]
pub struct WalkOptions {
    /// Re-hash every node and compare with the CID that names it. Turn this
    /// on for data that came from somewhere else.
    pub check_hashes: bool,
}

impl Default for WalkOptions {
    fn default() -> Self {
        WalkOptions { check_hashes: true }
    }
}

struct Walker<'a, S, F> {
    store: &'a mut S,
    visit: F,
    options: WalkOptions,
    last_key: Vec<u8>,
    any_key: bool,
}

/// Walks the whole tree rooted at `root` in key order, checking its structure
/// as it goes.
///
/// Every rule that makes a tree's shape depend only on its contents is
/// checked: each key is on the layer its hash says, each node sits exactly
/// one layer below its parent, keys rise strictly across the whole tree, and
/// there are no empty nodes except the root of an empty tree and the
/// in-between nodes that keep layers from being skipped.
///
/// Keys are treated as bytes. Whether each one is a valid repo path is for
/// the caller to check in `visit`, and an import has to.
///
/// `visit` is called for every node and every key. Return `false` from it to
/// stop early.
///
/// Memory use depends on the height of the tree, not its size: one decoded
/// node per layer on the way down.
pub fn walk<S, F>(
    store: &mut S,
    root: &Cid,
    options: WalkOptions,
    visit: F,
) -> Result<(), Error<S::Error>>
where
    S: BlockStore,
    F: FnMut(Visit<'_>) -> bool,
{
    let mut walker = Walker {
        store,
        visit,
        options,
        last_key: Vec::new(),
        any_key: false,
    };
    walker.node(root, None)
}

impl<S: BlockStore, F: FnMut(Visit<'_>) -> bool> Walker<'_, S, F> {
    /// `expected` is the layer this node must be on, or `None` for the root.
    // Recursion goes one layer down each time, and `expected` runs out at
    // layer zero, so the depth is bounded by the root's layer: at most 128.
    fn node(&mut self, cid: &Cid, expected: Option<u32>) -> Result<(), Error<S::Error>> {
        let mut buf = Vec::new();
        let node = load(self.store, cid, &mut buf, self.options.check_hashes)?;

        let layer = match (node.entries.first(), expected) {
            (Some(first), _) => {
                let layer = key_layer(&first.key);
                if expected.is_some_and(|want| want != layer) {
                    return Err(Error::WrongLayer(*cid));
                }
                layer
            }
            // No keys. Fine for a node in the middle that only passes
            // through to the layer below.
            (None, Some(want)) => want,
            // No keys at the top: only the empty tree looks like this.
            (None, None) => {
                if node.left.is_some() {
                    return Err(Error::EmptyNode(*cid));
                }
                0
            }
        };
        if node.is_empty() && expected.is_some() {
            return Err(Error::EmptyNode(*cid));
        }
        // Layer zero is the bottom: nothing can hang below it.
        let below = layer.checked_sub(1);
        let has_children = node.left.is_some() || node.entries.iter().any(|e| e.right.is_some());
        if below.is_none() && has_children {
            return Err(Error::WrongLayer(*cid));
        }

        if !(self.visit)(Visit::Node {
            cid,
            layer,
            bytes: &buf,
            node: &node,
        }) {
            return Err(Error::Stopped);
        }
        // The bytes are not needed while walking the subtrees.
        drop(buf);

        if let Some(left) = &node.left {
            self.node(left, below)?;
        }
        for entry in &node.entries {
            if key_layer(&entry.key) != layer {
                return Err(Error::WrongLayer(*cid));
            }
            if self.any_key && entry.key <= self.last_key {
                return Err(Error::KeyOrder(*cid));
            }
            self.last_key.clear();
            self.last_key.extend_from_slice(&entry.key);
            self.any_key = true;
            if !(self.visit)(Visit::Leaf {
                key: &entry.key,
                value: &entry.value,
            }) {
                return Err(Error::Stopped);
            }
            if let Some(right) = &entry.right {
                self.node(right, below)?;
            }
        }
        Ok(())
    }
}
