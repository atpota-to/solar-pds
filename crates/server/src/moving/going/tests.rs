//! Whoever wants an account that is not theirs, at a door out: what they can ask for, and
//! that they do not get it. And the way as an honest tool goes it.
//!
//! What random wishes come to is in [`wishes`].

mod wishes;

use crate::identity::elsewhere;
use crate::moving::tests::known::{self, HANDLE, HERE, THERE, World, a_key, did_key, see};
use crate::oauth_support::{Reply, common, now};
use crate::space_support::send;
use crate::{App, Config, Limits, Outside, Trouble, Wanted};
use serde_json::{Value as Json, json};
use solarpds_drisl::{Value, from_json};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Before, Keys, RecordWrite, Seen, Terms};
use solarpds_testkit::plc::{Directory, How};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Instant;

const HOST: &str = "pds.example.com";
const WEB: &str = "did:web:me.test";
const WEB_DOCUMENT: &str = "https://me.test/.well-known/did.json";
const SIGN: &str = "com.atproto.identity.signPlcOperation";
const DEACTIVATE: &str = "com.atproto.server.deactivateAccount";
const RECOMMENDED: &str = "com.atproto.identity.getRecommendedDidCredentials";

/// The keys of the new server: for rotation, for the repo, and for spaces.
fn new_server() -> [String; 3] {
    [did_key(&a_key(60)), did_key(&a_key(61)), did_key(&p256(62))]
}

fn p256(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::P256, &[n; 32]).unwrap()
}

/// What the new server has a tool ask for.
fn wish() -> Json {
    let [rotation, signing, spaces] = new_server();
    json!({
        "rotationKeys": [rotation],
        "alsoKnownAs": [format!("at://{HANDLE}")],
        "verificationMethods": {"atproto": signing, "atproto_kem": spaces},
        "services": {"atproto_pds": {
            "type": "AtprotoPersonalDataServer",
            "endpoint": THERE,
        }},
    })
}

/// The same with something else at one place, or with nothing there for `null`.
fn wish_but(at: &str, what: Json) -> Json {
    let mut wish = wish();
    *wish.pointer_mut(at).unwrap() = what;
    wish
}

fn ask(at: SocketAddr, method: &str, name: &str, token: &str, body: &Json) -> Reply {
    let mut headers = String::from("Content-Type: application/json\r\n");
    if !token.is_empty() {
        headers += &format!("Authorization: Bearer {token}\r\n");
    }
    let body = match body {
        Json::Null => String::new(),
        body => body.to_string(),
    };
    send(at, HOST, method, &format!("/xrpc/{name}"), &headers, &body)
}

fn sign(at: SocketAddr, token: &str, code: &str, wish: &Json) -> Reply {
    let mut body = wish.clone();
    body["token"] = code.into();
    ask(at, "POST", SIGN, token, &body)
}

/// Something that a test does while the directory is asked.
type Meanwhile = Arc<Mutex<Option<Box<dyn FnOnce(&Directory) + Send>>>>;

/// The host of a `did:web`, with the document that is there now.
#[derive(Clone, Default)]
struct Web(Arc<Mutex<Vec<u8>>>);

impl Outside for Web {
    fn get(&self, url: &str, _: Wanted, _: Instant) -> Result<Vec<u8>, Trouble> {
        assert_eq!(url, WEB_DOCUMENT);
        Ok(self.0.lock().unwrap().clone())
    }

    fn texts(&self, _: &str, _: Instant) -> Result<Vec<String>, Trouble> {
        Err(Trouble::Unreachable("no names here".into()))
    }
}

/// Has a server run by the store of an account.
fn serve(world: &World, directory: &Directory, web: &Web) -> SocketAddr {
    let config = Config {
        hostname: HOST.into(),
    };
    let mut app = App::new(world.another(), config).unwrap();
    app.set_plc(&directory.url).unwrap();
    assert!(app.set_outside(Box::new(web.clone())));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || crate::serve(listener, app, Limits::default()));
    address
}

/// A server with an account that a door out can be opened for, and the directory.
struct Home {
    world: World,
    directory: Directory,
    meanwhile: Meanwhile,
    web: Web,
    address: SocketAddr,
    /// The time that doors are opened at: the clock's, or that of what is in the store.
    now: u64,
}

impl Home {
    fn new(name: &str) -> Home {
        let world = World::new(&format!("going-{name}"));
        let meanwhile = Meanwhile::default();
        let slot = meanwhile.clone();
        let directory = Directory::start_with(move |directory, _| {
            let act = slot.lock().unwrap().take();
            if let Some(act) = act {
                act(directory);
            }
            How::Usual
        });
        for op in world.ledger.log(&world.did) {
            directory.take(&world.did, &op);
        }
        let web = Web::default();
        let address = serve(&world, &directory, &web);
        Home {
            world,
            directory,
            meanwhile,
            web,
            address,
            now: known::NOW.max(now() * 1_000_000),
        }
    }

    fn did(&self) -> &str {
        &self.world.did
    }

    fn terms(&self) -> Terms {
        Terms {
            directory: self.directory.url.clone(),
            ..known::way_out()
        }
    }

