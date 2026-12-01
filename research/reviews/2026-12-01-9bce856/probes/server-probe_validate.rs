//! Probe, not a finding: runs Solar PDS's record preparation (the `$type`
//! rule of `record_field`, the data model check, then the lexicon check)
//! over a corpus of records, one JSON object a line with `id`,
//! `collection`, `rkey` and `raw` (the record's JSON text), and writes
//! `id<TAB>outcome` lines to `$OUT`. Does nothing without `$CORPUS`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solarpds_drisl::{Key, Value, from_json};
use solarpds_lexicon::{Checked, builtin};
use std::io::{BufRead, Write};

fn outcome(collection: &str, rkey: &str, raw: &str, validate: Option<bool>) -> String {
    let catalog = builtin();
    let record = match from_json(raw.as_bytes()) {
        Ok(v) => v,
        Err(_) => return "badjson".into(),
    };
    let record = match &record {
        Value::Map(map) => match map.get("$type") {
            None => {
                let mut map = map.clone();
                map.insert(Key("$type".to_owned()), Value::Text(collection.to_owned()));
                Value::Map(map)
            }
            Some(Value::Text(t)) if t == collection => record.clone(),
            Some(_) => return "badtype".into(),
        },
        _ => return "notobject".into(),
    };
    if solarpds_repo::check_data(&record).is_err() {
        return "baddata".into();
    }
    if validate == Some(false) {
        return "none".into();
    }
    match catalog.validate_record(collection, rkey, &record) {
        Ok(Checked::Valid) => "valid".into(),
        Ok(Checked::Unknown) if validate == Some(true) => "invalid".into(),
        Ok(Checked::Unknown) => "unknown".into(),
        Err(_) => "invalid".into(),
    }
}

#[test]
fn probe() {
    let Ok(corpus) = std::env::var("CORPUS") else {
        return;
    };
    let out = std::env::var("OUT").unwrap();
    let mut out = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
    let file = std::fs::File::open(corpus).unwrap();
    for line in std::io::BufReader::new(file).lines() {
        let line = line.unwrap();
        let case: serde_json::Value = serde_json::from_str(&line).unwrap();
        let got = outcome(
            case["collection"].as_str().unwrap(),
            case["rkey"].as_str().unwrap(),
            case["raw"].as_str().unwrap(),
            case["validate"].as_bool(),
        );
        writeln!(out, "{}\t{}", case["id"], got).unwrap();
    }
}
