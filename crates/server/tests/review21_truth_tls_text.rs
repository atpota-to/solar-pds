//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! What the documents say is most likely to stop a real app is the one thing
//! its author is told least about.
//!
//! `docs/trying-it.md` says that an app whose host speaks nothing newer than
//! TLS 1.2 cannot be let in, and `docs/oauth.md` lists it among what differs
//! from the reference. The author of such an app is told "the client's
//! metadata document could not be reached", of an address that everything
//! else they have reaches, and the reason is only in the log of a server in
//! somebody else's house. That this server asks over TLS 1.3 alone is the
//! same whoever asks and whatever the address, so to say it each time tells a
//! stranger nothing about the network it is on.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod oauth_support;

use oauth_support::*;
use solarpds_server::Trouble;

/// What an app is told when its document cannot be had for this reason.
fn told(name: &str, why: Trouble) -> String {
    let server = start(name);
    let app = Client::public(1);
    server.world.fail(CLIENT, why);
    let reply = app.push(&server, "atproto", &[]);
    assert_eq!(reply.error(), (400, "invalid_client_metadata".into()));
    reply.json()["error_description"].as_str().unwrap().into()
}

#[test]
fn an_app_on_a_host_with_no_tls_1_3_is_told_that_it_takes_that() {
    // The words `rustls` has for a host that knows only 1.2.
    let why = "received fatal alert: ProtocolVersion";
    let said = told("review21-truth-tls", Trouble::Unreachable(why.into()));
    assert!(said.contains("TLS 1.3"), "{said}");
}

/// The control: what else is wrong with a document's host is told.
#[test]
fn an_app_whose_document_is_not_there_is_told_what_its_host_answered() {
    let said = told("review21-truth-404", Trouble::Status(404));
    assert!(said.contains("404"), "{said}");
}
