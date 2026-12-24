//! Who writes in a space once it has come here, when nobody here asked for the
//! copy but it was given, as by the `move-out` of another Solar PDS; and what an
//! account pays for what is kept of moves, if it never moved and if it did.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::Connection;
use solarpds_space::Policy;
use solarpds_store::space::{CameFrom, Outcome, Owed};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, Tid};
use space_support::{
    ALICE, BOB, FAR, START, account, make_tables, put, record, space, uri, without_taken_out,
};
use std::path::Path;

const SECOND: u64 = 1_000_000;

/// Whoever is let in to write.
fn anyone() -> Policy {
    let json = br#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
    Policy::read(&solarpds_drisl::from_json(json).unwrap()).unwrap()
}

/// How a copy comes here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    /// `move-in` asks for it, and says from when on it may lack something.
    Asked,
    /// Another server's `move-out`, or any app, gives it by `importSpaceMeta`.
    Given,
}

/// When Alice writes in her own space, if she does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hers {
    /// Not at all.
    Never,
    /// Before Bob does.
    First,
    /// After him, so that the copy knows of a write later than his.
    Last,
}

/// Writes one record.
fn write(store: &Store, who: &Account, uri: &str, text: &str, now: u64) -> (Tid, [u8; 32]) {
    let bytes = record("com.example.note", text, &[]);
    store
        .space_write(who, space(uri), &[put("com.example.note/a", &bytes)], now)
        .unwrap()
        .unwrap();
    let head = store.space_head(who, space(uri)).unwrap().unwrap();
    (head.rev, head.data)
}

/// Tells this server, as the host of its own spaces, all that it is owed.
fn judge(store: &Store, now: u64) {
    for owed in store.space_owed(100).unwrap() {
        let Owed::Judge {
            space: uri,
            did,
            rev,
            data,
            ..
        } = &owed
        else {
            continue;
        };
        let hosted = store.hosted_space(space(uri.as_str())).unwrap().unwrap();
        let heard = store.space_wrote(
            &hosted,
            hosted.policy(),
            Did::new(did).unwrap(),
            *rev,
            data,
            now,
        );
        let outcome = if heard.is_ok() {
            Outcome::Told
        } else {
            Outcome::Refused
        };
        store.space_outcome(&owed, outcome, now).unwrap();
    }
}

/// Who writes in a space, by what this server says as its host.
fn writers(db: &Path, uri: &str) -> Vec<String> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT w.did FROM space_writer w JOIN space s ON s.id = w.space
             WHERE s.uri = ?1 AND w.removed IS NULL ORDER BY w.did",
        )
        .unwrap();
    let found = stmt.query_map([uri], |row| row.get(0)).unwrap();
    found.collect::<Result<_, _>>().unwrap()
}

/// Bob has his account here and writes in Alice's space, which is at the old
/// server. She takes him out of its writers there, and moves here a while later.
/// Gives who writes in it once she is active here, and once she has taken him out
/// here as well and is active here anew. `says` is whether the old server is one of
/// these, whose copy says who was taken out, or like the reference.
fn after_the_move(by: By, hers: Hers, says: bool) -> [Vec<String>; 2] {
    let dir = TempDir::new(&format!("since-{by:?}-{hers:?}-{says}"));
    let (here, old) = (dir.file("here.db"), dir.file("old.db"));
    let (at_here, at_old) = (Store::open(&here).unwrap(), Store::open(&old).unwrap());
    let (alice, bob) = (account(&at_here, ALICE, true), account(&at_here, BOB, true));
    let keeper = account(&at_old, ALICE, true);
    at_here.deactivate(ALICE, START).unwrap();
    let own = uri(ALICE, "own");
    at_old
        .space_create(&keeper, space(&own), &anyone(), START)
        .unwrap();
    let mut now = START + SECOND;
    if hers == Hers::First {
        write(&at_old, &keeper, &own, "hers", now);
    }
    // He writes, and the old server hears of it and takes it.
    now += SECOND;
    let (rev, data) = write(&at_here, &bob, &own, "his", now);
    let hosted = at_old.hosted_space(space(&own)).unwrap().unwrap();
    let him = Did::new(BOB).unwrap();
    at_old
        .space_wrote(&hosted, hosted.policy(), him, rev, &data, now)
        .unwrap();
    for owed in at_here.space_owed(10).unwrap() {
        at_here.space_outcome(&owed, Outcome::Told, now).unwrap();
    }
    if hers == Hers::Last {
        now += SECOND;
        write(&at_old, &keeper, &own, "hers", now);
    }
    // She takes him out. That is an hour before she moves.
    now += SECOND;
    assert!(
        at_old
            .space_writer_remove(&hosted, him, now)
            .unwrap()
            .is_some()
    );
    now += 3600 * SECOND;
    let since = at_here.space_copy_since(space(&own), now).unwrap();
    let mut copy = Vec::new();
    at_old.space_meta_export(&hosted, &mut copy).unwrap();
    if !says {
        copy = without_taken_out(&copy);
    }
    now += SECOND;
    let came = match by {
        By::Asked => at_here
            .space_meta_import_from(
                &alice,
                space(&own),
                &mut &copy[..],
                CameFrom {
                    server: "https://old.test",
                    repo_follows: false,
                    since: Some(since),
                    listed: None,
                },
                now,
            )
            .map(|(came, _)| came),
        By::Given => at_here.space_meta_import(&alice, space(&own), &mut &copy[..], now),
    };
    came.unwrap();
    now += SECOND;
    at_here.activate(ALICE, now).unwrap();
    judge(&at_here, now);
    let found = || {
        let mut found = writers(&here, &own);
        found.retain(|did| did != ALICE);
        found
    };
    let first = found();
    now += SECOND;
    let hosted = at_here.hosted_space(space(&own)).unwrap().unwrap();
    at_here.space_writer_remove(&hosted, him, now).unwrap();
    at_here.deactivate(ALICE, now + 1).unwrap();
    at_here.activate(ALICE, now + SECOND).unwrap();
    judge(&at_here, now + SECOND);
    [first, found()]
}

