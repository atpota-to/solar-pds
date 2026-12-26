//! The desk where time has to go by, or where what it handed out or
//! remembers has to be looked into. The rest of its tests are over real
//! connections, in `tests/oauth_desk.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::super::outside::{Outside, Trouble, Wanted};
use super::super::{Method, Route};
use super::*;
use crate::respond::{App, Config};
use solarpds_repo::token::base64url;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Approved, NewSession, Store};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The one account.
const DID: &str = "did:plc:oooooooooooooooooooooooo";
/// Where the server is.
const ORIGIN: &str = "https://pds.test";
/// The app.
const CLIENT: &str = "https://app.example.com/client.json";
/// Where the app is answered.
const CALLBACK: &str = "https://app.example.com/callback";
/// What it asks for.
const SCOPE: &str = "atproto repo:app.bsky.feed.post";
/// The secret of its request, from the example in RFC 7636.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
/// The hash of that.
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
/// The type of a form.
const FORM: &str = "application/x-www-form-urlencoded";

/// The one document there is anywhere: an app's, with this key in it.
struct OneApp(SigningKey);

impl Outside for OneApp {
    fn get(&self, url: &str, _: Wanted, _: Instant) -> Result<Vec<u8>, Trouble> {
        let (x, y) = coordinates(&self.0);
        Ok(format!(
            r#"{{"client_id":"{url}","redirect_uris":["{CALLBACK}"],"scope":"{SCOPE}",
            "response_types":["code"],"grant_types":["authorization_code","refresh_token"],
            "application_type":"web","dpop_bound_access_tokens":true,
            "token_endpoint_auth_method":"private_key_jwt",
            "token_endpoint_auth_signing_alg":"ES256",
            "jwks":{{"keys":[{{"kty":"EC","crv":"P-256","kid":"k1","x":"{x}","y":"{y}"}}]}}}}"#
        )
        .into_bytes())
    }

    fn texts(&self, _: &str, _: Instant) -> Result<Vec<String>, Trouble> {
        Err(Trouble::Unfit("there are none"))
    }
}

/// A server's desk with one account, and time that passes when told to.
struct Desk {
    /// The server, as the desk is given it.
    app: Mutex<App>,
    /// What the desk remembers.
    memory: Memory,
    /// Where the store is.
    path: PathBuf,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
    }
}

/// Text that is different every time.
fn unique() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    format!("n{}", COUNT.fetch_add(1, Ordering::SeqCst))
}

/// A P-256 key.
fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::P256, &[seed; 32]).unwrap()
}

/// The coordinates of a key's public half, in base64url.
fn coordinates(key: &SigningKey) -> (String, String) {
    let secret = p256::ecdsa::SigningKey::from_slice(&key.to_bytes()).unwrap();
    let point = secret.verifying_key().to_encoded_point(false);
    (base64url(point.x().unwrap()), base64url(point.y().unwrap()))
}

/// A token signed with `key`.
fn sign(key: &SigningKey, header: &str, claims: &str) -> String {
    let text = format!(
        "{}.{}",
        base64url(header.as_bytes()),
        base64url(claims.as_bytes())
    );
    let signature = key.sign(text.as_bytes());
    format!("{text}.{}", base64url(&signature))
}

