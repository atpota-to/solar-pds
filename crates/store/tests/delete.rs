//! Deleting an account: that nothing of it is left, wherever the schema has a place for it,
//! that all that others have stays, that it can be cut off and gone on with, and what
//! becomes of a DID that comes back.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;
mod space_support;
mod space_world;

use common::{Repo, TempDir, key, record_bytes};
use did::{NOW, World as Moving, a_key, away, way_in};
use rusqlite::Connection;
use rusqlite::types::ValueRef;
use solarpds_drisl::Cid;
use solarpds_repo::Event;
use solarpds_store::{
    Account, By, Error, ImportOptions, NewSession, PowerState, RecordWrite, Store, WriteError,
};
use space_support::{ALICE, BOB, FAR, START, put, record, space, uri};
use space_world::{ANYONE, MANAGED, READS, World, world};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const THERE: &str = "https://new.example.net";

/// The tables with a column by this name that has a number in it.
fn tables(conn: &Connection, column: &str) -> Vec<String> {
    conn.prepare(
        "SELECT t.name FROM sqlite_schema t JOIN pragma_table_info(t.name) c
         WHERE t.type = 'table' AND c.name = ?1 AND c.type = 'INTEGER' ORDER BY t.name",
    )
    .unwrap()
    .query_map([column], |row| row.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// The rows of a table that this is so of, each in one line.
fn rows(conn: &Connection, table: &str, which: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare(&format!("SELECT * FROM {table} WHERE {which}"))
        .unwrap();
    let columns = stmt.column_count();
    let mut rows = stmt.query([]).unwrap();
    let mut all = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        let line: Vec<String> = (0..columns)
            .map(|i| match row.get_ref(i).unwrap() {
                ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
                other => format!("{other:?}"),
            })
            .collect();
        all.push(format!("{table}: {}", line.join(" ")));
    }
    all.sort();
    all
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// Every place where these bytes are: the table and the column, with how many rows.
fn mentions(conn: &Connection, what: &str) -> BTreeMap<String, i64> {
    let mut found = BTreeMap::new();
    let columns: Vec<(String, String)> = conn
        .prepare(
            "SELECT t.name, c.name FROM sqlite_schema t JOIN pragma_table_info(t.name) c
             WHERE t.type = 'table'",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for (table, column) in columns {
        let sql = format!(
            "SELECT count(*) FROM {table} WHERE instr(CAST({column} AS BLOB), CAST('{what}' AS BLOB))"
        );
        match count(conn, &sql) {
            0 => {}
            n => {
                found.insert(format!("{table}.{column}"), n);
            }
        }
    }
    found
}

fn post(store: &Store, who: &str, rkey: &str, text: &str, now: u64) {
    let record = record_bytes(text);
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey,
        record: &record,
    };
    store.write(who, &[write], now).unwrap();
}

/// Has something of an account in every table there is. `other` is somebody else's space, in
/// which it writes too.
fn fill(w: &World, who: &Account, other: &str) {
    let store = &w.store;
    store.set_owner(Some(who)).unwrap();
    let did = who.did.as_str();
    let mine = format!("the words of {did}");
    post(store, did, "one", &mine, START);

    // A picture in a post, one in a space and one that nobody shows.
    let picture = |n: u8| format!("picture {n} of {did}").into_bytes();
    for n in 0..3 {
        store
            .upload_blob(who, &mut &picture(n)[..], "image/png", START)
            .unwrap();
    }
    let shown = |n: u8| (Cid::of_raw(&picture(n)), "image/png", picture(n).len());
    let bytes = record("app.bsky.feed.post", &mine, &[shown(0)]);
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "two",
        record: &bytes,
    };
    store.write(did, &[write], START).unwrap();

    // Whoever is signed in.
    let app = store
        .create_app_password(who, "phone", false, START)
        .unwrap();
    let app = store.check_app_password(who, &app).unwrap().unwrap();
    store
        .keep_refresh_token(&format!("token of {did}"), who, &app.name, START * 2, START)
        .unwrap();
    let password = store.set_account_password(who, false, START).unwrap();
    let hash = store
        .check_account_password(who, &password)
        .unwrap()
        .unwrap();
    let asks = NewSession {
        client_id: "https://app.example/client-metadata.json",
        client_key: None,
        dpop_jkt: Some("thumbprint"),
        asked: "atproto",
        scope: "atproto",
        redirect_uri: "https://app.example/back",
        challenge: "challenge",
        refreshes: true,
        expires: START * 2,
    };
    store.approve(who, &hash, &asks, START).unwrap();
    store.set_preferences(who, mine.as_bytes()).unwrap();
    store.sending_elsewhere(who, THERE).unwrap();

    // Spaces of its own, with somebody else in them, and one of somebody else.
    for (name, policy) in [("own", ANYONE), ("managed", MANAGED)] {
        let own = uri(did, name);
        store
            .space_create(who, space(&own), &space_world::policy(policy), START)
            .unwrap();
        if policy == ANYONE {
            w.put_members(&own, &[(FAR, READS)], START);
            w.wrote(&own, space_world::CAROL, START + 1);
        }
        w.listen(
            &own,
            ("https://listens.test", space_world::DAVE),
            START * 2,
            START,
        )
        .unwrap();
        let bytes = record("com.example.note", &mine, &[shown(1)]);
        store
            .space_write(
                who,
                space(&own),
                &[put("com.example.note/a", &bytes)],
                START,
            )
            .unwrap();
        w.conn
            .execute(
                "INSERT INTO space_since (space, since, coming) VALUES (?1, 1, 0)",
                [w.id(&own)],
            )
            .unwrap();
    }
    for uri in [other, &uri(FAR, "far")] {
        let bytes = record("com.example.note", &mine, &[shown(1)]);
        store
            .space_write(who, space(uri), &[put("com.example.note/b", &bytes)], START)
            .unwrap();
        store.space_same_going(who, space(uri)).unwrap();
    }
    // Something that was being taken in when the power went.
    w.conn
        .execute(
            "INSERT INTO space_spare (account, since) VALUES (?1, ?2)",
            [who.id, i64::try_from(START).unwrap()],
        )
        .unwrap();
    let spare = w.conn.last_insert_rowid();
    w.conn
        .execute(
            "INSERT INTO space_record (repo, path, cid, bytes) VALUES (?1, 'a/b', x'00', ?2)",
            (spare, mine.as_bytes()),
        )
        .unwrap();
    // What is known of its identity, and the authenticator app it signs in with.
    for kind in ["door:", "still:", "known:", "next:", "codes:"] {
        // An empty map: nothing is said in it.
        w.conn
            .execute(
                "INSERT OR REPLACE INTO secret (name, value) VALUES (?1 || ?2, x'a0')",
                [kind, did],
            )
            .unwrap();
    }
    w.conn
        .execute("DELETE FROM secret WHERE name = 'door:' || ?1", [did])
        .unwrap();
}

