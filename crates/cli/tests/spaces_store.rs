//! `solarpds spaces list`, `export`, `import`, `check` and `renew`: what the
//! owner of a server sees of spaces, takes out, puts back and puts right.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
#[path = "../../store/tests/space_support/mod.rs"]
mod space_support;
mod spaces_command;

use common::TempDir;
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_space::{Member, Policy};
use solarpds_store::space::{Listener, Outcome, Owed};
use solarpds_store::{Account, PowerState, Store};
use solarpds_syntax::{Did, Tid};
use space_support::{
    ALICE, BOB, FAR, START, account, archive, everything, lose, on_disk, put, record, show, space,
    uri,
};
use spaces_command::{fine, now_micros, refused, serve, solarpds, store, text};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;

const PERSONAL: &str = r#"{"$type":"com.atproto.personalspace.policy"}"#;
const ANYONE: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
const MANAGED: &str =
    r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space"}"#;

fn policy(json: &str) -> Policy {
    Policy::read(&solarpds_drisl::from_json(json.as_bytes()).unwrap()).unwrap()
}

/// A store with two accounts whose spaces are on.
fn two(name: &str) -> (TempDir, Store, Account, Account) {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let (alice, bob) = (account(&store, ALICE, true), account(&store, BOB, true));
    (dir, store, alice, bob)
}

fn note(store: &Store, who: &Account, uri: &str, name: &str, now: u64) -> Tid {
    let bytes = record("com.example.note", name, &[]);
    let at = format!("com.example.note/{name}");
    let done = store.space_write(who, space(uri), &[put(&at, &bytes)], now);
    done.unwrap().unwrap().rev
}

/// The lines that come after the one of this account or this space, as far as
/// they are further in.
fn under<'t>(said: &'t str, name: &str) -> Vec<&'t str> {
    let depth = |line: &str| line.len() - line.trim_start().len();
    let mut lines = said
        .lines()
        .skip_while(|line| !line.trim().starts_with(name));
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("no {name} in {said}"));
    lines
        .take_while(|line| depth(line) > depth(first))
        .map(str::trim)
        .collect()
}

