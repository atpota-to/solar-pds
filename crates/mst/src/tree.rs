//! Changing a tree: insert, replace and remove, loading only the nodes on the
//! way to each key.

use crate::node::{Entry, MAX_KEY_LEN, MAX_NODE_ENTRIES, Node, key_layer};
use crate::store::BlockStore;
use crate::walk::{Error, load};
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use solarpds_drisl::Cid;

/// A subtree: either still in the store, or read into memory.
#[derive(Debug)]
enum Child {
    Stored(Cid),
    Loaded(Box<MemNode>),
}

#[derive(Debug)]
struct MemEntry {
    key: Vec<u8>,
    value: Cid,
    right: Option<Child>,
}

#[derive(Debug)]
struct MemNode {
    layer: u32,
    left: Option<Child>,
    entries: Vec<MemEntry>,
    /// The CID this node is stored under, for as long as it is unchanged.
    /// `None` once it has been modified, or if it was never stored.
    cid: Option<Cid>,
}

impl MemNode {
    fn new(layer: u32) -> MemNode {
        MemNode {
            layer,
            left: None,
            entries: Vec::new(),
            cid: None,
        }
    }

    /// A node with no keys that only passes through to `child`. These keep
    /// the layers contiguous when a key sits two or more layers above the
    /// keys around it.
    fn passing_to(child: Child, layer: u32) -> MemNode {
        MemNode {
            left: Some(child),
            ..MemNode::new(layer)
        }
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.left.is_none()
    }

    /// The index of the first key not before `key`.
    fn position(&self, key: &[u8]) -> usize {
        self.entries.partition_point(|e| e.key.as_slice() < key)
    }

    /// The subtree in the gap just before entry `at`: the node's left subtree
    /// for the first entry, and otherwise the previous entry's right subtree.
    fn gap(&mut self, at: usize) -> Option<&mut Option<Child>> {
        match at.checked_sub(1) {
            None => Some(&mut self.left),
            Some(i) => self.entries.get_mut(i).map(|e| &mut e.right),
        }
    }
}

/// The store, plus what a change needs to keep track of.
struct Ctx<'a, S> {
    store: &'a mut S,
    buf: &'a mut Vec<u8>,
    dropped: &'a mut Vec<Cid>,
}

impl<S: BlockStore> Ctx<'_, S> {
    /// Notes that `node` no longer matches what is stored under its CID.
    fn touch(&mut self, node: &mut MemNode) {
        if let Some(cid) = node.cid.take() {
            self.dropped.push(cid);
        }
    }

    /// Reads a node. `expected` is the layer it must be on, or `None` for the
    /// root, whose layer is whatever its keys say.
    fn read(&mut self, cid: &Cid, expected: Option<u32>) -> Result<MemNode, Error<S::Error>> {
        let node = load(self.store, cid, self.buf, false)?;
        let layer = match (node.entries.first(), expected) {
            (Some(first), want) => {
                let layer = key_layer(&first.key);
                if want.is_some_and(|w| w != layer) {
                    return Err(Error::WrongLayer(*cid));
                }
                layer
            }
            (None, Some(want)) if node.left.is_some() => want,
            (None, None) if node.left.is_none() => 0,
            (None, _) => return Err(Error::EmptyNode(*cid)),
        };
        let has_children = node.left.is_some() || node.entries.iter().any(|e| e.right.is_some());
        if layer == 0 && has_children {
            return Err(Error::WrongLayer(*cid));
        }
        Ok(MemNode {
            layer,
            left: node.left.map(Child::Stored),
            entries: node
                .entries
                .into_iter()
                .map(|e| MemEntry {
                    key: e.key,
                    value: e.value,
                    right: e.right.map(Child::Stored),
                })
                .collect(),
            cid: Some(*cid),
        })
    }

    /// Makes sure `child` is in memory and returns it.
    fn loaded<'c>(
        &mut self,
        child: &'c mut Child,
        layer: Option<u32>,
    ) -> Result<&'c mut MemNode, Error<S::Error>> {
        if let Child::Stored(cid) = child {
            let cid = *cid;
            *child = Child::Loaded(Box::new(self.read(&cid, layer)?));
        }
        match child {
            Child::Loaded(node) => Ok(node),
            Child::Stored(_) => Err(Error::Internal),
        }
    }

    /// Takes ownership of `child`, reading it if needed.
    fn owned(&mut self, child: Child, layer: u32) -> Result<Box<MemNode>, Error<S::Error>> {
        match child {
            Child::Loaded(node) => Ok(node),
            Child::Stored(cid) => Ok(Box::new(self.read(&cid, Some(layer))?)),
        }
    }
}

