//! What a write to a space takes, refuses and leaves behind.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::{TempDir, post_with_image};
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_store::space::{Bound, MAX_SPACE_RECORD, MAX_SPACE_WRITES, SpaceError, SpaceWrite};
use solarpds_store::{
    Account, BlobDifference, Error, KEEP_UNUSED_MICROS, PowerState, RecordWrite, Store, WriteError,
};
use space_support::{
    ALICE, BOB, FAR, OnDisk, PERSONAL, START, account, check_whole, host, make_tables, number,
    on_disk, path, put, record, space, uri,
};
use std::path::PathBuf;

const NOTE: &str = "com.example.note";
const PICTURE: &[u8] = b"a picture";

struct World {
    dir: TempDir,
    db: PathBuf,
    store: Store,
    alice: Account,
    bob: Account,
    conn: Connection,
}

/// Two accounts here with their spaces on, and the tables made.
fn world(name: &str) -> World {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, true);
    make_tables(&store, &alice);
    let conn = Connection::open(&db).unwrap();
    World {
        dir,
        db,
        store,
        alice,
        bob,
        conn,
    }
}

impl World {
    fn repo(&self, who: &Account, uri: &str) -> OnDisk {
        on_disk(&self.conn, &who.did, uri).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn holds(&self) -> i64 {
        self.count("SELECT count(*) FROM blob_hold")
    }
}

fn note(text: &str) -> Vec<u8> {
    record(NOTE, text, &[])
}

fn create<'a>(at: &'a str, record: &'a [u8]) -> SpaceWrite<'a> {
    SpaceWrite::Create {
        path: path(at),
        record,
    }
}

fn delete(at: &str) -> SpaceWrite<'_> {
    SpaceWrite::Delete {
        path: path(at),
        or_nothing: false,
    }
}

#[test]
fn only_the_authority_learns_whether_a_space_is_there() {
    let w = world("space-exists");
    let n = note("n");
    let writes = [put("com.example.note/a", &n)];
    let (there, absent) = (uri(ALICE, "there"), uri(ALICE, "absent"));
    host(&w.db, &w.alice, &there, PERSONAL);

    // The authority itself is told.
    for refused in [
        w.store
            .space_write(&w.alice, space(&absent), &writes, START),
        w.store
            .space_clear(&w.alice, space(&absent), &|_| true, START),
    ] {
        assert!(matches!(refused, Err(SpaceError::NoSpace)), "{refused:?}");
    }
    assert!(w.store.hosted_space(space(&absent)).unwrap().is_none());
    assert!(
        w.store
            .space_write(&w.alice, space(&there), &writes, START)
            .unwrap()
            .is_some()
    );

    // Anybody else gets the same whether it is there and not theirs, or not
    // there at all: the write goes in, and nobody is owed word of it.
    let one = w.store.space_write(&w.bob, space(&there), &writes, START);
    let two = w.store.space_write(&w.bob, space(&absent), &writes, START);
    let (one, two) = (one.unwrap().unwrap(), two.unwrap().unwrap());
    assert_eq!(
        (one.told, one.step, one.data, &one.cids, one.first),
        (two.told, two.step, two.data, &two.cids, two.first)
    );
    assert!(one.told && one.step.is_none());
    assert_eq!(
        w.count("SELECT count(*) FROM space_writer WHERE did LIKE '%bob%'"),
        0
    );

    // To a space elsewhere, its host is owed word.
    let far = uri(FAR, "there");
    let three = w.store.space_write(&w.bob, space(&far), &writes, START);
    assert!(!three.unwrap().unwrap().told);
}

#[test]
fn a_deleted_space_takes_no_more_from_its_authority() {
    let w = world("space-deleted");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, PERSONAL);
    let n = note("n");
    w.store
        .space_write(
            &w.alice,
            space(&own),
            &[put("com.example.note/a", &n)],
            START,
        )
        .unwrap();
    assert!(space_support::is_live(
        &w.store.hosted_space(space(&own)).unwrap().unwrap().standing
    ));
    w.conn
        .execute(
            "UPDATE space SET policy = NULL, deleted = ?1, was_personal = 1 WHERE uri = ?2",
            (i64::try_from(START + 5).unwrap(), &own),
        )
        .unwrap();
    let hosted = w.store.hosted_space(space(&own)).unwrap().unwrap();
    assert_eq!(
        hosted.standing,
        solarpds_store::space::Standing::Deleted {
            at_micros: START + 5,
            personal: true
        }
    );
    assert_eq!(hosted.policy(), None);
    assert!(hosted.rev.is_some());
    assert!(matches!(
        w.store.space_write(
            &w.alice,
            space(&own),
            &[delete("com.example.note/a")],
            START
        ),
        Err(SpaceError::NoSpace)
    ));
}

