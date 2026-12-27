//! Shared by the tests of spaces: accounts with keys, records, and a look at
//! what is on disk that asks nothing of the code under test.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use rusqlite::Connection;
use solarpds_drisl::{Cid, Value};
use solarpds_repo::{Curve, SigningKey, blob_refs, plc};
use solarpds_space::star;
use solarpds_space::{Commit, SetHash};
use solarpds_store::space::{SpaceWrite, Standing};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, RepoPath, SpaceRef, Tid};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const ALICE: &str = "did:plc:alicealicealicealicealic";
pub const BOB: &str = "did:plc:bobbobbobbobbobbobbobbob";
/// An authority that is no account here.
pub const FAR: &str = "did:plc:farfarfarfarfarfarfarfar";

/// The policy of a space that only its authority reads and writes.
pub const PERSONAL: &str = r#"{"$type":"com.atproto.personalspace.policy"}"#;

/// A time for things to begin at: well after every record's.
pub const START: u64 = 1_790_000_000_000_000;

pub fn space(uri: &str) -> SpaceRef<'_> {
    SpaceRef::new(uri).unwrap()
}

pub fn uri(authority: &str, skey: &str) -> String {
    format!("at:space/{authority}/com.example.room/{skey}")
}

pub fn path(text: &str) -> RepoPath<'_> {
    RepoPath::new(text).unwrap()
}

/// Makes an account whose spaces are on, or are not.
pub fn account(store: &Store, did: &str, on: bool) -> Account {
    let seed = did.as_bytes()[8];
    let signing = SigningKey::from_bytes(Curve::K256, &[seed; 32]).unwrap();
    let kem = [seed ^ 0x55; 32];
    let kem_public = SigningKey::from_bytes(Curve::P256, &kem).unwrap().public();
    let mut state = plc::State::new(
        Vec::new(),
        &signing.public(),
        &format!("{}.test", &did[8..13]),
        "https://pds.test",
    );
    if on {
        state = state.with_method("atproto_kem", &kem_public);
    }
    let mut doc = Vec::new();
    assert!(plc::document(did, &state).encode(&mut doc));
    store
        .keep_published_account(did, &signing, Some(&kem), None, &doc, START - 1_000_000)
        .unwrap();
    store.account(did).unwrap().unwrap()
}

/// A record of a collection, with some text and pictures: each a CID, a MIME
/// type and a size.
pub fn record(collection: &str, text: &str, blobs: &[(Cid, &str, usize)]) -> Vec<u8> {
    let blobs: Vec<String> = blobs
        .iter()
        .map(|(cid, mime, size)| {
            format!(
                r#"{{"$type":"blob","ref":{{"$link":"{cid}"}},"mimeType":"{mime}","size":{size}}}"#
            )
        })
        .collect();
    let json = format!(
        r#"{{"$type":"{collection}","text":"{text}","blobs":[{}]}}"#,
        blobs.join(",")
    );
    let mut out = Vec::new();
    assert!(
        solarpds_drisl::from_json(json.as_bytes())
            .unwrap()
            .encode(&mut out)
    );
    out
}

pub fn put<'a>(at: &'a str, record: &'a [u8]) -> SpaceWrite<'a> {
    SpaceWrite::Put {
        path: path(at),
        record,
    }
}

/// Makes the tables spaces are kept in, by a write to a space elsewhere that
/// no test looks at.
pub fn make_tables(store: &Store, account: &Account) {
    let uri = uri(FAR, "first");
    let bytes = record("com.example.note", "first", &[]);
    store
        .space_write(
            account,
            space(&uri),
            &[put("com.example.note/first", &bytes)],
            START - 1_000,
        )
        .unwrap()
        .unwrap();
}

/// Takes a blob in and writes a record that shows it, one after the other, as
/// a client does.
pub fn show(store: &Store, who: &Account, uri: &str, at: &str, pictures: &[&[u8]]) {
    for picture in pictures {
        store
            .upload_blob(who, &mut &picture[..], "image/png", START)
            .unwrap();
    }
    let shown: Vec<(Cid, &str, usize)> = pictures
        .iter()
        .map(|picture| (Cid::of_raw(picture), "image/png", picture.len()))
        .collect();
    let bytes = record(at.split_once('/').unwrap().0, at, &shown);
    store
        .space_write(who, space(uri), &[put(at, &bytes)], START)
        .unwrap()
        .unwrap();
}

