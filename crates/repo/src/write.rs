//! Applying a batch of writes to a repo's tree, and checking a batch the way
//! a relay does.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::Cid;
use solarpds_mst::{BlockStore, Error as TreeError, Node, Recorder, Tree, covering_proof};
use solarpds_syntax::RepoPath;

/// The most operations one commit may carry. This is the limit on the `ops`
/// list of a firehose commit event, which Bluesky's relay enforces.
pub const MAX_OPS: usize = 200;

/// The most bytes of blocks one commit event may carry, by the same schema.
/// It covers the commit, the tree nodes and the records together.
///
/// [`apply_writes`] does not enforce this: it sees CIDs, not records, so it
/// cannot know the total. Whoever assembles the event has to add up the
/// commit, [`TreeChange::added`], the nodes named in [`TreeChange::proof`]
/// and the new records, and refuse the write if the sum is over.
pub const MAX_EVENT_BLOCK_BYTES: usize = 2_000_000;

/// One requested change to a repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write<'a> {
    /// Add a record at a path that must not exist yet.
    Create {
        /// `<collection>/<record key>`.
        path: &'a str,
        /// The record's CID.
        cid: Cid,
    },
    /// Replace the record at a path that must exist.
    Update {
        /// `<collection>/<record key>`.
        path: &'a str,
        /// The new record's CID.
        cid: Cid,
    },
    /// Remove the record at a path that must exist.
    Delete {
        /// `<collection>/<record key>`.
        path: &'a str,
    },
}

impl<'a> Write<'a> {
    fn path(&self) -> &'a str {
        match self {
            Write::Create { path, .. } | Write::Update { path, .. } | Write::Delete { path } => {
                path
            }
        }
    }
}

/// One change as it happened, with what was there before. This is what a
/// commit event lists, and what lets a reader run the change backwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoOp {
    /// A record was added.
    Create {
        /// `<collection>/<record key>`.
        path: String,
        /// The record's CID.
        cid: Cid,
    },
    /// A record was replaced.
    Update {
        /// `<collection>/<record key>`.
        path: String,
        /// The new record's CID.
        cid: Cid,
        /// The CID it replaced.
        prev: Cid,
    },
    /// A record was removed.
    Delete {
        /// `<collection>/<record key>`.
        path: String,
        /// The CID that was removed.
        prev: Cid,
    },
}

impl RepoOp {
    /// The path the operation is about.
    pub fn path(&self) -> &str {
        match self {
            RepoOp::Create { path, .. }
            | RepoOp::Update { path, .. }
            | RepoOp::Delete { path, .. } => path,
        }
    }
}

/// Why a batch of writes was refused, or failed its check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError<E> {
    /// Reading the tree failed.
    Tree(TreeError<E>),
    /// More than [`MAX_OPS`] writes in one batch.
    TooManyOps,
    /// The write at this position names a path that is not
    /// `<collection>/<record key>`.
    InvalidPath(usize),
    /// The write at this position names a path an earlier write in the same
    /// batch already used.
    DuplicatePath(usize),
    /// The create at this position found a record already there.
    AlreadyExists(usize),
    /// The update or delete at this position found nothing there.
    NotFound(usize),
    /// Running the operations backwards from the new tree did not arrive at
    /// the old one. A relay would refuse this commit, so it must not be
    /// emitted. It means the stored tree is not in canonical shape, or the
    /// operations do not describe the change.
    NotInvertible,
}

impl<E: fmt::Display> fmt::Display for WriteError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Tree(e) => write!(f, "{e}"),
            WriteError::TooManyOps => write!(f, "more than {MAX_OPS} writes in one commit"),
            WriteError::InvalidPath(i) => write!(f, "write {i}: not a valid repo path"),
            WriteError::DuplicatePath(i) => write!(f, "write {i}: path used twice in one commit"),
            WriteError::AlreadyExists(i) => write!(f, "write {i}: a record already exists there"),
            WriteError::NotFound(i) => write!(f, "write {i}: no record there"),
            WriteError::NotInvertible => {
                f.write_str("operations do not lead back to the previous tree")
            }
        }
    }
}

impl<E: fmt::Debug + fmt::Display> core::error::Error for WriteError<E> {}

impl<E> From<TreeError<E>> for WriteError<E> {
    fn from(e: TreeError<E>) -> Self {
        WriteError::Tree(e)
    }
}

/// What a batch of writes did to the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeChange {
    /// The tree's root before.
    pub prev_root: Cid,
    /// The tree's root after. This goes in the commit's `data` field.
    pub root: Cid,
    /// The operations, each with what it replaced.
    pub ops: Vec<RepoOp>,
    /// Tree nodes that are new, with their bytes. Store these.
    pub added: Vec<(Cid, Vec<u8>)>,
    /// Tree nodes that are no longer part of the tree. Delete these.
    pub removed: Vec<Cid>,
    /// Unchanged tree nodes that a commit event must carry along with the
    /// new ones, or a relay cannot check it: the nodes leading to each
    /// changed path and to the records on either side of it.
    pub proof: Vec<Cid>,
}

/// The CID of the tree with nothing in it.
pub fn empty_tree() -> (Cid, Vec<u8>) {
    let mut bytes = Vec::new();
    let cid = Node::default().encode_with_cid(&mut bytes);
    (cid, bytes)
}

