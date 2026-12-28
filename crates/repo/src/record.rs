//! What every record must be, whatever its schema.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Cid, Decoder, Error as DrislError, Item, Value};

/// Why some bytes are not a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordError {
    /// Not canonical DRISL, or it contains a float.
    Encoding(DrislError),
    /// The top level is not a map.
    NotAMap,
    /// There is a `$type` field, but it is not text, or it is empty.
    BadType,
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordError::Encoding(e) => write!(f, "{e}"),
            RecordError::NotAMap => f.write_str("a record must be a map"),
            RecordError::BadType => f.write_str("a record's $type must be non-empty text"),
        }
    }
}

impl core::error::Error for RecordError {}

/// Checks that `bytes` can be a record at all, and returns its `$type` if it
/// has one.
///
/// A record is canonical DRISL without floats and a map at the top level. If
/// it has a `$type` field, that must be non-empty text.
///
/// The data model says every record has a `$type`. Real repos say otherwise:
/// of 180,594 records in one long-lived repo examined, 40 had none, written
/// by apps through a server that did not insist. So a missing `$type` is
/// reported here as `None` and left to the caller. Storing such a record is
/// one question; accepting a new one from a client is another.
///
/// Nothing here knows about any particular schema: whether the `$type` names
/// the collection the record sits in, and whether the fields fit that type,
/// are also for the caller.
///
/// The whole record is read, so everything in it is checked, and nothing is
/// allocated.
pub fn record_type(bytes: &[u8]) -> Result<Option<&str>, RecordError> {
    let mut d = Decoder::new(bytes);
    let Item::Map(entries) = d.next().map_err(RecordError::Encoding)? else {
        return Err(RecordError::NotAMap);
    };
    let mut found = None;
    for _ in 0..entries {
        let key = d.text().map_err(RecordError::Encoding)?;
        if key == "$type" {
            match d.next().map_err(RecordError::Encoding)? {
                Item::Text(t) if !t.is_empty() => found = Some(t),
                _ => return Err(RecordError::BadType),
            }
        } else {
            d.skip().map_err(RecordError::Encoding)?;
        }
    }
    d.finish().map_err(RecordError::Encoding)?;
    Ok(found)
}

/// What a like, a repost, a follow or a block is of: the record's type, and
/// the address of the post or the DID of the account. There can be one of each
/// for the same post or account, and two of them are of the same if all of this
/// is.
///
/// `None` for a record of any other type, and for one that does not have its
/// subject where its type has it. Whoever asks may delete a record for the
/// answer, so nothing is made of what is only like one. Nothing is allocated.
pub fn subject_of(record: &[u8]) -> Option<(&str, &str)> {
    let kind = text(field(record, "$type")?)?;
    let subject = field(record, "subject")?;
    let subject = match kind {
        "app.bsky.feed.like" | "app.bsky.feed.repost" => field(subject, "uri")?,
        "app.bsky.graph.follow" | "app.bsky.graph.block" => subject,
        _ => return None,
    };
    Some((kind, text(subject)?))
}

/// The encoding of a field of a map, if these bytes are one that has it.
fn field<'a>(map: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let mut d = Decoder::new(map);
    for _ in 0..d.map_len().ok()? {
        let key = d.text().ok()?;
        let value = d.skip().ok()?;
        if key == name {
            return Some(value);
        }
    }
    None
}

/// The text that these bytes encode.
fn text(item: &[u8]) -> Option<&str> {
    Decoder::new(item).text().ok()
}

/// A reference from a record to a blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobRef {
    /// The blob's CID.
    pub cid: Cid,
    /// The MIME type the record gives for it.
    pub mime: String,
    /// The size in bytes the record gives for it. The old form of reference
    /// has none.
    pub size: Option<i64>,
}

/// Finds every reference to a blob in a record, in the order they appear.
///
/// A reference is a map `{"$type": "blob", "ref": <link>, "mimeType": <text>,
/// "size": <integer>}`, or the older form `{"cid": <text>, "mimeType":
/// <text>}`, at any depth. A map that has `$type` `blob` but not those
/// fields, or a link that is not a CID atproto uses, is not counted: records
/// already in repos are taken as they are. What a client may write is
/// stricter: see [`check_data`].
///
/// Nothing is allocated but the list, and the record is read once.
pub fn blob_refs(bytes: &[u8]) -> Result<Vec<BlobRef>, DrislError> {
    let mut d = Decoder::new(bytes);
    let mut out = Vec::new();
    let first = d.next()?;
    scan(&mut d, first, &mut out)?;
    d.finish()?;
    Ok(out)
}

