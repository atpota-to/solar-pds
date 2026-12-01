//! Review: how much memory `from_json` takes for its input, at its peak.
//!
//! The module says "Parsing builds the whole tree in memory, so the caller
//! limits the size of the input." What a caller cannot tell from that is how
//! many times the input the tree is: small objects cost a B-tree leaf each.
//!
//! Measured as resident memory on Linux, with the peak reset just before
//! parsing (writing 5 to /proc/self/clear_refs). Run on its own:
//! `cargo test --release -p solarpds-drisl --test review_memory -- --nocapture`

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solarpds_drisl::from_json;

fn status_kib(field: &str) -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status
        .lines()
        .find(|l| l.starts_with(field))
        .unwrap_or_else(|| panic!("no {field}"));
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// Peak resident memory added while parsing, in bytes.
fn peak_of(json: &[u8]) -> usize {
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let before = status_kib("VmRSS:");
    let value = from_json(json).unwrap();
    let peak = status_kib("VmHWM:");
    drop(value);
    (peak.saturating_sub(before)) * 1024
}

fn array_of(item: &str, limit: usize) -> String {
    let mut json = String::from("{\"a\":[");
    while json.len() + item.len() + 3 < limit {
        if !json.ends_with('[') {
            json.push(',');
        }
        json.push_str(item);
    }
    json.push_str("]}");
    json
}

/// A body of one-key objects takes about 95 times its size. At the
/// reference PDS's own limit for a JSON request, 150 KB, that is about
/// 14 MB a request; at 1 MB, about 95 MB, on a board with 512 MB.
///
/// Only one input is measured per process: memory freed by one parse stays
/// resident and would hide the next one's peak.
#[test]
fn one_key_objects_take_95_times_their_size() {
    let size: usize = std::env::var("REVIEW_JSON_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1024 * 1024);
    let item = std::env::var("REVIEW_JSON_ITEM").unwrap_or_else(|_| "{\"\":0}".into());
    let json = array_of(&item, size);
    let peak = peak_of(json.as_bytes());
    let ratio = peak as f64 / json.len() as f64;
    println!(
        "[{item},...]  input {:8} bytes  peak {:10} bytes  {:5.1}x",
        json.len(),
        peak,
        ratio
    );
    assert!(
        ratio < 16.0,
        "{} bytes of JSON took {peak} bytes ({ratio:.0}x) while parsing",
        json.len()
    );
}
