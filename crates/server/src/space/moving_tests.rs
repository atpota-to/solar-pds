//! That whoever tells other servers looks once something was taken in, and
//! not when nothing was. A repo taken in is owed to its space's host, and
//! nobody else says so.

use super::*;
use crate::oauth_support::{TempDir, now, thumbprint};
use crate::respond::{App, Config, Grant};
use crate::space::{SpaceHeaders, method};
use crate::space_support::mover::{ALL, META, REPO, archive, earlier, kept, notes};
use crate::space_support::{Person, add, by_members};
use solarpds_oauth::scope::Permissions;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Approved, NewSession};
use solarpds_testkit::run::patience;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A session of someone's with an app that may do everything in spaces.
fn signed_in(app: &App, person: &Person) -> Auth {
    let store = app.store();
    let account = store.account(&person.did).unwrap().unwrap();
    let password = store
        .set_account_password(&account, true, now() * 1_000_000)
        .unwrap();
    let hash = store.check_account_password(&account, &password).unwrap();
    let key = SigningKey::from_bytes(Curve::P256, &[7; 32]).unwrap();
    let at = store.oauth_now(now() * 1_000_000).unwrap();
    let new = NewSession {
        client_id: "https://app.test/client.json",
        client_key: None,
        dpop_jkt: Some(&thumbprint(&key)),
        asked: ALL,
        scope: ALL,
        redirect_uri: "https://app.test/callback",
        challenge: "challenge",
        refreshes: true,
        expires: solarpds_oauth::session::session_end(at, false),
    };
    let approved = store.approve(&account, &hash.unwrap(), &new, at).unwrap();
    let Approved::Made(id) = approved else {
        panic!("not approved: {approved:?}");
    };
    Auth {
        account,
        grant: Grant::Oauth {
            session: solarpds_oauth::tokens::SessionId::from_bytes(id),
            scopes: Permissions::new(ALL.into()),
        },
    }
}

#[test]
fn whoever_tells_others_looks_after_an_archive_was_taken_in_and_only_then() {
    let dir = TempDir::new("moving-tells");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let ann = Person::new("ann", "pds.test");
    add(&store, &ann);
    let hostname = "pds.test".into();
    let app = App::new(store, Config { hostname }).unwrap();
    let caller = Caller::Account(signed_in(&app, &ann));
    let app = Arc::new(Mutex::new(app));
    let memory = hold(&app).oauth().clone();
    let rounds = Arc::new(AtomicUsize::new(0));
    let counted = rounds.clone();
    let round = move |_: Office<'_>| {
        counted.fetch_add(1, Ordering::SeqCst);
        None
    };
    let notifier = crate::space::Notifier::with(app.clone(), memory.clone(), Box::new(round));
    let office = Office::new(&app, &memory, &notifier);
    let bring = |name: &str, body: &[u8]| {
        let (name, method) = method(name).unwrap();
        let call = Call {
            name,
            method,
            head_only: false,
            query: None,
            credentials: crate::respond::Credentials::None,
            headers: SpaceHeaders::default(),
            content_type: None,
            content_encoding: None,
            has_body: true,
            from: None,
            refused: None,
        };
        let answer = (method.handler)(office, &call, &caller, Given::Body(&mut &*body));
        answer.map(|answer| answer.status)
    };

    let main = ann.space("main");
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let meta = kept(&main, &by_members(true, true), &[], &[]);
    let own = archive(&ann.did, &main, earlier(), &notes(1, 1));
    let elsewhere = archive(&ann.did, far, earlier(), &notes(1, 1));
    assert!(bring(REPO, &own).is_err());
    assert!(bring(REPO, b"nonsense").is_err());
    assert!(bring(META, b"nonsense").is_err());
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(rounds.load(Ordering::SeqCst), 0);
    for (name, body) in [(META, &meta), (REPO, &own), (REPO, &elsewhere)] {
        let before = rounds.load(Ordering::SeqCst);
        assert_eq!(bring(name, body).unwrap(), 200);
        let began = Instant::now();
        while rounds.load(Ordering::SeqCst) == before {
            assert!(began.elapsed() < patience(), "{name}");
            std::thread::sleep(Duration::from_millis(1));
        }
        // Whatever it was woken for, it has been by the time of the next.
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[path = "review31_truth_moving.rs"]
mod review31_truth_moving;
