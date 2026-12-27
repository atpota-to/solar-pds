//! What every method for spaces does alike, over real connections: what its
//! answers say to caches and to a page's script, who is refused before
//! anything is looked at, what is refused while the power is out, and what
//! is passed on and what is not. What each of them is for has tests of its
//! own, and nothing here says what one answers once it is let through.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_server::Limits;
use solarpds_store::PowerState;
use space_support::oauth::{Client, Reply, now, read_reply};
use space_support::syncer::Syncer;
use space_support::{Person, Server, Session, World, patience, start, start_with};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// Who may ask a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    /// An account here, with OAuth.
    Account,
    /// The same, or anyone with a credential.
    Reader,
    /// Anyone with a credential.
    Credential,
    /// Another server.
    Service,
    /// Anyone.
    Anyone,
}
use Who::{Account, Anyone, Credential, Reader, Service};

/// The methods: the name after `com.atproto.`, the type of the body if it is
/// asked with `POST`, and who may ask.
const METHODS: [(&str, Option<&str>, Who); 29] = {
    const JSON: Option<&str> = Some("application/json");
    const STAR: Option<&str> = Some("application/vnd.dasl.star");
    [
        ("space.createRecord", JSON, Account),
        ("space.putRecord", JSON, Account),
        ("space.deleteRecord", JSON, Account),
        ("space.applyWrites", JSON, Account),
        ("space.clearRecords", JSON, Account),
        ("space.getRecord", None, Reader),
        ("space.listRecords", None, Reader),
        ("space.getLatestCommit", None, Reader),
        ("space.listRepoOps", None, Reader),
        ("space.getRepo", None, Reader),
        ("space.listBlobs", None, Reader),
        ("space.getBlob", None, Reader),
        ("space.listSpaces", None, Account),
        ("space.getDelegationToken", None, Account),
        ("space.createSpace", JSON, Account),
        ("space.updateSpace", JSON, Account),
        ("space.deleteSpace", JSON, Account),
        ("space.getSpace", None, Account),
        ("space.removeWriter", JSON, Account),
        ("memberspace.putMembers", JSON, Account),
        ("memberspace.removeMembers", JSON, Account),
        ("memberspace.listMembers", None, Account),
        ("space.authorizeSpaceSync", JSON, Anyone),
        ("space.listWriters", None, Credential),
        ("space.importRepo", STAR, Account),
        ("space.importSpaceMeta", STAR, Account),
        ("space.exportSpaceMeta", None, Account),
        ("space.notifyRepoUpdate", JSON, Service),
        ("space.notifyCredentialsRevoked", JSON, Service),
    ]
};

/// Asks for one of them the way it is asked, with a body if it takes one.
fn ask(server: &Server, name: &str, kind: Option<&str>, headers: &str) -> Reply {
    let target = format!("com.atproto.{name}");
    match kind {
        None => server.ask("GET", &target, headers, ""),
        Some(kind) => {
            let headers = format!("Content-Type: {kind}\r\n{headers}");
            server.ask("POST", &target, &headers, "{}")
        }
    }
}

/// The same from an app someone is signed in to.
fn ask_signed_in(session: &Session<'_>, name: &str, kind: Option<&str>, headers: &str) -> Reply {
    let path = format!("/xrpc/com.atproto.{name}");
    match kind {
        None => session.call("GET", &path, headers, ""),
        Some(kind) => {
            let headers = format!("Content-Type: {kind}\r\n{headers}");
            session.call("POST", &path, &headers, "{}")
        }
    }
}

/// Holds an answer to what every one of these has.
fn assert_dressed(reply: &Reply, what: &str) {
    let lines = |name: &str| {
        let own = |(there, value): &(String, String)| (there == name).then(|| value.clone());
        reply.headers.iter().filter_map(own).collect::<Vec<_>>()
    };
    let has = |name: &str, value: &str| {
        let all = lines(name);
        all.iter()
            .flat_map(|line| line.split(','))
            .any(|one| one.trim().eq_ignore_ascii_case(value))
    };
    assert_eq!(lines("cache-control"), ["private, no-store"], "{what}");
    assert!(has("vary", "Authorization"), "{what}");
    // What a repo's own server puts on an answer to be checked by, and what
    // a client that is refused goes by.
    for name in [
        "Atproto-Space-Commit",
        "Atproto-Space-Record",
        "Signature-Input",
        "Signature",
        "DPoP-Nonce",
        "WWW-Authenticate",
        "Retry-After",
    ] {
        assert!(has("access-control-expose-headers", name), "{what}: {name}");
    }
    assert_eq!(lines("access-control-allow-origin"), ["*"], "{what}");
}

