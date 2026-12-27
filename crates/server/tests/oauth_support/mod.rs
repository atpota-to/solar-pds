//! What the tests of signing in with OAuth share: a server with one account,
//! an app that speaks to it over real connections as the reference client
//! does, and a stand-in for the rest of the internet.
//!
//! The app is written from the specifications and not with the server's own
//! code: the one thing it borrows is base64url and the hash.

// Each test file is a program of its own, and none uses all of this.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../../store/tests/common/mod.rs"]
pub mod common;

pub use common::TempDir;
use serde_json::{Value, json};
use solarpds_drisl::sha256;
use solarpds_oauth::tokens::{Kept, SessionId};
use solarpds_repo::token::{base64url, from_base64url};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, Outside, Trouble, Wanted, serve};
use solarpds_store::{Approved, ClientKey, NewSession, Store};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The account.
pub const DID: &str = "did:plc:oooooooooooooooooooooooo";
/// Its handle.
pub const HANDLE: &str = "owner.test";
/// The server's name.
pub const HOST: &str = "pds.test";
/// Where the server says it is.
pub const ORIGIN: &str = "https://pds.test";
/// The app's id, which is where its document is in the stand-in internet.
pub const CLIENT: &str = "https://app.example.com/client.json";
/// Where the app is answered.
pub const CALLBACK: &str = "https://app.example.com/callback";

/// The time of day in seconds.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// The rest of the internet: what is at each address, and what was asked.
#[derive(Default)]
pub struct World {
    /// Answers by URL, or by name for TXT records, which are separated by
    /// line ends.
    there: Mutex<HashMap<String, Result<Vec<u8>, Trouble>>>,
    /// Every address and name asked for, in order.
    asked: Mutex<Vec<String>>,
    /// How long each answer takes.
    pub delay_ms: AtomicU64,
}

impl World {
    /// Puts something at an address.
    pub fn put(&self, at: &str, body: impl Into<Vec<u8>>) {
        self.there
            .lock()
            .unwrap()
            .insert(at.into(), Ok(body.into()));
    }

    /// Makes an address fail.
    pub fn fail(&self, at: &str, trouble: Trouble) {
        self.there.lock().unwrap().insert(at.into(), Err(trouble));
    }

    /// What was asked for since this was last called.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    fn answer(&self, at: &str) -> Result<Vec<u8>, Trouble> {
        self.asked.lock().unwrap().push(at.into());
        std::thread::sleep(Duration::from_millis(self.delay_ms.load(Ordering::SeqCst)));
        self.there
            .lock()
            .unwrap()
            .get(at)
            .cloned()
            .unwrap_or(Err(Trouble::Unreachable(format!("nothing at {at}"))))
    }
}

/// The way the server is given to [`World`].
struct Way(Arc<World>);

impl Outside for Way {
    fn get(&self, url: &str, _: Wanted, _: Instant) -> Result<Vec<u8>, Trouble> {
        self.0.answer(url)
    }

    fn texts(&self, name: &str, _: Instant) -> Result<Vec<String>, Trouble> {
        let all = String::from_utf8(self.0.answer(name)?).unwrap();
        Ok(all.lines().map(str::to_owned).collect())
    }
}

/// A server that is running.
pub struct Server {
    /// Where to connect.
    pub address: SocketAddr,
    /// Its store, which can be opened a second time.
    pub path: PathBuf,
    /// An app password of the account.
    pub app_password: String,
    /// The account password, which approves apps.
    pub password: String,
    /// The rest of the internet, as this server sees it.
    pub world: Arc<World>,
    _dir: TempDir,
}

/// Starts a server with one account, whose repo is empty.
pub fn start(name: &str) -> Server {
    start_with(name, Limits::default(), &[])
}

/// The same, with these limits and these services in place of real ones.
pub fn start_with(name: &str, limits: Limits, services: &[(&str, String)]) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    add_account(&store, DID, HANDLE);
    let account = store.account(DID).unwrap().unwrap();
    let made = now() * 1_000_000;
    let app_password = store
        .create_app_password(&account, "phone", false, made)
        .unwrap();
    let password = store.set_account_password(&account, false, made).unwrap();
    let world = Arc::new(World::default());
    let address = run(store, limits, services, &world);
    Server {
        address,
        path,
        app_password,
        password,
        world,
        _dir: dir,
    }
}

/// Adds an account with this handle to a store.
pub fn add_account(store: &Store, did: &str, handle: &str) {
    let key = SigningKey::from_bytes(Curve::K256, &sha256(did.as_bytes())).unwrap();
    let made = (now() - 3600) * 1_000_000;
    store.create_account(did, &key, made).unwrap();
    let doc = json!({
        "id": did,
        "alsoKnownAs": [format!("at://{handle}")],
        "verificationMethod": [{
            "id": format!("{did}#atproto"),
            "type": "Multikey",
            "controller": did,
            "publicKeyMultibase": key.public().to_multikey(),
        }],
    });
    let mut bytes = Vec::new();
    let doc = solarpds_drisl::from_json(doc.to_string().as_bytes()).unwrap();
    assert!(doc.encode(&mut bytes));
    store.set_identity(did, Some(handle), &bytes, made).unwrap();
}

