//! The set hash of a repo in a space: LtHash, 1,024 numbers of 16 bits, over
//! BLAKE3.
//!
//! A record goes in by adding the 2,048 bytes its element expands to, and
//! comes out by taking them away again, in any order.

use crate::blake3::xof;
use alloc::boxed::Box;
use alloc::string::ToString;
use alloc::vec::Vec;
use sha2::{Digest, Sha256};
use solarpds_drisl::Cid;

/// An element was longer than one BLAKE3 chunk, which no path that is valid
/// makes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

/// The set hash of a repo's records.
#[derive(Clone, PartialEq, Eq)]
pub struct SetHash(Box<[u8; 2048]>);

impl core::fmt::Debug for SetHash {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SetHash")
    }
}

impl SetHash {
    /// That of no records at all.
    pub fn empty() -> SetHash {
        SetHash(Box::new([0; 2048]))
    }

    /// One that was kept. `None` if it is not 2,048 bytes long.
    pub fn from_bytes(state: &[u8]) -> Option<SetHash> {
        Some(SetHash(Box::new(state.try_into().ok()?)))
    }

    /// Puts in the record at `path`, which is `{collection}/{rkey}`.
    pub fn add(&mut self, path: &str, cid: &Cid) -> Result<(), TooLong> {
        self.fold(path, cid, u16::wrapping_add)
    }

    /// Takes out the record at `path`.
    pub fn remove(&mut self, path: &str, cid: &Cid) -> Result<(), TooLong> {
        self.fold(path, cid, u16::wrapping_sub)
    }

    /// As it is kept.
    pub fn as_bytes(&self) -> &[u8; 2048] {
        &self.0
    }

    /// Its SHA-256, which is what a commit says.
    pub fn data(&self) -> [u8; 32] {
        Sha256::digest(self.0.as_slice()).into()
    }

    /// Adds or takes away what `path` and `cid` expand to, number by number.
    fn fold(&mut self, path: &str, cid: &Cid, op: fn(u16, u16) -> u16) -> Result<(), TooLong> {
        let mut element: Vec<u8> = Vec::with_capacity(path.len() + 64);
        element.extend_from_slice(path.as_bytes());
        element.push(b'/');
        element.extend_from_slice(cid.to_string().as_bytes());
        let state = &mut self.0;
        xof(&element, 32, |n, block| {
            for (four, word) in state.chunks_exact_mut(4).skip(n * 16).zip(block) {
                let (two, rest) = four.split_at_mut(2);
                for (number, more) in [(two, word as u16), (rest, (word >> 16) as u16)] {
                    let now = match *number {
                        [low, high] => u16::from_le_bytes([low, high]),
                        _ => 0,
                    };
                    number.copy_from_slice(&op(now, more).to_le_bytes());
                }
            }
        })
        .ok_or(TooLong)
    }
}
