//! Rows of `secret`, and those of them that are named after a DID: what is known of an
//! identity that is begun, on its way or being let in or out.
//!
//! There are few of them and none most of the time, so they have no tables of
//! their own. Each is a map in canonical DRISL. A field that this version does not
//! know is no error, and it is still there after the row has been changed: another
//! version of this program may be running on the same store.

use crate::Error;
use rusqlite::{Connection, OptionalExtension};
use solarpds_drisl::{Cid, Key, Map, Value};
use std::cell::Cell;

/// What is said of a row that does not read as one.
pub(crate) const BROKEN: Error = Error::Corrupt(
    "what is kept of an identity that is begun or on its way is malformed. For an account that is \
     here `solarpds let-out` with `--close --forget` lets go of it",
);

/// The value of the row of `secret` with this name, if there is one.
pub(crate) fn value(conn: &Connection, name: &str) -> Result<Option<Vec<u8>>, Error> {
    Ok(conn
        .prepare_cached("SELECT value FROM secret WHERE name = ?1")?
        .query_row([name], |row| row.get(0))
        .optional()?)
}

/// Keeps a value by this name, in the place of the one there was.
pub(crate) fn put_value(conn: &Connection, name: &str, value: &[u8]) -> Result<(), Error> {
    conn.prepare_cached("INSERT OR REPLACE INTO secret (name, value) VALUES (?1, ?2)")?
        .execute((name, value))?;
    Ok(())
}

/// A time or a size as it is kept.
pub(crate) fn number(number: u64) -> Value {
    Value::Int(i64::try_from(number).unwrap_or(i64::MAX))
}

/// All rows of a kind, in order of DID: each with its DID, and what it was read as, or
/// nothing for a broken one.
pub(crate) type All<T> = Vec<(String, Option<Box<T>>)>;

/// What a row holds, by name. `Null` is the same as nothing.
///
/// What is read of it by a name where there is something of another kind is nothing, and
/// [`Row::check`] refuses the row then. So whoever reads one asks for all that there is to
/// be, and once at the end whether it was all right.
#[derive(Default)]
pub(crate) struct Row {
    fields: Map,
    is_odd: Cell<bool>,
}

impl Row {
    /// The row of this kind for a DID, if there is one. A kind ends with a colon.
    pub(crate) fn read(conn: &Connection, kind: &str, did: &str) -> Result<Option<Row>, Error> {
        match value(conn, &[kind, did].concat())? {
            None => Ok(None),
            Some(value) => Row::decoded(&value).map(Some).ok_or(BROKEN),
        }
    }

    /// The same, or an empty one, for whoever is about to add to it.
    pub(crate) fn read_or_new(conn: &Connection, kind: &str, did: &str) -> Result<Row, Error> {
        Ok(Row::read(conn, kind, did)?.unwrap_or_default())
    }