#[test]
fn spaces_need_to_be_on_to_write_where_others_read_and_never_to_delete() {
    let dir = TempDir::new("space-on");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, false);
    make_tables(&store, &alice);
    let own = uri(BOB, "own");
    host(&db, &bob, &own, PERSONAL);
    let far = uri(FAR, "one");
    let n = note("n");
    let at = "com.example.note/a";

    assert!(!store.spaces_on(&bob).unwrap());
    // One's own, that nobody else reads, asks for nothing.
    store
        .space_write(&bob, space(&own), &[create(at, &n)], START)
        .unwrap()
        .unwrap();
    for write in [
        create(at, &n),
        put(at, &n),
        SpaceWrite::Update {
            path: path(at),
            record: &n,
        },
    ] {
        let refused = store.space_write(&bob, space(&far), &[write], START);
        match refused {
            Err(e @ SpaceError::SpacesOff) => {
                assert!(e.to_string().contains("solarpds spaces on"), "{e}");
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(store.space_head(&bob, space(&far)).unwrap(), None);
    // One's own that others read is no different from another's.
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "UPDATE space SET policy = ?2 WHERE uri = ?1",
        (
            &own,
            r#"{"$type":"com.atproto.memberspace.policy","publicWrite":false}"#,
        ),
    )
    .unwrap();
    assert!(matches!(
        store.space_write(&bob, space(&own), &[put(at, &n)], START),
        Err(SpaceError::SpacesOff)
    ));
    store
        .space_write(&bob, space(&own), &[delete(at)], START)
        .unwrap()
        .unwrap();

    // Alice's were on, and her document has come to name another key.
    for at in ["com.example.note/a", "com.example.note/b"] {
        store
            .space_write(&alice, space(&far), &[create(at, &n)], START)
            .unwrap()
            .unwrap();
    }
    store.set_kem_key(&alice, &[9; 32]).unwrap();
    assert!(!store.spaces_on(&alice).unwrap());
    assert!(matches!(
        store.space_write(&alice, space(&far), &[delete(at), put(at, &n)], START),
        Err(SpaceError::SpacesOff)
    ));
    store
        .space_write(&alice, space(&far), &[delete(at)], START)
        .unwrap()
        .unwrap();
    store
        .space_clear(&alice, space(&far), &|_| true, START)
        .unwrap()
        .unwrap();
}

#[test]
fn what_only_the_server_writes_is_refused_to_clients_in_any_space() {
    let w = world("space-reserved");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, PERSONAL);
    let n = note("n");
    for collection in ["com.atproto.space.policy", "com.atproto.memberspace.member"] {
        let bytes = record(collection, "mine", &[]);
        let at = format!("{collection}/self");
        for uri in [&own, &uri(FAR, "one")] {
            for write in [create(&at, &bytes), put(&at, &bytes), delete(&at)] {
                let refused = w.store.space_write(
                    &w.alice,
                    space(uri),
                    &[put("com.example.note/a", &n), write],
                    START,
                );
                assert!(matches!(refused, Err(SpaceError::Reserved(1))));
            }
        }
    }
    assert_eq!(w.store.space_head(&w.alice, space(&own)).unwrap(), None);
}