/// What splitting a subtree around a key gave.
enum Split {
    /// Every key was before the split point. The subtree is returned as it
    /// was: not changed, and not marked as changed.
    AllBefore(Child),
    /// Every key was after the split point. Likewise untouched.
    AllAfter(Child),
    /// The subtree was cut in two. Either side may have come out empty only
    /// if the other holds everything, which the two cases above cover, so
    /// both are present.
    Cut(Child, Child),
}

/// Result of an insert below the root.
struct Inserted {
    previous: Option<Cid>,
    changed: bool,
}

/// One layer down from `layer`. Layer zero has nothing below it, and a
/// well-formed tree never asks.
fn below<E>(layer: u32) -> Result<u32, Error<E>> {
    layer.checked_sub(1).ok_or(Error::Internal)
}

/// Splits the subtree `child`, which sits on `layer`, into the part with keys
/// before `key` and the part with keys after it. `key` itself is on a higher
/// layer, so it is never found inside.
// Recursion goes down one layer per call: at most 128 deep.
fn split<S: BlockStore>(
    ctx: &mut Ctx<'_, S>,
    child: Child,
    layer: u32,
    key: &[u8],
) -> Result<Split, Error<S::Error>> {
    let mut node = ctx.owned(child, layer)?;
    let at = node.position(key);
    let len = node.entries.len();
    if node.entries.get(at).is_some_and(|e| e.key == key) {
        // The key is here, below the layer its hash puts it on.
        return Err(Error::Internal);
    }

    // First deal with the subtree in the gap the key falls into, which may
    // itself straddle the key.
    let gap = node.gap(at).ok_or(Error::Internal)?.take();
    let (gap_before, gap_after) = match gap {
        None => (None, None),
        Some(g) => match split(ctx, g, below(layer)?, key)? {
            Split::AllBefore(g) => (Some(g), None),
            Split::AllAfter(g) => (None, Some(g)),
            Split::Cut(a, b) => (Some(a), Some(b)),
        },
    };

    if at == len && gap_after.is_none() {
        // Nothing ends up after the key: put the gap back and return the
        // node untouched.
        *node.gap(at).ok_or(Error::Internal)? = gap_before;
        return Ok(Split::AllBefore(Child::Loaded(node)));
    }
    if at == 0 && gap_before.is_none() {
        *node.gap(at).ok_or(Error::Internal)? = gap_after;
        return Ok(Split::AllAfter(Child::Loaded(node)));
    }

    // The node is really cut. Its old CID no longer describes anything.
    ctx.touch(&mut node);
    let after_entries = node.entries.split_off(at);
    *node.gap(at).ok_or(Error::Internal)? = gap_before;
    let after = MemNode {
        layer,
        left: gap_after,
        entries: after_entries,
        cid: None,
    };
    // Each side has keys, or a subtree that does: a side with neither was
    // handled above.
    Ok(Split::Cut(
        Child::Loaded(node),
        Child::Loaded(Box::new(after)),
    ))
}

