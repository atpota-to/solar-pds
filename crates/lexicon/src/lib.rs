//! Lexicon validation of records: whether a record is of the shape its
//! lexicon says, as the reference checks a record before it writes it.
//!
//! [`Catalog`] holds lexicon documents as their JSON text; [`builtin`] is
//! the one this server knows: the record types the reference PDS checks,
//! where a document of each could be had, with what they refer to.
//! [`Catalog::validate_record`] checks a record, and says whether it is
//! valid, of a type the catalog does not know, or invalid and why. A
//! document is read from its text when a record needs it, and let go once
//! the record is checked. Read and kept, the documents took 640 KiB of the
//! server's memory; as text they take nothing until the first record is
//! written. Only the definitions a record can reach are in the text, 21 KB
//! of it.
//!
//! Checked against the official vectors in
//! `tests/vectors/atproto-interop-tests/lexicon` and `.../syntax`.
#![no_std]

extern crate alloc;

pub mod formats;

use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use solarpds_drisl::{Value, from_json};
use solarpds_syntax::{Nsid, RecordKey, Tid};
use unicode_segmentation::UnicodeSegmentation;

/// What a record turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    /// Of a known type, and of its shape.
    Valid,
    /// Of a type the catalog does not know.
    Unknown,
}

/// Why a record is not of its lexicon's shape: where, and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid(pub String);

impl core::fmt::Display for Invalid {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Lexicon documents, by NSID, as JSON text.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    docs: BTreeMap<Cow<'static, str>, Cow<'static, str>>,
}

/// The lexicons this server knows: a line for each, its id, a tab and its
/// JSON; before them, lines beginning with `#` say where they came from.
const BUILTIN: &str = include_str!("lexicons.txt");

/// The catalog this server checks records with. Nothing is read or copied:
/// it points into the text.
pub fn builtin() -> Catalog {
    // Inserted one by one: collecting would sort, and the sort's code is
    // larger than the loop.
    let mut docs = BTreeMap::new();
    for line in BUILTIN.lines().filter(|line| !line.starts_with('#')) {
        if let Some((id, json)) = line.split_once('\t') {
            docs.insert(Cow::Borrowed(id), Cow::Borrowed(json));
        }
    }
    Catalog { docs }
}

fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    match value.get(name) {
        Some(Value::Text(t)) => Some(t),
        _ => None,
    }
}

fn int(value: &Value, name: &str) -> Option<i64> {
    match value.get(name) {
        Some(Value::Int(n)) => Some(*n),
        _ => None,
    }
}

fn texts<'v>(value: &'v Value, name: &str) -> Vec<&'v str> {
    match value.get(name) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|i| match i {
                Value::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A reference made whole: `#name` in the document `in_doc`, or
/// `nsid#name`, or `nsid` for its `main`.
fn full_ref(reference: &str, in_doc: &str) -> String {
    match reference.strip_prefix('#') {
        Some(name) => format!("{in_doc}#{name}"),
        None if reference.contains('#') => reference.to_string(),
        None => format!("{reference}#main"),
    }
}

/// How a `$type` names a definition: `nsid` for `main`, `nsid#name` for
/// any other.
fn type_name(full: &str) -> &str {
    full.strip_suffix("#main").unwrap_or(full)
}

/// How deep a record may nest before it is refused rather than followed.
const MAX_DEPTH: usize = 64;

impl Catalog {
    /// Adds a lexicon document from its JSON text, under its `id`.
    pub fn add_json(&mut self, json: &[u8]) -> Result<(), String> {
        let text = core::str::from_utf8(json).map_err(|e| e.to_string())?;
        let doc = from_json(json).map_err(|e| e.to_string())?;
        let Some(id) = self::text(&doc, "id") else {
            return Err("a lexicon document without an id".into());
        };
        self.docs
            .insert(Cow::Owned(id.to_string()), Cow::Owned(text.to_string()));
        Ok(())
    }

    /// The record types the catalog knows. Each document is read to find
    /// out.
    pub fn record_types(&self) -> Vec<&str> {
        self.docs
            .iter()
            .filter(|(_, json)| {
                from_json(json.as_bytes()).is_ok_and(|doc| {
                    doc.get("defs")
                        .and_then(|d| d.get("main"))
                        .and_then(|m| text(m, "type"))
                        == Some("record")
                })
            })
            .map(|(id, _)| id.as_ref())
            .collect()
    }

    /// Checks a record of the type `collection`, kept under `rkey`.
    pub fn validate_record(
        &self,
        collection: &str,
        rkey: &str,
        record: &Value,
    ) -> Result<Checked, Invalid> {
        Check {
            catalog: self,
            read: RefCell::new(BTreeMap::new()),
        }
        .record(collection, rkey, record)
    }
}

/// One record's check, with the documents it has needed so far: each is
/// read once, and all are let go when the check is done.
struct Check<'c> {
    catalog: &'c Catalog,
    read: RefCell<BTreeMap<String, Option<Rc<Value>>>>,
}