    /// Opens a door, or says something else of the one that is open, and gives the pass if
    /// there is a new one.
    fn open_as(&self, terms: &Terms) -> Option<String> {
        let store = &self.world.store;
        let seen = see(self.did(), &self.directory.log(self.did()));
        let opened = store.open_door(&self.before(), &seen, terms, None, false, self.now);
        opened.unwrap().1
    }

    /// Opens a door as it mostly is, and signs in at it.
    fn enter(&self) -> String {
        self.enter_as(&self.terms())
    }

    fn enter_as(&self, terms: &Terms) -> String {
        self.sign_in(&self.open_as(terms).unwrap())
    }

    fn sign_in(&self, pass: &str) -> String {
        let reply = self.try_password(pass);
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()["accessJwt"].as_str().unwrap().to_owned()
    }

    fn try_password(&self, password: &str) -> Reply {
        self.try_as(self.did(), password)
    }

    fn try_as(&self, who: &str, password: &str) -> Reply {
        let body = json!({"identifier": who, "password": password});
        self.ask("POST", "com.atproto.server.createSession", "", &body)
    }

    fn code(&self) -> String {
        self.world
            .store
            .new_door_code(self.did(), self.now)
            .unwrap()
    }

    fn ask(&self, method: &str, name: &str, token: &str, body: &Json) -> Reply {
        ask(self.address, method, name, token, body)
    }

    fn post(&self, name: &str, token: &str, body: &Json) -> Reply {
        self.ask("POST", name, token, body)
    }

    /// Asks for a signature.
    fn sign(&self, token: &str, code: &str, wish: &Json) -> Reply {
        sign(self.address, token, code, wish)
    }

    /// The same where it has to be given: the operation.
    fn signed(&self, token: &str, code: &str, wish: &Json) -> Value {
        let reply = self.sign(token, code, wish);
        assert_eq!(reply.status, 200, "{}", reply.text());
        from_json(reply.json()["operation"].to_string().as_bytes()).unwrap()
    }

    fn before(&self) -> Box<Before> {
        self.world.before()
    }

    fn state(&self) -> State {
        self.directory.state(self.did())
    }

    /// Has something be done the next time that the directory is asked.
    fn meanwhile(&self, act: impl FnOnce(&Directory) + Send + 'static) {
        *self.meanwhile.lock().unwrap() = Some(Box::new(act));
    }

    /// Nothing was signed, and the code is as good as it was.
    fn is_untouched(&self) {
        let before = self.before();
        assert!(before.operation.is_none());
        assert!(!before.door.is_some_and(|door| door.code_used));
        assert!(self.world.is_active());
    }

    /// This is refused with these words, and nothing came of it.
    fn is_refused(&self, reply: &Reply, words: &str) {
        assert_eq!(reply.status, 400, "{}", reply.text());
        let said = reply.json()["message"].as_str().unwrap().to_owned();
        assert!(said.contains(words), "{said}");
        self.is_untouched();
    }
}

#[test]
fn an_honest_tool_gets_an_operation_that_has_the_account_leave() {
    let home = Home::new("honest");
    let was = home.state();
    let token = home.enter();
    let asked = home.post(
        "com.atproto.identity.requestPlcOperationSignature",
        &token,
        &Json::Null,
    );
    assert_eq!((asked.status, asked.body.as_slice()), (200, &b""[..]));
    let events = home.world.events();
    let operation = home.signed(&token, &home.code(), &wish());

    // It is on the disk, the account is inactive, and the relays are told.
    let kept = home.before().operation.unwrap();
    assert_eq!(Value::decode(kept.signed.bytes()).unwrap(), operation);
    assert!(!home.world.is_active());
    assert_eq!(home.world.events(), events + 1);
    assert!(home.before().door.unwrap().code_used);

    // The directory takes it, and it says what it should.
    home.directory.take(home.did(), &operation);
    let [rotation, signing, spaces] = new_server();
    let is = home.state();
    assert_eq!(is.rotation_keys, [did_key(&home.world.owner), rotation]);
    assert_eq!(is.pds(), Some(THERE));
    assert_eq!(is.handle(), Some(HANDLE));
    let methods = [("atproto", signing), ("atproto_kem", spaces)];
    let methods = methods.map(|(name, key)| (name.to_owned(), key));
    assert_eq!(is.verification_methods, methods);
    assert_eq!(is.also_known_as, was.also_known_as);

    let done = home.post(DEACTIVATE, &token, &json!({}));
    assert_eq!((done.status, done.body.as_slice()), (200, &b""[..]));
    let before = home.before();
    assert!(before.operation.is_none() && before.door.is_none());
    assert!(!home.world.is_active());
    // The owner's key can have it back.
    let back = known::follow(
        &home.directory.log(home.did())[..1],
        &home.world.owner,
        &was,
    );
    home.directory.take(home.did(), &back);
}

