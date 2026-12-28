//! Requests that come with an OAuth token: what each method needs of what
//! the person agreed to, the ways round that an app might try, and what
//! every answer to a client that uses DPoP carries.
//!
//! Requests for other services go to a stand-in on this machine, which
//! keeps what it was sent.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    Client, DID, HANDLE, HOST, ORIGIN, Reply, Server, Tokens, claims, connect, now, read_reply,
    request, start, start_with,
};
use serde_json::{Value, json};
use solarpds_server::Limits;
use solarpds_store::Store;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

/// Where a request goes that names no service.
const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
/// The service at the same DID that phones' notifications come from.
const NOTIF: &str = "did:web:api.bsky.app#bsky_notif";
/// Private messages.
const CHAT: &str = "did:web:api.bsky.chat#bsky_chat";
/// Whoever makes the custom feed the tests ask for.
const FEED_MAKER: &str = "did:web:feeds.example.com";
/// The collection the tests write to.
const POST: &str = "app.bsky.feed.post";
/// A blob that has to wait its turn to be sent, among the exports.
const LARGE: usize = 3 * 1024 * 1024;
/// The header of a body that is JSON.
const JSON: &str = "Content-Type: application/json\r\n";

/// A request as the stand-in saw it.
#[derive(Debug, Clone)]
struct Seen {
    /// The request line and the headers, as sent.
    head: String,
    /// The body.
    body: Vec<u8>,
}

impl Seen {
    /// A header's value.
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (n, value) = line.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }

    /// Where it went.
    fn target(&self) -> &str {
        self.head.split(' ').nth(1).unwrap()
    }

    /// What its service token says.
    fn service_token(&self) -> Value {
        let header = self.header("authorization").expect("a service token");
        claims(header.strip_prefix("Bearer ").unwrap())
    }
}

/// Something to do once, while a request waits for its answer.
type Meanwhile = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// Another service, which answers everything with an empty object and with
/// headers of its own that are nobody else's business.
struct Stand {
    /// Where it is.
    url: String,
    /// What it was sent.
    seen: Arc<Mutex<Vec<Seen>>>,
    /// What to do before the next answer.
    meanwhile: Meanwhile,
}

impl Stand {
    /// Starts one.
    fn start() -> Stand {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stand = Stand {
            url: format!("http://{}", listener.local_addr().unwrap()),
            seen: Arc::default(),
            meanwhile: Arc::default(),
        };
        let (seen, meanwhile) = (stand.seen.clone(), stand.meanwhile.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (seen, meanwhile) = (seen.clone(), meanwhile.clone());
                std::thread::spawn(move || answer(stream.unwrap(), &seen, &meanwhile));
            }
        });
        stand
    }

    /// What it was sent since this was last asked.
    fn seen(&self) -> Vec<Seen> {
        std::mem::take(&mut self.seen.lock().unwrap())
    }

    /// The one request it was sent since then.
    fn only(&self) -> Seen {
        let mut seen = self.seen();
        assert_eq!(seen.len(), 1, "{seen:?}");
        seen.remove(0)
    }

    /// Has `this` done once, while the next request waits for its answer.
    fn meanwhile(&self, this: impl FnOnce() + Send + 'static) {
        *self.meanwhile.lock().unwrap() = Some(Box::new(this));
    }
}

/// Answers one request to the stand-in.
fn answer(
    mut stream: TcpStream,
    seen: &Mutex<Vec<Seen>>,
    meanwhile: &Mutex<Option<Box<dyn FnOnce() + Send>>>,
) {
    let mut got = Vec::new();
    let mut piece = [0u8; 4096];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the request ended early");
        got.extend_from_slice(&piece[..n]);
    };
    let mut request = Seen {
        head: String::from_utf8(got[..end].to_vec()).unwrap(),
        body: got[end + 4..].to_vec(),
    };
    let length = request
        .header("content-length")
        .map_or(0, |length| length.parse().unwrap());
    while request.body.len() < length {
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the body was cut short");
        request.body.extend_from_slice(&piece[..n]);
    }
    let body = if request
        .target()
        .contains("collection=app.bsky.feed.generator")
    {
        json!({"uri": "at://x", "value": {"did": FEED_MAKER}}).to_string()
    } else {
        "{}".into()
    };
    seen.lock().unwrap().push(request);
    let this = meanwhile.lock().unwrap().take();
    if let Some(this) = this {
        this();
    }
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nDPoP-Nonce: theirs\r\n\
         Cache-Control: public, max-age=600\r\nVary: Origin\r\n\
         WWW-Authenticate: DPoP error=\"use_dpop_nonce\"\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A server whose other services are all the stand-in.
fn start_with_stand(name: &str) -> (Server, Stand) {
    let stand = Stand::start();
    let services = [APPVIEW, NOTIF, CHAT].map(|service| (service, stand.url.clone()));
    (start_with(name, Limits::default(), &services), stand)
}

/// An app that someone has let do `scope`.
struct App<'s> {
    server: &'s Server,
    client: Client,
    tokens: Tokens,
}

impl<'s> App<'s> {
    /// Signs one in. Each has a key of its own.
    fn new(server: &'s Server, scope: &str) -> App<'s> {
        static SEED: AtomicU8 = AtomicU8::new(1);
        let client = Client::public(SEED.fetch_add(1, Ordering::SeqCst).max(1));
        let tokens = client.sign_in(server, scope);
        App {
            server,
            client,
            tokens,
        }
    }

    /// Asks a query.
    fn get(&self, target: &str) -> Reply {
        self.ask("GET", target, "", "")
    }

    /// Asks a procedure that takes JSON.
    fn post(&self, nsid: &str, input: &Value) -> Reply {
        self.ask("POST", nsid, JSON, &input.to_string())
    }

    /// Uploads a file.
    fn upload(&self, content_type: &str, body: &str) -> Reply {
        let header = format!("Content-Type: {content_type}\r\n");
        self.ask("POST", "com.atproto.repo.uploadBlob", &header, body)
    }

    /// Asks anything.
    fn ask(&self, method: &str, target: &str, headers: &str, body: &str) -> Reply {
        let access = &self.tokens.access;
        self.client
            .call(self.server, access, method, target, headers, body)
    }

    /// The two headers a request needs, as whole lines, with a proof as
    /// `more` has it.
    fn proof(&self, method: &str, path: &str, more: Value) -> String {
        let access = &self.tokens.access;
        let url = format!("{ORIGIN}{path}");
        let proof = self.client.proof(method, &url, Some(access), more);
        format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n")
    }

    /// Has a nonce that will do for the next minute, for a request that is
    /// not to be sent twice.
    fn ready(self) -> Self {
        assert_eq!(self.get("com.atproto.server.getSession").status, 200);
        self
    }

    /// Ends its session, as someone does on the page or the command line.
    fn sign_out(&self) {
        end_sessions(&self.server.path);
    }
}

/// Ends every app's session.
fn end_sessions(path: &Path) {
    let store = Store::open(path).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    assert!(!store.end_oauth_sessions(&account).unwrap().is_empty());
}

/// A post, to be made in `collection`.
fn write_of(collection: &str) -> Value {
    json!({
        "repo": DID,
        "collection": collection,
        "rkey": "one",
        "validate": false,
        "record": {"$type": collection, "text": "hello", "createdAt": "2026-12-22T00:00:00Z"},
    })
}

/// One write of a batch.
fn write_in(action: &str, collection: &str, rkey: &str) -> Value {
    let mut write = json!({
        "$type": format!("com.atproto.repo.applyWrites#{action}"),
        "collection": collection,
        "rkey": rkey,
    });
    if action != "delete" {
        write["value"] =
            json!({"$type": collection, "text": rkey, "createdAt": "2026-12-22T00:00:00Z"});
    }
    write
}

/// How many records there are in a collection.
fn records(server: &Server, collection: &str) -> usize {
    let target =
        format!("/xrpc/com.atproto.repo.listRecords?repo={DID}&collection={collection}&limit=100");
    let reply = request(server, "GET", &target, "", "");
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()["records"].as_array().unwrap().len()
}

/// Checks that something was refused because the person did not agree to
/// it, and that the app is told to ask for `scope`.
fn missing(reply: &Reply, scope: &str, what: &str) {
    assert_eq!(
        (reply.status, reply.json()),
        (
            403,
            json!({
                "error": "ScopeMissingError",
                "message": format!("Missing required scope \"{scope}\""),
            })
        ),
        "{what}"
    );
}

/// Checks that an answer has all that a client which uses DPoP needs, and
/// each once. One to a request with a token is to be stored nowhere besides.
fn marked(reply: &Reply, what: &str) {
    for (name, value) in [
        ("dpop-nonce", None),
        ("access-control-expose-headers", None),
        ("access-control-allow-origin", Some("*")),
        ("cache-control", None),
        ("vary", None),
    ] {
        let all: Vec<&str> = reply
            .headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(all.len(), 1, "{what}: {name} in {:?}", reply.headers);
        if let Some(value) = value {
            assert_eq!(all[0], value, "{what}: {name}");
        }
    }
    // The front door is another for a browser, so its answer varies by more.
    let varies = reply.header("vary").unwrap();
    assert!(
        varies.split(", ").any(|by| by == "Authorization"),
        "{what}: {varies}"
    );
    let kept = reply.header("cache-control").unwrap();
    assert!(
        ["private", "private, no-store"].contains(&kept),
        "{what}: {kept}"
    );
    assert_ne!(reply.header("dpop-nonce"), Some("theirs"), "{what}");
    // An answer to a write has more of them, which say what is left to write.
    let exposed = reply.header("access-control-expose-headers").unwrap();
    let mut exposed: Vec<&str> = exposed.split(", ").collect();
    for name in ["DPoP-Nonce", "Retry-After", "WWW-Authenticate"] {
        assert!(exposed.contains(&name), "{what}: {exposed:?}");
    }
    let all = exposed.len();
    exposed.sort_unstable();
    exposed.dedup();
    assert_eq!(exposed.len(), all, "{what}: one of them twice");
}

/// An access token of an app password's session.
fn session(server: &Server) -> String {
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        JSON,
        &json!({"identifier": HANDLE, "password": server.app_password}).to_string(),
    );
    reply.json()["accessJwt"].as_str().unwrap().to_owned()
}

