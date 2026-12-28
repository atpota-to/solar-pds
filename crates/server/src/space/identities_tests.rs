//! Who other people are: what is read from a DID document, what is asked for
//! again and when, and how little a stranger can have this server ask. What
//! becomes of it over a real connection is in `caller_tests.rs`.

use super::*;
use crate::oauth_support::{TempDir, now, unique};
use crate::respond::{App, Config};
use crate::space::memory::SpaceMemory;
use crate::space::notifier::Notifier;
use crate::space_support::{Ill, Person, World, add, way};
use serde_json::{Value as Json, json};
use solarpds_repo::Curve;
use solarpds_store::Store;
use std::sync::Mutex;

/// A server that is not served: its store, and its way to everyone else.
struct Here {
    /// The server.
    app: Arc<Mutex<App>>,
    /// What tells other servers of it, which has nothing to tell.
    notifier: Notifier,
    /// What it remembers.
    memory: Arc<Memory>,
    /// Everyone else.
    world: Arc<World>,
    /// The folder it is in.
    _dir: TempDir,
}

/// One with these people on it.
fn here(people: &[&Person]) -> Here {
    here_by(people, None)
}

/// The same, with a PLC directory that the owner gave.
fn here_by(people: &[&Person], plc: Option<&str>) -> Here {
    let dir = TempDir::new(&format!("identities-{}", unique()));
    let store = Store::open(&dir.file("s.db")).unwrap();
    for person in people {
        add(&store, person);
    }
    let hostname = "one.test".into();
    let mut app = App::new(store, Config { hostname }).unwrap();
    let world = World::new();
    assert!(app.set_outside(Box::new(way(&world, "one.test"))));
    if let Some(plc) = plc {
        app.set_plc(plc).unwrap();
    }
    let memory = app.oauth().clone();
    let app = Arc::new(Mutex::new(app));
    Here {
        notifier: Notifier::new(app.clone(), memory.clone()),
        app,
        memory,
        world,
        _dir: dir,
    }
}

impl Here {
    /// Who someone is, asked as one request.
    fn who(&self, did: &str, fresh: bool) -> Result<Arc<Identity>, Unknown> {
        let office = Office::new(&self.app, &self.memory, &self.notifier);
        let mut errand = self.errand();
        identity(office, &mut errand, Did::new(did).unwrap(), fresh)
    }

    /// Whether someone signed something, which only the key of `by` does.
    fn signed(&self, did: &str, by: &Person, made: Option<u64>) -> Result<(), Unsigned> {
        let office = Office::new(&self.app, &self.memory, &self.notifier);
        let mut errand = self.errand();
        let key = by.key.public();
        signed(
            office,
            &mut errand,
            Did::new(did).unwrap(),
            made,
            &|tried| *tried == key,
        )
    }

    /// What one request may ask.
    fn errand(&self) -> Errand<'_> {
        Errand::for_spaces(&self.memory, None)
    }

    /// Where it has asked since this was last called.
    fn asked(&self) -> Vec<String> {
        let asked = self.world.asked();
        asked.into_iter().map(|asked| asked.at).collect()
    }
}

/// Whether someone cannot be found out about just now, and with which status.
fn not_now<T>(why: Result<T, Unknown>) -> Option<u16> {
    match why {
        Err(Unknown::NotNow(failure)) => Some(failure.status),
        _ => None,
    }
}

/// Ten minutes and a bit, in milliseconds.
const A_WHILE: u64 = FRESH_MS + 1000;

#[test]
fn an_account_here_is_known_from_the_store_and_one_that_left_from_its_document() {
    let ann = Person::new("ann", "one.test");
    let here = here(&[&ann]);
    let own = here.who(&ann.did, false).unwrap();
    assert_eq!(own.key, Some(ann.key.public()));
    assert_eq!(own.pds().as_deref(), Some("https://one.test"));
    // Nor is anyone asked when it is to be fresh, or when what it signed is no
    // good: the store has what is so.
    assert!(here.who(&ann.did, true).is_ok());
    let other = ann.with_key(Curve::K256, 1);
    let bad = here.signed(&ann.did, &other, Some(now()));
    assert!(matches!(bad, Err(Unsigned::Not)), "{bad:?}");
    assert!(here.signed(&ann.did, &ann, None).is_ok());
    assert!(here.asked().is_empty());

    // One that is not active may have moved, with another key.
    let moved = Person {
        host: "two.test".into(),
        ..other
    };
    moved.publish(&here.world);
    hold(&here.app)
        .store()
        .deactivate(&ann.did, now() * 1_000_000)
        .unwrap();
    let there = here.who(&ann.did, false).unwrap();
    assert_eq!(there.key, Some(moved.key.public()));
    assert_eq!(there.pds().as_deref(), Some("https://two.test"));
    assert_eq!(here.asked(), [ann.at()]);
}