/// Someone called Ann on a server of her own.
fn ann() -> (Server, Person) {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let server = start(&world, "one.test", &[&ann]);
    (server, ann)
}

/// What an app asks for that may do anything an app password may.
const ALL: &str = "atproto transition:generic";

#[test]
fn every_answer_is_kept_out_of_caches_and_can_be_read_by_a_page() {
    let (server, ann) = ann();
    let phone = server.app_password(&ann);
    for (name, kind, _) in METHODS {
        let target = format!("com.atproto.{name}");
        assert_dressed(&ask(&server, name, kind, ""), name);
        assert_dressed(&ask(&server, name, kind, &phone), name);
        // Asked the wrong way, it is told so, and not answered.
        let (wrong, right) = match kind {
            None => ("POST", "GET"),
            Some(_) => ("GET", "POST"),
        };
        for method in [wrong, "PUT", "DELETE"] {
            let refused = server.ask(method, &target, "", "");
            assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{name}");
            let said = format!("Incorrect HTTP method ({method}) expected {right}");
            assert_eq!(refused.json()["message"], said.as_str());
            assert_dressed(&refused, name);
        }
        // A browser asks this before it sends what a page wants sent.
        let wanted = "authorization, dpop, atproto-space-audience, accept-signature";
        let asks = format!("Access-Control-Request-Headers: {wanted}\r\n");
        let told = server.ask("OPTIONS", &target, &asks, "");
        assert_eq!(told.status, 204, "{name}");
        assert_eq!(told.header("access-control-allow-headers"), Some(wanted));
        assert_dressed(&told, name);
    }
    for name in ["space.getNothing", "personalspace.anything", "space."] {
        let unknown = ask(&server, name, None, "");
        assert_eq!(unknown.error(), (501, "MethodNotImplemented".into()));
        assert_dressed(&unknown, name);
    }
    // A MAC is made for whoever asked for it, on the four that have one.
    for (name, kind, _) in METHODS {
        let reply = ask(&server, name, kind, "");
        let vary = reply.header("vary").unwrap().to_owned();
        let signs = [
            "space.getRecord",
            "space.getLatestCommit",
            "space.listRepoOps",
            "space.getRepo",
        ];
        assert_eq!(
            vary.contains("Accept-Signature"),
            signs.contains(&name),
            "{name}: {vary}"
        );
    }
    // The rest of the server is as it was.
    let other = server.ask("GET", "com.atproto.server.describeServer", "", "");
    assert_ne!(other.header("cache-control"), Some("private, no-store"));
}

#[test]
fn a_page_that_uses_dpop_is_told_its_nonce_with_a_refusal_too() {
    let (server, ann) = ann();
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    *app.nonce.borrow_mut() = None;
    let url = "https://one.test/xrpc/com.atproto.space.listSpaces";
    let access = &session.access;
    let proof = app.proof("GET", url, Some(access), json!({}));
    let headers = format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n");
    let refused = ask(&server, "space.listSpaces", None, &headers);
    assert_eq!(refused.error(), (401, "use_dpop_nonce".into()));
    assert!(refused.header("dpop-nonce").is_some());
    assert_dressed(&refused, "a refusal for want of a nonce");
}

#[test]
fn an_app_password_is_refused_by_all_of_them_in_the_same_words() {
    let (server, ann) = ann();
    let phone = server.app_password(&ann);
    for (name, kind, who) in METHODS {
        let refused = ask(&server, name, kind, &phone);
        let words = refused.json()["message"] == "Bad token scope";
        if who == Anyone {
            // The header is not looked at.
            assert!(!words, "{name}: {}", refused.text());
            continue;
        }
        assert!(words, "{name}: {}", refused.text());
        assert_eq!(refused.error(), (400, "InvalidToken".into()), "{name}");
    }
}

