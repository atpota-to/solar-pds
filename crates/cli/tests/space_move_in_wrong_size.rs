//! `move-in` of an account with a record in a space that is wrong about its
//! picture. An app that may write in one space can leave such a record, by an
//! archive that comes before the files, and nobody checks it. It is not to keep
//! the whole account from moving.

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
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_space::{Commit, SetHash, star};
use solarpds_syntax::{Did, Tid};

const PICTURE: &[u8] = b"\x89PNG of the garden";

/// An archive of a repo with one record, which gives [`PICTURE`] this size.
fn archive(did: &str, uri: &str, size: usize) -> Vec<u8> {
    let record: Value = json!({"$type": NOTE, "text": "the garden", "picture": {
        "$type": "blob", "ref": {"$link": Cid::of_raw(PICTURE).to_string()},
        "mimeType": "image/png", "size": size,
    }});
    let record = solarpds_drisl::from_json(record.to_string().as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(record.encode(&mut bytes));
    let path = format!("{NOTE}/one");
    let mut hash = SetHash::empty();
    hash.add(&path, &Cid::of_drisl(&bytes)).unwrap();
    let commit = Commit {
        repo: Did::new(did).unwrap(),
        space: space(uri),
        rev: Tid::from_parts(now() - 60_000_000, 7).unwrap(),
        data: hash.data(),
    };
    let mut out = Vec::new();
    star::head(&commit.star_meta(), &mut out);
    star::pair(path.as_bytes(), &bytes, &mut out);
    star::end(&mut out);
    out
}

#[test]
fn a_record_that_gives_a_picture_a_wrong_size_does_not_stop_a_move() {
    let scene = Scene::coming("wrong-size");
    let own = scene.own();
    let mut there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    let who = there.account(&scene.did).unwrap().unwrap();
    there
        .upload_blob(&who, &mut &PICTURE[..], "image/png", now())
        .unwrap();
    let wrong = archive(&scene.did, &own, 1);
    there
        .space_import_repo(&who, space(&own), &mut &wrong[..], now())
        .unwrap();
    drop(there);

    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert_eq!(notes(&here, &scene.did, &own), ["one"]);
    let who = here.account(&scene.did).unwrap().unwrap();
    let head = here.space_head(&who, space(&own)).unwrap().unwrap();
    let picture = here.space_blob(&head, &Cid::of_raw(PICTURE)).unwrap();
    let picture = picture.expect("the picture is here");
    assert_eq!(picture.size, PICTURE.len() as u64);
    assert_eq!(std::fs::read(picture.path).unwrap(), PICTURE);
}