/// Joins two neighbouring subtrees on the same layer, `a` before `b`, after
/// the key that separated them is gone.
fn merge<S: BlockStore>(
    ctx: &mut Ctx<'_, S>,
    a: Child,
    b: Child,
    layer: u32,
) -> Result<Child, Error<S::Error>> {
    let mut a = ctx.owned(a, layer)?;
    let mut b = ctx.owned(b, layer)?;
    ctx.touch(&mut a);
    ctx.touch(&mut b);
    // Where the two meet, the last subtree of `a` and the first of `b` are
    // now neighbours with nothing between them, so they join too.
    let seam = a.entries.len();
    let a_last = a.gap(seam).ok_or(Error::Internal)?.take();
    let joined = match (a_last, b.left.take()) {
        (Some(x), Some(y)) => Some(merge(ctx, x, y, below(layer)?)?),
        (x, None) => x,
        (None, y) => y,
    };
    *a.gap(seam).ok_or(Error::Internal)? = joined;
    // In a well-formed tree everything in `a` sorts before everything in
    // `b`. A stored tree that breaks that rule would otherwise leave here
    // as a node with its keys out of order, which no reader accepts.
    if let (Some(last), Some(first)) = (a.entries.last(), b.entries.first())
        && last.key >= first.key
    {
        return Err(Error::Internal);
    }
    if a.entries.len().saturating_add(b.entries.len()) > MAX_NODE_ENTRIES {
        return Err(Error::NodeTooWide);
    }
    a.entries.append(&mut b.entries);
    Ok(Child::Loaded(a))
}

// Recursion goes down one layer per call: at most 128 deep.
fn insert_at<S: BlockStore>(
    ctx: &mut Ctx<'_, S>,
    node: &mut MemNode,
    key: &[u8],
    value: Cid,
    layer: u32,
) -> Result<Inserted, Error<S::Error>> {
    let at = node.position(key);
    let here = node.entries.get_mut(at).filter(|e| e.key == key);

    if layer == node.layer {
        if let Some(entry) = here {
            let previous = entry.value;
            let changed = previous != value;
            if changed {
                entry.value = value;
                ctx.touch(node);
            }
            return Ok(Inserted {
                previous: Some(previous),
                changed,
            });
        }
        // A new key on this layer.
        if node.entries.len() >= MAX_NODE_ENTRIES {
            return Err(Error::NodeTooWide);
        }
        // Whatever subtree sits in the gap it lands in gets divided around it.
        let gap = node.gap(at).ok_or(Error::Internal)?.take();
        let (before, after) = match gap {
            None => (None, None),
            Some(g) => match split(ctx, g, below(node.layer)?, key)? {
                Split::AllBefore(g) => (Some(g), None),
                Split::AllAfter(g) => (None, Some(g)),
                Split::Cut(a, b) => (Some(a), Some(b)),
            },
        };
        *node.gap(at).ok_or(Error::Internal)? = before;
        node.entries.insert(
            at,
            MemEntry {
                key: key.to_vec(),
                value,
                right: after,
            },
        );
        ctx.touch(node);
        return Ok(Inserted {
            previous: None,
            changed: true,
        });
    }

    // The key belongs further down.
    if here.is_some() {
        return Err(Error::Internal);
    }
    let child_layer = below(node.layer)?;
    let slot = node.gap(at).ok_or(Error::Internal)?;
    let child = slot.get_or_insert_with(|| Child::Loaded(Box::new(MemNode::new(child_layer))));
    let child = ctx.loaded(child, Some(child_layer))?;
    let result = insert_at(ctx, child, key, value, layer)?;
    if result.changed {
        ctx.touch(node);
    }
    Ok(result)
}

// Recursion goes down one layer per call: at most 128 deep.
fn remove_at<S: BlockStore>(
    ctx: &mut Ctx<'_, S>,
    node: &mut MemNode,
    key: &[u8],
    layer: u32,
) -> Result<Option<Cid>, Error<S::Error>> {
    let at = node.position(key);

    if layer == node.layer {
        if !node.entries.get(at).is_some_and(|e| e.key == key) {
            return Ok(None);
        }
        let entry = node.entries.remove(at);
        // The subtrees on either side of the removed key become neighbours.
        let before = node.gap(at).ok_or(Error::Internal)?.take();
        let joined = match (before, entry.right) {
            (Some(a), Some(b)) => Some(merge(ctx, a, b, below(node.layer)?)?),
            (a, None) => a,
            (None, b) => b,
        };
        *node.gap(at).ok_or(Error::Internal)? = joined;
        ctx.touch(node);
        return Ok(Some(entry.value));
    }
    if layer > node.layer {
        return Ok(None);
    }

    let child_layer = below(node.layer)?;
    let slot = node.gap(at).ok_or(Error::Internal)?;
    let Some(child) = slot.as_mut() else {
        return Ok(None);
    };
    let child = ctx.loaded(child, Some(child_layer))?;
    let previous = remove_at(ctx, child, key, layer)?;
    if previous.is_some() {
        // A subtree left with nothing in it is removed, not kept empty.
        if child.is_empty() {
            *slot = None;
        }
        ctx.touch(node);
    }
    Ok(previous)
}

