//! `announce` for a `did:web`, and the look at one: its document says where the account is, and
//! nobody but its owner changes that. The document comes from the test, and nobody is asked
//! anything.

use super::{Settling, tell_again};
use crate::now_micros;
use crate::store_common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::{Place, finding};
use solarpds_store::{Served, Store};

const DID: &str = "did:web:ann.example.com";

#[test]
fn relays_are_told_of_a_did_web_if_its_document_names_this_server() {
    let dir = TempDir::new("announce-web");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    let time = now_micros().unwrap();
    store.create_account(DID, &key, time).unwrap();
    let events = || store.events_after(0, 100).unwrap().len();
    let found = std::cell::RefCell::new(None);
    // A document with these names and these services.
    let announce = |names: &str, services: &str| {
        let key = key.public().to_multikey();
        let document = format!(
            r##"{{"id":"{DID}","alsoKnownAs":[{names}],"service":[{services}],
                "verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey",
                  "controller":"{DID}","publicKeyMultibase":"{key}"}}]}}"##
        );
        let settling = Settling {
            place: Place::Store(&store),
            directory: "",
            read: &|url| {
                assert_eq!(url, "https://ann.example.com/.well-known/did.json");
                Ok(document.clone().into_bytes())
            },
            now: &|| time,
            say: &|_| {},
            pause: &|_| {},
            until: None,
            answers: None,
        };
        // The server's own look, by the name that it goes by here.
        let (now, known) = (settling.seen(DID).unwrap(), store.known(DID).unwrap());
        found.replace(finding(&now, &known, None, "https://here.test"));
        let before = events();
        let told = tell_again(&store, "s.db", DID, &settling);
        (told, events() - before)
    };
    let name = r#""at://ann.example.com""#;
    let at = |server: &str| {
        format!(
            r##"{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"{server}"}}"##
        )
    };
    // What its owner is told to do is what can be done: there is no operation to send.
    let refused = |services: &str, why: &str| {
        let (told, events) = announce(name, services);
        let said = told.unwrap_err();
        assert!(said.contains(why), "{said}");
        assert!(
            said.ends_with("its owner publishes another document"),
            "{said}"
        );
        assert!(!said.contains("plc change"), "{said}");
        assert_eq!(events, 0);
        let found = found.take().unwrap();
        assert!(
            found.ends_with(
                "and here it is https://here.test: its owner publishes another document"
            ),
            "{found}"
        );
    };

    refused("", "names no server");
    store
        .serve_as(&Served {
            address: "https://here.test".into(),
            directory: "https://plc.test".into(),
        })
        .unwrap();
    refused(&at("https://there.test"), "goes by https://here.test");

    // The first time there is a document to keep as well, and that is told by itself.
    assert_eq!(announce(name, &at("https://here.test")), (Ok(()), 4));
    assert_eq!(found.take(), None);
    assert_eq!(announce(name, &at("https://here.test")), (Ok(()), 3));

    // Another handle in it is taken over.
    let goes_by = || store.account(DID).unwrap().unwrap().handle.unwrap();
    assert_eq!(goes_by(), "ann.example.com");
    let name = r#""at://new.example.com""#;
    announce(name, &at("https://here.test")).0.unwrap();
    assert_eq!(goes_by(), "new.example.com");
}