/// Each account, each space it is in or is the authority of, and how far word
/// of its repo has come.
#[test]
fn the_list_shows_who_is_in_what_and_what_is_owed() {
    let (dir, store, alice, bob) = two("spaces-list");
    let carol = account(&store, "did:plc:carolcarolcarolcarolcaro", false);
    let own = |name: &str| uri(ALICE, name);
    for (name, json) in [
        ("diary", PERSONAL),
        ("club", ANYONE),
        ("game", MANAGED),
        ("old", ANYONE),
    ] {
        store
            .space_create(&alice, space(&own(name)), &policy(json), START)
            .unwrap();
    }
    let hosted = |name: &str| store.hosted_space(space(&own(name))).unwrap().unwrap();
    let may = |write| Member { read: true, write };
    store
        .space_members_put(
            &hosted("club"),
            &[
                (Did::new(BOB).unwrap(), may(true)),
                (Did::new(&carol.did).unwrap(), may(false)),
            ],
            START,
        )
        .unwrap();
    note(&store, &alice, &own("diary"), "one", START);
    note(&store, &alice, &own("diary"), "two", START + 1_000_000);
    note(&store, &bob, &own("club"), "one", START);
    let far = uri(FAR, "forum");
    note(&store, &bob, &far, "one", START);
    let listener = Listener {
        endpoint: "https://listener.test/xrpc",
        token: "secret",
        who: "did:web:listener.test",
        expires_micros: START + 60_000_000,
    };
    store.space_listen(&hosted("old"), listener, START).unwrap();
    store.space_delete(&hosted("old"), START + 1).unwrap();

    let said = fine(&dir, &["spaces", "list", "s.db"]);
    assert!(
        said.contains(&format!("{ALICE}  (no handle)  spaces on\n")),
        "{said}"
    );
    assert!(said.contains("spaces not on"), "{said}");
    assert_eq!(under(&said, &carol.did), [""; 0]);
    assert_eq!(under(&said, &own("diary"))[0], "its own, for itself alone");
    let diary = under(&said, &own("diary"))[1];
    assert!(
        diary.starts_with("2 records, ") && diary.contains(", revision "),
        "{said}"
    );
    assert!(diary.contains("2026-"), "{said}");
    assert_eq!(
        under(&said, &own("game")),
        [
            "its own, for whoever did:web:app.test#space lets in, with 0 writers",
            "nothing written"
        ]
    );
    assert_eq!(
        under(&said, &own("club"))[0],
        "its own, for 2 members it has listed, with 1 writer"
    );
    // Its host is this server, which has it already.
    let bobs = &said[said.find(BOB).unwrap()..];
    assert!(bobs.contains("spaces on\n"), "{said}");
    let club = under(bobs, &own("club"));
    assert!(
        club.len() == 1 && club[0].starts_with("1 record, "),
        "{said}"
    );
    let forum = under(&said, &far);
    assert!(
        forum[1].contains("the space's host has still to hear of it"),
        "{said}"
    );
    assert!(
        said.contains("https://listener.test/xrpc has still to hear that")
            && said.contains(&format!("{} has been deleted", own("old"))),
        "{said}"
    );
    assert!(!said.contains("secret"), "{said}");

    // Who may write in Alice's game is for an app to say, and this server to
    // ask it, while she is active here. While she is not, the server she is on
    // is its host.
    note(&store, &bob, &own("game"), "one", START);
    let bobs_game = || {
        let said = fine(&dir, &["spaces", "list", "s.db", BOB]);
        under(&said, &own("game"))[1].to_owned()
    };
    let game = bobs_game();
    assert!(game.starts_with("the app that decides"), "{game}");
    store.deactivate(ALICE, START).unwrap();
    let game = bobs_game();
    assert!(game.starts_with("the space's host has still"), "{game}");
    store.activate(ALICE, START).unwrap();
    assert!(bobs_game().starts_with("the app that decides"));

    // Whoever has been taken out of a space is not counted among its writers.
    store
        .space_writer_remove(&hosted("club"), Did::new(BOB).unwrap(), START + 2_000_000)
        .unwrap();
    let said = fine(&dir, &["spaces", "list", "s.db", ALICE]);
    let club = under(&said, &own("club"))[0];
    assert!(club.ends_with("with 0 writers"), "{said}");

    // One account, and nothing of anybody else's.
    let only = fine(&dir, &["spaces", "list", "s.db", BOB]);
    assert!(!only.contains(&format!("{ALICE}  ")), "{only}");
    assert!(
        !only.contains("listener.test") && !only.contains("diary"),
        "{only}"
    );
    assert!(only.contains(&far), "{only}");

    // A host that does not answer, and how long it has not.
    let owed = store.space_owed(100).unwrap();
    let to_far = owed
        .iter()
        .find(|owed| matches!(owed, Owed::Repo { did, .. } if did == BOB));
    store
        .space_outcome(to_far.unwrap(), Outcome::Again, START + 5_000_000)
        .unwrap();
    let said = fine(&dir, &["spaces", "list", "s.db", BOB]);
    let forum = under(&said, &far);
    assert!(
        forum[1].contains("no answer since 2026-") && forum[1].contains("1 try"),
        "{said}"
    );

    // One that is not active is said to be so.
    assert!(!said.contains("not active"), "{said}");
    store.deactivate(BOB, START + 6_000_000).unwrap();
    let said = fine(&dir, &["spaces", "list", "s.db", BOB]);
    assert!(said.contains("the account is not active"), "{said}");

    refused(&dir, &["spaces", "list", "s.db", "did:plc:nobody"]);
    refused(&dir, &["spaces", "list", "nowhere.db"]);
    assert!(!dir.file("nowhere.db").exists());
}

