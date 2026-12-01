//! A request to a real server over the internet. Not run by default: it
//! needs the network, and says nothing about this code when the network is
//! down. `cargo test -p solarpds-fetch --test network -- --ignored`.
//!
//! Where the network intercepts TLS with a certificate authority of its
//! own, as some sandboxes and company networks do, this fails with
//! `UnknownIssuer`, which is the check working: only Mozilla's roots are
//! trusted.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_fetch::{Limits, request};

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
