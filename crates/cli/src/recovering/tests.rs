//! `recover` for a `did:web`: nobody but its owner can change that, so it is told what to
//! publish, and goes on once it is there. The document comes from the test.

use super::{Wish, World};
use crate::creating::Names;
use crate::store_common::TempDir;
use solarpds_repo::atproto_key;
use solarpds_store::Store;
use std::cell::{Cell, RefCell};

const DID: &str = "did:web:ann.example.com";
const HOST: &str = "here.test";

/// No names: whoever asks for one fails the test.
struct Nobody;

impl Names for Nobody {
    fn texts(&self, name: &str) -> Result<Vec<String>, String> {
        panic!("somebody asked for the records of {name}");
    }

    fn page(&self, url: &str) -> Result<Option<(u16, Vec<u8>)>, String> {
        panic!("somebody asked for {url}");
    }
}

/// A document of the DID's, with this key and this server.
fn document(key: &str, server: &str) -> String {
    format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://ann.example.com"],
            "verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey",
              "controller":"{DID}","publicKeyMultibase":"{key}"}}],
            "service":[{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer",
              "serviceEndpoint":"{server}"}}]}}"##
    )
}

#[test]
fn a_did_web_comes_back_once_its_owner_has_published_what_is_printed() {
    let dir = TempDir::new("recover-web");
    drop(Store::open(&dir.file("s.db")).unwrap());
    let old = "zDnaembgSGUhZULN2Caob4HLJPaxBh92N7rtH21TErzqf8HQo";
    let published = RefCell::new(document(old, "https://dead.test"));
    let path = dir.file("s.db");
    let asked = Cell::new(0);
    let run = |hostname: &str| {
        let wish = Wish {
            path: path.to_str().unwrap(),
            did: DID,
            hostname,
            is_empty: true,
            directory: Some("http://127.0.0.1:9"),
            ..Wish::default()
        };
        wish.run(&World {
            names: &Nobody,
            agrees: &|| {
                asked.set(asked.get() + 1);
                true
            },
            read: &|url| {
                assert_eq!(url, "https://ann.example.com/.well-known/did.json");
                Ok(published.borrow().clone().into_bytes())
            },
            pause: &|_| {},
        })
    };
    let is_active = || {
        let store = Store::open_existing(&path).unwrap();
        let account = store.account(DID).unwrap().unwrap();
        store.account_status(&account).unwrap().is_none()
    };
    let said = run(HOST).unwrap_err();
    assert!(
        said.contains("only its owner can change its document"),
        "{said}"
    );
    assert!(!is_active());
    // That it begins without a repo is asked, and only now.
    assert_eq!(asked.get(), 1);

    // With the key of the account that waits here, and at another server still.
    let store = Store::open_existing(&path).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let key = store.signing_key_public(&account).unwrap().unwrap();
    drop(store);
    let key = key.to_multikey();
    published.replace(document(&key, "https://dead.test"));
    let read = solarpds_drisl::from_json(published.borrow().as_bytes()).unwrap();
    assert!(atproto_key(&read).is_some());
    run(HOST).unwrap_err();
    assert!(!is_active());

    published.replace(document(&key, "https://here.test"));
    run(HOST).unwrap();
    assert!(is_active());
    // Once more, there is nothing to do.
    run(HOST).unwrap();
    assert_eq!(asked.get(), 1);
}