#[test]
fn who_brings_nothing_or_the_wrong_thing_is_told_what_is_missing() {
    let (server, ann) = ann();
    let mut syncer = Syncer::new(1);
    let space = format!("at:space/{}/com.example.group/self", ann.did);
    syncer.forge(&ann, &space, json!({}));
    let credential = syncer.headers(&ann.did);
    for (name, kind, who) in METHODS {
        let nothing = ask(&server, name, kind, "").error();
        let shown = ask(&server, name, kind, &credential);
        match who {
            Account | Reader => assert_eq!(nothing, (401, "AuthMissing".into()), "{name}"),
            Credential | Service => assert_eq!(nothing, (401, "MissingJwt".into()), "{name}"),
            Anyone => {}
        }
        let unexpected = shown.json()["message"] == "Unexpected authorization type";
        assert_eq!(unexpected, who == Account, "{name}: {}", shown.text());
        if who == Account {
            assert_eq!(shown.error(), (400, "InvalidToken".into()), "{name}");
        }
    }
}

#[test]
fn a_body_has_to_be_there_and_be_what_it_is_taken_for() {
    let (server, ann) = ann();
    let app = Client::public(2);
    let session = server.sign_in(&ann, &app, ALL);
    for (name, kind, who) in METHODS {
        let Some(kind) = kind else {
            continue;
        };
        let path = format!("/xrpc/com.atproto.{name}");
        let asks = |headers: &str, body: &str| match who {
            Account => session.call("POST", &path, headers, body),
            Service => {
                let method = &path["/xrpc/".len()..];
                // Whoever brings none is told that first.
                let nobody = server.ask("POST", method, headers, body);
                assert_eq!(nobody.error(), (401, "MissingJwt".into()), "{name}");
                assert_dressed(&nobody, name);
                let token = ann.service_token(&ann.did, method, json!({}));
                server.ask("POST", method, &format!("{headers}{token}"), body)
            }
            _ => server.ask("POST", &path["/xrpc/".len()..], headers, body),
        };
        let typed = format!("Content-Type: {kind}\r\n");
        for (headers, body, said) in [
            (
                typed.as_str(),
                "",
                "A request body is expected but none was provided",
            ),
            (
                "",
                "{}",
                "Request encoding (Content-Type) required but not provided",
            ),
            (
                "Content-Type: text/plain; charset=utf-8\r\n",
                "{}",
                "Wrong request encoding (Content-Type): text/plain",
            ),
        ] {
            let refused = asks(headers, body);
            assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{name}");
            assert_eq!(refused.json()["message"], said, "{name}");
            assert_dressed(&refused, name);
        }
        // It may say more than its type, and shout it.
        let loud = format!("Content-Type: {}; charset=utf-8\r\n", kind.to_uppercase());
        let taken = asks(&loud, "{}").text();
        assert!(!taken.contains("encoding"), "{name}: {taken}");
    }
}

#[test]
fn a_packed_body_is_refused_by_name_and_not_unpacked() {
    let (server, ann) = ann();
    let app = Client::public(2);
    let session = server.sign_in(&ann, &app, ALL);
    for (name, kind, who) in METHODS {
        let ask = |encoding: &str| match who {
            Account => ask_signed_in(&session, name, kind, encoding),
            // Whoever brings no token is told that first.
            Service => {
                let method = format!("com.atproto.{name}");
                let token = ann.service_token(&ann.did, &method, json!({}));
                ask(&server, name, kind, &format!("{encoding}{token}"))
            }
            _ => ask(&server, name, kind, encoding),
        };
        let taken = ask("").error();
        for (encoding, said) in [
            ("gzip", "gzip"),
            ("identity, br", "br"),
            ("identity\r\nContent-Encoding: x\"y", "x\"y"),
        ] {
            let refused = ask(&format!("Content-Encoding: {encoding}\r\n"));
            if kind.is_none() {
                // One that takes no body does not look at how it is packed.
                assert_eq!(refused.error(), taken, "{name}");
                continue;
            }
            let how = (415, "UnsupportedMediaTypeError".into());
            assert_eq!(refused.error(), how, "{name}: {encoding}");
            let words = format!("unsupported content encoding \"{said}\"");
            assert_eq!(refused.json()["message"], words, "{name}");
            assert_dressed(&refused, name);
        }
        for encoding in ["identity", "Identity, identity", ""] {
            let plain = ask(&format!("Content-Encoding: {encoding}\r\n"));
            assert_eq!(plain.error(), taken, "{name}: {encoding}");
        }
    }
}

