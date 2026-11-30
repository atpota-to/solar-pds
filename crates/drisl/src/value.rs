//! An owned tree of data, for when the zero-copy decoder is not convenient.

use crate::decode::{Decoder, Error, Item, Link, key_less};
use crate::encode::Encoder;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// How many array items to make room for before any have been read.
const RESERVE_ITEMS: usize = 16;

/// A map key, ordered the way DRISL orders keys: shorter first, then byte by
/// byte. A map built on this iterates in canonical order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key(pub String);

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        let (a, b) = (self.0.as_bytes(), other.0.as_bytes());
        if key_less(a, b) {
            Ordering::Less
        } else if a == b {
            Ordering::Equal
        } else {
            Ordering::Greater
        }
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl From<&str> for Key {
    fn from(s: &str) -> Self {
        Key(String::from(s))
    }
}

/// Any value in the atproto data model.
///
/// This allocates, so the hot paths use [`Decoder`] directly. It is here for
/// converting to and from JSON, and for tests.
///
/// Decoded, a value can take a few dozen times the memory of its encoding:
/// every item, however small on the wire, is a full [`Value`] in memory.
/// Limit the size of what is decoded into one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Null.
    Null,
    /// True or false.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A text string.
    Text(String),
    /// A byte string.
    Bytes(Vec<u8>),
    /// A link: the bytes of a CID.
    Link(Vec<u8>),
    /// An array.
    Array(Vec<Value>),
    /// A map.
    Map(BTreeMap<Key, Value>),
}

impl Value {
    /// Decodes one object. The input must be canonical DRISL with nothing
    /// after it.
    pub fn decode(buf: &[u8]) -> Result<Value, Error> {
        let mut d = Decoder::new(buf);
        let v = Self::read(&mut d)?;
        d.finish()?;
        Ok(v)
    }

    // Recursion is bounded: the decoder refuses nesting past MAX_DEPTH.
    fn read(d: &mut Decoder<'_>) -> Result<Value, Error> {
        Ok(match d.next()? {
            Item::Null => Value::Null,
            Item::Bool(b) => Value::Bool(b),
            Item::Int(i) => Value::Int(i),
            Item::Text(s) => Value::Text(String::from(s)),
            Item::Bytes(b) => Value::Bytes(Vec::from(b)),
            Item::Link(l) => Value::Link(Vec::from(l.as_bytes())),
            Item::Array(n) => {
                // `n` is only what the input claims, and a value in memory
                // is many times the size of the smallest one on the wire.
                // Reserve a little and let real items grow the list.
                let mut items = Vec::with_capacity(n.min(RESERVE_ITEMS));
                for _ in 0..n {
                    items.push(Self::read(d)?);
                }
                Value::Array(items)
            }
            Item::Map(n) => {
                let mut map = BTreeMap::new();
                for _ in 0..n {
                    let key = Key::from(d.text()?);
                    map.insert(key, Self::read(d)?);
                }
                Value::Map(map)
            }
        })
    }

    /// Appends the canonical encoding to `out`.
    ///
    /// Returns `false`, leaving `out` as it was, if the value holds a link
    /// whose bytes are not a well-formed CID.
    pub fn encode(&self, out: &mut Vec<u8>) -> bool {
        let start = out.len();
        let ok = self.write(&mut Encoder::new(out));
        if !ok {
            out.truncate(start);
        }
        ok
    }

    fn write(&self, e: &mut Encoder<'_>) -> bool {
        match self {
            Value::Null => {
                e.null();
            }
            Value::Bool(b) => {
                e.bool(*b);
            }
            Value::Int(i) => {
                e.int(*i);
            }
            Value::Text(s) => {
                e.text(s);
            }
            Value::Bytes(b) => {
                e.bytes(b);
            }
            Value::Link(bytes) => match Link::new(bytes) {
                Some(link) => {
                    e.link(link);
                }
                None => return false,
            },
            Value::Array(items) => {
                e.array(items.len());
                for item in items {
                    if !item.write(e) {
                        return false;
                    }
                }
            }
            Value::Map(map) => {
                e.map(map.len());
                for (key, value) in map {
                    e.text(&key.0);
                    if !value.write(e) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Looks up `key` if this is a map.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Map(map) => map.iter().find(|(k, _)| k.0 == key).map(|(_, v)| v),
            _ => None,
        }
    }
}