/// Loses a blob that records still name, as if it had never been brought.
/// Nothing in the store does: while the blob is held its row cannot be deleted.
pub fn lose(conn: &Connection, who: &Account, cid: &Cid) {
    let key = (who.id, cid.as_bytes().as_slice());
    let held: (String, Option<i64>) = conn
        .query_row(
            "SELECT mime, size FROM blob_hold WHERE account = ?1 AND cid = ?2 AND module = 'space'",
            key,
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    for sql in [
        "DELETE FROM blob_hold WHERE account = ?1 AND cid = ?2",
        "DELETE FROM blob WHERE account = ?1 AND cid = ?2",
    ] {
        assert_eq!(conn.execute(sql, key).unwrap(), 1);
    }
    conn.execute(
        "INSERT INTO blob_hold (account, cid, module, mime, size) VALUES (?1, ?2, 'space', ?3, ?4)",
        (key.0, key.1, held.0, held.1),
    )
    .unwrap();
}

/// Makes an account here the authority of a space, straight in the tables.
pub fn host(db: &Path, account: &Account, uri: &str, policy: &str) {
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "INSERT INTO space (uri, host, policy) VALUES (?1, ?2, ?3)
         ON CONFLICT (uri) DO UPDATE SET host = excluded.host, policy = excluded.policy",
        (uri, account.id, policy),
    )
    .unwrap();
}

/// An operation: its revision, its place in the commit, the record's path, its
/// CID after and its CID before.
pub type Op = (i64, i64, String, Option<Cid>, Option<Cid>);

/// Everything the tables have of one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDisk {
    pub rows: i64,
    pub rev: i64,
    pub data: Vec<u8>,
    pub floor: Option<i64>,
    pub told: Option<i64>,
    pub records: BTreeMap<String, (Cid, Vec<u8>)>,
    pub ops: Vec<Op>,
    pub links: BTreeSet<(Cid, String)>,
}

fn cid(bytes: &[u8]) -> Cid {
    Cid::from_bytes(bytes).unwrap()
}

/// Reads one repo off the disk, and checks what must hold of any: that the
/// records are what their CIDs say, that the digest is that of a set hash made
/// of them from nothing, that `ops` counts the log, and that the links are
/// what the records name.
pub fn on_disk(conn: &Connection, did: &str, uri: &str) -> Option<OnDisk> {
    use rusqlite::OptionalExtension;
    let (rows, rev, data, floor, told, ops_count): (
        i64,
        i64,
        Vec<u8>,
        Option<i64>,
        Option<i64>,
        i64,
    ) = conn
        .query_row(
            "SELECT r.rows, r.rev, r.data, r.floor, r.told, r.ops
             FROM space_repo r JOIN space s ON s.id = r.space JOIN account a ON a.id = r.account
             WHERE s.uri = ?1 AND a.did = ?2",
            (uri, did),
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()
        .unwrap()?;
    let records: BTreeMap<String, (Cid, Vec<u8>)> = conn
        .prepare("SELECT path, cid, bytes FROM space_record WHERE repo = ?1")
        .unwrap()
        .query_map([rows], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (cid(&r.get::<_, Vec<u8>>(1)?), r.get(2)?),
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut hash = SetHash::empty();
    let mut named = BTreeSet::new();
    for (path, (cid, bytes)) in &records {
        assert_eq!(Cid::of_drisl(bytes), *cid, "{path}");
        hash.add(path, cid).unwrap();
        for found in blob_refs(bytes).unwrap() {
            named.insert((found.cid, path.clone()));
        }
    }
    assert_eq!(data, hash.data(), "the digest of {did} in {uri}");
    let state: Option<Vec<u8>> = conn
        .query_row(
            "SELECT state FROM space_state WHERE repo = ?1",
            [rows],
            |r| r.get(0),
        )
        .optional()
        .unwrap();
    assert_eq!(
        state,
        (!records.is_empty()).then(|| hash.as_bytes().to_vec())
    );
    let ops: Vec<Op> = conn
        .prepare("SELECT rev, idx, path, cid, prev FROM space_op WHERE repo = ?1 ORDER BY rev, idx")
        .unwrap()
        .query_map([rows], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, Option<Vec<u8>>>(3)?.map(|b| cid(&b)),
                r.get::<_, Option<Vec<u8>>>(4)?.map(|b| cid(&b)),
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ops.len() as i64, ops_count, "the count of the log");
    let links: BTreeSet<(Cid, String)> = conn
        .prepare("SELECT cid, path FROM space_record_blob WHERE repo = ?1")
        .unwrap()
        .query_map([rows], |r| Ok((cid(&r.get::<_, Vec<u8>>(0)?), r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(links, named, "the blobs {did} names in {uri}");
    Some(OnDisk {
        rows,
        rev,
        data,
        floor,
        told,
        records,
        ops,
        links,
    })
}

/// Checks what must hold of the tables as a whole: a hold for each blob that
/// some record in a space names, and no other; and no row under a number that
/// is neither a repo's nor waiting to be cleared.
pub fn check_whole(conn: &Connection) {
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        count(
            "SELECT count(*) FROM (SELECT rows, account FROM space_repo
                                   UNION ALL SELECT rows, account FROM space_spare) n
             JOIN space_record_blob b ON b.repo = n.rows
             WHERE NOT EXISTS (SELECT 1 FROM blob_hold h WHERE h.account = n.account
                               AND h.cid = b.cid AND h.module = 'space')"
        ),
        0,
        "a blob that is named and not held"
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM blob_hold h WHERE NOT EXISTS (
               SELECT 1 FROM (SELECT rows, account FROM space_repo
                              UNION ALL SELECT rows, account FROM space_spare) n
               JOIN space_record_blob b ON b.repo = n.rows
               WHERE n.account = h.account AND b.cid = h.cid)"
        ),
        0,
        "a blob that is held and not named"
    );
    for table in [
        "space_record",
        "space_op",
        "space_record_blob",
        "space_state",
    ] {
        assert_eq!(
            count(&format!(
                "SELECT count(*) FROM {table} WHERE repo NOT IN (
                   SELECT rows FROM space_repo UNION SELECT rows FROM space_spare)"
            )),
            0,
            "rows of {table} that are nobody's"
        );
    }
    let sound: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sound, "ok");
}

