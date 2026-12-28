//! A write that runs out of memory while it sets something aside for an export.
//!
//! After such an error SQLite takes the whole transaction back by itself, and whatever is
//! done after it is kept, each statement on its own. So a write must not go on past it, as it
//! does past anything else that keeps it from setting something aside: it has to be made
//! whole or not at all. The same goes for a disk that cannot be read, which nothing here
//! can bring about.
//!
//! This is the only test in its file, since the limit it sets is for the whole program.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod goes_on_support;

use common::TempDir;
use goes_on_support::{DID, Held, POST, START, finish, gone, key, make_posts, record};
use rusqlite::Connection;
use solarpds_store::{RecordWrite, Store};

/// What SQLite may have in all, in bytes.
const MOST: i64 = 6 << 20;

/// The size of the posts. Each is read to be set aside, which takes as much memory at once.
const SIZE: usize = 60_000;

#[test]
fn a_write_is_made_whole_or_not_at_all() {
    let dir = TempDir::new("goes-on-no-memory");
    let path = dir.file("a.db");
    let store = Store::open(&path).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let text = |n: usize| format!("{n:05}{}", "x".repeat(SIZE));
    make_posts(&store, 0..30, 10, START + 1, &text);
    let looking = Connection::open(&path).unwrap();
    let limit = format!("PRAGMA hard_heap_limit = {MOST}");
    let set: i64 = looking.query_row(&limit, [], |row| row.get(0)).unwrap();
    assert_eq!(set, MOST);

    let filling = Connection::open_in_memory().unwrap();
    let mut fill = filling.prepare("SELECT randomblob(?1)").unwrap();
    let (mut made, mut failed) = (0, 0);
    // From hardly any memory left to more than enough. The post goes and comes back.
    for less in (0..MOST / 4096).rev() {
        let account = store.account(DID).unwrap().unwrap();
        let mut export = store.export_start(&account, None);
        let mut out = Vec::new();
        store.export_next(&mut export, &mut out, 1).unwrap();
        let before = Held::due(&looking, DID, None);
        let mut filled = fill.query([less * 4096]).unwrap();
        if filled.next().is_err() {
            continue;
        }
        let now = START + 2;
        let result = store.write(DID, &[gone("00015")], now);
        drop(filled);
        let after = Held::due(&looking, DID, None);
        if result.is_err() {
            assert_eq!(before, after, "with {less} pages taken");
            // It has changed nothing for the export either.
            finish(&store, &mut export, &mut out, 4096).unwrap();
            Held::of(&out).assert_is(&before, "after a write that failed");
            failed += 1;
            continue;
        }
        assert_ne!(before.commit, after.commit);
        let record = record(POST, &text(15));
        let back = RecordWrite::Create {
            collection: POST,
            rkey: "00015",
            record: &record,
        };
        store.write(DID, &[back], now).unwrap();
        made += 1;
        if made > 20 {
            break;
        }
    }
    println!("{failed} writes failed, then {made} were made");
    assert!(failed > 10, "{failed}");
    assert!(made > 20, "{made}");
}
