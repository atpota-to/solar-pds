//! Second review, of the mends for store-1 and app-2. Archives that are not as
//! they should be are brought to `importRepo` and `importSpaceMeta` as an app
//! brings them, for an account that is active, for one that is not, and for one
//! whose spaces are not on.
//!
//! A small archive of each kind has every byte of it changed in four ways, is
//! cut at every length, is given twice over and with more behind it, has its
//! parts in every other order, has lengths that are far too large, names that
//! no record can have, and is of another space or another account. After each,
//! nothing at all is different in the store if it was refused, and if it was
//! taken, what is there is what the archive says. Nothing answers with a fault
//! of the server's, and no file is left beside the store.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_drisl::{sha256, varint};
use solarpds_space::star::{self, Item, LIMITS, Reader};
use solarpds_syntax::Tid;
use space_support::mover::{
    self, ALL, META, NOTE, REPO, Records, beside, bytes, earlier, hello, kept, records, staged,
};
use space_support::oauth::{Client, Reply, now, read_reply};
use space_support::{Person, Server, Session, World, by_members, start};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How an account stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    Active,
    Off,
    NotOn,
}

/// Brings an archive, each time from another network: one of them may ask no
/// more than so much in a few minutes.
fn bring(session: &Session<'_>, method: &str, body: &[u8]) -> Reply {
    static FROM: AtomicUsize = AtomicUsize::new(0);
    let once = || {
        let from = FROM.fetch_add(1, Ordering::SeqCst);
        let server = session.server;
        let url = format!("https://{}/xrpc/{method}", server.host);
        let access = Some(session.access.as_str());
        let proof = session.app.proof("POST", &url, access, json!({}));
        let mut stream = TcpStream::connect(server.address).unwrap();
        stream
            .set_read_timeout(Some(space_support::patience()))
            .unwrap();
        write!(
            stream,
            "POST /xrpc/{method} HTTP/1.1\r\nHost: {}\r\nX-Forwarded-For: 10.{}.{}.1\r\n\
             DPoP: {proof}\r\nAuthorization: DPoP {}\r\n\
             Content-Type: application/vnd.dasl.star\r\nContent-Length: {}\r\n\r\n",
            server.host,
            from / 250,
            from % 250,
            session.access,
            body.len()
        )
        .unwrap();
        // A refusal can come before all of it has gone.
        let _ = stream.write_all(body);
        session.app.heed(read_reply(&mut stream, false))
    };
    let reply = once();
    if reply.error().1 == "use_dpop_nonce" {
        return once();
    }
    reply
}

/// All that a store has of spaces, by table, as one hash for each.
fn all_of(server: &Server) -> BTreeMap<String, [u8; 32]> {
    let db = rusqlite::Connection::open(&server.path).unwrap();
    db.busy_timeout(space_support::patience()).unwrap();
    let mut tables = db
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table'
             AND (name GLOB 'space*' OR name GLOB 'blob*')",
        )
        .unwrap();
    let names: Vec<String> = tables
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    names
        .into_iter()
        // A number is taken for the rows of an import, and never given again.
        .filter(|name| name != "space_spare")
        .map(|name| {
            // Whether a host elsewhere has been told is another thread's work.
            let of = match name.as_str() {
                "space_repo" => "space, account, rows, rev, data, ops, floor, source_rev",
                _ => "*",
            };
            let mut stmt = db.prepare(&format!("SELECT {of} FROM {name}")).unwrap();
            let columns = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            let mut all = Vec::new();
            while let Some(row) = rows.next().unwrap() {
                for at in 0..columns {
                    all.extend(format!("{:?}|", row.get_ref(at).unwrap()).into_bytes());
                }
                all.push(b'\n');
            }
            (name, sha256(&all))
        })
        .collect()
}

/// The parts of an archive: its beginning, each pair and its end.
fn parts(archive: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut reader = Reader::in_any_order(LIMITS);
    reader.feed(archive);
    let (mut head, mut pairs) = (Vec::new(), Vec::new());
    while let Some(item) = reader.next().unwrap() {
        match item {
            Item::Meta(meta) => star::head(meta, &mut head),
            Item::Pair { key, value } => {
                let mut pair = Vec::new();
                star::pair(key, value, &mut pair);
                pairs.push(pair);
            }
            Item::End => break,
        }
    }
    (head, pairs)
}

/// An archive of these parts.
fn whole(head: &[u8], pairs: &[Vec<u8>]) -> Vec<u8> {
    let mut all = head.to_vec();
    for pair in pairs {
        all.extend(pair);
    }
    star::end(&mut all);
    all
}