fn delete(store: &Store, did: &str, now: u64) -> Result<(), Error> {
    store.delete_account(&store.before(did).unwrap(), false, now)
}

#[test]
fn nothing_is_left_of_it_in_any_table_and_others_have_all_that_they_had() {
    let w = world("delete-all");
    // Each writes in a space of the other's.
    let (alices, bobs) = (uri(ALICE, "own"), uri(BOB, "own"));
    fill(&w, &w.bob, &alices);
    fill(&w, &w.alice, &uri(FAR, "first"));
    let bytes = record("com.example.note", "of alice, in bob's", &[]);
    w.store
        .space_write(
            &w.alice,
            space(&bobs),
            &[put("com.example.note/c", &bytes)],
            START + 5,
        )
        .unwrap();
    w.store
        .space_same_going(&w.alice, space(&uri(FAR, "far")))
        .unwrap();

    // Whatever table comes later has to be filled here, or this test says nothing of it.
    let of_accounts = tables(&w.conn, "account");
    for who in [&w.alice, &w.bob] {
        for table in &of_accounts {
            let there = rows(&w.conn, table, &format!("account = {}", who.id));
            // The box has one owner, who was named last.
            let is_there = table != "box_owner" || who.did == ALICE;
            assert_eq!(!there.is_empty(), is_there, "{} in {table}", who.did);
        }
        for table in tables(&w.conn, "space") {
            let own = format!("space = {}", w.id(&uri(&who.did, "own")));
            // Of these two one is for whoever moved, about the spaces of others.
            if table != "same_at" {
                assert!(!rows(&w.conn, &table, &own).is_empty(), "{table}");
            }
        }
        for table in tables(&w.conn, "repo") {
            let theirs = format!(
                "repo IN (SELECT rows FROM space_repo WHERE account = {0}
                          UNION SELECT rows FROM space_spare WHERE account = {0})",
                who.id
            );
            assert!(!rows(&w.conn, &table, &theirs).is_empty(), "{table}");
        }
    }
    let bob_has = |w: &World| -> Vec<Vec<String>> {
        let mut all = Vec::new();
        for table in &of_accounts {
            all.push(rows(&w.conn, table, &format!("account = {}", w.bob.id)));
        }
        for table in tables(&w.conn, "space") {
            // By the account's number the rows are looked at above.
            if !of_accounts.contains(&table) {
                let own = format!("space IN (SELECT id FROM space WHERE host = {})", w.bob.id);
                all.push(rows(&w.conn, &table, &own));
            }
        }
        all.push(rows(
            &w.conn,
            "secret",
            &format!("name NOT LIKE '%{ALICE}'"),
        ));
        all.push(rows(
            &w.conn,
            "oauth_challenge",
            &format!("challenge LIKE '{BOB} %'"),
        ));
        all.push(rows(&w.conn, "account", &format!("id = {}", w.bob.id)));
        all
    };
    w.store.deactivate(ALICE, START + 10).unwrap();
    let before = bob_has(&w);
    delete(&w.store, ALICE, START + 11).unwrap();
    assert_eq!(
        w.store.deleted_accounts().unwrap(),
        [(ALICE.to_owned(), true)]
    );
    w.store.clear_deleted().unwrap();
    assert_eq!(
        w.store.deleted_accounts().unwrap(),
        [(ALICE.to_owned(), false)]
    );

    for table in &of_accounts {
        let left = rows(&w.conn, table, &format!("account = {}", w.alice.id));
        if table == "event" {
            assert_eq!(left.len(), 1, "that it was deleted");
        } else {
            assert_eq!(left, Vec::<String>::new(), "in {table}");
        }
    }
    // The list of members and the set of writers of somebody else's space are that one's, and
    // the space that bob writes in is still called what it is called.
    let mut mentioned = mentions(&w.conn, ALICE);
    for (place, n) in [
        ("account.did", 1),
        ("account.commit_bytes", 1),
        ("event.frame", 1),
        ("space.uri", 1),
        ("space_writer.did", 1),
    ] {
        assert_eq!(mentioned.remove(place), Some(n), "{place}");
    }
    assert_eq!(mentioned, BTreeMap::new());
    assert_eq!(mentions(&w.conn, "words of did:plc:alice"), BTreeMap::new());

    for (before, after) in before.iter().zip(&bob_has(&w)) {
        assert_eq!(before, after);
    }
    // No row goes by the number of a space or of a repo that is not there.
    let mut faults = Vec::new();
    w.store
        .space_check(&mut |at, fault| faults.push(format!("{at:?} {fault}")))
        .unwrap();
    faults.retain(|fault| !fault.contains("a/b"));
    assert_eq!(faults, Vec::<String>::new());
    let bob = w.store.account(BOB).unwrap().unwrap();
    assert_eq!(w.paths(BOB, &alices), ["com.example.note/b"]);
    assert!(!w.db.with_file_name(format!("s.db.blobs/{ALICE}")).exists());
    assert_eq!(
        w.store
            .blob(&bob, &Cid::of_raw(format!("picture 0 of {BOB}").as_bytes()))
            .unwrap()
            .map(|blob| blob.path.exists()),
        Some(true)
    );
}