/// Writes a request's head, and reads what the server says to it before it
/// has the body: that the client may go on.
fn head_taken(stream: &mut TcpStream, head: &str) {
    write!(stream, "{head}Expect: 100-continue\r\n\r\n").unwrap();
    let mut got = [0u8; 25];
    stream.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"HTTP/1.1 100 Continue\r\n\r\n");
}

/// One thing to ask, and what it takes.
struct Ask {
    method: &'static str,
    target: String,
    headers: String,
    body: String,
    /// The scopes it needs, all of them.
    needs: Vec<String>,
    /// Wider scopes that allow it too.
    wider: Vec<String>,
    /// Scopes that come close.
    close: Vec<String>,
    /// Whether `transition:generic` allows it.
    generic: bool,
}

/// The scope for a method of a service.
fn rpc(lxm: &str, aud: &str) -> String {
    format!("rpc:{lxm}?aud={}", aud.replace('#', "%23"))
}

/// Something to ask in every way there is of asking.
fn everything() -> Vec<Ask> {
    let write = |nsid: &'static str, body: Value, actions: &str, others: &str| Ask {
        method: "POST",
        target: nsid.into(),
        headers: JSON.into(),
        body: body.to_string(),
        needs: vec![format!("repo:{POST}?{actions}")],
        wider: vec![
            format!("repo:*?{actions}"),
            format!("repo:{POST}"),
            format!("repo?collection=app.bsky.feed.like&collection={POST}"),
        ],
        close: vec![
            format!("repo:{POST}?{others}"),
            "repo:app.bsky.feed.like".into(),
            "repo:app.bsky.feed.Post".into(),
        ],
        generic: true,
    };
    let call = |method, target: &str, to: Option<&str>, body: &str| {
        let lxm = target.split('?').next().unwrap();
        let service = to.unwrap_or(APPVIEW);
        Ask {
            method,
            target: target.into(),
            headers: to.map_or(String::new(), |to| format!("atproto-proxy: {to}\r\n"))
                + if method == "POST" { JSON } else { "" },
            body: body.into(),
            needs: vec![rpc(lxm, service)],
            wider: vec![
                rpc("*", service),
                format!("rpc:{lxm}?aud=*"),
                format!(
                    "rpc?lxm=app.bsky.actor.getProfile&lxm={lxm}&aud={}",
                    service.replace('#', "%23")
                ),
            ],
            close: vec![
                rpc(lxm, "did:web:api.example.com#bsky_appview"),
                rpc(lxm, "did:web:api.bsky.app#other"),
                rpc("app.bsky.actor.getProfile", "*"),
                rpc("*", "did:web:api.example.com#bsky_appview"),
            ],
            generic: true,
        }
    };
    let feed = format!("app.bsky.feed.getFeed?feed=at://{DID}/app.bsky.feed.generator/cats");
    vec![
        write(
            "com.atproto.repo.createRecord",
            {
                let mut write = write_of(POST);
                write.as_object_mut().unwrap().remove("rkey");
                write
            },
            "action=create",
            "action=update&action=delete",
        ),
        write(
            "com.atproto.repo.putRecord",
            write_of(POST),
            "action=create&action=update",
            "action=create&action=delete",
        ),
        write(
            "com.atproto.repo.deleteRecord",
            json!({"repo": DID, "collection": POST, "rkey": "nothing"}),
            "action=delete",
            "action=create&action=update",
        ),
        write(
            "com.atproto.repo.applyWrites",
            json!({"repo": DID, "validate": false, "writes": [
                {"$type": "com.atproto.repo.applyWrites#create", "collection": POST,
                 "value": {"text": "a"}},
            ]}),
            "action=create",
            "action=update&action=delete",
        ),
        Ask {
            method: "POST",
            target: "com.atproto.repo.uploadBlob".into(),
            headers: "Content-Type: image/png\r\n".into(),
            body: "a picture".into(),
            needs: vec!["blob:image/png".into()],
            wider: vec![
                "blob:image/*".into(),
                "blob:*/*".into(),
                "blob?accept=video/mp4&accept=image/png".into(),
            ],
            close: vec!["blob:image/jpeg".into(), "blob:video/*".into()],
            generic: true,
        },
        call("GET", "app.bsky.actor.getPreferences", None, ""),
        call(
            "POST",
            "app.bsky.actor.putPreferences",
            None,
            r#"{"preferences":[]}"#,
        ),
        call("GET", "app.bsky.feed.getTimeline?limit=3", None, ""),
        call("GET", "app.bsky.feed.getTimeline", Some(APPVIEW), ""),
        call("POST", "app.bsky.graph.muteActor", None, r#"{"actor":"x"}"#),
        Ask {
            needs: vec![
                rpc("app.bsky.feed.getFeed", APPVIEW),
                rpc("app.bsky.feed.getFeedSkeleton", APPVIEW),
            ],
            wider: vec![
                rpc("*", APPVIEW),
                format!(
                    "{} {}",
                    rpc("app.bsky.feed.getFeed", "*"),
                    rpc("app.bsky.feed.getFeedSkeleton", "*")
                ),
            ],
            close: vec![
                rpc("app.bsky.feed.getFeed", APPVIEW),
                rpc("app.bsky.feed.getFeedSkeleton", "*"),
                format!(
                    "{} {}",
                    rpc("app.bsky.feed.getFeed", APPVIEW),
                    rpc("app.bsky.feed.getFeedSkeleton", FEED_MAKER)
                ),
            ],
            ..call("GET", &feed, None, "")
        },
        Ask {
            wider: vec![
                rpc("app.bsky.notification.registerPush", NOTIF),
                rpc("app.bsky.notification.registerPush", "*"),
            ],
            ..call("POST", "app.bsky.notification.registerPush", None, "{}")
        },
        Ask {
            generic: false,
            wider: vec![
                rpc("*", CHAT),
                rpc("chat.bsky.convo.listConvos", "*"),
                "transition:chat.bsky".into(),
            ],
            ..call("GET", "chat.bsky.convo.listConvos", Some(CHAT), "")
        },
        // The same without a word of the service, which is meant all the same.
        Ask {
            generic: false,
            needs: vec![rpc("chat.bsky.convo.getLog", CHAT)],
            wider: vec!["transition:chat.bsky".into()],
            close: vec![rpc("chat.bsky.convo.getLog", APPVIEW)],
            ..call("GET", "chat.bsky.convo.getLog", None, "")
        },
        {
            let query = format!(
                "?lxm=app.bsky.video.getUploadLimits&aud={}",
                APPVIEW.replace('#', "%23")
            );
            let lxm = "app.bsky.video.getUploadLimits";
            Ask {
                target: format!("com.atproto.server.getServiceAuth{query}"),
                ..call("GET", lxm, None, "")
            }
        },
    ]
}

#[test]
fn each_method_takes_its_own_scope_and_no_other() {
    let (server, stand) = start_with_stand("oauth-scopes");
    let all = everything();
    let nothing = App::new(&server, "atproto");
    let generic = App::new(&server, "atproto transition:generic");
    let every_scope: Vec<String> = all.iter().flat_map(|ask| ask.needs.clone()).collect();
    for ask in &all {
        let send = |app: &App<'_>| app.ask(ask.method, &ask.target, &ask.headers, &ask.body);
        let refused = |scopes: &str, reply: Reply| {
            let what = format!("{} with {scopes}", ask.target);
            assert_eq!(reply.error(), (403, "ScopeMissingError".into()), "{what}");
            marked(&reply, &what);
        };
        let taken = |scopes: &str| {
            let reply = send(&App::new(&server, &format!("atproto {scopes}")));
            let what = format!("{} with {scopes}: {}", ask.target, reply.text());
            assert_eq!(reply.status, 200, "{what}");
            marked(&reply, &what);
        };
        stand.seen();
        refused("nothing", send(&nothing));
        for close in &ask.close {
            refused(close, send(&App::new(&server, &format!("atproto {close}"))));
        }
        // Everything any of the others needs, but not what this one does. A
        // record is made with the scope for a put, and by a batch.
        let writes = |scope: &str| scope.starts_with("repo:");
        let others: Vec<&str> = every_scope
            .iter()
            .filter(|scope| !ask.needs.contains(scope))
            .filter(|scope| !(writes(scope) && ask.needs.iter().any(|needed| writes(needed))))
            .map(String::as_str)
            .collect();
        let others = others.join(" ");
        refused(
            &others,
            send(&App::new(&server, &format!("atproto {others}"))),
        );
        // None of that reached another service.
        assert_eq!(stand.seen().len(), 0, "{}", ask.target);
        taken(&ask.needs.join(" "));
        for wider in &ask.wider {
            taken(wider);
        }
        let reply = send(&generic);
        if ask.generic {
            assert_eq!(reply.status, 200, "{}: {}", ask.target, reply.text());
        } else {
            refused("transition:generic", reply);
        }
    }
}

#[test]
fn an_app_is_told_which_scope_to_ask_for() {
    let (server, _stand) = start_with_stand("oauth-told");
    let app = App::new(&server, "atproto repo:app.bsky.feed.like");
    let send = |nsid: &str, body: Value| app.post(nsid, &body);
    missing(
        &send("com.atproto.repo.createRecord", write_of(POST)),
        "repo:app.bsky.feed.post?action=create",
        "create",
    );
    missing(
        &send("com.atproto.repo.putRecord", write_of(POST)),
        "repo:app.bsky.feed.post?action=create",
        "put",
    );
    missing(
        &app.upload("video/mp4; codecs=x", "x"),
        "blob:video/mp4",
        "upload",
    );
    missing(
        &app.get(&format!(
            "app.bsky.feed.getFeed?feed=at://{DID}/app.bsky.feed.generator/cats"
        )),
        &rpc("app.bsky.feed.getFeed", APPVIEW),
        "feed",
    );
    let half = App::new(
        &server,
        &format!("atproto {}", rpc("app.bsky.feed.getFeed", APPVIEW)),
    );
    missing(
        &half.get(&format!(
            "app.bsky.feed.getFeed?feed=at://{DID}/app.bsky.feed.generator/cats"
        )),
        &rpc("app.bsky.feed.getFeedSkeleton", APPVIEW),
        "skeleton",
    );
}

