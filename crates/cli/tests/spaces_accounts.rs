//! Every way of making an account gives it the key its repos in spaces are read
//! with, or says what is still to do: a DID that is given, a key that is given,
//! and a DID made by `plc genesis`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod spaces_command;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use spaces_command::{fine, is_on, kem_of, refused, solarpds, store, text, the};
use std::os::unix::fs::PermissionsExt;

/// What a line of a command's output that begins so goes on with.
fn after<'t>(said: &'t str, begins: &str) -> &'t str {
    said.lines()
        .find_map(|line| line.strip_prefix(begins))
        .unwrap_or_else(|| panic!("no {begins:?} in {said}"))
}

fn hex(byte: u8) -> String {
    format!("{byte:02x}").repeat(32)
}

/// The document of a DID with these two keys.
fn document(did: &str, signing: &str, kem: Option<&str>) -> String {
    let method = |name: &str, key: &str| {
        format!(
            r#"{{"id":"{did}#{name}","type":"Multikey","controller":"{did}",
                "publicKeyMultibase":"{}"}}"#,
            key.strip_prefix("did:key:").unwrap()
        )
    };
    let mut methods = vec![method("atproto", signing)];
    methods.extend(kem.map(|kem| method("atproto_kem", kem)));
    format!(
        r#"{{"id":"{did}","alsoKnownAs":["at://alice.example.com"],
            "verificationMethod":[{}]}}"#,
        methods.join(",")
    )
}

/// An account for a DID that is given has a key of its own from the start, and
/// its owner is told of it. Named in the document, it is on.
#[test]
fn an_account_for_a_given_did_has_a_key_and_says_so() {
    let dir = TempDir::new("spaces-given");
    let did = "did:web:alice.example.com";
    let said = fine(&dir, &["create-account", "s.db", did]);
    let signing = after(&said, "signing key ").to_owned();
    let kem = after(&said, "key for spaces ").to_owned();
    assert!(kem.starts_with("did:key:zDn"), "{kem}");
    assert_ne!(signing, kem);
    assert_eq!(kem_of(&dir, did), Some(kem.clone()));
    assert!(
        said.contains("#atproto_kem") && said.contains("solarpds identity"),
        "{said}"
    );
    assert!(!is_on(&dir, did));

    let give = |doc: String| {
        std::fs::write(dir.file("doc.json"), doc).unwrap();
        fine(&dir, &["identity", "s.db", "doc.json"])
    };
    let said = give(document(did, &signing, None));
    assert!(
        said.contains("its spaces are not on: `solarpds spaces on`"),
        "{said}"
    );
    // Another server's key is as good as none.
    let other = SigningKey::from_bytes(Curve::P256, &[3; 32]).unwrap();
    let said = give(document(did, &signing, Some(&other.public().to_did_key())));
    assert!(said.contains("its spaces are not on"), "{said}");
    let said = give(document(did, &signing, Some(&kem)));
    assert!(said.contains("its spaces are on"), "{said}");
    assert!(is_on(&dir, did));

    // Two accounts have two keys.
    fine(&dir, &["create-account", "s.db", "did:web:bob.example.com"]);
    assert_ne!(kem_of(&dir, "did:web:bob.example.com"), Some(kem));
}

/// With `--key` the account signs with the key in the file, and the key for
/// spaces is another: made here, or the one in `--spaces-key`'s file.
#[test]
fn a_key_that_is_given_is_not_used_for_spaces_too() {
    let dir = TempDir::new("spaces-key-files");
    std::fs::write(dir.file("key"), format!("p256:{}\n", hex(7))).unwrap();
    std::fs::write(dir.file("same"), format!("p256:{}", hex(7))).unwrap();
    std::fs::write(dir.file("spaces"), format!("p256:{}\n", hex(8))).unwrap();
    std::fs::write(dir.file("k256"), format!("{}\n", hex(9))).unwrap();
    std::fs::write(dir.file("none"), format!("p256:{}\n", hex(0))).unwrap();
    let public = |seed: u8| {
        SigningKey::from_bytes(Curve::P256, &[seed; 32])
            .unwrap()
            .public()
            .to_did_key()
    };

    let said = fine(
        &dir,
        &["create-account", "s.db", "did:web:a.test", "--key", "key"],
    );
    assert_eq!(after(&said, "signing key "), public(7));
    let made = after(&said, "key for spaces ").to_owned();
    assert!(
        made.starts_with("did:key:zDn") && made != public(7),
        "{said}"
    );

    // In whichever order.
    for (did, args) in [
        ("did:web:b.test", ["--key", "key", "--spaces-key", "spaces"]),
        ("did:web:c.test", ["--spaces-key", "spaces", "--key", "key"]),
    ] {
        let mut all = vec!["create-account", "s.db", did];
        all.extend(args);
        let said = fine(&dir, &all);
        assert_eq!(after(&said, "signing key "), public(7));
        assert_eq!(after(&said, "key for spaces "), public(8));
        assert_eq!(kem_of(&dir, did), Some(public(8)));
    }

    for (file, why) in [
        ("same", "has to be another than the one that signs"),
        ("k256", "is a P-256 key"),
        ("none", "not a key"),
        ("nowhere", "nowhere"),
    ] {
        let said = refused(
            &dir,
            &[
                "create-account",
                "new.db",
                "did:web:d.test",
                "--key",
                "key",
                "--spaces-key",
                file,
            ],
        );
        assert!(said.contains(why), "{said}");
        // Refused before there is a store.
        assert!(!dir.file("new.db").exists());
    }
    for args in [
        &["create-account", "s.db", "did:web:d.test", "--spaces-key"][..],
        &["create-account", "s.db", "did:web:d.test", "--key"],
        &["create-account", "s.db"],
        &["create-account", "s.db", "did:web:d.test", "more"],
    ] {
        refused(&dir, args);
    }
    assert!(store(&dir).account("did:web:d.test").unwrap().is_none());
}

