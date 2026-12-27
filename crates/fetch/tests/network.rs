//! Requests to real servers over the internet. Not run by default: they
//! need the network, and say nothing about this code when the network is
//! down. `cargo test -p solarpds-fetch --test network -- --ignored`.
//!
//! Where the network intercepts TLS with a certificate authority of its
//! own, as some sandboxes and company networks do, those over TLS fail with
//! `UnknownIssuer`, which is the check working: only Mozilla's roots are
//! trusted.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_fetch::{Limits, request, request_public, txt};
use std::time::{Duration, Instant};

/// TLS with the roots compiled in, against a service the server will ask:
/// the PLC directory's health check, which changes nothing.
#[test]
#[ignore]
fn a_real_server_over_tls() {
    let answer = request(
        "GET",
        "https://plc.directory/_health",
        &[],
        &[],
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(answer.status, 200, "{answer:?}");
    println!("{}", String::from_utf8_lossy(&answer.body));
}

/// The same, asked as an address a stranger gave.
#[test]
#[ignore]
fn a_real_server_at_a_public_address() {
    let answer = request_public(
        "GET",
        "https://plc.directory/_health",
        &[],
        &[],
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(answer.status, 200, "{answer:?}");
}

/// Bluesky's own handle, which says whose it is in a TXT record. Not yet
/// seen to pass: where this was written, no name server gave TXT records.
#[test]
#[ignore]
fn a_real_txt_record() {
    let texts = txt(
        "_atproto.bsky.app",
        Instant::now() + Duration::from_secs(10),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let dids = texts.iter().filter(|text| text.starts_with("did=did:"));
    assert_eq!(dids.count(), 1, "{texts:?}");
}
