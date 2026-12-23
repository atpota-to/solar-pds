//! STAR, the archive format that a repo in a space travels in, and a space's
//! own state.
//!
//! ```text
//! 2a 6c 01 00 | length | metadata | ( 01 | length | key | length | value )* | 00
//! ```
//!
//! Lengths are varints. The metadata is a map in canonical DRISL with a
//! `$type`, which says what the archive is of: a repo, whose metadata is
//! [`crate::Commit::star_meta`], or a space, in [`crate::meta`]. Nothing
//! follows the last zero.
//!
//! In a repo's archive each key is a record's path and each value the record,
//! and the keys go up in the order of their bytes, each once. That order is not
//! that of the collections: `com.example.a.b/x` comes before `com.example.a/x`.
//! There is no index and no hash. Whether the records are all there shows only
//! at the end, when the set hash of them is held against the commit.
//!
//! # Reading
//!
//! An archive comes from outside, and may be larger than memory. A [`Reader`]
//! is given its bytes as they come, in pieces of any size, and gives back one
//! item at a time. It holds no more than one item, the key before it, and what
//! was last fed to it. The [`Limits`] are on the lengths that an archive says
//! its items have, and one over them is refused before any of it has come. No
//! memory is taken on the word of an archive either: what is held grows with
//! what has come.
//!
//! ```
//! use solarpds_space::star::{Item, LIMITS, Reader, StarError};
//!
//! fn count(mut pieces: impl Iterator<Item = Vec<u8>>) -> Result<usize, StarError> {
//!     let mut reader = Reader::new(LIMITS);
//!     let mut records = 0;
//!     while let Some(piece) = pieces.next() {
//!         reader.feed(&piece);
//!         while let Some(item) = reader.next()? {
//!             if let Item::Pair { .. } = item {
//!                 records += 1;
//!             }
//!         }
//!     }
//!     // Without this, one that was cut short would pass for whole.
//!     reader.finish()?;
//!     Ok(records)
//! }
//! ```

use alloc::vec::Vec;
use core::fmt;
use core::ops::Range;
use solarpds_drisl::{Cid, Decoder, ErrorKind, MAX_DEPTH, validate, varint};
use solarpds_syntax::RepoPath;

/// What an archive begins with.
const MAGIC: [u8; 4] = [0x2a, 0x6c, 0x01, 0x00];
/// What comes before a pair.
const PAIR: u8 = 1;
/// What comes at the end.
const END: u8 = 0;

/// Appends the start of an archive: everything before the first pair. `meta`
/// has to be a map in canonical DRISL with a `$type`.
pub fn head(meta: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&MAGIC);
    frame(meta, out);
}

/// Appends one pair. The keys have to go up, by their bytes.
pub fn pair(key: &[u8], value: &[u8], out: &mut Vec<u8>) {
    out.push(PAIR);
    frame(key, out);
    frame(value, out);
}

/// Appends the end.
pub fn end(out: &mut Vec<u8>) {
    out.push(END);
}

/// Appends some bytes and their length before them.
fn frame(bytes: &[u8], out: &mut Vec<u8>) {
    // Nothing in memory is too long for a varint.
    varint::write(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

/// How long the parts of an archive may be, in bytes. Exactly as long is good.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The metadata.
    pub meta: usize,
    /// Each key.
    pub key: usize,
    /// Each value.
    pub value: usize,
}

/// The limits that everybody reads with, and so the longest that anything
/// written may be.
pub const LIMITS: Limits = Limits {
    meta: 65_536,
    key: 4_096,
    value: 1_048_576,
};

/// Why an archive is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarError {
    /// Something in it is not as the format has it.
    Malformed,
    /// A part of it is longer than it may be.
    TooLarge,
    /// A key does not come after the one before it.
    OutOfOrder,
    /// It ends before its end.
    CutShort,
    /// Something in it is no record: see [`record`].
    NotARecord,
    /// A record in it is nested more than [`MAX_DEPTH`] deep. The reference
    /// takes some of those, so that one can be in a repo that is as it should be.
    TooDeep,
}

impl fmt::Display for StarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            StarError::Malformed => "The archive is not a well-formed STAR file.",
            StarError::TooLarge => "Something in the archive is longer than it may be.",
            StarError::OutOfOrder => "The archive has its keys out of order, or one of them twice.",
            StarError::CutShort => "The archive ends too early.",
            StarError::NotARecord => {
                "The archive has something in it that is not a record, or a record under a name \
                 that none can have."
            }
            StarError::TooDeep => {
                return write!(
                    f,
                    "The archive has a record that is nested more than {MAX_DEPTH} deep, which is \
                     more than is taken here."
                );
            }
        })
    }
}