/// A document from a directory on this machine is still written by whoever has the DID.
/// It leads nowhere that one from the usual directory would not.
#[test]
fn a_document_from_a_directory_on_this_machine_does_not_lead_to_this_machine() {
    let plc = "http://127.0.0.1:2582";
    let here = here_by(&[], Some(plc));
    for (n, (endpoint, leads_to)) in [
        ("https://two.test", Some("https://two.test")),
        (plc, None),
        ("https://127.0.0.1:2582", None),
        ("https://127.0.0.1", None),
        ("http://localhost:2582", None),
        ("https://localhost", None),
    ]
    .into_iter()
    .enumerate()
    {
        let ben = Person::new(&format!("ben{n}"), "two.test");
        let mut document = ben.document();
        document["service"][0]["serviceEndpoint"] = endpoint.into();
        here.world
            .put(&format!("{plc}/{}", ben.did), document.to_string());
        let read = here.who(&ben.did, false).unwrap();
        assert_eq!(here.asked(), [format!("{plc}/{}", ben.did)]);
        assert_eq!(read.key, Some(ben.key.public()));
        assert_eq!(read.pds().as_deref(), leads_to, "{endpoint}");
        // Nor is anybody's set of permissions read from there.
        let document = solarpds_drisl::from_json(document.to_string().as_bytes()).unwrap();
        let host = crate::oauth::sets::host(&document, &ben.did);
        assert_eq!(
            host.map(|host| format!("https://{host}")).as_deref(),
            leads_to
        );
    }
    // Nor is one that is a domain looked up there, whatever it says that domain is.
    for did in [
        "did:web:127.0.0.1%3A2582",
        "did:web:localhost",
        "did:web:127.0.0.1",
    ] {
        assert!(here.who(did, false).is_err(), "{did}");
    }
    assert!(here.asked().is_empty());
}

#[test]
fn an_account_here_without_its_document_is_at_this_server() {
    let here = here(&[]);
    let ann = Person::new("ann", "one.test");
    hold(&here.app)
        .store()
        .create_account(&ann.did, &ann.key, now() * 1_000_000)
        .unwrap();
    let own = here.who(&ann.did, false).unwrap();
    assert_eq!(own.key, Some(ann.key.public()));
    assert_eq!(own.pds().as_deref(), Some("https://one.test"));
}

#[test]
fn a_document_is_gone_by_for_ten_minutes_and_for_one_by_who_wants_it_fresh() {
    let here = here(&[]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&here.world);
    let asked = |fresh: bool| {
        assert!(here.who(&ben.did, fresh).is_ok());
        here.asked().len()
    };
    assert_eq!(asked(false), 1);
    assert_eq!(asked(false), 0);
    assert_eq!(asked(true), 0);
    here.memory.skip_ms(AGAIN_MS + 1000);
    assert_eq!(asked(false), 0);
    assert_eq!(asked(true), 1);
    assert_eq!(asked(true), 0);
    here.memory.skip_ms(A_WHILE);
    assert_eq!(asked(false), 1);
}

#[test]
fn what_was_known_serves_for_a_day_when_it_cannot_be_had_again() {
    let here = here(&[]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&here.world);
    assert!(here.who(&ben.did, false).is_ok());
    here.world.make("plc.directory", Ill::Down);
    here.memory.skip_ms(A_WHILE);
    assert_eq!(
        here.who(&ben.did, false).unwrap().key,
        Some(ben.key.public())
    );
    assert!(here.signed(&ben.did, &ben, None).is_ok());
    // It does not say that something is wrong, though: that may be news.
    let new = ben.with_key(Curve::K256, 2);
    let bad = here.signed(&ben.did, &new, Some(0));
    assert!(matches!(bad, Err(Unsigned::NotNow(_))), "{bad:?}");
    here.memory.skip_ms(LASTS_MS);
    assert_eq!(not_now(here.who(&ben.did, false)), Some(503));

    // One whose document says that they are gone is gone at once.
    here.world.heal("plc.directory");
    here.memory.skip_ms(A_WHILE);
    assert!(here.who(&ben.did, false).is_ok());
    here.world.say(&ben.at(), 410, None, "");
    here.memory.skip_ms(A_WHILE);
    let gone = here.who(&ben.did, false);
    assert!(matches!(gone, Err(Unknown::Nobody)), "{gone:?}");
}

