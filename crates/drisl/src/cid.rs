//! Content identifiers.

use core::fmt;
use sha2::{Digest, Sha256};

/// What a CID points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    /// Arbitrary bytes, such as a blob.
    Raw,
    /// A DRISL object. IPLD calls the same number dag-cbor.
    Drisl,
}

impl Codec {
    /// The one-byte code that goes in the CID.
    pub const fn code(self) -> u8 {
        match self {
            Codec::Raw => 0x55,
            Codec::Drisl => 0x71,
        }
    }
}

const VERSION: u8 = 0x01;
const SHA2_256: u8 = 0x12;
const DIGEST_LEN: u8 = 0x20;

/// Why some bytes or a string are not a CID in the form atproto uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CidError {
    /// Not 36 bytes, or not 59 characters.
    Length,
    /// The version is not 1.
    Version,
    /// The content type is neither raw nor DRISL.
    Codec,
    /// The hash is not SHA-256.
    HashType,
    /// The hash is not 32 bytes long.
    HashLength,
    /// The string does not start with `b`, or is not lowercase base32.
    Encoding,
}

impl fmt::Display for CidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CidError::Length => "wrong length for a CID",
            CidError::Version => "CID version is not 1",
            CidError::Codec => "CID content type is neither raw nor DRISL",
            CidError::HashType => "CID hash is not SHA-256",
            CidError::HashLength => "CID hash is not 32 bytes",
            CidError::Encoding => "CID string is not lowercase base32 with a 'b' prefix",
        })
    }
}

impl core::error::Error for CidError {}

/// A content identifier in the one form atproto blesses and DASL specifies:
/// version 1, raw or DRISL content, SHA-256. Always 36 bytes, and 59
/// characters as a string.
///
/// Links inside records may carry other kinds of CID; those are handled as
/// [`crate::Link`]. This type is for the repo's own structure, where the
/// narrow form is required.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cid([u8; Cid::LEN]);

impl Cid {
    /// Length in bytes.
    pub const LEN: usize = 36;
    /// Length of the string form in characters.
    pub const STR_LEN: usize = 59;

    /// Builds a CID from a content type and a SHA-256 digest.
    pub fn from_digest(codec: Codec, digest: &[u8; 32]) -> Cid {
        let mut out = [0u8; Self::LEN];
        let (head, tail) = out.split_at_mut(4);
        head.copy_from_slice(&[VERSION, codec.code(), SHA2_256, DIGEST_LEN]);
        tail.copy_from_slice(digest);
        Cid(out)
    }

    /// The CID of a DRISL object: hashes `data`.
    pub fn of_drisl(data: &[u8]) -> Cid {
        Self::from_digest(Codec::Drisl, &Sha256::digest(data).into())
    }

    /// The CID of raw bytes: hashes `data`.
    pub fn of_raw(data: &[u8]) -> Cid {
        Self::from_digest(Codec::Raw, &Sha256::digest(data).into())
    }

    /// Whether `data` hashes to this CID.
    pub fn matches(&self, data: &[u8]) -> bool {
        let digest: [u8; 32] = Sha256::digest(data).into();
        self.digest() == digest.as_slice()
    }

    /// Parses the 36-byte binary form.
    pub fn from_bytes(bytes: &[u8]) -> Result<Cid, CidError> {
        let Ok(arr) = <[u8; Self::LEN]>::try_from(bytes) else {
            return Err(CidError::Length);
        };
        let [version, codec, hash, len, ..] = arr;
        if version != VERSION {
            return Err(CidError::Version);
        }
        if codec != Codec::Raw.code() && codec != Codec::Drisl.code() {
            return Err(CidError::Codec);
        }
        if hash != SHA2_256 {
            return Err(CidError::HashType);
        }
        if len != DIGEST_LEN {
            return Err(CidError::HashLength);
        }
        Ok(Cid(arr))
    }