impl core::error::Error for StarError {}

/// Something read. Each borrows the reader until the next is asked for.
#[derive(Debug, PartialEq, Eq)]
pub enum Item<'r> {
    /// The metadata, which comes first, once. It is a map in canonical DRISL,
    /// and its `$type` is text.
    Meta(&'r [u8]),
    /// A key and its value, of which nothing is known but how long they are.
    Pair {
        /// The key.
        key: &'r [u8],
        /// The value.
        value: &'r [u8],
    },
    /// The end, which comes last, once.
    End,
}

/// Where a reader is.
#[derive(Debug, Clone, Copy)]
enum Stage {
    /// Before the metadata.
    Start,
    /// Before a pair or the end.
    Pairs,
    /// After the end.
    Ended,
    /// At something wrong. Nothing more comes of it.
    Failed(StarError),
}

/// Reads an archive from the bytes it is fed, since without an operating system
/// there is nothing to read from.
///
/// After each [`Reader::feed`], [`Reader::next`] is to be called until it gives
/// `None`. At the end of the archive's bytes comes [`Reader::finish`].
#[derive(Debug)]
pub struct Reader {
    /// What was fed and is still of use, or was given out last.
    held: Vec<u8>,
    /// How much of that is done with.
    at: usize,
    /// How long what is waited for is, as far as is known.
    wanted: usize,
    /// How long things may be.
    limits: Limits,
    /// The last key, where keys have to go up.
    last: Option<Vec<u8>>,
    /// Whether they have to.
    ordered: bool,
    /// How far this has come.
    stage: Stage,
}

/// Where in `held` something that is there whole is.
enum Found {
    /// The metadata.
    Meta(Range<usize>),
    /// A key and its value.
    Pair(Range<usize>, Range<usize>),
    /// The end.
    End,
}

impl Reader {
    /// A reader for an archive of a repo, in which each key has to come after
    /// the one before it.
    pub fn new(limits: Limits) -> Reader {
        Reader {
            held: Vec::new(),
            at: 0,
            wanted: 0,
            limits,
            last: None,
            ordered: true,
            stage: Stage::Start,
        }
    }

    /// A reader that takes keys in any order, and twice, as the format itself
    /// does. What is right is then for the caller to say.
    pub fn in_any_order(limits: Limits) -> Reader {
        Reader {
            ordered: false,
            ..Reader::new(limits)
        }
    }

    /// Takes the next bytes of the archive, however many there are.
    pub fn feed(&mut self, bytes: &[u8]) {
        if let Stage::Failed(_) = self.stage {
            return;
        }
        self.held.drain(..self.at.min(self.held.len()));
        self.at = 0;
        let needed = self.held.len() + bytes.len();
        if needed > self.held.capacity() {
            // For what is waited for, but for no more than twice what has come.
            let ahead = self.wanted.min(self.held.capacity().saturating_mul(2));
            self.held.reserve_exact(needed.max(ahead) - self.held.len());
        }
        self.held.extend_from_slice(bytes);
    }

