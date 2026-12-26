//! `plc key`, which makes a key for its owner to keep, the files that hold such keys, and
//! `plc look`, which says how things stand with a DID.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod machine;

use machine::{Asked, HOUR, How, Scene, did_key, key, says, stolen};
use solarpds_repo::SigningKey;
use solarpds_store::Store;

/// The first `did:key` in what was said.
fn key_said(said: &str) -> String {
    let word = said.split_whitespace().find(|it| it.starts_with("did:key"));
    word.unwrap().to_owned()
}

#[test]
fn a_new_key_is_in_a_file_that_is_its_owners_alone_and_never_over_another() {
    let scene = Scene::new("key");
    let said = scene.plain(&["plc", "key", "mine.key"], "").done();
    let file = scene.dir.file("mine.key");
    let text = std::fs::read_to_string(&file).unwrap();
    let made = SigningKey::from_multibase(text.trim()).unwrap();
    assert_eq!(key_said(&said), made.public().to_did_key());
    assert!(!said.contains(text.trim()), "{said}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // Again it makes none, and shows the public half of the one that is there.
    let again = scene.plain(&["plc", "key", "mine.key"], "").done();
    assert!(again.contains("mine.key is there already"), "{again}");
    assert_eq!(key_said(&again), key_said(&said));
    assert!(!again.contains(text.trim()), "{again}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    let other = scene.dir.file("letter");
    std::fs::write(&other, "dear all").unwrap();
    let refused = scene.plain(&["plc", "key", "letter"], "");
    refused.stopped(&["left as it is", "letter: not a key"]);
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "dear all");
    scene
        .plain(&["plc", "key", "nowhere/mine.key"], "")
        .stopped(&["nowhere/mine.key:"]);
    scene.plain(&["plc", "key"], "").stopped(&["usage:"]);
    scene
        .plain(&["plc", "key", "--send"], "")
        .stopped(&["usage:"]);
}

/// Each way in which a key may have been written down, by this program or another, with what
/// was printed around it or what its owner wrote beside it.
#[test]
fn a_key_file_is_read_however_it_was_written() {
    let scene = Scene::new("files");
    let hex: String = [1u8; 32].iter().map(|b| format!("{b:02x}")).collect();
    let p256 = SigningKey::from_bytes(solarpds_repo::Curve::P256, &[1; 32]).unwrap();
    let reads = |text: &str| {
        std::fs::write(scene.dir.file("a.key"), text).unwrap();
        let args = [
            "plc",
            "genesis",
            "a.key",
            "--handle",
            "a.test",
            "--pds",
            "https://a.test",
        ];
        scene.plain(&args, "")
    };
    let is = |text: &str, public: &str| {
        let said = reads(text).done();
        assert!(said.contains(public), "{text}: {said}");
    };
    let (ours, other) = (did_key(1), p256.public().to_did_key());
    is(&hex, &ours);
    is(&format!("k256:{hex}\n"), &ours);
    is(&hex.to_uppercase(), &ours);
    is(&format!("p256:{hex}"), &other);
    is(&key(1).to_multibase(), &ours);
    let goat = format!(
        "Key Type: P-256 / secp256r1 / ES256 private key\nSecret Key (Multibase Syntax): save this \
         securely (eg, add to password manager)\n\t{}\nPublic Key (DID Key Syntax): share or publish \
         this (eg, in DID document)\n\t{other}\n",
        p256.to_multibase()
    );
    is(&goat, &other);
    is(
        &format!(
            "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa\n{}",
            key(1).to_multibase()
        ),
        &ours,
    );
    // As an editor on Windows writes it.
    is(&format!("\u{feff}{}\r\n", key(1).to_multibase()), &ours);
    std::fs::write(scene.dir.file("wide.key"), b"\xff\xfez\x003\x00").unwrap();
    let args = ["plc", "genesis", "wide.key", "--handle", "a.test"];
    let args = [&args[..], &["--pds", "https://a.test"]].concat();
    scene
        .plain(&args, "")
        .stopped(&["wide.key: ", "plain text"]);
    for bad in [
        "",
        "hello",
        &hex[1..],
        &format!("{hex}0"),
        &ours,
        &format!("+{}", &hex[1..]),
        &format!("{}\n{}", key(1).to_multibase(), key(2).to_multibase()),
    ] {
        reads(bad).stopped(&["a.key: not a key, or more than one"]);
    }
}

#[test]
fn a_look_says_whose_each_key_is_and_what_nobody_could_undo_if_the_machine_died() {
    let scene = Scene::new("look");
    let bare = scene.account("here.db", "bare.here.test", "here.test", &[]);
    let safe = scene.account("here.db", "safe.here.test", "here.test", &[1]);
    let said = scene.run(&["plc", "look", "here.db"]).done();
    let ours = scene.store_key("here.db").public().to_did_key();
    says(&said, &format!("key 1   {ours}: this server's"));
    says(&said, &format!("key 2   {ours}: this server's"));
    says(&said, "above this server's, and can take the account back");
    says(&said, "That is as it is here.");
    let one = scene.run(&["plc", "look", "here.db", &bare]).done();
    assert!(!one.contains(&safe), "{one}");
    says(
        &one,
        "no key ranks above this server's. If this machine or its disk is lost, so is",
    );
    // Nothing is written down of a look.
    let before = scene.store("here.db").known(&safe).unwrap();
    scene.run(&["plc", "look", "here.db", &safe]).done();
    assert_eq!(scene.store("here.db").known(&safe).unwrap(), before);
}

#[test]
fn a_look_at_a_stolen_did_says_who_did_it_and_until_when_it_can_be_undone() {
    let scene = Scene::new("stolen");
    let did = scene.account("here.db", "ann.here.test", "here.test", &[1]);
    let store_key = scene.store_key("here.db");
    scene.change(&did, &store_key, None, stolen).unwrap();
    scene.later(HOUR * 5);
    let said = scene.run(&["plc", "look", "here.db", &did]).done();
    says(&said, "server  https://thief.test");
    says(
        &said,
        "Its operation 2 came 5 hours ago, signed with key 2 of those before it",
    );
    says(&said, &store_key.public().to_did_key());
    says(
        &said,
        "this server's own: if it was not sent from here, somebody has a copy",
    );
    let left = said.split("can undo it for ").nth(1).unwrap();
    assert!(left.starts_with("66 hours more") || left.starts_with("67 hours more"));
    says(
        &said,
        "names another key than the one here, at https://thief.test",
    );
    scene.later(HOUR * 80);
    let said = scene.run(&["plc", "look", "here.db", &did]).done();
    assert!(!said.contains("can undo it"), "{said}");
    // One that is not here is looked at all the same.
    drop(Store::open(&scene.dir.file("other.db")).unwrap());
    let said = scene.run(&["plc", "look", "other.db", &did]).done();
    says(&said, "has no account in this store");
    // Without the times nothing is said of how long it can be undone, and all else is.
    scene.twist(|_, asked: &Asked| {
        if asked.path.ends_with("/audit") {
            How::HangsUp
        } else {
            How::Usual
        }
    });
    let said = scene.run(&["plc", "look", "here.db", &did]).done();
    says(&said, "When its operations came is not known:");
    says(
        &said,
        "names another key than the one here, at https://thief.test",
    );
    scene.straight();
    // And one that nobody knows says so.
    scene
        .run(&["plc", "look", "here.db", "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"])
        .stopped(&["did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"]);
}

/// Whatever command comes first after somebody else has changed the DID says so, and the
/// daily look does not take it for known since. A change from here ends that.
#[test]
fn what_somebody_else_changed_is_said_by_whichever_command_comes_first() {
    let scene = Scene::new("first");
    let did = scene.account("here.db", "ann.example.com", "here.test", &[1]);
    let add = |state: &mut solarpds_repo::plc::State| state.rotation_keys.push(did_key(66));
    scene.change(&did, &key(1), None, add).unwrap();
    let words = "was changed by an operation that this store knows nothing of, and it has other \
                 rotation keys than before";
    scene.plain(&["deactivate", "here.db", &did], "").done();
    says(&scene.run(&["activate", "here.db", &did]).done(), words);
    says(&scene.looks(&did).unwrap(), words);
    let same = ["plc", "change", "here.db", "--recovery-key", &did_key(1)];
    says(&scene.run(&same).done(), words);
    says(&scene.looks(&did).unwrap(), words);
    let drop = ["plc", "change", "here.db", "--drop-key", &did_key(66)];
    let said = scene.run_saying(&drop, "yes\n").done();
    says(&said, words);
    says(&said, &format!("{}: it goes", did_key(66)));
    assert_eq!(scene.looks(&did), None);
    let said = scene.run(&same).done();
    assert!(!said.contains(words), "{said}");
}
