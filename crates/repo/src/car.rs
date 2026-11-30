//! CAR files: a header, then blocks, each named by its CID.

use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Cid, CidError, Decoder, Encoder, Error as DrislError, Item, varint};

/// Why some bytes are not a valid CAR file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarError {
    /// A length prefix that is not a valid varint, or the input ends before
    /// the bytes it promises.
    Truncated,
    /// The header is empty or is not canonical DRISL.
    Header(DrislError),
    /// The header is not a map with `version` set to 1 and a `roots` array of
    /// CIDs.
    HeaderFields,
    /// A block shorter than a CID.
    BlockTooShort,
    /// A block named by a CID that is not in the form atproto uses.
    Cid(CidError),
    /// A section longer than the reader was told to accept.
    TooLarge,
    /// More input after the reader has already failed.
    Failed,
}

impl fmt::Display for CarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CarError::Truncated => f.write_str("CAR file ends early or has a bad length"),
            CarError::Header(e) => write!(f, "CAR header: {e}"),
            CarError::HeaderFields => f.write_str("CAR header lacks version 1 or a list of roots"),
            CarError::BlockTooShort => f.write_str("CAR block is shorter than a CID"),
            CarError::Cid(e) => write!(f, "CAR block: {e}"),
            CarError::TooLarge => f.write_str("CAR section is larger than allowed"),
            CarError::Failed => f.write_str("CAR reader has already failed"),
        }
    }
}

impl core::error::Error for CarError {}

/// Takes one length-prefixed section off the front of `buf`.
fn section<'a>(buf: &mut &'a [u8]) -> Result<&'a [u8], CarError> {
    let (len, n) = varint::read(buf).ok_or(CarError::Truncated)?;
    let len = usize::try_from(len).map_err(|_| CarError::Truncated)?;
    let rest = buf.get(n..).ok_or(CarError::Truncated)?;
    let body = rest.get(..len).ok_or(CarError::Truncated)?;
    *buf = rest.get(len..).ok_or(CarError::Truncated)?;
    Ok(body)
}

/// Reads the header section: a map with `version` set to 1 and a list of
/// roots.
fn parse_header(header: &[u8]) -> Result<Vec<Cid>, CarError> {
    if header.is_empty() {
        return Err(CarError::HeaderFields);
    }
    let mut d = Decoder::new(header);
    let entries = d.map_len().map_err(CarError::Header)?;
    let mut roots: Option<Vec<Cid>> = None;
    let mut version_ok = false;
    for _ in 0..entries {
        match d.text().map_err(CarError::Header)? {
            "roots" => {
                let count = d.array_len().map_err(|_| CarError::HeaderFields)?;
                // `count` is only what the header claims. One root is the
                // usual case; more are read as they come.
                let mut list = Vec::with_capacity(count.min(4));
                for _ in 0..count {
                    list.push(d.cid().map_err(|_| CarError::HeaderFields)?);
                }
                roots = Some(list);
            }
            "version" => {
                version_ok = matches!(d.next().map_err(CarError::Header)?, Item::Int(1));
            }
            // The header may carry other metadata. It is checked and ignored.
            _ => {
                d.skip().map_err(CarError::Header)?;
            }
        }
    }
    d.finish().map_err(CarError::Header)?;
    match roots {
        Some(roots) if version_ok => Ok(roots),
        _ => Err(CarError::HeaderFields),
    }
}

/// Splits a block section into the CID that names it and its bytes.
fn split_block(block: &[u8]) -> Result<(Cid, &[u8]), CarError> {
    let Some((cid, data)) = block.split_at_checked(Cid::LEN) else {
        return Err(CarError::BlockTooShort);
    };
    Cid::from_bytes(cid)
        .map(|cid| (cid, data))
        .map_err(CarError::Cid)
}

/// Reads a CAR file held in memory, block by block, without copying.
///
/// Blocks come out in file order. The reader does not check that a block's
/// bytes match its CID; call [`Cid::matches`] on anything not yet trusted.
#[derive(Debug, Clone)]
pub struct CarReader<'a> {
    roots: Vec<Cid>,
    rest: &'a [u8],
}

impl<'a> CarReader<'a> {
    /// Reads the header of the CAR file in `buf`.
    pub fn new(mut buf: &'a [u8]) -> Result<CarReader<'a>, CarError> {
        let roots = parse_header(section(&mut buf)?)?;
        Ok(CarReader { roots, rest: buf })
    }

    /// The roots listed in the header. For a repo export the first is the
    /// commit.
    pub fn roots(&self) -> &[Cid] {
        &self.roots
    }
}

impl<'a> Iterator for CarReader<'a> {
    type Item = Result<(Cid, &'a [u8]), CarError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let block = match section(&mut self.rest) {
            Ok(block) => block,
            Err(e) => {
                // Stop after the first error.
                self.rest = &[];
                return Some(Err(e));
            }
        };
        let split = split_block(block);
        if split.is_err() {
            self.rest = &[];
        }
        Some(split)
    }
}