#[test]
fn no_other_server_is_signed_for_than_the_one_the_door_leads_to() {
    let home = Home::new("endpoint");
    let token = home.enter();
    let code = home.code();
    let endpoint = "/services/atproto_pds/endpoint";
    for other in [
        "https://evil.example",
        "http://new.example.net",
        "https://new.example.net.evil.example",
        "https://new.example.net@evil.example",
        "https://new.example.net:8443",
        "https://new.example.net/pds",
        "https://new.example.net?",
        "https://new.example.net ",
        "new.example.net",
        "",
    ] {
        let reply = home.sign(&token, &code, &wish_but(endpoint, other.into()));
        home.is_refused(&reply, "this door leads to https://new.example.net, and");
        home.is_refused(&reply, "--address-in-did");
        // Nobody is given a line to copy that a stranger wrote a part of.
        let said = reply.json()["message"].as_str().unwrap().to_owned();
        let lines = Vec::from_iter(said.split('`').skip(1).step_by(2));
        let line = "solarpds let-out ... --to https://new.example.net --address-in-did";
        assert_eq!(lines, [line]);
    }
    // Whoever only wants another key in it hears how that is done.
    let reply = home.sign(&token, &code, &wish_but(endpoint, HERE.into()));
    home.is_refused(&reply, "solarpds plc change ... --recovery-key");
    let kind = wish_but("/services/atproto_pds/type", "AtprotoLabeler".into());
    home.is_refused(&home.sign(&token, &code, &kind), "as AtprotoLabeler");
    for nonsense in [json!(7), json!({"atproto_pds": THERE}), json!([])] {
        let reply = home.sign(&token, &code, &wish_but("/services", nonsense));
        home.is_refused(&reply, "services");
    }
    // The same address written another way is good, and is written so.
    let same = "https://New.Example.net/";
    let operation = home.signed(&token, &code, &wish_but(endpoint, same.into()));
    home.directory.take(home.did(), &operation);
    assert_eq!(home.state().pds(), Some(same));
}

#[test]
fn no_key_of_this_server_goes_along() {
    let home = Home::new("ours");
    let (token, code) = (home.enter(), home.code());
    let was = home.state();
    let method = |name: &str| {
        let mut methods = was.verification_methods.iter();
        methods.find(|(there, _)| there == name).unwrap().1.clone()
    };
    let (signing, spaces) = (method("atproto"), method("atproto_kem"));
    let ours = did_key(&home.world.ours);
    let waiting = home.world.store.next_keys_or_new(home.did()).unwrap();
    let waiting = waiting.signing.public().to_did_key();
    let atproto = "/verificationMethods/atproto";
    for key in [&signing, &ours, &waiting, &spaces] {
        let reply = home.sign(&token, &code, &wish_but(atproto, key.as_str().into()));
        home.is_refused(&reply, "does not name the key that the new server has");
        let owner = did_key(&home.world.owner);
        let [new, ..] = new_server();
        for keys in [json!([key]), json!([owner, key, new]), json!([new, key])] {
            let reply = home.sign(&token, &code, &wish_but("/rotationKeys", keys));
            home.is_refused(&reply, "which is this server's");
        }
    }
    let none = wish_but("/verificationMethods", json!({}));
    let reply = home.sign(&token, &code, &none);
    home.is_refused(&reply, "getRecommendedDidCredentials");
    let nonsense = wish_but(atproto, "did:key:zNotAKey".into());
    let reply = home.sign(&token, &code, &nonsense);
    home.is_refused(&reply, "no key that is known here");

    // The key for spaces that a tool only copied is left out, and is no reason to stop.
    let copied = wish_but("/verificationMethods/atproto_kem", spaces.as_str().into());
    let operation = home.signed(&token, &code, &copied);
    home.directory.take(home.did(), &operation);
    let said = home.state().operation(None);
    for key in [signing, spaces, ours, waiting] {
        assert!(!format!("{said:?}").contains(&key), "{key}");
    }
}

#[test]
fn a_rotation_key_of_the_owners_is_neither_lost_nor_passed() {
    let home = Home::new("owner");
    let (token, code) = (home.enter(), home.code());
    let owner = did_key(&home.world.owner);
    let keys = |of: &[u8]| Vec::from_iter(of.iter().map(|n| did_key(&a_key(*n))));
    let asks = |keys: Vec<String>| wish_but("/rotationKeys", json!(keys));

    let reply = home.sign(&token, &code, &asks(keys(&[60, 71, 72, 73])));
    home.is_refused(&reply, "adds 4 rotation keys, and 3 at most");
    let reply = home.sign(&token, &code, &asks(vec!["did:key:zNotAKey".into()]));
    home.is_refused(&reply, "no key that is known here");
    // A hostile tool leaves the owner's out, puts its own first, and names one twice.
    let mut hostile = keys(&[71, 60, 71]);
    let operation = home.signed(&token, &code, &asks(hostile.clone()));
    hostile.pop();
    home.directory.take(home.did(), &operation);
    assert_eq!(home.state().rotation_keys[0], owner);
    assert_eq!(home.state().rotation_keys[1..], hostile);
}