/// An assertion that the app is who it says it is, signed with `key`.
fn assertion(client: &str, key: &SigningKey) -> String {
    let claims = format!(
        r#"{{"iss":"{client}","sub":"{client}","aud":"{ORIGIN}","jti":"{}","iat":{}}}"#,
        unique(),
        unix_secs()
    );
    sign(key, r#"{"alg":"ES256","kid":"k1"}"#, &claims)
}

impl Desk {
    /// A desk whose store is in a folder of this name.
    fn new(name: &str) -> Desk {
        let dir = std::env::temp_dir().join(format!("solarpds-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.db");
        let store = Store::open(&path).unwrap();
        store.create_account(DID, &key(1), unix_micros()).unwrap();
        let kept = store.secret("oauth").unwrap();
        let hostname = "pds.test".to_owned();
        let mut memory = Memory::new(&hostname, &kept, &[2; 32]);
        memory.outside = Box::new(OneApp(key(3)));
        Desk {
            app: Mutex::new(App::new(store, Config { hostname }).unwrap()),
            memory,
            path,
        }
    }

    /// A proof for one request, good now.
    fn proof(&self, key: &SigningKey, path: &str) -> String {
        let (x, y) = coordinates(key);
        let header = format!(
            r#"{{"typ":"dpop+jwt","alg":"ES256","jwk":{{"kty":"EC","crv":"P-256","x":"{x}","y":"{y}"}}}}"#
        );
        let claims = format!(
            r#"{{"jti":"{}","htm":"POST","htu":"{ORIGIN}{path}","iat":{},"nonce":"{}"}}"#,
            unique(),
            unix_secs(),
            self.memory.nonce()
        );
        sign(key, &header, &claims)
    }

    /// Sends a form, and gives back the status and the body.
    fn send(&self, route: Route, proof: String, fields: &[(&str, &str)]) -> (u16, String) {
        let call = Call {
            route,
            method: Method::Post,
            query: None,
            content_type: Some(FORM.into()),
            proofs: Proofs::One(proof),
            origin: None,
            fetch_site: None,
            from: None,
        };
        // Nothing sent here has anything in it that a form would escape but
        // these.
        let escaped = |text: &str| text.replace(' ', "+").replace('&', "%26");
        let pairs: Vec<String> = fields
            .iter()
            .map(|(name, value)| format!("{name}={}", escaped(value)))
            .collect();
        let office = Office::new(&self.app, &self.memory);
        let answer = super::super::answer(office, &call, pairs.join("&").as_bytes());
        let Body::Bytes(body) = answer.body else {
            panic!("an answer that is not bytes");
        };
        (answer.status, String::from_utf8(body).unwrap())
    }

    /// Refreshes with the session's own key.
    fn refresh(&self, token: &str) -> (u16, String) {
        self.refresh_by(&key(5), token)
    }

    /// Refreshes with a proof signed by `key`.
    fn refresh_by(&self, key: &SigningKey, token: &str) -> (u16, String) {
        let proof = self.proof(key, "/oauth/token");
        self.send(Route::Token, proof, &refresh_fields(token))
    }

    /// Refreshes as an app that has a key, and shows it.
    fn refresh_keyed(&self, token: &str) -> (u16, String) {
        let assertion = assertion(CLIENT, &key(3));
        let mut fields = refresh_fields(token).to_vec();
        fields.push(("client_assertion_type", assertion::ASSERTION_TYPE));
        fields.push(("client_assertion", &assertion));
        self.send(Route::Token, self.proof(&key(5), "/oauth/token"), &fields)
    }

    /// Makes a session at generation 1 for an app with no key of its own,
    /// and returns it.
    fn session(&self) -> SessionId {
        let session = self.approved(None);
        let code = self.memory.kept.code(&session);
        let (status, body) = self.send(
            Route::Token,
            self.proof(&key(5), "/oauth/token"),
            &[
                ("client_id", CLIENT),
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", CALLBACK),
                ("code_verifier", VERIFIER),
            ],
        );
        assert_eq!(status, 200, "{body}");
        session
    }

    /// Makes a session whose code is still to be exchanged, for an app that
    /// signs with this key if it has one.
    fn approved(&self, client_key: Option<&solarpds_store::ClientKey>) -> SessionId {
        let guard = hold(&self.app);
        let store = guard.store();
        let account = store.account(DID).unwrap().unwrap();
        let now = store.oauth_now(unix_micros()).unwrap();
        let password = store.set_account_password(&account, true, now).unwrap();
        let hash = store.check_account_password(&account, &password);
        let (x, y) = coordinates(&key(5));
        let jkt = Key::from_coordinates(&x, &y).unwrap().thumbprint();
        let new = NewSession {
            client_id: CLIENT,
            client_key,
            dpop_jkt: Some(&jkt),
            asked: SCOPE,
            scope: SCOPE,
            redirect_uri: CALLBACK,
            challenge: CHALLENGE,
            refreshes: true,
            expires: session::session_end(now, client_key.is_some()),
        };
        let approved = store.approve(&account, &hash.unwrap().unwrap(), &new, now);
        let Approved::Made(id) = approved.unwrap() else {
            panic!("not approved");
        };
        SessionId::from_bytes(id)
    }

    /// Pushes a request as the app called `client`, which has a key.
    fn push(&self, client: &str) -> (u16, String) {
        let assertion = assertion(client, &key(3));
        self.send(
            Route::Push,
            self.proof(&key(5), "/oauth/par"),
            &[
                ("client_id", client),
                ("response_type", "code"),
                ("redirect_uri", CALLBACK),
                ("scope", SCOPE),
                ("state", "s"),
                ("code_challenge", CHALLENGE),
                ("code_challenge_method", "S256"),
                ("client_assertion_type", assertion::ASSERTION_TYPE),
                ("client_assertion", &assertion),
            ],
        )
    }

    /// Opens the request that an answer to [`Desk::push`] has in it.
    fn opened(&self, client: &str, body: &str) -> Request {
        let uri = body.split('"').nth(3).unwrap();
        Request::open(&self.memory.start, client, uri).unwrap()
    }

    /// The generation the session is at, or `None` if it is over.
    fn generation(&self, session: &SessionId) -> Option<u32> {
        let guard = hold(&self.app);
        let row = guard.store().oauth_session(session.as_bytes()).unwrap();
        row.map(|row| row.generation)
    }
}

/// The fields of a refresh.
fn refresh_fields(token: &str) -> [(&str, &str); 3] {
    [
        ("client_id", CLIENT),
        ("grant_type", "refresh_token"),
        ("refresh_token", token),
    ]
}

/// Whether an answer has this error in it.
fn says(answer: &(u16, String), status: u16, error: &str) -> bool {
    answer.0 == status && answer.1.starts_with(&format!("{{\"error\":\"{error}\","))
}

#[test]
fn a_token_from_before_is_taken_for_a_minute_or_while_the_next_is_unused() {
    let mut desk = Desk::new("desk-minute");
    let session = desk.session();
    let first = desk.memory.kept.refresh(&session, 1);
    assert_eq!(desk.refresh(&first).0, 200);
    // An hour goes by and the app has not used what it was given: the
    // answer never came. It gets another, and not that one again.
    desk.memory.pass(Duration::from_secs(3600));
    assert_eq!(desk.refresh(&first).0, 200);
    assert_eq!(desk.generation(&session), Some(3));
    // It uses it, and another page of the app was a moment behind.
    desk.memory.seen(&session, 3);
    desk.memory.pass(Duration::from_secs(50));
    assert_eq!(desk.refresh(&first).0, 200);
    assert_eq!(desk.generation(&session), Some(3));
    // Later than that it can only be someone else who has it.
    desk.memory.pass(Duration::from_secs(61));
    let answer = desk.refresh(&first);
    assert!(says(&answer, 400, "invalid_grant"), "{answer:?}");
    assert_eq!(desk.generation(&session), None);
}

#[test]
fn a_token_from_before_two_others_is_told_to_wait_and_ends_the_session_after_a_minute() {
    let mut desk = Desk::new("desk-overtaken");
    let session = desk.session();
    for generation in [1, 2] {
        let token = desk.memory.kept.refresh(&session, generation);
        assert_eq!(desk.refresh(&token).0, 200);
    }
    // Its request may have been on its way while the others went past, so
    // nobody is signed out for it. It may be a thief's as well, so nothing is
    // given for it.
    let first = desk.memory.kept.refresh(&session, 1);
    for _ in 0..3 {
        let answer = desk.refresh(&first);
        assert!(says(&answer, 503, "temporarily_unavailable"), "{answer:?}");
        assert!(!answer.1.contains("_token\""), "{answer:?}");
        assert_eq!(desk.generation(&session), Some(3));
    }
    // No request is that long on its way.
    desk.memory.pass(Duration::from_secs(61));
    let answer = desk.refresh(&first);
    assert!(says(&answer, 400, "invalid_grant"), "{answer:?}");
    assert_eq!(desk.generation(&session), None);
}

#[test]
fn an_answer_that_went_astray_ends_the_session_for_whoever_brings_it_later() {
    let mut desk = Desk::new("desk-astray");
    let session = desk.session();
    // Someone with a copy of the token and of its key comes before the app,
    // and leaves what he gets alone. The app comes, and is let in: for all
    // the server can tell, it is the app both times.
    let first = desk.memory.kept.refresh(&session, 1);
    assert_eq!(desk.refresh(&first).0, 200);
    desk.memory.pass(Duration::from_secs(12 * 60));
    assert_eq!(desk.refresh(&first).0, 200);
    desk.memory.seen(&session, 3);
    // It was given another than he was, so when he comes again, it shows.
    desk.memory.pass(Duration::from_secs(12 * 60));
    let his = desk.memory.kept.refresh(&session, 2);
    let answer = desk.refresh(&his);
    assert!(says(&answer, 400, "invalid_grant"), "{answer:?}");
    assert_eq!(desk.generation(&session), None);
}

#[test]
fn a_request_kept_for_later_is_of_no_use_once_its_nonce_is_old() {
    let mut desk = Desk::new("desk-kept");
    let session = desk.session();
    let first = desk.memory.kept.refresh(&session, 1);
    let caught = desk.proof(&key(5), "/oauth/token");
    let again = |desk: &Desk| desk.send(Route::Token, caught.clone(), &refresh_fields(&first));
    assert_eq!(again(&desk).0, 200);
    let second = desk.memory.kept.refresh(&session, 2);
    assert_eq!(desk.refresh(&second).0, 200);
    for _ in 0..4 {
        let answer = again(&desk);
        let known = says(&answer, 401, "invalid_dpop_proof");
        let old = says(&answer, 400, "use_dpop_nonce");
        assert!(known || old, "{answer:?}");
        desk.memory.pass(Duration::from_secs(60));
    }
    let answer = again(&desk);
    assert!(says(&answer, 400, "use_dpop_nonce"), "{answer:?}");
    assert_eq!(desk.generation(&session), Some(3));
}

#[test]
fn whoever_has_a_token_and_not_its_key_does_not_use_up_the_room_for_proofs() {
    let desk = Desk::new("desk-room");
    let session = desk.session();
    let token = desk.memory.kept.refresh(&session, 1);
    // The app has been busy, and has room for eight more.
    let now = dpop::counter(desk.memory.now_ms());
    while hold(&desk.memory.seen).recall(&session, 0).seen < 2039 {
        let had = hold(&desk.memory.seen).recall(&session, 0).seen;
        desk.memory
            .first_use((DID, &session), &unique(), now)
            .unwrap();
        desk.memory.seen(&session, had + 1);
    }
    for _ in 0..20 {
        let answer = desk.refresh_by(&key(6), &token);
        assert!(says(&answer, 400, "invalid_grant"), "{answer:?}");
    }
    for _ in 0..8 {
        assert_eq!(desk.refresh(&token).0, 200);
    }
    // It is held to its own share all the same.
    let answer = desk.refresh(&token);
    assert!(says(&answer, 429, "temporarily_unavailable"), "{answer:?}");
}

#[test]
fn strangers_with_keys_cannot_use_up_the_room_for_the_assertions_of_sessions() {
    let mut desk = Desk::new("desk-crowd");
    let made = || Assertion {
        kid: "k1".into(),
        key: {
            let (x, y) = coordinates(&key(3));
            Key::from_coordinates(&x, &y).unwrap()
        },
        jti: unique(),
        iat: i64::try_from(unix_secs()).unwrap(),
    };
    // Nine clients of nobody here push as many requests as one may, which is
    // more than there is room for: the last of them are refused. The last one's
    // id was chosen so that its plain SHA-256 begins as another's does.
    let refused = (0..9 * 64).filter(|n| {
        let client = match n / 64 {
            8 => "https://s.example.com/6339039248".to_owned(),
            n => format!("https://app.example.com/{n}.json"),
        };
        use_once(&desk.memory, &client, &made(), None).is_err()
    });
    assert_eq!(refused.count(), 7);
    // Neither that one nor any other is kept out by it. They lose some of their
    // own.
    let alike = "https://owner.example.com/app.json";
    use_once(&desk.memory, alike, &made(), None).unwrap();
    assert_eq!(desk.push(CLIENT).0, 201);
    // A client that comes with a session is answered, and once only.
    let used = made();
    let twice = |memory: &Memory, account| {
        let again = use_once(memory, CLIENT, &used, account).unwrap_err();
        (again.status, again.code)
    };
    use_once(&desk.memory, CLIENT, &used, Some(DID)).unwrap();
    assert_eq!(twice(&desk.memory, Some(DID)), (400, "invalid_client"));
    // As long as an assertion is good for, it is remembered.
    desk.memory.pass(Duration::from_secs(90));
    assert_eq!(twice(&desk.memory, Some(DID)), (400, "invalid_client"));
}

#[test]
fn a_document_read_a_while_ago_does_not_do_when_it_is_time_to_look_again() {
    let mut desk = Desk::new("desk-look-again");
    let (x, y) = coordinates(&key(3));
    let id = "k1".to_owned();
    let session = desk.approved(Some(&solarpds_store::ClientKey { id, x, y }));
    let changed = rusqlite::Connection::open(&desk.path)
        .unwrap()
        .execute(
            "UPDATE oauth_session SET generation = 1, key_checked = key_checked - ?1",
            [7 * 3_600_000_000_i64],
        )
        .unwrap();
    assert_eq!(changed, 1);
    // Someone signs in, so the document is read. The app loses its key, and
    // two minutes later its document has another.
    assert_eq!(desk.push(CLIENT).0, 201);
    desk.memory.outside = Box::new(OneApp(key(4)));
    desk.memory.pass(Duration::from_secs(120));
    let token = desk.memory.kept.refresh(&session, 1);
    let answer = desk.refresh_keyed(&token);
    assert!(says(&answer, 400, "invalid_grant"), "{answer:?}");
    assert_eq!(desk.generation(&session), None);
}

/// Review of 4f3ff35: that what is remembered of the session counts there.
#[test]
fn with_the_clock_behind_it_is_time_to_look_again_by_what_went_by_in_the_session() {
    let mut desk = Desk::new("desk-look-behind");
    let (x, y) = coordinates(&key(3));
    let id = "k1".to_owned();
    let session = desk.approved(Some(&solarpds_store::ClientKey { id, x, y }));
    // The last post was made with the clock ninety days ahead, and the
    // session has gone on for ten days from there.
    let day = 86_400_000_000;
    let post = i64::try_from(unix_micros()).unwrap() + 90 * day;
    let db = rusqlite::Connection::open(&desk.path).unwrap();
    let event = "INSERT INTO event (account, time, frame) VALUES (1, ?1, x'00')";
    assert_eq!(db.execute(event, [post]).unwrap(), 1);
    let dated = "UPDATE oauth_session SET generation = 1, created = ?1, key_checked = ?1,
                     refreshed = ?1, expires = ?1 + ?2";
    let changed = db.execute(dated, [post + 10 * day, 700 * day]).unwrap();
    assert_eq!(changed, 1);
    // The app has lost its key and taken it out of its document. That is not
    // seen as soon as it comes, since the document was read just now.
    desk.memory.outside = Box::new(OneApp(key(4)));
    let token = desk.memory.kept.refresh(&session, 1);
    assert_eq!(desk.refresh_keyed(&token).0, 200);
    // It is by the time six hours have gone by.
    desk.memory.pass(Duration::from_secs(7 * 3600));
    let token = desk.memory.kept.refresh(&session, 2);
    let answer = desk.refresh_keyed(&token);
    assert!(says(&answer, 400, "invalid_grant"), "{answer:?}");
    assert_eq!(desk.generation(&session), None);
}

/// Review of 4f3ff35 and cb3dde4: the tokens from before a refresh are timed
/// by it, and those from before two by what is known to be new.
#[test]
fn when_a_session_was_last_given_what_it_brought_is_noted_at_each_refresh() {
    let mut desk = Desk::new("desk-brought");
    let session = desk.session();
    let recall = |desk: &Desk| desk.memory.recall(&session);
    let ago = |desk: &Desk| {
        let recall = recall(desk);
        (recall.given_ago / 60_000, recall.brought_ago / 60_000)
    };
    assert_eq!(recall(&desk).young_from, 1);
    for generation in 1..4 {
        desk.memory.pass(Duration::from_secs(10 * 60));
        let token = desk.memory.kept.refresh(&session, generation);
        assert_eq!(desk.refresh(&token).0, 200);
        assert_eq!(ago(&desk), (0, 10));
        // Two pages that ask at once are given the same, and it is no other.
        assert_eq!(desk.refresh(&token).0, 200);
        assert_eq!(ago(&desk), (0, 10));
        // It has the next now, and got this one ten minutes ago.
        assert_eq!(recall(&desk).young_from, generation);
    }
    // The answer to the last was lost. What came with the token that is
    // brought again gets no younger by what is given for it.
    let token = desk.memory.kept.refresh(&session, 3);
    desk.memory.pass(Duration::from_secs(5 * 60));
    assert_eq!(desk.refresh(&token).0, 200);
    assert_eq!(ago(&desk), (0, 15));
    assert_eq!(desk.generation(&session), Some(5));
}

#[test]
fn a_pushed_request_says_what_it_came_to_and_when_it_is_over() {
    let desk = Desk::new("desk-sealed");
    let (status, body) = desk.push(CLIENT);
    assert_eq!(status, 201, "{body}");
    let request = desk.opened(CLIENT, &body);
    let ends = desk.memory.now_ms() / 1000 + 300;
    assert!(request.expires.abs_diff(ends) < 10);
    let (x, y) = coordinates(&key(3));
    let kid = "k1".to_owned();
    assert_eq!(request.client_key, Some(ClientKey { kid, x, y }));
    assert!(request.jkt.is_some() && request.may_refresh && !request.prompt_none);
    assert_eq!(request.scope.text(SCOPE).as_deref(), Some(SCOPE));
    assert_eq!(request.state.as_deref(), Some("s"));
}

#[test]
fn time_goes_on_from_the_newest_thing_written_down_and_never_back() {
    let mut desk = Desk::new("desk-time");
    let time = |desk: &Desk| {
        let guard = desk.app.lock().unwrap();
        desk.memory.time(guard.store()).unwrap()
    };
    let hour = 3_600_000_000;
    let start = unix_micros();
    assert!(time(&desk).abs_diff(start) < 10_000_000);
    // Something was written down when the clock was a day ahead, and the
    // clock has been put right since.
    let changed = rusqlite::Connection::open(&desk.path)
        .unwrap()
        .execute(
            "INSERT INTO event (account, time, frame) VALUES (1, ?1, x'00')",
            [i64::try_from(start + 24 * hour).unwrap()],
        )
        .unwrap();
    assert_eq!(changed, 1);
    assert!(time(&desk).abs_diff(start + 24 * hour) < 10_000_000);
    // An hour later it is an hour later, for a session as for everyone.
    desk.memory.pass(Duration::from_secs(3600));
    assert!(time(&desk).abs_diff(start + 25 * hour) < 10_000_000);
}

#[test]
fn an_app_under_development_has_its_scopes_by_their_places_in_its_id() {
    let desk = Desk::new("desk-loopback");
    let push = |scope: &str| {
        let client = format!(
            "http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%2Fcb&scope={}",
            SCOPE.replace(' ', "%20")
        );
        let (status, body) = desk.send(
            Route::Push,
            desk.proof(&key(5), "/oauth/par"),
            &[
                ("client_id", &client.replace('%', "%25")),
                ("response_type", "code"),
                ("redirect_uri", "http://127.0.0.1:5173/cb"),
                ("scope", scope),
                ("code_challenge", CHALLENGE),
                ("code_challenge_method", "S256"),
            ],
        );
        assert_eq!(status, 201, "{body}");
        desk.opened(&client, &body)
    };
    for asked in [SCOPE, "atproto"] {
        assert_eq!(push(asked).scope.text(SCOPE).as_deref(), Some(asked));
    }
    assert_eq!(push(SCOPE).client_key, None);
}

/// Review of 58add5f: neither lock was held by a test. What it saves is time,
/// which shows only in a build that shares one allocator among its threads.
#[test]
fn what_is_long_is_read_one_at_a_time_and_what_apps_send_does_not_wait_for_it() {
    let desk = Desk::new("desk-parsing");
    let memory = &desk.memory;
    let proof = |length: usize| {
        let text = "a".repeat(length);
        memory
            .check_proof(&text, "POST", "/oauth/par", None)
            .is_ok()
    };
    let assertion = |length: usize| {
        let kind = assertion::ASSERTION_TYPE;
        let text = "a".repeat(length);
        let body = format!("client_assertion_type={kind}&client_assertion={text}");
        let params = Params::read(BodyKind::Form, body.as_bytes()).unwrap();
        signed(memory, &params, CLIENT, None, &[]).is_ok()
    };
    // Someone else's is being read.
    let held = hold(&memory.parsing);
    std::thread::scope(|scope| {
        let long = [scope.spawn(|| proof(2000)), scope.spawn(|| assertion(2000))];
        // These would never end if they waited for it.
        assert!(!proof(600) && !assertion(600));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!long.iter().any(|one| one.is_finished()));
        drop(held);
        for one in long {
            assert!(!one.join().unwrap());
        }
    });
}
