//! What `let-in` says to the owner of a `did:web`, whose document is read at its own host,
//! which no test asks.

use super::{Found, Whose, say_how, to_publish};
use crate::ToEnd;
use crate::letting::by_document;
use solarpds_drisl::Value;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::Present;
use solarpds_store::{DOOR_BYTES, Seen, Store, Terms};

const DID: &str = "did:web:me.test";

/// The value of a document that has to be in there somewhere.
fn there(document: &str, words: &str) {
    assert!(document.contains(words), "no {words} in {document}");
}

#[test]
fn the_owner_of_a_did_web_is_told_what_to_publish_once_all_is_copied() {
    let dir = std::env::temp_dir().join(format!("solarpds-let-in-web-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(&dir.join("s.db")).unwrap();
    let old = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    let old = old.public().to_multikey();
    let document = format!(
        r##"{{"@context":["https://www.w3.org/ns/did/v1"],"id":"{DID}",
        "alsoKnownAs":["at://me.test"],
        "verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}",
            "publicKeyMultibase":"{old}"}}],
        "service":[{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer",
            "serviceEndpoint":"https://old.test"}},
            {{"id":"#mine","type":"Mine","serviceEndpoint":"https://mine.test"}}]}}"##
    );
    let document = solarpds_drisl::from_json(document.as_bytes()).unwrap();
    let seen = Seen::of_document(&document, Some("https://old.test"), Some("me.test")).unwrap();
    let now = Present {
        before: store.before(DID).unwrap(),
        seen,
        log: Vec::new(),
        state: None,
        directory: String::new(),
    };
    let whose = Whose {
        path: "s.db",
        store: ToEnd(store),
        did: DID.into(),
    };
    let document = by_document(&now);
    let mut found = Found::of(&now, &document, &whose.store).unwrap();
    assert_eq!(found.state.handle(), Some("me.test"));
    assert_eq!(found.state.pds(), Some("https://old.test"));
    found.pass = Some("the-pass".into());

    let us = "https://here.test";
    let (at, document) = to_publish(&whose, &found, "me.test", us).unwrap();
    assert_eq!(at, "https://me.test/.well-known/did.json");
    // The keys are those that the account gets when it is made at the door.
    let keys = whose.store.next_keys_or_new(DID).unwrap();
    there(&document, &keys.signing.public().to_multikey());
    there(&document, &keys.kem_public().unwrap().to_multikey());
    there(&document, us);
    there(&document, "at://me.test");
    there(&document, "https://mine.test");
    assert!(!document.contains(&old) && !document.contains("old.test"));
    // It is one that reads.
    let document = solarpds_drisl::from_json(document.as_bytes()).unwrap();
    assert_eq!(document.get("id"), Some(&Value::Text(DID.into())));

    let terms = Terms {
        to: None,
        handle: Some("me.test".into()),
        directory: String::new(),
        recovery_keys: Vec::new(),
        drop_keys: Vec::new(),
        leave_missing_blobs: false,
        replace_posts: false,
        most: DOOR_BYTES,
    };
    say_how(&whose, &found, &terms, us).unwrap();
    drop(whose);
    let _ = std::fs::remove_dir_all(&dir);
}
