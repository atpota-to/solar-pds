//! Services that this server was not told the address of: found by the document of their DID,
//! and asked there. A stand-in has the documents, and leads each address to a service on
//! this machine. That the real way out goes nowhere but where anyone could is tried in
//! `solarpds-fetch`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod review8_support;

use review8_support::{
    APPVIEW, Answer, DID, HOST, Reply, Seen, Server, Stand, call, connect, echo, json_answer, key,
    read_reply, sign_in, sign_in_as, start_within,
};
use serde_json::{Value, json};
use solarpds_fetch::Kept;
use solarpds_server::{Limits, Outside, Trouble, Wanted};
use solarpds_store::Store;
use solarpds_testkit::run::patience;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A service somebody runs, its DID and what is asked of it.
const FEEDS: &str = "did:web:feeds.example.com";
const FEEDS_DOCUMENT: &str = "https://feeds.example.com/.well-known/did.json";
const PLC: &str = "did:plc:ssssssssssssssssssssssss";
const PLC_DOCUMENT: &str = "https://plc.directory/did:plc:ssssssssssssssssssssssss";
const THING: &str = "com.example.getThing?a=b%20c";
/// Somebody else with an account here.
const OTHER: &str = "did:plc:qqqqqqqqqqqqqqqqqqqqqqqq";

/// The rest of the internet.
#[derive(Default)]
struct World {
    /// What is at each address.
    there: Mutex<HashMap<String, Result<Vec<u8>, Trouble>>>,
    /// Which addresses say nothing for now.
    hanging: Mutex<HashSet<String>>,
    freed: Condvar,
    /// Where on this machine each service is.
    leads: Mutex<HashMap<String, SocketAddr>>,
    /// What has been looked up, and where requests were passed on to.
    asked: Mutex<Vec<String>>,
    passed_on: Mutex<Vec<String>>,
}

impl World {
    /// Puts a document of `did` with these services at `at`.
    fn document(&self, at: &str, did: &str, services: &[(&str, &str)]) {
        self.put(at, Ok(document(did, services)));
    }

    fn put(&self, at: &str, what: Result<Vec<u8>, Trouble>) {
        self.there.lock().unwrap().insert(at.into(), what);
    }

    /// Has `origin` lead to `stand`.
    fn lead(&self, origin: &str, stand: &Stand) {
        let mut leads = self.leads.lock().unwrap();
        leads.insert(origin.into(), stand.address);
    }

    fn hang(&self, at: &str) {
        self.hanging.lock().unwrap().insert(at.into());
    }

    fn free(&self) {
        self.hanging.lock().unwrap().clear();
        self.freed.notify_all();
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    fn passed_on(&self) -> Vec<String> {
        std::mem::take(&mut self.passed_on.lock().unwrap())
    }
}

fn document(did: &str, services: &[(&str, &str)]) -> Vec<u8> {
    let service = |(id, endpoint): &(&str, &str)| json!({"id": id, "type": "Service", "serviceEndpoint": endpoint});
    let services: Vec<Value> = services.iter().map(service).collect();
    serde_json::to_vec(&json!({"id": did, "service": services})).unwrap()
}

/// The way the server is given to the [`World`].
struct Way(Arc<World>);

impl Outside for Way {
    fn get(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        assert_eq!(wanted, Wanted::Identity);
        self.0.asked.lock().unwrap().push(url.into());
        let hanging = self.0.hanging.lock().unwrap();
        let wait = until.saturating_duration_since(Instant::now());
        let hangs = |hanging: &mut HashSet<String>| hanging.contains(url);
        let (hanging, waited) = self
            .0
            .freed
            .wait_timeout_while(hanging, wait, hangs)
            .unwrap();
        drop(hanging);
        if waited.timed_out() {
            return Err(Trouble::Unreachable("no answer in time".into()));
        }
        let there = self.0.there.lock().unwrap();
        there.get(url).cloned().unwrap_or(Err(Trouble::Status(404)))
    }

