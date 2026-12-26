//! Spaces and a server that runs: what it says at its start of accounts whose
//! spaces are not on, and that it sees what the command line does beside it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod spaces_command;

use common::TempDir;
use solarpds_store::Store;
use spaces_command::{directory, fine, kem_of, key, now_micros, old, serve, store};

/// Nobody who has never heard of spaces must take the line for an error: it is
/// one, it says what they are and what can be done, it is not among the errors,
/// and there is none once there is nothing to do.
#[test]
fn at_its_start_the_server_says_in_one_line_that_spaces_are_not_on() {
    let dir = TempDir::new("spaces-start");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let (out, err) = serve(&dir, &[]).stop();
    assert_eq!(err, "");
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(
        out.starts_with("spaces, which some newer apps use, can be"),
        "{out}"
    );
    let command = format!("`solarpds spaces on s.db {}`", alice.did);
    assert!(out.contains(&command), "{out}");
    // The DID is left out of this: its letters are drawn by lot, and once they
    // had "key" among them.
    let words = out.replace(&alice.did, "").to_ascii_lowercase();
    for alarming in ["error", "warning", "fail", "wrong", "missing", "not", "key"] {
        assert!(!words.contains(alarming), "{out}");
    }

    // However many they are, it is one line.
    let bob = old(&dir, &directory, 4, true, None);
    let carol = old(&dir, &directory, 5, true, None);
    {
        let store = store(&dir);
        for i in 0..300u32 {
            store
                .create_account(&format!("did:web:n{i}.example.com"), &key(7), now_micros())
                .unwrap();
        }
    }
    let (out, err) = serve(&dir, &[]).stop();
    assert_eq!(err, "");
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.contains("303 of 303 accounts"), "{out}");
    assert!(out.contains("solarpds spaces list s.db"), "{out}");

    // Nor does it count those that are on, or that are not active.
    {
        let store = store(&dir);
        for i in 0..300u32 {
            store
                .deactivate(&format!("did:web:n{i}.example.com"), now_micros())
                .unwrap();
        }
    }
    let on = |did: &str| {
        fine(
            &dir,
            &["spaces", "on", "s.db", did, "--plc", &directory.url],
        );
    };
    on(&alice.did);
    let (out, _) = serve(&dir, &[]).stop();
    assert!(out.contains("2 of 3 accounts"), "{out}");
    on(&bob.did);
    let (out, _) = serve(&dir, &[]).stop();
    assert!(
        out.contains(&carol.did) && !out.contains("accounts"),
        "{out}"
    );
    on(&carol.did);
    assert_eq!(serve(&dir, &[]).stop(), (String::new(), String::new()));
}

/// Nothing is said on a server that has nobody on it yet, and whoever waited
/// for the first line and went away does not end the server.
#[test]
fn an_empty_server_says_nothing_and_one_nobody_listens_to_goes_on() {
    let dir = TempDir::new("spaces-start-empty");
    drop(Store::open(&dir.file("s.db")).unwrap());
    assert_eq!(serve(&dir, &[]).stop(), (String::new(), String::new()));

    old(&dir, &directory(), 3, true, None);
    for _ in 0..5 {
        let mut server = serve(&dir, &[]);
        server.hang_up();
        assert!(server.get("/xrpc/_health").contains("version"));
    }
}

/// A server that runs while an account's spaces are switched on gives the new
/// document from then on, and tells relays at once.
#[test]
fn a_running_server_sees_that_spaces_were_switched_on() {
    let dir = TempDir::new("spaces-beside");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let server = serve(&dir, &[]);
    let describe = format!("/xrpc/com.atproto.repo.describeRepo?repo={}", alice.did);
    assert!(!server.get(&describe).contains("atproto_kem"));
    let mut firehose = server.firehose();
    fine(
        &dir,
        &["spaces", "on", "s.db", &alice.did, "--plc", &directory.url],
    );
    let kem = kem_of(&dir, &alice.did).unwrap();
    let message = String::from_utf8_lossy(&firehose.next()).into_owned();
    assert!(message.contains("#identity"), "{message}");
    assert!(message.contains(&alice.did), "{message}");
    let described = server.get(&describe);
    assert!(
        described.contains(kem.strip_prefix("did:key:").unwrap()),
        "{described}"
    );
}
