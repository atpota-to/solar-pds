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
}

impl fmt::Display for CarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CarError::Truncated => f.write_str("CAR file ends early or has a bad length"),
            CarError::Header(e) => write!(f, "CAR header: {e}"),
            CarError::HeaderFields => f.write_str("CAR header lacks version 1 or a list of roots"),
            CarError::BlockTooShort => f.write_str("CAR block is shorter than a CID"),
            CarError::Cid(e) => write!(f, "CAR block: {e}"),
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
        let header = section(&mut buf)?;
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
            Some(roots) if version_ok => Ok(CarReader { roots, rest: buf }),
            _ => Err(CarError::HeaderFields),
        }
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
        let Some((cid, data)) = block.split_at_checked(Cid::LEN) else {
            self.rest = &[];
            return Some(Err(CarError::BlockTooShort));
        };
        match Cid::from_bytes(cid) {
            Ok(cid) => Some(Ok((cid, data))),
            Err(e) => {
                self.rest = &[];
                Some(Err(CarError::Cid(e)))
            }
        }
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