#[test]
fn a_handle_is_the_one_that_the_owner_gave_or_else_the_tools() {
    let home = Home::new("handle");
    let given = Terms {
        handle: Some("me.new.example.net".into()),
        ..home.terms()
    };
    let (token, code) = (home.enter_as(&given), home.code());
    let reply = home.sign(&token, &code, &wish());
    home.is_refused(&reply, "this door is for me.new.example.net");
    home.is_refused(&reply, &format!("--handle {HANDLE}"));
    // With none in the request, or the same in other letters, it is that one.
    let names = json!(["https://me.example.org", "at://ME.new.example.net"]);
    let operation = home.signed(&token, &code, &wish_but("/alsoKnownAs", names));
    home.directory.take(home.did(), &operation);
    // The other name in the request is none that the DID had.
    assert_eq!(home.state().also_known_as, ["at://me.new.example.net"]);
}

#[test]
fn a_tools_handle_is_taken_where_the_owner_gave_none_if_it_is_one() {
    for (asked, comes) in [
        (json!(["at://me.new.example.net"]), "me.new.example.net"),
        (json!(["at://not a handle"]), HANDLE),
        (json!([]), HANDLE),
        (json!(null), HANDLE),
    ] {
        let home = Home::new("tools-handle");
        let none = Terms {
            handle: None,
            ..home.terms()
        };
        let (token, code) = (home.enter_as(&none), home.code());
        let operation = home.signed(&token, &code, &wish_but("/alsoKnownAs", asked));
        home.directory.take(home.did(), &operation);
        assert_eq!(home.state().handle(), Some(comes));
    }
}

#[test]
fn nothing_is_signed_without_the_code_that_was_made_last_for_this_door() {
    let (home, other) = (Home::new("code"), Home::new("code-of-another"));
    let another_code = {
        other.enter();
        other.code()
    };
    let pass = home.open_as(&home.terms()).unwrap();
    let account = home.world.account();
    let app = home
        .world
        .store
        .create_app_password(&account, "app", true, home.now);
    let app = app.unwrap();
    let token = home.sign_in(&pass);
    let is_wrong = |code: &str| {
        let reply = home.sign(&token, code, &wish());
        assert_eq!(reply.json()["error"], "InvalidToken", "{code}");
        home.is_refused(&reply, "solarpds let-out ... --code");
    };
    // While none was made, and then for all that is not it.
    is_wrong("");
    is_wrong(&another_code);
    let first = home.code();
    let code = home.code();
    for wrong in [
        "",
        " ",
        &first,
        &another_code,
        &pass,
        &app,
        &code[1..],
        &code.replace('-', ""),
        &format!("{code}-{code}"),
    ] {
        is_wrong(wrong);
    }
    for no_code in [json!(null), json!(7), json!([code])] {
        let mut body = wish();
        body["token"] = no_code;
        let reply = home.post(SIGN, &token, &body);
        assert_eq!(reply.json()["error"], "InvalidToken");
        home.is_refused(&reply, "the request has no code");
    }
    // The code of a door that was closed is none at the next one.
    home.world.store.close_door(&home.before(), false).unwrap();
    let late = home.sign(&token, &code, &wish());
    assert_eq!(late.json()["error"], "InvalidToken");
    let again = home.enter();
    let reply = home.sign(&again, &code, &wish());
    home.is_refused(&reply, "solarpds let-out ... --code");
    // Nor is the session from before.
    let new = home.code();
    let late = home.sign(&token, &new, &wish());
    assert_eq!(late.status, 400);
    home.is_untouched();
    // As a person types it.
    home.signed(&again, &format!(" {} ", new.to_uppercase()), &wish());
}

#[test]
fn whoever_has_the_code_alone_or_the_pass_alone_has_nothing() {
    let home = Home::new("alone");
    let pass = home.open_as(&home.terms()).unwrap();
    let code = home.code();
    let account = home.world.account();
    let app = home
        .world
        .store
        .create_app_password(&account, "app", true, home.now);
    let app = home.sign_in(&app.unwrap());
    // The code opens nothing, and is good at no session but the door's.
    assert_eq!(home.try_password(&code).status, 401);
    for token in ["", app.as_str()] {
        let reply = home.sign(token, &code, &wish());
        assert_eq!(reply.status, 501, "{}", reply.text());
        for name in [DEACTIVATE, SIGN] {
            assert_eq!(home.post(name, token, &json!({})).status, 501);
        }
    }
    // The pass signs in, and gets nobody a token but to make the account at one server.
    let token = home.sign_in(&pass);
    let auth = "com.atproto.server.getServiceAuth";
    let make = "lxm=com.atproto.server.createAccount";
    for (query, status) in [
        (format!("aud=did:web:evil.example&{make}"), 403),
        (format!("aud=did:web:new.example.net%23pds&{make}"), 403),
        ("aud=did:web:new.example.net".into(), 403),
        (
            "aud=did:web:new.example.net&lxm=app.bsky.feed.getTimeline".into(),
            403,
        ),
        (format!("aud=did:web:new.example.net&{make}"), 200),
    ] {
        let reply = home.ask("GET", &format!("{auth}?{query}"), &token, &Json::Null);
        assert_eq!(reply.status, status, "{query}: {}", reply.text());
    }
    let record = json!({
        "repo": home.did(),
        "collection": "app.bsky.feed.post",
        "record": {"text": "I was here", "createdAt": "2026-12-26T00:00:00Z"},
    });
    let reply = home.post("com.atproto.repo.createRecord", &token, &record);
    assert_eq!(reply.status, 403);
    // And it does not have the account go by saying that it has.
    let reply = home.post(DEACTIVATE, &token, &json!({}));
    home.is_refused(&reply, "still names this server");
}