#[test]
fn nothing_of_it_is_on_the_disk_any_more() {
    let w = world("delete-off-the-disk");
    fill(&w, &w.alice, &uri(FAR, "first"));
    // Enough for whole pages of it to be let go of.
    for n in 0..300 {
        let text = format!("one of many words of {ALICE}: {n}");
        post(&w.store, ALICE, &format!("n{n}"), &text, START + n);
    }
    w.store.deactivate(ALICE, START + 1000).unwrap();
    delete(&w.store, ALICE, START + 1001).unwrap();
    w.store.clear_deleted().unwrap();
    for end in ["", "-wal"] {
        let file = PathBuf::from(format!("{}{end}", w.db.display()));
        let there = std::fs::read(file).unwrap();
        for what in ["words of did:plc:alice", "picture", "com.example.note"] {
            let found = there
                .windows(what.len())
                .any(|part| part == what.as_bytes());
            assert!(!found, "{what} in s.db{end}");
        }
    }
}

#[test]
fn from_the_first_moment_there_is_no_such_account() {
    let w = Moving::new("delete-first");
    w.post().unwrap();
    let app = w
        .store
        .create_app_password(&w.account(), "phone", false, NOW)
        .unwrap();
    let was = w.account();
    w.store.set_owner(Some(&was)).unwrap();
    w.store.deactivate(&w.did, NOW).unwrap();
    delete(&w.store, &w.did, NOW).unwrap();

    assert_eq!(w.store.account(&w.did).unwrap(), None);
    assert_eq!(w.store.owner().unwrap(), None);
    assert!(w.store.here(NOW, 10).unwrap().accounts.is_empty());
    assert_eq!(w.store.account_by_handle(did::HANDLE).unwrap(), None);
    assert!(w.store.account_dids().unwrap().is_empty());
    assert!(w.store.accounts_page(None, 10).unwrap().is_empty());
    assert_eq!(w.store.check_app_password(&was, &app).unwrap(), None);
    assert!(w.store.app_passwords(&was).unwrap().is_empty());
    assert_eq!(w.store.signing_key_public(&was).unwrap(), None);
    assert_eq!(w.store.kem_key(&was).unwrap(), None);
    let no_account = |done: Result<(), Error>| assert!(matches!(done, Err(Error::NoSuchAccount)));
    no_account(w.store.activate(&w.did, NOW));
    no_account(w.store.deactivate(&w.did, NOW));
    no_account(w.store.set_owner(Some(&was)));
    no_account(w.store.set_signing_key(&w.did, &a_key(9)));
    no_account(w.store.set_identity(&w.did, None, b"\xa0", NOW));
    no_account(w.store.activate_as(&w.did, None, b"\xa0", NOW));
    no_account(delete(&w.store, &w.did, NOW));
    assert_eq!(
        w.store.before(&w.did).unwrap().account,
        solarpds_store::Here::No
    );

    // Relays are told, once.
    let events = w.store.events_after(0, 1000).unwrap();
    let mut frame = Vec::new();
    let told = events.last().unwrap();
    let deleted = Event::Account {
        did: &w.did,
        active: false,
        status: Some("deleted"),
    };
    solarpds_repo::encode_event(told.0, NOW, &deleted, &mut frame);
    assert_eq!(told.1, frame);
}