#[test]
fn a_batch_with_one_write_too_many_writes_nothing() {
    let server = start("oauth-batch");
    let app = App::new(
        &server,
        "atproto repo:app.bsky.feed.post?action=create&action=delete",
    );
    let batch = |writes: Vec<Value>| {
        app.post(
            "com.atproto.repo.applyWrites",
            &json!({"repo": DID, "validate": false, "writes": writes}),
        )
    };
    let many = || -> Vec<Value> {
        (0..20)
            .map(|n| write_in("create", POST, &format!("a{n}")))
            .collect()
    };
    for (last, scope) in [
        (
            write_in("create", "app.bsky.feed.like", "b"),
            "repo:app.bsky.feed.like?action=create",
        ),
        (
            write_in("update", POST, "a1"),
            "repo:app.bsky.feed.post?action=update",
        ),
        (
            write_in("delete", "app.bsky.feed.like", "b"),
            "repo:app.bsky.feed.like?action=delete",
        ),
    ] {
        let mut writes = many();
        writes.push(last.clone());
        missing(&batch(writes), scope, "last");
        // It is looked for before any record is, so that an app learns first
        // what it may not do at all.
        let mut writes = many();
        writes[0]["value"]["$type"] = json!("something.else.entirely");
        writes.insert(10, last);
        missing(&batch(writes), scope, "after one that is wrong");
    }
    for kind in [
        json!("com.atproto.repo.applyWrites#Create"),
        json!("com.atproto.repo.applyWrites#createResult"),
        json!(null),
        json!(["com.atproto.repo.applyWrites#create"]),
    ] {
        let mut writes = many();
        let mut odd = write_in("create", "app.bsky.feed.like", "b");
        odd["$type"] = kind;
        writes.push(odd);
        assert_eq!(batch(writes).error(), (400, "InvalidRequest".into()));
    }
    assert_eq!(records(&server, POST), 0);
    let made = batch(many());
    assert_eq!(made.status, 200, "{}", made.text());
    assert_eq!(records(&server, POST), 20);
    let none = batch(Vec::new());
    assert_eq!(none.status, 200, "{}", none.text());
}

#[test]
fn a_put_needs_both_whether_it_makes_a_record_or_changes_one() {
    let server = start("oauth-put");
    let put = |app: &App<'_>| app.post("com.atproto.repo.putRecord", &write_of(POST));
    let creates = App::new(&server, "atproto repo:app.bsky.feed.post?action=create");
    let updates = App::new(&server, "atproto repo:app.bsky.feed.post?action=update");
    let both = App::new(
        &server,
        "atproto repo:app.bsky.feed.post?action=create&action=update",
    );
    for _ in 0..2 {
        missing(
            &put(&creates),
            "repo:app.bsky.feed.post?action=update",
            "only create",
        );
        missing(
            &put(&updates),
            "repo:app.bsky.feed.post?action=create",
            "only update",
        );
        // The first makes the record, and then it is there.
        assert_eq!(put(&both).status, 200);
    }
}

#[test]
fn what_else_a_write_says_does_not_change_what_it_needs() {
    let server = start("oauth-odd-writes");
    let app = App::new(&server, "atproto repo:app.bsky.feed.post");
    let like = "app.bsky.feed.like";
    let mut odd = Vec::new();
    for (name, value) in [
        ("validate", json!(false)),
        ("validate", json!(true)),
        ("swapCommit", json!(null)),
        ("swapRecord", json!(null)),
        ("type", json!(POST)),
        ("collections", json!([POST])),
    ] {
        let mut write = write_of(like);
        write[name] = value;
        odd.push(write);
    }
    for write in odd {
        for nsid in ["createRecord", "putRecord", "deleteRecord"] {
            let reply = app.post(&format!("com.atproto.repo.{nsid}"), &write);
            assert_eq!(reply.error(), (403, "ScopeMissingError".into()), "{write}");
        }
    }
    // Another's repo is refused before that, by whatever name it goes.
    let mut write = write_of(like);
    write["repo"] = json!("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa");
    let reply = app.post("com.atproto.repo.createRecord", &write);
    assert_eq!(reply.error(), (403, "InvalidToken".into()));
    // Capitals make another collection, and one named twice is no JSON the
    // server reads.
    for collection in [
        "app.bsky.feed.Like",
        "app.bsky.feed.POST",
        "App.bsky.feed.post",
    ] {
        let reply = app.post("com.atproto.repo.createRecord", &write_of(collection));
        assert_eq!(
            reply.error(),
            (403, "ScopeMissingError".into()),
            "{collection}"
        );
    }
    let twice =
        write_of(like)
            .to_string()
            .replacen('{', &format!("{{\"collection\":\"{POST}\","), 1);
    let reply = app.ask("POST", "com.atproto.repo.createRecord", JSON, &twice);
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    // A record that says it is of another kind is refused as ever.
    let mut write = write_of(POST);
    write["record"]["$type"] = json!(like);
    let reply = app.post("com.atproto.repo.createRecord", &write);
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(records(&server, like), 0);
    assert_eq!(records(&server, POST), 0);
}

#[test]
fn a_method_by_another_name_is_not_answered_here() {
    let (server, stand) = start_with_stand("oauth-names");
    let app = App::new(&server, "atproto transition:generic");
    for name in [
        "com.atproto.repo.createRecord.",
        "com.atproto.repo.createRecord/",
        "com.atproto.repo.createRecor%64",
        "com.atproto.repo.createRecord%00",
        "com.atproto.repo.create-Record",
        ".com.atproto.repo.createRecord",
        "/com.atproto.repo.createRecord",
    ] {
        let reply = app.post(name, &write_of(POST));
        assert_eq!(
            reply.error(),
            (501, "MethodNotImplemented".into()),
            "{name}"
        );
        marked(&reply, name);
    }
    // In capitals it is no one's method, and is not passed on, though the app
    // may ask the AppView anything.
    for name in [
        "COM.atproto.repo.createRecord",
        "com.atproto.repo.CreateRecord",
    ] {
        let reply = app.post(name, &write_of(POST));
        assert_eq!(
            reply.error(),
            (501, "MethodNotImplemented".into()),
            "{name}"
        );
        marked(&reply, name);
    }
    assert_eq!(stand.seen().len(), 0);
    assert_eq!(records(&server, POST), 0);
}

/// A service that this server has no address of has to be looked up. That is done only for
/// an app that may ask it, by the name the scope has for it.
#[test]
fn a_service_is_looked_up_only_for_an_app_that_may_ask_it() {
    let (server, stand) = start_with_stand("oauth-looked-up");
    let service = "did:web:feeds.example.com#bsky_fg";
    let lxm = "com.example.getThing";
    let to = format!("atproto-proxy: {service}\r\n");
    let document = "https://feeds.example.com/.well-known/did.json";
    let world = &server.world;
    for scope in [
        "atproto".to_owned(),
        format!("atproto {}", rpc(lxm, APPVIEW)),
        format!("atproto {}", rpc(lxm, "did:web:feeds.example.com#other")),
        format!("atproto {}", rpc("com.example.getOther", service)),
    ] {
        let app = App::new(&server, &scope);
        world.asked();
        missing(&app.ask("GET", lxm, &to, ""), &rpc(lxm, service), &scope);
        assert!(world.asked().is_empty(), "{scope}");
    }
    // Nor is one for a record, which an app may ask of the services that are known with no
    // scope for it.
    let app = App::new(&server, "atproto");
    world.asked();
    let record = "com.atproto.repo.getRecord";
    let query = "repo=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa&collection=app.bsky.feed.post&rkey=a";
    let reply = app.ask("GET", &format!("{record}?{query}"), &to, "");
    missing(&reply, &rpc(record, service), record);
    assert!(world.asked().is_empty());
    // A handle is asked of the AppView, whatever service is named.
    let handle = "com.atproto.identity.resolveHandle?handle=someone.example.com";
    assert_eq!(app.ask("GET", handle, &to, "").status, 200);
    assert_eq!(stand.only().header("authorization"), None);
    assert!(world.asked().is_empty());
    let app = App::new(&server, &format!("atproto {}", rpc(lxm, service)));
    world.asked();
    // There is nothing at that address.
    let reply = app.ask("GET", lxm, &to, "");
    assert_eq!(reply.error(), (503, "ServiceUnavailable".into()));
    assert_eq!(world.asked(), [document]);
    assert_eq!(stand.seen().len(), 0);
}

#[test]
fn naming_a_service_does_not_change_who_answers_a_method_kept_here() {
    let (server, stand) = start_with_stand("oauth-proxy-header");
    let reads = App::new(&server, &format!("atproto {}", rpc("*", APPVIEW)));
    let to = format!("atproto-proxy: {APPVIEW}\r\n");
    let reply = reads.ask(
        "POST",
        "com.atproto.repo.createRecord",
        &format!("{to}{JSON}"),
        &write_of(POST).to_string(),
    );
    missing(&reply, "repo:*?action=create", "a write");
    let reply = reads.ask(
        "POST",
        "com.atproto.repo.uploadBlob",
        &format!("{to}Content-Type: image/png\r\n"),
        "x",
    );
    missing(&reply, "blob:image/png", "an upload");
    let reply = reads.ask("GET", "com.atproto.server.getSession", &to, "");
    assert_eq!(reply.json()["did"], DID);
    // Preferences are the AppView's in name.
    let elsewhere = "did:web:api.example.com#bsky_appview";
    let to = format!("atproto-proxy: {elsewhere}\r\n");
    let reply = reads.ask("GET", "app.bsky.actor.getPreferences", &to, "");
    missing(
        &reply,
        &rpc("app.bsky.actor.getPreferences", elsewhere),
        "preferences",
    );
    let reply = reads.ask(
        "GET",
        "app.bsky.actor.getPreferences",
        "atproto-proxy: did:web:api.bsky.app\r\n",
        "",
    );
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(stand.seen().len(), 0);
}

