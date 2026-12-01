//! b47de1f has `revoke_refresh_token` (crates/store/src/session.rs) end
//! every token of the session, "before it or after it", so that "one signed
//! out with after it was used must not leave its replacement good". The
//! walk forward starts from the given token's own row, and a used token's
//! row is kept only for its two hours of grace: the next refresh or
//! sign-in of the account after that clears it away. Signing out with it
//! then finds nothing, and the replacement it was given lives on for its
//! ninety days. docs/server.md says "Signing out now ends every token of
//! the session, those before the one given and those after it"; that holds
//! only for two hours after the token was used.
//!
//! The case it was meant for, from the review of e712020: someone with a
//! copy of the refresh token uses it first; the owner's app still holds
//! the copied token. The app is offline or closed for a few hours, the
//! copier refreshes as a client does, and then the owner signs out with
//! the token the app holds. The copier's session goes on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;

const DID: &str = "did:plc:ssssssssssssssssssssssss";
const NOW: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 3600 * 1_000_000;
const DAY: u64 = 24 * HOUR;
/// What the server gives a used token: two hours.
const GRACE: u64 = 2 * HOUR;

fn store(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    store
        .keep_refresh_token("copied", &account, "phone", NOW + 90 * DAY, NOW)
        .unwrap();
    store
}

/// Whether a refresh token still gives a session at `at`.
fn good(store: &Store, id: &str, at: u64) -> bool {
    store
        .use_refresh_token(id, &format!("{id}-next-{at}"), at, GRACE, at + 90 * DAY)
        .unwrap()
        .is_some()
}

#[test]
fn signing_out_with_a_used_token_after_its_grace_leaves_the_session() {
    let dir = TempDir::new("review10-sign-out-after-grace");
    let store = store(&dir);
    // The copier refreshes first, and again three hours later.
    let theirs = store
        .use_refresh_token("copied", "theirs", NOW + HOUR, GRACE, NOW + HOUR + 90 * DAY)
        .unwrap()
        .unwrap()
        .next_id;
    let later = store
        .use_refresh_token(
            &theirs,
            "theirs-later",
            NOW + 4 * HOUR,
            GRACE,
            NOW + 4 * HOUR + 90 * DAY,
        )
        .unwrap()
        .unwrap()
        .next_id;
    // The owner signs out with the token the app holds.
    let found = store.revoke_refresh_token("copied").unwrap();
    assert!(
        !good(&store, &later, NOW + 5 * HOUR),
        "signed out with the session's first token (found: {found}), and yet the \
         session the copy was refreshed into still refreshes"
    );
}

#[test]
fn signing_out_with_a_used_token_within_its_grace_ends_the_session() {
    // The control: the same within the two hours, which b47de1f mends.
    let dir = TempDir::new("review10-sign-out-within-grace");
    let store = store(&dir);
    let theirs = store
        .use_refresh_token("copied", "theirs", NOW + HOUR, GRACE, NOW + HOUR + 90 * DAY)
        .unwrap()
        .unwrap()
        .next_id;
    assert!(store.revoke_refresh_token("copied").unwrap());
    assert!(!good(&store, &theirs, NOW + 2 * HOUR));
}