    fn texts(&self, name: &str, _: Instant) -> Result<Vec<String>, Trouble> {
        panic!("{name} was looked up");
    }

    fn pass_on(
        &self,
        kept: &Kept,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        limits: &solarpds_fetch::Limits,
    ) -> Result<solarpds_fetch::Answer, solarpds_fetch::Error> {
        self.0.passed_on.lock().unwrap().push(url.into());
        assert!(limits.deadline.is_some());
        let slash = url["https://".len()..].find('/').unwrap() + "https://".len();
        let (origin, path) = url.split_at(slash);
        let leads = self.0.leads.lock().unwrap().get(origin).copied();
        let there = leads.unwrap_or_else(|| panic!("{origin} is nowhere"));
        let url = format!("http://{there}{path}");
        kept.request(method, &url, headers, body, limits)
    }
}

/// A server with an account, the services it was given and the rest of the internet.
fn start(name: &str, limits: Limits, services: &[(&str, String)]) -> (Server, Arc<World>) {
    start_with(name, limits, services, |_| {})
}

fn start_with(
    name: &str,
    limits: Limits,
    services: &[(&str, String)],
    first: impl FnOnce(&Store),
) -> (Server, Arc<World>) {
    let world = Arc::new(World::default());
    let way = Box::new(Way(world.clone()));
    let server = start_within(name, limits, services, Some(way), first);
    (server, world)
}

/// The same with a second account, and a token of each.
fn start_for_two(
    name: &str,
    limits: Limits,
    services: &[(&str, String)],
) -> (Server, Arc<World>, [String; 2]) {
    let mut password = String::new();
    let (server, world) = start_with(name, limits, services, |store| {
        store.create_account(OTHER, &key(), 1).unwrap();
        let account = store.account(OTHER).unwrap().unwrap();
        let made = store.create_app_password(&account, "phone", false, 1);
        password = made.unwrap();
    });
    let one = sign_in(&server, &server.password);
    let other = sign_in_as(&server, OTHER, &password);
    (server, world, [one, other])
}

/// Waits until `there` is so, for as long as anything here may take.
fn wait_until(there: impl Fn() -> bool) {
    let until = Instant::now() + patience();
    while !there() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(there());
}

/// The headers of a request with this token for this service.
fn to(token: &str, service: &str) -> String {
    format!("Authorization: Bearer {token}\r\natproto-proxy: {service}\r\n")
}

/// A service that says the same to everybody.
fn stand(answer: impl Fn(&Seen) -> Vec<u8> + Send + Sync + 'static) -> Stand {
    Stand::start(Arc::new(answer) as Answer)
}

/// The error of an answer, with what it says.
fn error(reply: &Reply) -> (u16, String, String) {
    let (status, name) = reply.error();
    let message = reply.json()["message"].as_str().unwrap().to_owned();
    (status, name, message)
}

#[test]
fn a_service_is_found_by_the_document_of_its_did() {
    for (did, at) in [(FEEDS, FEEDS_DOCUMENT), (PLC, PLC_DOCUMENT)] {
        let feeds = stand(echo);
        let (server, world) = start("found", Limits::default(), &[]);
        // As documents may have it: the DID before the name, and an address in any case, with
        // the port that goes without saying and a slash at its end.
        let full = format!("{did}#bsky_fg");
        let services = [
            ("#other", "https://other.example.com"),
            (&*full, "https://Feeds.example.com:443/"),
        ];
        world.document(at, did, &services);
        world.lead("https://feeds.example.com", &feeds);
        let auth = to(
            &sign_in(&server, &server.password),
            &format!("{did}#bsky_fg"),
        );

        let reply = call(&server, "GET", THING, &auth, "");
        assert_eq!(reply.status, 200, "{:?}", reply.json());
        assert_eq!(reply.json()["target"], format!("/xrpc/{THING}"));
        let policy = reply.header("content-security-policy");
        assert_eq!(policy, Some("default-src 'none'; sandbox"));
        let with_type = format!("{auth}Content-Type: application/json\r\n");
        let said = json!({"what": "that"}).to_string();
        let reply = call(&server, "POST", "com.example.doThing", &with_type, &said);
        assert_eq!(reply.json()["body"], json!(said));
        assert_eq!(call(&server, "HEAD", THING, &auth, "").status, 200);

        // Whoever answers can tell who asks and for what. It is the token that a service
        // which this server knows is sent, for the DID alone.
        let seen = feeds.seen();
        let lxms: Vec<_> = seen
            .iter()
            .map(|seen| seen.claims()["lxm"].clone())
            .collect();
        assert_eq!(
            lxms,
            [
                "com.example.getThing",
                "com.example.doThing",
                "com.example.getThing"
            ]
        );
        for seen in &seen {
            assert_eq!(
                (&seen.claims()["iss"], &seen.claims()["aud"]),
                (&json!(DID), &json!(did))
            );
            assert_eq!(seen.header("atproto-proxy"), None);
        }
        // It was looked up once, and each request went out by the way for such addresses.
        assert_eq!(world.asked(), [at]);
        let passed_on = world.passed_on();
        assert_eq!(passed_on.len(), 3);
        assert_eq!(
            passed_on[0],
            format!("https://feeds.example.com/xrpc/{THING}")
        );
    }
}

/// What the owner said of a service goes before what its document says, and none of the
/// services that are known without being told of is looked up.
#[test]
fn a_service_whose_address_is_known_is_never_looked_up() {
    let (given, found) = (stand(echo), stand(echo));
    let all = [
        "did:web:api.bsky.app#bsky_appview",
        "did:web:api.bsky.app#bsky_notif",
        "did:plc:ar7c4by46qjdydhdevvrndac#atproto_labeler",
        "did:web:feeds.example.com#bsky_fg",
    ];
    let services = all.map(|name| (name, given.url()));
    let (server, world) = start("found-given", Limits::default(), &services);
    let services = [
        ("#bsky_fg", "https://elsewhere.example.com"),
        ("#other", "https://elsewhere.example.com"),
    ];
    world.document(FEEDS_DOCUMENT, FEEDS, &services);
    world.lead("https://elsewhere.example.com", &found);
    let token = sign_in(&server, &server.password);
    for name in all {
        let reply = call(&server, "GET", THING, &to(&token, name), "");
        assert_eq!(reply.status, 200, "{name}");
    }
    assert_eq!((given.seen().len(), found.seen().len()), (all.len(), 0));
    assert!(world.asked().is_empty() && world.passed_on().is_empty());
    // Another service of that DID is another service.
    let other = to(&token, &format!("{FEEDS}#other"));
    assert_eq!(call(&server, "GET", THING, &other, "").status, 200);
    assert_eq!((given.seen().len(), found.seen().len()), (all.len(), 1));
    assert_eq!(world.asked(), [FEEDS_DOCUMENT]);
}

#[test]
fn what_cannot_be_found_is_said_and_nobody_is_asked() {
    let (server, world) = start("found-not", Limits::default(), &[]);
    let token = sign_in(&server, &server.password);
    let many: Vec<_> = (0..17).map(|n| format!("#s{n}")).collect();
    let mut services = vec![
        ("#plain", "http://feeds.example.com"),
        ("#port", "https://feeds.example.com:8443"),
        ("#number", "https://192.0.2.1"),
        ("#home", "https://nas"),
        ("#here", "https://PDS.test/"),
    ];
    world.document(FEEDS_DOCUMENT, FEEDS, &services);
    services = many
        .iter()
        .map(|id| (&**id, "https://a.example.com"))
        .collect();
    let at = |name: &str| format!("https://{name}.example.com/.well-known/did.json");
    world.document(&at("many"), "did:web:many.example.com", &services);
    world.document(
        &at("another"),
        FEEDS,
        &[("#bsky_fg", "https://a.example.com")],
    );
    world.put(&at("page"), Ok(b"<!doctype html>".to_vec()));
    world.put(&at("busy"), Err(Trouble::Status(503)));
    world.put(
        &at("away"),
        Err(Trouble::Unreachable("10.0.0.7 is at home".into())),
    );

    let no_did = "could not resolve proxy did";
    let no_url = "could not resolve proxy did service url";
    let how = "this server asks over TLS 1.3 only, on port 443, at public addresses, and does \
               not wait long";
    let not_asked = format!("{no_url}: {how}");
    let here = format!("{no_url}: it is at this server");
    let come_back = "a server this has to ask could not be reached: try again soon";
    let cannot = "a server this has to ask could not answer: try again soon";
    for (service, status, message) in [
        // Nobody has that DID, or this server has no way to look it up.
        ("did:web:nobody.example.com#bsky_fg", 400, no_did),
        ("did:plc:tttttttttttttttttttttttt#bsky_fg", 400, no_did),
        (
            "did:key:zQ3shokFTS3brHcDQrn82RUDfCZESWL1ZdCEJwekUDPQiYBme#x",
            400,
            no_did,
        ),
        ("did:web:another.example.com#bsky_fg", 400, no_did),
        ("did:web:page.example.com#bsky_fg", 400, no_did),
        // It has no such service. Names are gone by letter for letter.
        ("did:web:feeds.example.com#bsky_fg", 400, no_url),
        ("did:web:feeds.example.com#HERE", 400, no_url),
        ("did:web:many.example.com#s16", 400, no_url),
        // It has, where this server does not ask.
        ("did:web:feeds.example.com#plain", 400, &*not_asked),
        ("did:web:feeds.example.com#port", 400, &*not_asked),
        ("did:web:feeds.example.com#number", 400, &*not_asked),
        ("did:web:feeds.example.com#home", 400, &*not_asked),
        ("did:web:feeds.example.com#here", 400, &*here),
        // That cannot be said just now. What stands in the way is for the log.
        ("did:web:busy.example.com#bsky_fg", 503, cannot),
        ("did:web:away.example.com#bsky_fg", 503, come_back),
    ] {
        let reply = call(&server, "GET", THING, &to(&token, service), "");
        let name = if status == 400 {
            "InvalidRequest"
        } else {
            "ServiceUnavailable"
        };
        let want = (status, name.to_owned(), message.to_owned());
        assert_eq!(error(&reply), want, "{service}");
    }
    assert!(world.passed_on().is_empty());
    // The last that is kept of many is there.
    let many = stand(echo);
    world.lead("https://a.example.com", &many);
    let last = to(&token, "did:web:many.example.com#s15");
    assert_eq!(call(&server, "GET", THING, &last, "").status, 200);
}

/// The account's own document is in the store. A service it names is found there, unless
/// that is this server, which would otherwise ask itself by way of the router.
#[test]
fn a_service_of_an_account_here_is_found_in_the_store() {
    let feeds = stand(echo);
    let (server, world) = start_with("found-here", Limits::default(), &[], |store| {
        store.create_account(OTHER, &key(), 1).unwrap();
        let services = [
            ("#atproto_pds", "https://pds.test"),
            ("#bsky_fg", "https://feeds.example.com"),
        ];
        let document = solarpds_drisl::from_json(&document(OTHER, &services)).unwrap();
        let mut bytes = Vec::new();
        assert!(document.encode(&mut bytes));
        let handle = Some("other.test");
        store.set_identity(OTHER, handle, &bytes, 1).unwrap();
    });
    world.lead("https://feeds.example.com", &feeds);
    let token = sign_in(&server, &server.password);
    let ask = |id: &str| {
        let auth = to(&token, &format!("{OTHER}#{id}"));
        call(&server, "GET", THING, &auth, "")
    };
    assert_eq!(ask("bsky_fg").status, 200);
    assert_eq!(feeds.seen()[0].claims()["aud"], json!(OTHER));
    let (status, _, message) = error(&ask("atproto_pds"));
    assert_eq!(status, 400);
    assert!(message.ends_with("it is at this server"), "{message}");
    assert!(world.asked().is_empty());
}

/// Looking a service up is work for others, so whatever is refused here is refused first.
#[test]
fn nothing_is_looked_up_for_a_request_that_is_refused_here() {
    let (server, world) = start(
        "found-refused",
        Limits::default(),
        &[(APPVIEW, "https://a.test".into())],
    );
    let token = sign_in(&server, &server.password);
    let service = format!("{FEEDS}#bsky_fg");
    let named = format!("atproto-proxy: {service}\r\n");
    let auth = to(&token, &service);
    for (method, target, headers, want) in [
        ("GET", THING, &named, (401, "AuthMissing")),
        ("PUT", THING, &auth, (400, "InvalidRequest")),
        (
            "GET",
            "chat.bsky.convo.listConvos",
            &auth,
            (400, "InvalidToken"),
        ),
        (
            "GET",
            "COM.example.getThing",
            &auth,
            (400, "InvalidRequest"),
        ),
        (
            "GET",
            "app.bsky.feed.getFeed?feed=x",
            &auth,
            (400, "InvalidRequest"),
        ),
        (
            "GET",
            "com.atproto.server.getAccount",
            &auth,
            (501, "MethodNotImplemented"),
        ),
    ] {
        let (status, name) = call(&server, method, target, headers, "").error();
        assert_eq!((status, &*name), want, "{method} {target}");
        assert!(world.asked().is_empty(), "{method} {target}");
    }
    // A body is not waited for where nobody is found to send it to.
    let mut stream = connect(&server);
    write!(
        stream,
        "POST /xrpc/com.example.doThing HTTP/1.1\r\nHost: {HOST}\r\n{auth}Content-Length: 9\r\n\r\n"
    )
    .unwrap();
    let reply = read_reply(&mut stream, &mut Vec::new(), false);
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(world.asked(), [FEEDS_DOCUMENT]);
}

/// An app that is opened asks for many things at once. The first of them has the service
/// looked up, and the others wait for that and are not told that too much is going on.
#[test]
fn many_requests_at_once_have_a_service_looked_up_once() {
    for (did, at) in [(FEEDS, FEEDS_DOCUMENT), (PLC, PLC_DOCUMENT)] {
        let feeds = stand(echo);
        let (server, world) = start("found-once", Limits::default(), &[]);
        world.document(at, did, &[("#bsky_fg", "https://feeds.example.com")]);
        world.lead("https://feeds.example.com", &feeds);
        world.hang(at);
        let auth = to(
            &sign_in(&server, &server.password),
            &format!("{did}#bsky_fg"),
        );
        std::thread::scope(|scope| {
            for _ in 0..17 {
                scope.spawn(|| assert_eq!(call(&server, "GET", THING, &auth, "").status, 200));
            }
            // Long enough for all of them to be there.
            std::thread::sleep(Duration::from_millis(500));
            world.free();
        });
        assert_eq!(
            (feeds.seen().len(), world.asked()),
            (17, vec![at.to_owned()])
        );
    }
}

/// Somebody's app can name servers that never answer, as many as it likes. That is no reason
/// for the next person's service not to be found, nor for an app to be refused.
#[test]
fn servers_that_never_answer_hold_up_only_whoever_named_them() {
    let feeds = stand(echo);
    let (server, world, [one, next]) = start_for_two("found-hangs", Limits::default(), &[]);
    world.document(
        FEEDS_DOCUMENT,
        FEEDS,
        &[("#bsky_fg", "https://feeds.example.com")],
    );
    world.lead("https://feeds.example.com", &feeds);
    let (server, world, one) = (&server, &world, &one);
    std::thread::scope(|scope| {
        for n in 0..10 {
            world.hang(&format!("https://h{n}.example.com/.well-known/did.json"));
            scope.spawn(move || {
                let auth = to(one, &format!("did:web:h{n}.example.com#bsky_fg"));
                assert_ne!(call(server, "GET", THING, &auth, "").status, 200);
            });
        }
        wait_until(|| world.asked.lock().unwrap().len() >= 2);
        std::thread::sleep(Duration::from_millis(300));
        // One person has two such questions on their way, and no more.
        assert_eq!(world.asked().len(), 2);
        let auth = to(&next, &format!("{FEEDS}#bsky_fg"));
        assert_eq!(call(server, "GET", THING, &auth, "").status, 200);
        world.free();
    });
}

/// Nor do services that were looked up and then say nothing keep anybody from the others:
/// half of the turns are never theirs, and of their half one person's have all but one.
#[test]
fn services_that_were_looked_up_have_half_of_the_turns_at_most() {
    const SLOW: &str = "com.example.getSlowThing";
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let shut = gate.clone();
    let service = stand(move |seen| {
        if seen.target.ends_with(SLOW) {
            let open = shut.0.lock().unwrap();
            drop(shut.1.wait_timeout_while(open, patience(), |open| !*open));
        }
        echo(seen)
    });
    let limits = Limits {
        max_proxied: 8,
        proxy_wait: Duration::from_millis(300),
        ..Limits::default()
    };
    let known = [(APPVIEW, service.url())];
    let (server, world, [one, other]) = start_for_two("found-half", limits, &known);
    world.document(
        FEEDS_DOCUMENT,
        FEEDS,
        &[("#bsky_fg", "https://feeds.example.com")],
    );
    world.lead("https://feeds.example.com", &service);
    let found = format!("{FEEDS}#bsky_fg");
    let ask = |method: &str, auth: &str| call(&server, "GET", method, auth, "").status;
    std::thread::scope(|scope| {
        let hold = |auth: &str, how_many: usize| {
            let before = service.seen().len();
            for _ in 0..how_many {
                let auth = auth.to_owned();
                scope.spawn(move || assert_eq!(ask(SLOW, &auth), 200));
            }
            wait_until(|| service.seen().len() == before + how_many);
        };
        let (one, other) = (|named| to(&one, named), |named| to(&other, named));
        // What the services that are known have does not count against the others.
        hold(&one(APPVIEW), 3);
        hold(&one(&found), 3);
        let fourth = ask(THING, &one(&found));
        hold(&other(&found), 1);
        // Nor does it make room for those when it is given back.
        let known = [0; 3].map(|_| ask(THING, &one(APPVIEW)));
        let ninth = ask(THING, &other(&found));
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        assert_eq!((fourth, known, ninth), (503, [200; 3], 503));
    });
    // They are given back.
    for _ in 0..5 {
        assert_eq!(ask(THING, &to(&one, &found)), 200);
    }
}

/// Whoever waits for such a turn keeps the place of a connection meanwhile. So only so many
/// may, of one person's requests and of everybody's: the next is refused at once.
#[test]
fn only_so_many_wait_for_a_service_that_was_looked_up() {
    // How many connections there may be and how many requests are passed on at once, the
    // usual ones first; how many turns one person has of that, and how many may wait then:
    // of theirs, and in all.
    for (places, at_once, turns, waiting) in [(64, 8, 3, 16), (3, 2, 1, 1)] {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let shut = gate.clone();
        let service = stand(move |seen| {
            let open = shut.0.lock().unwrap();
            drop(shut.1.wait_timeout_while(open, patience(), |open| !*open));
            echo(seen)
        });
        let limits = Limits {
            max_connections: places,
            max_proxied: at_once,
            proxy_wait: 4 * patience(),
            ..Limits::default()
        };
        let (server, world, [one, other]) = start_for_two("found-waiting", limits, &[]);
        let there = ("#bsky_fg", "https://feeds.example.com");
        world.document(FEEDS_DOCUMENT, FEEDS, &[there]);
        world.lead("https://feeds.example.com", &service);
        let [one, other] = [one, other].map(|token| to(&token, &format!("{FEEDS}#bsky_fg")));
        let (told, answers) = std::sync::mpsc::channel();
        let (first, health) = std::thread::scope(|scope| {
            let ask = |auth: &str, how_many: usize| {
                for _ in 0..how_many {
                    let (auth, told, server) = (auth.to_owned(), told.clone(), &server);
                    scope.spawn(move || {
                        let reply = call(server, "GET", THING, &auth, "");
                        told.send(reply.status).unwrap();
                    });
                }
            };
            ask(&one, turns);
            wait_until(|| service.seen().len() == turns);
            // One more than may wait: another of theirs, or where that is all, another's.
            let of_all = places == 3;
            ask(&one, waiting + usize::from(!of_all));
            if of_all {
                std::thread::sleep(Duration::from_millis(500));
                ask(&other, 1);
            }
            let first = answers.recv_timeout(patience() / 2);
            let health = (!of_all).then(|| call(&server, "GET", "_health", "", "").status);
            *gate.0.lock().unwrap() = true;
            gate.1.notify_all();
            (first, health)
        });
        assert_eq!((first, health.unwrap_or(200)), (Ok(503), 200), "{places}");
        // Those that waited have their turn, and nothing is left behind.
        drop(told);
        assert_eq!(
            answers.iter().collect::<Vec<_>>(),
            vec![200; turns + waiting]
        );
        for auth in [&one, &other] {
            assert_eq!(call(&server, "GET", THING, auth, "").status, 200);
        }
    }
}

/// Whoever has waited in vain no longer counts as waiting. If one did, the next would be refused
/// at once here, where one may wait, and after a while nobody could wait at all.
#[test]
fn whoever_gives_up_waiting_leaves_room_for_the_next() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let shut = gate.clone();
    let service = stand(move |seen| {
        let open = shut.0.lock().unwrap();
        drop(shut.1.wait_timeout_while(open, patience(), |open| !*open));
        echo(seen)
    });
    let limits = Limits {
        max_connections: 4,
        max_proxied: 2,
        proxy_wait: Duration::from_millis(300),
        ..Limits::default()
    };
    let wait = limits.proxy_wait;
    let (server, world, [one, other]) = start_for_two("found-gives-up", limits, &[]);
    let there = ("#bsky_fg", "https://feeds.example.com");
    world.document(FEEDS_DOCUMENT, FEEDS, &[there]);
    world.lead("https://feeds.example.com", &service);
    let [one, other] = [one, other].map(|token| to(&token, &format!("{FEEDS}#bsky_fg")));
    std::thread::scope(|scope| {
        let holds = scope.spawn(|| call(&server, "GET", THING, &one, "").status);
        wait_until(|| service.seen().len() == 1);
        let waited = [&one, &other, &one, &other, &one].map(|auth| {
            let since = std::time::Instant::now();
            let reply = call(&server, "GET", THING, auth, "");
            (reply.status, since.elapsed() >= wait)
        });
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        assert_eq!(waited, [(503, true); 5]);
        assert_eq!(holds.join().unwrap(), 200);
    });
}