#[test]
fn a_code_is_good_for_one_operation_and_for_that_again() {
    let home = Home::new("once");
    let (token, code) = (home.enter(), home.code());
    let operation = home.signed(&token, &code, &wish());
    // The answer was lost, and the tool asks again.
    assert_eq!(home.signed(&token, &code, &wish()), operation);
    let is_kept = || {
        let kept = home.before().operation.unwrap();
        assert_eq!(Value::decode(kept.signed.bytes()).unwrap(), operation);
        assert!(!home.world.is_active());
    };
    let mut changed = [
        wish_but("/rotationKeys", json!([did_key(&a_key(71))])),
        wish_but("/verificationMethods/atproto", did_key(&a_key(72)).into()),
        wish_but(
            "/verificationMethods/atproto_kem",
            json!(did_key(&p256(73))),
        ),
    ];
    changed[2]["services"]["atproto_pds"]["endpoint"] = json!("https://new.example.net/");
    for other in &changed {
        let reply = home.sign(&token, &code, other);
        assert_eq!(reply.json()["error"], "InvalidToken", "{}", reply.text());
        is_kept();
    }
    // A new code is good for the same operation, and for no second one: whoever sends
    // first would win.
    let new = home.code();
    for other in &changed {
        let reply = home.sign(&token, &new, other);
        assert_eq!(reply.status, 400);
        assert!(reply.text().contains("let-out"), "{}", reply.text());
        is_kept();
    }
    assert_eq!(home.sign(&token, &code, &wish()).status, 400);
    assert_eq!(home.signed(&token, &new, &wish()), operation);

    // What the owner says of the door meanwhile does not make another either.
    home.open_as(&Terms {
        handle: Some("other.example.org".into()),
        ..home.terms()
    });
    let names = json!(["at://other.example.org"]);
    let reply = home.sign(&token, &new, &wish_but("/alsoKnownAs", names));
    assert_eq!(reply.status, 400);
    is_kept();
}

#[test]
fn of_two_wishes_at_once_one_is_signed() {
    let home = Home::new("two");
    for round in 0..4 {
        let (token, code) = (home.enter(), home.code());
        let other = wish_but("/rotationKeys", json!([did_key(&a_key(71))]));
        let is_same = round % 2 == 0;
        let wishes = [wish(), if is_same { wish() } else { other }];
        let start = Barrier::new(2);
        let replies = std::thread::scope(|scope| {
            let ask = |wish| {
                let (at, token, code, start) = (home.address, &token, &code, &start);
                scope.spawn(move || {
                    start.wait();
                    sign(at, token, code, wish)
                })
            };
            let both = [ask(&wishes[0]), ask(&wishes[1])];
            both.map(|one| one.join().unwrap())
        });
        let good = Vec::from_iter(replies.iter().filter(|reply| reply.status == 200));
        assert_eq!(good.len(), if is_same { 2 } else { 1 });
        for reply in &good {
            assert_eq!(reply.text(), good[0].text());
        }
        // It is taken back, and the next round has a door of its own.
        let kept = home.before().operation.unwrap();
        let log = home.directory.log(home.did());
        let undone = known::follow(&log, &home.world.ours, &home.state());
        assert_ne!(Value::decode(kept.signed.bytes()).unwrap(), undone);
        home.directory.take(home.did(), &undone);
        let seen = see(home.did(), &home.directory.log(home.did()));
        let store = &home.world.store;
        store
            .settle(&home.before(), &seen, false, home.now)
            .unwrap();
        home.is_untouched();
    }
}

#[test]
fn a_door_that_is_over_stays_so_when_the_clock_goes_back() {
    let home = Home::new("clock");
    let (token, code) = (home.enter(), home.code());
    // Something was written after the door's end, by the clock as it was then.
    let end = home.before().door.unwrap().end;
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "late",
        record: &common::record_bytes("after the end"),
    };
    home.world
        .store
        .write(home.did(), &[write], end + 1)
        .unwrap();
    let reply = home.sign(&token, &code, &wish());
    assert_eq!(reply.json()["error"], "InvalidToken", "{}", reply.text());
    assert!(home.before().operation.is_none());
}