#[test]
fn records_and_commits_have_their_largest_size() {
    let w = world("space-sizes");
    let far = uri(FAR, "one");
    let room = MAX_SPACE_RECORD - record(NOTE, "", &[]).len();
    // The length of the text takes four bytes more than that of none.
    let fits = record(NOTE, &"x".repeat(room - 4), &[]);
    let over = record(NOTE, &"x".repeat(room - 3), &[]);
    assert_eq!((fits.len(), over.len()), (1 << 20, (1 << 20) + 1));
    w.store
        .space_write(
            &w.alice,
            space(&far),
            &[put("com.example.note/big", &fits)],
            START,
        )
        .unwrap()
        .unwrap();
    let refused = w.store.space_write(
        &w.alice,
        space(&far),
        &[put("com.example.note/big", &over)],
        START,
    );
    assert!(
        matches!(
            refused,
            Err(SpaceError::Write(WriteError::InvalidRecord(0, _)))
        ),
        "{refused:?}"
    );
    let n = note("n");
    let paths: Vec<String> = (0..=MAX_SPACE_WRITES)
        .map(|n| format!("com.example.note/{n}"))
        .collect();
    let writes: Vec<SpaceWrite<'_>> = paths.iter().map(|at| put(at, &n)).collect();
    assert!(matches!(
        w.store.space_write(&w.alice, space(&far), &writes, START),
        Err(SpaceError::TooMany(Bound::Writes))
    ));
    let done = w
        .store
        .space_write(&w.alice, space(&far), &writes[..MAX_SPACE_WRITES], START)
        .unwrap()
        .unwrap();
    assert_eq!(done.cids.len(), MAX_SPACE_WRITES);
}

#[test]
fn a_record_that_a_public_repo_would_refuse_is_refused_here() {
    let w = world("space-invalid");
    let far = uri(FAR, "one");
    let cid = Cid::of_raw(PICTURE);
    let good = note("good");
    let cases = [
        record("com.example.other", "x", &[]),
        b"\xa0".to_vec(),
        b"not drisl".to_vec(),
        record(NOTE, "x", &[(cid, "image/png", PICTURE.len())]),
    ];
    for (n, bad) in cases.iter().enumerate() {
        let refused = w.store.space_write(
            &w.alice,
            space(&far),
            &[
                put("com.example.note/good", &good),
                put("com.example.note/bad", bad),
            ],
            START,
        );
        match (n, refused) {
            (3, Err(SpaceError::Write(WriteError::BlobNotFound(1, found)))) => {
                assert_eq!(found, cid);
            }
            (0..=2, Err(SpaceError::Write(WriteError::InvalidRecord(1, _)))) => {}
            (n, other) => panic!("{n}: {other:?}"),
        }
    }
    // A blob that is here has to be as it was taken in.
    w.store
        .upload_blob(&w.alice, &mut &PICTURE[..], "image/png", START)
        .unwrap();
    for (mime, size) in [("image/gif", PICTURE.len()), ("image/png", 1)] {
        let bad = record(NOTE, "x", &[(cid, mime, size)]);
        let refused = w.store.space_write(
            &w.alice,
            space(&far),
            &[put("com.example.note/bad", &bad)],
            START,
        );
        let Err(SpaceError::Write(WriteError::BlobDiffers(0, of, how))) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(of, cid);
        // Which of the two it is.
        assert_eq!(
            matches!(how, BlobDifference::Type { .. }),
            mime == "image/gif",
            "{how:?}"
        );
    }
    assert_eq!(w.store.space_head(&w.alice, space(&far)).unwrap(), None);
    assert_eq!(w.holds(), 0);
}