#[test]
fn a_signature_that_is_no_good_has_the_document_read_once_a_minute() {
    let here = here(&[]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&here.world);
    let forger = ben.with_key(Curve::K256, 3);
    let old = Some(now() - 60);
    let forged = |made| here.signed(&ben.did, &forger, made);
    // On the first contact it was read for this very signature, and that is
    // the one time it is read for one in this minute.
    assert!(matches!(forged(old), Err(Unsigned::Not)));
    assert_eq!(here.asked().len(), 1);
    std::thread::sleep(std::time::Duration::from_millis(5));
    for _ in 0..50 {
        assert!(matches!(forged(old), Err(Unsigned::Not)));
        // One that is newer than what is known, or does not say, may be good.
        assert!(matches!(forged(Some(now())), Err(Unsigned::NotNow(_))));
        assert!(matches!(forged(None), Err(Unsigned::NotNow(_))));
    }
    assert!(here.asked().is_empty());
    // The honest one is not held up by it.
    assert!(here.signed(&ben.did, &ben, None).is_ok());
    here.memory.skip_ms(AGAIN_MS);
    assert!(matches!(forged(None), Err(Unsigned::Not)));
    assert_eq!(here.asked().len(), 1);
}

/// How old a document may be that stands in for one that cannot be read just
/// now goes by whose doing that is. Where it is a crowd's, who has taken every
/// turn at the directory, it is an hour.
#[test]
fn what_was_known_serves_for_an_hour_in_a_crowd() {
    let here = here(&[]);
    let (ben, new) = (Person::new("ben", "two.test"), Person::new("new", "x.test"));
    ben.publish(&here.world);
    new.publish(&here.world);
    assert!(here.who(&ben.did, false).is_ok());
    here.memory.skip_ms(59 * 60 * 1000);
    here.asked();
    // Each of the two looks that follow waits five seconds for a turn.
    let slow = std::time::Duration::from_secs(13);
    here.world.make("plc.directory", Ill::Slow(slow));
    let here = &here;
    std::thread::scope(|scope| {
        for n in 0..4 {
            scope.spawn(move || {
                let nobody = Person::new(&format!("nobody{n}"), "none.test");
                let office = Office::new(&here.app, &here.memory, &here.notifier);
                let from = Some([198, 18, n / 2, 1].into());
                let mut errand = Errand::for_spaces(&here.memory, from);
                let did = Did::new(&nobody.did).unwrap();
                assert!(identity(office, &mut errand, did, false).is_err());
            });
        }
        crate::space_support::until("not every turn is taken", || {
            here.world.count_asked("https://plc.directory/") == 4
        });
        assert!(here.signed(&ben.did, &ben, None).is_ok());
        here.memory.skip_ms(2 * 60 * 1000);
        // From then on he is as one who was never heard of.
        let answer = |did: String| match here.who(&did, false) {
            Err(Unknown::NotNow(failure)) => (failure.status, failure.message.clone()),
            other => panic!("{other:?}"),
        };
        let (old, never) = (ben.did.clone(), new.did.clone());
        let old = scope.spawn(move || answer(old));
        let never = answer(never);
        assert_eq!(never.0, 503);
        assert_eq!(old.join().unwrap(), never);
        assert_eq!(here.asked().len(), 4);
    });
    here.world.heal("plc.directory");
    assert!(here.who(&ben.did, false).is_ok());
}