/// The blocks a batch of changes added to and removed from a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    /// The CID of the tree's root after the changes.
    pub root: Cid,
    /// Nodes that are part of the tree now and were not before, with their
    /// bytes. These need storing.
    pub added: Vec<(Cid, Vec<u8>)>,
    /// Nodes that were part of the tree before and are not now. These can be
    /// deleted.
    pub removed: Vec<Cid>,
}

/// A tree that can be changed.
///
/// It starts as nothing but the root's CID. Each operation reads the nodes on
/// the way to its key and keeps them in memory, so a batch of changes shares
/// what it loads. Nothing is written until [`Tree::flush`], which returns the
/// new nodes for the caller to store.
///
/// After any operation returns an error the tree may be half changed. It
/// refuses further use; open a new one.
#[derive(Debug)]
pub struct Tree {
    root: Child,
    dropped: Vec<Cid>,
    buf: Vec<u8>,
    failed: bool,
}

impl Tree {
    /// A tree with no keys.
    pub fn empty() -> Tree {
        Tree {
            root: Child::Loaded(Box::new(MemNode::new(0))),
            dropped: Vec::new(),
            buf: Vec::new(),
            failed: false,
        }
    }

    /// The tree stored under `root`. Nothing is read yet.
    pub fn open(root: Cid) -> Tree {
        Tree {
            root: Child::Stored(root),
            ..Tree::empty()
        }
    }