#[test]
fn a_door_that_changes_while_the_directory_is_asked_is_looked_at_anew() {
    // Closed: nothing is signed.
    let home = Home::new("closed-meanwhile");
    let (token, code) = (home.enter(), home.code());
    let (store, did) = (home.world.another(), home.did().to_owned());
    home.meanwhile(move |_| {
        store
            .close_door(&store.before(&did).unwrap(), false)
            .unwrap()
    });
    let reply = home.sign(&token, &code, &wish());
    assert_eq!(reply.status, 400, "{}", reply.text());
    home.is_untouched();

    // For another handle: what is signed is by what is said of it now.
    let home = Home::new("changed-meanwhile");
    let (token, code) = (home.enter(), home.code());
    let (store, did) = (home.world.another(), home.did().to_owned());
    let (at, terms) = (home.now, home.terms());
    let log = home.directory.log(home.did());
    home.meanwhile(move |_| {
        let terms = Terms {
            handle: Some("other.example.org".into()),
            ..terms
        };
        let before = store.before(&did).unwrap();
        let opened = store.open_door(&before, &see(&did, &log), &terms, None, false, at);
        assert!(opened.unwrap().1.is_none());
    });
    let reply = home.sign(&token, &code, &wish());
    home.is_refused(&reply, "this door is for other.example.org");
}

#[test]
fn a_directory_that_holds_something_back_or_shows_another_gets_nothing_signed() {
    // The DID was changed, and this server knows it. The directory gives what was before.
    let home = Home::new("behind");
    let first = home.directory.log(home.did());
    let (token, code) = (home.enter(), home.code());
    let named = known::follow(&first, &home.world.owner, &{
        let mut state = home.state();
        state.also_known_as.push("https://me.example.org".into());
        state
    });
    let whole = [first[0].clone(), named];
    let store = &home.world.store;
    store.heard(home.did(), &see(home.did(), &whole)).unwrap();
    let reply = home.sign(&token, &code, &wish());
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert!(reply.header("retry-after").is_some());
    home.is_untouched();
    // With all of it there the name that came is kept.
    home.directory.take(home.did(), &whole[1]);
    let operation = home.signed(&token, &code, &wish());
    home.directory.take(home.did(), &operation);
    assert_eq!(home.state().also_known_as[1], "https://me.example.org");
}

#[test]
fn an_account_that_is_somewhere_else_by_now_is_not_signed_for() {
    let home = Home::new("elsewhere");
    let (token, code) = (home.enter(), home.code());
    let log = home.directory.log(home.did());
    let mut state = home.state();
    known::away(&mut state);
    let gone = known::follow(&log, &home.world.owner, &state);
    home.directory.take(home.did(), &gone);
    let reply = home.sign(&token, &code, &wish());
    home.is_refused(&reply, "at another by now");
    // This server's key was taken out, and the rest is as it was.
    let home = Home::new("key-gone");
    let (token, code) = (home.enter(), home.code());
    let log = home.directory.log(home.did());
    let mut state = home.state();
    state.rotation_keys.pop();
    let without = known::follow(&log, &home.world.owner, &state);
    home.directory.take(home.did(), &without);
    let reply = home.sign(&token, &code, &wish());
    home.is_refused(&reply, "lists no rotation key of this server's");
    // Nobody is above this server any more, who could have it back.
    let home = Home::new("nobody-above");
    let (token, code) = (home.enter(), home.code());
    let log = home.directory.log(home.did());
    let mut state = home.state();
    state.rotation_keys.remove(0);
    let alone = known::follow(&log, &home.world.owner, &state);
    home.directory.take(home.did(), &alone);
    let reply = home.sign(&token, &code, &wish());
    home.is_refused(&reply, "no rotation key above this server's");
}

#[test]
fn a_directory_that_does_not_answer_is_a_reason_to_wait() {
    let home = Home::new("silent");
    let nowhere = Terms {
        directory: "http://127.0.0.1:1".into(),
        ..home.terms()
    };
    let (token, code) = (home.enter_as(&nowhere), home.code());
    let replies = [
        home.sign(&token, &code, &wish()),
        home.ask("GET", RECOMMENDED, &token, &Json::Null),
        home.post(DEACTIVATE, &token, &json!({})),
    ];
    for reply in replies {
        assert_eq!(reply.status, 503, "{}", reply.text());
        assert!(reply.header("retry-after").is_some());
    }
    home.is_untouched();
}

#[test]
fn blobs_that_are_missing_are_counted_before_the_code_is_used() {
    let home = Home::new("missing");
    let picture = solarpds_drisl::Cid::of_raw(b"a picture");
    let record = json!({
        "$type": "app.bsky.feed.post",
        "text": "look",
        "picture": {
            "$type": "blob",
            "ref": {"$link": picture.to_string()},
            "mimeType": "image/png",
            "size": 9,
        },
    });
    let record = from_json(record.to_string().as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(record.encode(&mut bytes));
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "picture",
        record: &bytes,
    };
    let account = home.world.account();
    let store = &home.world.store;
    let bytes = &mut &b"a picture"[..];
    store
        .upload_blob(&account, bytes, "image/png", home.now)
        .unwrap();
    store.write(home.did(), &[write], home.now).unwrap();
    // As after a move here that could not copy it.
    let behind = rusqlite::Connection::open(home.world.path()).unwrap();
    behind.execute("DELETE FROM blob", []).unwrap();
    assert_eq!(store.missing_blobs(&account).unwrap(), [picture]);
    let (token, code) = (home.enter(), home.code());
    let reply = home.sign(&token, &code, &wish());
    home.is_refused(&reply, "1 of the blobs");
    home.is_refused(&reply, "--leave-missing-blobs");
    home.open_as(&Terms {
        leave_missing_blobs: true,
        ..home.terms()
    });
    home.signed(&token, &code, &wish());
}

