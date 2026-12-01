//! Review harness: runs `parse` over a corpus of request heads so its verdicts
//! can be compared with other HTTP parsers (h11, Node's llhttp, Go net/http).
//!
//! Does nothing unless `REVIEW_CORPUS` names a file of hex-encoded inputs, one
//! per line; writes one tab-separated verdict per line to `REVIEW_OUT`.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_http::{Body, parse};
use std::fmt::Write as _;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn verdicts_for_a_corpus() {
    let (Ok(corpus), Ok(out)) = (std::env::var("REVIEW_CORPUS"), std::env::var("REVIEW_OUT"))
    else {
        return;
    };
    let mut report = String::new();
    for line in std::fs::read_to_string(corpus).unwrap().lines() {
        let bytes = unhex(line.trim());
        match parse(&bytes, 16 * 1024) {
            Ok(Some((r, used))) => {
                let body = match r.body {
                    Body::None => "none".to_owned(),
                    Body::Length(n) => format!("len:{n}"),
                    Body::Chunked => "chunked".to_owned(),
                };
                let target = match r.query {
                    Some(q) => format!("{}?{}", r.path, q),
                    None => r.path.to_owned(),
                };
                writeln!(
                    report,
                    "ok\t{}\t{}\t{}\t{}\t{}\t{}",
                    r.method,
                    target.escape_default(),
                    if r.http11 { "1.1" } else { "1.0" },
                    if r.keep_alive { "ka" } else { "close" },
                    body,
                    used
                )
                .unwrap();
            }
            Ok(None) => writeln!(report, "incomplete").unwrap(),
            Err(e) => writeln!(report, "err\t{e:?}\t{}", e.status()).unwrap(),
        }
    }
    std::fs::write(out, report).unwrap();
}
