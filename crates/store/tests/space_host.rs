//! The half of a space that is its authority's, as far as a write by an
//! account here goes: who becomes a writer, and what the space's own revision
//! does. And the keys and tokens spaces need of an account.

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
use solarpds_repo::{Curve, SigningKey};
use solarpds_space::{Kind, Token, delegation_claims};
use solarpds_store::space::{
    MAX_UNLISTED_WRITERS, MAX_WRITERS, Owed, SpaceCommitted, SpaceError, SpaceStep,
};
use solarpds_store::{Account, Error, Store};
use solarpds_syntax::{Did, Tid};
use space_support::{
    ALICE, BOB, FAR, PERSONAL, START, account, host, make_tables, number, put, record, space, uri,
};
use std::path::PathBuf;

const MEMBERS: &str = r#"{"$type":"com.atproto.memberspace.policy"}"#;
const ANYONE: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
const MANAGED: &str =
    r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space"}"#;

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
    make_tables(&store, &alice);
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

/// A row of the set of writers.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    did: String,
    repo_rev: i64,
    data: Vec<u8>,
    space_rev: i64,
    removed: bool,
}

impl World {
    fn write(&self, who: &Account, uri: &str, now: u64) -> SpaceCommitted {
        let bytes = record("com.example.note", &format!("at {now}"), &[]);
        self.store
            .space_write(who, space(uri), &[put("com.example.note/a", &bytes)], now)
            .unwrap()
            .unwrap()
    }

    fn id(&self, uri: &str) -> i64 {
        self.conn
            .query_row("SELECT id FROM space WHERE uri = ?1", [uri], |r| r.get(0))
            .unwrap()
    }