/// There may be more accounts, and more spaces of one, than are asked for at a
/// time, and each is shown once.
#[test]
fn a_long_list_shows_each_once() {
    let (dir, store, alice, _) = two("spaces-list-long");
    for i in 0..205 {
        note(
            &store,
            &alice,
            &uri(FAR, &format!("n{i}")),
            "one",
            START + i,
        );
        let did = format!("did:web:n{i}.example.com");
        store
            .create_account(&did, &spaces_command::key(7), START)
            .unwrap();
    }
    let said = fine(&dir, &["spaces", "list", "s.db"]);
    for i in 0..205 {
        assert_eq!(said.matches(&format!("/n{i}\n")).count(), 1);
        assert_eq!(
            said.matches(&format!("did:web:n{i}.example.com  ")).count(),
            1
        );
    }
}

/// What is taken out of one store goes into another whole, and says which
/// pictures have still to be brought.
#[test]
fn a_repo_goes_out_to_a_file_and_into_another_store() {
    let (dir, store, alice, _) = two("spaces-export");
    let far = uri(FAR, "forum");
    show(&store, &alice, &far, "com.example.note/a", &[b"one"]);
    show(
        &store,
        &alice,
        &far,
        "com.example.note/b",
        &[b"one", b"two"],
    );
    note(&store, &alice, &far, "c", START + 1);
    // Public records can name none of them, and do not.
    let said = fine(&dir, &["spaces", "export", "s.db", ALICE, &far, "out.car"]);
    assert!(said.contains("3 records"), "{said}");
    let within = format!("s.db.blobs/{ALICE}");
    assert!(said.contains("2 blobs") && said.contains(&within), "{said}");
    let file = dir.file("out.car");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "anybody can read what is not public");
    let bytes = std::fs::read(&file).unwrap();
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let was = on_disk(&conn, ALICE, &far).unwrap();
    // It is the archive that the records make, and no other.
    let records: BTreeMap<String, Vec<u8>> = was
        .records
        .iter()
        .map(|(at, (_, bytes))| (at.clone(), bytes.clone()))
        .collect();
    let end = |bytes: &[u8]| bytes[bytes.len() - 200..].to_vec();
    assert_eq!(end(&bytes), end(&archive(ALICE, &far, START, &records)));

    // A later one takes the place of the file.
    std::fs::write(&file, b"an older one").unwrap();
    fine(&dir, &["spaces", "export", "s.db", ALICE, &far, "out.car"]);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);

    // Into another store that has the account.
    let other = Store::open(&dir.file("other.db")).unwrap();
    let alice_there = account(&other, ALICE, true);
    let said = fine(
        &dir,
        &["spaces", "import", "other.db", ALICE, &far, "out.car"],
    );
    assert!(said.contains("3 records"), "{said}");
    assert!(
        said.contains("2 blobs that its records name are not here"),
        "{said}"
    );
    assert!(
        said.contains(&format!("solarpds blobs other.db {ALICE}")),
        "{said}"
    );
    let conn_there = Connection::open(dir.file("other.db")).unwrap();
    let there = on_disk(&conn_there, ALICE, &far).unwrap();
    assert_eq!((&there.records, &there.data), (&was.records, &was.data));
    assert!(there.rev > was.rev);
    let checked = solarpds(&dir, &["spaces", "check", "other.db"]);
    assert_eq!(checked.status.code(), Some(2), "{}", text(&checked));

    // The pictures come as any do. None of them waits for a record any more.
    std::fs::write(dir.file("one.png"), b"one").unwrap();
    std::fs::write(dir.file("two"), b"two").unwrap();
    for name in [Cid::of_raw(b"one"), Cid::of_raw(b"two")] {
        assert!(said.contains(&name.to_string()), "{said}");
    }
    let said = fine(&dir, &["blobs", "other.db", ALICE, "one.png", "two"]);
    assert!(!said.contains("for an hour"), "{said}");
    let said = fine(&dir, &["spaces", "check", "other.db"]);
    assert!(said.contains("everything is whole"), "{said}");

    // What is there is not written over by mistake, and is when it is meant.
    let before = on_disk(&conn_there, ALICE, &far).unwrap();
    let again = ["spaces", "import", "other.db", ALICE, &far, "out.car"];
    let said = refused(&dir, &again);
    assert!(
        said.contains("3 records") && said.contains("--replace"),
        "{said}"
    );
    assert_eq!(on_disk(&conn_there, ALICE, &far).unwrap(), before);
    note(&other, &alice_there, &far, "only-there", now_micros());
    let mut replace = again.to_vec();
    replace.push("--replace");
    let said = fine(&dir, &replace);
    assert!(!said.contains("not here"), "{said}");
    let after = on_disk(&conn_there, ALICE, &far).unwrap();
    assert_eq!(after.records, was.records);
    assert!(after.rev > before.rev);
    // One that was emptied has nothing to lose.
    other
        .space_clear(&alice_there, space(&far), &|_| true, now_micros())
        .unwrap();
    fine(&dir, &again);
    assert_eq!(
        on_disk(&conn_there, ALICE, &far).unwrap().records,
        was.records
    );
}

