//! Where the tree's blocks come from.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::convert::Infallible;
use solarpds_drisl::Cid;

/// A place to read blocks from by their CID.
///
/// This is the tree's only view of storage. On Linux it is a table in SQLite;
/// on a microcontroller it could be flash; in tests it is a map in memory, or
/// a wrapper that fails on purpose.
pub trait BlockStore {
    /// What can go wrong reading from this store.
    type Error;

    /// Reads the block named `cid` into `buf`, replacing whatever `buf` held.
    /// Returns `false` if the store has no such block.
    ///
    /// The store does not need to check that the bytes match the CID.
    /// [`crate::walk`] can do that for data that is not yet trusted.
    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Self::Error>;
}

impl<S: BlockStore + ?Sized> BlockStore for &mut S {
    type Error = S::Error;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Self::Error> {
        (**self).get(cid, buf)
    }
}

/// Blocks held in memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryStore {
    blocks: BTreeMap<Cid, Vec<u8>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a block under the given CID. The caller vouches that they match.
    pub fn put(&mut self, cid: Cid, bytes: Vec<u8>) {
        self.blocks.insert(cid, bytes);
    }

    /// Removes a block, returning it if it was there.
    pub fn remove(&mut self, cid: &Cid) -> Option<Vec<u8>> {
        self.blocks.remove(cid)
    }

    /// Whether the store holds this block.
    pub fn contains(&self, cid: &Cid) -> bool {
        self.blocks.contains_key(cid)
    }

    /// The bytes of a block, if the store holds it.
    pub fn bytes(&self, cid: &Cid) -> Option<&[u8]> {
        self.blocks.get(cid).map(Vec::as_slice)
    }

    /// How many blocks the store holds.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Whether the store holds nothing.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Every block, in CID order.
    pub fn iter(&self) -> impl Iterator<Item = (&Cid, &[u8])> {
        self.blocks
            .iter()
            .map(|(cid, bytes)| (cid, bytes.as_slice()))
    }
}

impl BlockStore for MemoryStore {
    type Error = Infallible;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Infallible> {
        buf.clear();
        match self.blocks.get(cid) {
            Some(bytes) => {
                buf.extend_from_slice(bytes);
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

/// Wraps a store and notes every CID that is asked for, in order, without
/// repeats.
///
/// This is how the blocks that prove something are collected: run the check
/// through a recorder and take what it read.
#[derive(Debug)]
pub struct Recorder<S> {
    inner: S,
    seen: Vec<Cid>,
}

impl<S: BlockStore> Recorder<S> {
    /// Starts recording reads from `inner`.
    pub fn new(inner: S) -> Self {
        Recorder {
            inner,
            seen: Vec::new(),
        }
    }

    /// The CIDs read so far that the store had, in first-read order.
    pub fn seen(&self) -> &[Cid] {
        &self.seen
    }

    /// Stops recording and returns the CIDs read.
    pub fn into_seen(self) -> Vec<Cid> {
        self.seen
    }
}

impl<S: BlockStore> BlockStore for Recorder<S> {
    type Error = S::Error;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Self::Error> {
        let found = self.inner.get(cid, buf)?;
        if found && !self.seen.contains(cid) {
            self.seen.push(*cid);
        }
        Ok(found)
    }
}
