//! What every record must be, whatever its schema.

use core::fmt;
use solarpds_drisl::{Decoder, Error as DrislError, Item};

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