/// A file that is not the repo it is said to be, is cut short, or is of a
/// space that has to be made first, changes nothing.
#[test]
fn a_file_that_is_not_the_repo_is_not_taken_in() {
    let (dir, store, ..) = two("spaces-import-bad");
    let far = uri(FAR, "forum");
    let records = |n: usize| -> BTreeMap<String, Vec<u8>> {
        (0..n)
            .map(|i| {
                let bytes = record("com.example.note", &i.to_string(), &[]);
                (format!("com.example.note/n{i:04}"), bytes)
            })
            .collect()
    };
    let good = archive(ALICE, &far, START, &records(600));
    let mut bent = good.clone();
    let at = bent.len() - 60;
    bent[at] ^= 1;
    space_support::make_tables(&store, &store.account(BOB).unwrap().unwrap());
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let before = everything(&conn, false);
    let own = uri(ALICE, "own");
    let ahead = now_micros() + 3_600_000_000;
    for (name, at, bytes) in [
        (
            "another account's",
            &far,
            archive(BOB, &far, START, &records(3)),
        ),
        (
            "another space's",
            &far,
            archive(ALICE, &uri(FAR, "x"), START, &records(3)),
        ),
        ("cut short", &far, good[..good.len() - 20].to_vec()),
        ("cut short at its start", &far, good[..10].to_vec()),
        ("empty", &far, Vec::new()),
        ("changed", &far, bent),
        (
            "from the future",
            &far,
            archive(ALICE, &far, ahead, &records(3)),
        ),
        (
            "a space of its own that is not here",
            &own,
            archive(ALICE, &own, START, &records(3)),
        ),
    ] {
        std::fs::write(dir.file("in.car"), bytes).unwrap();
        let said = refused(&dir, &["spaces", "import", "s.db", ALICE, at, "in.car"]);
        assert_eq!(said.contains("make it first"), at == &own, "{name}: {said}");
        let now = everything(&conn, false);
        assert_eq!(now, before, "{name}");
    }
    std::fs::write(dir.file("in.car"), &good).unwrap();
    for args in [
        &["s.db", ALICE, &far, "nowhere.car"][..],
        &["s.db", "did:plc:nobody", &far, "in.car"],
        &[
            "s.db",
            ALICE,
            "at://did:plc:x/app.bsky.feed.post/1",
            "in.car",
        ],
        &["s.db", ALICE, &far],
        &["new.db", ALICE, &far, "in.car"],
    ] {
        let mut all = vec!["spaces", "import"];
        all.extend(args);
        refused(&dir, &all);
    }
    assert!(!dir.file("new.db").exists());
    store.set_power(PowerState::Asleep, None, START).unwrap();
    let said = refused(&dir, &["spaces", "import", "s.db", ALICE, &far, "in.car"]);
    assert!(said.contains("closed"), "{said}");
    store.set_power(PowerState::Awake, None, START).unwrap();
    fine(&dir, &["spaces", "import", "s.db", ALICE, &far, "in.car"]);
}