#[test]
fn a_service_is_sent_a_token_of_its_own_and_never_the_apps() {
    let (server, stand) = start_with_stand("oauth-sent-on");
    let app = App::new(&server, "atproto transition:generic transition:chat.bsky");
    let feed = format!("app.bsky.feed.getFeed?feed=at://{DID}/app.bsky.feed.generator/cats");
    let register = "app.bsky.notification.registerPush";
    let notif = format!("atproto-proxy: {NOTIF}\r\n");
    let chat = format!("atproto-proxy: {CHAT}\r\n");
    for (method, target, headers, aud, lxm) in [
        (
            "GET",
            "app.bsky.feed.getTimeline?limit=3",
            "",
            "did:web:api.bsky.app",
            "app.bsky.feed.getTimeline",
        ),
        (
            "HEAD",
            "app.bsky.feed.getTimeline?limit=3",
            "",
            "did:web:api.bsky.app",
            "app.bsky.feed.getTimeline",
        ),
        (
            "POST",
            register,
            notif.as_str(),
            "did:web:api.bsky.app",
            register,
        ),
        (
            "GET",
            "chat.bsky.convo.listConvos",
            chat.as_str(),
            "did:web:api.bsky.chat",
            "chat.bsky.convo.listConvos",
        ),
        (
            "GET",
            "chat.bsky.convo.getLog",
            "",
            "did:web:api.bsky.chat",
            "chat.bsky.convo.getLog",
        ),
        (
            "GET",
            feed.as_str(),
            "",
            FEED_MAKER,
            "app.bsky.feed.getFeedSkeleton",
        ),
    ] {
        stand.seen();
        let headers = format!("{headers}x-atproto-dpop: no\r\nCookie: a=b\r\n");
        let body = if method == "POST" {
            "{\"token\":1}"
        } else {
            ""
        };
        let reply = app.ask(method, target, &headers, body);
        assert_eq!(reply.status, 200, "{target}: {}", reply.text());
        // Of that service's headers only those about the body come back.
        marked(&reply, target);
        assert_eq!(reply.header("www-authenticate"), None);
        let seen = stand.seen();
        let last = seen.last().unwrap();
        let token = last.service_token();
        assert_eq!((&token["aud"], &token["lxm"]), (&json!(aud), &json!(lxm)));
        assert_eq!(token["iss"], DID);
        assert!(token["exp"].as_u64().unwrap() <= now() + 61);
        for request in &seen {
            assert!(request.header("dpop").is_none(), "{}", request.head);
            assert!(request.header("cookie").is_none(), "{}", request.head);
            assert!(
                !request.head.contains(&app.tokens.access),
                "{}",
                request.head
            );
            assert!(!request.head.contains("DPoP "), "{}", request.head);
            // No service is told which session it is.
            if request.header("authorization").is_some() {
                let said = request.service_token();
                assert_eq!(said["oauthSession"], Value::Null);
                assert_eq!(said["appKey"], Value::Null);
            }
        }
        assert_eq!(last.body, body.as_bytes());
    }
}

#[test]
fn anyone_signed_in_may_read_what_is_not_here_and_asks_as_nobody() {
    let (server, stand) = start_with_stand("oauth-elsewhere");
    let app = App::new(&server, "atproto");
    for target in [
        "com.atproto.repo.getRecord?repo=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa&collection=app.bsky.feed.post&rkey=a",
        "com.atproto.identity.resolveHandle?handle=someone.example.com",
    ] {
        let reply = app.get(target);
        assert_eq!(reply.status, 200, "{}", reply.text());
        marked(&reply, target);
        let seen = stand.only();
        assert_eq!(seen.target(), format!("/xrpc/{target}"));
        assert_eq!(seen.header("authorization"), None);
        assert_eq!(seen.header("dpop"), None);
    }
    // With a session that has ended they are refused, as the token is looked
    // at.
    app.sign_out();
    let reply = app.get("com.atproto.identity.resolveHandle?handle=someone.example.com");
    assert_eq!(reply.error(), (401, "invalid_token".into()));
    assert_eq!(stand.seen().len(), 0);
}

#[test]
fn a_files_type_is_the_one_it_was_let_in_by() {
    let server = start("oauth-types");
    let app = App::new(&server, "atproto blob:image/*");
    let reply = app.upload("  Image/PNG ; charset=text/html", "one");
    assert_eq!(reply.json()["blob"]["mimeType"], "image/png");
    let cid = reply.json()["blob"]["ref"]["$link"].clone();
    // Only a record brings a blob to light. The account's own app password
    // makes one here.
    let mut write = write_of("com.example.picture");
    write["record"]["picture"] = reply.json()["blob"].clone();
    let bearer = format!("Authorization: Bearer {}\r\n", session(&server));
    let made = request(
        &server,
        "POST",
        "/xrpc/com.atproto.repo.createRecord",
        &format!("{bearer}{JSON}"),
        &write.to_string(),
    );
    assert_eq!(made.status, 200, "{}", made.text());
    let blob = format!(
        "/xrpc/com.atproto.sync.getBlob?did={DID}&cid={}",
        cid.as_str().unwrap()
    );
    let served = request(&server, "GET", &blob, "", "");
    assert_eq!(served.header("content-type"), Some("image/png"));
    for odd in [
        "",
        "image",
        "image/",
        "image/*",
        "*/*",
        "text/html",
        "text/html, image/png",
        "text/html,image/png",
        "image/png, text/html",
        "image/png,text/html",
        "image /png",
        ";image/png",
        "application/octet-stream; image/png",
    ] {
        let reply = app.upload(odd, "two");
        assert_eq!(
            reply.error(),
            (403, "ScopeMissingError".into()),
            "{odd}: {}",
            reply.text()
        );
    }
    let without = app.ask("POST", "com.atproto.repo.uploadBlob", "", "two");
    missing(&without, "blob:application/octet-stream", "no type");
    // The first of two is the one that counts, for what is let in and for
    // what is kept.
    let two = "Content-Type: text/html\r\nContent-Type: image/png\r\n";
    let reply = app.ask("POST", "com.atproto.repo.uploadBlob", two, "two");
    missing(&reply, "blob:text/html", "two types");
}

#[test]
fn an_upload_in_chunks_needs_what_any_upload_needs() {
    let server = start("oauth-chunks");
    let app = App::new(&server, "atproto blob:image/png").ready();
    let path = "/xrpc/com.atproto.repo.uploadBlob";
    let send = |content_type: &str| {
        let mut stream = connect(&server);
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{}Content-Type: {content_type}\r\n\
             Transfer-Encoding: chunked\r\n\r\n4\r\npict\r\n3\r\nure\r\n0\r\n\r\n",
            app.proof("POST", path, json!({}))
        )
        .unwrap();
        read_reply(&mut stream, false)
    };
    missing(&send("video/mp4"), "blob:video/mp4", "a video");
    let reply = send("image/png");
    assert_eq!(reply.json()["blob"]["size"], 7, "{}", reply.text());
    marked(&reply, "in chunks");
}

#[test]
fn preferences_are_short_of_the_birth_date() {
    let server = start("oauth-preferences");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let kept = json!([
        {"$type": "app.bsky.actor.defs#personalDetailsPref", "birthDate": "1990-01-01T00:00:00Z"},
        {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true},
    ]);
    let mut bytes = Vec::new();
    let kept = solarpds_drisl::from_json(kept.to_string().as_bytes()).unwrap();
    assert!(kept.encode(&mut bytes));
    store.set_preferences(&account, &bytes).unwrap();
    let app = App::new(&server, "atproto transition:generic");
    let shown = app.get("app.bsky.actor.getPreferences");
    // The app is told how old they are, as in the reference: `declared_age.rs`.
    assert_eq!(
        shown.json(),
        json!({"preferences": [
            {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true},
            {
                "$type": "app.bsky.actor.defs#declaredAgePref",
                "isOverAge13": true, "isOverAge16": true, "isOverAge18": true,
            },
        ]})
    );
    let put = |list: Value| {
        app.post(
            "app.bsky.actor.putPreferences",
            &json!({"preferences": list}),
        )
    };
    let reply = put(json!([
        {"$type": "app.bsky.actor.defs#personalDetailsPref", "birthDate": "2000-01-01T00:00:00Z"},
    ]));
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(put(json!([])).status, 200);
    let left = store.preferences(&account).unwrap().unwrap();
    assert!(String::from_utf8_lossy(&left).contains("1990-01-01"));
}

#[test]
fn leave_to_ask_its_own_service_anything_does_not_reach_the_preferences_kept_here() {
    let stand = Stand::start();
    let own = "did:web:service.example.com#any";
    let server = start_with(
        "oauth-own-service",
        Limits::default(),
        &[(own, stand.url.clone())],
    );
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let muted = json!([{"$type": "app.bsky.actor.defs#mutedWordsPref", "items": []}]);
    let mut kept = Vec::new();
    let value = solarpds_drisl::from_json(muted.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut kept));
    store.set_preferences(&account, &kept).unwrap();
    // What the person was told is that it may ask that service.
    let unknown = "did:web:other.example.com#any";
    let app = App::new(
        &server,
        &format!("atproto {} {}", rpc("*", own), rpc("*", unknown)),
    );
    for (method, name, body) in [
        ("GET", "getPreferences", ""),
        ("POST", "putPreferences", r#"{"preferences":[]}"#),
    ] {
        let nsid = format!("app.bsky.actor.{name}");
        let ask = |service: &str| {
            let to = format!("atproto-proxy: {service}\r\n{JSON}");
            app.ask(method, &nsid, &to, body)
        };
        // As in the reference, the request goes where it says.
        let reply = ask(own);
        assert_eq!(reply.text(), "{}", "{name}");
        let sent = stand.only();
        assert_eq!(sent.target(), format!("/xrpc/{nsid}"));
        assert_eq!(sent.body, body.as_bytes());
        assert_eq!(sent.service_token()["aud"], "did:web:service.example.com");
        assert_eq!(sent.service_token()["lxm"], *nsid);
        // Nor are they shown where that service cannot be found.
        let reply = ask(unknown);
        assert_eq!(reply.error(), (503, "ServiceUnavailable".into()), "{name}");
        // Those kept here are the default AppView's in name.
        missing(&ask(APPVIEW), &rpc(&nsid, APPVIEW), name);
        missing(
            &app.ask(method, &nsid, JSON, body),
            &rpc(&nsid, APPVIEW),
            name,
        );
    }
    assert_eq!(stand.seen().len(), 0);
    assert_eq!(store.preferences(&account).unwrap(), Some(kept));
    // An app password's session has them whatever it names, as before.
    let bearer = format!("Authorization: Bearer {}\r\n", session(&server));
    let reply = request(
        &server,
        "GET",
        "/xrpc/app.bsky.actor.getPreferences",
        &format!("{bearer}atproto-proxy: {own}\r\n"),
        "",
    );
    assert_eq!(reply.json(), json!({"preferences": muted}));
}

