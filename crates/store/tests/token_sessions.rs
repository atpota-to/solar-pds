//! Refresh tokens kept before version 9 of the schema, which wrote down no
//! session, are given theirs when the store is opened: each token the
//! session of the first token of its chain. Signing out with any of them
//! then ends that session and no other.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod old_versions;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;

const DID: &str = "did:plc:tttttttttttttttttttttttt";
const NOW: u64 = 1_800_000_000_000_000;
const DAY: u64 = 24 * 60 * 60 * 1_000_000;

#[test]
fn chains_from_before_version_9_are_given_their_sessions() {
    let dir = TempDir::new("token-sessions");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[9; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    old_versions::back_to(&conn, 8);
    // Two sessions as version 8 kept them: x, used, then y, used, then z;
    // and q, never used.
    let later = i64::try_from(NOW + 90 * DAY).unwrap();
    for (id, next) in [("x", Some("y")), ("y", Some("z")), ("z", None), ("q", None)] {
        conn.execute(
            "INSERT INTO refresh_token (id, account, app_password, expires, next_id)
             VALUES (?1, 1, 'phone', ?2, ?3)",
            (id, later, next),
        )
        .unwrap();
    }
    drop(conn);

    let store = Store::open(&path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let sessions: Vec<(String, String)> = conn
        .prepare("SELECT id, session FROM refresh_token ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let pairs: Vec<(&str, &str)> = sessions
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    assert_eq!(pairs, [("q", "q"), ("x", "x"), ("y", "x"), ("z", "x")]);

    // Signing out with the last of the chain ends all of it, and not q.
    assert!(store.revoke_refresh_token("z").unwrap());
    let left: Vec<String> = conn
        .prepare("SELECT id FROM refresh_token ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(left, ["q"]);
    // A refresh of q carries on its session under the new naming.
    let used = store
        .use_refresh_token("q", "r", NOW + 1, 1, NOW + 90 * DAY)
        .unwrap()
        .unwrap();
    assert_eq!(used.next_id, "q.r");
}