#[test]
fn whoever_was_signed_in_is_not_once_the_account_has_left() {
    let home = Home::new("signed-out");
    let account = home.world.account();
    let app = home
        .world
        .store
        .create_app_password(&account, "app", true, home.now);
    let password = app.unwrap();
    let app = home.sign_in(&password);
    let session = "com.atproto.server.getSession";
    let is_in = |token: &str| home.ask("GET", session, token, &Json::Null).status == 200;
    let (token, code) = (home.enter(), home.code());
    let operation = home.signed(&token, &code, &wish());
    // The tool is done before the directory shows it. What was signed is as good as sent.
    assert_eq!(home.post(DEACTIVATE, &token, &json!({})).status, 200);
    assert!(home.before().operation.is_some());
    let store = &home.world.store;
    let is_where = || elsewhere(store, home.did(), "https://old.example.com").unwrap();
    assert_eq!(is_where().unwrap(), "On its way to new.example.net");
    assert!(is_in(&app) && is_in(&token));
    home.directory.take(home.did(), &operation);
    assert_eq!(home.post(DEACTIVATE, &token, &json!({})).status, 200);
    assert!(!is_in(&app) && !is_in(&token));
    assert_eq!(is_where().unwrap(), "Lives at new.example.net now");
    assert_eq!(home.try_password(&password).status, 401);
    assert!(home.before().operation.is_none() && home.before().door.is_none());
}

/// The look that the server takes by itself may find out first that the account has left, and
/// closes the door. The tool's last call is not an error then.
#[test]
fn a_tool_that_says_that_it_is_done_after_the_door_was_closed_is_told_yes() {
    let home = Home::new("done-late");
    let (token, code) = (home.enter(), home.code());
    let done = || home.post(DEACTIVATE, &token, &json!({}));
    let operation = home.signed(&token, &code, &wish());
    home.directory.take(home.did(), &operation);
    assert_eq!(done().status, 200);
    assert!(home.before().door.is_none() && !home.world.is_active());
    let again = done();
    assert_eq!((again.status, again.body.as_slice()), (200, &b""[..]));
    // Nothing else can be asked with that token, and not that either of an account that is
    // active here.
    let session = "com.atproto.server.getSession";
    let other = home.ask("GET", session, &token, &Json::Null);
    assert_eq!(other.status, 400, "{}", other.text());
    let behind = rusqlite::Connection::open(home.world.path()).unwrap();
    behind
        .execute("UPDATE account SET status = NULL", [])
        .unwrap();
    assert_eq!(done().status, 400);
}

#[test]
fn a_tool_has_nothing_deleted() {
    let home = Home::new("delete-after");
    let (token, code) = (home.enter(), home.code());
    home.signed(&token, &code, &wish());
    let body = json!({"deleteAfter": "2026-12-27T00:00:00Z"});
    let reply = home.post(DEACTIVATE, &token, &body);
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("solarpds delete-account"));
    let reply = home.post(DEACTIVATE, &token, &json!({"deleteAfter": null}));
    assert_eq!(reply.status, 200);
    assert!(home.world.store.account(home.did()).unwrap().is_some());
}

#[test]
fn an_account_that_left_by_another_operation_is_let_go_as_well() {
    let home = Home::new("by-another");
    let token = home.enter();
    let log = home.directory.log(home.did());
    let mut state = home.state();
    known::away(&mut state);
    home.directory
        .take(home.did(), &known::follow(&log, &home.world.owner, &state));
    assert_eq!(home.post(DEACTIVATE, &token, &json!({})).status, 200);
    assert!(!home.world.is_active() && home.before().door.is_none());
}

#[test]
fn a_tool_is_told_what_this_server_is_in_the_did() {
    let home = Home::new("recommended");
    let token = home.enter();
    let reply = home.ask("GET", RECOMMENDED, &token, &Json::Null);
    let state = home.state();
    let methods = state.verification_methods.iter().cloned();
    let methods = Json::Object(methods.map(|(name, key)| (name, key.into())).collect());
    let is = json!({
        "rotationKeys": [did_key(&home.world.ours)],
        "verificationMethods": methods,
        "services": {"atproto_pds": {
            "type": "AtprotoPersonalDataServer",
            "endpoint": HERE,
        }},
    });
    assert_eq!(reply.json(), is, "{}", reply.text());
}