#[test]
fn nothing_is_written_while_writes_are_closed_and_what_only_reads_goes_on() {
    let (server, ann) = ann();
    let app = Client::public(3);
    let session = server.sign_in(&ann, &app, ALL);
    let store = server.store();
    let made = now() * 1_000_000;
    let closed = |reply: &Reply| {
        let message = reply.json()["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        reply.status == 503 && message.starts_with("Writes are closed")
    };
    for state in [
        PowerState::WindingDown,
        PowerState::Asleep,
        PowerState::Waking,
    ] {
        store.set_power(state, Some(1234), made).unwrap();
        for (name, kind, who) in METHODS {
            let reply = match who {
                Account => ask_signed_in(&session, name, kind, ""),
                _ => ask(&server, name, kind, ""),
            };
            // Two of those that write have something to do without the
            // store, and say themselves what they could not do.
            let writes = kind.is_some()
                && !["space.authorizeSpaceSync", "space.notifyCredentialsRevoked"].contains(&name);
            assert_eq!(closed(&reply), writes, "{name}: {}", reply.text());
            if writes {
                assert_eq!(reply.header("retry-after"), Some("1234"), "{name}");
                assert_dressed(&reply, name);
            }
        }
    }
    store.set_power(PowerState::Awake, None, made).unwrap();
    for (name, kind, _) in METHODS {
        assert!(!closed(&ask_signed_in(&session, name, kind, "")), "{name}");
    }
}

#[test]
fn no_token_is_made_or_believed_while_the_clock_may_be_behind() {
    let (server, ann) = ann();
    let app = Client::public(4);
    let session = server.sign_in(&ann, &app, ALL);
    let store = server.store();
    let made = now() * 1_000_000;
    let mut syncer = Syncer::new(2);
    let space = format!("at:space/{}/com.example.group/self", ann.did);
    syncer.forge(&ann, &space, json!({}));
    let credential = syncer.headers(&ann.did);
    let waking = |reply: &Reply| {
        let message = reply.json()["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        reply.status == 503 && message.starts_with("The server is waking")
    };
    store.set_power(PowerState::Waking, Some(45), made).unwrap();
    for (name, kind, who) in METHODS {
        let brought = ask(&server, name, kind, &credential);
        let believes = matches!(who, Reader | Credential)
            || ["space.authorizeSpaceSync", "space.notifyCredentialsRevoked"].contains(&name);
        assert_eq!(waking(&brought), believes, "{name}: {}", brought.text());
        if believes {
            assert_eq!(brought.header("retry-after"), Some("45"), "{name}");
            assert_dressed(&brought, name);
        }
        // An account's own session says nothing of the time that matters
        // here, unless a token is to be made for it.
        if matches!(who, Account | Reader) && kind.is_none() {
            let own = ask_signed_in(&session, name, kind, "");
            assert_eq!(waking(&own), name == "space.getDelegationToken", "{name}");
        }
    }
    // While it winds down it still knows the time.
    store
        .set_power(PowerState::WindingDown, None, made)
        .unwrap();
    assert!(!waking(&ask(&server, "space.getRecord", None, &credential)));
}

/// A service on this machine that answers everything alike and keeps the
/// first line of what it was asked.
fn service() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0; 4096];
            while !got.windows(4).any(|end| end == b"\r\n\r\n") {
                let n = stream.read(&mut piece).unwrap();
                assert!(n > 0, "the request ended early");
                got.extend_from_slice(&piece[..n]);
            }
            let line = String::from_utf8_lossy(&got);
            kept.lock()
                .unwrap()
                .push(line.lines().next().unwrap().to_owned());
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                  Content-Length: 14\r\nConnection: close\r\n\r\n{\"service\":1}\n",
            );
        }
    });
    (url, asked)
}

