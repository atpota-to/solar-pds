//! e8dafcf has `move-in`'s second half (crates/cli/src/moving.rs,
//! `MoveIn::finish`) say, after the PLC directory gave no answer to the
//! operation that names this server, "Once it answers, run this same
//! command again: if the directory names https://<hostname> by then, that
//! finishes the move". Run again, `finish` goes on to `finish_after` when
//! the directory already names this server with this store's keys.
//!
//! But it looks at that only after it has compared the old server's latest
//! revision with the copy here. Until the move finishes, the account is
//! still active at the old server, and an app signed in there goes on
//! writing to it (the session keeps the old server's address). One post
//! there between the unknown answer and the run again, and:
//!
//! - the same command refuses: "has been written to at <from> since it was
//!   copied here ... run move-in again without --token to copy it again";
//! - move-in without --token refuses, since the directory names this
//!   server: "to make the account active here again, run `solarpds
//!   activate`" (and could not copy it again anyway: the old server's
//!   commit is signed with the key the directory no longer names);
//! - `solarpds activate` refuses: the store holds no DID document for the
//!   account, as it keeps one only in `finish_after`.
//!
//! So the directory names this server, the account is deactivated here and
//! active at the old server, and no command the program names gets it
//! going; only `identity --any-key` with the directory's document and then
//! `activate`, which no message names, do.
//!
//! The stand-ins are those of review15_finish_advice.rs: an old server, and
//! a directory that answers the operation with a 504 and keeps it 2.5 s
//! later.

#![allow(
    clippy::type_complexity,
    dead_code,
    unused_imports,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::{Repo, TempDir};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn program() -> Command {
    match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    }
}

fn solarpds(dir: &TempDir, args: &[&str]) -> Output {
    program().current_dir(&dir.0).args(args).output().unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A request as a stand-in server sees it.
struct Req {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Req {
    fn param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

type Handler = Arc<dyn Fn(&Req) -> (u16, &'static str, Vec<u8>) + Send + Sync>;

/// A server on this machine, one request a connection, answering with
/// `handler` on `listener`. Returns its URL.
fn stand_in(listener: TcpListener, handler: Handler) -> String {
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let handler = handler.clone();
            std::thread::spawn(move || {
                let mut got = Vec::new();
                let mut piece = [0u8; 65536];
                let end = loop {
                    if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                        break at;
                    }
                    let n = stream.read(&mut piece).unwrap();
                    if n == 0 {
                        return;
                    }
                    got.extend_from_slice(&piece[..n]);
                };
                let head = String::from_utf8(got[..end].to_vec()).unwrap();
                let length: usize = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                let mut body = got[end + 4..].to_vec();
                while body.len() < length {
                    let n = stream.read(&mut piece).unwrap();
                    if n == 0 {
                        return;
                    }
                    body.extend_from_slice(&piece[..n]);
                }
                let mut words = head.split(' ');
                let method = words.next().unwrap().to_owned();
                let target = words.next().unwrap();
                let (path, query) = target.split_once('?').unwrap_or((target, ""));
                let query = query
                    .split('&')
                    .filter(|p| !p.is_empty())
                    .map(|p| {
                        let (n, v) = p.split_once('=').unwrap_or((p, ""));
                        (unescape(n), unescape(v))
                    })
                    .collect();
                let req = Req {
                    method,
                    path: path.to_owned(),
                    query,
                    body,
                };
                let (status, kind, answer) = handler(&req);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    answer.len()
                );
                let _ = stream.write_all(&answer);
            });
        }
    });
    url
}

fn json_of(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    assert!(value.encode(&mut bytes));
    let mut out = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut out).unwrap();
    out
}

use std::sync::atomic::{AtomicBool, Ordering};

fn ok_json(body: String) -> (u16, &'static str, Vec<u8>) {
    (200, "application/json", body.into_bytes())
}

