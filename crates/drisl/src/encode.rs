//! A DRISL encoder.

use crate::cid::Cid;
use crate::decode::Link;
use alloc::vec::Vec;

/// Appends DRISL items to a byte buffer.
///
/// Integers and lengths always come out in their shortest form. The one rule
/// the encoder cannot enforce for you is the order of map keys: write them
/// shorter first, then byte by byte. [`crate::Value`] does this itself, and
/// the typed encoders in the other crates know their own field order. Every
/// one of them is tested by decoding its output with the strict decoder.
pub struct Encoder<'b> {
    out: &'b mut Vec<u8>,
}

impl<'b> Encoder<'b> {
    /// Starts appending to `out`.
    pub fn new(out: &'b mut Vec<u8>) -> Self {
        Encoder { out }
    }

    fn head(&mut self, major: u8, arg: u64) {
        let major = major << 5;
        // Each cast below is guarded by the range in its match arm.
        match arg {
            0..=23 => self.out.push(major | arg as u8),
            24..=0xff => self.out.extend_from_slice(&[major | 24, arg as u8]),
            0x100..=0xffff => {
                self.out.push(major | 25);
                self.out.extend_from_slice(&(arg as u16).to_be_bytes());
            }
            0x1_0000..=0xffff_ffff => {
                self.out.push(major | 26);
                self.out.extend_from_slice(&(arg as u32).to_be_bytes());
            }
            _ => {
                self.out.push(major | 27);
                self.out.extend_from_slice(&arg.to_be_bytes());
            }
        }
    }

    fn len_head(&mut self, major: u8, len: usize) {
        // usize is at most 64 bits on every target Rust supports.
        self.head(major, len as u64);
    }

    /// Writes a null.
    pub fn null(&mut self) -> &mut Self {
        self.out.push(0xf6);
        self
    }

    /// Writes a boolean.
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.out.push(if v { 0xf5 } else { 0xf4 });
        self
    }

    /// Writes an integer.
    pub fn int(&mut self, v: i64) -> &mut Self {
        if v >= 0 {
            self.head(0, v.unsigned_abs());
        } else {
            // CBOR stores a negative number n as -1 - n.
            self.head(1, v.unsigned_abs() - 1);
        }
        self
    }

    /// Writes a byte string.
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.len_head(2, v.len());
        self.out.extend_from_slice(v);
        self
    }

    /// Writes a text string. Map keys are written with this too.
    pub fn text(&mut self, v: &str) -> &mut Self {
        self.len_head(3, v.len());
        self.out.extend_from_slice(v.as_bytes());
        self
    }

    /// Writes a link.
    pub fn link(&mut self, v: Link<'_>) -> &mut Self {
        let cid = v.as_bytes();
        self.head(6, 42);
        self.len_head(2, cid.len() + 1);
        self.out.push(0);
        self.out.extend_from_slice(cid);
        self
    }

    /// Writes a link to `cid`.
    pub fn cid(&mut self, cid: &Cid) -> &mut Self {
        self.link(Link::from(cid))
    }

    /// Writes a link to `cid`, or a null if there is none.
    pub fn cid_or_null(&mut self, cid: Option<&Cid>) -> &mut Self {
        match cid {
            Some(cid) => self.cid(cid),
            None => self.null(),
        }
    }

    /// Starts an array. Exactly `len` items must follow.
    pub fn array(&mut self, len: usize) -> &mut Self {
        self.len_head(4, len);
        self
    }

    /// Starts a map. Exactly `len` entries must follow, each a text key then
    /// a value, with the keys in canonical order.
    pub fn map(&mut self, len: usize) -> &mut Self {
        self.len_head(5, len);
        self
    }
}
