//! The set hash of a repo in a space: LtHash over BLAKE3, which says what is
//! in a repo without saying in what order it came.
//!
//! It is 1,024 numbers of 16 bits. A record is an element, the text
//! `{collection}/{rkey}/{cid}`, which BLAKE3 expands to as many numbers. It
//! goes in by adding those, each to its own and round past 65,535, and comes
//! out by taking them away again. So a write costs the same however large the
//! repo is, and two repos with the same records have the same hash. A commit
//! carries the SHA-256 of all 2,048 bytes.
//!
//! It is a multiset. A record put in twice is not the same as once, and
//! taking out one that is not there goes wrong without anyone being told. So
//! whoever keeps it reads a record's old CID in the same transaction as it
//! changes this.
//!
//! Checked against `@atproto/space`, and against the two digests that both
//! `@atproto/space` and Bluesky's Go code have in their tests.

use crate::blake3::xof;
use alloc::boxed::Box;
use alloc::vec::Vec;
use sha2::{Digest, Sha256};
use solarpds_drisl::Cid;

/// An element was over 1,024 bytes long, more than is hashed here.
///
/// A path that is valid comes to 890 with its CID, so this means that a path
/// was not checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

impl core::fmt::Display for TooLong {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("The record's path is too long to be hashed.")
    }
}

impl core::error::Error for TooLong {}

/// The set hash of a repo's records.
#[derive(Clone, PartialEq, Eq)]
pub struct SetHash(Box<[u8; SetHash::LEN]>);

impl core::fmt::Debug for SetHash {
    /// Leaves the 2,048 bytes out, which would drown what is round them.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SetHash")
    }
}

impl SetHash {
    /// How many bytes it is kept as.
    pub const LEN: usize = 2048;

    /// That of a repo with no records: all zeros.
    pub fn empty() -> SetHash {
        SetHash(Box::new([0; Self::LEN]))
    }

    /// One that was kept. `None` if it is not [`SetHash::LEN`] bytes long,
    /// which means that what kept it is damaged.
    pub fn from_bytes(state: &[u8]) -> Option<SetHash> {
        Some(SetHash(Box::new(state.try_into().ok()?)))
    }

    /// Puts in the record at `path`, which is `{collection}/{rkey}`. If it
    /// fails nothing has changed.
    pub fn add(&mut self, path: &str, cid: &Cid) -> Result<(), TooLong> {
        self.fold(&element(path, cid), u16::wrapping_add)
    }

    /// Takes out the record at `path`, which has to have been put in with
    /// this `cid`. If it fails nothing has changed.
    pub fn remove(&mut self, path: &str, cid: &Cid) -> Result<(), TooLong> {
        self.fold(&element(path, cid), u16::wrapping_sub)
    }

    /// As it is kept: each number with its lower byte first.
    pub fn as_bytes(&self) -> &[u8; SetHash::LEN] {
        &self.0
    }

    /// Its SHA-256, which is what a commit says.
    pub fn data(&self) -> [u8; 32] {
        Sha256::digest(self.0.as_slice()).into()
    }

