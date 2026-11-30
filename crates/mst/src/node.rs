//! One node of the tree, as it is stored.

use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Cid, Codec, Decoder, Encoder, Error as DrislError, sha256};

/// The longest key a node may hold, in bytes.
///
/// A repo path is a collection of at most 317 bytes, a slash and a record key
/// of at most 512, so 830. The limit here leaves room and still bounds what a
/// hostile node can make us buffer.
pub const MAX_KEY_LEN: usize = 1024;

/// The layer a key lives on: half the number of leading zero bits of its
/// SHA-256 hash, rounded down. Each layer up holds about a quarter as many
/// keys as the one below.
pub fn key_layer(key: &[u8]) -> u32 {
    let mut zeros = 0u32;
    for byte in sha256(key) {
        zeros += byte.leading_zeros();
        if byte != 0 {
            break;
        }
    }
    zeros / 2
}

/// How many leading bytes `a` and `b` share.
pub fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// Why some bytes are not a valid tree node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeError {
    /// The bytes are not canonical DRISL, or a field has the wrong type.
    Encoding(DrislError),
    /// The node does not have exactly the fields `e` and `l`, or an entry
    /// does not have exactly `k`, `p`, `t` and `v`.
    Fields,
    /// A link to another node that does not have the DRISL content type.
    LinkCodec,
    /// A prefix length that is negative, longer than the previous key, not
    /// zero on the first entry, or shorter than the keys really share.
    Prefix,
    /// An empty key, or one longer than [`MAX_KEY_LEN`].
    KeyLength,
    /// Keys within the node that are not strictly increasing.
    KeyOrder,
}

impl fmt::Display for NodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NodeError::Encoding(e) => write!(f, "tree node encoding: {e}"),
            NodeError::Fields => f.write_str("tree node has unexpected or missing fields"),
            NodeError::LinkCodec => f.write_str("tree node links to something that is not DRISL"),
            NodeError::Prefix => f.write_str("tree node has a wrong key prefix length"),
            NodeError::KeyLength => f.write_str("tree node has an empty or oversized key"),
            NodeError::KeyOrder => f.write_str("tree node keys are not in order"),
        }
    }
}

impl core::error::Error for NodeError {}

impl From<DrislError> for NodeError {
    fn from(e: DrislError) -> Self {
        NodeError::Encoding(e)
    }
}

/// One key in a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The full key. On disk only the part not shared with the previous key
    /// is stored.
    pub key: Vec<u8>,
    /// The record this key maps to.
    pub value: Cid,
    /// The subtree holding keys after this one and before the next, if any.
    pub right: Option<Cid>,
}

/// A tree node in its stored form: keys, and links to the nodes below.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Node {
    /// The subtree holding keys before every key in this node, if any.
    pub left: Option<Cid>,
    /// The keys, in order.
    pub entries: Vec<Entry>,
}

fn expect_key(d: &mut Decoder<'_>, want: &str) -> Result<(), NodeError> {
    if d.text()? == want {
        Ok(())
    } else {
        Err(NodeError::Fields)
    }
}

fn node_link(d: &mut Decoder<'_>) -> Result<Option<Cid>, NodeError> {
    match d.cid_or_null()? {
        Some(cid) if cid.codec() != Codec::Drisl => Err(NodeError::LinkCodec),
        other => Ok(other),
    }
}

impl Node {
    /// Decodes a node, checking everything that can be checked from one node
    /// alone: the encoding is canonical, the fields are exactly the expected
    /// ones, keys are in order, and each prefix length is exactly what the
    /// keys share.
    ///
    /// A node that passes encodes back to the same bytes. What cannot be
    /// checked here, such as whether keys are on the right layer, is checked
    /// by [`crate::walk`].
    pub fn decode(bytes: &[u8]) -> Result<Node, NodeError> {
        let mut d = Decoder::new(bytes);
        // Canonical key order puts "e" before "l".
        if d.map_len()? != 2 {
            return Err(NodeError::Fields);
        }
        expect_key(&mut d, "e")?;
        let count = d.array_len()?;
        // The decoder has checked that `count` items fit in the input, so
        // this cannot reserve more than the input's own size allows.
        let mut entries: Vec<Entry> = Vec::with_capacity(count);
        for _ in 0..count {
            if d.map_len()? != 4 {
                return Err(NodeError::Fields);
            }
            expect_key(&mut d, "k")?;
            let suffix = d.bytes()?;
            expect_key(&mut d, "p")?;
            let prefix_len = usize::try_from(d.int()?).map_err(|_| NodeError::Prefix)?;
            expect_key(&mut d, "t")?;
            let right = node_link(&mut d)?;
            expect_key(&mut d, "v")?;
            let value = d.cid()?;

            let prev = entries.last().map(|e| e.key.as_slice()).unwrap_or_default();
            let Some(shared) = prev.get(..prefix_len) else {
                return Err(NodeError::Prefix);
            };
            let len = prefix_len.saturating_add(suffix.len());
            if len == 0 || len > MAX_KEY_LEN {
                return Err(NodeError::KeyLength);
            }
            let mut key = Vec::with_capacity(len);
            key.extend_from_slice(shared);
            key.extend_from_slice(suffix);
            if !entries.is_empty() {
                if key.as_slice() <= prev {
                    return Err(NodeError::KeyOrder);
                }
                // The prefix must be as long as it can be, or the same node
                // could be written two ways.
                if common_prefix_len(prev, &key) != prefix_len {
                    return Err(NodeError::Prefix);
                }
            }
            entries.push(Entry { key, value, right });
        }
        expect_key(&mut d, "l")?;
        let left = node_link(&mut d)?;
        d.finish()?;
        Ok(Node { left, entries })
    }

    /// Appends the node's encoding to `out`.
    ///
    /// The entries must already be in key order, as they are for any node
    /// this crate builds or decodes.
    pub fn encode(&self, out: &mut Vec<u8>) {
        let mut e = Encoder::new(out);
        e.map(2).text("e").array(self.entries.len());
        let mut prev: &[u8] = &[];
        for entry in &self.entries {
            let shared = common_prefix_len(prev, &entry.key);
            let suffix = entry.key.get(shared..).unwrap_or_default();
            e.map(4).text("k").bytes(suffix);
            // A key is at most MAX_KEY_LEN bytes, so this always fits.
            e.text("p").int(i64::try_from(shared).unwrap_or(i64::MAX));
            e.text("t").cid_or_null(entry.right.as_ref());
            e.text("v").cid(&entry.value);
            prev = &entry.key;
        }
        e.text("l").cid_or_null(self.left.as_ref());
    }

    /// Encodes the node into `buf`, replacing its contents, and returns the
    /// CID of the result.
    pub fn encode_with_cid(&self, buf: &mut Vec<u8>) -> Cid {
        buf.clear();
        self.encode(buf);
        Cid::of_drisl(buf)
    }

    /// Whether the node has neither keys nor a subtree. Only the root of an
    /// empty repo may look like this.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.left.is_none()
    }
}