    /// The next item, or `None` if more bytes are needed first. After an error
    /// it gives the same one each time.
    #[expect(
        clippy::should_implement_trait,
        reason = "what it gives borrows the reader, which an iterator's cannot"
    )]
    pub fn next(&mut self) -> Result<Option<Item<'_>>, StarError> {
        let found = match self.find() {
            Ok(found) => found,
            Err(e) => {
                self.stage = Stage::Failed(e);
                self.held = Vec::new();
                self.at = 0;
                return Err(e);
            }
        };
        let part = |range| self.held.get::<Range<usize>>(range).unwrap_or_default();
        Ok(found.map(|found| match found {
            Found::Meta(meta) => Item::Meta(part(meta)),
            Found::Pair(key, value) => Item::Pair {
                key: part(key),
                value: part(value),
            },
            Found::End => Item::End,
        }))
    }

    /// Says that the archive has no more bytes. It is an error unless
    /// [`Item::End`] was given and nothing came after.
    pub fn finish(self) -> Result<(), StarError> {
        match self.stage {
            Stage::Ended if self.at == self.held.len() => Ok(()),
            Stage::Ended => Err(StarError::Malformed),
            Stage::Failed(e) => Err(e),
            Stage::Start | Stage::Pairs => Err(StarError::CutShort),
        }
    }

    /// Finds the next item, if all of it is here, and goes past it.
    fn find(&mut self) -> Result<Option<Found>, StarError> {
        let next = self.held.get(self.at).copied();
        match self.stage {
            Stage::Start => {
                let here = self.held.iter().skip(self.at);
                if here.zip(MAGIC).any(|(byte, magic)| *byte != magic) {
                    return Err(StarError::Malformed);
                }
                let Some(meta) = self.part(self.at + MAGIC.len(), self.limits.meta)? else {
                    return Ok(None);
                };
                let bytes = self.held.get(meta.clone()).unwrap_or_default();
                check_meta(bytes).ok_or(StarError::Malformed)?;
                self.at = meta.end;
                self.stage = Stage::Pairs;
                Ok(Some(Found::Meta(meta)))
            }
            Stage::Pairs => match next {
                None => Ok(None),
                Some(END) => {
                    self.at += 1;
                    self.stage = Stage::Ended;
                    Ok(Some(Found::End))
                }
                Some(PAIR) => self.pair(),
                Some(_) => Err(StarError::Malformed),
            },
            Stage::Ended if next.is_none() => Ok(None),
            Stage::Ended => Err(StarError::Malformed),
            Stage::Failed(e) => Err(e),
        }
    }

    /// The pair that starts here, if all of it is here.
    fn pair(&mut self) -> Result<Option<Found>, StarError> {
        let Some(key) = self.part(self.at + 1, self.limits.key)? else {
            return Ok(None);
        };
        let Some(value) = self.part(key.end, self.limits.value)? else {
            return Ok(None);
        };
        if self.ordered {
            let this = self.held.get(key.clone()).unwrap_or_default();
            if self.last.as_deref().is_some_and(|last| this <= last) {
                return Err(StarError::OutOfOrder);
            }
            let last = self.last.get_or_insert_default();
            last.clear();
            last.extend_from_slice(this);
        }
        self.at = value.end;
        Ok(Some(Found::Pair(key, value)))
    }

    /// The part whose length is at `from`, if all of it is here. One that says
    /// it is longer than `most` is refused as soon as it says so.
    fn part(&mut self, from: usize, most: usize) -> Result<Option<Range<usize>>, StarError> {
        let here = self.held.get(from..).unwrap_or_default();
        let Some((len, taken)) = varint::read(here) else {
            // A length that goes on after what is here is not wrong yet.
            let open = here.iter().all(|byte| byte & 0x80 != 0);
            return if open && here.len() < varint::MAX_LEN {
                Ok(None)
            } else {
                Err(StarError::Malformed)
            };
        };
        let len = usize::try_from(len).map_err(|_| StarError::TooLarge)?;
        if len > most {
            return Err(StarError::TooLarge);
        }
        let start = from + taken;
        let end = start.checked_add(len).ok_or(StarError::TooLarge)?;
        if end > self.held.len() {
            self.wanted = end - self.at;
            return Ok(None);
        }
        Ok(Some(start..end))
    }
}

/// Whether this can be metadata: a map in canonical DRISL whose `$type` is
/// text.
fn check_meta(meta: &[u8]) -> Option<()> {
    let mut kind = None;
    fields(meta, |key, mut value| {
        if key == "$type" {
            kind = value.text().ok();
        }
    })?;
    kind.map(|_| ())
}

/// Hands on each field of a map, with a decoder of its value alone. `None` if
/// this is not one map in canonical DRISL.
///
/// Each value is passed over whole here, so that one of the wrong kind is told
/// from one that is not DRISL.
pub(crate) fn fields<'a>(map: &'a [u8], mut take: impl FnMut(&'a str, Decoder<'a>)) -> Option<()> {
    let mut all = Decoder::new(map);
    for _ in 0..all.map_len().ok()? {
        let key = all.text().ok()?;
        take(key, Decoder::new(all.skip().ok()?));
    }
    all.finish().ok()
}