    /// Adds what `element` expands to, or takes it away, number by number.
    fn fold(&mut self, element: &[u8], op: fn(u16, u16) -> u16) -> Result<(), TooLong> {
        let state = &mut self.0;
        // 32 blocks of 16 words of two numbers each are the 1,024.
        xof(element, 32, |n, block| {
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

/// What stands for a record in the hash: `{collection}/{rkey}/{cid}`.
fn element(path: &str, cid: &Cid) -> Vec<u8> {
    let cid = cid.to_str_bytes();
    let mut element = Vec::with_capacity(path.len() + 1 + cid.len());
    element.extend_from_slice(path.as_bytes());
    element.push(b'/');
    element.extend_from_slice(&cid);
    element
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{Rng, hex, shuffle, unhex, vectors};
    use alloc::format;
    use alloc::string::String;
    use alloc::vec;

    /// The hash after elements that are any text, not only a record's.
    fn state_after(ops: &[(String, String)]) -> SetHash {
        let mut hash = SetHash::empty();
        for (op, element) in ops {
            let op = match op.as_str() {
                "add" => u16::wrapping_add,
                "remove" => u16::wrapping_sub,
                other => panic!("no such operation: {other}"),
            };
            hash.fold(element.as_bytes(), op).unwrap();
        }
        hash
    }

    #[test]
    fn what_an_element_expands_to_is_what_the_reference_has() {
        let file = vectors("lthash.json");
        let (mut held, mut refused) = (0, 0);
        for case in file["expand"].as_array().unwrap() {
            let len = case["bytes"].as_u64().unwrap() as usize;
            let element = match case["element"].as_str().unwrap() {
                text if text.len() == len => String::from(text),
                // The long ones are written short.
                _ => "x".repeat(len),
            };
            let mut hash = SetHash::empty();
            match hash.fold(element.as_bytes(), u16::wrapping_add) {
                Ok(()) => {
                    assert_eq!(hex(hash.as_bytes()), case["xof_2048"], "{len} bytes");
                    held += 1;
                }
                Err(TooLong) => {
                    assert!(len > 1024, "{len} bytes were refused");
                    assert_eq!(hash, SetHash::empty(), "nothing changes if it fails");
                    refused += 1;
                }
            }
        }
        assert_eq!((held, refused), (14, 2));
    }

    #[test]
    fn every_state_and_digest_of_the_reference_comes_out_right() {
        let file = vectors("lthash.json");
        let states = file["states"].as_array().unwrap();
        assert_eq!(states.len(), 8);
        for case in states {
            let name = case["name"].as_str().unwrap();
            let hash = match case["ops"].as_array() {
                Some(ops) => {
                    let text = |v: &serde_json::Value| String::from(v.as_str().unwrap());
                    let ops: Vec<_> = ops.iter().map(|op| (text(&op[0]), text(&op[1]))).collect();
                    state_after(&ops)
                }
                // A thousand records that differ in their keys alone.
                None => {
                    let ops = case["ops"].as_str().unwrap();
                    let cid = ops.split('/').nth(2).unwrap();
                    let cid = Cid::parse(cid.split(' ').next().unwrap()).unwrap();
                    let mut hash = SetHash::empty();
                    for n in 0..1000 {
                        hash.add(&format!("com.example.post/{n:04}"), &cid).unwrap();
                    }
                    hash
                }
            };
            assert_eq!(hex(&hash.data()), case["digest"], "{name}");
            if let Some(state) = case["state"].as_str() {
                assert_eq!(hex(hash.as_bytes()), state, "{name}");
            }
            assert_eq!(hash == SetHash::empty(), case["empty"] == true, "{name}");
        }
    }

    #[test]
    fn the_digests_that_two_implementations_publish_come_out_right() {
        assert_eq!(
            hex(&SetHash::empty().data()),
            "e5a00aa9991ac8a5ee3109844d84a55583bd20572ad3ffcd42792f3c36b183ad"
        );
        let add = |text: &str| (String::from("add"), String::from(text));
        assert_eq!(
            hex(&state_after(&[add("one"), add("two")]).data()),
            "ae05cb6d224379d9710c290c8529945c5b0e0fde9ead30b9699057ce701c63e7"
        );
    }

    #[test]
    fn a_state_that_was_kept_is_taken_back_only_at_its_own_length() {
        let file = vectors("lthash.json");
        for case in file["bad_state"].as_array().unwrap() {
            let len = case["length"].as_u64().unwrap() as usize;
            assert_eq!(case["accepted"], false);
            assert_eq!(SetHash::from_bytes(&vec![0; len]), None, "{len} bytes");
        }
        let hash = state_after(&[(String::from("add"), String::from("one"))]);
        assert_eq!(SetHash::from_bytes(hash.as_bytes()), Some(hash));
    }

    #[test]
    fn records_can_go_in_and_out_in_any_order() {
        let mut rng = Rng::new(1);
        let mut records: Vec<(String, Cid)> = (0..60u32)
            .map(|n| {
                let cid = Cid::of_drisl(&n.to_le_bytes());
                (format!("com.example.post/{n}"), cid)
            })
            .collect();
        let mut first = SetHash::empty();
        for (path, cid) in &records {
            first.add(path, cid).unwrap();
        }
        for _ in 0..20 {
            shuffle(&mut rng, &mut records);
            let mut again = SetHash::empty();
            // Each goes in with another CID and is changed, or goes in and
            // out and in, among the others.
            let stale = Cid::of_drisl(b"stale");
            for (path, _) in &records {
                again.add(path, &stale).unwrap();
            }
            shuffle(&mut rng, &mut records);
            for (path, cid) in &records {
                again.remove(path, &stale).unwrap();
                again.add(path, cid).unwrap();
            }
            assert_eq!(again, first);
            for (path, cid) in &records {
                again.remove(path, cid).unwrap();
            }
            assert_eq!(again, SetHash::empty());
        }
    }

    #[test]
    fn the_longest_path_a_record_can_have_is_hashed() {
        let nsid = format!("{}.{}", vec!["a".repeat(63); 4].join("."), "b".repeat(61));
        let path = format!("{nsid}/{}", "k".repeat(512));
        assert!(solarpds_syntax::RepoPath::new(&path).is_ok());
        assert_eq!(path.len(), 317 + 1 + 512);
        let cid = Cid::of_drisl(b"");
        assert_eq!(element(&path, &cid).len(), 890);
        assert_eq!(SetHash::empty().add(&path, &cid), Ok(()));
    }

    #[test]
    fn the_cid_in_an_element_is_its_text() {
        let cid = Cid::of_drisl(&unhex("a0"));
        assert_eq!(
            element("com.example.post/a", &cid),
            format!("com.example.post/a/{cid}").as_bytes()
        );
    }
}
