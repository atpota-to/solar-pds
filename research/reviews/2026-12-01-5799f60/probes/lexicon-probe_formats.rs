//! Probe, not a finding: reads `$FORMATS` (JSON lines of format, value and
//! the reference's verdict, from probes/formats-fuzz.mjs) and prints every
//! value `formats::check` takes differently. Does nothing without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::BufRead;

#[test]
fn formats_against_the_reference() {
    let Ok(path) = std::env::var("FORMATS") else {
        return;
    };
    let file = std::fs::File::open(path).unwrap();
    let (mut total, mut differ) = (0, 0);
    for line in std::io::BufReader::new(file).lines() {
        let case: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let format = case["format"].as_str().unwrap();
        let value = case["value"].as_str().unwrap();
        let reference = case["ok"].as_bool();
        let here = solarpds_lexicon::formats::check(format, value);
        total += 1;
        if reference != Some(here) {
            differ += 1;
            eprintln!("{format}: {value:?} reference {reference:?}, here {here}");
        }
    }
    eprintln!("{differ} of {total} differ");
}