    fn run<S: BlockStore, T>(
        &mut self,
        store: &mut S,
        op: impl FnOnce(&mut Ctx<'_, S>, &mut Child) -> Result<T, Error<S::Error>>,
    ) -> Result<T, Error<S::Error>> {
        if self.failed {
            return Err(Error::Failed);
        }
        let mut ctx = Ctx {
            store,
            buf: &mut self.buf,
            dropped: &mut self.dropped,
        };
        let result = op(&mut ctx, &mut self.root);
        self.failed = result.is_err();
        result
    }

    /// Looks up `key`.
    pub fn get<S: BlockStore>(
        &mut self,
        store: &mut S,
        key: &[u8],
    ) -> Result<Option<Cid>, Error<S::Error>> {
        self.run(store, |ctx, root| {
            let mut node = ctx.loaded(root, None)?;
            loop {
                let at = node.position(key);
                if let Some(entry) = node.entries.get(at).filter(|e| e.key == key) {
                    return Ok(Some(entry.value));
                }
                let Some(child_layer) = node.layer.checked_sub(1) else {
                    return Ok(None);
                };
                let Some(child) = node.gap(at).ok_or(Error::Internal)? else {
                    return Ok(None);
                };
                node = ctx.loaded(child, Some(child_layer))?;
            }
        })
    }

    /// Maps `key` to `value`. Returns the value it replaced, or `None` if the
    /// key is new.
    pub fn insert<S: BlockStore>(
        &mut self,
        store: &mut S,
        key: &[u8],
        value: Cid,
    ) -> Result<Option<Cid>, Error<S::Error>> {
        if key.is_empty() || key.len() > MAX_KEY_LEN {
            return Err(Error::InvalidKey);
        }
        let layer = key_layer(key);
        self.run(store, |ctx, root| {
            let node = ctx.loaded(root, None)?;
            if node.is_empty() {
                // The first key of an empty tree sets the root's layer.
                ctx.touch(node);
                node.layer = layer;
            }
            if layer <= node.layer {
                return Ok(insert_at(ctx, node, key, value, layer)?.previous);
            }

            // The key belongs above the current root. Everything there is
            // gets divided around it and pushed down under a new root.
            let old_layer = node.layer;
            let old = core::mem::replace(root, Child::Loaded(Box::new(MemNode::new(layer))));
            let (mut before, mut after) = match split(ctx, old, old_layer, key)? {
                Split::AllBefore(c) => (Some(c), None),
                Split::AllAfter(c) => (None, Some(c)),
                Split::Cut(a, b) => (Some(a), Some(b)),
            };
            // If the key is more than one layer up, in-between nodes keep
            // the layers contiguous.
            for l in old_layer.saturating_add(1)..layer {
                let lift = |c: Child| Child::Loaded(Box::new(MemNode::passing_to(c, l)));
                before = before.map(lift);
                after = after.map(lift);
            }
            *root = Child::Loaded(Box::new(MemNode {
                layer,
                left: before,
                entries: vec![MemEntry {
                    key: key.to_vec(),
                    value,
                    right: after,
                }],
                cid: None,
            }));
            Ok(None)
        })
    }

    /// Removes `key`. Returns the value it had, or `None` if it was not there.
    pub fn remove<S: BlockStore>(
        &mut self,
        store: &mut S,
        key: &[u8],
    ) -> Result<Option<Cid>, Error<S::Error>> {
        let layer = key_layer(key);
        self.run(store, |ctx, root| {
            let node = ctx.loaded(root, None)?;
            let previous = remove_at(ctx, node, key, layer)?;
            if previous.is_none() {
                return Ok(None);
            }
            // A root left with no keys of its own is dropped, so the top of
            // the tree is always a node that holds keys.
            loop {
                let node = ctx.loaded(root, None)?;
                if !node.entries.is_empty() {
                    break;
                }
                // This node goes, whether or not the removal itself passed
                // through it.
                ctx.touch(node);
                let Some(only) = node.left.take() else {
                    // Nothing left at all: the empty tree.
                    node.layer = 0;
                    break;
                };
                let child_layer = below(node.layer)?;
                *root = only;
                ctx.loaded(root, Some(child_layer))?;
            }
            Ok(previous)
        })
    }

    /// Encodes every node that changed and returns what was added and removed
    /// along with the new root. The tree stays usable for further changes.
    ///
    /// Returns `None` if an earlier operation failed, since the tree's
    /// contents cannot be trusted then.
    pub fn flush(&mut self) -> Option<Diff> {
        if self.failed {
            return None;
        }
        let mut added = Vec::new();
        let root = flush_child(&mut self.root, &mut added, &mut self.buf);
        let mut removed = core::mem::take(&mut self.dropped);
        removed.sort_unstable();
        removed.dedup();
        // A node that changed and then changed back is neither new nor gone.
        let restored: Vec<Cid> = added
            .iter()
            .map(|(cid, _)| *cid)
            .filter(|cid| removed.binary_search(cid).is_ok())
            .collect();
        added.retain(|(cid, _)| !restored.contains(cid));
        removed.retain(|cid| !restored.contains(cid));
        Some(Diff {
            root,
            added,
            removed,
        })
    }
}

/// Gives every changed node under `child` its CID, depth first, and returns
/// the CID of `child` itself.
// Recursion follows the loaded part of the tree: at most 128 deep.
fn flush_child(child: &mut Child, added: &mut Vec<(Cid, Vec<u8>)>, buf: &mut Vec<u8>) -> Cid {
    let node = match child {
        Child::Stored(cid) => return *cid,
        Child::Loaded(node) => node,
    };
    // An unchanged node has only unchanged nodes below it: every change
    // marks the whole path up to the root.
    if let Some(cid) = node.cid {
        return cid;
    }
    let left = node.left.as_mut().map(|c| flush_child(c, added, buf));
    let mut entries = Vec::with_capacity(node.entries.len());
    for entry in &mut node.entries {
        let right = entry.right.as_mut().map(|c| flush_child(c, added, buf));
        // The keys are lent to the stored form for encoding and handed back
        // below, to avoid copying them.
        entries.push(Entry {
            key: core::mem::take(&mut entry.key),
            value: entry.value,
            right,
        });
    }
    let stored = Node { left, entries };
    let cid = stored.encode_with_cid(buf);
    added.push((cid, buf.clone()));
    for (mem, stored) in node.entries.iter_mut().zip(stored.entries) {
        mem.key = stored.key;
    }
    node.cid = Some(cid);
    cid
}