/// A PLC directory that answers the move's operation with a 504 and keeps
/// it 2.5 s later; gives back `/<did>/log`.
fn directory(log: Arc<Mutex<Vec<Value>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    stand_in(
        listener,
        Arc::new(move |req: &Req| {
            if req.method == "POST" {
                let op = solarpds_drisl::from_json(&req.body).unwrap();
                let log = log.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(2500));
                    log.lock().unwrap().push(op);
                });
                return (504, "text/html", b"<h1>504 Gateway Time-out</h1>".to_vec());
            }
            let ops = log.lock().unwrap().clone();
            ok_json(String::from_utf8(json_of(&Value::Array(ops))).unwrap())
        }),
    )
}

struct Old {
    url: String,
    did: String,
    plc: String,
    /// Set, the account has been written to at the old server: it has a
    /// later commit.
    written: Arc<AtomicBool>,
    /// How many times deactivateAccount was asked for.
    deactivated: Arc<Mutex<usize>>,
}

/// An account on an old PDS with three images, its DID in the directory
/// above.
fn old_server() -> Old {
    let rotation = SigningKey::from_bytes(Curve::K256, &[0x21; 32]).unwrap();
    let repo_key = common::key();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let old_url = format!("http://{}", listener.local_addr().unwrap());
    let state = State::new(
        vec![rotation.public().to_did_key()],
        &repo_key.public(),
        "mover.test",
        &old_url,
    );
    let genesis = plc::sign(&state.operation(None), &rotation).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let log = Arc::new(Mutex::new(vec![genesis]));
    let plc_url = directory(log.clone());

    let blobs: Vec<(Vec<u8>, &str)> = (0..3u8)
        .map(|n| ((0..70_000u32).map(|i| (i as u8) ^ n).collect(), "image/png"))
        .collect();
    let cids: Vec<Cid> = blobs.iter().map(|(b, _)| Cid::of_raw(b)).collect();
    let repo = Repo::build_with_blobs(&did, 5, 1, &blobs);
    // The same account with one record more, as after a post there.
    let later = Repo::build_with_blobs(&did, 6, 1, &blobs);
    assert!(later.commit.rev > repo.commit.rev);
    let written = Arc::new(AtomicBool::new(false));
    let deactivated = Arc::new(Mutex::new(0));
    let handler: Handler = {
        let did = did.clone();
        let written = written.clone();
        let deactivated = deactivated.clone();
        Arc::new(move |req: &Req| {
            let now = if written.load(Ordering::SeqCst) {
                &later
            } else {
                &repo
            };
            let nsid = req.path.trim_start_matches("/xrpc/");
            match nsid {
                "com.atproto.server.createSession" => ok_json(format!(
                    r#"{{"did":"{did}","handle":"mover.test","accessJwt":"access","refreshJwt":"refresh","active":true}}"#
                )),
                "com.atproto.sync.getRepo" => (200, "application/vnd.ipld.car", now.car()),
                "com.atproto.sync.listBlobs" => {
                    let list: Vec<String> = cids.iter().map(|c| format!("\"{c}\"")).collect();
                    ok_json(format!(r#"{{"cids":[{}]}}"#, list.join(",")))
                }
                "com.atproto.sync.getBlob" => {
                    let cid = req.param("cid").unwrap();
                    let n = cids.iter().position(|c| c.to_string() == cid).unwrap();
                    (200, "image/png", blobs[n].0.clone())
                }
                "app.bsky.actor.getPreferences" => ok_json(r#"{"preferences":[]}"#.into()),
                "com.atproto.identity.requestPlcOperationSignature" => {
                    (200, "text/plain", Vec::new())
                }
                "com.atproto.sync.getLatestCommit" => ok_json(format!(
                    r#"{{"cid":"{}","rev":"{}"}}"#,
                    now.commit_cid, now.commit.rev
                )),
                "com.atproto.identity.signPlcOperation" => {
                    let asked = solarpds_drisl::from_json(&req.body).unwrap();
                    let wanted = plc::state_of(&asked).unwrap();
                    let prev = plc::cid(log.lock().unwrap().last().unwrap()).unwrap();
                    let op = plc::sign(&wanted.operation(Some(&prev)), &rotation).unwrap();
                    let json = String::from_utf8(json_of(&op)).unwrap();
                    ok_json(format!(r#"{{"operation":{json}}}"#))
                }
                "com.atproto.server.deactivateAccount" => {
                    *deactivated.lock().unwrap() += 1;
                    (200, "text/plain", Vec::new())
                }
                _ => (
                    404,
                    "application/json",
                    br#"{"error":"MethodNotImplemented"}"#.to_vec(),
                ),
            }
        })
    };
    stand_in(listener, handler);
    Old {
        url: old_url,
        did,
        plc: plc_url,
        written,
        deactivated,
    }
}

fn args<'a>(old: &'a str, plc_url: &'a str) -> Vec<&'a str> {
    vec![
        "move-in",
        "s.db",
        "--from",
        old,
        "--handle",
        "mover.test",
        "--password",
        "the-password",
        "--hostname",
        "pds.solar.test",
        "--plc",
        plc_url,
    ]
}

/// What the directory names for the DID's PDS now.
fn named(plc_url: &str, did: &str) -> String {
    let (state, _) = solarpds_server::plc_directory::state(plc_url, did).unwrap();
    state
        .unwrap()
        .services
        .iter()
        .find(|(name, _)| name == "atproto_pds")
        .map(|(_, s)| s.endpoint.clone())
        .unwrap_or_default()
}

fn active_here(dir: &TempDir, did: &str) -> bool {
    let store = solarpds_store::Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(did).unwrap().unwrap();
    store.account_status(&account).unwrap().is_none()
}

/// Both halves of the move, the second answered with a 504 and the
/// operation kept after; returns once the directory names this server.
fn moved_without_an_answer(dir: &TempDir, old: &Old) -> String {
    let copy = solarpds(dir, &args(&old.url, &old.plc));
    assert!(copy.status.success(), "{}", text(&copy));
    let mut finishing = args(&old.url, &old.plc);
    finishing.extend(["--token", "the-code"]);
    let finish = solarpds(dir, &finishing);
    let said = text(&finish);
    assert!(!finish.status.success(), "{said}");
    assert!(said.contains("run this same command again"), "{said}");
    let start = Instant::now();
    while named(&old.plc, &old.did) != "https://pds.solar.test" {
        assert!(start.elapsed() < Duration::from_secs(20), "never kept");
        std::thread::sleep(Duration::from_millis(200));
    }
    said
}

#[test]
fn a_post_at_the_old_server_before_the_run_again_leaves_no_way_to_finish() {
    let dir = TempDir::new("review16-finish-after-write");
    let old = old_server();
    let first = moved_without_an_answer(&dir, &old);
    // A post at the old server, from an app still signed in there.
    old.written.store(true, Ordering::SeqCst);
    // What the program says to do, followed: the same command again...
    let mut finishing = args(&old.url, &old.plc);
    finishing.extend(["--token", "the-code"]);
    let again = solarpds(&dir, &finishing);
    let mut said = vec![
        format!("finish:\n{first}"),
        format!("finish again:\n{}", text(&again)),
    ];
    if !again.status.success() && text(&again).contains("run move-in again without --token") {
        // ...then what that says: the first half...
        let copy = solarpds(&dir, &args(&old.url, &old.plc));
        said.push(format!("move-in without --token:\n{}", text(&copy)));
        if !copy.status.success() && text(&copy).contains("solarpds activate") {
            // ...then what that says.
            let activate = solarpds(&dir, &["activate", "s.db", &old.did]);
            said.push(format!("activate:\n{}", text(&activate)));
        }
    }
    let said = said.join("\n");
    assert_eq!(
        named(&old.plc, &old.did),
        "https://pds.solar.test",
        "{said}"
    );
    assert!(
        active_here(&dir, &old.did),
        "the directory names this server, and after one post at the old server no command \
         the program names makes the account active here:\n{said}"
    );
}

#[test]
fn control_with_nothing_written_there_the_same_command_finishes() {
    let dir = TempDir::new("review16-finish-after-write-control");
    let old = old_server();
    moved_without_an_answer(&dir, &old);
    let mut finishing = args(&old.url, &old.plc);
    finishing.extend(["--token", "the-code"]);
    let again = solarpds(&dir, &finishing);
    assert!(again.status.success(), "{}", text(&again));
    assert!(
        text(&again).contains("names this server for"),
        "{}",
        text(&again)
    );
    assert!(active_here(&dir, &old.did));
    assert_eq!(*old.deactivated.lock().unwrap(), 1);
}
