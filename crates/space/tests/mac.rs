//! The MAC that a request asks for and the headers it is answered with, held to
//! what the reference finds, makes and accepts.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Rng, damage, unhex, vectors};
use solarpds_drisl::Cid;
use solarpds_repo::PublicKey;
use solarpds_space::{Commit, KemKey, MacError, MacRequest, Profile, record_header};
use solarpds_syntax::{Did, RepoPath, SpaceRef, Tid};

fn profile(name: &str) -> Profile {
    match name {
        "atproto-space-commit" => Profile::Commit,
        "atproto-space-record" => Profile::Record,
        other => panic!("no such profile: {other}"),
    }
}

/// What the reference says of a request that it refuses, and what that is here.
fn named(message: &str) -> MacError {
    for (theirs, ours) in [
        ("malformed Accept-Signature", MacError::Malformed),
        ("more than one MAC", MacError::Several),
        ("MAC must cover exactly", MacError::Covers),
        ("unsupported MAC parameter", MacError::Parameter),
        ("MAC algorithm must be", MacError::Algorithm),
        ("missing or malformed keyid", MacError::KeyShare),
    ] {
        if message.starts_with(theirs) {
            return ours;
        }
    }
    panic!("no such message: {message}");
}

#[test]
fn every_request_is_read_as_the_reference_reads_it() {
    let file = vectors("mac.json");
    let (mut asked, mut none, mut refused) = (0, 0, 0);
    for case in file["requests"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        // Whether there is a header at all is the caller's to see.
        let Some(header) = case["accept_signature"].as_str() else {
            continue;
        };
        let profile = profile(case["profile"].as_str().unwrap());
        let found = MacRequest::find(header, profile);
        if case["accepted"] != true {
            let why = named(case["message"].as_str().unwrap());
            assert_eq!(found.unwrap_err(), why, "{name}");
            refused += 1;
        } else if case["found"] != true {
            assert!(found.unwrap().is_none(), "{name}");
            none += 1;
        } else if case["usable"] != true {
            // The reference reads these two, and refuses the key later on.
            assert_eq!(found.unwrap_err(), MacError::KeyShare, "{name}");
            refused += 1;
        } else {
            let found = found.unwrap().unwrap();
            let value = &case["value"];
            let answer = found.answer(&[0; 32], String::new());
            let input = format!(
                "{}={}",
                value["label"].as_str().unwrap(),
                value["signatureParams"].as_str().unwrap()
            );
            assert_eq!(answer.signature_input, input, "{name}");
            let share = PublicKey::from_did_key(value["keyShare"].as_str().unwrap()).unwrap();
            assert_eq!(Some(found.key_share), sec1(&share), "{name}");
            asked += 1;
        }
    }
    assert_eq!((asked, none, refused), (11, 6, 28));
}

/// A key's point, with both coordinates.
fn sec1(key: &PublicKey) -> Option<[u8; 65]> {
    match key {
        PublicKey::P256(key) => key.to_encoded_point(false).as_bytes().try_into().ok(),
        PublicKey::K256(_) => None,
    }
}

#[test]
fn every_key_share_is_taken_or_refused_as_the_reference_does_it() {
    let file = vectors("kem.json");
    let key = KemKey::from_bytes(&[0x41; 32]).unwrap();
    let cases = file["key_shares"].as_array().unwrap();
    for case in cases {
        let (name, share) = (case["name"].as_str().unwrap(), &case["keyid"]);
        let header =
            format!("mac=(\"atproto-space-commit\";sf);keyid={share};tag=\"atproto-space-commit\"");
        let found = MacRequest::find(&header, Profile::Commit);
        if case["accepted"] == true {
            let out = key.export(&found.unwrap().unwrap().key_share).unwrap();
            assert_eq!(out.to_vec(), unhex(case["shared_secret"].as_str().unwrap()));
        } else {
            assert_eq!(found.unwrap_err(), MacError::KeyShare, "{name}");
        }
    }
    assert_eq!(cases.len(), 26);
}

#[test]
fn an_answers_headers_are_the_ones_the_reference_makes() {
    let file = vectors("mac.json");
    let bytes =
        |name: &str| -> [u8; 32] { unhex(file[name].as_str().unwrap()).try_into().unwrap() };
    let key = KemKey::from_bytes(&bytes("kem_private")).unwrap();
    let cases = file["responses"].as_array().unwrap();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let headers = &case["headers"];
        let profile = profile(case["profile"].as_str().unwrap());
        let asked = case["accept_signature"].as_str().unwrap();
        let request = MacRequest::find(asked, profile).unwrap().unwrap();
        let mac_key = key.export(&request.key_share).unwrap();
        assert_eq!(mac_key, bytes("shared_secret"), "{name}");
        let covered = match profile {
            Profile::Commit => {
                let commit = &file["commit"];
                let text = |name: &str| commit[name].as_str().unwrap();
                Commit {
                    repo: Did::new(text("repo")).unwrap(),
                    space: SpaceRef::new(text("space")).unwrap(),
                    rev: Tid::parse(text("rev")).unwrap(),
                    data: solarpds_testkit::b64(text("data")).try_into().unwrap(),
                }
                .header()
            }
            Profile::Record => {
                let record = &file["record"];
                let uri = record["uri"].as_str().unwrap();
                let (space, repo, path) = solarpds_syntax::space_record_uri(uri).unwrap();
                let cid = Cid::parse(record["cid"].as_str().unwrap()).unwrap();
                record_header(space, repo, path, &cid)
            }
        };
        let answer = request.answer(&mac_key, covered);
        let (covers, value) = answer.covered;
        assert_eq!(covers.to_ascii_lowercase(), case["profile"], "{name}");
        assert_eq!(value, headers[covers.to_ascii_lowercase()], "{name}");
        assert_eq!(answer.signature_input, headers["signature-input"], "{name}");
        assert_eq!(answer.signature, headers["signature"], "{name}");
    }
    assert_eq!(cases.len(), 3);
}

/// Nothing that comes back in an answer's headers can end a line, whatever was
/// asked, and what was asked for reads the same when it is sent back.
#[test]
fn a_damaged_request_is_refused_or_gets_an_answer_of_one_line_each() {
    let file = vectors("mac.json");
    let whole = file["responses"][0]["accept_signature"].as_str().unwrap();
    let mut rng = Rng::new(7);
    let mut found = 0;
    for _ in 0..40_000 {
        let bytes = damage(&mut rng, whole.as_bytes(), b"()\";=:?*, \t\\sf019-");
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if let Ok(Some(request)) = MacRequest::find(&text, Profile::Commit) {
            let answer = request.answer(&[1; 32], "ver=1".into());
            for header in [&answer.signature_input, &answer.signature] {
                assert!(header.bytes().all(|b| matches!(b, b' '..=b'~')), "{header}");
            }
            let again = MacRequest::find(&answer.signature_input, Profile::Commit);
            let again = again.unwrap().unwrap().answer(&[1; 32], "ver=1".into());
            assert_eq!(again.signature_input, answer.signature_input);
            found += 1;
        }
    }
    assert!(found > 500, "{found}");
}