#[test]
fn a_commit_that_touches_one_record_twice_has_both_operations_and_the_last_state() {
    let w = world("space-twice");
    let far = uri(FAR, "one");
    let cid = Cid::of_raw(PICTURE);
    w.store
        .upload_blob(&w.alice, &mut &PICTURE[..], "image/png", START)
        .unwrap();
    let plain = note("plain");
    let shown = record(NOTE, "shown", &[(cid, "image/png", PICTURE.len())]);
    let (plain_cid, shown_cid) = (Cid::of_drisl(&plain), Cid::of_drisl(&shown));
    let a = "com.example.note/a";
    let b = "com.example.note/b";
    let ops = |from: usize| -> Vec<(String, Option<Cid>, Option<Cid>)> {
        w.repo(&w.alice, &far)
            .ops
            .into_iter()
            .skip(from)
            .map(|(_, _, path, cid, prev)| (path, cid, prev))
            .collect()
    };
    let write = |writes: &[SpaceWrite<'_>]| {
        w.store
            .space_write(&w.alice, space(&far), writes, START)
            .unwrap()
            .unwrap()
    };

    // Made and gone in one commit: two operations, no record, and the blob
    // the first named is not held.
    let done = write(&[create(a, &shown), delete(a)]);
    assert_eq!(done.cids, [Some(shown_cid), None]);
    assert_eq!(
        ops(0),
        [
            (a.into(), Some(shown_cid), None),
            (a.into(), None, Some(shown_cid))
        ]
    );
    assert!(w.repo(&w.alice, &far).records.is_empty());
    assert_eq!(done.data, solarpds_space::SetHash::empty().data());
    assert_eq!(w.holds(), 0);

    // The last of three is what is kept, with its blob.
    write(&[create(a, &plain), put(a, &plain), put(a, &shown)]);
    assert_eq!(
        ops(2),
        [
            (a.into(), Some(plain_cid), None),
            (a.into(), Some(plain_cid), Some(plain_cid)),
            (a.into(), Some(shown_cid), Some(plain_cid))
        ]
    );
    assert_eq!(w.holds(), 1);

    // Gone and made again: the record is where it was, and the blob has moved
    // to another record in the same commit without being let go.
    write(&[delete(a), create(b, &shown), create(a, &plain)]);
    let repo = w.repo(&w.alice, &far);
    assert_eq!(repo.records[a].0, plain_cid);
    assert_eq!(repo.records[b].0, shown_cid);
    assert_eq!(w.holds(), 1);
    check_whole(&w.conn);
}

#[test]
fn an_update_that_changes_nothing_is_a_commit_and_one_that_does_nothing_is_none() {
    let w = world("space-same");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, PERSONAL);
    let n = note("n");
    let at = "com.example.note/a";
    let write = |writes: &[SpaceWrite<'_>], now| {
        w.store
            .space_write(&w.alice, space(&own), writes, now)
            .unwrap()
    };
    let first = write(&[create(at, &n)], START).unwrap();
    let again = write(&[put(at, &n)], START).unwrap();
    assert!(again.rev > first.rev);
    assert_eq!(again.data, first.data);
    // Which is how a writer comes back: the space hears of it as of any.
    let (one, two) = (first.step.unwrap(), again.step.unwrap());
    assert_eq!((one.prev, two.prev), (None, Some(one.rev)));
    let op = w.repo(&w.alice, &own).ops.pop().unwrap();
    assert_eq!((op.3, op.4), (Some(first.cids[0].unwrap()), first.cids[0]));

    let before = w.repo(&w.alice, &own);
    assert_eq!(write(&[], START + 1), None);
    let gone = SpaceWrite::Delete {
        path: path("com.example.note/never"),
        or_nothing: true,
    };
    assert_eq!(write(&[gone, gone], START + 1), None);
    assert_eq!(w.repo(&w.alice, &own), before);
}

#[test]
fn nothing_is_made_for_a_write_that_comes_to_nothing() {
    let dir = TempDir::new("space-lazy");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let far = uri(FAR, "one");
    let gone = SpaceWrite::Delete {
        path: path("com.example.note/a"),
        or_nothing: true,
    };
    assert_eq!(
        store
            .space_write(&alice, space(&far), &[gone], START)
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .space_clear(&alice, space(&far), &|_| true, START)
            .unwrap(),
        None
    );
    assert_eq!(store.space_head(&alice, space(&far)).unwrap(), None);
    assert!(store.hosted_space(space(&far)).unwrap().is_none());
    assert!(store.space_owed(10).unwrap().is_empty());
    assert!(!store.has_spaces().unwrap());
    let n = note("n");
    store
        .space_write(&alice, space(&far), &[put("com.example.note/a", &n)], START)
        .unwrap()
        .unwrap();
    assert!(store.has_spaces().unwrap());
    let versions: Vec<(String, i64)> = Connection::open(&db)
        .unwrap()
        .prepare("SELECT name, version FROM module")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(versions, [("space".to_owned(), 1)]);
    // And the store opens again with them.
    drop(store);
    assert!(Store::open_existing(&db).unwrap().has_spaces().unwrap());
}