/// Serves a store, and says where.
fn run(
    store: Store,
    limits: Limits,
    services: &[(&str, String)],
    world: &Arc<World>,
) -> SocketAddr {
    let mut app = App::new(
        store,
        Config {
            hostname: HOST.into(),
        },
    )
    .unwrap();
    for (target, url) in services {
        app.set_service(target, url).unwrap();
    }
    assert!(app.set_outside(Box::new(Way(world.clone()))));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    address
}

impl Server {
    /// Another server over the same store, as after a restart. The first is
    /// still there, and is not to be used again.
    pub fn restart(&mut self) {
        let store = Store::open(&self.path).unwrap();
        self.address = run(store, Limits::default(), &[], &self.world);
    }

    /// The store, opened a second time.
    pub fn store(&self) -> Store {
        Store::open(&self.path).unwrap()
    }

    /// The keys of this server's codes and tokens, to make some with.
    pub fn kept(&self) -> Kept {
        Kept::new(&self.store().secret("oauth").unwrap())
    }

    /// Approves an app as the page does once the owner has typed their
    /// password, and returns the code. For tests of what comes after.
    pub fn approve(&self, app: &Client, scope: &str) -> String {
        let store = self.store();
        let account = store.account(DID).unwrap().unwrap();
        let hash = store
            .check_account_password(&account, &self.password)
            .unwrap()
            .unwrap();
        let now = store.oauth_now(now() * 1_000_000).unwrap();
        let key = app.signs.as_ref().map(|(kid, key)| {
            let (x, y) = coordinates(key);
            ClientKey {
                id: kid.clone(),
                x,
                y,
            }
        });
        let new = NewSession {
            client_id: &app.id,
            client_key: key.as_ref(),
            dpop_jkt: Some(&thumbprint(&app.key)),
            asked: scope,
            scope,
            redirect_uri: &app.redirect_uri,
            challenge: &app.challenge(),
            refreshes: true,
            expires: solarpds_oauth::session::session_end(now, key.is_some()),
        };
        match store.approve(&account, &hash, &new, now).unwrap() {
            Approved::Made(id) => self.kept().code(&SessionId::from_bytes(id)),
            other => panic!("not approved: {other:?}"),
        }
    }
}

/// The coordinates of a P-256 key's public half, in base64url.
pub fn coordinates(key: &SigningKey) -> (String, String) {
    let secret = p256::ecdsa::SigningKey::from_slice(&key.to_bytes()).unwrap();
    let point = secret.verifying_key().to_encoded_point(false);
    (base64url(point.x().unwrap()), base64url(point.y().unwrap()))
}

/// A P-256 key's public half as a JSON Web Key.
pub fn jwk(key: &SigningKey) -> Value {
    let (x, y) = coordinates(key);
    json!({"kty": "EC", "crv": "P-256", "x": x, "y": y})
}

/// A key's thumbprint, by RFC 7638.
pub fn thumbprint(key: &SigningKey) -> String {
    let (x, y) = coordinates(key);
    base64url(&sha256(
        format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#).as_bytes(),
    ))
}

/// Signs a token.
pub fn sign(key: &SigningKey, header: &Value, claims: &Value) -> String {
    let text = format!(
        "{}.{}",
        base64url(header.to_string().as_bytes()),
        base64url(claims.to_string().as_bytes())
    );
    let signature = key.sign(text.as_bytes());
    format!("{text}.{}", base64url(&signature))
}

/// What a token says, unchecked.
pub fn claims(token: &str) -> Value {
    let middle = token.split('.').nth(1).unwrap();
    serde_json::from_slice(&from_base64url(middle).unwrap()).unwrap()
}

/// Text that is different every time.
pub fn unique() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::SeqCst);
    format!("{}-{n}", std::process::id())
}

/// Writes a form.
pub fn form(fields: &[(&str, &str)]) -> String {
    let escape = |text: &str| -> String {
        text.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    char::from(b).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    };
    let pairs: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("{}={}", escape(name), escape(value)))
        .collect();
    pairs.join("&")
}

/// An app someone can sign in to.
pub struct Client {
    /// Its id.
    pub id: String,
    /// Where it is answered.
    pub redirect_uri: String,
    /// The key of its session.
    pub key: SigningKey,
    /// The key it says who it is with, and that key's id, if it has one.
    pub signs: Option<(String, SigningKey)>,
    /// The secret its next request is made with.
    pub verifier: String,
    /// The nonce it was given last.
    pub nonce: RefCell<Option<String>>,
}