/// Appends a CAR header naming one root to `out`.
pub fn write_header(out: &mut Vec<u8>, root: &Cid) {
    let mut header = Vec::with_capacity(64);
    Encoder::new(&mut header)
        .map(2)
        .text("roots")
        .array(1)
        .cid(root)
        .text("version")
        .int(1);
    // A header is a few dozen bytes, far below the varint limit.
    varint::write(header.len() as u64, out);
    out.extend_from_slice(&header);
}

/// Appends one block to `out`.
///
/// Returns `false`, writing nothing, if the block is too large for a length
/// prefix. No real block comes anywhere near that.
pub fn write_block(out: &mut Vec<u8>, cid: &Cid, data: &[u8]) -> bool {
    let Some(len) = data
        .len()
        .checked_add(Cid::LEN)
        .and_then(|l| u64::try_from(l).ok())
    else {
        return false;
    };
    if !varint::write(len, out) {
        return false;
    }
    out.extend_from_slice(cid.as_bytes());
    out.extend_from_slice(data);
    true
}

/// One thing found in a CAR stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarItem<'a> {
    /// The header, which comes first and once.
    Header {
        /// The roots it lists. For a repo export the first is the commit.
        roots: &'a [Cid],
    },
    /// A block.
    Block {
        /// The CID that names it. Not yet checked against the bytes.
        cid: Cid,
        /// Its bytes.
        data: &'a [u8],
    },
}

/// Why [`CarStream::push`] stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarStreamError<E> {
    /// The input is not a valid CAR file.
    Car(CarError),
    /// The caller's handler refused an item.
    Handler(E),
}

/// Reads a CAR file that arrives in pieces, such as the body of a request.
///
/// Feed it input with [`CarStream::push`] as it comes; it calls back with the
/// header and then each block as soon as the whole of it has arrived. It
/// holds on to no more than one unfinished section, and refuses a section
/// longer than the limit it was built with before buffering it, so memory use
/// does not depend on the size of the file.
#[derive(Debug)]
pub struct CarStream {
    pending: Vec<u8>,
    max_section: usize,
    seen_header: bool,
    failed: bool,
}

impl CarStream {
    /// A reader that accepts sections of up to `max_section` bytes. A section
    /// is a block's CID and bytes together, or the header.
    pub fn new(max_section: usize) -> CarStream {
        CarStream {
            pending: Vec::new(),
            max_section,
            seen_header: false,
            failed: false,
        }
    }

    /// Reads one whole section off the front of `buf` if all of it is there.
    /// Returns the section and how many bytes it and its length prefix took.
    fn whole_section<'b>(&self, buf: &'b [u8]) -> Result<Option<(&'b [u8], usize)>, CarError> {
        let Some((len, n)) = varint::read(buf) else {
            // Either the length is not all here yet, or it never will be
            // valid. Nine bytes are enough to tell.
            return if buf.len() >= varint::MAX_LEN {
                Err(CarError::Truncated)
            } else {
                Ok(None)
            };
        };
        let len = usize::try_from(len).map_err(|_| CarError::TooLarge)?;
        if len > self.max_section {
            return Err(CarError::TooLarge);
        }
        let end = n.checked_add(len).ok_or(CarError::TooLarge)?;
        Ok(buf.get(n..end).map(|body| (body, end)))
    }

    /// Takes the next piece of input and calls `on` for each item completed.
    ///
    /// After any error the reader refuses further input.
    pub fn push<E>(
        &mut self,
        input: &[u8],
        mut on: impl FnMut(CarItem<'_>) -> Result<(), E>,
    ) -> Result<(), CarStreamError<E>> {
        if self.failed {
            return Err(CarStreamError::Car(CarError::Failed));
        }
        self.failed = true;
        // Work on what was left over from last time with the new input after
        // it. The leftover is at most one unfinished section.
        self.pending.extend_from_slice(input);
        let mut pending = core::mem::take(&mut self.pending);
        let mut at = 0;
        loop {
            let rest = pending.get(at..).unwrap_or_default();
            let Some((body, used)) = self.whole_section(rest).map_err(CarStreamError::Car)? else {
                break;
            };
            if self.seen_header {
                let (cid, data) = split_block(body).map_err(CarStreamError::Car)?;
                on(CarItem::Block { cid, data }).map_err(CarStreamError::Handler)?;
            } else {
                let roots = parse_header(body).map_err(CarStreamError::Car)?;
                on(CarItem::Header { roots: &roots }).map_err(CarStreamError::Handler)?;
                self.seen_header = true;
            }
            at += used;
        }
        pending.drain(..at);
        self.pending = pending;
        self.failed = false;
        Ok(())
    }

    /// Call when the input has ended. Fails if it ended before the header or
    /// part way through a section.
    pub fn finish(&self) -> Result<(), CarError> {
        if self.failed {
            return Err(CarError::Failed);
        }
        if !self.seen_header || !self.pending.is_empty() {
            return Err(CarError::Truncated);
        }
        Ok(())
    }
}