#[test]
fn signing_in_with_the_account_password_is_answered_with_what_to_use() {
    let server = start("oauth-account-password");
    let sign_in = |who: &str, password: &str| {
        let body = json!({"identifier": who, "password": password}).to_string();
        let path = "/xrpc/com.atproto.server.createSession";
        let reply = request(&server, "POST", path, JSON, &body);
        assert_eq!(reply.error(), (401, "AuthenticationRequired".into()));
        reply.json()["message"].as_str().unwrap().to_owned()
    };
    let told = sign_in(HANDLE, &server.password);
    assert!(told.contains("app password"), "{told}");
    // It is told by its shape alone, so that the answer says nothing of
    // whether it is right, or of who has an account here.
    assert_eq!(sign_in(HANDLE, "abcde-abcde-abcde-abcde"), told);
    assert_eq!(sign_in("nobody.test", &server.password), told);
    for wrong in ["wrong", "abcd-abcd-abcd-abcd", ""] {
        assert_eq!(sign_in(HANDLE, wrong), "Invalid identifier or password");
    }
}

/// Asks for a service token.
fn service_auth(app: &App<'_>, query: &str) -> Reply {
    app.get(&format!("com.atproto.server.getServiceAuth?{query}"))
}

#[test]
fn a_service_token_is_made_only_for_what_the_app_may_ask() {
    let server = start("oauth-service-auth");
    let generic = App::new(&server, "atproto transition:generic");
    let upload = "com.atproto.repo.uploadBlob";
    // Private messages, and what is asked of this server alone.
    for lxm in ["chat.bsky.convo.listConvos", "Chat.Bsky.convo.listConvos"] {
        let reply = service_auth(
            &generic,
            &format!("aud=did:web:other.example.com&lxm={lxm}"),
        );
        assert_eq!(reply.error(), (403, "ScopeMissingError".into()), "{lxm}");
    }
    // How an account begins to move away, which no app does, whatever it was let do.
    let mover = App::new(
        &server,
        "atproto rpc:com.atproto.server.createAccount?aud=*",
    );
    for app in [&generic, &mover] {
        for lxm in [
            "com.atproto.server.createAccount",
            "COM.atproto.server.CREATEACCOUNT",
        ] {
            let reply = service_auth(app, &format!("aud=did:web:other.example.com&lxm={lxm}"));
            assert_eq!(reply.error(), (400, "InvalidRequest".into()), "{lxm}");
            assert!(
                reply.text().contains("solarpds let-out"),
                "{}",
                reply.text()
            );
        }
    }
    let any = App::new(
        &server,
        "atproto rpc:com.atproto.server.createAppPassword?aud=*",
    );
    for app in [&generic, &any] {
        for lxm in [
            "com.atproto.server.createAppPassword",
            "com.atproto.server.createapppassword",
        ] {
            let reply = service_auth(app, &format!("aud=did:web:{HOST}&lxm={lxm}"));
            assert_eq!(reply.status, 400, "{}", reply.text());
            assert!(reply.json()["token"].is_null());
        }
    }
    let good = format!("aud=did:web:{HOST}&lxm={upload}");
    for query in [
        // Named twice, however it is written.
        format!("{good}&aud=did:web:other.example.com"),
        format!("{good}&%61ud=did:web:other.example.com"),
        format!("{good}&lxm=com.atproto.server.createAccount"),
        // Too long, or over already.
        format!("{good}&exp={}", now() + 3700),
        format!("{good}&exp={}", now() - 10),
        format!("aud=did:web:{HOST}&exp={}", now() + 120),
        // Not a service, or not a method.
        format!("aud={HOST}&lxm={upload}"),
        format!("aud=did:web:{HOST}%23&lxm={upload}"),
        format!("aud=did:web:{HOST}&lxm=nothing"),
    ] {
        let reply = service_auth(&generic, &query);
        assert_eq!(reply.status, 400, "{query}: {}", reply.text());
    }
    // For any method at all, it takes leave to call any.
    let one = App::new(
        &server,
        &format!("atproto {}", rpc("app.bsky.feed.getTimeline", APPVIEW)),
    );
    let aud = format!("aud={}", APPVIEW.replace('#', "%23"));
    missing(&service_auth(&one, &aud), &rpc("*", APPVIEW), "any method");
    let all = App::new(&server, &format!("atproto {}", rpc("*", APPVIEW)));
    let reply = service_auth(&all, &aud);
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        claims(reply.json()["token"].as_str().unwrap())["lxm"],
        Value::Null
    );
}

#[test]
fn a_token_to_upload_with_is_good_while_its_session_is_and_for_its_files() {
    let server = start("oauth-upload-token");
    let upload = "com.atproto.repo.uploadBlob";
    let app = App::new(&server, &format!("atproto blob:video/* rpc:{upload}?aud=*"));
    let ask = |aud: &str| {
        let exp = now() + 1800;
        let reply = service_auth(&app, &format!("aud={aud}&lxm={upload}&exp={exp}"));
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()["token"].as_str().unwrap().to_owned()
    };
    let bring = |token: &str, nsid: &str, content_type: &str| {
        let headers = format!("Authorization: Bearer {token}\r\nContent-Type: {content_type}\r\n");
        request(
            &server,
            "POST",
            &format!("/xrpc/{nsid}"),
            &headers,
            "a video",
        )
    };
    let token = ask(&format!("did:web:{HOST}"));
    let reply = bring(&token, upload, "video/mp4");
    assert_eq!(reply.status, 200, "{}", reply.text());
    // The video service has no proof, and is told nothing of proofs.
    assert_eq!(reply.header("dpop-nonce"), None);
    missing(
        &bring(&token, upload, "image/png"),
        "blob:image/png",
        "a picture",
    );
    // It is no session, and no proof makes it one.
    let reply = bring(&token, "com.atproto.repo.createRecord", "application/json");
    assert_eq!(reply.error(), (400, "InvalidToken".into()));
    let reply = request(
        &server,
        "POST",
        &format!("/xrpc/{upload}"),
        &format!("Authorization: DPoP {token}\r\nContent-Type: video/mp4\r\n"),
        "a video",
    );
    assert_eq!(reply.error(), (401, "invalid_token".into()));
    // One made for this server under another spelling names no session, and
    // is not taken here.
    for aud in ["did:web:pds.test%23atproto_pds", "did:web:PDS.test"] {
        let reply = bring(&ask(aud), upload, "video/mp4");
        assert_eq!(reply.error(), (401, "BadJwtAudience".into()), "{aud}");
    }
    app.sign_out();
    let reply = bring(&token, upload, "video/mp4");
    assert_eq!(reply.error(), (401, "BadJwt".into()));
}

#[test]
fn an_app_cannot_reach_what_an_app_passwords_session_is_made_with() {
    let (server, stand) = start_with_stand("oauth-sessions");
    let app = App::new(
        &server,
        "atproto transition:generic rpc:*?aud=did:web:api.bsky.app%23bsky_appview",
    );
    for nsid in ["refreshSession", "deleteSession"] {
        let reply = app.post(&format!("com.atproto.server.{nsid}"), &json!({}));
        assert_eq!(reply.error(), (403, "Forbidden".into()), "{nsid}");
        marked(&reply, nsid);
    }
    for nsid in [
        "com.atproto.server.createAppPassword",
        "com.atproto.server.deactivateAccount",
        "com.atproto.identity.updateHandle",
        "com.atproto.identity.signPlcOperation",
        "com.atproto.server.CreateAppPassword",
    ] {
        let reply = app.post(nsid, &json!({"name": "mine"}));
        assert_eq!(
            reply.error(),
            (501, "MethodNotImplemented".into()),
            "{nsid}"
        );
        marked(&reply, nsid);
    }
    // These are answered here for an app password, and no app that uses OAuth may ask them,
    // whatever it was let do. It is told where a person does it.
    for reply in [
        app.get("com.atproto.server.listAppPasswords"),
        app.post(
            "com.atproto.server.revokeAppPassword",
            &json!({"name": "phone"}),
        ),
    ] {
        assert_eq!(reply.error(), (403, "Forbidden".into()));
        assert!(
            reply.text().contains("/account/passwords"),
            "{}",
            reply.text()
        );
        marked(&reply, "app passwords");
    }
    assert_eq!(stand.seen().len(), 0);
    // Signing in needs no token, and is not helped by one.
    let sign_in = |password: &str| {
        app.post(
            "com.atproto.server.createSession",
            &json!({"identifier": HANDLE, "password": password}),
        )
    };
    let reply = sign_in("wrong");
    assert_eq!(reply.error(), (401, "AuthenticationRequired".into()));
    let reply = sign_in(&server.app_password);
    assert_eq!(reply.status, 200);
    marked(&reply, "a sign-in");
}

#[test]
fn each_kind_of_token_is_taken_only_as_its_own_kind() {
    let server = start("oauth-kinds");
    let app = App::new(&server, "atproto").ready();
    let password = session(&server);
    let path = "/xrpc/com.atproto.server.getSession";
    let access = app.tokens.access.clone();
    let proof = || {
        let url = format!("{ORIGIN}{path}");
        app.client.proof("GET", &url, Some(&access), json!({}))
    };
    let ask = |headers: String| request(&server, "GET", path, &headers, "");
    // The app's token without its scheme, with a proof and without.
    for headers in [
        format!("Authorization: Bearer {access}\r\n"),
        format!("Authorization: Bearer {access}\r\nDPoP: {}\r\n", proof()),
        format!("Authorization: {access}\r\nDPoP: {}\r\n", proof()),
        format!("Authorization: DPoP\t{access}\r\nDPoP: {}\r\n", proof()),
        format!("Authorization: DPoP{access}\r\nDPoP: {}\r\n", proof()),
        format!("Authorization: DPoP \r\nDPoP: {}\r\n", proof()),
    ] {
        assert_eq!(ask(headers).error(), (400, "InvalidToken".into()));
    }
    // An app password's as if it were bound to a key.
    let url = format!("{ORIGIN}{path}");
    let theirs = app.client.proof("GET", &url, Some(&password), json!({}));
    let refresh = &app.tokens.refresh;
    let for_refresh = app.client.proof("GET", &url, Some(refresh), json!({}));
    for headers in [
        format!("Authorization: DPoP {password}\r\nDPoP: {theirs}\r\n"),
        format!("Authorization: DPoP {refresh}\r\nDPoP: {for_refresh}\r\n"),
        format!("Authorization: DPoP a.b.c\r\nDPoP: {}\r\n", proof()),
        format!("Authorization: DPoP {access}x\r\nDPoP: {}\r\n", proof()),
    ] {
        let reply = ask(headers.clone());
        let what = headers.split("DPoP:").next().unwrap();
        assert_eq!(reply.error(), (401, "invalid_token".into()), "{what}");
        marked(&reply, what);
    }
    // The scheme is a word in any letters, and a space more does no harm.
    for scheme in ["dpop ", "DPOP ", "dPoP  "] {
        let reply = ask(format!(
            "authorization: {scheme}{access}\r\ndpop: {}\r\n",
            proof()
        ));
        assert_eq!(reply.status, 200, "{scheme}: {}", reply.text());
    }
    // Of two, the first is the one that counts.
    let junk = "Authorization: Bearer junk\r\n";
    let good = format!("Authorization: DPoP {access}\r\n");
    let reply = ask(format!("{good}{junk}DPoP: {}\r\n", proof()));
    assert_eq!(reply.status, 200, "{}", reply.text());
    let reply = ask(format!("{junk}{good}DPoP: {}\r\n", proof()));
    assert_eq!(reply.error(), (400, "InvalidToken".into()));
    marked(&reply, "junk first");
}