/// What an app has once it is signed in.
#[derive(Debug, Clone)]
pub struct Tokens {
    /// The access token.
    pub access: String,
    /// The refresh token.
    pub refresh: String,
}

impl Client {
    /// An app with no key of its own. `seed` makes the key of its session.
    pub fn public(seed: u8) -> Client {
        Client {
            id: CLIENT.into(),
            redirect_uri: CALLBACK.into(),
            key: SigningKey::from_bytes(Curve::P256, &[seed; 32]).unwrap(),
            signs: None,
            verifier: format!("{:-<43}", format!("verifier-{}", unique())),
            nonce: RefCell::new(None),
        }
    }

    /// An app that has a key, called `k1`.
    pub fn keyed(seed: u8) -> Client {
        let key = SigningKey::from_bytes(Curve::P256, &[seed ^ 0x80; 32]).unwrap();
        Client {
            signs: Some(("k1".into(), key)),
            ..Client::public(seed)
        }
    }

    /// The document that describes it, with `scope` as the most it asks for.
    pub fn document(&self, scope: &str) -> Value {
        let mut document = json!({
            "client_id": self.id,
            "redirect_uris": [self.redirect_uri],
            "scope": scope,
            "response_types": ["code"],
            "grant_types": ["authorization_code", "refresh_token"],
            "application_type": "web",
            "token_endpoint_auth_method": "none",
            "dpop_bound_access_tokens": true,
        });
        if let Some((kid, key)) = &self.signs {
            let mut jwk = jwk(key);
            jwk["kid"] = json!(kid);
            jwk["use"] = json!("sig");
            document["token_endpoint_auth_method"] = json!("private_key_jwt");
            document["token_endpoint_auth_signing_alg"] = json!("ES256");
            document["jwks"] = json!({"keys": [jwk]});
        }
        document
    }

    /// Puts its document where its id says.
    pub fn publish(&self, world: &World, scope: &str) {
        world.put(&self.id, self.document(scope).to_string());
    }

    /// The PKCE challenge of its next request.
    pub fn challenge(&self) -> String {
        base64url(&sha256(self.verifier.as_bytes()))
    }

    /// A proof for one request, with the nonce it was given last. `more` is
    /// put over the claims it would have.
    pub fn proof(&self, method: &str, url: &str, access: Option<&str>, more: Value) -> String {
        let mut claims = json!({
            "jti": unique(),
            "htm": method,
            "htu": url,
            "iat": now(),
        });
        if let Some(nonce) = &*self.nonce.borrow() {
            claims["nonce"] = json!(nonce);
        }
        if let Some(access) = access {
            claims["ath"] = json!(base64url(&sha256(access.as_bytes())));
        }
        for (name, value) in more.as_object().into_iter().flatten() {
            claims[name] = value.clone();
        }
        sign(
            &self.key,
            &json!({"typ": "dpop+jwt", "alg": "ES256", "jwk": jwk(&self.key)}),
            &claims,
        )
    }

    /// Something that says who it is, for one request. `more` is put over
    /// the claims it would have.
    pub fn assertion(&self, more: Value) -> String {
        let (kid, key) = self.signs.as_ref().expect("an app with a key");
        let mut claims = json!({
            "iss": self.id,
            "sub": self.id,
            "aud": ORIGIN,
            "jti": unique(),
            "iat": now(),
        });
        for (name, value) in more.as_object().into_iter().flatten() {
            claims[name] = value.clone();
        }
        sign(key, &json!({"alg": "ES256", "kid": kid}), &claims)
    }

    /// Posts a form to one of the three endpoints, with a proof, its id and,
    /// if it has a key, an assertion. Told to use a new nonce, it does so
    /// once, as every client must.
    pub fn post(&self, server: &Server, path: &str, fields: &[(&str, &str)]) -> Reply {
        let send = || {
            let proof = self.proof("POST", &format!("{ORIGIN}{path}"), None, json!({}));
            let mut fields = fields.to_vec();
            if !fields.iter().any(|(name, _)| *name == "client_id") {
                fields.push(("client_id", &self.id));
            }
            let assertion = self.signs.is_some().then(|| self.assertion(json!({})));
            if let Some(assertion) = &assertion {
                fields.push((
                    "client_assertion_type",
                    "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
                ));
                fields.push(("client_assertion", assertion));
            }
            let headers =
                format!("DPoP: {proof}\r\nContent-Type: application/x-www-form-urlencoded\r\n");
            self.heed(request(server, "POST", path, &headers, &form(&fields)))
        };
        let reply = send();
        if reply.error().1 == "use_dpop_nonce" {
            return send();
        }
        reply
    }

