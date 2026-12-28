//! Exports go on while their account is written to: each holds the repo as it stood when it
//! began, whatever is made, changed and deleted between its pieces.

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
use solarpds_store::{Error, Export, RecordWrite, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use std::collections::BTreeMap;

const OTHER: &str = "did:plc:vvvvvvvvvvvvvvvvvvvvvvvv";

/// No block in the test of many writes is larger than this, with its CID and its length.
const LARGEST: usize = 8000;

/// One of the exports that are going on in the test of many writes.
struct One {
    export: Export,
    did: &'static str,
    since: Option<Tid>,
    due: Held,
    out: Vec<u8>,
    /// How many writes were made to its account since its first piece.
    crossed: u32,
}

/// Where a record is: its collection and its record key.
type At = (String, String);

/// What is to be done at a place: a text for a new record or in place of the old one, or
/// nothing, to delete it.
type Batch = BTreeMap<At, Option<u64>>;

/// Some writes to an account whose records have these texts. Records that were deleted come
/// back as they were, and there are few texts, so that the same block goes and comes and is
/// at several places.
fn some_writes(
    rng: &mut Rng,
    have: &BTreeMap<At, u64>,
    before: &[(At, u64)],
    most: usize,
) -> Batch {
    let mut batch = Batch::new();
    for _ in 0..1 + rng.index(most) {
        // Nothing but new ones at the beginning.
        let kind = if have.len() < 200 { 0 } else { rng.below(5) };
        let old = |rng: &mut Rng| have.keys().nth(rng.index(have.len())).unwrap().clone();
        let (at, text) = match kind {
            0 | 1 => {
                let collection = ["a.b.like", "a.b.post", "z.y.follow"][rng.index(3)];
                let rkey = format!("{:05}", rng.below(4000));
                ((collection.to_owned(), rkey), Some(rng.below(30)))
            }
            2 if !before.is_empty() => {
                let (at, text) = before[rng.index(before.len())].clone();
                (at, Some(text))
            }
            2 | 3 => (old(rng), Some(rng.below(30))),
            _ => (old(rng), None),
        };
        batch.insert(at, text);
    }
    batch
}

/// Writes at random with up to four exports going on, each taken in pieces of random sizes
/// at random times. Returns how many ended whole, how many of those were written over in
/// between, and how often two of one account were going on at once.
fn round(seed: u64) -> (u32, u32, u32) {
    let dir = TempDir::new(&format!("goes-on-{seed}"));
    let path = dir.file("a.db");
    let mut rng = Rng::new(seed);
    let store = Store::open(&path).unwrap();
    let looking = Connection::open(&path).unwrap();
    looking.pragma_update(None, "query_only", true).unwrap();
    let mut now = START;
    let mut have: BTreeMap<&str, BTreeMap<At, u64>> = BTreeMap::new();
    for did in [DID, OTHER] {
        store.create_account(did, &key(), now).unwrap();
        have.insert(did, BTreeMap::new());
    }
    let mut before: Vec<(At, u64)> = Vec::new();
    let mut revs: Vec<Tid> = Vec::new();
    let mut going: Vec<One> = Vec::new();
    let (mut whole, mut crossed, mut side_by_side) = (0, 0, 0);
    let has_large = rng.chance(1, 4);
    for step in 0..260 {
        // The clock does not always move.
        now += rng.below(3) * 1000;
        let did = if rng.chance(5, 6) { DID } else { OTHER };
        let mine = have.get_mut(did).unwrap();
        let most = if step < 6 || rng.chance(1, 5) { 60 } else { 3 };
        let batch = some_writes(&mut rng, mine, &before, most);
        let made: Vec<(&At, Option<Vec<u8>>)> = batch
            .iter()
            .map(|(at, text)| {
                let text = text.map(|n| {
                    let times = if has_large && n % 7 == 0 { 900 } else { 1 };
                    record(&at.0, &format!("text {n}").repeat(times))
                });
                (at, text)
            })
            .collect();
        let writes: Vec<RecordWrite<'_>> = made
            .iter()
            .map(|(at, record)| {
                let (collection, rkey) = (at.0.as_str(), at.1.as_str());
                match record {
                    Some(record) if mine.contains_key(*at) => RecordWrite::Update {
                        collection,
                        rkey,
                        record,
                    },
                    Some(record) => RecordWrite::Create {
                        collection,
                        rkey,
                        record,
                    },
                    None => RecordWrite::Delete { collection, rkey },
                }
            })
            .collect();
        let done = store.write(did, &writes, now).unwrap();
        for (at, text) in batch {
            match text {
                Some(text) => {
                    mine.insert(at, text);
                }
                None => {
                    let text = mine.remove(&at).unwrap();
                    before.push((at, text));
                }
            }
        }
        if did == DID {
            revs.push(done.rev);
        }
        for one in &mut going {
            one.crossed += u32::from(one.did == did && !one.out.is_empty() && done.seq.is_some());
        }

        while going.len() < 4 && rng.chance(1, 3) {
            let did = if rng.chance(5, 6) { DID } else { OTHER };
            let since = (did == DID && !revs.is_empty() && rng.chance(1, 2))
                .then(|| revs[rng.index(revs.len())]);
            let account = store.account(did).unwrap().unwrap();
            going.push(One {
                export: store.export_start(&account, since),
                did,
                since,
                due: Held::due(&looking, did, since),
                out: Vec::new(),
                crossed: 0,
            });
        }
        side_by_side += u32::from(going.iter().filter(|one| one.did == DID).count() > 1);

        going.retain_mut(|one| {
            if rng.chance(1, 3) {
                return true;
            }
            let what = format!("seed {seed}, step {step}, since {:?}", one.since);
            let target = [1, 300, 2000, 9000][rng.index(4)];
            let had = one.out.len();
            let more = store
                .export_next(&mut one.export, &mut one.out, target)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(one.out.len() - had < target + LARGEST, "{what}");
            let report = one.export.report();
            assert_eq!(report.bytes as usize, one.out.len(), "{what}");
            assert_eq!(one.export.is_done(), !more, "{what}");
            if !more {
                Held::of(&one.out).assert_is(&one.due, &what);
                let blocks: u64 = one.due.blocks.values().sum();
                assert_eq!(report.nodes + report.records, blocks, "{what}");
                whole += 1;
                crossed += u32::from(one.crossed > 0);
            }
            more
        });
        // One whose reader has gone away.
        if rng.chance(1, 40) {
            going.pop();
        }
    }
    (whole, crossed, side_by_side)
}

#[test]
fn many_writes_between_the_pieces() {
    let (mut whole, mut crossed, mut side_by_side) = (0, 0, 0);
    for seed in 1..=5 {
        let (w, c, s) = round(seed);
        whole += w;
        crossed += c;
        side_by_side += s;
    }
    println!("{whole} exports whole, {crossed} of them written over in between");
    assert!(crossed > 100, "{crossed} of {whole}");
    assert!(side_by_side > 100, "{side_by_side}");
}

/// A store with an account that has some posts, and an export of it of which the first piece
/// has been taken. None of the posts is in that.
struct Begun {
    dir: TempDir,
    store: Store,
    export: Export,
    out: Vec<u8>,
    due: Held,
}

impl Begun {
    fn new(name: &str) -> Begun {
        let dir = TempDir::new(name);
        let store = Store::open(&dir.file("a.db")).unwrap();
        store.create_account(DID, &key(), START).unwrap();
        make_posts(&store, 0..200, 200, START + 1, &|n| format!("post {n}"));
        let account = store.account(DID).unwrap().unwrap();
        let mut begun = Begun {
            due: Held::due(&Connection::open(dir.file("a.db")).unwrap(), DID, None),
            export: store.export_start(&account, None),
            out: Vec::new(),
            store,
            dir,
        };
        assert!(begun.next().unwrap());
        begun
    }

    fn next(&mut self) -> Result<bool, Error> {
        self.store.export_next(&mut self.export, &mut self.out, 500)
    }

    fn delete(&self, rkey: &str) {
        self.store.write(DID, &[gone(rkey)], START + 2).unwrap();
    }

    fn ends_whole(mut self) {
        finish(&self.store, &mut self.export, &mut self.out, 500).unwrap();
        Held::of(&self.out).assert_is(&self.due, "at the end");
    }

    /// Whatever has happened, the next piece is refused, and nothing is added to the file.
    fn has_ended(mut self) {
        let had = self.out.len();
        for _ in 0..2 {
            let next = self.next();
            assert!(matches!(next, Err(Error::Changed)), "{next:?}");
            assert_eq!(self.out.len(), had);
        }
        assert!(!self.export.is_done());
    }
}

/// Only what this store writes is known here. Another process that writes to the account
/// ends its exports, also if this one writes after it.
#[test]
fn a_write_by_somebody_else_ends_it() {
    for (name, writes_before, writes_after) in [
        ("by-others", false, false),
        ("by-others-before", true, false),
        ("by-others-after", false, true),
        ("by-others-between", true, true),
    ] {
        let begun = Begun::new(name);
        if writes_before {
            begun.delete("00150");
        }
        let other = Store::open(&begun.dir.file("a.db")).unwrap();
        other.write(DID, &[gone("00160")], START + 3).unwrap();
        if writes_after {
            begun.delete("00170");
        }
        begun.has_ended();
    }
}

/// One of another account in the store does not, by whichever process.
#[test]
fn a_write_to_another_account_does_not() {
    let begun = Begun::new("another-account");
    let post = record(POST, "hello");
    let hello = |rkey| RecordWrite::Create {
        collection: POST,
        rkey,
        record: &post,
    };
    begun.store.create_account(OTHER, &key(), START).unwrap();
    begun.store.write(OTHER, &[hello("1")], START + 2).unwrap();
    begun.delete("00150");
    let other = Store::open(&begun.dir.file("a.db")).unwrap();
    other.write(OTHER, &[hello("2")], START + 3).unwrap();
    begun.delete("00160");
    other.write(OTHER, &[hello("3")], START + 4).unwrap();
    begun.ends_whole();
}

/// An export under which nobody has written goes on past the deactivation of its account, as
/// it always did. One that goes on past a write cannot tell any more what an import does to
/// an account that is not active, and ends.
#[test]
fn a_deactivated_account() {
    let begun = Begun::new("deactivated");
    begun.store.deactivate(DID, START + 3).unwrap();
    begun.ends_whole();

    for is_active_again in [false, true] {
        let begun = Begun::new(&format!("deactivated-{is_active_again}"));
        begun.delete("00150");
        begun.store.deactivate(DID, START + 3).unwrap();
        if is_active_again {
            begun.store.activate(DID, START + 4).unwrap();
        }
        begun.has_ended();
    }
}

/// An identity set anew is another event of the account that an export has not heard of. It
/// ends one that goes on past a write, and not one under which nobody has written.
#[test]
fn a_new_handle() {
    for is_followed in [false, true] {
        let begun = Begun::new(&format!("new-handle-{is_followed}"));
        if is_followed {
            begun.delete("00150");
        }
        let owner = Store::open(&begun.dir.file("a.db")).unwrap();
        // An empty document: what is in it is for the caller to have looked at.
        owner
            .set_identity(DID, Some("new.test"), &[0xa0], START + 3)
            .unwrap();
        if is_followed {
            begun.has_ended();
        } else {
            begun.ends_whole();
        }
    }
}

/// So that nobody is kept from writing: a record that cannot be set aside, here one whose
/// CID is damaged, ends the export and not the write.
#[test]
fn what_cannot_be_set_aside_does_not_fail_the_write() {
    let begun = Begun::new("damaged");
    let conn = Connection::open(begun.dir.file("a.db")).unwrap();
    let damaged = conn.execute("UPDATE record SET cid = x'01' WHERE rkey = '00150'", []);
    assert_eq!(damaged.unwrap(), 1);
    begun.delete("00150");
    let account = begun.store.account(DID).unwrap().unwrap();
    let gone = begun.store.record(&account, POST, "00150").unwrap();
    assert!(gone.is_none());
    begun.has_ended();
}

/// A write that fails when it has set everything aside already changes nothing for an
/// export: one whose event cannot be put in, and one that cannot be committed when all else
/// is done.
#[test]
fn a_write_that_fails_changes_nothing() {
    let begun = Begun::new("fails");
    let conn = Connection::open(begun.dir.file("a.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE never (id INTEGER PRIMARY KEY);
         CREATE TABLE missing (id INTEGER REFERENCES never (id) DEFERRABLE INITIALLY DEFERRED)",
    )
    .unwrap();
    for (then, why) in [
        ("SELECT RAISE(ABORT, 'not now')", "not now"),
        ("INSERT INTO missing VALUES (1)", "FOREIGN KEY"),
    ] {
        for is_followed in [false, true] {
            let trigger = "CREATE TRIGGER fails BEFORE INSERT ON event BEGIN";
            conn.execute_batch(&format!("{trigger} {then}; END"))
                .unwrap();
            let failed = begun.store.write(DID, &[gone("00160")], START + 2);
            let said = failed.unwrap_err().to_string();
            assert!(said.contains(why), "{said}");
            conn.execute_batch("DROP TRIGGER fails").unwrap();
            if !is_followed {
                begun.delete(if why == "not now" { "00150" } else { "00170" });
            }
        }
    }
    begun.ends_whole();
}

/// A piece that fails when it has what was set aside in it already, here for a damaged
/// record further on, leaves all of that for the next.
#[test]
fn a_piece_that_fails_keeps_what_was_set_aside() {
    let mut begun = Begun::new("failed-piece");
    begun.delete("00150");
    let conn = Connection::open(begun.dir.file("a.db")).unwrap();
    let cid: Vec<u8> = conn
        .query_row("SELECT cid FROM record WHERE rkey = '00160'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let put = |cid: &[u8]| {
        let sql = "UPDATE record SET cid = ?1 WHERE rkey = '00160'";
        assert_eq!(conn.execute(sql, [cid]).unwrap(), 1);
    };
    put(&[1]);
    let (had, report) = (begun.out.len(), begun.export.report());
    for _ in 0..2 {
        let next = begun
            .store
            .export_next(&mut begun.export, &mut begun.out, usize::MAX);
        assert!(matches!(next, Err(Error::Corrupt(_))), "{next:?}");
        assert_eq!((begun.out.len(), begun.export.report()), (had, report));
    }
    put(&cid);
    begun.ends_whole();
}

/// An export that is the commit alone has it from the beginning, and no write has anything
/// to do with it. One that is begun of an account as it was before the last write has none.
#[test]
fn the_commit_is_read_as_the_export_begins() {
    let begun = Begun::new("commit-alone");
    let account = begun.store.account(DID).unwrap().unwrap();
    let mut alone = begun.store.export_start(&account, Some(account.rev));
    assert!(alone.commit_only());
    begun.delete("00150");
    let mut out = Vec::new();
    finish(&begun.store, &mut alone, &mut out, 500).unwrap();
    assert_eq!(Held::of(&out).commit, *account.commit.as_bytes());
    assert!(Held::of(&out).blocks.is_empty());

    for since in [None, Some(account.rev)] {
        let mut late = begun.store.export_start(&account, since);
        let mut out = Vec::new();
        let next = begun.store.export_next(&mut late, &mut out, 500);
        assert!(matches!(next, Err(Error::Changed)), "{next:?}");
        assert!(out.is_empty());
    }
}

/// Revisions are looked at only once a write has been made. An export under which nobody
/// writes sends all there is, also from a store whose blocks have later revisions than their
/// commit, which none should have.
#[test]
fn without_a_write_no_block_is_passed_over() {
    let begun = Begun::new("later-revisions");
    let conn = Connection::open(begun.dir.file("a.db")).unwrap();
    for table in ["node", "record"] {
        let sql = format!("UPDATE {table} SET rev = rev + 1");
        assert!(conn.execute(&sql, []).unwrap() > 10);
    }
    begun.ends_whole();
}

/// How many bytes this thread has read from files.
#[cfg(target_os = "linux")]
fn has_read() -> usize {
    let io = std::fs::read_to_string("/proc/thread-self/io").unwrap();
    let line = io.lines().find_map(|line| line.strip_prefix("rchar: "));
    line.unwrap().parse().unwrap()
}

/// An export since a revision comes to its blocks in the order that they were written in, and
/// is done with the last of its own. So it does not read what was written while its reader
/// had stopped, only to pass it over.
#[cfg(target_os = "linux")]
#[test]
fn one_since_a_revision_does_not_read_what_is_newer() {
    let mut begun = Begun::new("newer");
    begun.store.set_cache_kib(64).unwrap();
    let since = begun.store.account(DID).unwrap().unwrap().rev;
    make_posts(&begun.store, 200..201, 1, START + 2, &|_| "due".to_owned());
    let account = begun.store.account(DID).unwrap().unwrap();
    let mut export = begun.store.export_start(&account, Some(since));
    let mut out = Vec::new();
    assert!(begun.store.export_next(&mut export, &mut out, 1).unwrap());
    make_posts(&begun.store, 201..4000, 200, START + 3, &|_| {
        "x".repeat(300)
    });
    let before = has_read();
    finish(&begun.store, &mut export, &mut out, 500).unwrap();
    let read = has_read() - before;
    println!("{} bytes, for which {read} were read", out.len());
    // To pass over the newer records takes two million of them, and over the nodes four.
    assert!(read < 300_000, "{read}");
}