#[test]
fn a_proof_is_for_one_request_with_one_token() {
    let server = start("oauth-proofs");
    let app = App::new(&server, "atproto").ready();
    let other = App::new(&server, "atproto").ready();
    let path = "/xrpc/com.atproto.server.getSession";
    let ask = |target: &str, headers: &str| request(&server, "GET", target, headers, "");
    let refused = |reply: Reply, error: &str, what: &str| {
        assert_eq!(reply.error(), (401, error.into()), "{what}");
        let challenge = reply.header("www-authenticate").unwrap();
        assert!(
            challenge.starts_with(&format!("DPoP algs=\"ES256\", error=\"{error}\", ")),
            "{what}: {challenge}"
        );
        marked(&reply, what);
    };
    for (what, claims) in [
        ("method", json!({"htm": "POST"})),
        ("letters", json!({"htm": "get"})),
        (
            "path",
            json!({"htu": format!("{ORIGIN}/xrpc/com.atproto.repo.createRecord")}),
        ),
        ("slash", json!({"htu": format!("{ORIGIN}{path}/")})),
        ("host", json!({"htu": format!("https://other.test{path}")})),
        ("scheme", json!({"htu": format!("http://{HOST}{path}")})),
        ("port", json!({"htu": format!("{ORIGIN}:8443{path}")})),
        ("no address", json!({"htu": null})),
        ("no name", json!({"jti": ""})),
        (
            "token",
            json!({"ath": "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU"}),
        ),
        ("no token", json!({"ath": null})),
    ] {
        let headers = app.proof("GET", path, claims);
        refused(ask(path, &headers), "invalid_dpop_proof", what);
    }
    for (what, nonce) in [("none", json!("")), ("made up", json!("abc"))] {
        let headers = app.proof("GET", path, json!({"nonce": nonce}));
        refused(ask(path, &headers), "use_dpop_nonce", what);
    }
    // No proof, two, or two in one header.
    let access = &app.tokens.access;
    let token = format!("Authorization: DPoP {access}\r\n");
    refused(ask(path, &token), "invalid_dpop_proof", "no proof");
    let url = format!("{ORIGIN}{path}");
    let make = || app.client.proof("GET", &url, Some(access), json!({}));
    let two = format!("{token}DPoP: {}\r\nDPoP: {}\r\n", make(), make());
    refused(ask(path, &two), "invalid_dpop_proof", "two proofs");
    let joined = format!("{token}DPoP: {}, {}\r\n", make(), make());
    refused(ask(path, &joined), "invalid_dpop_proof", "two in one");
    // Someone else's key.
    let theirs = other.client.proof("GET", &url, Some(access), json!({}));
    let headers = format!("{token}DPoP: {theirs}\r\n");
    refused(ask(path, &headers), "invalid_token", "another key");
    // What was refused used nothing up, and the query is no part of it.
    let headers = app.proof("GET", path, json!({"htu": format!("{url}?a=b#c")}));
    assert_eq!(ask(&format!("{path}?x=y"), &headers).status, 200);
    refused(ask(path, &headers), "invalid_dpop_proof", "used before");
    // Nor does the name the client calls the server by.
    let mut stream = connect(&server);
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: other.test\r\n{}\r\n",
        app.proof("GET", path, json!({}))
    )
    .unwrap();
    assert_eq!(read_reply(&mut stream, false).status, 200);
    // `HEAD` is a method of its own.
    let headers = app.proof("GET", path, json!({}));
    assert_eq!(request(&server, "HEAD", path, &headers, "").status, 401);
    let headers = app.proof("HEAD", path, json!({}));
    assert_eq!(request(&server, "HEAD", path, &headers, "").status, 200);
}