/// The fields of one map that could make it a blob reference.
#[derive(Default)]
struct Fields<'a> {
    is_blob: bool,
    link: Option<Cid>,
    mime: Option<&'a str>,
    size: Option<i64>,
    legacy: Option<&'a str>,
    others: usize,
}

// Recursion is bounded: the decoder refuses nesting past MAX_DEPTH.
fn scan<'a>(d: &mut Decoder<'a>, item: Item<'a>, out: &mut Vec<BlobRef>) -> Result<(), DrislError> {
    match item {
        Item::Array(n) => {
            for _ in 0..n {
                let next = d.next()?;
                scan(d, next, out)?;
            }
        }
        Item::Map(n) => {
            let mut f = Fields::default();
            for _ in 0..n {
                let key = d.text()?;
                let value = d.next()?;
                match (key, &value) {
                    ("$type", Item::Text(t)) => f.is_blob = *t == "blob",
                    ("ref", Item::Link(link)) => f.link = link.to_cid().ok(),
                    ("mimeType", Item::Text(t)) => f.mime = Some(t),
                    ("size", Item::Int(i)) => f.size = Some(*i),
                    ("cid", Item::Text(t)) => f.legacy = Some(t),
                    _ => f.others += 1,
                }
                scan(d, value, out)?;
            }
            match (f.is_blob, f.link, f.mime, f.size, f.legacy) {
                (true, Some(cid), Some(mime), Some(size), None) if f.others == 0 => {
                    out.push(BlobRef {
                        cid,
                        mime: String::from(mime),
                        size: Some(size),
                    });
                }
                (false, None, Some(mime), None, Some(text)) if n == 2 => {
                    if let Ok(cid) = Cid::parse(text) {
                        out.push(BlobRef {
                            cid,
                            mime: String::from(mime),
                            size: None,
                        });
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    Ok(())
}

/// Why data a client sent is not valid in the data model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataError {
    /// The top level is not a map.
    NotAMap,
    /// A `$type` field somewhere is not text, or is empty.
    BadType,
    /// A map whose `$type` is `blob` does not have exactly a link `ref`, a
    /// text `mimeType` and an integer `size`.
    BadBlob,
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DataError::NotAMap => "the top level must be an object",
            DataError::BadType => "every $type must be non-empty text",
            DataError::BadBlob => {
                "a blob must have exactly a $link ref, a text mimeType and an integer size"
            }
        })
    }
}

impl core::error::Error for DataError {}

/// Checks data a client sent, such as a new record, against the rules of the
/// data model that hold whatever the schema: the top level is a map, every
/// `$type` anywhere is non-empty text, and every blob reference is whole.
///
/// This is stricter than what is asked of records already in a repo, which
/// [`record_type`] checks: those are taken as they are.
pub fn check_data(value: &Value) -> Result<(), DataError> {
    if !matches!(value, Value::Map(_)) {
        return Err(DataError::NotAMap);
    }
    check_nested(value)
}

// Recursion is bounded by the depth of the value, which `from_json` and the
// decoder both limit.
fn check_nested(value: &Value) -> Result<(), DataError> {
    match value {
        Value::Array(items) => items.iter().try_for_each(check_nested),
        Value::Map(map) => {
            if let Some(kind) = value.get("$type") {
                match kind {
                    Value::Text(t) if t == "blob" => {
                        let whole = map.len() == 4
                            && matches!(value.get("ref"), Some(Value::Link(_)))
                            && matches!(value.get("mimeType"), Some(Value::Text(_)))
                            && matches!(value.get("size"), Some(Value::Int(_)));
                        if !whole {
                            return Err(DataError::BadBlob);
                        }
                    }
                    Value::Text(t) if !t.is_empty() => {}
                    _ => return Err(DataError::BadType),
                }
            }
            map.values().try_for_each(check_nested)
        }
        _ => Ok(()),
    }
}