/// A known service may take as long as it likes over a long answer, so long as it goes on
/// at a pace. One that anybody may have put up has the time for one wait, for all of it.
#[test]
fn the_whole_answer_of_a_service_that_was_looked_up_is_there_in_time() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    const PIECES: usize = 8;
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::spawn(move || {
                review8_support::next_request(&mut stream).unwrap();
                let piece = vec![b' '; 64 * 1024];
                let length = PIECES * piece.len();
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n");
                let mut sent = stream.write_all(head.as_bytes());
                for _ in 0..PIECES {
                    std::thread::sleep(Duration::from_millis(500));
                    sent = sent.and_then(|()| stream.write_all(&piece));
                }
            });
        }
    });
    let limits = Limits {
        write: Duration::from_secs(2),
        ..Limits::default()
    };
    let services = [(APPVIEW, format!("http://{address}"))];
    let (server, world) = start("found-in-time", limits, &services);
    world.document(
        FEEDS_DOCUMENT,
        FEEDS,
        &[("#bsky_fg", "https://feeds.example.com")],
    );
    let mut leads = world.leads.lock().unwrap();
    leads.insert("https://feeds.example.com".into(), address);
    drop(leads);
    let token = sign_in(&server, &server.password);
    let known = call(&server, "GET", THING, &to(&token, APPVIEW), "");
    assert_eq!((known.status, known.body.len()), (200, PIECES * 64 * 1024));
    let found = to(&token, &format!("{FEEDS}#bsky_fg"));
    let late = call(&server, "GET", THING, &found, "").error();
    assert_eq!(late, (504, "UpstreamTimeout".into()));
}

