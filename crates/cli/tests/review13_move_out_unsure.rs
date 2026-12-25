//! fff6e49 has a `move-out` that stopped ask the PLC directory once where the
//! DID is (`still_here`, crates/cli/src/moving.rs), and make the account
//! active here again if that one answer still names this server. It does so
//! whatever stopped the move, including when the directory was sent the
//! operation and its fate is not known, or is known: an answer lost on the
//! way back, a gateway in front of the directory giving up (504) while the
//! directory finishes the write, or a 200 for the operation followed by a
//! read that does not show it yet. Then the operation lands a moment later,
//! and the account ends active here while the directory names the new
//! server: writes here are taken, announced, and go nowhere, and the move
//! cannot be run again, since the operation that landed dropped this store's
//! rotation key.
//!
//! The stand-ins are those of review12_move_out_directory_refuses.rs; the
//! directory here can take the operation a little after answering, or
//! answer a read without it for a little while.

#![allow(
    clippy::type_complexity,
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_drisl::Value;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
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

fn solarpds_in(dir: &PathBuf, args: &[&str]) -> Output {
    program().current_dir(dir).args(args).output().unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

struct Req {
    method: String,
    path: String,
    body: Vec<u8>,
}

/// An answer, or none: the connection closed with nothing sent, as one
/// that breaks after the request went out.
type Answer = Option<(u16, &'static str, Vec<u8>)>;
type Handler = Arc<dyn Fn(&Req) -> Answer + Send + Sync>;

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
                let path = target.split('?').next().unwrap().to_owned();
                let Some((status, kind, answer)) = handler(&Req { method, path, body }) else {
                    return;
                };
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

fn ok_json(body: String) -> Answer {
    Some((200, "application/json", body.into_bytes()))
}

/// How the directory meets the move's operation (every operation after the
/// genesis).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Directory {
    /// Refuses it, as the directory does an operation it will not take.
    Refuses,
    /// A gateway in front of it answers 504, and the directory, slow but
    /// not stopped, keeps the operation a little later.
    GatewayTimeoutThenTakes,
    /// The connection breaks before the answer, and the operation is kept
    /// a little later.
    DropsThenTakes,
    /// Takes it and says 200, but reads do not show it for a little while,
    /// as a replica or a cache behind the primary.
    TakesReadsLate,
}

const LATER: Duration = Duration::from_millis(2500);

/// How much later it is with this one. An operation that it took is by now waited for, seven
/// and a half seconds in all, and this is for what comes after that.
fn later(mode: Directory) -> Duration {
    if mode == Directory::TakesReadsLate {
        Duration::from_secs(10)
    } else {
        LATER
    }
}

/// A PLC directory as `mode` says. Returns its URL and the operations it
/// keeps, with when each is to be seen.
fn directory(mode: Directory) -> (String, Arc<Mutex<Vec<(String, Value, Instant)>>>) {
    let log: Arc<Mutex<Vec<(String, Value, Instant)>>> = Arc::new(Mutex::new(Vec::new()));
    let kept = log.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = stand_in(
        listener,
        Arc::new(move |req: &Req| {
            let did = req
                .path
                .trim_start_matches('/')
                .trim_end_matches("/log")
                .to_owned();
            if req.method == "POST" {
                let op = solarpds_drisl::from_json(&req.body).unwrap();
                let genesis = log.lock().unwrap().is_empty();
                if genesis {
                    log.lock().unwrap().push((did, op, Instant::now()));
                    return ok_json(String::new());
                }
                return match mode {
                    Directory::Refuses => Some((
                        400,
                        "application/json",
                        br#"{"message":"Invalid operation"}"#.to_vec(),
                    )),
                    Directory::GatewayTimeoutThenTakes | Directory::DropsThenTakes => {
                        let log = log.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(LATER);
                            log.lock().unwrap().push((did, op, Instant::now()));
                        });
                        (mode == Directory::GatewayTimeoutThenTakes)
                            .then(|| (504, "text/html", b"<h1>504 Gateway Time-out</h1>".to_vec()))
                    }
                    Directory::TakesReadsLate => {
                        log.lock()
                            .unwrap()
                            .push((did, op, Instant::now() + later(mode)));
                        ok_json(String::new())
                    }
                };
            }
            let now = Instant::now();
            let ops: Vec<Value> = log
                .lock()
                .unwrap()
                .iter()
                .filter(|(d, _, seen)| *d == did && *seen <= now)
                .map(|(_, op, _)| op.clone())
                .collect();
            ok_json(String::from_utf8(json_of(&Value::Array(ops))).unwrap())
        }),
    );
    (url, kept)
}