#[test]
fn a_method_for_spaces_is_passed_on_only_if_it_is_not_here_and_a_service_is_named() {
    let (url, asked) = service();
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let appview = "did:web:api.bsky.app#bsky_appview";
    let services = [(appview, url)];
    let server = start_with(&world, "one.test", &[&ann], Limits::default(), &services);
    let app = Client::public(5);
    let scope = format!("{ALL} rpc:*?aud={}", appview.replace('#', "%23"));
    let session = server.sign_in(&ann, &app, &scope);
    let named = |session: &Session<'_>, name: &str, service: &str| {
        let headers = match service {
            "" => String::new(),
            service => format!("atproto-proxy: {service}\r\n"),
        };
        ask_signed_in(session, name, None, &headers)
    };
    let to = |name: &str, service: &str| named(&session, name, service);
    let asked = || std::mem::take(&mut *asked.lock().unwrap());
    // Any other unknown name goes to the AppView by itself. These do not:
    // they would tell it which spaces someone is in.
    let other = session.get("app.bsky.actor.getPreferencesNot");
    assert_eq!((other.status, asked().len()), (200, 1), "{}", other.text());
    for service in ["", "did:web:nobody.example.com#it", "nonsense"] {
        let refused = to("space.getNothing", service);
        assert_eq!(refused.status, 501, "{service}: {}", refused.text());
        assert!(asked().is_empty(), "{service}");
    }
    let passed = to("space.getNothing", appview);
    assert_eq!(passed.status, 200, "{}", passed.text());
    assert_eq!(asked(), ["GET /xrpc/com.atproto.space.getNothing HTTP/1.1"]);
    // An app that was let do what an app password does was not let do this.
    let another = Client::public(6);
    let session_without = server.sign_in(&ann, &another, ALL);
    let refused = named(&session_without, "space.getNothing", appview);
    assert_eq!(refused.status, 403, "{}", refused.text());
    assert!(asked().is_empty());
    // One that is here is answered here, whoever is named.
    for (name, kind, _) in METHODS {
        let headers = format!("atproto-proxy: {appview}\r\n");
        ask_signed_in(&session, name, kind, &headers);
    }
    assert!(asked().is_empty());
}

/// Sends this and gives everything that comes until the connection ends.
fn exchange(server: &Server, sent: &str) -> String {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    stream.write_all(sent.as_bytes()).unwrap();
    let mut got = String::new();
    stream.read_to_string(&mut got).unwrap();
    got
}

#[test]
fn a_head_is_what_the_answer_would_begin_with_and_an_old_client_is_answered() {
    let (server, _) = ann();
    let target = "com.atproto.space.getRecord";
    let whole = server.ask("GET", target, "", "");
    let head = server.ask("HEAD", target, "", "");
    assert_eq!(head.status, whole.status);
    let without_date = |reply: &Reply| {
        let mut headers = reply.headers.clone();
        headers.retain(|(name, _)| name != "date");
        headers
    };
    assert_eq!(without_date(&head), without_date(&whole));
    assert!(!whole.body.is_empty());
    // Nothing follows the head: the next answer does.
    let two = format!(
        "HEAD /xrpc/{target} HTTP/1.1\r\nHost: one.test\r\n\r\n\
         GET /xrpc/{target} HTTP/1.1\r\nHost: one.test\r\nConnection: close\r\n\r\n"
    );
    let got = exchange(&server, &two);
    assert_eq!(got.matches("HTTP/1.1 401").count(), 2, "{got}");
    assert_eq!(got.matches("AuthMissing\"").count(), 1, "{got}");
    // A procedure has no head of its own.
    let refused = server.ask("HEAD", "com.atproto.space.createRecord", "", "");
    assert_eq!(refused.status, 400);
    // The connection of a client of HTTP/1.0 ends with its answer.
    let old = exchange(
        &server,
        &format!("GET /xrpc/{target} HTTP/1.0\r\nHost: one.test\r\n\r\n"),
    );
    assert!(old.contains(" 401 ") && old.ends_with('}'), "{old}");
    assert!(old.contains("cache-control: private, no-store"), "{old}");
}

#[test]
fn a_connection_goes_on_after_a_refusal_unless_there_is_a_body_nobody_read() {
    let (server, _) = ann();
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    for _ in 0..3 {
        for (name, kind, who) in METHODS {
            if kind.is_none() && who != Credential {
                write!(
                    stream,
                    "GET /xrpc/com.atproto.{name} HTTP/1.1\r\nHost: one.test\r\n\r\n"
                )
                .unwrap();
                assert_eq!(read_reply(&mut stream, false).status, 401, "{name}");
            }
        }
    }
    // The body here is a request, and is not to be taken for one.
    let inner = "GET /xrpc/_health HTTP/1.1\r\nHost: one.test\r\n\r\n";
    let outer = format!(
        "POST /xrpc/com.atproto.space.createRecord HTTP/1.1\r\nHost: one.test\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{inner}",
        inner.len()
    );
    let got = exchange(&server, &outer);
    assert_eq!(got.matches("HTTP/1.1").count(), 1, "{got}");
    assert!(got.starts_with("HTTP/1.1 401 "), "{got}");
    assert!(got.contains("connection: close"), "{got}");
}