/// An app that has the wrong idea of a service hears that from the service, in the words that
/// this server has for its own tokens. As with the services that are known, nothing is
/// put right on the way.
#[test]
fn what_a_service_says_of_its_token_is_passed_back() {
    let strict = stand(|_| {
        let body = br#"{"error":"ExpiredToken","message":"Token has expired"}"#;
        let answer = String::from_utf8(json_answer(401, body)).unwrap();
        let (first, rest) = answer.split_once("\r\n").unwrap();
        format!("{first}\r\nWWW-Authenticate: Bearer\r\n{rest}").into_bytes()
    });
    let (server, world) = start("found-strict", Limits::default(), &[]);
    world.document(
        FEEDS_DOCUMENT,
        FEEDS,
        &[("#bsky_fg", "https://feeds.example.com")],
    );
    world.lead("https://feeds.example.com", &strict);
    let auth = to(
        &sign_in(&server, &server.password),
        &format!("{FEEDS}#bsky_fg"),
    );
    let reply = call(&server, "GET", THING, &auth, "");
    assert_eq!(reply.error(), (401, "ExpiredToken".into()));
    assert_eq!(reply.header("www-authenticate"), None);
}

/// A custom feed through an AppView that this server was not told of: the feed's maker is
/// found where it always is, in the record that the known AppView has.
#[test]
fn a_custom_feed_goes_through_an_appview_that_was_looked_up() {
    let maker = |_: &Seen| {
        let record = json!({"value": {"did": "did:web:maker.example.com"}});
        json_answer(200, record.to_string().as_bytes())
    };
    let (known, found) = (stand(maker), stand(echo));
    let services = [(APPVIEW, known.url())];
    let (server, world) = start("found-feed", Limits::default(), &services);
    let service = ("#bsky_appview", "https://view.example.com");
    let at = "https://view.example.com/.well-known/did.json";
    world.document(at, "did:web:view.example.com", &[service]);
    world.lead("https://view.example.com", &found);
    let token = sign_in(&server, &server.password);
    let auth = to(&token, "did:web:view.example.com#bsky_appview");
    let feed = format!("app.bsky.feed.getFeed?feed=at://{PLC}/app.bsky.feed.generator/cats");
    assert_eq!(call(&server, "GET", &feed, &auth, "").status, 200);
    assert_eq!((known.seen().len(), found.seen().len()), (1, 1));
    let claims = found.seen()[0].claims();
    assert_eq!(claims["aud"], json!("did:web:maker.example.com"));
    assert_eq!(claims["lxm"], json!("app.bsky.feed.getFeedSkeleton"));
}