/// The new PDS, which takes everything.
fn new_server(did: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let rotation = SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap();
    let signing = SigningKey::from_bytes(Curve::K256, &[0x32; 32]).unwrap();
    let recommended = format!(
        r#"{{"rotationKeys":["{}"],"alsoKnownAs":["at://mover.test"],"verificationMethods":{{"atproto":"{}"}},"services":{{"atproto_pds":{{"type":"AtprotoPersonalDataServer","endpoint":"{url}"}}}}}}"#,
        rotation.public().to_did_key(),
        signing.public().to_did_key()
    );
    let handler: Handler = Arc::new(
        move |req: &Req| match req.path.trim_start_matches("/xrpc/") {
            "com.atproto.server.describeServer" => {
                ok_json(r#"{"did":"did:web:new.test","availableUserDomains":[".test"]}"#.into())
            }
            "com.atproto.server.createSession" => Some((
                401,
                "application/json",
                br#"{"error":"AuthenticationRequired","message":"Invalid identifier or password"}"#
                    .to_vec(),
            )),
            "com.atproto.server.createAccount" => ok_json(format!(
                r#"{{"did":"{did}","handle":"mover.test","accessJwt":"access","refreshJwt":"refresh"}}"#
            )),
            "com.atproto.repo.importRepo" => Some((200, "text/plain", Vec::new())),
            "com.atproto.repo.listMissingBlobs" => ok_json(r#"{"blobs":[]}"#.into()),
            "app.bsky.actor.putPreferences" => Some((200, "text/plain", Vec::new())),
            "com.atproto.identity.getRecommendedDidCredentials" => ok_json(recommended.clone()),
            "com.atproto.server.activateAccount" => Some((200, "text/plain", Vec::new())),
            _ => Some((
                404,
                "application/json",
                br#"{"error":"MethodNotImplemented"}"#.to_vec(),
            )),
        },
    );
    stand_in(listener, handler);
    url
}

/// What a move out came to, once the directory has done all it will.
struct Moved {
    output: Output,
    /// The PDS the directory names for the DID in the end.
    endpoint: String,
    /// Whether the account is active here in the end.
    active_here: bool,
    /// What a write here said, after the move-out returned.
    wrote: Output,
}

fn move_out(dir: &TempDir, mode: Directory) -> Moved {
    let (plc_url, log) = directory(mode);
    let made = solarpds_in(
        &dir.0,
        &[
            "create-account",
            "s.db",
            "--handle",
            "mover.test",
            "--hostname",
            "pds.solar.test",
            "--plc",
            &plc_url,
        ],
    );
    assert!(made.status.success(), "{}", text(&made));
    let did = text(&made)
        .split_whitespace()
        .find(|w| w.starts_with("did:plc:"))
        .unwrap()
        .trim_end_matches(',')
        .to_owned();
    let new_url = new_server(did.clone());
    let output = solarpds_in(
        &dir.0,
        &[
            "move-out",
            "s.db",
            &did,
            "--to",
            &new_url,
            "--password",
            "new-password",
            "--plc",
            &plc_url,
        ],
    );
    // Whatever the directory is going to keep, kept and to be seen.
    std::thread::sleep(later(mode) + Duration::from_millis(500));
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .all(|(_, _, seen)| *seen <= Instant::now()),
        "the directory is still busy"
    );
    std::fs::write(
        dir.file("after.json"),
        r#"{"$type":"app.bsky.feed.post","text":"written after the move-out","createdAt":"2026-12-01T00:00:00.000Z"}"#,
    )
    .unwrap();
    let wrote = solarpds_in(
        &dir.0,
        &[
            "write",
            "s.db",
            &did,
            "create",
            "app.bsky.feed.post",
            "after.json",
        ],
    );
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(&did).unwrap().unwrap();
    let active_here = store.account_status(&account).unwrap().is_none();
    let (state, _) = solarpds_server::plc_directory::state(&plc_url, &did).unwrap();
    let endpoint = state
        .unwrap()
        .services
        .iter()
        .find(|(name, _)| name == "atproto_pds")
        .map(|(_, service)| service.endpoint.clone())
        .unwrap_or_default();
    Moved {
        output,
        endpoint,
        active_here,
        wrote,
    }
}

fn assert_not_split(moved: &Moved) {
    assert!(!moved.output.status.success(), "{}", text(&moved.output));
    assert_ne!(
        moved.endpoint, "https://pds.solar.test",
        "the directory took the operation in the end"
    );
    assert!(
        !moved.active_here,
        "the directory names {} for the account, yet it was made active here again, \
         and a write here afterwards {}; move-out said:\n{}",
        moved.endpoint,
        if moved.wrote.status.success() {
            "was taken"
        } else {
            "was refused"
        },
        text(&moved.output)
    );
}

#[test]
fn an_operation_that_lands_after_a_gateway_timeout_leaves_the_account_split() {
    let dir = TempDir::new("review13-move-out-504");
    let moved = move_out(&dir, Directory::GatewayTimeoutThenTakes);
    assert_not_split(&moved);
}

#[test]
fn an_operation_that_lands_after_the_connection_broke_leaves_the_account_split() {
    let dir = TempDir::new("review13-move-out-dropped");
    let moved = move_out(&dir, Directory::DropsThenTakes);
    assert_not_split(&moved);
}

#[test]
fn an_operation_taken_with_a_200_and_read_back_late_leaves_the_account_split() {
    let dir = TempDir::new("review13-move-out-read-late");
    let moved = move_out(&dir, Directory::TakesReadsLate);
    assert_not_split(&moved);
}

#[test]
fn an_operation_the_directory_refuses_leaves_the_account_active_here() {
    // The control: refused for good, the directory still names this server,
    // and the account is active here again, as fff6e49 intends.
    let dir = TempDir::new("review13-move-out-refused");
    let moved = move_out(&dir, Directory::Refuses);
    assert!(!moved.output.status.success(), "{}", text(&moved.output));
    assert_eq!(moved.endpoint, "https://pds.solar.test");
    assert!(moved.active_here, "{}", text(&moved.output));
    assert!(moved.wrote.status.success(), "{}", text(&moved.wrote));
}