#[test]
fn its_number_goes_to_nobody_else() {
    let dir = TempDir::new("delete-number");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let made = |did: &str| {
        store.create_account(did, &key(), START).unwrap();
        let conn = Connection::open(dir.file("s.db")).unwrap();
        count(&conn, "SELECT max(id) FROM account")
    };
    let first = made(ALICE);
    store.deactivate(ALICE, START).unwrap();
    delete(&store, ALICE, START).unwrap();
    store.clear_deleted().unwrap();
    assert_eq!(made(BOB), first + 1);
}

#[test]
fn it_is_refused_while_it_would_be_too_soon() {
    let mut w = Moving::new("delete-refused");
    assert!(matches!(
        delete(&w.store, &w.did, NOW),
        Err(Error::StillActive)
    ));
    let early = w.before();
    w.store.deactivate(&w.did, NOW).unwrap();
    assert!(matches!(
        w.store.delete_account(&early, false, NOW),
        Err(Error::Moved)
    ));

    w.open(&way_in());
    assert!(matches!(
        delete(&w.store, &w.did, NOW),
        Err(Error::DoorOpen)
    ));
    w.store.close_door(&w.before(), false).unwrap();

    // An operation to leave by that nobody knows the end of.
    w.store.activate(&w.did, NOW).unwrap();
    let leaves = w.signed(&w.ours, away);
    w.open(&did::way_out());
    let code = w.store.new_door_code(&w.did, NOW).unwrap();
    w.keep(&leaves, By::LetOut(&code)).unwrap();
    let after = NOW + 25 * did::HOUR;
    assert!(matches!(
        delete(&w.store, &w.did, after),
        Err(Error::OnItsWay(_))
    ));
    w.store
        .set_power(PowerState::WindingDown, None, NOW)
        .unwrap();
    let forgets = |w: &Moving| w.store.delete_account(&w.before(), true, after);
    assert!(matches!(forgets(&w), Err(Error::WritesClosed)));
    w.store.set_power(PowerState::Awake, None, NOW).unwrap();
    forgets(&w).unwrap();
    assert_eq!(w.before().operation, None);
    // It lands all the same, and changes nothing here.
    w.take(&solarpds_drisl::Value::decode(leaves.bytes()).unwrap());
    assert_eq!(w.settle(), solarpds_store::Settled::Nothing);
}