/// `plc genesis` names a key for spaces if it is given a file for one, which it
/// makes for its owner alone. The account made with the same two files is on as
/// soon as the store has the document.
#[test]
fn a_did_made_by_genesis_can_have_a_key_for_spaces_from_the_start() {
    let dir = TempDir::new("spaces-genesis");
    std::fs::write(dir.file("key"), format!("{}\n", hex(5))).unwrap();
    let genesis = |more: &[&str]| {
        let mut args = vec!["plc", "genesis", "key", "--handle", "alice.example.com"];
        args.extend(["--pds", "https://pds.example.com"]);
        args.extend(more);
        let done = solarpds(&dir, &args);
        assert!(done.status.success(), "{}", text(&done));
        let made: serde_json::Value = serde_json::from_slice(&done.stdout).unwrap();
        (made, String::from_utf8(done.stderr).unwrap())
    };

    // Without it the operation is the one it always was, and that is said where
    // it does not come among the JSON.
    let (made, said) = genesis(&[]);
    let methods = &made["operation"]["verificationMethods"];
    assert_eq!(methods.as_object().unwrap().len(), 1, "{made}");
    assert!(said.contains("--spaces-key"), "{said}");

    let (made, said) = genesis(&["--spaces-key", "spaces"]);
    assert_eq!(said, "");
    let kem = made["operation"]["verificationMethods"]["atproto_kem"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(kem.starts_with("did:key:zDn"), "{kem}");
    let file = std::fs::read_to_string(dir.file("spaces")).unwrap();
    assert!(
        file.starts_with("p256:") && file.len() == 5 + 64 + 1,
        "{file}"
    );
    let mode = std::fs::metadata(dir.file("spaces")).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    // The same file gives the same key, and is left as it is.
    let (again, _) = genesis(&["--spaces-key", "spaces"]);
    assert_eq!(again, made);
    assert_eq!(std::fs::read_to_string(dir.file("spaces")).unwrap(), file);

    let did = made["did"].as_str().unwrap();
    let said = fine(
        &dir,
        &[
            "create-account",
            "s.db",
            did,
            "--key",
            "key",
            "--spaces-key",
            "spaces",
        ],
    );
    assert_eq!(after(&said, "key for spaces "), kem);
    let log = serde_json::to_vec(&serde_json::json!([made["operation"]])).unwrap();
    std::fs::write(dir.file("log.json"), log).unwrap();
    let doc = solarpds(&dir, &["plc", "check", did, "log.json"]);
    assert!(doc.status.success(), "{}", text(&doc));
    std::fs::write(dir.file("doc.json"), &doc.stdout).unwrap();
    let said = fine(&dir, &["identity", "s.db", "doc.json"]);
    assert!(said.contains("its spaces are on"), "{said}");
    let store = store(&dir);
    assert!(store.spaces_on(&the(&store, did)).unwrap());
}

/// A key for spaces that also signs is refused, whichever of the two it would
/// sign for.
#[test]
fn genesis_does_not_take_one_key_for_two_uses() {
    let dir = TempDir::new("spaces-genesis-same");
    std::fs::write(dir.file("key"), format!("p256:{}\n", hex(5))).unwrap();
    std::fs::write(dir.file("other"), format!("p256:{}\n", hex(6))).unwrap();
    std::fs::write(dir.file("bad"), "p256:12\n").unwrap();
    let other = SigningKey::from_bytes(Curve::P256, &[6; 32])
        .unwrap()
        .public()
        .to_did_key();
    let base = [
        "plc",
        "genesis",
        "key",
        "--handle",
        "a.example.com",
        "--pds",
        "https://p.test",
    ];
    for (more, why) in [
        (
            &["--spaces-key", "key"][..],
            "another than the one that signs",
        ),
        (
            &["--spaces-key", "other", "--signing-key", &other],
            "another than the one that signs",
        ),
        (
            &["--spaces-key", "other", "--rotation-key", &other],
            "another than the one that signs",
        ),
        (&["--spaces-key", "bad"], "not a key"),
        (&["--spaces-key", "nowhere/at/all"], "nowhere/at/all"),
        (&["--spaces-key"], "needs a key file"),
    ] {
        let mut args = base.to_vec();
        args.extend(more);
        let done = solarpds(&dir, &args);
        assert!(!done.status.success());
        assert_eq!(done.stdout, b"", "an operation was given all the same");
        assert!(text(&done).contains(why), "{}", text(&done));
    }
}