    fn writers(&self, uri: &str) -> Vec<Row> {
        self.conn
            .prepare(
                "SELECT did, repo_rev, data, space_rev, removed IS NOT NULL FROM space_writer
                 WHERE space = ?1 ORDER BY did",
            )
            .unwrap()
            .query_map([self.id(uri)], |r| {
                Ok(Row {
                    did: r.get(0)?,
                    repo_rev: r.get(1)?,
                    data: r.get(2)?,
                    space_rev: r.get(3)?,
                    removed: r.get(4)?,
                })
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn list(&self, uri: &str, did: &str, read: bool, write: bool) {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO space_member (space, did, read, write)
                 VALUES (?1, ?2, ?3, ?4)",
                (self.id(uri), did, read, write),
            )
            .unwrap();
    }

    /// Whether word of the account's repo in the space is owed.
    fn owed(&self, who: &Account, uri: &str) -> bool {
        self.store.space_owed(100).unwrap().iter().any(|owed| {
            matches!(owed, Owed::Repo { space, did, .. } | Owed::Judge { space, did, .. }
                if space == uri && *did == who.did)
        })
    }
}

fn row(who: &Account, done: &SpaceCommitted) -> Row {
    Row {
        did: who.did.clone(),
        repo_rev: number(done.rev),
        data: done.data.to_vec(),
        space_rev: number(done.step.unwrap().rev),
        removed: false,
    }
}

#[test]
fn the_authority_is_a_writer_under_every_policy() {
    let w = world("host-authority");
    for (n, policy) in [PERSONAL, MEMBERS, ANYONE, MANAGED].iter().enumerate() {
        let own = uri(ALICE, &format!("own{n}"));
        host(&w.db, &w.alice, &own, policy);
        let done = w.write(&w.alice, &own, START);
        assert!(done.told && done.first, "{policy}");
        assert_eq!(w.writers(&own), [row(&w.alice, &done)], "{policy}");
        let again = w.write(&w.alice, &own, START + 1);
        assert_eq!(
            again.step.unwrap().prev,
            done.step.map(|step| step.rev),
            "{policy}"
        );
        assert_eq!(w.writers(&own), [row(&w.alice, &again)]);
        assert!(!w.owed(&w.alice, &own));
        let hosted = w.store.hosted_space(space(&own)).unwrap().unwrap();
        assert_eq!(hosted.rev, again.step.map(|step| step.rev));
        assert_eq!(hosted.account.did, ALICE);
        assert!(hosted.policy().is_some());
    }
}

#[test]
fn another_account_here_is_judged_by_the_policy_in_the_same_commit() {
    let w = world("host-other");
    let spaces: Vec<String> = [PERSONAL, MEMBERS, ANYONE, MANAGED]
        .iter()
        .enumerate()
        .map(|(n, policy)| {
            let own = uri(ALICE, &format!("own{n}"));
            host(&w.db, &w.alice, &own, policy);
            own
        })
        .collect();
    let [personal, members, anyone, managed] = &spaces[..] else {
        panic!()
    };

    // For the authority alone: nobody else is a writer, and nobody is owed.
    let done = w.write(&w.bob, personal, START);
    assert_eq!((done.told, done.step), (true, None));
    assert_eq!(w.writers(personal), []);

    // By the list.
    let done = w.write(&w.bob, members, START);
    assert_eq!((done.told, done.step), (true, None));
    w.list(members, BOB, true, false);
    assert_eq!(w.write(&w.bob, members, START + 1).step, None);
    assert_eq!(w.writers(members), []);
    w.list(members, BOB, false, true);
    let done = w.write(&w.bob, members, START + 2);
    assert_eq!(w.writers(members), [row(&w.bob, &done)]);
    let hosted = w.store.hosted_space(space(members)).unwrap().unwrap();
    let member = w.store.space_member(&hosted, Did::new(BOB).unwrap());
    assert!(member.unwrap().unwrap().write);
    let member = w.store.space_member(&hosted, Did::new(FAR).unwrap());
    assert_eq!(member.unwrap(), None);

    // Anybody.
    let done = w.write(&w.bob, anyone, START);
    assert_eq!(w.writers(anyone), [row(&w.bob, &done)]);

    // An app's to say, and it cannot be asked from here: word stays owed.
    let done = w.write(&w.bob, managed, START);
    assert_eq!((done.told, done.step), (false, None));
    assert_eq!(w.writers(managed), []);
    for (uri, owed) in [
        (personal, false),
        (members, false),
        (anyone, false),
        (managed, true),
    ] {
        assert_eq!(w.owed(&w.bob, uri), owed, "{uri}");
    }
}

#[test]
fn a_writer_that_was_taken_out_comes_back_with_its_next_write() {
    let w = world("host-back");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, ANYONE);
    let first = w.write(&w.bob, &own, START);
    w.conn
        .execute(
            "UPDATE space_writer SET removed = ?1 WHERE did = ?2",
            (i64::try_from(START).unwrap(), BOB),
        )
        .unwrap();
    assert!(w.writers(&own)[0].removed);
    let next = w.write(&w.bob, &own, START + 1);
    assert_eq!(w.writers(&own), [row(&w.bob, &next)]);
    assert_eq!(
        next.step,
        Some(SpaceStep {
            rev: next.step.unwrap().rev,
            prev: first.step.map(|step| step.rev)
        })
    );
}

/// Clearing is a commit like any other to the space.
#[test]
fn an_emptied_repo_is_still_a_writers() {
    let w = world("host-cleared");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, ANYONE);
    w.write(&w.bob, &own, START);
    let done = w
        .store
        .space_clear(&w.bob, space(&own), &|_| true, START + 1)
        .unwrap()
        .unwrap();
    assert_eq!(done.data, solarpds_space::SetHash::empty().data());
    assert_eq!(w.writers(&own), [row(&w.bob, &done)]);
}

/// Fills a space's set of writers with made-up ones.
fn fill(w: &World, uri: &str, writers: i64, removed: Option<u64>) {
    w.conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?2)
             INSERT INTO space_writer (space, did, repo_rev, data, space_rev, removed)
             SELECT ?1, 'did:web:n' || i || '.test', 1, zeroblob(32), i, ?3 FROM n",
            (
                w.id(uri),
                writers,
                removed.map(|at| i64::try_from(at).unwrap()),
            ),
        )
        .unwrap();
}