#[test]
fn the_log_lets_the_oldest_go_past_its_length_and_says_from_where_it_is_whole() {
    let w = world("space-log-length");
    let far = uri(FAR, "one");
    let n = note("n");
    let paths: Vec<String> = (0..200).map(|n| format!("com.example.note/{n}")).collect();
    let writes: Vec<SpaceWrite<'_>> = paths.iter().map(|at| put(at, &n)).collect();
    let mut revs = Vec::new();
    for round in 0..30 {
        let done = w
            .store
            .space_write(&w.alice, space(&far), &writes, START + round)
            .unwrap()
            .unwrap();
        revs.push(number(done.rev));
        let repo = w.repo(&w.alice, &far);
        let kept = (200 * (round as usize + 1)).min(4_096);
        assert_eq!(repo.ops.len(), kept, "round {round}");
        // The floor is the revision of the last that went, and what is left
        // of that commit does not count as whole.
        let gone = 200 * revs.len() - kept;
        let floor = (gone > 0).then(|| revs[(gone - 1) / 200]);
        assert_eq!(repo.floor, floor, "round {round}");
    }
}

#[test]
fn the_log_lets_go_what_is_older_than_thirty_days_a_little_at_a_time() {
    let w = world("space-log-age");
    let far = uri(FAR, "one");
    let n = note("n");
    let day = 24 * 60 * 60 * 1_000_000;
    let write = |at: &str, now: u64| {
        w.store
            .space_write(&w.alice, space(&far), &[put(at, &n)], now)
            .unwrap()
            .unwrap()
    };
    let mut last_old = None;
    for n in 0..100 {
        last_old = Some(write(&format!("com.example.note/{n}"), START + n));
    }
    let young = write("com.example.note/young", START + 20 * day);
    // Thirty days on, to the microsecond, nothing has gone.
    write("com.example.note/x", START + 30 * day);
    assert_eq!(w.repo(&w.alice, &far).ops.len(), 102);
    // Then as many as the commit adds and 64 more, and the rest with the next.
    write("com.example.note/y", START + 31 * day);
    let repo = w.repo(&w.alice, &far);
    assert_eq!(repo.ops.len(), 103 - 65);
    assert!(repo.floor.is_some());
    write("com.example.note/z", START + 31 * day);
    let repo = w.repo(&w.alice, &far);
    assert_eq!(repo.floor, last_old.map(|done| number(done.rev)));
    assert_eq!(repo.ops[0].0, number(young.rev));
    // The records it was of are all still there.
    assert_eq!(repo.records.len(), 104);
}

#[test]
fn an_account_can_have_only_so_many_repos_whose_hosts_never_answered() {
    let w = world("space-unheard");
    let n = note("n");
    let at = "com.example.note/a";
    let write = |who: &Account, uri: &str| {
        w.store
            .space_write(who, space(uri), &[put(at, &n)], START)
            .map(Option::unwrap)
    };
    // One is there already, for the tables.
    for k in 0..255 {
        write(&w.alice, &uri(FAR, &format!("s{k}"))).unwrap();
    }
    let one_more = uri(FAR, "one-more");
    let refused = write(&w.alice, &one_more);
    assert!(matches!(refused, Err(SpaceError::TooMany(Bound::Unheard))));
    assert_eq!(
        w.store.space_head(&w.alice, space(&one_more)).unwrap(),
        None
    );
    assert_eq!(
        w.count("SELECT count(*) FROM space WHERE uri LIKE '%one-more'"),
        0
    );
    // Those there are can be written to; others can write to that one; and a
    // space whose authority is here owes nobody anything.
    write(&w.alice, &uri(FAR, "s0")).unwrap();
    write(&w.bob, &one_more).unwrap();
    write(&w.alice, &uri(BOB, "whatever")).unwrap();
    // One host answers, and there is room for one.
    let owed = w.store.space_owed(1).unwrap().pop().unwrap();
    w.store
        .space_outcome(&owed, solarpds_store::space::Outcome::Refused, START)
        .unwrap();
    write(&w.alice, &one_more).unwrap();
    assert!(matches!(
        write(&w.alice, &uri(FAR, "another")),
        Err(SpaceError::TooMany(Bound::Unheard))
    ));
}