/// A store with an account that has more than goes in one step.
fn many(name: &str, records: usize) -> (TempDir, PathBuf, Store) {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let mut store = Store::open(&db).unwrap();
    let repo = Repo::build(ALICE, records, 7);
    let options = ImportOptions {
        deactivated: true,
        ..ImportOptions::default()
    };
    store.import_repo(&mut &repo.car()[..], &options).unwrap();
    (dir, db, store)
}

fn left(db: &Path) -> i64 {
    let conn = Connection::open(db).unwrap();
    count(
        &conn,
        "SELECT (SELECT count(*) FROM record) + (SELECT count(*) FROM node)",
    )
}

#[test]
fn it_can_be_cut_off_anywhere_and_gone_on_with() {
    let (_dir, db, store) = many("delete-cut", 12_000);
    let all = left(&db);
    delete(&store, ALICE, START).unwrap();
    assert_eq!(left(&db), all, "the first step is a short one");
    // Writes are closed under it, as by a supervisor that sees the battery.
    let mut had = all;
    let mut cuts = 0;
    loop {
        let (path, before) = (db.clone(), had);
        let closes = std::thread::spawn(move || {
            while left(&path) >= before {
                std::thread::yield_now();
                if std::thread::panicking() {
                    return;
                }
            }
            let store = Store::open_existing(&path).unwrap();
            store
                .set_power(PowerState::WindingDown, None, START)
                .unwrap();
        });
        let store = Store::open_existing(&db).unwrap();
        let done = store.clear_deleted();
        closes.join().unwrap();
        store.set_power(PowerState::Awake, None, START).unwrap();
        match done {
            Err(Error::WritesClosed) => cuts += 1,
            Ok(()) => break,
            Err(e) => panic!("{e}"),
        }
        let now = left(&db);
        assert!(now < had, "each does something");
        assert_eq!(
            store.deleted_accounts().unwrap(),
            [(ALICE.to_owned(), true)]
        );
        had = now;
        if cuts == 3 {
            break;
        }
    }
    store.clear_deleted().unwrap();
    assert_eq!(left(&db), 0);
    assert_eq!(
        store.deleted_accounts().unwrap(),
        [(ALICE.to_owned(), false)]
    );
}

