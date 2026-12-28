//! An owned tree of data, for when the zero-copy decoder is not convenient.

use crate::decode::{Decoder, Error, Item, Link, key_less};
use crate::encode::Encoder;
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
    Map(Map),
}

/// A map, kept in canonical key order.
///
/// It is a sorted list rather than a tree. The maps in records are small,
/// and a list of one entry costs a few dozen bytes where a tree's node
/// costs hundreds; a body of many small objects would otherwise take nearly
/// a hundred times its size in memory. Looking a key up is a binary search,
/// and inserting one in the middle moves the entries after it, so building
/// a large map a key at a time is slow: [`Map::from_entries`] sorts once.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Map(Vec<(Key, Value)>);

impl Map {
    /// An empty map.
    pub fn new() -> Map {
        Map(Vec::new())
    }

    /// A map of `entries` given in any order, or the first key that is
    /// there twice.
    pub fn from_entries(mut entries: Vec<(Key, Value)>) -> Result<Map, Key> {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some(pair) = entries.windows(2).find(|pair| match pair {
            [a, b] => a.0 == b.0,
            _ => false,
        }) && let Some((key, _)) = pair.first()
        {
            return Err(key.clone());
        }
        entries.shrink_to_fit();
        Ok(Map(entries))
    }

    /// How many entries.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn find(&self, key: &str) -> Result<usize, usize> {
        let key = Key::from(key);
        self.0.binary_search_by(|(k, _)| k.cmp(&key))
    }

    /// The value at `key`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        let at = self.find(key).ok()?;
        self.0.get(at).map(|(_, v)| v)
    }

    /// The value at `key`, to change in place.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        let at = self.find(key).ok()?;
        self.0.get_mut(at).map(|(_, v)| v)
    }

    /// Sets `key` to `value`, returning what was there.
    pub fn insert(&mut self, key: Key, value: Value) -> Option<Value> {
        match self.find(&key.0) {
            Ok(at) => self
                .0
                .get_mut(at)
                .map(|slot| core::mem::replace(&mut slot.1, value)),
            Err(at) => {
                self.0.insert(at, (key, value));
                None
            }
        }
    }

    /// The entries, in canonical order.
    pub fn iter(&self) -> impl Iterator<Item = (&Key, &Value)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    /// The keys, in canonical order.
    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.0.iter().map(|(k, _)| k)
    }

    /// The values, in the order of their keys.
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().map(|(_, v)| v)
    }

    /// The values, to change in place.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        self.0.iter_mut().map(|(_, v)| v)
    }
}

impl FromIterator<(Key, Value)> for Map {
    /// Later entries win over earlier ones with the same key, as with a
    /// tree.
    fn from_iter<I: IntoIterator<Item = (Key, Value)>>(entries: I) -> Map {
        let mut map = Map::new();
        for (key, value) in entries {
            map.insert(key, value);
        }
        map
    }
}

impl<'a> IntoIterator for &'a Map {
    type Item = (&'a Key, &'a Value);
    type IntoIter = core::iter::Map<
        core::slice::Iter<'a, (Key, Value)>,
        fn(&'a (Key, Value)) -> (&'a Key, &'a Value),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(k, v)| (k, v))
    }
}

impl IntoIterator for Map {
    type Item = (Key, Value);
    type IntoIter = alloc::vec::IntoIter<(Key, Value)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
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
                // The decoder has checked the keys are in canonical order
                // and none repeats, so they go on the end.
                let mut entries = Vec::with_capacity(n.min(RESERVE_ITEMS));
                for _ in 0..n {
                    let key = Key::from(d.text()?);
                    entries.push((key, Self::read(d)?));
                }
                entries.shrink_to_fit();
                Value::Map(Map(entries))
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
            Value::Map(map) => map.get(key),
            _ => None,
        }
    }

    /// Looks up `key` if this is a map, to change what is there.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match self {
            Value::Map(map) => map.get_mut(key),
            _ => None,
        }
    }
}