    /// The binary form.
    pub fn as_bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }

    /// What the CID points at.
    pub fn codec(&self) -> Codec {
        let [_, codec, ..] = self.0;
        if codec == Codec::Raw.code() {
            Codec::Raw
        } else {
            Codec::Drisl
        }
    }

    /// The SHA-256 digest: 32 bytes.
    pub fn digest(&self) -> &[u8] {
        let (_, digest) = self.0.split_at(4);
        digest
    }

    /// Parses the string form: `b` followed by lowercase base32, no padding.
    pub fn parse(s: &str) -> Result<Cid, CidError> {
        let b = s.as_bytes();
        if b.len() != Self::STR_LEN {
            return Err(CidError::Length);
        }
        let Some((b'b', digits)) = b.split_first() else {
            return Err(CidError::Encoding);
        };
        let mut out = [0u8; Self::LEN];
        let mut slots = out.iter_mut();
        let mut acc: u32 = 0;
        let mut bits: u32 = 0;
        for c in digits {
            let v = match c {
                b'a'..=b'z' => c - b'a',
                b'2'..=b'7' => c - b'2' + 26,
                _ => return Err(CidError::Encoding),
            };
            acc = (acc << 5) | u32::from(v);
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                if let Some(slot) = slots.next() {
                    // Truncation is the point: keep the eight bits just completed.
                    *slot = (acc >> bits) as u8;
                }
                acc &= (1 << bits) - 1;
            }
        }
        // 58 characters carry 290 bits and the CID uses 288. The two left
        // over must be zero, or two strings would name the same CID.
        if acc != 0 {
            return Err(CidError::Encoding);
        }
        Self::from_bytes(&out)
    }

    /// The string form, as ASCII bytes.
    pub fn to_str_bytes(&self) -> [u8; Self::STR_LEN] {
        const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
        let mut out = [b'a'; Self::STR_LEN];
        let mut slots = out.iter_mut();
        if let Some(first) = slots.next() {
            *first = b'b';
        }
        let mut acc: u32 = 0;
        let mut bits: u32 = 0;
        let mut put = |v: u32| {
            if let (Some(slot), Some(c)) = (slots.next(), ALPHABET.get((v & 31) as usize)) {
                *slot = *c;
            }
        };
        for byte in self.0 {
            acc = (acc << 8) | u32::from(byte);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                put(acc >> bits);
            }
            acc &= (1 << bits) - 1;
        }
        if bits > 0 {
            put(acc << (5 - bits));
        }
        out
    }
}

impl fmt::Display for Cid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.to_str_bytes() {
            fmt::Write::write_char(f, char::from(b))?;
        }
        Ok(())
    }
}

impl fmt::Debug for Cid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// SHA-256 of `data`. The repo tree uses this to place keys.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Hashes content that arrives in pieces, such as a blob being uploaded, so
/// the whole of it never has to sit in memory.
#[derive(Clone, Default)]
pub struct CidHasher(Sha256);

impl CidHasher {
    /// Starts a new hash.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the next piece.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// Finishes, giving the CID of everything added.
    pub fn finish(self, codec: Codec) -> Cid {
        Cid::from_digest(codec, &self.0.finalize().into())
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::string::{String, ToString};

    // {"hello": "world"} in DRISL, and its CID as given by the atproto docs
    // and other implementations.
    const HELLO: &[u8] = b"\xa1ehelloeworld";

    #[test]
    fn string_round_trip() {
        let cid = Cid::of_drisl(HELLO);
        let s = cid.to_string();
        assert_eq!(s.len(), Cid::STR_LEN);
        assert!(s.starts_with("bafyrei"));
        assert_eq!(Cid::parse(&s).unwrap(), cid);
        assert!(Cid::of_raw(HELLO).to_string().starts_with("bafkrei"));
    }

    #[test]
    fn empty_input_digest() {
        // SHA-256 of nothing, a known answer.
        let cid = Cid::of_raw(b"");
        assert_eq!(
            cid.to_string(),
            "bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku"
        );
        assert!(cid.matches(b""));
        assert!(!cid.matches(b"x"));
    }

    #[test]
    fn hasher_matches_one_shot() {
        let mut h = CidHasher::new();
        h.update(b"\xa1ehello");
        h.update(b"eworld");
        assert_eq!(h.finish(Codec::Drisl), Cid::of_drisl(HELLO));
    }

    #[test]
    fn refuses_other_forms() {
        let good = *Cid::of_drisl(HELLO).as_bytes();
        assert_eq!(Cid::from_bytes(&good[..35]), Err(CidError::Length));
        let mut b = good;
        b[0] = 0;
        assert_eq!(Cid::from_bytes(&b), Err(CidError::Version));
        let mut b = good;
        b[1] = 0x70; // dag-pb
        assert_eq!(Cid::from_bytes(&b), Err(CidError::Codec));
        let mut b = good;
        b[2] = 0x13; // sha2-512
        assert_eq!(Cid::from_bytes(&b), Err(CidError::HashType));
        let mut b = good;
        b[3] = 0x1f;
        assert_eq!(Cid::from_bytes(&b), Err(CidError::HashLength));
    }

    #[test]
    fn refuses_bad_strings() {
        let s = Cid::of_drisl(HELLO).to_string();
        assert_eq!(Cid::parse(&s.to_uppercase()), Err(CidError::Encoding));
        assert_eq!(Cid::parse(&s[1..]), Err(CidError::Length));
        let mut z = String::from("z");
        z.push_str(&s[1..]);
        assert_eq!(Cid::parse(&z), Err(CidError::Encoding));
        // Same CID with the two spare bits set: must not parse.
        let mut spare = s.clone();
        let last = spare.pop().unwrap();
        assert!(matches!(
            last,
            'a' | 'e' | 'i' | 'm' | 'q' | 'u' | 'y' | '4'
        ));
        spare.push(char::from(last as u8 + 1));
        assert_eq!(Cid::parse(&spare), Err(CidError::Encoding));
        // CIDv0 and other bases are not accepted.
        assert!(Cid::parse("QmbWqxBEKC3P8tqsKc98xmWNzrzDtRLMiMPL8wBuTGsMnR").is_err());
    }
}
