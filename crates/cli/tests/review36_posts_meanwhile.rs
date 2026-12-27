//! What a review of the ways by which public posts are asked about in a move found, or
//! tried and did not, of what goes on beside it: somebody else with an account in the
//! same store writes, which once stopped a move that had come to the last step, and all
//! that was there is deleted there.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod mover;
mod review31_moving;

use mover::*;
use review31_moving::Scene;
use rusqlite::Connection;
use solarpds_store::{RecordWrite, Store};
use std::time::Duration;

const POSTS: &str = "app.bsky.feed.post";

/// A commit of somebody else is under way for 300 ms, at a moment of the move.
#[test]
fn a_write_of_somebody_else_does_not_stop_a_move() {
    let scene = Scene::going("review36-busy");
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    let db = scene.dir.file("here.db");
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.sync.getLatestCommit").then(|| {
            let conn = Connection::open(&db).unwrap();
            conn.busy_timeout(Duration::from_secs(5)).unwrap();
            conn.execute_batch("BEGIN IMMEDIATE; UPDATE account SET rev = rev WHERE id = 99")
                .unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                conn.execute_batch("COMMIT").unwrap();
            });
            other.answer(req)
        })
    });
    let ran = scene.leave(&[]);
    assert!(ran.ok, "{}", ran.said);
}

fn keys(store: &Store, did: &str) -> Vec<String> {
    let who = store.account(did).unwrap().unwrap();
    let mut all = Vec::new();
    let mut one = |rkey: &str, _: &_, _: &[u8]| {
        all.push(rkey.to_owned());
        true
    };
    store
        .list_records(&who, POSTS, None, false, usize::MAX, &mut one)
        .unwrap();
    all
}

/// The account went and came home, and some of its two posts were deleted there since:
/// whether it can go again without a word, what is said, and what is there then.
fn gone_there(name: &str, deleted: &[&str]) -> (bool, String, Vec<String>) {
    let scene = Scene::going(name);
    for rkey in ["a", "b"] {
        let record = common::record_bytes(&format!("post {rkey}"));
        let one = RecordWrite::Create {
            collection: POSTS,
            rkey,
            record: &record,
        };
        scene.here().write(&scene.did, &[one], now()).unwrap();
    }
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    let there = scene.other.store();
    while_active(&there, &scene.did, || {
        for rkey in deleted {
            let one = RecordWrite::Delete {
                collection: POSTS,
                rkey,
            };
            there.write(&scene.did, &[one], now()).unwrap();
        }
    });
    let ran = scene.leave(&[]);
    (ran.ok, ran.said, keys(&scene.other.store(), &scene.did))
}

/// A repo that is empty may be one that was made anew, so nothing is asked, but it is
/// said that what is here is not there.
#[test]
fn what_was_deleted_there_does_not_come_back_unsaid() {
    let (ok, said, _) = gone_there("review36-one-gone", &["a"]);
    assert!(!ok && said.contains("were deleted at"), "{said}");
    let (ok, said, has) = gone_there("review36-all-gone", &["a", "b"]);
    assert!(ok, "{said}");
    assert_eq!(has, ["a", "b"]);
    assert!(said.contains("2 of ") && said.contains("deleted"), "{said}");
}