/// Writes a length, or ten bytes of one that goes on for ever.
fn long(length: u64, to: &mut Vec<u8>) {
    if !varint::write(length, to) {
        to.extend([0xff; 10]);
    }
}

/// The archive in every bad form that can be made without knowing what it is
/// of. Each has a name.
fn mangled(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for at in 0..archive.len() {
        for by in [0x01, 0x20, 0x80, 0xff] {
            let mut bad = archive.to_vec();
            bad[at] ^= by;
            all.push((format!("byte {at} with {by:#x}"), bad));
        }
        all.push((format!("cut at {at}"), archive[..at].to_vec()));
    }
    let mut twice = archive.to_vec();
    twice.extend(archive);
    all.push(("twice".into(), twice));
    for more in [0u8, 1, 0x2a] {
        let mut longer = archive.to_vec();
        longer.push(more);
        all.push((format!("with {more} behind it"), longer));
    }
    let (head, pairs) = parts(archive);
    for at in 0..pairs.len() {
        let mut fewer = pairs.clone();
        fewer.remove(at);
        all.push((format!("without part {at}"), whole(&head, &fewer)));
        let mut again = pairs.clone();
        again.insert(at, pairs[at].clone());
        all.push((format!("part {at} twice"), whole(&head, &again)));
        for other in 0..pairs.len() {
            if at != other {
                let mut moved = pairs.clone();
                moved.swap(at, other);
                all.push((
                    format!("{at} and {other} changed about"),
                    whole(&head, &moved),
                ));
            }
        }
    }
    // Lengths that are not so, up to the most there can be.
    for length in [
        0,
        1 << 12,
        (1 << 12) + 1,
        1 << 20,
        (1 << 20) + 1,
        1 << 31,
        1 << 32,
        1 << 62,
        // Longer than a length can be written: see `long`.
        u64::MAX,
    ] {
        let mut meta = vec![0x2a, 0x6c, 1, 0];
        long(length, &mut meta);
        meta.extend(&archive[4..]);
        all.push((format!("metadata of {length}"), meta));
        let mut key = head.clone();
        key.push(1);
        long(length, &mut key);
        key.extend(b"com.example.note/a");
        all.push((format!("a key of {length}"), key));
        let mut value = head.clone();
        value.push(1);
        varint::write(18, &mut value);
        value.extend(b"com.example.note/a");
        long(length, &mut value);
        value.extend([0xa0; 64]);
        all.push((format!("a value of {length}"), value));
    }
    // Names that nothing can have, before and after what is there.
    let long = "x".repeat(4096);
    let map = |length: u64| {
        let mut bytes = vec![0xbb];
        bytes.extend(length.to_be_bytes());
        bytes
    };
    let deep = [vec![0x81; 200_000], vec![0xa0]].concat();
    for (name, value) in [
        ("", bytes(&json!({}))),
        ("com.example.note", bytes(&json!({}))),
        ("com.example.note/", bytes(&json!({}))),
        ("com.example.note/a/b", bytes(&json!({}))),
        ("com.example.note/..", bytes(&json!({}))),
        ("com.example.note/\u{0}", bytes(&json!({}))),
        ("../../etc/passwd", bytes(&json!({}))),
        (long.as_str(), bytes(&json!({}))),
        (
            "com.atproto.space.policy/self",
            bytes(&json!({"$type": "com.atproto.space.policy"})),
        ),
        ("com.example.note/a", map(u64::MAX)),
        ("com.example.note/a", map(1 << 40)),
        ("com.example.note/a", deep.clone()),
        (
            "com.example.note/a",
            vec![0xa1, 0x61, 0x61, 0xfb, 0x7f, 0xf8, 0, 0, 0, 0, 0, 0],
        ),
        (
            "member/did:plc:x",
            bytes(&json!({"read": true, "write": true})),
        ),
        ("writer/did:plc:x", bytes(&json!({}))),
        ("policy", bytes(&json!({"$type": "x"}))),
    ] {
        for first in [true, false] {
            let mut pair = Vec::new();
            star::pair(name.as_bytes(), &value, &mut pair);
            let mut more = pairs.clone();
            more.insert(if first { 0 } else { pairs.len() }, pair);
            let name: String = name.chars().take(40).collect();
            all.push((format!("{name:?} first {first}"), whole(&head, &more)));
        }
    }
    let mut nested = vec![0x2a, 0x6c, 1, 0];
    varint::write(60_000, &mut nested);
    nested.extend(vec![0x81; 60_000]);
    nested.push(0);
    all.push(("metadata that is nested".into(), nested));
    all
}

