//! A strict, zero-copy DRISL decoder.

use crate::cid::{Cid, CidError};
use crate::varint;
use core::fmt;

/// How deeply arrays and maps may nest. The atproto data validation guide
/// suggests 32.
pub const MAX_DEPTH: usize = 32;

/// The longest link accepted, in bytes. The same guide suggests 100.
pub const MAX_LINK_LEN: usize = 100;

/// What went wrong while decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The input ended in the middle of an item, or a length points past its
    /// end.
    UnexpectedEnd,
    /// There are bytes after the end of the object.
    TrailingBytes,
    /// An integer or a length is not written in its shortest form.
    NonMinimal,
    /// An indefinite-length item, or the break that ends one.
    IndefiniteLength,
    /// A header byte CBOR reserves.
    Reserved,
    /// An integer that does not fit in 64 signed bits.
    IntegerOutOfRange,
    /// A text string that is not UTF-8.
    InvalidUtf8,
    /// A floating-point number. DRISL allows 64-bit floats; the atproto data
    /// model does not, and this decoder follows atproto.
    Float,
    /// A simple value other than true, false and null.
    UnsupportedSimple,
    /// A tag other than 42.
    UnsupportedTag,
    /// A tag 42 that does not wrap a well-formed CID.
    InvalidLink,
    /// A map key that is not a text string.
    NonStringKey,
    /// Map keys out of order, or the same key twice.
    KeyOrder,
    /// Arrays and maps nested more than [`MAX_DEPTH`] deep.
    DepthExceeded,
    /// A typed read found a different kind of item.
    UnexpectedType,
}

/// A decoding failure and where in the input it was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error {
    /// What went wrong.
    pub kind: ErrorKind,
    /// Byte offset of the item that caused it.
    pub offset: usize,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            ErrorKind::UnexpectedEnd => "input ends early",
            ErrorKind::TrailingBytes => "bytes after the end of the object",
            ErrorKind::NonMinimal => "integer or length not in shortest form",
            ErrorKind::IndefiniteLength => "indefinite-length item",
            ErrorKind::Reserved => "reserved header byte",
            ErrorKind::IntegerOutOfRange => "integer does not fit in 64 signed bits",
            ErrorKind::InvalidUtf8 => "text is not UTF-8",
            ErrorKind::Float => "floating-point number",
            ErrorKind::UnsupportedSimple => "simple value other than true, false or null",
            ErrorKind::UnsupportedTag => "tag other than 42",
            ErrorKind::InvalidLink => "tag 42 does not hold a valid CID",
            ErrorKind::NonStringKey => "map key is not a string",
            ErrorKind::KeyOrder => "map keys out of order or repeated",
            ErrorKind::DepthExceeded => "nested too deeply",
            ErrorKind::UnexpectedType => "item is not of the expected type",
        };
        write!(f, "{what} at byte {}", self.offset)
    }
}

impl core::error::Error for Error {}

/// A link as found in the data: the bytes of a CID, checked for shape but not
/// limited to the one form atproto blesses.
///
/// Records may link to things by other hashes, so this keeps the bytes as
/// they are. Use [`Link::to_cid`] where the narrow form is required.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Link<'a>(&'a [u8]);

impl<'a> Link<'a> {
    /// Checks that `bytes` are a version 1 CID: a version, a content type, a
    /// hash type and a hash length, each a varint, then exactly that many
    /// bytes of digest.
    pub fn new(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() > MAX_LINK_LEN {
            return None;
        }
        let (version, n) = varint::read(bytes)?;
        if version != 1 {
            return None;
        }
        let rest = bytes.get(n..)?;
        let (_codec, n) = varint::read(rest)?;
        let rest = rest.get(n..)?;
        let (_hash, n) = varint::read(rest)?;
        let rest = rest.get(n..)?;
        let (len, n) = varint::read(rest)?;
        let digest = rest.get(n..)?;
        if u64::try_from(digest.len()).ok()? != len {
            return None;
        }
        Some(Link(bytes))
    }

    /// The CID's bytes.
    pub fn as_bytes(&self) -> &'a [u8] {
        self.0
    }

    /// Converts to the narrow form, if this link is in it.
    pub fn to_cid(&self) -> Result<Cid, CidError> {
        Cid::from_bytes(self.0)
    }
}

