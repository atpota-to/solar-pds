//! Second review: `since` exports against a brute-force answer, with ties,
//! revisions at the edges, and every piece size. (Scratch check.)

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir};
use solarpds_drisl::Cid;
use solarpds_repo::CarReader;
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use std::collections::BTreeMap;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

fn in_pieces(store: &Store, since: Option<Tid>, target: usize) -> Vec<u8> {
    let account = store.account(DID).unwrap().unwrap();
    let mut export = store.export_start(&account, since);
    let mut out = Vec::new();
    let mut n = 0;
    while store.export_next(&mut export, &mut out, target).unwrap() {
        n += 1;
        assert!(n < 1_000_000);
    }
    out
}

#[test]
fn since_matches_brute_force() {
    let dir = TempDir::new("review2-since");
    let path = dir.file("a.db");
    let repo = Repo::build(DID, 400, 5);
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let head = repo.commit.rev.as_u64() as i64;
    // Revisions: 0, 1, a few just under the head, and the head itself, with
    // many blocks sharing each.
    let revs: Vec<i64> = vec![0, 1, 2, head - 3, head - 2, head - 1, head];
    let mut rng = Rng::new(9);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let mut stamped: BTreeMap<Vec<u8>, Vec<i64>> = BTreeMap::new();
    let tx = conn.unchecked_transaction().unwrap();
    for table in ["node", "record"] {
        let keys: Vec<(Vec<u8>, String)> = if table == "node" {
            tx.prepare("SELECT cid, '' FROM node")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        } else {
            tx.prepare("SELECT cid, collection || '/' || rkey FROM record")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        for (cid, path) in keys {
            let rev = revs[rng.below(revs.len() as u64) as usize];
            if table == "node" {
                tx.execute("UPDATE node SET rev = ?1 WHERE cid = ?2", (rev, &cid))
                    .unwrap();
            } else {
                let (c, k) = path.split_once('/').unwrap();
                tx.execute(
                    "UPDATE record SET rev = ?1 WHERE collection = ?2 AND rkey = ?3",
                    (rev, c, k),
                )
                .unwrap();
            }
            stamped.entry(cid).or_default().push(rev);
        }
    }
    tx.commit().unwrap();
    let tid = |v: i64| Tid::from_parts((v as u64) >> 10, (v as u64 & 0x3ff) as u16).unwrap();
    let mut asked: Vec<Tid> = revs.iter().map(|&r| tid(r)).collect();
    asked.push(tid(head + 1));
    asked.push(Tid::parse("bzzzzzzzzzzzz").unwrap());
    asked.push(Tid::parse("bzzzzzzzzzz22").unwrap());
    asked.push(Tid::parse("jzzzzzzzzzzzz").unwrap());
    asked.push(Tid::parse("2222222222222").unwrap());
    for since in asked {
        let s = i64::try_from(since.as_u64()).unwrap_or(i64::MAX);
        // Each row at a revision after `since` comes once; a CID held by
        // two records at two revisions comes once per row.
        let mut expected: BTreeMap<Cid, usize> = BTreeMap::new();
        for (cid, rows) in &stamped {
            let n = rows.iter().filter(|&&r| r > s).count();
            if n > 0 {
                expected.insert(Cid::from_bytes(cid).unwrap(), n);
            }
        }
        let whole = in_pieces(&store, Some(since), usize::MAX);
        for target in [0, 1, 2, 7, 100, 300, 1000, 4096, 65536] {
            assert_eq!(in_pieces(&store, Some(since), target), whole, "since {since}, {target}");
        }
        let reader = CarReader::new(&whole).unwrap();
        let mut blocks = reader.map(|b| b.unwrap());
        assert_eq!(blocks.next().unwrap().0, repo.commit_cid);
        let mut got: BTreeMap<Cid, usize> = BTreeMap::new();
        for (cid, bytes) in blocks {
            assert!(cid.matches(bytes));
            *got.entry(cid).or_default() += 1;
        }
        assert_eq!(got, expected, "since {since}");
    }
}