/// An archive of these records, at this time, as anybody's server would write
/// it.
pub fn archive(did: &str, uri: &str, micros: u64, records: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut hash = SetHash::empty();
    for (at, bytes) in records {
        hash.add(at, &Cid::of_drisl(bytes)).unwrap();
    }
    let commit = Commit {
        repo: Did::new(did).unwrap(),
        space: space(uri),
        rev: Tid::from_parts(micros, 7).unwrap(),
        data: hash.data(),
    };
    let mut out = Vec::new();
    star::head(&commit.star_meta(), &mut out);
    for (at, bytes) in records {
        star::pair(at.as_bytes(), bytes, &mut out);
    }
    star::end(&mut out);
    out
}

/// Everything there is in the file, to see that nothing has changed. The
/// numbers that are never given twice are left out unless asked for.
pub fn everything(conn: &Connection, numbers: bool) -> Vec<String> {
    let mut out = Vec::new();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for table in tables {
        if table == "sqlite_sequence" && !numbers {
            continue;
        }
        let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<String> = (0..columns)
                .map(|i| format!("{:?}", row.get_ref(i).unwrap()))
                .collect();
            out.push(format!("{table}: {}", values.join(" ")));
        }
    }
    out
}

/// A revision as it is kept.
pub fn number(rev: Tid) -> i64 {
    i64::try_from(rev.as_u64()).unwrap()
}

pub fn is_live(standing: &Standing) -> bool {
    matches!(standing, Standing::Live(_))
}

/// An archive of a space's own half as the reference gives it: without the field that
/// says who was taken out of the writers.
pub fn without_taken_out(archive: &[u8]) -> Vec<u8> {
    use solarpds_space::star::{Item, LIMITS, Reader, end, head, pair};
    let mut reader = Reader::in_any_order(LIMITS);
    reader.feed(archive);
    let mut out = Vec::new();
    while let Some(item) = reader.next().unwrap() {
        match item {
            Item::Meta(meta) => {
                let meta = Value::decode(meta).unwrap();
                let mut kept = solarpds_drisl::Map::new();
                for field in ["ver", "$type", "space"] {
                    kept.insert(field.into(), meta.get(field).unwrap().clone());
                }
                let mut bytes = Vec::new();
                assert!(Value::Map(kept).encode(&mut bytes));
                head(&bytes, &mut out);
            }
            Item::Pair { key, value } => pair(key, value, &mut out),
            Item::End => end(&mut out),
        }
    }
    out
}