impl<'a> From<&'a Cid> for Link<'a> {
    fn from(cid: &'a Cid) -> Self {
        Link(cid.as_bytes())
    }
}

/// One item read from the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item<'a> {
    /// Null.
    Null,
    /// True or false.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A byte string, borrowed from the input.
    Bytes(&'a [u8]),
    /// A text string, borrowed from the input.
    Text(&'a str),
    /// A link.
    Link(Link<'a>),
    /// The start of an array of this many items, which follow.
    Array(usize),
    /// The start of a map of this many entries. Each entry follows as a key,
    /// always text, then a value.
    Map(usize),
}

#[derive(Clone, Copy)]
struct Frame<'a> {
    /// Items still to come: elements of an array, or keys and values of a map.
    remaining: usize,
    is_map: bool,
    prev_key: Option<&'a [u8]>,
}

const NO_FRAME: Frame<'static> = Frame {
    remaining: 0,
    is_map: false,
    prev_key: None,
};

/// Reads one DRISL object, item by item, without copying or allocating.
///
/// The decoder is strict by construction. Whatever order the caller pulls
/// items in, it refuses anything that is not the one canonical encoding:
/// lengths and integers must be in their shortest form, map keys must be text
/// and in order, nothing may be indefinite, and only tag 42 is allowed. If a
/// buffer decodes to the end without error, encoding the same data again gives
/// the same bytes.
///
/// It also refuses floats, which DRISL permits and atproto does not.
#[derive(Clone)]
pub struct Decoder<'a> {
    buf: &'a [u8],
    pos: usize,
    stack: [Frame<'a>; MAX_DEPTH],
    depth: usize,
    done: bool,
}

/// The canonical order for map keys: shorter first, then byte by byte.
pub(crate) fn key_less(a: &[u8], b: &[u8]) -> bool {
    (a.len(), a) < (b.len(), b)
}

impl<'a> Decoder<'a> {
    /// Starts decoding `buf`, which should hold exactly one object.
    pub fn new(buf: &'a [u8]) -> Self {
        Decoder {
            buf,
            pos: 0,
            stack: [NO_FRAME; MAX_DEPTH],
            depth: 0,
            done: false,
        }
    }

    /// The byte offset of the next item.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Whether the object has been read to its end.
    pub fn is_done(&self) -> bool {
        self.done
    }

    fn err(&self, kind: ErrorKind, offset: usize) -> Error {
        Error { kind, offset }
    }

