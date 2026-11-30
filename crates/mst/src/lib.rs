//! The Merkle search tree that atproto repos are built on.
//!
//! A repo is a map from paths to records. The tree stores that map so that
//! its shape, and so the hash of its root, depends only on what it holds and
//! not on the order things were added. Two servers holding the same records
//! arrive at the same root.
//!
//! - [`Node`] is one stored node, with a strict decoder.
//! - [`get`] and [`walk`] read a stored tree. `walk` checks every structural
//!   rule and is what untrusted data goes through.
//! - [`Tree`] changes a tree, reading only the nodes on the way to each key.
//!
//! The crate does no I/O. Blocks come from a [`BlockStore`], and new blocks
//! are handed back to the caller to store.
#![no_std]

extern crate alloc;

mod node;
mod store;
mod tree;
mod walk;

pub use node::{
    Entry, MAX_KEY_LEN, MAX_NODE_ENTRIES, Node, NodeError, common_prefix_len, key_layer,
};
pub use store::{BlockStore, MemoryStore, Recorder};
pub use tree::{Diff, Tree};
pub use walk::{Error, Visit, WalkOptions, covering_proof, get, walk};