/// A store with some extra blocks laid over it: the ones a change has
/// produced but that are not written yet.
struct Overlay<'a, S> {
    base: &'a mut S,
    extra: &'a [(Cid, Vec<u8>)],
}

impl<S: BlockStore> BlockStore for Overlay<'_, S> {
    type Error = S::Error;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Self::Error> {
        // A commit changes a handful of nodes, so a scan is enough.
        if let Some((_, bytes)) = self.extra.iter().find(|(c, _)| c == cid) {
            buf.clear();
            buf.extend_from_slice(bytes);
            return Ok(true);
        }
        self.base.get(cid, buf)
    }
}

/// Applies `writes` to the tree rooted at `prev_root`, or to an empty tree if
/// there is none yet.
///
/// Nothing is written: the result lists what to store and what to delete.
/// Before returning, the change is run backwards the way a relay will run
/// it, which confirms that the tree and the list of operations agree. It
/// does not check the event's size: see [`MAX_EVENT_BLOCK_BYTES`].
///
/// Reads are limited to the nodes on the way to each path and to its
/// neighbours, so the work depends on the tree's height and not on how many
/// records it holds.
pub fn apply_writes<S: BlockStore>(
    store: &mut S,
    prev_root: Option<&Cid>,
    writes: &[Write<'_>],
) -> Result<TreeChange, WriteError<S::Error>> {
    if writes.len() > MAX_OPS {
        return Err(WriteError::TooManyOps);
    }
    for (i, write) in writes.iter().enumerate() {
        if RepoPath::new(write.path()).is_err() {
            return Err(WriteError::InvalidPath(i));
        }
        if writes
            .iter()
            .take(i)
            .any(|earlier| earlier.path() == write.path())
        {
            return Err(WriteError::DuplicatePath(i));
        }
    }

    let (mut tree, prev_root) = match prev_root {
        Some(root) => (Tree::open(*root), *root),
        None => (Tree::empty(), empty_tree().0),
    };
    let mut ops = Vec::with_capacity(writes.len());
    for (i, write) in writes.iter().enumerate() {
        ops.push(match *write {
            Write::Create { path, cid } => match tree.insert(store, path.as_bytes(), cid)? {
                None => RepoOp::Create {
                    path: String::from(path),
                    cid,
                },
                Some(_) => return Err(WriteError::AlreadyExists(i)),
            },
            Write::Update { path, cid } => {
                // Look first: inserting would create the record if it is missing.
                let Some(prev) = tree.get(store, path.as_bytes())? else {
                    return Err(WriteError::NotFound(i));
                };
                tree.insert(store, path.as_bytes(), cid)?;
                RepoOp::Update {
                    path: String::from(path),
                    cid,
                    prev,
                }
            }
            Write::Delete { path } => match tree.remove(store, path.as_bytes())? {
                Some(prev) => RepoOp::Delete {
                    path: String::from(path),
                    prev,
                },
                None => return Err(WriteError::NotFound(i)),
            },
        });
    }
    let diff = tree.flush().ok_or(WriteError::Tree(TreeError::Failed))?;

    // Look at the new tree: the old blocks plus the ones just made.
    let mut view = Overlay {
        base: store,
        extra: &diff.added,
    };
    // What a reader must be sent for each path that changed.
    let mut carried = Vec::new();
    for op in &ops {
        covering_proof(&mut view, &diff.root, op.path().as_bytes(), &mut carried)?;
    }
    // Run the change backwards, as that reader will. Anything this needs
    // that the rule above did not already name is carried too.
    for cid in invert(&mut view, &diff.root, &ops, &prev_root)? {
        if !carried.contains(&cid) {
            carried.push(cid);
        }
    }
    let proof = carried
        .into_iter()
        .filter(|cid| !diff.added.iter().any(|(added, _)| added == cid))
        .collect();

    Ok(TreeChange {
        prev_root,
        root: diff.root,
        ops,
        added: diff.added,
        removed: diff.removed,
        proof,
    })
}

/// Checks a change the way a relay does: starting from the new tree, undo
/// each operation, and confirm the result is the previous tree.
///
/// `store` needs to hold only the blocks that came with the commit. If one
/// that the check needs is absent, this fails with a missing-node error,
/// which is how a relay finds out that a commit left something out.
///
/// Returns the CIDs of the tree nodes it had to read, in order.
pub fn invert<S: BlockStore>(
    store: &mut S,
    root: &Cid,
    ops: &[RepoOp],
    prev_root: &Cid,
) -> Result<Vec<Cid>, WriteError<S::Error>> {
    let mut recorder = Recorder::new(store);
    let mut tree = Tree::open(*root);
    // Undo in the opposite order to the one things were done in.
    for op in ops.iter().rev() {
        let undone = match op {
            RepoOp::Create { path, cid } => {
                tree.remove(&mut recorder, path.as_bytes())? == Some(*cid)
            }
            RepoOp::Update { path, cid, prev } => {
                tree.insert(&mut recorder, path.as_bytes(), *prev)? == Some(*cid)
            }
            RepoOp::Delete { path, prev } => tree
                .insert(&mut recorder, path.as_bytes(), *prev)?
                .is_none(),
        };
        if !undone {
            return Err(WriteError::NotInvertible);
        }
    }
    let diff = tree.flush().ok_or(WriteError::Tree(TreeError::Failed))?;
    if diff.root != *prev_root {
        return Err(WriteError::NotInvertible);
    }
    Ok(recorder.into_seen())
}