#[test]
fn others_can_write_while_it_is_cleared() {
    let (_dir, db, store) = many("delete-beside", 30_000);
    store.create_account(BOB, &key(), START).unwrap();
    delete(&store, ALICE, START).unwrap();
    let clears = std::thread::spawn(move || store.clear_deleted().unwrap());
    let other = Store::open_existing(&db).unwrap();
    let mut slowest = std::time::Duration::ZERO;
    let mut n = 0u64;
    while !clears.is_finished() {
        let began = std::time::Instant::now();
        post(&other, BOB, &format!("n{n}"), "a post", START + n);
        let took = began.elapsed();
        slowest = slowest.max(took);
        n += 1;
        // SQLite has nobody wait in a line: one that wrote on and on would keep the other out.
        // So the store is left alone for as long as this had it, however slow the machine is.
        std::thread::sleep(took.max(std::time::Duration::from_millis(2)));
    }
    clears.join().unwrap();
    assert!(n > 1);
    assert!(slowest.as_secs() < 3, "{slowest:?}");
}

#[test]
fn a_did_that_comes_back_finds_nothing_of_what_was_and_gets_other_keys() {
    let w = Moving::new("delete-back");
    w.post().unwrap();
    let was = w.account();
    let old = w.store.signing_key_public(&was).unwrap().unwrap();
    let conn = Connection::open(w.path()).unwrap();
    let id = count(&conn, "SELECT id FROM account");
    w.store.deactivate(&w.did, NOW).unwrap();
    // It is cut off after the first step, and what comes next does the rest.
    delete(&w.store, &w.did, NOW).unwrap();
    assert_eq!(count(&conn, "SELECT count(*) FROM record"), 1);
    let account = w
        .store
        .account_arrives(&w.before(), &w.seen(), NOW)
        .unwrap();
    assert_eq!(count(&conn, "SELECT count(*) FROM record"), 0);
    assert_eq!(count(&conn, "SELECT id FROM account"), id);
    assert!(w.store.deleted_accounts().unwrap().is_empty());
    let new = w.store.signing_key_public(&account).unwrap().unwrap();
    assert_ne!(new, old);
    assert!(w.store.kem_key(&account).unwrap().is_some());
    assert!(account.rev > was.rev, "relays have seen the one before");
    assert!(!w.is_active());
    assert!(!w.store.commit_bytes(&account).unwrap().is_empty());
}

#[test]
fn a_repo_is_taken_in_where_one_was_deleted() {
    let (_dir, db, mut store) = many("delete-import", 500);
    delete(&store, ALICE, START).unwrap();
    let repo = Repo::build(ALICE, 20, 8);
    let options = ImportOptions::default();
    // The first after a cut, the second after a deletion that was done.
    for _ in 0..2 {
        let report = store.import_repo(&mut &repo.car()[..], &options).unwrap();
        assert_eq!(report.records, 21);
        assert_eq!(
            left(&db),
            i64::try_from(report.records + report.nodes).unwrap()
        );
        let account = store.account(ALICE).unwrap().unwrap();
        assert_eq!(account.commit, repo.commit_cid);
        store.deactivate(ALICE, START).unwrap();
        delete(&store, ALICE, START).unwrap();
        store.clear_deleted().unwrap();
        assert_eq!(left(&db), 0);
    }
    let made = store.create_account(ALICE, &key(), START);
    assert!(made.is_ok());
    assert!(matches!(
        store.create_account(ALICE, &key(), START),
        Err(WriteError::AccountExists)
    ));
}