#[test]
fn a_deactivated_account_and_closed_writes_take_nothing() {
    let w = world("space-closed");
    let far = uri(FAR, "one");
    let n = note("n");
    let writes = [put("com.example.note/a", &n)];
    w.store
        .space_write(&w.alice, space(&far), &writes, START)
        .unwrap()
        .unwrap();
    let before = w.repo(&w.alice, &far);
    w.store.deactivate(ALICE, START).unwrap();
    for refused in [
        w.store.space_write(&w.alice, space(&far), &writes, START),
        w.store.space_clear(&w.alice, space(&far), &|_| true, START),
    ] {
        assert!(matches!(
            refused,
            Err(SpaceError::Write(WriteError::Deactivated))
        ));
    }
    // Nothing is owed by it either, and its key is looked up elsewhere.
    assert!(w.store.space_owed(10).unwrap().is_empty());
    let did = solarpds_syntax::Did::new(ALICE).unwrap();
    assert_eq!(w.store.account_key(did).unwrap(), None);
    w.store.activate(ALICE, START).unwrap();
    assert!(!w.store.space_owed(10).unwrap().is_empty());
    assert!(w.store.account_key(did).unwrap().is_some());

    w.store
        .set_power(PowerState::WindingDown, None, START)
        .unwrap();
    for refused in [
        w.store.space_write(&w.alice, space(&far), &writes, START),
        w.store.space_clear(&w.alice, space(&far), &|_| true, START),
    ] {
        assert!(matches!(
            refused,
            Err(SpaceError::Store(Error::WritesClosed))
        ));
    }
    assert!(w.store.space_owed(10).unwrap().is_empty());
    assert_eq!(w.repo(&w.alice, &far), before);
}

/// The files hold what nobody but the account and those it lets may read, and
/// keys.
#[cfg(unix)]
#[test]
fn the_files_are_their_owners_alone_and_nothing_is_written_if_they_are_not() {
    use std::os::unix::fs::PermissionsExt;
    let w = world("space-modes");
    let far = uri(FAR, "one");
    let n = note("n");
    let writes = [put("com.example.note/a", &n)];
    w.store
        .space_write(&w.alice, space(&far), &writes, START)
        .unwrap()
        .unwrap();
    w.store
        .upload_blob(&w.alice, &mut &PICTURE[..], "image/png", START)
        .unwrap();
    let mut seen = 0;
    for name in ["s.db", "s.db-wal", "s.db-shm"] {
        let mode = std::fs::metadata(w.dir.file(name)).unwrap().permissions();
        assert_eq!(mode.mode() & 0o077, 0, "{name}");
        seen += 1;
    }
    assert_eq!(seen, 3);
    std::fs::set_permissions(&w.db, std::fs::Permissions::from_mode(0o644)).unwrap();
    for refused in [
        w.store.space_write(&w.alice, space(&far), &writes, START),
        w.store.space_clear(&w.alice, space(&far), &|_| true, START),
    ] {
        assert!(matches!(
            refused,
            Err(SpaceError::Store(Error::NotPrivate(_)))
        ));
    }
    assert!(matches!(
        w.store.set_kem_key(&w.alice, &[7; 32]),
        Err(Error::NotPrivate(_))
    ));
}