/// An export that fails leaves the file that was there, and no half of another.
#[test]
fn a_failed_export_leaves_what_was_there() {
    let (dir, store, alice, _) = two("spaces-export-fails");
    let far = uri(FAR, "forum");
    note(&store, &alice, &far, "a", START);
    std::fs::write(dir.file("out.car"), b"what was there").unwrap();
    let names = || -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&dir.0)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with("s.db"))
            .collect();
        names.sort();
        names
    };
    // More than there is room for: a file may be no larger than some hundred
    // KiB.
    for i in 0..60 {
        let bytes = record("com.example.note", &"long ".repeat(1_500), &[]);
        let at = format!("com.example.note/n{i}");
        store
            .space_write(&alice, space(&far), &[put(&at, &bytes)], START + 1 + i)
            .unwrap()
            .unwrap();
    }
    fine(&dir, &["wind-down", "s.db"]);
    let program = spaces_command::program();
    let full = std::process::Command::new("sh")
        .current_dir(&dir.0)
        .args(["-c", "trap '' XFSZ; ulimit -f 400; exec \"$0\" \"$@\""])
        .arg(program.get_program())
        .args(program.get_args())
        .args(["spaces", "export", "s.db", ALICE, &far, "out.car"])
        .output()
        .unwrap();
    assert_eq!(full.status.code(), Some(1), "{}", text(&full));
    assert!(text(&full).contains("out.car: "), "{}", text(&full));
    assert_eq!(names(), ["out.car"]);
    for (did, at) in [
        (ALICE, uri(FAR, "another").as_str()),
        (BOB, &far),
        ("did:plc:nobody", &far),
        (ALICE, "general"),
    ] {
        refused(&dir, &["spaces", "export", "s.db", did, at, "out.car"]);
    }
    refused(
        &dir,
        &["spaces", "export", "s.db", ALICE, &far, "no/such/out.car"],
    );
    assert_eq!(names(), ["out.car"]);
    assert_eq!(
        std::fs::read(dir.file("out.car")).unwrap(),
        b"what was there"
    );
}

/// A script tells by the number the check ends with whether all is well (0),
/// whether something is damaged (1), or whether only pictures are missing (2),
/// and a person by the words.
#[test]
fn the_check_tells_damage_from_what_is_only_missing() {
    let (dir, store, alice, bob) = two("spaces-check");
    let check = || {
        let done = solarpds(&dir, &["spaces", "check", "s.db"]);
        (done.status.code().unwrap(), text(&done))
    };
    // Nothing of spaces at all.
    let (code, said) = check();
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("0 repos") && said.contains("everything is whole"),
        "{said}"
    );

    let (far, own) = (uri(FAR, "forum"), uri(ALICE, "club"));
    store
        .space_create(&alice, space(&own), &policy(ANYONE), START)
        .unwrap();
    show(
        &store,
        &alice,
        &far,
        "com.example.note/a",
        &[b"one", b"two"],
    );
    note(&store, &bob, &own, "a", START);
    let (code, said) = check();
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("2 repos in spaces, with 2 records that name 2 blobs"),
        "{said}"
    );
    // It is where somebody who has put a copy back looks first.
    assert!(said.contains("solarpds spaces renew"), "{said}");

    let conn = Connection::open(dir.file("s.db")).unwrap();
    let one = Cid::of_raw(b"one");
    lose(&conn, &alice, &one);
    let (code, said) = check();
    assert_eq!(code, 2, "{said}");
    assert!(said.contains(&format!("{ALICE} in {far}\n")), "{said}");
    assert!(
        said.contains(&format!("missing: The blob {one} is not here.")),
        "{said}"
    );
    assert!(
        said.contains("nothing is damaged, and 1 blob is not here"),
        "{said}"
    );
    assert!(!said.contains("everything is whole"), "{said}");

    // The space's own list of writers is held against the repos too.
    conn.execute("UPDATE space_writer SET data = zeroblob(32)", [])
        .unwrap();
    let (code, said) = check();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains(&format!("{BOB} in {own}\n  damaged: ")),
        "{said}"
    );
    assert!(said.contains("list of writers"), "{said}");
    assert!(
        said.contains("missing: ") && said.contains("1 thing is damaged"),
        "{said}"
    );
    assert!(said.contains("solarpds spaces export"), "{said}");

    // As many as there are records are not all said.
    for i in 0..200 {
        note(&store, &bob, &far, &format!("n{i}"), START + 1_000 * i);
    }
    conn.execute_batch(
        "UPDATE space_writer SET data = (SELECT data FROM space_repo r WHERE r.space = space);
         UPDATE space_record SET bytes = x'a0' WHERE path LIKE 'com.example.note/n%';",
    )
    .unwrap();
    let (code, said) = check();
    assert_eq!(code, 1, "{said}");
    let lines = said.matches("  damaged: ").count();
    assert!((20..=22).contains(&lines), "{lines}: {said}");
    assert!(said.contains(" more\n"), "{said}");

    // A damaged file can say anything, and does not say it to the terminal.
    conn.execute(
        "UPDATE space_record SET path = 'com.example.note/' || char(27) || '[2Jx' || char(10)
         WHERE path = 'com.example.note/n7'",
        [],
    )
    .unwrap();
    assert!(!check().1.contains('\u{1b}'));
    drop(conn);
    refused(&dir, &["spaces", "check", "nowhere.db"]);
    assert!(!dir.file("nowhere.db").exists());
}

