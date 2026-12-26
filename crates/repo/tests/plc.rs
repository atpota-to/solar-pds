//! `did:plc` operations: real chains from the PLC directory, and chains made
//! here, changed, ended and tampered with.
//!
//! The real chains are those of three of Bluesky's own services, as
//! `https://plc.directory/<did>/log` gave them on 1 December 2026, beside the
//! documents `https://plc.directory/<did>` served for them that day. The
//! comparison with the reference library, in both directions, is
//! `tools/compare-plc.sh`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::{Cid, Value, from_json, to_json};
use solarpds_repo::plc::{self, PlcError, State};
use solarpds_repo::{Curve, SigningKey};

fn key(n: u8, curve: Curve) -> SigningKey {
    SigningKey::from_bytes(curve, &[n; 32]).unwrap()
}

fn json(value: &Value) -> serde_json::Value {
    let mut bytes = Vec::new();
    assert!(value.encode(&mut bytes));
    let mut out = Vec::new();
    to_json(&bytes, &mut out).unwrap();
    serde_json::from_slice(&out).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/data/plc/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn real_chains_give_the_documents_the_directory_serves() {
    for id in [
        "ar7c4by46qjdydhdevvrndac",
        "z72i7hdynmk6r22z27h6tvur",
        "eon2iu7v3x2ukgxkqaf7e5np",
    ] {
        let did = format!("did:plc:{id}");
        let Value::Array(log) = from_json(&fixture(&format!("{id}.log.json"))).unwrap() else {
            panic!("{did}: not a list");
        };
        assert!(log.len() >= 3, "{did}: {} operations", log.len());
        let state = plc::check_log(&did, &log)
            .unwrap_or_else(|e| panic!("{did}: {e}"))
            .unwrap();
        let served: serde_json::Value =
            serde_json::from_slice(&fixture(&format!("{id}.doc.json"))).unwrap();
        assert_eq!(json(&plc::document(&did, &state)), served, "{did}");
        // Each shorter chain is a chain too, ending where the DID was then.
        for end in 1..log.len() {
            assert!(
                plc::check_log(&did, &log[..end]).is_ok(),
                "{did}: first {end}"
            );
        }
        // The same chain told of another DID, or in another order, is not.
        assert!(matches!(
            plc::check_log("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", &log),
            Err(PlcError::GenesisHash(made)) if made == did
        ));
        let mut swapped = log.clone();
        swapped.swap(1, 2);
        assert_eq!(plc::check_log(&did, &swapped), Err(PlcError::Misordered));
    }
}

#[test]
fn a_chain_made_here() {
    let recovery = key(1, Curve::K256);
    let server = key(2, Curve::P256);
    let repo = key(3, Curve::K256);
    let rotation = vec![recovery.public().to_did_key(), server.public().to_did_key()];
    let first = State::new(rotation.clone(), &repo.public(), "alice.test", "pds.test");
    assert_eq!(first.handle(), Some("alice.test"));
    assert_eq!(first.pds(), Some("https://pds.test"));
    let genesis = plc::sign(&first.operation(None), &server).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    assert_eq!(did.len(), "did:plc:".len() + 24);
    assert_eq!(
        plc::check_log(&did, std::slice::from_ref(&genesis)),
        Ok(Some(first.clone()))
    );
    assert_eq!(
        plc::signed_by(&rotation, &genesis),
        Ok(rotation[1].as_str())
    );

    // A new handle, signed by the server's key.
    let mut second = first.clone();
    second.also_known_as = vec!["at://alice2.test".into()];
    let prev = plc::cid(&genesis).unwrap();
    let update = plc::sign(&second.operation(Some(&prev)), &server).unwrap();
    let log = vec![genesis.clone(), update.clone()];
    assert_eq!(plc::check_log(&did, &log), Ok(Some(second.clone())));

    // Signed by the repo's key, which is no rotation key: refused.
    let wrong = plc::sign(&second.operation(Some(&prev)), &repo).unwrap();
    assert_eq!(
        plc::check_log(&did, &[genesis.clone(), wrong]),
        Err(PlcError::Signature)
    );
    // A field changed after signing: refused.
    let Value::Map(mut changed) = update.clone() else {
        panic!()
    };
    changed.insert(
        solarpds_drisl::Key("alsoKnownAs".into()),
        Value::Array(vec![Value::Text("at://mallory.test".into())]),
    );
    assert_eq!(
        plc::check_log(&did, &[genesis.clone(), Value::Map(changed)]),
        Err(PlcError::Signature)
    );

    // Ended by a tombstone, signed by the recovery key; nothing may follow.
    let last = plc::cid(&update).unwrap();
    let tomb = plc::sign(&plc::tombstone(&last), &recovery).unwrap();
    assert_eq!(
        plc::check_log(&did, &[genesis.clone(), update.clone(), tomb.clone()]),
        Ok(None)
    );
    let after = plc::sign(
        &second.operation(Some(&plc::cid(&tomb).unwrap())),
        &recovery,
    )
    .unwrap();
    assert_eq!(
        plc::check_log(&did, &[genesis.clone(), update.clone(), tomb, after]),
        Err(PlcError::Misordered)
    );
    // A tombstone cannot begin a chain, and an empty chain is none.
    assert_eq!(plc::check_log(&did, &[]), Err(PlcError::Misordered));
    let lone = plc::sign(&plc::tombstone(&prev), &recovery).unwrap();
    assert_eq!(plc::check_log(&did, &[lone]), Err(PlcError::Misordered));
}

/// Bytes in the digits of an alphabet, without its letter in front.
fn digits(bytes: &[u8], alphabet: &[u8]) -> String {
    let mut out = Vec::new();
    let mut left = bytes.to_vec();
    while left.iter().any(|b| *b != 0) {
        let rest = left.iter_mut().fold(0, |rest, byte| {
            let all = rest * 256 + usize::from(*byte);
            *byte = (all / alphabet.len()) as u8;
            all % alphabet.len()
        });
        out.insert(0, char::from(alphabet[rest]));
    }
    out.into_iter().collect()
}

/// The directory reads a CID in any base that the reference's library knows and compares what
/// it names, and hashes the operation as it was written. One that is not read here would hide
/// from an account's owner whatever was done to the DID with it.
#[test]
fn the_operation_before_may_be_named_in_any_base() {
    let mine = key(1, Curve::K256);
    let mut state = State::new(
        vec![mine.public().to_did_key()],
        &mine.public(),
        "a.test",
        "pds.test",
    );
    let genesis = plc::sign(&state.operation(None), &mine).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let before = plc::cid(&genesis).unwrap();
    state.also_known_as = vec!["at://b.test".into()];
    let base36 = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let base58 = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    // As that library writes one.
    let known = Cid::parse("bafyreidykglsfhoixmivffc5uwhcgshx4j465xwqntbmu43nb2dzqwfvae").unwrap();
    assert_eq!(
        digits(known.as_bytes(), base58),
        "dpuAtX7ZibcWdSKQwiDCkPjWwRvtcKCPku9H7LhgA4qJW4Wk"
    );
    let named = |name: String| {
        let Value::Map(mut op) = state.operation(Some(&before)) else {
            panic!()
        };
        op.insert(solarpds_drisl::Key("prev".into()), Value::Text(name));
        let Some(Value::Map(mut op)) = plc::sign(&Value::Map(op), &mine) else {
            panic!()
        };
        // An older version of the library takes a signature with its padding.
        let Some(Value::Text(sig)) = op.get("sig") else {
            panic!()
        };
        let sig = Value::Text(format!("{sig}=="));
        op.insert(solarpds_drisl::Key("sig".into()), sig);
        plc::check_log(&did, &[genesis.clone(), Value::Map(op)])
    };
    for name in [
        before.to_string(),
        format!("{before}=="),
        format!("z{}", digits(before.as_bytes(), base58)),
        format!("k{}", digits(before.as_bytes(), base36)),
    ] {
        assert_eq!(named(name.clone()), Ok(Some(state.clone())), "{name}");
    }
    // It has to be the one before all the same.
    let other = format!("z{}", digits(known.as_bytes(), base58));
    assert_eq!(named(other), Err(PlcError::Misordered));
    for name in ["", "z", "k", "zdpu", "z0", "\u{e9}", &"z".repeat(4000)] {
        assert_eq!(
            named(name.into()),
            Err(PlcError::Malformed("prev")),
            "{name}"
        );
    }
}

/// What is sent to the directory is compared with what it gives back, so the
/// order of the keys must be the one an operation is read in.
#[test]
fn a_state_with_another_key_reads_back_as_it_was_sent() {
    let server = key(2, Curve::P256);
    let repo = key(3, Curve::K256);
    let (first, second) = (key(4, Curve::P256), key(5, Curve::P256));
    let state = State::new(
        vec![server.public().to_did_key()],
        &repo.public(),
        "alice.test",
        "pds.test",
    )
    .with_method("atproto_label", &first.public())
    .with_method("atproto_kem", &first.public())
    .with_method("kem", &first.public());
    let op = plc::sign(&state.operation(None), &server).unwrap();
    let did = plc::did_for_genesis(&op).unwrap();
    assert_eq!(plc::check_log(&did, &[op]), Ok(Some(state.clone())));

    // One of the same name is replaced, and no other is touched.
    let changed = state.clone().with_method("atproto_kem", &second.public());
    assert_eq!(changed.verification_methods.len(), 4);
    for (name, key) in &changed.verification_methods {
        let expected = match name.as_str() {
            "atproto" => repo.public(),
            "atproto_kem" => second.public(),
            _ => first.public(),
        };
        assert_eq!(*key, expected.to_did_key(), "{name}");
    }

    // And the document names it so that it is found by that name alone.
    let document = plc::document(&did, &changed);
    assert_eq!(
        solarpds_repo::document_key(&document, "#atproto_kem"),
        Some(second.public())
    );
    assert_eq!(solarpds_repo::atproto_key(&document), Some(repo.public()));
    assert_eq!(solarpds_repo::document_key(&document, "#other"), None);
}

#[test]
fn malformed_operations_are_refused() {
    let k = key(9, Curve::K256);
    let state = State::new(
        vec![k.public().to_did_key()],
        &k.public(),
        "a.test",
        "pds.test",
    );
    let genesis = plc::sign(&state.operation(None), &k).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let Value::Map(op) = genesis else { panic!() };
    for (field, value) in [
        ("type", Value::Text("plc_something".into())),
        ("rotationKeys", Value::Text("not a list".into())),
        ("services", Value::Array(vec![])),
        ("prev", Value::Int(1)),
        ("sig", Value::Int(1)),
    ] {
        let mut bad = op.clone();
        bad.insert(solarpds_drisl::Key(field.into()), value);
        assert!(
            matches!(
                plc::check_log(&did, &[Value::Map(bad)]),
                Err(PlcError::Malformed(_))
            ),
            "{field}"
        );
    }
}