/// Whoever has used up what their own network may ask is told so, whatever is
/// known of whom they ask about and whatever else is the matter.
#[test]
fn whoever_has_used_up_their_own_look_ups_is_judged_by_no_old_document() {
    let here = here(&[]);
    let (ben, new) = (Person::new("ben", "two.test"), Person::new("new", "x.test"));
    ben.publish(&here.world);
    assert!(here.who(&ben.did, false).is_ok());
    here.memory.skip_ms(A_WHILE);
    for n in 0..300 {
        let nobody = Person::new(&format!("nobody{n}"), "none.test");
        assert_eq!(not_now(here.who(&nobody.did, false)), Some(503));
    }
    let answer = |did: &str| match here.who(did, false) {
        Err(Unknown::NotNow(failure)) => (failure.status, failure.error, failure.message.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(answer(&ben.did).0, 429);
    assert_eq!(answer(&ben.did), answer(&new.did));
    // The directory is down as well, which would be a reason for the old one.
    here.world.make("plc.directory", Ill::Down);
    assert_eq!(answer(&ben.did).0, 429);
    // Another network has its own, and is judged by what there is.
    let office = Office::new(&here.app, &here.memory, &here.notifier);
    let mut errand = Errand::for_spaces(&here.memory, Some([198, 18, 0, 1].into()));
    let did = Did::new(&ben.did).unwrap();
    assert!(identity(office, &mut errand, did, false).is_ok());
}

/// The services that apps name are found by the same documents, for as long. Each person's
/// apps may have three hundred looked up in five minutes.
#[test]
fn a_service_is_gone_by_for_ten_minutes_and_nobody_uses_up_the_look_ups_of_another() {
    let here = here(&[]);
    let view = Person::new("view", "view.test");
    view.publish(&here.world);
    let (one, other) = (
        Person::new("one", "one.test"),
        Person::new("other", "one.test"),
    );
    let ask = |who: &Person, did: &str| {
        let office = Office::new(&here.app, &here.memory, &here.notifier);
        let found = crate::respond::find_service(office, &who.did, &format!("{did}#atproto_pds"));
        found.map_err(|refused| refused.status)
    };
    let found = Ok("https://view.test".to_owned());
    for (later, asked) in [(0, 1), (A_WHILE - 60_000, 0), (60_000, 1)] {
        here.memory.skip_ms(later);
        assert_eq!(ask(&one, &view.did), found);
        assert_eq!(here.asked().len(), asked);
    }
    // If the document cannot be had again, the last there was serves.
    here.world.make("plc.directory", Ill::Down);
    here.memory.skip_ms(A_WHILE);
    assert_eq!(ask(&one, &view.did), found);
    here.world.heal("plc.directory");

    here.memory.skip_ms(A_WHILE);
    let nobody = |n: usize| Person::new(&format!("nobody{n}"), "none.test").did;
    for n in 0..300 {
        assert_eq!(ask(&one, &nobody(n)), Err(503), "{n}");
    }
    assert_eq!(here.asked().len(), 301);
    assert_eq!(ask(&one, &nobody(300)), Err(429));
    // Not for whoever has used up theirs, as with people.
    assert_eq!(ask(&one, &view.did), Err(429));
    assert!(here.asked().is_empty());
    assert_eq!(ask(&other, &view.did), found);
    assert_eq!(ask(&one, &view.did), found);
}

#[test]
fn a_look_that_found_no_turn_is_not_the_one_look_of_that_minute() {
    let here = here(&[]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&here.world);
    let (forger, old) = (ben.with_key(Curve::K256, 3), Some(now() - 60));
    assert!(here.signed(&ben.did, &ben, None).is_ok());
    // One network has had its share of turns.
    let refused = (0..400).find_map(|n| {
        let nobody = Person::new(&format!("nobody{n}"), "none.test");
        let failure = not_now(here.who(&nobody.did, false));
        failure.filter(|status| *status != 503)
    });
    assert_eq!(refused, Some(429));
    here.asked();
    let bad = here.signed(&ben.did, &forger, old);
    assert!(
        matches!(&bad, Err(Unsigned::NotNow(failure)) if failure.status == 429),
        "{bad:?}"
    );
    assert!(here.asked().is_empty());
    // Another has not, and the look is still to be had.
    let office = Office::new(&here.app, &here.memory, &here.notifier);
    let mut errand = Errand::for_spaces(&here.memory, Some([198, 18, 0, 1].into()));
    let did = Did::new(&ben.did).unwrap();
    let bad = signed(office, &mut errand, did, old, &|_| false);
    assert!(matches!(bad, Err(Unsigned::Not)), "{bad:?}");
    assert_eq!(here.asked(), [ben.at()]);
}

#[test]
fn what_a_document_says_is_taken_as_far_as_it_is_of_use() {
    let here = here(&[]);
    let ben = Person::new("ben", "two.test");
    let whole = ben.document();
    let with = |change: &dyn Fn(&mut Json)| {
        let mut document = whole.clone();
        change(&mut document);
        here.world.put(&ben.at(), document.to_string());
        here.memory.skip_ms(A_WHILE);
        here.who(&ben.did, false)
    };
    let service = |id: &str, at: &str| json!({"id": id, "type": "X", "serviceEndpoint": at});
    let of =
        |services: Json| with(&move |document| document["service"] = services.clone()).unwrap();

    // It has to be theirs.
    let others = with(&|document| document["id"] = "did:plc:other".into());
    assert!(matches!(others, Err(Unknown::Nobody)), "{others:?}");
    // It need not have a key, and then nothing is signed by them.
    let bare = with(&|document| document["verificationMethod"] = json!([])).unwrap();
    assert_eq!((bare.key.is_none(), bare.pds().is_some()), (true, true));
    let unsigned = here.signed(&ben.did, &ben, None);
    assert!(matches!(unsigned, Err(Unsigned::Nobody)), "{unsigned:?}");
    // A name may have the DID before it. The first of a name counts.
    let full = format!("{}#manager", ben.did);
    let services = of(json!([
        service("#other", "https://a.test"),
        service(&full, "https://b.test/xrpc"),
        service("#manager", "https://c.test"),
        service("did:plc:x#pds", "https://d.test"),
        service("nameless", "https://e.test"),
        {"id": "#none"},
        7,
    ]));
    let ids: Vec<_> = services.services.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["#other", "#manager", "#manager"]);
    assert_eq!(
        services.origin("#manager").as_deref(),
        Some("https://b.test")
    );
    assert_eq!((services.origin("#none"), services.pds()), (None, None));
    // However many there are, and however long, few are kept.
    let long = format!("https://{}.test", "a".repeat(600));
    assert!(of(json!([service("#a", &long)])).services.is_empty());
    let many: Vec<Json> = (0..100)
        .map(|n| service(&format!("#{n}"), "https://a.test"))
        .collect();
    assert_eq!(of(many.into()).services.len(), MOST_SERVICES);
    assert!(of(json!("none")).services.is_empty());
}

#[test]
fn an_address_is_gone_by_for_its_name_alone() {
    for (address, want) in [
        ("https://a.test", Some("https://a.test")),
        ("HTTPS://A.Test/", Some("https://a.test")),
        ("https://a.test:443/some/path", Some("https://a.test")),
        ("http://a.test", None),
        ("https://a.test:8443", None),
        ("https://user@a.test", None),
        ("https://a.test/?x=1", None),
        ("https://a.test/#x", None),
        ("https://a.test\\@b.test", None),
        ("https://localhost", None),
        ("https://127.0.0.1", None),
        ("https://[::1]", None),
        ("https://a.test ", None),
        ("https://", None),
        ("https:/", None),
        ("", None),
        ("\u{e9}ttps://a.test", None),
    ] {
        assert_eq!(origin(address).as_deref(), want, "{address}");
    }
}

#[test]
fn a_did_that_nobody_can_look_up_is_nobodys() {
    let here = here(&[]);
    for did in [
        "did:key:zQ3shjyJXUaRJC2GC43mX8aPrUhoTdoiongXhZjsdTzPKYZUM",
        "did:example:a",
    ] {
        let nobody = here.who(did, false);
        assert!(matches!(nobody, Err(Unknown::Nobody)), "{did}: {nobody:?}");
    }
    assert!(here.asked().is_empty());
    // One of the other kind there is has its document at its own server.
    let app = Person {
        did: "did:web:app.test".into(),
        ..Person::new("app", "app.test")
    };
    here.world.put(
        "https://app.test/.well-known/did.json",
        app.document().to_string(),
    );
    assert!(here.who(&app.did, false).is_ok());
    assert_eq!(here.asked(), ["https://app.test/.well-known/did.json"]);
}

#[test]
fn strangers_do_not_fill_the_memory_whatever_they_name() {
    let memory = SpaceMemory::new();
    let mut identities = hold(&memory.identities);
    let identity = Arc::new(Identity {
        key: None,
        services: Vec::new(),
    });
    for n in 0..3 * MOST as u64 {
        let did = format!("did:plc:{n}");
        assert!(identities.may_look_again(&did, n));
        assert!(!identities.may_look_again(&did, n));
        identities
            .known
            .keep(&did, Ok(identity.clone()), identity.size(), n);
    }
    assert_eq!(identities.again.len(), MOST);
    let found = |identities: &mut Identities, n: usize| {
        let found = identities
            .known
            .find(&format!("did:plc:{n}"), u64::MAX, 2_000);
        found.is_some()
    };
    assert!(!found(&mut identities, 0));
    assert!(found(&mut identities, 3 * MOST - 1));
    // One that came to nothing does not count.
    let last = format!("did:plc:{}", 3 * MOST - 1);
    identities.did_not_look(&last);
    assert!(identities.may_look_again(&last, 0));
}

#[path = "review31_truth_identities.rs"]
mod review31_truth_identities;