#[test]
fn a_full_set_of_writers_keeps_room_for_members_and_the_authority() {
    let w = world("host-full");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, ANYONE);
    fill(&w, &own, MAX_UNLISTED_WRITERS, None);
    // Nobody is kept from writing, only from being a writer of the space.
    let done = w.write(&w.bob, &own, START);
    assert_eq!((done.told, done.step), (true, None));
    w.list(&own, BOB, true, true);
    assert!(w.write(&w.bob, &own, START + 1).step.is_some());
    assert!(w.write(&w.alice, &own, START + 1).step.is_some());

    // With every place taken, a member has none either, and the authority
    // has.
    let full = uri(ALICE, "full");
    host(&w.db, &w.alice, &full, ANYONE);
    fill(&w, &full, MAX_WRITERS, None);
    w.list(&full, BOB, true, true);
    assert_eq!(w.write(&w.bob, &full, START).step, None);
    assert!(w.write(&w.alice, &full, START).step.is_some());
}

#[test]
fn writers_taken_out_more_than_three_days_ago_make_room() {
    let hours = 60 * 60 * 1_000_000;
    let w = world("host-room");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, ANYONE);
    fill(&w, &own, MAX_WRITERS, Some(START));
    assert_eq!(w.write(&w.bob, &own, START + 72 * hours).step, None);
    assert_eq!(w.writers(&own).len() as i64, MAX_WRITERS);
    assert!(w.write(&w.bob, &own, START + 72 * hours + 1).step.is_some());
    assert_eq!(w.writers(&own).len(), 1);
}

/// The space's own revision goes on whatever the clock does, and
/// `space_newest_micros` is the newest of all.
#[test]
fn a_clock_that_went_back_moves_no_revision_back() {
    let w = world("host-clock");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, PERSONAL);
    let far_ahead = START + 1_000_000_000;
    let first = w.write(&w.alice, &own, far_ahead);
    let second = w.write(&w.alice, &own, START);
    assert!(second.rev > first.rev);
    let (one, two) = (first.step.unwrap(), second.step.unwrap());
    assert!(two.rev > one.rev);
    assert_eq!(two.prev, Some(one.rev));
    let newest: Tid = second.rev.max(two.rev);
    assert_eq!(
        w.store.space_newest_micros().unwrap(),
        Some(newest.timestamp_micros())
    );
    assert!(newest.timestamp_micros() > far_ahead);
}

#[test]
fn a_stored_policy_that_cannot_be_read_is_an_error_and_not_a_guess() {
    let w = world("host-policy");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, r#"{"$type":"com.example.policy"}"#);
    let bytes = record("com.example.note", "n", &[]);
    for who in [&w.alice, &w.bob] {
        let refused = w.store.space_write(
            who,
            space(&own),
            &[put("com.example.note/a", &bytes)],
            START,
        );
        assert!(
            matches!(refused, Err(SpaceError::Store(Error::Corrupt(_)))),
            "{refused:?}"
        );
    }
    assert!(w.store.hosted_space(space(&own)).is_err());
}

