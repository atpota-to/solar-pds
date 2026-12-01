//! Probe, not a finding: how long the upgrade to version 9 takes on a
//! store that version 8 left with one long refresh-token chain (version 8
//! kept a row for every refresh of a session in use; see the review of
//! 53edacf, finding 5). Prints the time for each size.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
mod old_versions;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use std::time::Instant;

const DID: &str = "did:plc:mmmmmmmmmmmmmmmmmmmmmmmm";
const NOW: u64 = 1_800_000_000_000_000;

fn measure(rows: usize) {
    let dir = TempDir::new("review12-migration");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[9; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    drop(store);
    let mut conn = rusqlite::Connection::open(&path).unwrap();
    old_versions::back_to(&conn, 8);
    let tx = conn.transaction().unwrap();
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO refresh_token (id, account, app_password, expires, next_id)
                 VALUES (?1, 1, 'phone', ?2, ?3)",
            )
            .unwrap();
        let later = i64::try_from(NOW).unwrap() + 90 * 86_400_000_000;
        for i in 0..rows {
            let next = (i + 1 < rows).then(|| format!("token-{:043}", i + 1));
            insert
                .execute((format!("token-{i:043}"), later, next))
                .unwrap();
        }
    }
    tx.commit().unwrap();
    drop(conn);
    let began = Instant::now();
    let store = Store::open(&path).unwrap();
    let took = began.elapsed();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let sessions: i64 = conn
        .query_row("SELECT count(DISTINCT session) FROM refresh_token", [], |r| r.get(0))
        .unwrap();
    eprintln!("{rows} rows in one chain: the upgrade took {took:?}, {sessions} session(s)");
    drop(store);
}

#[test]
fn upgrade_times() {
    let sizes: Vec<usize> = std::env::var("ROWS")
        .unwrap_or_else(|_| "1000,4380".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    for rows in sizes {
        measure(rows);
    }
}