/// What can be seen of revisions from outside, for the repos in a space and the
/// spaces hosted here.
fn revisions(dir: &TempDir) -> (Vec<i64>, Vec<i64>) {
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let all = |sql: &str| {
        conn.prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    (
        all("SELECT rev FROM space_repo ORDER BY id"),
        all("SELECT rev FROM space WHERE host IS NOT NULL ORDER BY id"),
    )
}

/// New revisions are given only once somebody has said that the time is right:
/// with a clock that is ahead they would shut everybody out until it came.
#[test]
fn renewal_waits_for_somebody_to_look_at_the_clock() {
    let (dir, store, alice, bob) = two("spaces-renew");
    let renew = ["spaces", "renew", "s.db"];
    let trusted = ["spaces", "renew", "s.db", "--trust-clock"];
    for args in [&renew[..], &trusted] {
        assert!(fine(&dir, args).contains("nothing to renew"));
    }

    let (far, own) = (uri(FAR, "forum"), uri(ALICE, "club"));
    store
        .space_create(&alice, space(&own), &policy(ANYONE), START)
        .unwrap();
    note(&store, &alice, &far, "a", START);
    note(&store, &bob, &own, "a", START + 1);
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let before = everything(&conn, true);
    let said = refused(&dir, &renew);
    let year = &solarpds_repo::datetime(now_micros())[..13];
    assert!(said.contains(year), "the clock is not in it: {said}");
    assert!(
        said.contains("Nothing was changed") && said.contains("--trust-clock"),
        "{said}"
    );
    assert_eq!(everything(&conn, true), before);

    store.set_power(PowerState::Asleep, None, START).unwrap();
    assert!(refused(&dir, &trusted).contains("solarpds wake"));
    store.set_power(PowerState::Awake, None, START).unwrap();
    let was = revisions(&dir);
    let now = i64::try_from(now_micros() << 10).unwrap();
    let said = fine(&dir, &trusted);
    assert!(
        said.contains("2 repos in spaces and 1 space hosted here have"),
        "{said}"
    );
    let is = revisions(&dir);
    assert!(
        is.0.iter().chain(&is.1).all(|rev| *rev >= now),
        "{was:?} {is:?}"
    );
    // The records are what they were, and the host elsewhere is owed word.
    let repo = on_disk(&conn, ALICE, &far).unwrap();
    assert!(repo.records.len() == 1 && repo.ops.is_empty() && repo.told.is_none());
    assert!(fine(&dir, &["spaces", "check", "s.db"]).contains("everything is whole"));
}

/// A clock that is behind what is here already is said to be, and what is ahead
/// of it goes on from where it is.
#[test]
fn renewal_with_a_clock_that_is_behind_says_so() {
    let (dir, store, alice, _) = two("spaces-renew-behind");
    let ahead = now_micros() + 86_400_000_000;
    note(&store, &alice, &uri(FAR, "forum"), "a", ahead);
    note(&store, &alice, &uri(FAR, "other"), "a", START);
    let was = revisions(&dir);
    let said = refused(&dir, &["spaces", "renew", "s.db"]);
    assert!(
        said.contains("earlier than the newest revision here"),
        "{said}"
    );
    assert!(said.contains("Set the time"), "{said}");
    assert_eq!(revisions(&dir), was);
    let said = fine(&dir, &["spaces", "renew", "s.db", "--trust-clock"]);
    assert!(
        said.contains("earlier than the newest revision here"),
        "{said}"
    );
    let is = revisions(&dir);
    assert!(
        is.0.iter().zip(&was.0).all(|(is, was)| is > was),
        "{was:?} {is:?}"
    );
    // Not by more than it takes: the clock has still to pass it.
    assert!(is.0[0] - was.0[0] < 1 << 20, "{was:?} {is:?}");
}

/// The way `docs` has it: the server is wound down, and its files are copied.
/// The copy opens whole, and after it was put back everything passes what was
/// written since the copy was made and read by others.
/// What was written in a space while the clock was ahead has no way back: neither of the
/// two that renew something brings it. So the server says at each start that it is there,
/// and `wake` does not open without its flag.
#[test]
fn a_revision_from_the_future_stays_and_the_server_says_so_when_it_starts() {
    let (dir, store, alice, _) = two("spaces-ahead");
    let minute = 60_000_000;
    let said = |dir: &TempDir| serve(dir, &[]).stop().1;
    // Everybody bears a few minutes.
    note(
        &store,
        &alice,
        &uri(FAR, "near"),
        "a",
        now_micros() + 4 * minute,
    );
    assert_eq!(said(&dir), "");

    let far = now_micros() + 365 * 24 * 60 * minute;
    note(&store, &alice, &uri(FAR, "forum"), "a", far);
    let revision = solarpds_repo::datetime(far);
    let is_told = |said: &str| {
        said.lines().count() == 1
            && said.contains(revision.split('T').next().unwrap())
            && said.contains("`solarpds wake s.db --trust-clock`")
    };
    let first = said(&dir);
    assert!(is_told(&first), "{first}");
    for renew in [
        &["renew", "s.db", ALICE, "--trust-clock"][..],
        &["spaces", "renew", "s.db", "--trust-clock"],
    ] {
        fine(&dir, renew);
        let again = said(&dir);
        assert!(is_told(&again), "{renew:?}: {again}");
    }
    fine(&dir, &["wind-down", "s.db"]);
    assert!(refused(&dir, &["wake", "s.db"]).contains("--trust-clock"));
    fine(&dir, &["wake", "s.db", "--trust-clock"]);
}

#[test]
fn a_copy_of_the_store_comes_through_whole_and_passes_what_was_lost() {
    let (dir, store, alice, bob) = two("spaces-copy");
    let (far, own) = (uri(FAR, "forum"), uri(ALICE, "club"));
    store
        .space_create(&alice, space(&own), &policy(ANYONE), START)
        .unwrap();
    show(&store, &alice, &far, "com.example.note/a", &[b"one"]);
    note(&store, &bob, &own, "a", START + 1);
    let kem = store.kem_key(&alice).unwrap();
    drop(store);
    fine(&dir, &["wind-down", "s.db"]);
    let back = TempDir::new("spaces-copy-back");
    std::fs::copy(dir.file("s.db"), back.file("s.db")).unwrap();
    let within = format!("s.db.blobs/{ALICE}");
    std::fs::create_dir_all(back.file(&within)).unwrap();
    for blob in std::fs::read_dir(dir.file(&within)).unwrap() {
        let blob = blob.unwrap();
        std::fs::copy(blob.path(), back.file(&within).join(blob.file_name())).unwrap();
    }

    // Life goes on where it was copied from, and that is lost.
    fine(&dir, &["wake", "s.db", "--trust-clock"]);
    let store = self::store(&dir);
    note(&store, &alice, &far, "later", now_micros());
    note(&store, &bob, &own, "later", now_micros());
    let lost = revisions(&dir);

    fine(&back, &["wake", "s.db", "--trust-clock"]);
    let said = fine(&back, &["spaces", "check", "s.db"]);
    assert!(
        said.contains("everything is whole") && said.contains("spaces renew"),
        "{said}"
    );
    let behind = revisions(&back);
    assert!(behind.0.iter().zip(&lost.0).all(|(is, was)| is < was));
    fine(&back, &["spaces", "renew", "s.db", "--trust-clock"]);
    let is = revisions(&back);
    let all = is.0.iter().chain(&is.1);
    assert!(
        all.zip(lost.0.iter().chain(&lost.1))
            .all(|(is, was)| is > was)
    );
    let again = self::store(&back);
    let there = again.account(ALICE).unwrap().unwrap();
    assert_eq!(again.kem_key(&there).unwrap(), kem);
    assert!(again.spaces_on(&there).unwrap());
    let head = again.space_head(&there, space(&far)).unwrap().unwrap();
    assert!(
        again
            .space_blob(&head, &Cid::of_raw(b"one"))
            .unwrap()
            .is_some()
    );

    // The file alone is not enough, and the check says what is not there.
    std::fs::remove_dir_all(back.file("s.db.blobs")).unwrap();
    let checked = solarpds(&back, &["spaces", "check", "s.db"]);
    assert_eq!(checked.status.code(), Some(2), "{}", text(&checked));
}

/// All of it works beside a server that runs, and is not in its way. The
/// space is of an account here: a server with something to tell a host
/// elsewhere would look for that host, and no test asks the internet.
#[test]
fn the_commands_work_beside_a_running_server() {
    let (dir, store, alice, bob) = two("spaces-beside-store");
    let club = uri(ALICE, "club");
    store
        .space_create(&alice, space(&club), &policy(ANYONE), START)
        .unwrap();
    show(&store, &bob, &club, "com.example.note/a", &[b"one"]);
    let server = serve(&dir, &[]);
    fine(&dir, &["spaces", "list", "s.db"]);
    fine(&dir, &["spaces", "export", "s.db", BOB, &club, "out.car"]);
    fine(
        &dir,
        &[
            "spaces",
            "import",
            "s.db",
            BOB,
            &club,
            "out.car",
            "--replace",
        ],
    );
    fine(&dir, &["spaces", "check", "s.db"]);
    fine(&dir, &["spaces", "renew", "s.db", "--trust-clock"]);
    assert!(server.get("/xrpc/_health").contains("version"));
    let (_, err) = server.stop();
    assert_eq!(err, "");
}

/// What is not one of the commands says how they are used.
#[test]
fn a_command_that_is_none_says_what_there_is() {
    let dir = TempDir::new("spaces-usage");
    for args in [
        &["spaces"][..],
        &["spaces", "off", "s.db"],
        &["spaces", "on", "s.db"],
        &["spaces", "check"],
        &["spaces", "renew", "s.db", "more"],
        &["spaces", "export", "s.db", ALICE],
    ] {
        let said = refused(&dir, args);
        // Of a command that there is only its own lines, and otherwise all of `spaces`.
        for command in ["on <store> <did>", "check", "renew", "export"] {
            let word = command.split(' ').next();
            let is_asked = args
                .get(1)
                .is_none_or(|given| Some(*given) == word || *given == "off");
            let line = format!("solarpds spaces {command}");
            assert_eq!(said.contains(&line), is_asked, "{args:?}: {said}");
        }
    }
    assert!(!dir.file("s.db").exists());
}