#[test]
fn a_new_door_to_the_same_server_is_for_what_was_signed_at_the_last() {
    let home = Home::new("after-the-end");
    let (token, code) = (home.enter(), home.code());
    let operation = home.signed(&token, &code, &wish());
    let end = home.before().door.unwrap().end;
    home.world.store.clear_doors(end + 1).unwrap();
    assert!(home.before().door.is_none() && home.before().operation.is_some());
    assert_eq!(home.sign(&token, &code, &wish()).status, 400);
    // The pass and the code are new, and what comes of them is not.
    let (token, code) = (home.enter(), home.code());
    let other = wish_but("/rotationKeys", json!([did_key(&a_key(71))]));
    assert_eq!(home.sign(&token, &code, &other).status, 400);
    assert_eq!(home.signed(&token, &code, &wish()), operation);
}

#[test]
fn what_can_never_land_any_more_is_over_when_somebody_asks_again() {
    let home = Home::new("dead");
    let (token, code) = (home.enter(), home.code());
    let dead = home.signed(&token, &code, &wish());
    let mut state = home.state();
    state.also_known_as.push("https://me.example.org".into());
    let log = home.directory.log(home.did());
    home.directory
        .take(home.did(), &known::follow(&log, &home.world.owner, &state));
    // Another server by the same store has not asked the directory yet. With what was signed
    // its door is over as well, and the account is active again.
    let later = serve(&home.world, &home.directory, &home.web);
    let reply = sign(later, &token, &home.code(), &wish());
    assert_eq!(reply.json()["error"], "InvalidToken", "{}", reply.text());
    home.is_untouched();
    let (token, code) = (home.enter(), home.code());
    let operation = from_json(
        sign(later, &token, &code, &wish()).json()["operation"]
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert_ne!(operation, dead);
    home.directory.take(home.did(), &operation);
}

#[test]
fn for_a_did_web_the_document_is_given_and_nothing_is_signed() {
    let home = Home::new("web");
    let store = &home.world.store;
    let keys = Keys::draw().unwrap();
    let mut state = home.state();
    state.rotation_keys.clear();
    state.verification_methods[0].1 = keys.signing.public().to_did_key();
    state.verification_methods[1].1 = keys.kem_public().unwrap().to_did_key();
    let publish = |state: &State| {
        let mut document = Vec::new();
        assert!(plc::document(WEB, state).encode(&mut document));
        let mut json = Vec::new();
        solarpds_drisl::to_json(&document, &mut json).unwrap();
        home.web.0.lock().unwrap().clone_from(&json);
        document
    };
    let document = publish(&state);
    store
        .create_account_with_kem(WEB, &keys.signing, &keys.kem, home.now)
        .unwrap();
    store
        .set_identity(WEB, Some("web.example.org"), &document, home.now)
        .unwrap();
    let before = store.before(WEB).unwrap();
    let value = Value::decode(&document).unwrap();
    let seen = Seen::of_document(&value, Some(HERE), Some("web.example.org")).unwrap();
    let opened = store.open_door(&before, &seen, &home.terms(), None, false, home.now);
    let session = home.try_as(WEB, &opened.unwrap().1.unwrap()).json();
    let token = session["accessJwt"].as_str().unwrap();

    let reply = home.ask("GET", RECOMMENDED, token, &Json::Null);
    let said = reply.json();
    assert!(said.get("rotationKeys").is_none(), "{said}");
    let signing = &state.verification_methods[0].1;
    assert_eq!(said["verificationMethods"]["atproto"], signing.as_str());

    // With a code, a wrong one or none it is the same answer.
    let code = store.new_door_code(WEB, home.now).unwrap();
    for code in [code.as_str(), "nonsense", ""] {
        let reply = home.sign(token, code, &wish());
        assert_eq!(reply.status, 400);
        let said = reply.json()["message"].as_str().unwrap().to_owned();
        let (words, wanted) = said.split_once('\n').unwrap();
        assert!(words.contains(WEB_DOCUMENT), "{words}");
        let wanted: Json = serde_json::from_str(wanted).unwrap();
        let [_, signing, spaces] = new_server();
        let key = |key: &str| Json::from(key.strip_prefix("did:key:").unwrap());
        let methods = &wanted["verificationMethod"];
        assert_eq!(methods[0]["publicKeyMultibase"], key(&signing));
        assert_eq!(methods[1]["publicKeyMultibase"], key(&spaces));
        assert_eq!(wanted["service"][0]["serviceEndpoint"], THERE);
        assert_eq!(wanted["alsoKnownAs"][0], format!("at://{HANDLE}"));
    }
    let evil = wish_but(
        "/services/atproto_pds/endpoint",
        "https://evil.example".into(),
    );
    let reply = home.sign(token, &code, &evil);
    assert!(
        reply.text().contains("this door leads to"),
        "{}",
        reply.text()
    );
    assert!(store.before(WEB).unwrap().operation.is_none());

    // It has left once its owner has published that.
    let account = store.account(WEB).unwrap().unwrap();
    assert_eq!(home.post(DEACTIVATE, token, &json!({})).status, 400);
    assert_eq!(store.account_status(&account).unwrap(), None);
    known::away(&mut state);
    publish(&state);
    assert_eq!(home.post(DEACTIVATE, token, &json!({})).status, 200);
    assert!(store.account_status(&account).unwrap().is_some());
    assert!(store.before(WEB).unwrap().door.is_none());
}