#[test]
fn a_proof_sent_on_many_connections_at_once_is_taken_once() {
    let server = start("oauth-replay");
    let app = App::new(&server, "atproto repo:app.bsky.feed.post").ready();
    let path = "/xrpc/com.atproto.repo.createRecord";
    let mut write = write_of(POST);
    write.as_object_mut().unwrap().remove("rkey");
    let body = write.to_string();
    for round in 1..=8 {
        let headers = format!("{}{JSON}", app.proof("POST", path, json!({})));
        let together = Barrier::new(4);
        let replies: Vec<Reply> = std::thread::scope(|threads| {
            let sent: Vec<_> = (0..4)
                .map(|_| {
                    threads.spawn(|| {
                        together.wait();
                        request(&server, "POST", path, &headers, &body)
                    })
                })
                .collect();
            sent.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let taken = replies.iter().filter(|r| r.status == 200).count();
        assert_eq!(taken, 1, "round {round}");
        for reply in replies.iter().filter(|r| r.status != 200) {
            assert_eq!(reply.error(), (401, "invalid_dpop_proof".into()));
        }
        assert_eq!(records(&server, POST), round);
    }
}

#[test]
fn what_anyone_may_ask_is_answered_whatever_comes_with_it() {
    let server = start("oauth-public");
    let app = App::new(&server, "atproto repo:app.bsky.feed.post").ready();
    let made = app.post("com.atproto.repo.createRecord", &write_of(POST));
    assert_eq!(made.status, 200, "{}", made.text());
    let public = [
        "com.atproto.server.describeServer".to_owned(),
        format!("com.atproto.repo.describeRepo?repo={DID}"),
        format!("com.atproto.repo.listRecords?repo={DID}&collection={POST}"),
        format!("com.atproto.repo.getRecord?repo={DID}&collection={POST}&rkey=one"),
        format!("com.atproto.identity.resolveHandle?handle={HANDLE}"),
        format!("com.atproto.sync.getRepoStatus?did={DID}"),
        "com.atproto.sync.listRepos".to_owned(),
        "_health".to_owned(),
    ];
    let checked = [
        format!("com.atproto.sync.getLatestCommit?did={DID}"),
        format!("com.atproto.sync.listBlobs?did={DID}"),
    ];
    let bad = |target: &str| -> Vec<(&'static str, String)> {
        let path = format!("/xrpc/{}", target.split('?').next().unwrap());
        let used = app.proof("GET", &path, json!({}));
        assert_eq!(
            request(&server, "GET", &format!("/xrpc/{target}"), &used, "").status,
            200
        );
        vec![
            ("a used proof", used),
            (
                "no proof",
                format!("Authorization: DPoP {}\r\n", app.tokens.access),
            ),
            (
                "another's proof",
                app.proof("GET", "/xrpc/com.example.other", json!({})),
            ),
            ("junk", "Authorization: DPoP junk\r\nDPoP: junk\r\n".into()),
        ]
    };
    for target in &public {
        for (what, headers) in bad(target) {
            let reply = request(&server, "GET", &format!("/xrpc/{target}"), &headers, "");
            assert_eq!(reply.status, 200, "{target} with {what}: {}", reply.text());
            marked(&reply, target);
        }
    }
    // Where a token is looked at, one that is no good is refused, so that
    // whoever's has run out learns of it.
    for target in &checked {
        for (what, headers) in bad(target) {
            let reply = request(&server, "GET", &format!("/xrpc/{target}"), &headers, "");
            assert_ne!(reply.status, 200, "{target} with {what}");
            marked(&reply, target);
        }
    }
}

#[test]
fn an_apps_account_reads_its_own_repo_while_it_is_deactivated() {
    let server = start("oauth-deactivated");
    let app = App::new(&server, "atproto repo:*").ready();
    server.store().deactivate(DID, now() * 1_000_000).unwrap();
    let target = format!("com.atproto.sync.getLatestCommit?did={DID}");
    let reply = app.get(&target);
    assert_eq!(reply.status, 200, "{}", reply.text());
    let anyone = request(&server, "GET", &format!("/xrpc/{target}"), "", "");
    assert_eq!(anyone.error(), (400, "RepoDeactivated".into()));
    let reply = app.get("com.atproto.server.getSession");
    assert_eq!(reply.json()["active"], false);
    let reply = app.post("com.atproto.repo.createRecord", &write_of(POST));
    assert_eq!(reply.error(), (401, "AccountDeactivated".into()));
}

/// Asks for something with a header that says the client uses DPoP, whose
/// answer has no length, and reads it to the end of the connection.
fn whole_answer(server: &Server, first_line: &str, headers: &str) -> (Reply, String) {
    let mut stream = connect(server);
    write!(
        stream,
        "{first_line}\r\nHost: {HOST}\r\nDPoP: x\r\n{headers}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut all = Vec::new();
    stream.read_to_end(&mut all).unwrap();
    let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(all[..end].to_vec()).unwrap();
    let reply = Reply {
        status: head[9..12].parse().unwrap(),
        headers: head
            .split("\r\n")
            .skip(1)
            .map(|line| line.split_once(": ").unwrap())
            .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
            .collect(),
        body: all[end + 4..].to_vec(),
    };
    (reply, head)
}

/// The first lines of a request to follow the server's events.
const UPGRADE: &str = "Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nConnection: upgrade\r\n";

#[test]
fn every_answer_tells_a_client_that_uses_dpop_its_next_nonce() {
    let server = start("oauth-marks");
    let app = App::new(&server, "atproto transition:generic").ready();
    let large = "x".repeat(LARGE);
    let blob = app.upload("image/png", &large).json()["blob"].clone();
    let mut write = write_of("com.example.picture");
    write["record"]["picture"] = blob.clone();
    assert_eq!(
        app.post("com.atproto.repo.createRecord", &write).status,
        200
    );
    let cid = blob["ref"]["$link"].as_str().unwrap();
    let get_blob = format!("/xrpc/com.atproto.sync.getBlob?did={DID}&cid={cid}");
    let get_repo = format!("/xrpc/com.atproto.sync.getRepo?did={DID}");
    let subscribe = "/xrpc/com.atproto.sync.subscribeRepos";
    for (line, headers, status) in [
        ("GET / HTTP/1.1".to_owned(), "", 200),
        ("GET /nothing HTTP/1.1".to_owned(), "", 404),
        ("DELETE / HTTP/1.1".to_owned(), "", 405),
        ("GET / HTTP/1.0".to_owned(), "", 200),
        ("GET /xrpc/nothing HTTP/1.1".to_owned(), "", 501),
        (format!("GET {get_repo} HTTP/1.1"), "", 200),
        (format!("HEAD {get_repo} HTTP/1.1"), "", 200),
        // An export needs chunks.
        (format!("GET {get_repo} HTTP/1.0"), "", 426),
        (format!("GET {get_blob} HTTP/1.1"), "", 200),
        (format!("HEAD {get_blob} HTTP/1.1"), "", 200),
        (format!("GET {subscribe} HTTP/1.1"), "", 426),
        (format!("HEAD {subscribe} HTTP/1.1"), "", 426),
        ("OPTIONS /xrpc/a.b.c HTTP/1.1".to_owned(), "", 204),
        (
            "POST /xrpc/com.atproto.server.createSession HTTP/1.1".to_owned(),
            "Content-Length: 70000\r\n",
            400,
        ),
        (
            "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1".to_owned(),
            "",
            401,
        ),
        (
            "GET /xrpc/com.atproto.repo.createRecord HTTP/1.1".to_owned(),
            "",
            400,
        ),
    ] {
        let (reply, _) = whole_answer(&server, &line, headers);
        assert_eq!(reply.status, status, "{line}: {:?}", reply.headers);
        marked(&reply, &line);
    }
    // What an answer says of itself stays: the tokens are kept nowhere.
    let (reply, _) = whole_answer(
        &server,
        "POST /oauth/token HTTP/1.1",
        "Content-Length: 9000000\r\n",
    );
    assert!(reply.header("dpop-nonce").is_some());
    let all: Vec<_> = reply
        .headers
        .iter()
        .filter(|(n, _)| n == "cache-control")
        .collect();
    assert_eq!(all.len(), 1);
    assert!(all[0].1.contains("no-store"), "{}", all[0].1);
    // The events themselves, which begin with an answer like any other.
    let mut stream = connect(&server);
    write!(
        stream,
        "GET {subscribe} HTTP/1.1\r\nHost: {HOST}\r\nDPoP: x\r\n{UPGRADE}\r\n"
    )
    .unwrap();
    let mut got = Vec::new();
    while !got.ends_with(b"\r\n\r\n") {
        let mut one = [0u8; 1];
        stream.read_exact(&mut one).unwrap();
        got.push(one[0]);
    }
    let got = String::from_utf8(got).unwrap().to_ascii_lowercase();
    assert!(got.starts_with("http/1.1 101 "), "{got}");
    assert!(got.contains("\r\ndpop-nonce: "), "{got}");
    // A blob whose file has gone.
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let cid = solarpds_drisl::Cid::parse(cid).unwrap();
    std::fs::remove_file(store.blob(&account, &cid).unwrap().unwrap().path).unwrap();
    let (reply, _) = whole_answer(&server, &format!("GET {get_blob} HTTP/1.1"), "");
    assert_eq!(reply.status, 500);
    marked(&reply, "a blob whose file has gone");
    // Without a proof there is none of it, but that what a token gets is for
    // whoever sent it alone.
    let bearer = format!("Authorization: Bearer {}\r\n", session(&server));
    for (headers, kept, varies) in [
        ("", None, None),
        (&bearer, Some("private, no-store"), Some("Authorization")),
    ] {
        let reply = request(
            &server,
            "GET",
            "/xrpc/com.atproto.server.getSession",
            headers,
            "",
        );
        for (name, value) in [
            ("dpop-nonce", None),
            ("access-control-expose-headers", None),
            ("cache-control", kept),
            ("vary", varies),
        ] {
            assert_eq!(reply.header(name), value, "{headers}: {name}");
        }
    }
    // Nor for a request that could not be read, which says nothing for sure.
    let mut stream = connect(&server);
    write!(stream, "GET / HTTP/1.1\r\nDPoP: x\r\nbroken\r\n\r\n").unwrap();
    let reply = read_reply(&mut stream, false);
    assert_eq!((reply.status, reply.header("dpop-nonce")), (400, None));
}

#[test]
fn a_busy_server_tells_a_client_its_next_nonce_too() {
    let limits = Limits {
        max_streams: 0,
        max_subscribers: 0,
        max_proxied: 0,
        proxy_wait: Duration::from_millis(1),
        ..Limits::default()
    };
    let server = start_with("oauth-busy-marks", limits, &[]);
    let app = App::new(&server, "atproto transition:generic").ready();
    let blob = app.upload("image/png", &"x".repeat(LARGE)).json()["blob"].clone();
    let mut write = write_of("com.example.picture");
    write["record"]["picture"] = blob.clone();
    assert_eq!(
        app.post("com.atproto.repo.createRecord", &write).status,
        200
    );
    let cid = blob["ref"]["$link"].as_str().unwrap();
    for (target, headers) in [
        (format!("com.atproto.sync.getRepo?did={DID}"), ""),
        (format!("com.atproto.sync.getBlob?did={DID}&cid={cid}"), ""),
        ("com.atproto.sync.subscribeRepos".to_owned(), UPGRADE),
        ("app.bsky.feed.getTimeline".to_owned(), ""),
    ] {
        let reply = app.ask("GET", &target, headers, "");
        assert_eq!(reply.status, 503, "{target}: {}", reply.text());
        marked(&reply, &target);
    }
}

#[test]
fn a_browser_may_send_a_proof() {
    let server = start("oauth-preflight");
    for path in [
        "/xrpc/com.atproto.repo.createRecord",
        "/xrpc/app.bsky.feed.getTimeline",
    ] {
        let reply = request(
            &server,
            "OPTIONS",
            path,
            "Origin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\
             Access-Control-Request-Headers: authorization,content-type,dpop\r\n",
            "",
        );
        assert_eq!(reply.status, 204);
        let allowed = reply.header("access-control-allow-headers").unwrap();
        assert!(
            allowed
                .split(',')
                .any(|name| name.trim().eq_ignore_ascii_case("dpop")),
            "{allowed}"
        );
        assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
    }
}

#[test]
fn each_request_on_a_connection_is_whoevers_token_it_brings() {
    let server = start("oauth-one-connection");
    let writes = App::new(&server, "atproto repo:app.bsky.feed.post").ready();
    let reads = App::new(&server, "atproto").ready();
    let password = session(&server);
    let mut stream = connect(&server);
    let mut write = write_of(POST);
    write.as_object_mut().unwrap().remove("rkey");
    let body = write.to_string();
    let path = "/xrpc/com.atproto.repo.createRecord";
    let mut ask = |headers: &str| {
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{headers}{JSON}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        read_reply(&mut stream, false)
    };
    for _ in 0..3 {
        let reply = ask(&writes.proof("POST", path, json!({})));
        assert_eq!(reply.status, 200, "{}", reply.text());
        marked(&reply, "an app");
        let reply = ask(&format!("Authorization: Bearer {password}\r\n"));
        assert_eq!(reply.status, 200, "{}", reply.text());
        assert_eq!(reply.header("dpop-nonce"), None);
    }
    // The last, as a request refused at its head is not read to its end.
    let reply = ask(&reads.proof("POST", path, json!({})));
    assert_eq!(reply.error(), (403, "ScopeMissingError".into()));
    assert_eq!(reply.header("connection"), Some("close"));
    let mut stream = connect(&server);
    let path = "/xrpc/com.atproto.server.getSession";
    let mut ask = |headers: &str| {
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: {HOST}\r\n{headers}\r\n"
        )
        .unwrap();
        read_reply(&mut stream, false)
    };
    assert_eq!(ask(&reads.proof("GET", path, json!({}))).status, 200);
    // What the one before was does not last.
    assert_eq!(ask("").error(), (401, "AuthMissing".into()));
    assert_eq!(ask(&writes.proof("GET", path, json!({}))).status, 200);
}

#[test]
fn an_older_client_is_answered_with_its_nonce_too() {
    let server = start("oauth-http10");
    let app = App::new(&server, "atproto").ready();
    let path = "/xrpc/com.atproto.server.getSession";
    let mut stream = connect(&server);
    write!(
        stream,
        "GET {path} HTTP/1.0\r\n{}\r\n",
        app.proof("GET", path, json!({}))
    )
    .unwrap();
    let reply = read_reply(&mut stream, false);
    assert_eq!(reply.status, 200, "{}", reply.text());
    marked(&reply, "HTTP/1.0");
    assert_eq!(stream.read(&mut [0u8; 1]).unwrap(), 0);
}

#[test]
fn a_body_is_not_asked_for_that_the_app_may_not_send() {
    let server = start("oauth-expect");
    let app = App::new(&server, "atproto blob:image/png repo:app.bsky.feed.post").ready();
    for (nsid, content_type) in [
        ("com.atproto.repo.uploadBlob", "video/mp4"),
        ("app.bsky.actor.putPreferences", "application/json"),
    ] {
        let path = format!("/xrpc/{nsid}");
        let mut stream = connect(&server);
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{}Content-Type: {content_type}\r\n\
             Content-Length: 1000\r\nExpect: 100-continue\r\n\r\n",
            app.proof("POST", &path, json!({}))
        )
        .unwrap();
        // The first thing said is the refusal.
        let reply = read_reply(&mut stream, false);
        assert_eq!(reply.error(), (403, "ScopeMissingError".into()), "{nsid}");
        marked(&reply, nsid);
    }
    // One it may send is asked for, and a proof is used once for both.
    let path = "/xrpc/com.atproto.repo.createRecord";
    let body = write_of(POST).to_string();
    let mut stream = connect(&server);
    head_taken(
        &mut stream,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{}{JSON}Content-Length: {}\r\n",
            app.proof("POST", path, json!({})),
            body.len()
        ),
    );
    stream.write_all(body.as_bytes()).unwrap();
    assert_eq!(read_reply(&mut stream, false).status, 200);
}

