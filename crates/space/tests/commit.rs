//! The three forms of a commit, held to what the reference writes.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Rng, damage, hex, unhex, value, vectors};
use solarpds_drisl::{Value, varint};
use solarpds_space::{Commit, CommitError};
use solarpds_syntax::{Did, SpaceRef, Tid};

/// The commit in `mac.json`, which every case there is about.
fn commit(file: &serde_json::Value) -> Commit<'_> {
    let fields = &file["commit"];
    Commit {
        repo: Did::new(fields["repo"].as_str().unwrap()).unwrap(),
        space: SpaceRef::new(fields["space"].as_str().unwrap()).unwrap(),
        rev: Tid::parse(fields["rev"].as_str().unwrap()).unwrap(),
        data: unhex(fields["data_hex"].as_str().unwrap())
            .try_into()
            .unwrap(),
    }
}

/// The metadata at the front of an archive.
fn meta(archive: &[u8]) -> &[u8] {
    let (len, used) = varint::read(&archive[4..]).unwrap();
    &archive[4 + used..][..usize::try_from(len).unwrap()]
}

#[test]
fn its_header_is_the_one_the_reference_signs() {
    let file = vectors("mac.json");
    let answers = file["responses"].as_array().unwrap();
    let mut held = 0;
    for answer in answers {
        if let Some(header) = answer["headers"]["atproto-space-commit"].as_str() {
            assert_eq!(commit(&file).header(), header, "{}", answer["name"]);
            held += 1;
        }
    }
    assert_eq!(held, 2);
}

#[test]
fn its_json_has_the_five_fields_of_the_lexicon() {
    let file = vectors("mac.json");
    let fields = &file["commit"];
    let want = serde_json::json!({
        "ver": 1,
        "repo": fields["repo"],
        "space": fields["space"],
        "rev": fields["rev"],
        "data": { "$bytes": fields["data"].as_str().unwrap().trim_end_matches('=') },
    });
    assert_eq!(commit(&file).json(), value(&want));
}

#[test]
fn it_goes_into_an_archive_as_the_reference_writes_it_and_comes_out_again() {
    let file = vectors("star.json");
    let case = &file["repos"][0];
    assert_eq!(case["name"], "no records");
    let archive = unhex(case["hex"].as_str().unwrap());
    let read = Commit::from_star_meta(meta(&archive)).unwrap();
    assert_eq!(hex(&read.star_meta()), hex(meta(&archive)));

    let want = &case["value"]["commit"];
    assert_eq!(read.repo.as_str(), want["repo"]);
    assert_eq!(read.space.as_str(), want["space"]);
    assert_eq!(read.rev.to_string(), want["rev"].as_str().unwrap());
    assert_eq!(hex(&read.data), want["data"].as_str().unwrap());
}

#[test]
fn what_is_wrong_with_an_archives_metadata_is_said() {
    let file = vectors("star.json");
    let repos = file["repos"].as_array().unwrap();
    let mut held = 0;
    for (name, want) in [
        ("ver 2", CommitError::Version),
        ("ver as text", CommitError::Version),
        ("no repo", CommitError::Field("repo")),
        ("repo is a handle", CommitError::Field("repo")),
        ("space is a record URI", CommitError::Field("space")),
        ("rev is not a TID", CommitError::Field("rev")),
        ("no data", CommitError::Field("data")),
        ("data as text", CommitError::Field("data")),
        ("another $type", CommitError::Type),
        ("metadata with keys out of order", CommitError::Malformed),
        // The reference takes these two. The first is refused there once the
        // records have been read, since no digest is 31 bytes.
        ("data of 31 bytes", CommitError::Field("data")),
        ("space has a fragment", CommitError::Field("space")),
    ] {
        let case = repos.iter().find(|case| case["name"] == name).unwrap();
        let archive = unhex(case["hex"].as_str().unwrap());
        assert_eq!(Commit::from_star_meta(meta(&archive)), Err(want), "{name}");
        held += 1;
    }
    assert_eq!(held, 12);
    // A field that is not known is let through.
    let more = repos
        .iter()
        .find(|case| case["name"] == "a field more in the metadata")
        .unwrap();
    let archive = unhex(more["hex"].as_str().unwrap());
    assert!(Commit::from_star_meta(meta(&archive)).is_ok());
}

#[test]
fn damaged_metadata_is_refused_or_is_a_commit() {
    let file = vectors("mac.json");
    let whole = commit(&file).star_meta();
    let mut rng = Rng::new(4);
    for _ in 0..40_000 {
        let bytes = damage(&mut rng, &whole, b"\xa6\xa5\x58\x78\x60\x00\x01\xffrs");
        if let Ok(read) = Commit::from_star_meta(&bytes) {
            // All it says is in what it was read from.
            let Ok(Value::Map(fields)) = Value::decode(&bytes) else {
                panic!("{} is not a map", hex(&bytes));
            };
            assert_eq!(fields.get("data"), Some(&Value::Bytes(read.data.to_vec())));
            assert_eq!(
                fields.get("space"),
                Some(&Value::Text(read.space.to_string()))
            );
        }
    }
    for at in 0..whole.len() {
        assert_eq!(
            Commit::from_star_meta(&whole[..at]),
            Err(CommitError::Malformed),
            "cut at {at}"
        );
    }
}