    /// Keeps the nonce an answer gave.
    pub fn heed(&self, reply: Reply) -> Reply {
        if let Some(nonce) = reply.header("dpop-nonce") {
            *self.nonce.borrow_mut() = Some(nonce.to_owned());
        }
        reply
    }

    /// Pushes a request for `scope`.
    pub fn push(&self, server: &Server, scope: &str, more: &[(&str, &str)]) -> Reply {
        let challenge = self.challenge();
        let mut fields = vec![
            ("response_type", "code"),
            ("redirect_uri", &self.redirect_uri),
            ("scope", scope),
            ("state", "the state"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ];
        for (name, value) in more {
            fields.retain(|(there, _)| there != name);
            fields.push((name, value));
        }
        self.post(server, "/oauth/par", &fields)
    }

    /// Brings a code.
    pub fn exchange(&self, server: &Server, code: &str) -> Reply {
        self.post(
            server,
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &self.redirect_uri),
                ("code_verifier", &self.verifier),
            ],
        )
    }

    /// Brings a refresh token.
    pub fn refresh(&self, server: &Server, token: &str) -> Reply {
        self.post(
            server,
            "/oauth/token",
            &[("grant_type", "refresh_token"), ("refresh_token", token)],
        )
    }

    /// Signs in with no page: the approval is written straight into the
    /// store, and the code exchanged.
    pub fn sign_in(&self, server: &Server, scope: &str) -> Tokens {
        self.exchange(server, &server.approve(self, scope)).tokens()
    }

    /// Asks an XRPC method with an access token and a proof. `headers` are
    /// whole lines.
    pub fn call(
        &self,
        server: &Server,
        access: &str,
        method: &str,
        target: &str,
        headers: &str,
        body: &str,
    ) -> Reply {
        let path = format!("/xrpc/{target}");
        let send = || {
            let url = format!("{ORIGIN}{}", path.split('?').next().unwrap());
            let proof = self.proof(method, &url, Some(access), json!({}));
            let headers = format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n{headers}");
            self.heed(request(server, method, &path, &headers, body))
        };
        let reply = send();
        if reply.error().1 == "use_dpop_nonce" {
            return send();
        }
        reply
    }

    /// Asks a procedure that takes JSON.
    pub fn procedure(&self, server: &Server, access: &str, nsid: &str, input: &Value) -> Reply {
        let json = "Content-Type: application/json\r\n";
        self.call(server, access, "POST", nsid, json, &input.to_string())
    }
}

/// An answer.
#[derive(Debug, Clone)]
pub struct Reply {
    /// Its status.
    pub status: u16,
    /// Its headers, their names in lower case.
    pub headers: Vec<(String, String)>,
    /// Its body.
    pub body: Vec<u8>,
}

impl Reply {
    /// The body as text.
    pub fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }

    /// The body as JSON, or null if it is not that.
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    /// A header's value.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The status and the error's name, which is empty if there is none.
    pub fn error(&self) -> (u16, String) {
        let error = self.json()["error"].as_str().unwrap_or_default().to_owned();
        (self.status, error)
    }

    /// The tokens of an answer that has some.
    pub fn tokens(&self) -> Tokens {
        assert_eq!(self.status, 200, "{}", self.text());
        let text = |name: &str| self.json()[name].as_str().unwrap_or_default().to_owned();
        Tokens {
            access: text("access_token"),
            refresh: text("refresh_token"),
        }
    }
}

/// A connection to the server. An answer is waited for longer under emulation, where
/// one that takes a second elsewhere has taken more than twenty beside other programs.
pub fn connect(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    let wait = if solarpds_testkit::run::is_emulated() {
        120
    } else {
        20
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(wait)))
        .unwrap();
    stream
}

/// Sends one request on a connection of its own and reads the answer.
/// `headers` are whole lines.
pub fn request(server: &Server, method: &str, target: &str, headers: &str, body: &str) -> Reply {
    let mut stream = connect(server);
    write!(
        stream,
        "{method} {target} HTTP/1.1\r\nHost: {HOST}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    read_reply(&mut stream, method == "HEAD")
}

/// Reads one answer that has a length.
pub fn read_reply(stream: &mut TcpStream, head_only: bool) -> Reply {
    let mut got = Vec::new();
    let mut piece = [0u8; 65536];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "ended after {:?}", String::from_utf8_lossy(&got));
        got.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8(got[..end].to_vec()).unwrap();
    let mut body = got.split_off(end + 4);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap()[9..12].parse().unwrap();
    let headers: Vec<(String, String)> = lines
        .map(|line| {
            let (name, value) = line.split_once(": ").unwrap();
            (name.to_ascii_lowercase(), value.to_owned())
        })
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .map_or(0, |(_, value)| value.parse().unwrap());
    while !head_only && body.len() < length {
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the body was cut short");
        body.extend_from_slice(&piece[..n]);
    }
    Reply {
        status,
        headers,
        body,
    }
}