/// The records an archive has.
fn in_archive(archive: &[u8]) -> Records {
    let mut reader = Reader::new(LIMITS);
    reader.feed(archive);
    let mut all = Records::new();
    while let Some(item) = reader.next().unwrap() {
        if let Item::Pair { key, value } = item {
            all.insert(String::from_utf8(key.to_vec()).unwrap(), value.to_vec());
        }
    }
    all
}

/// A server with Ann on it, who has a space with a note in it, and stands so.
fn with_ann(name: &str, stands: Stands) -> (Server, Person) {
    let world = World::new();
    let ann = Person::new(name, "home.test");
    let server = start(&world, "home.test", &[&ann]);
    let member = Person::new("bob", "far.test");
    let space = ann.space("main");
    server.keep_space(
        &ann,
        &space,
        &by_members(false, false),
        &[(&member, true, true)],
    );
    let note = json!({"$type": NOTE, "text": "from before"});
    server.write(&ann, &space, &format!("{NOTE}/before"), &note);
    match stands {
        Stands::Active => {}
        Stands::Off => server.deactivate(&ann),
        Stands::NotOn => {
            let store = server.store();
            let mut document = ann.document();
            document["verificationMethod"].as_array_mut().unwrap().pop();
            let document = bytes(&document);
            let when = now() * 1_000_000;
            store
                .set_identity(&ann.did, Some(&ann.handle), &document, when)
                .unwrap();
            assert!(!store.spaces_on(&server.account(&ann)).unwrap());
        }
    }
    (server, ann)
}

/// Every refusal there was, by its status and its name, and how many were
/// taken.
#[derive(Debug, Default)]
struct Tally {
    refused: BTreeMap<(u16, String), usize>,
    taken: usize,
}

/// Brings each and looks at what is there after.
fn go(
    (server, ann): (&Server, &Person),
    method: &str,
    all: &[(String, Vec<u8>)],
    took: &dyn Fn(&str, &[u8]),
) -> Tally {
    let files = beside(server);
    let mut tally = Tally::default();
    let mut before = all_of(server);
    // One app may ask no more than so much either.
    let apps: Vec<Client> = all.chunks(500).map(|_| Client::public(1)).collect();
    let mut session = None;
    for (at, (what, bad)) in all.iter().enumerate() {
        if at % 500 == 0 {
            let new = server.sign_in(ann, &apps[at / 500], ALL);
            hello(&new);
            session = Some(new);
        }
        let answer = bring(session.as_ref().unwrap(), method, bad);
        let after = all_of(server);
        if answer.status == 200 {
            tally.taken += 1;
            took(what, bad);
        } else {
            let changed: Vec<&String> = after
                .iter()
                .filter(|(table, hash)| before.get(*table) != Some(hash))
                .map(|(table, _)| table)
                .collect();
            assert!(
                changed.is_empty(),
                "{what}: {} but changed {changed:?}",
                answer.text()
            );
            let (status, name) = answer.error();
            assert!(
                (400..404).contains(&status),
                "{what}: {status} {}",
                answer.text()
            );
            *tally.refused.entry((status, name)).or_default() += 1;
        }
        before = after;
        assert_eq!(staged(server), 0, "{what}: rows of nobody's");
    }
    let mut stray = Vec::new();
    let checked = server
        .store()
        .space_check(&mut |at, fault| stray.push(format!("{at:?} {fault}")))
        .unwrap();
    assert!(checked.repos > 0);
    assert_eq!(stray, Vec::<String>::new());
    assert_eq!(beside(server), files);
    tally
}

