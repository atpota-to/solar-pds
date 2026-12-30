//! The server.
//!
//! Two halves. `respond` turns one request into one response by asking the
//! store; it touches no socket, so it can be tested with plain values and
//! driven by anything. `serve` is the listener that drives it on an
//! operating system: one thread for each connection, blocking reads and
//! writes, and no timers of its own. Beside them `crawl` asks relays to read
//! this server, if it is given any, on a thread of its own.
//!
//! Anyone may read what is public: the repo as a CAR file, single records
//! and listings as JSON, proofs, blobs, and the stream of changes. An app
//! someone is signed in to, with an app password or with OAuth,
//! may write for them, and have its other requests passed on to the
//! services that answer those. What an account keeps in a space is read and
//! written by the methods of `space`, which has a table of them. What moves an account
//! to another server, or here, is in `moving`, and answers nobody unless the owner has
//! opened a door for it.

// What the tests in `tests/` share is written for this crate from outside.
// Those in here use it too, and then the crate has to have that name inside.
#[cfg(test)]
extern crate self as solarpds_server;
#[cfg(test)]
#[path = "../tests/space_support/mod.rs"]
mod space_support;
#[cfg(test)]
use space_support::oauth as oauth_support;

pub mod age;
mod busy;
mod clock;
mod crawl;
mod cursor;
pub mod identity;
mod moving;
mod oauth;
pub mod plc_directory;
mod respond;
mod serve;
mod space;

pub use crawl::{Crawl, Failed};
pub use oauth::{Ask, MAX_TOLD, Outside, Told, Trouble, Wanted};
pub use respond::{
    App, Body, Config, Events, Response, refusal, respond, write_response_head,
    write_whole_response,
};
pub use serve::{Limits, is_local, serve, shortcomings};

/// A word as it is typed into a shell: as it is, unless there is something in it
/// that a shell takes for more than itself.
pub fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:@%+=,~".contains(c);
    if !word.is_empty() && !word.starts_with(['~', '=']) && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn a_word_is_typed_as_it_is_or_in_quotes_that_hold_all_of_it() {
        for plain in ["/srv/pds", "did:plc:abc", "https://a.test/x", "a~b=c"] {
            assert_eq!(quoted(plain), plain);
        }
        assert_eq!(quoted("https://a.test/x?"), "'https://a.test/x?'");
        assert_eq!(quoted(""), "''");
        assert_eq!(quoted("~/pds"), "'~/pds'");
        assert_eq!(quoted("=ls"), "'=ls'");
        assert_eq!(quoted("it's; rm"), "'it'\\''s; rm'");
    }
}