#[test]
fn spaces_are_on_when_the_document_kept_here_names_the_key_kept_here() {
    let w = world("host-on");
    assert!(w.store.spaces_on(&w.alice).unwrap());
    let held = w.store.kem_key(&w.alice).unwrap().unwrap();
    let public = SigningKey::from_bytes(Curve::P256, &held).unwrap().public();
    let other = SigningKey::from_bytes(Curve::P256, &[5; 32])
        .unwrap()
        .public();

    let document = |methods: &str| {
        let json = format!(
            r#"{{"@context":["https://www.w3.org/ns/did/v1"],"id":"{ALICE}","verificationMethod":[{methods}]}}"#
        );
        let mut out = Vec::new();
        assert!(
            solarpds_drisl::from_json(json.as_bytes())
                .unwrap()
                .encode(&mut out)
        );
        w.store.set_identity(ALICE, None, &out, START).unwrap();
        w.store.spaces_on(&w.alice).unwrap()
    };
    let method = |id: &str, kind: &str, key: &str| {
        format!(
            r#"{{"id":"{id}","type":"{kind}","controller":"{ALICE}","publicKeyMultibase":"{key}"}}"#
        )
    };
    let multikey = public.to_multikey();
    let raw = without_kind(&multikey);
    let full = format!("{ALICE}#atproto_kem");
    assert!(document(&method(&full, "Multikey", &multikey)));
    assert!(document(&method("#atproto_kem", "Multikey", &multikey)));
    assert!(document(&method(
        &full,
        "EcdsaSecp256r1VerificationKey2019",
        &raw
    )));
    // The same key by another name, another key by this one, or neither.
    assert!(!document(&method(
        &format!("{ALICE}#atproto"),
        "Multikey",
        &multikey
    )));
    assert!(!document(&method(&full, "Multikey", &other.to_multikey())));
    assert!(!document(""));
    // Or the document names it, and the store holds another.
    assert!(document(&method(&full, "Multikey", &multikey)));
    w.store.set_kem_key(&w.alice, &[5; 32]).unwrap();
    assert!(!w.store.spaces_on(&w.alice).unwrap());
    assert!(document(&method(&full, "Multikey", &other.to_multikey())));

    // One account's key is not another's.
    assert_ne!(
        w.store.kem_key(&w.alice).unwrap(),
        w.store.kem_key(&w.bob).unwrap()
    );
    for bad in [[0; 32], [0xff; 32]] {
        assert!(matches!(
            w.store.set_kem_key(&w.alice, &bad),
            Err(Error::BadKey)
        ));
    }
    assert_eq!(w.store.kem_key(&w.alice).unwrap(), Some([5; 32]));
}

/// A key as the older types of a DID document have it: the point alone in
/// base58, without the two bytes that say of which kind it is.
fn without_kind(multikey: &str) -> String {
    const DIGITS: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    /// The digits of a number, the last first, in another base.
    fn rebase(digits: impl Iterator<Item = u32>, from: u32, to: u32) -> Vec<u32> {
        let mut out: Vec<u32> = Vec::new();
        for digit in digits {
            let mut carry = digit;
            for place in &mut out {
                carry += *place * from;
                *place = carry % to;
                carry /= to;
            }
            while carry > 0 {
                out.push(carry % to);
                carry /= to;
            }
        }
        out
    }
    let digits = multikey.strip_prefix('z').unwrap().bytes();
    let digits = digits.map(|c| DIGITS.iter().position(|d| *d == c).unwrap() as u32);
    let bytes = rebase(digits, 58, 256);
    let point = bytes.iter().rev().skip(2).copied();
    let out = rebase(point, 256, 58);
    let out = out.iter().rev().map(|d| char::from(DIGITS[*d as usize]));
    format!("z{}", out.collect::<String>())
}

#[test]
fn a_token_for_a_space_is_signed_with_the_key_the_document_names() {
    let w = world("host-token");
    let own = uri(FAR, "one");
    let did = Did::new(ALICE).unwrap();
    let claims = delegation_claims(did, space(&own), "an id", START / 1_000_000);
    let signed = |kind| {
        w.store
            .space_sign(&w.alice, kind, &claims)
            .unwrap()
            .unwrap()
    };
    let token = signed(Kind::Delegation);
    let read = Token::read(Kind::Delegation, &token).unwrap();
    let key = w.store.account_key(did).unwrap().unwrap();
    assert_eq!(read.signed_by(&key), Ok(()));
    let other = w
        .store
        .account_key(Did::new(BOB).unwrap())
        .unwrap()
        .unwrap();
    assert!(read.signed_by(&other).is_err());
    // One kind is never taken for the other.
    assert!(Token::read(Kind::Credential, &token).is_err());
    assert!(Token::read(Kind::Delegation, &signed(Kind::Credential)).is_err());
    assert_eq!(w.store.account_key(Did::new(FAR).unwrap()).unwrap(), None);
}