fn repos(name: &str, stands: Stands) {
    let (server, ann) = with_ann(name, stands);
    let app = Client::public(1);
    let good: Records = [
        (
            "com.example.album/a",
            json!({"$type": "com.example.album", "n": 1}),
        ),
        ("com.example.note/b", json!({"$type": NOTE, "text": "b"})),
        ("com.example.note/c", json!({"$type": NOTE, "text": "c"})),
    ]
    .into_iter()
    .map(|(path, record)| (path.to_owned(), bytes(&record)))
    .collect();
    let space = ann.space("main");
    let archive = mover::archive(&ann.did, &space, earlier(), &good);
    let mut all = mangled(&archive);
    let other = Person::new("somebody", "home.test");
    let ahead = Tid::from_parts((now() + 3600) * 1_000_000, 1).unwrap();
    for (what, did, space, rev) in [
        ("another's", other.did.as_str(), space.clone(), earlier()),
        (
            "of a space not here",
            &ann.did,
            ann.space("none"),
            earlier(),
        ),
        ("ahead", &ann.did, space.clone(), ahead),
    ] {
        all.push((what.into(), mover::archive(did, &space, rev, &good)));
    }
    all.push(("good".into(), archive.clone()));
    let tally = go((&server, &ann), REPO, &all, &|what, bad| {
        if std::env::var_os("SOLARPDS_REVIEW32_TAKEN").is_some() {
            println!("taken: {what}: {}", String::from_utf8_lossy(&bad[..200]));
        }
        // In the space that it names, which may be another by one letter.
        let at = bad
            .windows(9)
            .position(|some| some == b"at:space/")
            .unwrap();
        let named = std::str::from_utf8(&bad[at..at + space.len()]).unwrap();
        let there = records(&server, &ann, named).unwrap();
        assert_eq!(there, in_archive(bad), "{what}");
    });
    println!("{stands:?} {REPO}: {} brought, {tally:?}", all.len());
    // The good one last, unless nothing may be taken.
    let session = server.sign_in(&ann, &app, ALL);
    hello(&session);
    let last = bring(&session, REPO, &archive);
    if stands == Stands::NotOn {
        assert_eq!((last.status, tally.taken), (400, 0), "{}", last.text());
    } else {
        assert_eq!(last.status, 200, "{}", last.text());
        assert_eq!(records(&server, &ann, &space).unwrap(), good);
    }
}

fn metas(name: &str, stands: Stands) {
    let (server, ann) = with_ann(name, stands);
    let app = Client::public(1);
    let space = ann.space("main");
    let (b, c) = (Person::new("b", "x.test"), Person::new("c", "x.test"));
    let mut dids = [b.did.as_str(), c.did.as_str()];
    dids.sort();
    let writers = dids.map(|did| (did, earlier()));
    let archive = kept(&space, &by_members(true, false), &dids, &writers);
    let mut all = mangled(&archive);
    let other = Person::new("somebody", "home.test");
    all.push((
        "another's".into(),
        kept(
            &other.space("main"),
            &by_members(true, false),
            &dids,
            &writers,
        ),
    ));
    all.push(("good".into(), archive.clone()));
    let tally = go((&server, &ann), META, &all, &|what, bad| {
        // As many as the archive has, and each of them one that it names.
        let mut reader = solarpds_space::meta::Reader::new();
        reader.feed(bad);
        let Ok(Some(solarpds_space::meta::Entry::Space(space))) = reader.next() else {
            panic!("{what}: taken, and names no space");
        };
        let space = space.as_str();
        assert!(
            space.starts_with(&format!("at:space/{}/", ann.did)),
            "{what}: {space}"
        );
        let db = rusqlite::Connection::open(&server.path).unwrap();
        let names = |table: &str| -> BTreeSet<String> {
            let mut stmt = db
                .prepare(&format!(
                    "SELECT did FROM {table} WHERE did != ?1
                     AND space = (SELECT id FROM space WHERE uri = ?2)"
                ))
                .unwrap();
            let rows = stmt.query_map([ann.did.as_str(), space], |row| row.get(0));
            rows.unwrap().map(Result::unwrap).collect()
        };
        let text = String::from_utf8_lossy(bad);
        for table in ["space_member", "space_writer"] {
            for did in names(table) {
                assert!(text.contains(did.as_str()), "{what}: {did} in {table}");
            }
        }
        let (_, pairs) = parts(bad);
        let there = names("space_member").len() + names("space_writer").len();
        assert!(there <= pairs.len(), "{what}");
    });
    println!("{stands:?} {META}: {} brought, {tally:?}", all.len());
    let session = server.sign_in(&ann, &app, ALL);
    hello(&session);
    let last = bring(&session, META, &archive);
    if stands == Stands::NotOn {
        assert_eq!((last.status, tally.taken), (400, 0), "{}", last.text());
    } else {
        assert_eq!(last.status, 200, "{}", last.text());
    }
}

#[test]
fn a_bad_archive_of_a_repo_changes_nothing_for_an_active_account() {
    repos("ann1", Stands::Active);
}

#[test]
fn nor_for_one_that_is_switched_off() {
    repos("ann2", Stands::Off);
}

#[test]
fn nor_for_one_whose_spaces_are_not_on() {
    repos("ann3", Stands::NotOn);
}

#[test]
fn a_bad_archive_of_a_space_changes_nothing_for_an_active_account() {
    metas("ann4", Stands::Active);
}

#[test]
fn nor_does_one_for_an_account_that_is_switched_off() {
    metas("ann5", Stands::Off);
}

#[test]
fn nor_does_one_for_an_account_whose_spaces_are_not_on() {
    metas("ann6", Stands::NotOn);
}
