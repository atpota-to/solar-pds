//! Connections to the AppView that are kept for the next request, as they look from its side:
//! a stand-in on this machine counts them, and closes them when it likes. Which answers
//! leave one that can be used again is tried beside the code, in `solarpds-fetch`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod review8_support;

use review8_support::{
    APPVIEW, CHAT, DID, HOST, Seen, Server, call, connect, key, next_request, read_reply, sign_in,
    sign_in_as, start, start_with,
};
use serde_json::json;
use solarpds_server::Limits;
use solarpds_testkit::run::{self, patience};
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

const TIMELINE: &str = "app.bsky.feed.getTimeline";
const FEED: &str =
    "app.bsky.feed.getFeed?feed=at://did:plc:ffffffffffffffffffffffff/app.bsky.feed.generator/good";

/// What a stand-in does with a request: what it says, if anything, and whether it then waits
/// for the next one or closes the connection.
struct Does(Vec<u8>, bool);

fn stays(says: impl Into<Vec<u8>>) -> Does {
    Does(says.into(), true)
}

fn ends(says: impl Into<Vec<u8>>) -> Does {
    Does(says.into(), false)
}

/// An answer that says how long it is and nothing of the connection.
fn says(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// A service on this machine that goes on listening on a connection it has answered on.
struct Stand {
    address: SocketAddr,
    /// How many connections have been made to it, and how many of them are open.
    connections: Arc<AtomicUsize>,
    open: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Stand {
    /// `does` is told how many requests came before this one, over whichever connection.
    fn start(does: impl Fn(usize, &Seen) -> Does + Send + Sync + 'static) -> Stand {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stand = Stand {
            address: listener.local_addr().unwrap(),
            connections: Arc::default(),
            open: Arc::default(),
            seen: Arc::default(),
        };
        let (connections, open) = (stand.connections.clone(), stand.open.clone());
        let (seen, does) = (stand.seen.clone(), Arc::new(does));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                connections.fetch_add(1, Ordering::SeqCst);
                open.fetch_add(1, Ordering::SeqCst);
                let (open, seen, does) = (open.clone(), seen.clone(), does.clone());
                std::thread::spawn(move || {
                    serve_one(stream.unwrap(), &seen, &*does);
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        stand
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// Waits until this many connections are open, and no longer than is sensible.
    fn wait_for_open(&self, many: usize) {
        let late = Instant::now() + patience();
        while self.open.load(Ordering::SeqCst) != many {
            assert!(Instant::now() < late, "not {many}: {:?}", self.open);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// One connection, until either side closes it.
fn serve_one(
    mut stream: TcpStream,
    seen: &Mutex<Vec<Seen>>,
    does: &(impl Fn(usize, &Seen) -> Does + ?Sized),
) {
    while let Some(request) = next_request(&mut stream) {
        let before = {
            let mut seen = seen.lock().unwrap();
            seen.push(request.clone());
            seen.len() - 1
        };
        let Does(says, stays) = does(before, &request);
        stream.write_all(&says).unwrap();
        if !stays {
            return;
        }
    }
}

/// A server that passes requests on to this one, and the header of somebody signed in there.
fn passing_on(name: &str, stand: &Stand, limits: Limits) -> (Server, String) {
    let server = start(name, limits, &[(APPVIEW, stand.url())]);
    let auth = authorization(&sign_in(&server, &server.password));
    (server, auth)
}

fn authorization(token: &str) -> String {
    format!("Authorization: Bearer {token}\r\n")
}

/// Two clients one after the other, whose connections to this server are their own.
#[test]
fn two_timelines_go_over_one_connection_each_with_its_own_token() {
    let stand = Stand::start(|before, _| stays(says(&format!("{{\"n\":{before}}}"))));
    let (server, auth) = passing_on("kept-two", &stand, Limits::default());
    for n in 0..2 {
        let reply = call(&server, "GET", TIMELINE, &auth, "");
        assert_eq!((reply.status, reply.json()), (200, json!({"n": n})));
    }
    let seen = stand.seen();
    assert_eq!((stand.connections(), seen.len()), (1, 2));
    assert_ne!(seen[0].claims()["jti"], seen[1].claims()["jti"]);
    for seen in seen {
        assert_eq!(seen.header("connection"), None);
        assert_eq!(seen.claims()["lxm"], json!(TIMELINE));
    }
}

/// A custom feed takes two requests, of which only the second is anybody's.
#[test]
fn a_feed_is_asked_for_over_the_connection_its_record_came_by() {
    let stand = Stand::start(|_, seen| {
        stays(says(if seen.target.contains("getRecord") {
            r#"{"value":{"did":"did:web:feeds.test"}}"#
        } else {
            r#"{"feed":[]}"#
        }))
    });
    let (server, auth) = passing_on("kept-feed", &stand, Limits::default());
    let reply = call(&server, "GET", FEED, &auth, "");
    assert_eq!((reply.status, reply.json()), (200, json!({"feed": []})));
    let seen = stand.seen();
    assert_eq!((stand.connections(), seen.len()), (1, 2));
    assert_eq!(seen[0].header("authorization"), None);
    assert_eq!(seen[1].claims()["aud"], json!("did:web:feeds.test"));
}

#[test]
fn a_service_that_closes_between_two_requests_is_asked_once_for_each() {
    let stand = Stand::start(|_, _| ends(says("{}")));
    let (server, auth) = passing_on("kept-closed", &stand, Limits::default());
    for n in 1..=3 {
        assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
        assert_eq!((stand.connections(), stand.seen().len()), (n, n));
        stand.wait_for_open(0);
    }
}

/// The service cannot tell the second try from the first, and the client cannot tell that
/// there were two.
#[test]
fn a_service_that_closes_when_it_has_read_a_request_is_asked_once_more() {
    let stand = Stand::start(|before, _| match before {
        1 => ends(""),
        _ => stays(says(&format!("{{\"n\":{before}}}"))),
    });
    let (server, auth) = passing_on("kept-again", &stand, Limits::default());
    assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
    let (mut stream, mut pending) = (connect(&server), Vec::new());
    write!(
        stream,
        "GET /xrpc/{TIMELINE}?limit=5 HTTP/1.1\r\nHost: {HOST}\r\n{auth}\r\n\
         GET /xrpc/com.atproto.server.getSession HTTP/1.1\r\nHost: {HOST}\r\n{auth}\r\n"
    )
    .unwrap();
    let reply = read_reply(&mut stream, &mut pending, false);
    assert_eq!((reply.status, reply.json()), (200, json!({"n": 2})));
    let next = read_reply(&mut stream, &mut pending, false);
    assert_eq!((next.status, &next.json()["did"]), (200, &json!(DID)));
    let seen = stand.seen();
    assert_eq!((stand.connections(), seen.len()), (2, 3));
    assert_eq!(seen[1].target, seen[2].target);
    assert_eq!(seen[1].headers, seen[2].headers);
    assert_eq!(seen[1].claims()["iss"], json!(DID));
}

/// A service that has read a `POST` may have done what it says.
#[test]
fn a_post_goes_by_itself_and_never_twice() {
    let stand = Stand::start(|_, seen| match seen.method.as_str() {
        "POST" => ends(""),
        _ => stays(says("{}")),
    });
    let (server, auth) = passing_on("kept-post", &stand, Limits::default());
    assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
    let headers = format!("{auth}Content-Type: application/json\r\n");
    let seen_at = json!({"seenAt": "2026-12-01T00:00:00Z"}).to_string();
    for n in 2..=3 {
        let method = "app.bsky.notification.updateSeen";
        let reply = call(&server, "POST", method, &headers, &seen_at);
        assert_eq!(reply.error(), (502, "UpstreamFailure".into()));
        let seen = stand.seen();
        assert_eq!((stand.connections(), seen.len()), (n, n));
        let last = seen.last().unwrap();
        assert_eq!((&*last.method, &*last.body), ("POST", seen_at.as_bytes()));
        assert_eq!(last.header("connection"), Some("close"));
    }
    // The first connection is still there for whoever asks for something.
    assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
    assert_eq!((stand.connections(), stand.seen().len()), (3, 4));
}

#[test]
fn half_an_answer_is_an_error_and_not_asked_for_again() {
    let half = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{\"n\"";
    for half in [half, "HTTP/1.1 200 OK\r\n", "H"] {
        let stand = Stand::start(move |before, _| match before {
            1 => ends(half),
            _ => stays(says("{}")),
        });
        let (server, auth) = passing_on("kept-half", &stand, Limits::default());
        assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
        let reply = call(&server, "GET", TIMELINE, &auth, "");
        assert_eq!(reply.error(), (502, "UpstreamFailure".into()), "{half}");
        assert_eq!((stand.connections(), stand.seen().len()), (1, 2));
        assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
        assert_eq!((stand.connections(), stand.seen().len()), (2, 3));
    }
}

/// The client has waited for as long as it is let wait, and the service may be at work.
#[test]
fn a_wait_that_ran_out_is_an_error_and_not_begun_again() {
    let stand = Stand::start(|before, _| {
        stays(if before == 1 {
            String::new()
        } else {
            says("{}")
        })
    });
    let limits = Limits {
        write: Duration::from_secs(1),
        ..Limits::default()
    };
    let (server, auth) = passing_on("kept-wait", &stand, limits);
    assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
    let reply = call(&server, "GET", TIMELINE, &auth, "");
    assert_eq!(reply.error(), (504, "UpstreamTimeout".into()));
    assert_eq!((stand.connections(), stand.seen().len()), (1, 2));
    assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
    assert_eq!((stand.connections(), stand.seen().len()), (2, 3));
}

/// The chat is at another port of the AppView's address, and then at the same port under
/// another name. Which names, and with TLS or without, is tried in `solarpds-fetch`.
#[test]
fn another_service_never_gets_the_connection_of_the_first() {
    let appview = Stand::start(|_, _| stays(says("{}")));
    let other = Stand::start(|_, _| stays(says("{}")));
    let named = format!("http://localhost:{}", appview.address.port());
    for (name, url, stand) in [
        ("kept-port", other.url(), &other),
        ("kept-name", named, &appview),
    ] {
        let server = start(
            name,
            Limits::default(),
            &[(APPVIEW, appview.url()), (CHAT, url)],
        );
        let auth = authorization(&sign_in(&server, &server.privileged));
        let before = (appview.connections(), stand.connections());
        assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
        let to_the_chat = format!("{auth}atproto-proxy: {CHAT}\r\n");
        for _ in 0..2 {
            let reply = call(
                &server,
                "GET",
                "chat.bsky.convo.listConvos",
                &to_the_chat,
                "",
            );
            assert_eq!(reply.status, 200);
            assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
        }
        let made = appview.connections() - before.0;
        let of_the_chat = stand.connections() - before.1;
        // One for each, though both lead to the same stand-in the second time.
        let want = if name == "kept-port" { (1, 1) } else { (2, 2) };
        assert_eq!((made, of_the_chat), want, "{name}");
    }
    let hosts: Vec<_> = other
        .seen()
        .iter()
        .map(|s| s.header("host").unwrap().to_owned())
        .collect();
    assert_eq!(hosts, vec![other.address.to_string(); 2]);
}

/// Six at once have six connections, of which four stay for the next four.
#[test]
fn no_more_than_four_stay_open_after_a_rush() {
    let (six, four) = (Barrier::new(6), Barrier::new(4));
    let stand = Stand::start(move |before, _| {
        // Nobody is answered until all of them have asked.
        if before < 6 {
            six.wait()
        } else {
            four.wait()
        };
        stays(says("{}"))
    });
    let (server, auth) = passing_on("kept-four", &stand, Limits::default());
    for many in [6, 4, 4] {
        std::thread::scope(|scope| {
            for _ in 0..many {
                scope.spawn(|| assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200));
            }
        });
        stand.wait_for_open(4);
        assert_eq!(stand.connections(), 6);
    }
}

/// Nothing here has a timer that would do it. A client that goes is what has it done, and one
/// that stays without a word is sent away, by when what is kept has to be too old.
#[test]
fn what_nobody_uses_is_closed_when_a_client_goes() {
    assert!(Limits::default().kept < Limits::default().idle);
    let stand = Stand::start(|_, _| stays(says("{}")));
    let limits = Limits {
        kept: Duration::from_secs(1),
        ..Limits::default()
    };
    let (server, auth) = passing_on("kept-tidied", &stand, limits);
    // The one client there is, which stays.
    let mut client = connect(&server);
    let timeline = format!("GET /xrpc/{TIMELINE} HTTP/1.1\r\nHost: {HOST}\r\n{auth}\r\n");
    client.write_all(timeline.as_bytes()).unwrap();
    let reply = read_reply(&mut client, &mut Vec::new(), false);
    assert_eq!(reply.status, 200);
    std::thread::sleep(Duration::from_millis(1500));
    stand.wait_for_open(1);
    drop(client);
    stand.wait_for_open(0);
    assert_eq!((stand.connections(), stand.seen().len()), (1, 1));
}

/// What a client is given is what was asked in its own name, whoever had the connection
/// before it. Every seventh answer is the last on its connection, and none says so.
#[test]
fn two_accounts_at_once_never_get_each_others_answers() {
    const OTHER: &str = "did:plc:qqqqqqqqqqqqqqqqqqqqqqqq";
    const EACH: usize = 40;
    let stand = Stand::start(|before, seen| {
        let answer = says(&json!({"for": seen.claims()["iss"], "of": seen.target}).to_string());
        if before % 7 == 6 {
            ends(answer)
        } else {
            stays(answer)
        }
    });
    let other_password = Mutex::new(String::new());
    let server = start_with(
        "kept-accounts",
        Limits::default(),
        &[(APPVIEW, stand.url())],
        |store| {
            let now = 1_800_000_000_000_000;
            store.create_account(OTHER, &key(), now).unwrap();
            let account = store.account(OTHER).unwrap().unwrap();
            let password = store.create_app_password(&account, "phone", false, now);
            *other_password.lock().unwrap() = password.unwrap();
        },
    );
    let other_password = other_password.into_inner().unwrap();
    let people = [
        (DID, sign_in(&server, &server.password)),
        (OTHER, sign_in_as(&server, OTHER, &other_password)),
    ];
    std::thread::scope(|scope| {
        for (did, token) in people.iter().cycle().take(4) {
            let (server, auth) = (&server, authorization(token));
            scope.spawn(move || {
                for n in 0..EACH {
                    let target = format!("app.bsky.actor.getProfile?actor={n}.test");
                    let reply = call(server, "GET", &target, &auth, "");
                    let want = json!({"for": did, "of": format!("/xrpc/{target}")});
                    assert_eq!((reply.status, reply.json()), (200, want));
                }
            });
        }
    });
    let connections = stand.connections();
    assert!(connections < 4 * EACH * 3 / 4, "{connections}");
}

/// The log is what the whole process says on its standard error. So this program is run
/// once more for each, with nothing else in it.
fn log_of(test: &str) -> String {
    let ran = run::command(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "--nocapture", test])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    let log = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(ran.status.success(), "{said}{log}");
    assert!(said.contains("1 passed"), "{said}{log}");
    log
}

#[test]
fn the_log_has_no_line_for_what_was_mended_and_one_for_what_was_not() {
    let mended = log_of("asked_once_more_and_answered");
    assert!(!mended.contains("solarpds: passing on"), "{mended}");
    let failed = log_of("asked_once_more_and_not_answered");
    let passing_on = format!("passing on {TIMELINE}");
    for what in [&*passing_on, "looking up a feed's generator"] {
        let line = format!("solarpds: {what}: ");
        assert_eq!(failed.matches(&line).count(), 1, "{failed}");
    }
}

/// Asks twice, where the second is read and the connection closed, and says what came of
/// that. After it the service answers, or not, and then not for a feed either.
fn asked_once_more(answered: bool) {
    let stand = Stand::start(move |before, _| match before {
        0 => stays(says("{}")),
        1 => ends(""),
        _ if answered => stays(says("{}")),
        _ => ends(""),
    });
    let (server, auth) = passing_on("kept-log", &stand, Limits::default());
    assert_eq!(call(&server, "GET", TIMELINE, &auth, "").status, 200);
    let status = call(&server, "GET", TIMELINE, &auth, "").status;
    assert_eq!(status, if answered { 200 } else { 502 });
    assert_eq!((stand.connections(), stand.seen().len()), (2, 3));
    if !answered {
        assert_eq!(call(&server, "GET", FEED, &auth, "").status, 502);
    }
}

#[test]
#[ignore = "run by the test above, which reads its log"]
fn asked_once_more_and_answered() {
    asked_once_more(true);
}

#[test]
#[ignore = "run by the test above, which reads its log"]
fn asked_once_more_and_not_answered() {
    asked_once_more(false);
}