#[test]
fn whoever_reads_on_from_before_missed_nothing() {
    let dir = TempDir::new("delete-events");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    for did in [ALICE, BOB] {
        store.create_account(did, &key(), START).unwrap();
    }
    for n in 0..120 {
        post(&store, ALICE, &format!("n{n}"), "of alice", START + n);
        post(&store, BOB, &format!("n{n}"), "of bob", START + n);
    }
    let read_to = store.events_after(0, 1000).unwrap()[100].0;
    let conn = Connection::open(&db).unwrap();
    let noted = || rows(&conn, "sqlite_sequence", "name = 'event_trimmed'");
    let trimmed = noted();
    store.deactivate(ALICE, START + 500).unwrap();
    delete(&store, ALICE, START + 500).unwrap();
    store.clear_deleted().unwrap();
    assert_eq!(noted(), trimmed);
    let events = store.events_after(read_to, 1000).unwrap();
    let words: Vec<bool> = events
        .iter()
        .map(|event| event.1.windows(8).any(|part| part == b"of alice"))
        .collect();
    assert!(words.len() > 60 && !words.contains(&true));
    // The numbers that the log goes by are as they are counted.
    let kept = count(
        &conn,
        "SELECT seq FROM sqlite_sequence WHERE name = 'event_kept'",
    );
    assert_eq!(kept, count(&conn, "SELECT count(*) FROM event"));
    let bytes = count(
        &conn,
        "SELECT seq FROM sqlite_sequence WHERE name = 'event_bytes'",
    );
    assert_eq!(bytes, count(&conn, "SELECT sum(length(frame)) FROM event"));
}

#[test]
fn the_folder_of_its_blobs_goes_and_what_somebody_else_put_there_stays() {
    let dir = TempDir::new("delete-folder");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let root = dir.file("s.db.blobs");
    let make = |did: &str| {
        store.create_account(did, &key(), START).unwrap();
        let account = store.account(did).unwrap().unwrap();
        store
            .upload_blob(&account, &mut &b"a picture"[..], "image/png", START)
            .unwrap();
        // What was left by an upload that was cut off, and by a power cut.
        let folder = root.join(did);
        std::fs::write(folder.join(".incoming-1-1-0123456789abcdef"), b"some").unwrap();
        std::fs::write(folder.join(Cid::of_raw(b"other").to_string()), b"other").unwrap();
        folder
    };
    let remove = |did: &str| {
        store.deactivate(did, START).unwrap();
        delete(&store, did, START).unwrap();
        store.clear_deleted().unwrap();
    };
    let folder = make(ALICE);
    remove(ALICE);
    assert!(!folder.exists());
    // One that the owner has on another disk, with something of theirs in it.
    let folder = make(BOB);
    let elsewhere = dir.file("another-disk");
    std::fs::rename(&folder, &elsewhere).unwrap();
    std::fs::write(elsewhere.join("notes.txt"), b"mine").unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
    remove(BOB);
    assert!(std::fs::symlink_metadata(&folder).is_err());
    let left: Vec<_> = std::fs::read_dir(&elsewhere)
        .unwrap()
        .map(|file| file.unwrap().file_name())
        .collect();
    assert_eq!(left, ["notes.txt"]);
}

#[test]
fn of_a_did_that_was_deleted_only_what_is_to_be_seen_to_is_kept() {
    let mut world = Moving::new("looked-deleted");
    let op = world.next(&world.owner, away);
    world.take(&op);
    world.store.deactivate(&world.did, NOW).unwrap();
    world
        .store
        .delete_account(&world.before(), false, NOW)
        .unwrap();
    world.store.clear_deleted().unwrap();
    let look = |found: Option<&str>| {
        world
            .store
            .looked(&world.before(), &world.seen(), found, NOW)
            .unwrap();
        world.store.known(&world.did).unwrap()
    };
    let known = look(None);
    assert!(known.chain.is_none() && known.looked.is_none());
    let known = look(Some("it names this server"));
    assert_eq!(known.found.as_deref(), Some("it names this server"));
    assert!(look(None).found.is_none());
}