    /// All rows of a kind, in order of DID: each with its DID, and what is in it if that
    /// reads.
    pub(crate) fn all(conn: &Connection, kind: &str) -> Result<Vec<(String, Option<Row>)>, Error> {
        // `;` is the character after `:`, with which every kind ends.
        let mut found = conn.prepare_cached(
            "SELECT substr(name, length(?1) + 1), value FROM secret
             WHERE name > ?1 AND name < rtrim(?1, ':') || ';' ORDER BY name",
        )?;
        let mut rows = found.query([kind])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            let value = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
            all.push((row.get(0)?, Row::decoded(value)));
        }
        Ok(all)
    }

    fn decoded(value: &[u8]) -> Option<Row> {
        match Value::decode(value) {
            Ok(Value::Map(fields)) => Some(Row {
                fields,
                is_odd: Cell::new(false),
            }),
            _ => None,
        }
    }

    /// Keeps the row for a DID, in the place of the one there was.
    pub(crate) fn write(self, conn: &Connection, kind: &str, did: &str) -> Result<(), Error> {
        let mut value = Vec::new();
        if !Value::Map(self.fields).encode(&mut value) {
            return Err(BROKEN);
        }
        put_value(conn, &[kind, did].concat(), &value)
    }

    /// Puts these in the row for a DID and leaves whatever else is in it. If nothing is
    /// left, the row goes.
    pub(crate) fn set(
        conn: &Connection,
        kind: &str,
        did: &str,
        fields: &[(&str, Value)],
    ) -> Result<(), Error> {
        let mut row = Row::read_or_new(conn, kind, did)?;
        for (name, value) in fields {
            row.put(name, value.clone());
        }
        if row.fields.iter().any(|(_, value)| *value != Value::Null) {
            return row.write(conn, kind, did);
        }
        Row::remove(conn, kind, did)?;
        Ok(())
    }

    /// Takes the row for a DID away, and says whether there was one.
    pub(crate) fn remove(conn: &Connection, kind: &str, did: &str) -> Result<bool, Error> {
        let gone = conn
            .prepare_cached("DELETE FROM secret WHERE name = ?1 || ?2")?
            .execute([kind, did])?;
        Ok(gone > 0)
    }

    /// Refuses a row in which something that was asked for is not what it should be.
    pub(crate) fn check(&self) -> Result<(), Error> {
        self.whole(()).ok_or(BROKEN)
    }

    /// The same for what was read of it: nothing is given of such a row.
    pub(crate) fn whole<T>(&self, read: T) -> Option<T> {
        (!self.is_odd.get()).then_some(read)
    }

    /// What `of` makes of the row for a DID, if there is one. One of which it makes
    /// nothing is broken.
    pub(crate) fn read_as<T>(
        conn: &Connection,
        kind: &str,
        did: &str,
        of: fn(&Row) -> Option<T>,
    ) -> Result<Option<T>, Error> {
        match Row::read(conn, kind, did)? {
            None => Ok(None),
            Some(row) => of(&row).map(Some).ok_or(BROKEN),
        }
    }

    /// The same for all rows of a kind, in order of DID, with nothing for a broken one.
    pub(crate) fn all_as<T>(
        conn: &Connection,
        kind: &str,
        of: fn(&Row) -> Option<T>,
    ) -> Result<Vec<(String, Option<T>)>, Error> {
        let mut all = Vec::new();
        for (did, row) in Row::all(conn, kind)? {
            all.push((did, row.and_then(|row| of(&row))));
        }
        Ok(all)
    }

    /// Notes that something in it is not what it should be.
    pub(crate) fn odd<T>(&self) -> Option<T> {
        self.is_odd.set(true);
        None
    }

    /// Puts `value` where this name says, in the place of what was there.
    pub(crate) fn put(&mut self, name: &str, value: Value) {
        self.fields.insert(Key(name.to_owned()), value);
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
        self.put(name, number.map_or(Value::Null, self::number));
    }

    /// The same for several texts.
    pub(crate) fn put_texts(&mut self, name: &str, texts: &[String]) {
        let texts = texts.iter().cloned().map(Value::Text).collect();
        self.put(name, Value::Array(texts));
    }

    /// What there is by this name.
    fn field(&self, name: &str) -> Option<&Value> {
        self.fields.get(name).filter(|value| **value != Value::Null)
    }

    /// A text, if there is one by this name.
    pub(crate) fn text(&self, name: &str) -> Option<String> {
        match self.field(name)? {
            Value::Text(text) => Some(text.clone()),
            _ => self.odd(),
        }
    }

    /// Bytes, if there are any by this name.
    pub(crate) fn bytes(&self, name: &str) -> Option<&[u8]> {
        match self.field(name)? {
            Value::Bytes(bytes) => Some(bytes),
            _ => self.odd(),
        }
    }

    /// So many bytes and no other number of them, if there are any by this name.
    pub(crate) fn exactly<const N: usize>(&self, name: &str) -> Option<[u8; N]> {
        let bytes = self.bytes(name)?;
        bytes.try_into().ok().or_else(|| self.odd())
    }

    /// A CID that is kept as its bytes, if there is one by this name.
    pub(crate) fn cid(&self, name: &str) -> Option<Cid> {
        let bytes = self.bytes(name)?;
        crate::cid_column(bytes).ok().or_else(|| self.odd())
    }

    /// A time or a size, if there is one by this name.
    pub(crate) fn number(&self, name: &str) -> Option<u64> {
        match self.field(name)? {
            Value::Int(number) => u64::try_from(*number).ok().or_else(|| self.odd()),
            _ => self.odd(),
        }
    }

    /// Whether this is said. What is not said is not so.
    pub(crate) fn says(&self, name: &str) -> bool {
        match self.field(name) {
            None => false,
            Some(Value::Bool(is_so)) => *is_so,
            Some(_) => self.odd::<()>().is_some(),
        }
    }

    /// Several texts: none if there is nothing by this name.
    pub(crate) fn texts(&self, name: &str) -> Vec<String> {
        let mut texts = Vec::new();
        match self.field(name) {
            None => {}
            Some(Value::Array(there)) => {
                for text in there {
                    match text {
                        Value::Text(text) => texts.push(text.clone()),
                        _ => self.is_odd.set(true),
                    }
                }
            }
            Some(_) => self.is_odd.set(true),
        }
        texts
    }
}
