//! Reading a repo in a space, held to a simple model of what is in it: pages of
//! records and of blobs, the log from any place in it, and which spaces an
//! account is in.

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
use solarpds_drisl::Cid;
use solarpds_space::star;
use solarpds_store::space::{SpaceHead, SpaceOp, SpaceWrite};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, Nsid, Tid};
use solarpds_testkit::Rng;
use space_support::{
    ALICE, BOB, FAR, PERSONAL, START, account, host, lose, number, on_disk, path, put, record,
    show, space, uri,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Names that sort differently with and without what comes after them.
const COLLECTIONS: [&str; 5] = [
    "com.example.note",
    "com.example.note.more",
    "com.example.notes",
    "com.example.Note",
    "com.example.a-b.note",
];

struct World {
    _dir: TempDir,
    db: PathBuf,
    store: Store,
    alice: Account,
    bob: Account,
    conn: Connection,
}

fn world(name: &str) -> World {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, true);
    let conn = Connection::open(&db).unwrap();
    World {
        _dir: dir,
        db,
        store,
        alice,
        bob,
        conn,
    }
}

impl World {
    fn write(&self, who: &Account, uri: &str, writes: &[SpaceWrite<'_>], now: u64) -> SpaceHead {
        self.store
            .space_write(who, space(uri), writes, now)
            .unwrap();
        self.head(who, uri)
    }

    fn head(&self, who: &Account, uri: &str) -> SpaceHead {
        self.store.space_head(who, space(uri)).unwrap().unwrap()
    }

    /// The number a repo's rows go by.
    fn rows(&self, who: &Account, uri: &str) -> i64 {
        on_disk(&self.conn, &who.did, uri).unwrap().rows
    }
}

/// A page of records as the store gives it, of at most `limit`.
fn page(
    store: &Store,
    head: &SpaceHead,
    collection: Option<&str>,
    after: Option<&str>,
    reverse: bool,
    values: bool,
    limit: usize,
) -> Vec<(String, Cid, Vec<u8>)> {
    let mut out = Vec::new();
    let collection = collection.map(|c| Nsid::new(c).unwrap());
    store
        .space_records(
            head,
            collection,
            after,
            reverse,
            values,
            &mut |path, cid, bytes| {
                out.push((path.to_owned(), *cid, bytes.to_vec()));
                out.len() < limit
            },
        )
        .unwrap();
    out
}

#[test]
fn pages_of_records_are_those_of_a_sorted_list_in_both_directions() {
    let w = world("read-records");
    let mut rng = Rng::new(11);
    let uri = uri(FAR, "room");
    let mut model: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for _ in 0..12 {
        let made: Vec<(String, Vec<u8>)> = (0..20)
            .map(|_| {
                let collection = COLLECTIONS[rng.index(COLLECTIONS.len())];
                let rkey = ["a", "~", "0", "self", "Z", "a.b", "a:b", "-", "_"][rng.index(9)];
                let at = format!("{collection}/{rkey}{}", rng.below(12));
                let bytes = record(collection, &format!("{at} {}", rng.next_u64()), &[]);
                (at, bytes)
            })
            .collect();
        let writes: Vec<SpaceWrite<'_>> = made.iter().map(|(at, bytes)| put(at, bytes)).collect();
        w.write(&w.alice, &uri, &writes, START);
        model.extend(made);
    }
    // Others' records, and those of another space, are none of these.
    let other = record("com.example.note", "somebody else's", &[]);
    w.write(&w.bob, &uri, &[put("com.example.note/a1", &other)], START);
    let elsewhere = space_support::uri(FAR, "other");
    w.write(
        &w.alice,
        &elsewhere,
        &[put("com.example.note/a1", &other)],
        START,
    );

    let head = w.head(&w.alice, &uri);
    let all: Vec<&String> = model.keys().collect();
    let mut pages = 0;
    for round in 0..400 {
        let collection = rng
            .chance(3, 4)
            .then(|| COLLECTIONS[rng.index(COLLECTIONS.len())]);
        let (reverse, values) = (rng.chance(1, 2), rng.chance(1, 2));
        let limit = 1 + rng.index(30);
        let mut want: Vec<(String, Cid, Vec<u8>)> = model
            .iter()
            .filter(|(at, _)| collection.is_none_or(|c| at.split_once('/').unwrap().0 == c))
            .map(|(at, bytes)| {
                let shown = if values { bytes.clone() } else { Vec::new() };
                (at.clone(), Cid::of_drisl(bytes), shown)
            })
            .collect();
        if !reverse {
            want.reverse();
        }
        if round % 2 == 0 {
            // From one page to the next, to the end.
            let mut have: Vec<(String, Cid, Vec<u8>)> = Vec::new();
            loop {
                let after = have.last().map(|(at, _, _)| at.clone());
                let next = page(
                    &w.store,
                    &head,
                    collection,
                    after.as_deref(),
                    reverse,
                    values,
                    limit,
                );
                pages += 1;
                let ended = next.len() < limit;
                have.extend(next);
                if ended {
                    break;
                }
            }
            assert_eq!(have, want, "{collection:?} {reverse} {limit}");
        } else {
            // From a place of any kind: one that is there, one that is not, one
            // in another collection.
            let near = all[rng.index(all.len())];
            let after = match rng.index(4) {
                0 => near.clone(),
                1 => format!("{near}0"),
                2 => near[..near.len() - 1].to_owned(),
                _ => ["com.example.a/", "zz.example.note/a", "a"][rng.index(3)].to_owned(),
            };
            want.retain(|(at, _, _)| if reverse { *at > after } else { *at < after });
            want.truncate(limit);
            let have = page(
                &w.store,
                &head,
                collection,
                Some(&after),
                reverse,
                values,
                limit,
            );
            assert_eq!(have, want, "{collection:?} {reverse} {limit} after {after}");
        }
    }
    assert!(pages > 1_000, "{pages}");
}

/// Reads the log from a place in it, to its end or up to a number.
fn ops(
    store: &Store,
    head: &SpaceHead,
    after: Option<(Tid, u32)>,
    limit: usize,
) -> Option<Vec<SpaceOp>> {
    let mut out = Vec::new();
    let whole = store
        .space_ops(head, after, &mut |op| {
            out.push(op);
            out.len() < limit
        })
        .unwrap();
    assert!(whole || out.is_empty());
    whole.then_some(out)
}

#[test]
fn the_log_from_any_place_in_it_is_what_came_after_that_place() {
    let w = world("read-ops");
    let mut rng = Rng::new(12);
    let uri = uri(FAR, "room");
    let mut now = START;
    let mut state: BTreeMap<String, Cid> = BTreeMap::new();
    let mut model: Vec<SpaceOp> = Vec::new();
    for n in 0..40 {
        now += 1_000_000;
        let made: Vec<(String, Vec<u8>)> = (0..1 + rng.index(5))
            .map(|i| {
                let at = format!("com.example.note/{}", rng.below(9));
                (at, record("com.example.note", &format!("{n} {i}"), &[]))
            })
            .collect();
        let writes: Vec<SpaceWrite<'_>> = made
            .iter()
            .map(|(at, bytes)| match rng.chance(1, 4) {
                true => SpaceWrite::Delete {
                    path: path(at),
                    or_nothing: true,
                },
                false => put(at, bytes),
            })
            .collect();
        let done = w
            .store
            .space_write(&w.alice, space(&uri), &writes, now)
            .unwrap();
        let Some(done) = done else { continue };
        let mut idx = 0;
        for write in &writes {
            let at = write.path().to_string();
            let cid = match write {
                SpaceWrite::Put { record, .. } => Some(Cid::of_drisl(record)),
                _ => None,
            };
            let prev = match cid {
                Some(cid) => state.insert(at.clone(), cid),
                None => state.remove(&at),
            };
            if (cid, prev) == (None, None) {
                continue;
            }
            model.push(SpaceOp {
                rev: done.rev,
                idx,
                path: at,
                cid,
                prev,
            });
            idx += 1;
        }
    }
    assert!(model.len() > 60 && model.iter().any(|op| op.idx > 2));

    let head = w.head(&w.alice, &uri);
    assert_eq!(ops(&w.store, &head, None, usize::MAX).unwrap(), model);
    for (i, op) in model.iter().enumerate() {
        let rest = |head: &SpaceHead, limit| ops(&w.store, head, Some((op.rev, op.idx)), limit);
        assert_eq!(rest(&head, usize::MAX).unwrap(), model[i + 1..]);
        assert_eq!(
            rest(&head, 1).unwrap(),
            model[i + 1..model.len().min(i + 2)]
        );
        // Somebody who has all of a revision.
        let after: Vec<SpaceOp> = model.iter().filter(|o| o.rev > op.rev).cloned().collect();
        let had = Some((op.rev, u32::MAX));
        assert_eq!(ops(&w.store, &head, had, usize::MAX).unwrap(), after);
        // And one from before this operation's revision.
        let before = Tid::from_parts(op.rev.timestamp_micros() - 1, 1_023).unwrap();
        let from: Vec<SpaceOp> = model.iter().filter(|o| o.rev >= op.rev).cloned().collect();
        let had = Some((before, u32::MAX));
        assert_eq!(ops(&w.store, &head, had, usize::MAX).unwrap(), from);
    }
    // A revision nobody has reached yet, and the last that there can be.
    let next = Tid::from_parts(head.rev.timestamp_micros() + 1, 0).unwrap();
    for later in [next, Tid::parse("jzzzzzzzzzzzz").unwrap()] {
        assert_eq!(ops(&w.store, &head, Some((later, 0)), 9).unwrap(), []);
    }

    // The log let go up to somewhere inside a commit: after that commit it is
    // whole, and before the end of it it is of no use.
    let cut = model.iter().position(|op| op.idx == 1).unwrap();
    let floor = model[cut].rev;
    let rows = w.rows(&w.alice, &uri);
    let gone = w
        .conn
        .execute(
            "DELETE FROM space_op WHERE repo = ?1 AND (rev, idx) <= (?2, 1)",
            (rows, number(floor)),
        )
        .unwrap();
    w.conn
        .execute(
            "UPDATE space_repo SET floor = ?2, ops = ops - ?3 WHERE rows = ?1",
            (rows, number(floor), gone as i64),
        )
        .unwrap();
    let head = w.head(&w.alice, &uri);
    assert_eq!(ops(&w.store, &head, None, 9), None);
    for op in &model {
        let mid = ops(&w.store, &head, Some((op.rev, op.idx)), usize::MAX);
        let whole = ops(&w.store, &head, Some((op.rev, u32::MAX)), usize::MAX);
        let after: Vec<SpaceOp> = model.iter().filter(|o| o.rev > op.rev).cloned().collect();
        if op.rev < floor {
            assert_eq!((mid, whole), (None, None));
        } else {
            assert_eq!(whole.unwrap(), after);
            assert_eq!(mid.is_some(), op.rev > floor);
        }
    }
}

#[test]
fn a_repos_size_is_that_of_its_records_in_an_archive() {
    let w = world("read-size");
    let uri = uri(FAR, "room");
    let mut want = Vec::new();
    let mut count = 0;
    // Lengths on both sides of where a length takes a byte more.
    let empty = record("com.example.note", "", &[]).len();
    for (i, len) in [empty, 127, 128, 129, 1_000, 16_383, 16_384, 16_385, 300_000]
        .into_iter()
        .enumerate()
    {
        let at = format!("com.example.note/{}", "k".repeat(107 + i));
        // The length of the text takes a few bytes too.
        let bytes = (len.saturating_sub(empty + 5)..=len)
            .map(|text| record("com.example.note", &"x".repeat(text), &[]))
            .find(|bytes| bytes.len() == len)
            .unwrap();
        w.write(&w.alice, &uri, &[put(&at, &bytes)], START);
        star::pair(at.as_bytes(), &bytes, &mut want);
        count += 1;
        let size = w
            .store
            .space_size(&w.head(&w.alice, &uri), u64::MAX)
            .unwrap();
        assert_eq!((size.records, size.bytes), (count, want.len() as u64));
    }
    let head = w.head(&w.alice, &uri);
    let small = w.store.space_size(&head, 1_000).unwrap();
    assert!(small.bytes > 1_000 && small.records < 10, "{small:?}");
    let exact = w.store.space_size(&head, want.len() as u64).unwrap();
    assert_eq!((exact.records, exact.bytes), (count, want.len() as u64));
}

/// What one may read of a repo says nothing about what else the account has.
#[test]
fn a_blob_is_given_only_for_a_repo_that_names_it_and_only_if_it_is_here() {
    let w = world("read-blob");
    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    let pictures: [&[u8]; 3] = [b"in one", b"in two", b"not here"];
    let cids = pictures.map(Cid::of_raw);
    let note = "com.example.note/a";
    show(&w.store, &w.alice, &one, note, &[pictures[0], pictures[2]]);
    show(
        &w.store,
        &w.alice,
        &one,
        "com.example.note/b",
        &pictures[..1],
    );
    show(&w.store, &w.alice, &two, note, &pictures[1..2]);
    show(&w.store, &w.bob, &one, note, &pictures[..1]);
    lose(&w.conn, &w.alice, &cids[2]);
    lose(&w.conn, &w.bob, &cids[0]);

    let of_one = w.head(&w.alice, &one);
    let found = w.store.space_blob(&of_one, &cids[0]).unwrap().unwrap();
    assert_eq!((found.cid, found.size), (cids[0], 6));
    assert_eq!(found.mime, "image/png");
    assert_eq!(std::fs::read(&found.path).unwrap(), pictures[0]);
    assert_eq!(w.store.space_blob(&of_one, &cids[1]).unwrap(), None);
    assert_eq!(w.store.space_blob(&of_one, &cids[2]).unwrap(), None);
    let of_two = w.head(&w.alice, &two);
    assert_eq!(w.store.space_blob(&of_two, &cids[0]).unwrap(), None);
    assert!(w.store.space_blob(&of_two, &cids[1]).unwrap().is_some());
    // The other account names it, and has not brought it.
    let of_bob = w.head(&w.bob, &one);
    assert_eq!(w.store.space_blob(&of_bob, &cids[0]).unwrap(), None);
}

#[test]
fn pages_of_blobs_have_each_that_is_named_once_whether_or_not_it_is_here() {
    let w = world("read-blobs");
    let mut rng = Rng::new(13);
    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    let pictures: Vec<[u8; 4]> = (0..40u32).map(u32::to_be_bytes).collect();
    let mut model: BTreeMap<&String, BTreeSet<Cid>> = BTreeMap::new();
    for i in 0..60 {
        let uri = if rng.chance(2, 3) { &one } else { &two };
        let named: BTreeSet<&[u8]> = (0..rng.index(4))
            .map(|_| &pictures[rng.index(40)][..])
            .collect();
        let shown: Vec<&[u8]> = named.iter().copied().collect();
        show(
            &w.store,
            &w.alice,
            uri,
            &format!("com.example.note/{i}"),
            &shown,
        );
        model
            .entry(uri)
            .or_default()
            .extend(named.iter().map(|picture| Cid::of_raw(picture)));
    }
    let blobs: Vec<Cid> = pictures
        .iter()
        .map(|picture| Cid::of_raw(picture))
        .collect();
    for cid in blobs.iter().step_by(3) {
        if model.values().any(|named| named.contains(cid)) {
            lose(&w.conn, &w.alice, cid);
        }
    }
    for (uri, named) in model {
        let named: Vec<Cid> = named.into_iter().collect();
        assert!(named.len() > 10);
        let head = w.head(&w.alice, uri);
        for limit in [1, 3, 7, 100] {
            let mut have: Vec<Cid> = Vec::new();
            loop {
                let mut n = 0;
                let after = have.last().copied();
                let each = &mut |cid: &Cid| {
                    have.push(*cid);
                    n += 1;
                    n < limit
                };
                w.store.space_blobs(&head, after.as_ref(), each).unwrap();
                if n < limit {
                    break;
                }
            }
            assert_eq!(have, named);
        }
        // From one that it does not name.
        for from in &blobs {
            let mut have = Vec::new();
            w.store
                .space_blobs(&head, Some(from), &mut |cid| {
                    have.push(*cid);
                    true
                })
                .unwrap();
            let want: Vec<Cid> = named.iter().filter(|cid| *cid > from).copied().collect();
            assert_eq!(have, want);
        }
    }
}

/// The spaces of an account, in pages.
fn spaces_of(
    store: &Store,
    who: &Account,
    authority: Option<&str>,
    kind: Option<&str>,
    limit: usize,
) -> Vec<String> {
    let mut have: Vec<String> = Vec::new();
    loop {
        let mut n = 0;
        let after = have.last().cloned();
        store
            .spaces_of(
                who,
                authority.map(|did| Did::new(did).unwrap()),
                kind.map(|kind| Nsid::new(kind).unwrap()),
                after.as_deref(),
                &mut |uri| {
                    have.push(uri.to_owned());
                    n += 1;
                    n < limit
                },
            )
            .unwrap();
        if n < limit {
            return have;
        }
    }
}

#[test]
fn an_accounts_spaces_are_those_it_has_a_repo_in_and_those_that_are_its_own() {
    let w = world("read-spaces");
    // Nothing of spaces is there at all yet.
    assert_eq!(spaces_of(&w.store, &w.alice, None, None, 5), [""; 0]);

    let note = record("com.example.note", "x", &[]);
    let write = |who: &Account, uri: &str| {
        w.write(who, uri, &[put("com.example.note/a", &note)], START);
    };
    let far = |i: usize| uri(FAR, &format!("r{i}"));
    let other_kind = format!("at:space/{FAR}/com.example.rooms/r1");
    for i in 0..5 {
        write(&w.alice, &far(i));
    }
    write(&w.alice, &other_kind);
    write(&w.bob, &far(7));
    // Her own: one with a repo in it and one without.
    host(&w.db, &w.alice, &uri(ALICE, "mine"), PERSONAL);
    write(&w.alice, &uri(ALICE, "mine"));
    host(&w.db, &w.alice, &uri(ALICE, "empty"), PERSONAL);
    // One of hers and one of somebody else's here, both deleted, with a repo of
    // hers still in each.
    for (who, name) in [(&w.alice, "gone"), (&w.bob, "closed")] {
        let of = uri(&who.did, name);
        host(&w.db, who, &of, PERSONAL);
        write(who, &of);
        w.conn
            .execute(
                "UPDATE space SET policy = NULL, host = NULL, deleted = ?2 WHERE uri = ?1",
                (&of, START as i64),
            )
            .unwrap();
    }
    let closed = uri(BOB, "closed");
    let bobs = w.rows(&w.bob, &closed);
    w.conn
        .execute(
            "INSERT INTO space_repo (space, account, rows, rev, data, ops)
             SELECT space, ?2, 1000, rev, data, 0 FROM space_repo WHERE rows = ?1",
            (bobs, w.alice.id),
        )
        .unwrap();

    let mut want: Vec<String> = (0..5).map(far).collect();
    want.extend([
        other_kind.clone(),
        uri(ALICE, "mine"),
        uri(ALICE, "empty"),
        closed.clone(),
    ]);
    want.sort();
    for limit in [1, 2, 4, 9, 50] {
        assert_eq!(
            spaces_of(&w.store, &w.alice, None, None, limit),
            want,
            "{limit}"
        );
        let of = |authority: &str| -> Vec<String> {
            let start = format!("at:space/{authority}/");
            want.iter()
                .filter(|uri| uri.starts_with(&start))
                .cloned()
                .collect()
        };
        for authority in [
            ALICE,
            BOB,
            FAR,
            "did:web:zz.test",
            "did:plc:farfarfarfarfarfarfarfa2",
        ] {
            let have = spaces_of(&w.store, &w.alice, Some(authority), None, limit);
            assert_eq!(have, of(authority), "{authority}");
        }
        let rooms = spaces_of(&w.store, &w.alice, None, Some("com.example.rooms"), limit);
        assert_eq!(rooms, [other_kind.as_str()]);
        let room = spaces_of(
            &w.store,
            &w.alice,
            Some(FAR),
            Some("com.example.room"),
            limit,
        );
        assert_eq!(room.len(), 5);
        assert_eq!(spaces_of(&w.store, &w.bob, None, None, limit), [far(7)]);
    }
}

#[test]
fn a_blob_that_is_missing_is_told_of_once_with_a_space_that_names_it() {
    let w = world("read-missing");
    let mut none = 0;
    w.store
        .space_missing_blobs(&w.alice, &mut |_, _| none += 1)
        .unwrap();
    assert_eq!(none, 0);

    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    let pictures: Vec<Vec<u8>> = (0..12u8).map(|i| vec![i; 40]).collect();
    let cid = |i: usize| Cid::of_raw(&pictures[i]);
    for i in 0..10 {
        let uri = if i % 2 == 0 { &one } else { &two };
        let at = format!("com.example.note/{i}");
        show(&w.store, &w.alice, uri, &at, &[&pictures[i], &pictures[0]]);
    }
    show(
        &w.store,
        &w.bob,
        &one,
        "com.example.note/a",
        &[&pictures[10]],
    );
    lose(&w.conn, &w.bob, &cid(10));
    for i in (0..10).filter(|i| *i != 3) {
        lose(&w.conn, &w.alice, &cid(i));
    }
    let missing = || {
        let mut have = Vec::new();
        w.store
            .space_missing_blobs(&w.alice, &mut |cid, space| {
                have.push((*cid, space.to_owned()));
            })
            .unwrap();
        have
    };
    let mut want: Vec<Cid> = (0..10).filter(|i| *i != 3).map(cid).collect();
    want.sort();
    let have = missing();
    assert_eq!(have.iter().map(|(cid, _)| *cid).collect::<Vec<_>>(), want);
    for (cid, uri) in &have {
        let named = on_disk(&w.conn, ALICE, uri).unwrap().links;
        assert!(
            named.iter().any(|(named, _)| named == cid),
            "{cid} in {uri}"
        );
    }

    // One that only rows waiting to be cleared name is wanted by nobody.
    w.conn
        .execute_batch("INSERT INTO space_spare (rows, account, since) VALUES (5000, 1, NULL);")
        .unwrap();
    for (sql, cid) in [
        (
            "INSERT INTO space_record_blob (repo, cid, path, mime, size)
             VALUES (5000, ?1, 'com.example.note/x', 'image/png', 40)",
            cid(11),
        ),
        (
            "INSERT INTO blob_hold (account, cid, module, mime, size)
             SELECT id, ?1, 'space', 'image/png', 40 FROM account WHERE did = 'did:plc:alicealicealicealicealic'",
            cid(11),
        ),
    ] {
        w.conn.execute(sql, [cid.as_bytes().as_slice()]).unwrap();
    }
    assert_eq!(missing(), have);

    // Each is brought as it is told of.
    w.store
        .space_missing_blobs(&w.alice, &mut |cid, _| {
            let bytes = pictures
                .iter()
                .find(|bytes| Cid::of_raw(bytes) == *cid)
                .unwrap();
            w.store.add_blob(&w.alice, &mut &bytes[..]).unwrap();
        })
        .unwrap();
    assert_eq!(missing(), []);
}

/// An account that is being moved in is not active yet, and one that has been
/// moved out no longer is. Whoever does either reads all there is.
#[test]
fn a_deactivated_accounts_repo_is_read_like_any_other() {
    let w = world("read-off");
    let uri = uri(FAR, "room");
    let (here, away) = (Cid::of_raw(b"here"), Cid::of_raw(b"away"));
    show(&w.store, &w.alice, &uri, "com.example.note/a", &[b"here"]);
    show(&w.store, &w.alice, &uri, "com.example.note/b", &[b"away"]);
    lose(&w.conn, &w.alice, &away);
    w.store.deactivate(ALICE, START).unwrap();
    let head = w.head(&w.alice, &uri);
    assert_eq!(page(&w.store, &head, None, None, true, true, 9).len(), 2);
    assert_eq!(ops(&w.store, &head, None, 9).unwrap().len(), 2);
    assert!(w.store.space_blob(&head, &here).unwrap().is_some());
    assert_eq!(w.store.space_size(&head, u64::MAX).unwrap().records, 2);
    assert_eq!(spaces_of(&w.store, &w.alice, None, None, 5), [uri]);
    let mut missing = Vec::new();
    w.store
        .space_missing_blobs(&w.alice, &mut |cid, _| missing.push(*cid))
        .unwrap();
    assert_eq!(missing, [away]);
}
