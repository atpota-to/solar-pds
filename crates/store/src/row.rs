//! Rows of `secret` that are named after a DID: what is known of an identity
//! that is begun, on its way or being let in or out.
//!
//! There are few of them and none most of the time, so they have no tables of
//! their own. Each is a map in canonical DRISL. A field that this version does not
//! know is no error, and it is still there after the row has been changed: another
//! version of this program may be running on the same store.

use crate::Error;
use rusqlite::{Connection, OptionalExtension};
use solarpds_drisl::{Cid, Key, Map, Value};

/// What is said of a row that does not read as one.
pub(crate) const BROKEN: Error =
    Error::Corrupt("what is kept of an identity on its way is malformed");

/// What a row holds, by name. `Null` is the same as nothing.
#[derive(Default)]
pub(crate) struct Row(Map);

impl Row {
    /// The row of this kind for a DID, if there is one. A kind ends with a colon.
    pub(crate) fn read(conn: &Connection, kind: &str, did: &str) -> Result<Option<Row>, Error> {
        let value: Option<Vec<u8>> = conn
            .prepare_cached("SELECT value FROM secret WHERE name = ?1 || ?2")?
            .query_row([kind, did], |row| row.get(0))
            .optional()?;
        value.as_deref().map(Row::decoded).transpose()
    }

    /// All rows of a kind, in order of DID: each with its DID, and what is in it if that
    /// reads.
    pub(crate) fn all(conn: &Connection, kind: &str) -> Result<Vec<(String, Option<Row>)>, Error> {
        // `;` is the character after `:`, with which every kind ends.
        let mut found = conn.prepare_cached(
            "SELECT substr(name, length(?1) + 1), value FROM secret
             WHERE name > ?1 AND name < rtrim(?1, ':') || ';' ORDER BY name",
        )?;
        let rows = found.query_map([kind], |row| {
            let value: Vec<u8> = row.get(1)?;
            Ok((row.get(0)?, Row::decoded(&value).ok()))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn decoded(value: &[u8]) -> Result<Row, Error> {
        match Value::decode(value) {
            Ok(Value::Map(map)) => Ok(Row(map)),
            _ => Err(BROKEN),
        }
    }

    /// Keeps the row for a DID, in the place of the one there was.
    pub(crate) fn write(self, conn: &Connection, kind: &str, did: &str) -> Result<(), Error> {
        let mut value = Vec::new();
        if !Value::Map(self.0).encode(&mut value) {
            return Err(BROKEN);
        }
        conn.prepare_cached("INSERT OR REPLACE INTO secret (name, value) VALUES (?1 || ?2, ?3)")?
            .execute((kind, did, value))?;
        Ok(())
    }

    /// Takes the row for a DID away, and says whether there was one.
    pub(crate) fn remove(conn: &Connection, kind: &str, did: &str) -> Result<bool, Error> {
        let gone = conn
            .prepare_cached("DELETE FROM secret WHERE name = ?1 || ?2")?
            .execute([kind, did])?;
        Ok(gone > 0)
    }

    /// Whether nothing is said in it.
    pub(crate) fn is_empty(&self) -> bool {
        let mut values = self.0.iter().map(|(_, value)| value);
        values.all(|value| *value == Value::Null)
    }

    /// Puts `value` where this name says, in the place of what was there.
    pub(crate) fn put(&mut self, name: &str, value: Value) {
        self.0.insert(Key(name.to_owned()), value);
    }

    /// The same for a text, or for none.
    pub(crate) fn put_text(&mut self, name: &str, text: Option<&str>) {
        self.put(
            name,
            text.map_or(Value::Null, |text| Value::Text(text.to_owned())),
        );
    }

    /// The same for bytes, or for none.
    pub(crate) fn put_bytes(&mut self, name: &str, bytes: Option<&[u8]>) {
        self.put(
            name,
            bytes.map_or(Value::Null, |bytes| Value::Bytes(bytes.to_vec())),
        );
    }

    /// The same for a time or a size, or for none.
    pub(crate) fn put_number(&mut self, name: &str, number: Option<u64>) {
        let number = number.map(|number| i64::try_from(number).unwrap_or(i64::MAX));
        self.put(name, number.map_or(Value::Null, Value::Int));
    }

    /// The same for several texts.
    pub(crate) fn put_texts(&mut self, name: &str, texts: &[String]) {
        let texts = texts.iter().cloned().map(Value::Text).collect();
        self.put(name, Value::Array(texts));
    }

    /// A text, if there is one by this name.
    pub(crate) fn text(&self, name: &str) -> Result<Option<String>, Error> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Text(text)) => Ok(Some(text.clone())),
            _ => Err(BROKEN),
        }
    }

    /// Bytes, if there are any by this name.
    pub(crate) fn bytes(&self, name: &str) -> Result<Option<&[u8]>, Error> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bytes(bytes)) => Ok(Some(bytes)),
            _ => Err(BROKEN),
        }
    }

    /// So many bytes and no other number of them, if there are any by this name.
    pub(crate) fn exactly<const N: usize>(&self, name: &str) -> Result<Option<[u8; N]>, Error> {
        let bytes = self.bytes(name)?.map(<[u8; N]>::try_from);
        bytes.transpose().map_err(|_| BROKEN)
    }

    /// A CID that is kept as its bytes, if there is one by this name.
    pub(crate) fn cid(&self, name: &str) -> Result<Option<Cid>, Error> {
        self.bytes(name)?.map(crate::cid_column).transpose()
    }

    /// A time or a size, if there is one by this name.
    pub(crate) fn number(&self, name: &str) -> Result<Option<u64>, Error> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Int(number)) => u64::try_from(*number).map(Some).map_err(|_| BROKEN),
            _ => Err(BROKEN),
        }
    }

    /// Whether this is said. What is not said is not so.
    pub(crate) fn says(&self, name: &str) -> bool {
        self.0.get(name) == Some(&Value::Bool(true))
    }

    /// Several texts: none if there is nothing by this name.
    pub(crate) fn texts(&self, name: &str) -> Result<Vec<String>, Error> {
        let Some(Value::Array(texts)) = self.0.get(name) else {
            return Ok(Vec::new());
        };
        let text = |text: &Value| match text {
            Value::Text(text) => Ok(text.clone()),
            _ => Err(BROKEN),
        };
        texts.iter().map(text).collect()
    }
}