#[test]
fn an_app_slow_with_its_body_gives_its_place_up_and_an_app_password_does_not() {
    const PLACES: usize = 4;
    let limits = Limits {
        max_connections: PLACES,
        ..Limits::default()
    };
    let server = start_with("oauth-slow-body", limits, &[]);
    let app = App::new(&server, "atproto transition:generic").ready();
    let password = session(&server);
    let write = "/xrpc/com.atproto.repo.createRecord";
    let upload = "/xrpc/com.atproto.repo.uploadBlob";
    let slow = |path: &str, headers: &str| {
        let mut stream = connect(&server);
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{headers}{JSON}Content-Length: 1000\r\n"
        );
        head_taken(&mut stream, &head);
        stream.write_all(b"{\"repo\"").unwrap();
        stream
    };
    // Every place is taken, and a newcomer is given the one held longest.
    for path in [write, upload] {
        let mut held: Vec<TcpStream> = (0..PLACES)
            .map(|_| slow(path, &app.proof("POST", path, json!({}))))
            .collect();
        assert_eq!(request(&server, "GET", "/", "", "").status, 200, "{path}");
        assert!(matches!(held[0].read(&mut [0u8; 1]), Ok(0) | Err(_)));
    }
    // Requests that keep what they get.
    let bearer = format!("Authorization: Bearer {password}\r\n");
    let _kept: Vec<TcpStream> = [write, upload]
        .into_iter()
        .cycle()
        .take(PLACES)
        .map(|path| slow(path, &bearer))
        .collect();
    // Told so before it has asked for anything.
    assert_eq!(read_reply(&mut connect(&server), false).status, 503);
}

#[test]
fn an_app_whose_place_was_taken_writes_nothing_with_the_rest_of_its_body() {
    const PLACES: usize = 4;
    let limits = Limits {
        max_connections: PLACES,
        ..Limits::default()
    };
    let server = start_with("oauth-place-taken", limits, &[]);
    let app = App::new(&server, "atproto repo:*").ready();
    let path = "/xrpc/com.atproto.repo.createRecord";
    let body = write_of(POST).to_string();
    let (start, rest) = body.as_bytes().split_at(10);
    let mut held: Vec<TcpStream> = (0..PLACES)
        .map(|_| {
            let mut stream = connect(&server);
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{}{JSON}Content-Length: {}\r\n",
                app.proof("POST", path, json!({})),
                body.len()
            );
            head_taken(&mut stream, &head);
            stream.write_all(start).unwrap();
            stream
        })
        .collect();
    assert_eq!(request(&server, "GET", "/", "", "").status, 200);
    // It may already be told so as it writes.
    let _ = held[0].write_all(rest);
    assert!(matches!(held[0].read(&mut [0u8; 1]), Ok(0) | Err(_)));
    assert_eq!(records(&server, POST), 0);
    // One that kept its place goes on as if nothing had been.
    let last = held.last_mut().unwrap();
    last.write_all(rest).unwrap();
    assert_eq!(read_reply(last, false).status, 200);
}

#[test]
fn a_session_ended_while_a_body_is_on_its_way_writes_nothing() {
    let server = start("oauth-ended-writes");
    for (nsid, content_type, body) in [
        (
            "com.atproto.repo.createRecord",
            "application/json",
            write_of(POST).to_string(),
        ),
        (
            "app.bsky.actor.putPreferences",
            "application/json",
            json!({"preferences": [{"$type": "app.bsky.actor.defs#adultContentPref"}]}).to_string(),
        ),
        (
            "com.atproto.repo.uploadBlob",
            "image/png",
            "a picture".into(),
        ),
    ] {
        let app = App::new(&server, "atproto transition:generic").ready();
        let path = format!("/xrpc/{nsid}");
        let mut stream = connect(&server);
        head_taken(
            &mut stream,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{}Content-Type: {content_type}\r\n\
                 Content-Length: {}\r\n",
                app.proof("POST", &path, json!({})),
                body.len()
            ),
        );
        app.sign_out();
        stream.write_all(body.as_bytes()).unwrap();
        let reply = read_reply(&mut stream, false);
        assert_eq!(reply.error(), (401, "invalid_token".into()), "{nsid}");
        marked(&reply, nsid);
    }
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(records(&server, POST), 0);
    assert_eq!(store.preferences(&account).unwrap(), None);
    assert_eq!(store.unused_blob_bytes(&account).unwrap(), 0);
}

#[test]
fn a_session_ended_by_another_process_while_its_body_is_parsed_writes_nothing() {
    let server = start("oauth-ended-parsing");
    // Large enough to take some 15 ms to parse where the build is optimised,
    // and six times that where it is not.
    let many = vec![1; 300_000];
    let a_post = |n: u32| {
        let mut write = write_of(POST);
        write["record"]["many"] = json!([many, n]);
        // A place of its own, or the second would be refused for the first.
        write["rkey"] = json!(format!("post-{n}"));
        write
    };
    let a_kind = |n: u32| {
        let kind = "app.bsky.actor.defs#adultContentPref";
        json!({"preferences": [{"$type": kind, "many": many, "n": n}]})
    };
    // Whether the app is told that its session is over and nothing is written.
    let stopped = |nsid: &str, body: &str| {
        let app = App::new(&server, "atproto transition:generic").ready();
        let path = format!("/xrpc/{nsid}");
        let mut stream = connect(&server);
        head_taken(
            &mut stream,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{}{JSON}Content-Length: {}\r\n",
                app.proof("POST", &path, json!({})),
                body.len()
            ),
        );
        let store = server.store();
        let kept = || {
            let account = store.account(DID).unwrap().unwrap();
            (account.rev, store.preferences(&account).unwrap())
        };
        stream.write_all(body.as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(10));
        app.sign_out();
        // Whatever is there now is all that it may have written.
        let when_ended = kept();
        let told = read_reply(&mut stream, false).error();
        told == (401, "invalid_token".into()) && kept() == when_ended
    };
    // The session is looked for once more when the body is parsed, and then
    // that is written. On a busy machine it may be ended just between the
    // two, which nothing keeps it from. That will not be so each time.
    let nsid = "com.atproto.repo.createRecord";
    assert!((0..4).any(|n| stopped(nsid, &a_post(n).to_string())));
    let nsid = "app.bsky.actor.putPreferences";
    assert!((0..4).any(|n| stopped(nsid, &a_kind(n).to_string())));
}

#[test]
fn a_session_ended_while_another_service_is_asked_gets_no_token_after_that() {
    let (server, stand) = start_with_stand("oauth-ended-feed");
    // Who makes a feed is asked for first, and only then is the token made.
    let app = App::new(&server, "atproto transition:generic").ready();
    let path = server.path.clone();
    stand.meanwhile(move || end_sessions(&path));
    let reply = app.get(&format!(
        "app.bsky.feed.getFeed?feed=at://{DID}/app.bsky.feed.generator/cats"
    ));
    assert_eq!(reply.error(), (401, "invalid_token".into()));
    marked(&reply, "a feed");
    assert_eq!(stand.only().header("authorization"), None);
    // The same for a body to be passed on.
    let app = App::new(&server, "atproto transition:generic").ready();
    let path = "/xrpc/app.bsky.graph.muteActor";
    let mut stream = connect(&server);
    head_taken(
        &mut stream,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{}{JSON}Content-Length: 2\r\n",
            app.proof("POST", path, json!({}))
        ),
    );
    app.sign_out();
    stream.write_all(b"{}").unwrap();
    let reply = read_reply(&mut stream, false);
    assert_eq!(reply.error(), (401, "invalid_token".into()));
    assert_eq!(stand.seen().len(), 0);
}

#[test]
fn a_set_that_was_not_written_out_lets_an_app_do_nothing() {
    let (server, stand) = start_with_stand("oauth-sets");
    // What a set stands for is written in its place when the person agrees.
    // If its name were ever left there it must not mean everything.
    let named = App::new(&server, "atproto include:app.bsky.authFullApp");
    let reply = named.post("com.atproto.repo.createRecord", &write_of(POST));
    missing(&reply, "repo:*?action=create", "a write");
    let reply = named.get("app.bsky.feed.getTimeline");
    missing(&reply, &rpc("app.bsky.feed.getTimeline", APPVIEW), "a read");
    // As it is written.
    let written = App::new(
        &server,
        "atproto repo?collection=app.bsky.feed.like&collection=app.bsky.feed.post \
         rpc?lxm=app.bsky.feed.getTimeline&lxm=app.bsky.feed.getPosts&aud=did:web:api.bsky.app%23bsky_appview",
    );
    for collection in [POST, "app.bsky.feed.like"] {
        let reply = written.post("com.atproto.repo.createRecord", &write_of(collection));
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    assert_eq!(written.get("app.bsky.feed.getTimeline").status, 200);
    assert_eq!(
        stand.only().service_token()["lxm"],
        "app.bsky.feed.getTimeline"
    );
    let reply = written.post(
        "com.atproto.repo.createRecord",
        &write_of("app.bsky.graph.follow"),
    );
    assert_eq!(reply.error(), (403, "ScopeMissingError".into()));
    let reply = written.get("app.bsky.feed.getLikes");
    assert_eq!(reply.error(), (403, "ScopeMissingError".into()));
}

#[test]
fn a_token_from_before_a_refresh_is_good_until_it_runs_out() {
    let server = start("oauth-older-token");
    let app = App::new(&server, "atproto").ready();
    let newer = app.client.refresh(&server, &app.tokens.refresh).tokens();
    let mut seen = HashSet::new();
    for access in [&app.tokens.access, &newer.access] {
        let target = "com.atproto.server.getSession";
        let reply = app.client.call(&server, access, "GET", target, "", "");
        assert_eq!(reply.status, 200, "{}", reply.text());
        assert!(seen.insert(access.clone()));
    }
}