/// `docs/spaces.md`: "Whoever the old server had refused or taken out by the time
/// of the copy stays out until they write again."
#[test]
fn who_was_taken_out_before_the_copy_was_asked_for_stays_out() {
    for hers in [Hers::Never, Hers::First, Hers::Last] {
        for says in [true, false] {
            let [found, _] = after_the_move(By::Asked, hers, says);
            assert_eq!(found, Vec::<String>::new(), "{hers:?} {says}");
        }
    }
}

/// What is given to the server the account goes to does not say when the copy was
/// made. One of these servers says in it who was taken out, and they stay out.
#[test]
fn who_was_taken_out_before_a_copy_was_given_that_says_so_stays_out() {
    for hers in [Hers::Never, Hers::First, Hers::Last] {
        let [found, _] = after_the_move(By::Given, hers, true);
        assert_eq!(found, Vec::<String>::new(), "{hers:?}");
    }
}

/// The reference's server does not say it. The newest write that the copy knows of
/// stands for when it was made. Somebody who wrote later than that may have done so
/// after the copy, so they are let in again by the rule and have to be taken out once
/// more, as is said there too.
#[test]
fn who_wrote_last_and_was_taken_out_is_to_be_taken_out_once_more_if_the_copy_says_nothing() {
    let (him, nobody) = (vec![BOB.to_owned()], Vec::new());
    for (hers, first) in [
        (Hers::Never, &him),
        (Hers::First, &him),
        (Hers::Last, &nobody),
    ] {
        let [found, then] = after_the_move(By::Given, hers, false);
        assert_eq!(&found, first, "{hers:?}");
        assert_eq!(then, nobody, "{hers:?}");
    }
}

/// The pages and the commits of one write in the log.
fn logged(db: &Path) -> (usize, usize) {
    let wal = std::fs::read(format!("{}-wal", db.display())).unwrap();
    if wal.is_empty() {
        return (0, 0);
    }
    let word = |at: usize| u32::from_be_bytes(wal[at..at + 4].try_into().unwrap());
    let frame = 24 + word(8) as usize;
    let live: Vec<usize> = (32..wal.len())
        .step_by(frame)
        .take_while(|at| at + frame <= wal.len() && wal[at + 8..at + 16] == wal[16..24])
        .collect();
    let commits = live.iter().filter(|at| word(**at + 4) != 0).count();
    (live.len(), commits)
}

/// Whoever never moves has no table of it, no row and no mark anywhere, and a
/// write costs whoever moved, and has a row of each space, no page more.
#[test]
fn nobody_pays_on_a_write_for_what_is_kept_of_moves() {
    let dir = TempDir::new("since-costs");
    let mut costs = Vec::new();
    for moved in [false, true] {
        let db = dir.file(&format!("{moved}.db"));
        let store = Store::open(&db).unwrap();
        let alice = account(&store, ALICE, true);
        make_tables(&store, &alice);
        let conn = Connection::open(&db).unwrap();
        let count = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        let uris: Vec<String> = (0..40).map(|n| uri(FAR, &format!("room{n:02}"))).collect();
        for uri in &uris {
            write(&store, &alice, uri, "before", START);
        }
        if moved {
            for uri in &uris {
                assert_eq!(store.space_same(&alice, space(uri)).unwrap(), None);
                let head = store.space_head(&alice, space(uri)).unwrap().unwrap();
                let same = solarpds_store::space::SameAt {
                    server: "https://old.test".to_owned(),
                    went: false,
                    settings: solarpds_store::space::Settings::Not,
                    here: head.data,
                    there: Some((head.rev, head.data)),
                };
                store.space_same_keep(&alice, space(uri), &same).unwrap();
            }
        }
        let has = "SELECT count(*) FROM sqlite_master WHERE name = 'same_at'";
        assert_eq!(count(has), i64::from(moved));
        assert_eq!(count("SELECT count(*) FROM space_since"), 0);
        let marks = "SELECT count(*) FROM space_repo WHERE source_rev IS NOT NULL OR source_data IS NOT NULL";
        assert_eq!(count(marks), 0);
        let mut pages = Vec::new();
        for (n, uri) in uris.iter().enumerate() {
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .unwrap();
            write(
                &store,
                &alice,
                uri,
                "after",
                START + SECOND * (n as u64 + 1),
            );
            pages.push(logged(&db));
        }
        // And a space of her own, made, deleted and made anew.
        let own = uri(ALICE, "own");
        for n in 0..2 {
            let now = START + SECOND * (100 + n);
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .unwrap();
            store
                .space_create(&alice, space(&own), &anyone(), now)
                .unwrap();
            pages.push(logged(&db));
            let hosted = store.hosted_space(space(&own)).unwrap().unwrap();
            store.space_delete(&hosted, now + 1).unwrap();
        }
        assert_eq!(count(has), i64::from(moved));
        costs.push(pages);
    }
    println!("pages and commits: {:?}", costs[0]);
    assert_eq!(costs[0], costs[1]);
}