/// Reads a pair of a repo's archive as a record: its path, and the CID of its
/// bytes.
///
/// The key has to be a path that a record can have. The value has to be one map
/// in canonical DRISL, as everything that is written here is. A record that says
/// the same in other bytes would have another CID once it was written again,
/// and the reference's PDS refuses it too.
pub fn record<'k>(key: &'k [u8], value: &[u8]) -> Result<(RepoPath<'k>, Cid), StarError> {
    let path = core::str::from_utf8(key).map(RepoPath::new);
    let Ok(Ok(path)) = path else {
        return Err(StarError::NotARecord);
    };
    if Decoder::new(value).map_len().is_err() {
        return Err(StarError::NotARecord);
    }
    match validate(value) {
        Ok(_) => Ok((path, Cid::of_drisl(value))),
        Err(e) if e.kind == ErrorKind::DepthExceeded => Err(StarError::TooDeep),
        Err(_) => Err(StarError::NotARecord),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use alloc::vec;

    /// An archive with the shortest metadata and these pairs, up to the end.
    fn archive(pairs: &[(&[u8], &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        head(b"\xa1\x65$type\x60", &mut out);
        for (key, value) in pairs {
            pair(key, value, &mut out);
        }
        out
    }

    #[test]
    fn it_holds_one_item_and_what_was_fed_last_and_no_more() {
        const PIECE: usize = 16_384;
        let values = [LIMITS.value, 1, LIMITS.value, 70_000, 0, LIMITS.value];
        let mut bytes = archive(&[]);
        for (n, len) in values.iter().enumerate() {
            let mut key = vec![b'k'; LIMITS.key];
            key[0] = n as u8;
            pair(&key, &vec![7; *len], &mut bytes);
        }
        end(&mut bytes);
        let mut reader = Reader::new(LIMITS);
        let (mut most, mut seen) = (0, 0);
        for piece in bytes.chunks(PIECE) {
            reader.feed(piece);
            most = most.max(reader.held.capacity());
            while let Some(item) = reader.next().unwrap() {
                if let Item::Pair { value, .. } = item {
                    assert_eq!(value.len(), values[seen]);
                    seen += 1;
                }
            }
        }
        reader.finish().unwrap();
        assert_eq!(seen, values.len());
        // The kind of the item and the two lengths are ten bytes at the most.
        assert!(most <= LIMITS.value + LIMITS.key + 10 + PIECE, "{most}");
    }

    #[test]
    fn it_takes_no_memory_on_the_word_of_an_archive() {
        let mut bytes = archive(&[]);
        bytes.push(PAIR);
        frame(b"k", &mut bytes);
        varint::write(LIMITS.value as u64, &mut bytes);
        let mut reader = Reader::new(LIMITS);
        reader.feed(&bytes);
        assert!(matches!(reader.next(), Ok(Some(Item::Meta(_)))));
        for _ in 0..100 {
            reader.feed(&[0]);
            assert_eq!(reader.next(), Ok(None));
        }
        assert!(reader.held.capacity() < 512, "{}", reader.held.capacity());
    }

    #[test]
    fn a_length_of_any_size_is_refused_or_waited_for() {
        let any = Limits {
            meta: usize::MAX,
            key: usize::MAX,
            value: usize::MAX,
        };
        for len in [1 << 20, 1 << 40, (1 << 63) - 1] {
            for limits in [LIMITS, any] {
                let mut bytes = archive(&[]);
                bytes.push(PAIR);
                varint::write(len, &mut bytes);
                let mut reader = Reader::new(limits);
                reader.feed(&bytes);
                assert!(matches!(reader.next(), Ok(Some(Item::Meta(_)))));
                let waits = limits.key == usize::MAX && usize::try_from(len).is_ok();
                if waits {
                    assert_eq!(reader.next(), Ok(None));
                    assert_eq!(reader.finish(), Err(StarError::CutShort));
                } else {
                    assert_eq!(reader.next(), Err(StarError::TooLarge));
                }
            }
        }
    }

    #[test]
    fn after_an_error_it_gives_that_error_and_holds_nothing() {
        let mut reader = Reader::new(LIMITS);
        reader.feed(&archive(&[(b"b", b""), (b"a", b"")]));
        assert!(matches!(reader.next(), Ok(Some(Item::Meta(_)))));
        assert!(matches!(reader.next(), Ok(Some(Item::Pair { .. }))));
        for _ in 0..3 {
            assert_eq!(reader.next(), Err(StarError::OutOfOrder));
            reader.feed(&[0; 1000]);
            assert_eq!(reader.held.capacity(), 0);
        }
        assert_eq!(reader.finish(), Err(StarError::OutOfOrder));
    }
}
