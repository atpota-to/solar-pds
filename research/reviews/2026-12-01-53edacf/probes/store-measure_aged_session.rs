//! Probe, not a finding test: the time of one refresh and one sign-in for
//! an account whose session has made N refreshes, its rows put in place
//! directly as 53edacf would have left them (each used token pointing at
//! the next, past its grace; the newest good for 90 days).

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
use std::time::Instant;

const DID: &str = "did:plc:ssssssssssssssssssssssss";
const NOW: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 3600 * 1_000_000;
const DAY: u64 = 24 * HOUR;
const GRACE: u64 = 2 * HOUR;

#[test]
fn measure_aged_sessions() {
    let sizes: Vec<usize> = std::env::var("CHAINS")
        .unwrap_or("1000,4380,13140,50000".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    for n in sizes {
        let dir = TempDir::new(&format!("review11-aged-{n}"));
        let store = Store::open(&dir.file("s.db")).unwrap();
        let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
        store.create_account(DID, &key, NOW).unwrap();
        let account = store.account(DID).unwrap().unwrap();
        store
            .create_app_password(&account, "phone", false, NOW)
            .unwrap();
        let now = NOW + n as u64 * 2 * HOUR;
        {
            let mut conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
            let tx = conn.transaction().unwrap();
            for i in 0..n {
                let used_at = NOW + (i as u64 + 1) * 2 * HOUR;
                tx.execute(
                    "INSERT INTO refresh_token (id, account, app_password, expires, next_id)
                     VALUES (?1, ?2, 'phone', ?3, ?4)",
                    (
                        format!("{i:064x}"),
                        account.id,
                        (used_at + GRACE - 1) as i64,
                        format!("{:064x}", i + 1),
                    ),
                )
                .unwrap();
            }
            tx.execute(
                "INSERT INTO refresh_token (id, account, app_password, expires) VALUES (?1, ?2, 'phone', ?3)",
                (format!("{n:064x}"), account.id, (now + 90 * DAY) as i64),
            )
            .unwrap();
            tx.commit().unwrap();
        }
        let began = Instant::now();
        let used = store
            .use_refresh_token(&format!("{n:064x}"), "next", now + HOUR, GRACE, now + 91 * DAY)
            .unwrap();
        let refresh = began.elapsed();
        assert!(used.is_some());
        let began = Instant::now();
        store
            .keep_refresh_token("other", &account, "phone", now + 92 * DAY, now + 2 * HOUR)
            .unwrap();
        let sign_in = began.elapsed();
        let began = Instant::now();
        assert!(store.revoke_refresh_token("next").unwrap());
        let sign_out = began.elapsed();
        eprintln!(
            "{n} refreshes behind the session: a refresh {refresh:?}, another sign-in {sign_in:?}, signing out {sign_out:?}"
        );
    }
}