    fn take(&mut self, n: usize, start: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n);
        let slice = end.and_then(|end| self.buf.get(self.pos..end));
        match (slice, end) {
            (Some(slice), Some(end)) => {
                self.pos = end;
                Ok(slice)
            }
            _ => Err(self.err(ErrorKind::UnexpectedEnd, start)),
        }
    }

    fn byte(&mut self, start: usize) -> Result<u8, Error> {
        let [b] = self.array::<1>(start)?;
        Ok(b)
    }

    fn array<const N: usize>(&mut self, start: usize) -> Result<[u8; N], Error> {
        let slice = self.take(N, start)?;
        <[u8; N]>::try_from(slice).map_err(|_| self.err(ErrorKind::UnexpectedEnd, start))
    }

    /// The argument that follows a header byte, in its shortest form.
    fn argument(&mut self, info: u8, start: usize) -> Result<u64, Error> {
        let (value, floor) = match info {
            0..=23 => return Ok(u64::from(info)),
            24 => (u64::from(self.byte(start)?), 24),
            25 => (u64::from(u16::from_be_bytes(self.array(start)?)), 1 << 8),
            26 => (u64::from(u32::from_be_bytes(self.array(start)?)), 1 << 16),
            27 => (u64::from_be_bytes(self.array(start)?), 1 << 32),
            28..=30 => return Err(self.err(ErrorKind::Reserved, start)),
            _ => return Err(self.err(ErrorKind::IndefiniteLength, start)),
        };
        if value < floor {
            return Err(self.err(ErrorKind::NonMinimal, start));
        }
        Ok(value)
    }

    /// A length, checked against what is left of the input. `unit` is the
    /// fewest bytes each counted thing can take.
    fn length(&mut self, info: u8, unit: usize, start: usize) -> Result<usize, Error> {
        let n = self.argument(info, start)?;
        let left = self.buf.len().saturating_sub(self.pos);
        match usize::try_from(n) {
            Ok(n) if n.checked_mul(unit).is_some_and(|need| need <= left) => Ok(n),
            _ => Err(self.err(ErrorKind::UnexpectedEnd, start)),
        }
    }

    /// Reads one item's bytes without touching the container stack.
    fn read_item(&mut self, start: usize) -> Result<Item<'a>, Error> {
        let head = self.byte(start)?;
        let (major, info) = (head >> 5, head & 0x1f);
        match major {
            0 => {
                let v = self.argument(info, start)?;
                i64::try_from(v)
                    .map(Item::Int)
                    .map_err(|_| self.err(ErrorKind::IntegerOutOfRange, start))
            }
            1 => {
                let v = self.argument(info, start)?;
                // CBOR stores -1 - v. With v at most i64::MAX this cannot overflow.
                i64::try_from(v)
                    .map(|v| Item::Int(-1 - v))
                    .map_err(|_| self.err(ErrorKind::IntegerOutOfRange, start))
            }
            2 => {
                let n = self.length(info, 1, start)?;
                Ok(Item::Bytes(self.take(n, start)?))
            }
            3 => {
                let n = self.length(info, 1, start)?;
                let bytes = self.take(n, start)?;
                core::str::from_utf8(bytes)
                    .map(Item::Text)
                    .map_err(|_| self.err(ErrorKind::InvalidUtf8, start))
            }
            4 => Ok(Item::Array(self.length(info, 1, start)?)),
            5 => Ok(Item::Map(self.length(info, 2, start)?)),
            6 => {
                if self.argument(info, start)? != 42 {
                    return Err(self.err(ErrorKind::UnsupportedTag, start));
                }
                let inner = self.byte(start)?;
                if inner >> 5 != 2 {
                    return Err(self.err(ErrorKind::InvalidLink, start));
                }
                let n = self.length(inner & 0x1f, 1, start)?;
                let bytes = self.take(n, start)?;
                // The CID is stored behind one zero byte, for historical reasons.
                match bytes.split_first() {
                    Some((0, cid)) => Link::new(cid)
                        .map(Item::Link)
                        .ok_or_else(|| self.err(ErrorKind::InvalidLink, start)),
                    _ => Err(self.err(ErrorKind::InvalidLink, start)),
                }
            }
            _ => match info {
                20 => Ok(Item::Bool(false)),
                21 => Ok(Item::Bool(true)),
                22 => Ok(Item::Null),
                25..=27 => Err(self.err(ErrorKind::Float, start)),
                28..=30 => Err(self.err(ErrorKind::Reserved, start)),
                31 => Err(self.err(ErrorKind::IndefiniteLength, start)),
                _ => Err(self.err(ErrorKind::UnsupportedSimple, start)),
            },
        }
    }

    fn top(&mut self) -> Option<&mut Frame<'a>> {
        let i = self.depth.checked_sub(1)?;
        self.stack.get_mut(i)
    }

    /// Reads the next item.
    ///
    /// For an array or a map this returns the header; the contents follow as
    /// further items. Once the whole object has been read, any further call
    /// is an error.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Item<'a>, Error> {
        let start = self.pos;
        if self.done {
            let kind = if start < self.buf.len() {
                ErrorKind::TrailingBytes
            } else {
                ErrorKind::UnexpectedEnd
            };
            return Err(self.err(kind, start));
        }
        let item = self.read_item(start)?;

        // Account for the item in the container it sits in.
        if let Some(frame) = self.top() {
            if frame.is_map && frame.remaining % 2 == 0 {
                let Item::Text(key) = item else {
                    return Err(Error {
                        kind: ErrorKind::NonStringKey,
                        offset: start,
                    });
                };
                let key = key.as_bytes();
                if frame.prev_key.is_some_and(|prev| !key_less(prev, key)) {
                    return Err(Error {
                        kind: ErrorKind::KeyOrder,
                        offset: start,
                    });
                }
                frame.prev_key = Some(key);
            }
            frame.remaining = frame.remaining.saturating_sub(1);
        }

        // Open a new container. An empty one counts towards the depth limit
        // but has nothing to track.
        let opened = match item {
            Item::Array(n) => Some((n, false)),
            // `length` checked that two bytes per entry fit in the input, so
            // doubling cannot overflow.
            Item::Map(n) => Some((n.saturating_mul(2), true)),
            _ => None,
        };
        if let Some((remaining, is_map)) = opened {
            let Some(slot) = self.stack.get_mut(self.depth) else {
                return Err(self.err(ErrorKind::DepthExceeded, start));
            };
            if remaining > 0 {
                *slot = Frame {
                    remaining,
                    is_map,
                    prev_key: None,
                };
                self.depth += 1;
            }
        }

        // Close every container that is now complete.
        while self.top().is_some_and(|f| f.remaining == 0) {
            self.depth -= 1;
        }
        if self.depth == 0 {
            self.done = true;
        }
        Ok(item)
    }

    /// Reads one whole item, including anything nested inside it, and returns
    /// its bytes. Everything skipped is still checked.
    pub fn skip(&mut self) -> Result<&'a [u8], Error> {
        let start = self.pos;
        let outer = self.depth;
        self.next()?;
        while self.depth > outer {
            self.next()?;
        }
        self.buf
            .get(start..self.pos)
            .ok_or_else(|| self.err(ErrorKind::UnexpectedEnd, start))
    }

    /// Confirms the object was read to its end and nothing follows it.
    pub fn finish(self) -> Result<(), Error> {
        if !self.done {
            return Err(self.err(ErrorKind::UnexpectedEnd, self.pos));
        }
        if self.pos != self.buf.len() {
            return Err(self.err(ErrorKind::TrailingBytes, self.pos));
        }
        Ok(())
    }

    fn typed<T>(&mut self, pick: impl FnOnce(Item<'a>) -> Option<T>) -> Result<T, Error> {
        let start = self.pos;
        let item = self.next()?;
        pick(item).ok_or(Error {
            kind: ErrorKind::UnexpectedType,
            offset: start,
        })
    }

    /// Reads a null.
    pub fn null(&mut self) -> Result<(), Error> {
        self.typed(|i| matches!(i, Item::Null).then_some(()))
    }

    /// Reads a boolean.
    pub fn bool(&mut self) -> Result<bool, Error> {
        self.typed(|i| match i {
            Item::Bool(b) => Some(b),
            _ => None,
        })
    }

    /// Reads an integer.
    pub fn int(&mut self) -> Result<i64, Error> {
        self.typed(|i| match i {
            Item::Int(v) => Some(v),
            _ => None,
        })
    }

    /// Reads a byte string.
    pub fn bytes(&mut self) -> Result<&'a [u8], Error> {
        self.typed(|i| match i {
            Item::Bytes(b) => Some(b),
            _ => None,
        })
    }

    /// Reads a text string. Map keys are read with this too.
    pub fn text(&mut self) -> Result<&'a str, Error> {
        self.typed(|i| match i {
            Item::Text(s) => Some(s),
            _ => None,
        })
    }

    /// Reads a link of any kind.
    pub fn link(&mut self) -> Result<Link<'a>, Error> {
        self.typed(|i| match i {
            Item::Link(l) => Some(l),
            _ => None,
        })
    }

    /// Reads a link that must be a CID in the narrow form.
    pub fn cid(&mut self) -> Result<Cid, Error> {
        let start = self.pos;
        self.link()?.to_cid().map_err(|_| Error {
            kind: ErrorKind::InvalidLink,
            offset: start,
        })
    }

    /// Reads either a null or a CID in the narrow form.
    pub fn cid_or_null(&mut self) -> Result<Option<Cid>, Error> {
        let start = self.pos;
        match self.next()? {
            Item::Null => Ok(None),
            Item::Link(l) => l.to_cid().map(Some).map_err(|_| Error {
                kind: ErrorKind::InvalidLink,
                offset: start,
            }),
            _ => Err(Error {
                kind: ErrorKind::UnexpectedType,
                offset: start,
            }),
        }
    }

    /// Reads the start of an array and returns how many items follow.
    pub fn array_len(&mut self) -> Result<usize, Error> {
        self.typed(|i| match i {
            Item::Array(n) => Some(n),
            _ => None,
        })
    }

    /// Reads the start of a map and returns how many entries follow.
    pub fn map_len(&mut self) -> Result<usize, Error> {
        self.typed(|i| match i {
            Item::Map(n) => Some(n),
            _ => None,
        })
    }
}

/// Checks that `buf` holds exactly one well-formed object and nothing else.
pub fn validate(buf: &[u8]) -> Result<(), Error> {
    let mut d = Decoder::new(buf);
    while !d.is_done() {
        d.next()?;
    }
    d.finish()
}