#[test]
fn a_blob_of_a_public_record_and_of_a_space_stays_until_both_have_let_it_go() {
    for public_first in [true, false] {
        let w = world("space-blob-both");
        let far = uri(FAR, "one");
        let cid = Cid::of_raw(PICTURE);
        w.store
            .upload_blob(&w.alice, &mut &PICTURE[..], "image/png", START)
            .unwrap();
        let file = w.dir.file(&format!("s.db.blobs/{ALICE}/{cid}"));
        let post = post_with_image("both", &cid, "image/png", PICTURE.len());
        let shown = record(NOTE, "both", &[(cid, "image/png", PICTURE.len())]);
        w.store
            .space_write(
                &w.alice,
                space(&far),
                &[put("com.example.note/a", &shown)],
                START,
            )
            .unwrap();
        // Only a space has it yet, so nobody is served it.
        assert_eq!(w.store.blob(&w.alice, &cid).unwrap(), None);
        let public = |write| w.store.write(ALICE, &[write], START).unwrap();
        public(RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: "both",
            record: &post,
        });
        assert!(w.store.blob(&w.alice, &cid).unwrap().is_some());

        let late = START + 9 * KEEP_UNUSED_MICROS;
        let let_go_public = || {
            public(RecordWrite::Delete {
                collection: "app.bsky.feed.post",
                rkey: "both",
            });
            assert_eq!(w.store.blob(&w.alice, &cid).unwrap(), None);
        };
        let let_go_space = || {
            w.store
                .space_write(
                    &w.alice,
                    space(&far),
                    &[delete("com.example.note/a")],
                    START,
                )
                .unwrap();
            assert_eq!(w.holds(), 0);
        };
        if public_first {
            let_go_public();
        } else {
            let_go_space();
        }
        assert_eq!(w.store.clear_unused_blobs(late).unwrap(), 0);
        assert!(file.exists());
        if public_first {
            let_go_space();
        } else {
            let_go_public();
        }
        assert_eq!(w.store.clear_unused_blobs(late).unwrap(), 1);
        assert!(!file.exists());
    }
}

#[test]
fn two_spaces_keep_to_themselves_and_share_a_blob() {
    let w = world("space-two");
    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    let cid = Cid::of_raw(PICTURE);
    for who in [&w.alice, &w.bob] {
        w.store
            .upload_blob(who, &mut &PICTURE[..], "image/png", START)
            .unwrap();
    }
    let shown = record(NOTE, "shown", &[(cid, "image/png", PICTURE.len())]);
    let writes = [put("com.example.note/a", &shown)];
    for (who, uri) in [(&w.alice, &one), (&w.alice, &two), (&w.bob, &one)] {
        w.store
            .space_write(who, space(uri), &writes, START)
            .unwrap()
            .unwrap();
    }
    // One for each account, whatever the number of spaces.
    assert_eq!(w.holds(), 2);
    let (kept, others) = (w.repo(&w.alice, &two), w.repo(&w.bob, &one));
    w.store
        .space_clear(&w.alice, space(&one), &|_| true, START)
        .unwrap()
        .unwrap();
    assert!(w.repo(&w.alice, &one).records.is_empty());
    assert_eq!(w.repo(&w.alice, &two), kept);
    assert_eq!(w.repo(&w.bob, &one), others);
    assert_eq!(w.holds(), 2);
    // The last record of Alice's lets go of hers, and Bob's stays.
    w.store
        .space_write(
            &w.alice,
            space(&two),
            &[delete("com.example.note/a")],
            START,
        )
        .unwrap();
    assert_eq!(w.holds(), 1);
    assert_eq!(
        w.store
            .clear_unused_blobs(START + 9 * KEEP_UNUSED_MICROS)
            .unwrap(),
        1
    );
    check_whole(&w.conn);
}

/// Where an import left the repo is kept so that the same archive can be sent
/// again, which must not undo what was written since.
#[test]
fn a_write_or_a_clearing_ends_what_an_import_left() {
    let dir = TempDir::new("space-source");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    make_tables(&store, &alice);
    let conn = Connection::open(&db).unwrap();
    let far = uri(FAR, "one");
    let n = note("n");
    let write = [create("com.example.note/a", &n)];
    store
        .space_write(&alice, space(&far), &write, START)
        .unwrap()
        .unwrap();
    let left = || -> (Option<i64>, Option<Vec<u8>>) {
        conn.query_row(
            "SELECT r.source_rev, r.source_data
             FROM space_repo r JOIN space s ON s.id = r.space WHERE s.uri = ?1",
            [&far],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    for clear in [false, true] {
        conn.execute(
            "UPDATE space_repo SET source_rev = 5, source_data = zeroblob(32)",
            [],
        )
        .unwrap();
        assert!(left().0.is_some());
        if clear {
            store.space_clear(&alice, space(&far), &|_| true, START)
        } else {
            let write = [put("com.example.note/b", &n)];
            store.space_write(&alice, space(&far), &write, START)
        }
        .unwrap()
        .unwrap();
        assert_eq!(left(), (None, None));
    }
}