/// A definition in a document, by its full reference `nsid#name`.
fn def_in<'d>(doc: &'d Value, full: &str) -> Option<&'d Value> {
    let (_, name) = full.split_once('#')?;
    doc.get("defs")?.get(name)
}

impl Check<'_> {
    /// The document `nsid`, read from its text the first time it is
    /// needed.
    fn doc(&self, nsid: &str) -> Option<Rc<Value>> {
        if let Some(found) = self.read.borrow().get(nsid) {
            return found.clone();
        }
        let doc = self
            .catalog
            .docs
            .get(nsid)
            .and_then(|json| from_json(json.as_bytes()).ok())
            .map(Rc::new);
        self.read.borrow_mut().insert(nsid.to_string(), doc.clone());
        doc
    }

    /// The document holding the definition `nsid#name`.
    fn doc_of(&self, full: &str) -> Option<Rc<Value>> {
        self.doc(full.split_once('#')?.0)
    }

    fn record(&self, collection: &str, rkey: &str, record: &Value) -> Result<Checked, Invalid> {
        let full = format!("{collection}#main");
        let Some(doc) = self.doc_of(&full) else {
            return Ok(Checked::Unknown);
        };
        let Some(main) = def_in(&doc, &full) else {
            return Ok(Checked::Unknown);
        };
        if text(main, "type") != Some("record") {
            return Ok(Checked::Unknown);
        }
        let key_ok = match text(main, "key").unwrap_or("any") {
            "tid" => Tid::parse(rkey).is_ok(),
            "nsid" => Nsid::new(rkey).is_ok(),
            "any" => RecordKey::new(rkey).is_ok(),
            key => match key.strip_prefix("literal:") {
                Some(literal) => rkey == literal,
                None => RecordKey::new(rkey).is_ok(),
            },
        };
        if !key_ok {
            return Err(Invalid(format!(
                "Invalid record key for {collection}: {rkey:?}"
            )));
        }
        if text(record, "$type") != Some(collection) {
            return Err(Invalid(format!("record/$type must be {collection}")));
        }
        let schema = main
            .get("record")
            .ok_or_else(|| Invalid(format!("the lexicon of {collection} has no record")))?;
        self.check(schema, record, collection, "record", 0)?;
        Ok(Checked::Valid)
    }

    /// Checks `value` against `schema`, a field's definition in the
    /// document `doc`; `path` says where, for the error.
    fn check(
        &self,
        schema: &Value,
        value: &Value,
        doc: &str,
        path: &str,
        depth: usize,
    ) -> Result<(), Invalid> {
        if depth > MAX_DEPTH {
            return Err(Invalid(format!("{path} is nested too deeply")));
        }
        let wrong = |what: &str| Invalid(format!("{path} must be {what}"));
        match text(schema, "type").unwrap_or_default() {
            "boolean" => {
                let Value::Bool(b) = value else {
                    return Err(wrong("a boolean"));
                };
                if let Some(Value::Bool(c)) = schema.get("const")
                    && c != b
                {
                    return Err(wrong(&format!("{c}")));
                }
                Ok(())
            }
            "integer" => {
                // The reference checks records strictly: an integer a
                // JavaScript number cannot hold exactly is refused.
                const SAFE: i64 = (1 << 53) - 1;
                let Value::Int(n) = value else {
                    return Err(wrong("an integer"));
                };
                if !(-SAFE..=SAFE).contains(n) {
                    return Err(wrong("an integer of at most 53 bits"));
                }
                if int(schema, "const").is_some_and(|c| c != *n) {
                    return Err(wrong("its constant value"));
                }
                if let Some(Value::Array(allowed)) = schema.get("enum")
                    && !allowed.contains(value)
                {
                    return Err(wrong("one of its enumerated values"));
                }
                if int(schema, "minimum").is_some_and(|m| *n < m) {
                    return Err(Invalid(format!("{path} can not be less than its minimum")));
                }
                if int(schema, "maximum").is_some_and(|m| *n > m) {
                    return Err(Invalid(format!(
                        "{path} can not be greater than its maximum"
                    )));
                }
                Ok(())
            }
            "string" => {
                let Value::Text(s) = value else {
                    return Err(wrong("a string"));
                };
                self.check_string(schema, s, path)
            }
            "bytes" => {
                let Value::Bytes(b) = value else {
                    return Err(wrong("a byte array"));
                };
                let len = b.len() as i64;
                if int(schema, "minLength").is_some_and(|m| len < m)
                    || int(schema, "maxLength").is_some_and(|m| len > m)
                {
                    return Err(Invalid(format!("{path} is not of the allowed length")));
                }
                Ok(())
            }
            "cid-link" => match value {
                Value::Link(_) => Ok(()),
                _ => Err(wrong("a CID")),
            },
            "blob" => self.check_blob(schema, value, path),
            "array" => {
                let Value::Array(items) = value else {
                    return Err(wrong("an array"));
                };
                let len = items.len() as i64;
                if int(schema, "minLength").is_some_and(|m| len < m) {
                    return Err(Invalid(format!(
                        "{path} must not have fewer than its minimum elements"
                    )));
                }
                if int(schema, "maxLength").is_some_and(|m| len > m) {
                    return Err(Invalid(format!(
                        "{path} must not have more than its maximum elements"
                    )));
                }
                if let Some(item) = schema.get("items") {
                    for (i, element) in items.iter().enumerate() {
                        self.check(item, element, doc, &format!("{path}/{i}"), depth + 1)?;
                    }
                }
                Ok(())
            }
            "object" => self.check_object(schema, value, doc, path, depth),
            "ref" => {
                let reference = text(schema, "ref").unwrap_or_default();
                let full = full_ref(reference, doc);
                let held = self.doc_of(&full);
                let target = held
                    .as_deref()
                    .and_then(|held| def_in(held, &full))
                    .ok_or_else(|| Invalid(format!("{path}: the lexicon {full} is not known")))?;
                let target_doc = full
                    .split_once('#')
                    .map_or(doc, |(nsid, _)| nsid)
                    .to_string();
                if text(target, "type") == Some("token") {
                    // A token is named by its full name.
                    return match value {
                        Value::Text(t) if t == type_name(&full) => Ok(()),
                        _ => Err(wrong(&format!("the token {}", type_name(&full)))),
                    };
                }
                // An object a ref names may say what it is, and if it does,
                // it must say this, as the reference has it: `nsid` for a
                // document's main definition, `nsid#name` for another.
                if text(target, "type") == Some("object")
                    && let Some(kind) = value.get("$type")
                    && !matches!(kind, Value::Text(t) if t == type_name(&full))
                {
                    return Err(Invalid(format!(
                        "{path}/$type must be {}",
                        type_name(&full)
                    )));
                }
                self.check(target, value, &target_doc, path, depth + 1)
            }
            "union" => {
                let Value::Map(_) = value else {
                    return Err(wrong("an object"));
                };
                let Some(kind) = text(value, "$type") else {
                    return Err(Invalid(format!("{path}/$type must be a string")));
                };
                let refs: Vec<String> = texts(schema, "refs")
                    .into_iter()
                    .map(|r| full_ref(r, doc))
                    .collect();
                // Chosen by its `$type` as written: `nsid#main` names no
                // member, as the reference has it.
                let chosen = refs.iter().find(|r| type_name(r) == kind);
                match chosen {
                    Some(full) => {
                        let held = self.doc_of(full);
                        let target = held
                            .as_deref()
                            .and_then(|held| def_in(held, full))
                            .ok_or_else(|| {
                                Invalid(format!("{path}: the lexicon {full} is not known"))
                            })?;
                        let target_doc = full
                            .split_once('#')
                            .map_or(doc, |(nsid, _)| nsid)
                            .to_string();
                        self.check(target, value, &target_doc, path, depth + 1)
                    }
                    None if schema.get("closed") == Some(&Value::Bool(true)) => {
                        Err(Invalid(format!(
                            "{path}/$type must be one of {}",
                            refs.iter()
                                .map(|r| type_name(r))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )))
                    }
                    // An open union takes a type it does not know.
                    None => Ok(()),
                }
            }
            "unknown" => match value {
                Value::Map(_) if text(value, "$type") == Some("blob") => Err(wrong("an object")),
                Value::Map(_) => Ok(()),
                _ => Err(wrong("an object")),
            },
            // Definitions that are not field types, and types this does not
            // know, constrain nothing here.
            _ => Ok(()),
        }
    }

    fn check_string(&self, schema: &Value, s: &str, path: &str) -> Result<(), Invalid> {
        let wrong = |what: &str| Err(Invalid(format!("{path} {what}")));
        if text(schema, "const").is_some_and(|c| c != s) {
            return wrong("must be its constant value");
        }
        let allowed = texts(schema, "enum");
        if schema.get("enum").is_some() && !allowed.contains(&s) {
            return wrong("must be one of its enumerated values");
        }
        let bytes = s.len() as i64;
        if int(schema, "minLength").is_some_and(|m| bytes < m) {
            return wrong("must not be shorter than its minimum length");
        }
        if int(schema, "maxLength").is_some_and(|m| bytes > m) {
            return wrong("must not be longer than its maximum length");
        }
        let (min_g, max_g) = (int(schema, "minGraphemes"), int(schema, "maxGraphemes"));
        if min_g.is_some() || max_g.is_some() {
            let graphemes = s.graphemes(true).count() as i64;
            if min_g.is_some_and(|m| graphemes < m) {
                return wrong("must not be shorter than its minimum graphemes");
            }
            if max_g.is_some_and(|m| graphemes > m) {
                return wrong("must not be longer than its maximum graphemes");
            }
        }
        if let Some(format) = text(schema, "format")
            && !formats::check(format, s)
        {
            return Err(Invalid(format!("{path} must be a valid {format}")));
        }
        Ok(())
    }

    fn check_blob(&self, schema: &Value, value: &Value, path: &str) -> Result<(), Invalid> {
        let wrong = || Invalid(format!("{path} should be a blob ref"));
        if text(value, "$type") != Some("blob") {
            return Err(wrong());
        }
        let (Some(Value::Link(_)), Some(mime), Some(size)) = (
            value.get("ref"),
            text(value, "mimeType"),
            int(value, "size"),
        ) else {
            return Err(wrong());
        };
        if int(schema, "maxSize").is_some_and(|m| size > m) {
            return Err(Invalid(format!("{path} is too big")));
        }
        let accept = texts(schema, "accept");
        if !accept.is_empty()
            && !accept
                .iter()
                .any(|pattern| match pattern.strip_suffix("/*") {
                    _ if *pattern == "*/*" => true,
                    Some(kind) => mime.split_once('/').is_some_and(|(k, _)| k == kind),
                    None => *pattern == mime,
                })
        {
            return Err(Invalid(format!(
                "{path} mime type {mime:?} is not accepted"
            )));
        }
        Ok(())
    }

    fn check_object(
        &self,
        schema: &Value,
        value: &Value,
        doc: &str,
        path: &str,
        depth: usize,
    ) -> Result<(), Invalid> {
        let Value::Map(fields) = value else {
            return Err(Invalid(format!("{path} must be an object")));
        };
        let nullable = texts(schema, "nullable");
        for required in texts(schema, "required") {
            match fields.get(required) {
                None => {
                    return Err(Invalid(format!(
                        "{path} must have the property {required:?}"
                    )));
                }
                Some(Value::Null) if !nullable.contains(&required) => {
                    return Err(Invalid(format!("{path}/{required} can not be null")));
                }
                _ => {}
            }
        }
        if let Some(Value::Map(properties)) = schema.get("properties") {
            for (name, property) in properties.iter() {
                let Some(field) = fields.get(&name.0) else {
                    continue;
                };
                if *field == Value::Null {
                    if nullable.contains(&name.0.as_str()) {
                        continue;
                    }
                    return Err(Invalid(format!("{path}/{} can not be null", name.0)));
                }
                self.check(
                    property,
                    field,
                    doc,
                    &format!("{path}/{}", name.0),
                    depth + 1,
                )?;
            }
        }
        Ok(())
    }
}
