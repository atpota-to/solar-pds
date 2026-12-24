//! 53edacf's `move-in` (crates/cli/src/moving.rs, `MoveIn::copy`) takes an
//! account already in the store, deactivated, to be the copy its own first
//! run made, and copies nothing. `move-out` leaves exactly such an account
//! behind: the repo stays, deactivated. So an account moved out with
//! `move-out`, written to at its new server, and then moved back with
//! `move-in` is never copied again. The second half then compares the old
//! server's latest revision with the stale one here and refuses, rightly,
//! "the copy here would lose that"; and every later run does the same.
//! There is no command to remove the stale copy, so the account cannot
//! come back without editing the store by hand. docs/identity.md says
//! `move-out` signs in "if the account is there already, as when moving
//! back", but `move-in` has no such case.
//!
//! The store here holds the account as `move-out` leaves it (deactivated,
//! its repo as it was when it left); an old PDS and a PLC directory stand
//! in on this machine, the PDS holding the same account with two more
//! posts written since.

#![allow(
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
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::Tid;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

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
    body: Vec<u8>,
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
                let path = target.split('?').next().unwrap().to_owned();
                let (status, kind, answer) = handler(&Req { method, path, body });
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

fn ok_json(body: String) -> (u16, &'static str, Vec<u8>) {
    (200, "application/json", body.into_bytes())
}

/// A PLC directory: keeps what is sent, gives back `/<did>/log`.
fn directory(log: Arc<Mutex<Vec<Value>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    stand_in(
        listener,
        Arc::new(move |req: &Req| {
            if req.method == "POST" {
                log.lock()
                    .unwrap()
                    .push(solarpds_drisl::from_json(&req.body).unwrap());
                return ok_json(String::new());
            }
            let ops = log.lock().unwrap().clone();
            ok_json(String::from_utf8(json_of(&Value::Array(ops))).unwrap())
        }),
    )
}

fn rotation() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x21; 32]).unwrap()
}

/// The account's PDS now, holding `repo`, answering what `move-in` asks
/// as the reference does. Returns its URL.
fn old_server(repo: Repo, log: Arc<Mutex<Vec<Value>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let did = repo.did.clone();
    let car = repo.car();
    let handler: Handler = Arc::new(
        move |req: &Req| match req.path.trim_start_matches("/xrpc/") {
            "com.atproto.server.createSession" => ok_json(format!(
                r#"{{"did":"{did}","handle":"mover.test","accessJwt":"access","refreshJwt":"refresh","active":true}}"#
            )),
            "com.atproto.sync.getRepo" => (200, "application/vnd.ipld.car", car.clone()),
            "com.atproto.sync.listBlobs" => ok_json(r#"{"cids":[]}"#.into()),
            "app.bsky.actor.getPreferences" => ok_json(r#"{"preferences":[]}"#.into()),
            "com.atproto.identity.requestPlcOperationSignature" => (200, "text/plain", Vec::new()),
            "com.atproto.sync.getLatestCommit" => ok_json(format!(
                r#"{{"cid":"{}","rev":"{}"}}"#,
                repo.commit_cid, repo.commit.rev
            )),
            "com.atproto.identity.signPlcOperation" => {
                let asked = solarpds_drisl::from_json(&req.body).unwrap();
                let wanted = plc::state_of(&asked).unwrap();
                let prev = plc::cid(log.lock().unwrap().last().unwrap()).unwrap();
                let op = plc::sign(&wanted.operation(Some(&prev)), &rotation()).unwrap();
                let json = String::from_utf8(json_of(&op)).unwrap();
                ok_json(format!(r#"{{"operation":{json}}}"#))
            }
            "com.atproto.server.deactivateAccount" => (200, "text/plain", Vec::new()),
            _ => (
                404,
                "application/json",
                br#"{"error":"MethodNotImplemented"}"#.to_vec(),
            ),
        },
    );
    stand_in(listener, handler)
}

fn move_in(dir: &TempDir, old: &str, plc_url: &str, token: Option<&str>) -> Output {
    let mut args = vec![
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
    ];
    if let Some(token) = token {
        args.extend(["--token", token]);
    }
    solarpds(dir, &args)
}

/// The scene: a DID whose PDS is a stand-in holding the account with two
/// posts more than it had when it left here; with `left_behind`, the store
/// holds it as `move-out` leaves it. Returns the old server's URL, the
/// directory's, the DID and the root of the tree of the commit the PDS holds: the
/// commit itself is signed anew here when the move is made.
fn scene(dir: &TempDir, left_behind: bool) -> (String, String, String, Cid) {
    let state = State::new(
        vec![rotation().public().to_did_key()],
        &common::key().public(),
        "mover.test",
        "https://old.example",
    );
    let genesis = plc::sign(&state.operation(None), &rotation()).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let log = Arc::new(Mutex::new(vec![genesis]));
    let plc_url = directory(log.clone());
    // What left this store, and what was written at the other server since.
    let left = Repo::build(&did, 5, 1);
    let mut records = left.records.clone();
    for n in 0..2 {
        let post = common::record_bytes(&format!("written after the move out, {n}"));
        records.insert(
            format!("app.bsky.feed.post/3mmmmmmmmmm2{n}"),
            (Cid::of_drisl(&post), post),
        );
    }
    let later = Tid::from_parts(left.commit.rev.timestamp_micros() + 60_000_000, 0).unwrap();
    let now = Repo::from_records(&did, records, later);
    let now_data = now.commit.data;
    if left_behind {
        let mut store = Store::open(&dir.file("s.db")).unwrap();
        store
            .import_repo(
                &mut &left.car()[..],
                &ImportOptions {
                    expect_did: Some(&did),
                    deactivated: true,
                    ..ImportOptions::default()
                },
            )
            .unwrap();
        store
            .set_signing_key(
                &did,
                &SigningKey::from_bytes(Curve::K256, &[0x44; 32]).unwrap(),
            )
            .unwrap();
    }
    let old = old_server(now, log);
    (old, plc_url, did, now_data)
}

#[test]
fn an_account_moved_out_cannot_be_moved_back_in() {
    let dir = TempDir::new("review11-move-back-in");
    let (old, plc_url, did, latest) = scene(&dir, true);
    let first = move_in(&dir, &old, &plc_url, None);
    eprintln!("first half: {}", text(&first));
    let second = move_in(&dir, &old, &plc_url, Some("123456"));
    eprintln!("second half: {}", text(&second));
    let again = move_in(&dir, &old, &plc_url, None);
    let third = move_in(&dir, &old, &plc_url, Some("123456"));
    eprintln!("both again: {} / {}", text(&again), text(&third));
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let here = store.account(&did).unwrap().unwrap();
    assert!(
        second.status.success() || third.status.success(),
        "the account, moved out from this store and written to since, cannot be moved \
         back: {} / {}",
        text(&second),
        text(&third)
    );
    assert_eq!(here.data, latest, "the copy here is the stale one");
}

#[test]
fn the_same_account_never_here_before_moves_in() {
    // The control: the same account, nothing of it left here.
    let dir = TempDir::new("review11-move-back-in-control");
    let (old, plc_url, did, latest) = scene(&dir, false);
    let first = move_in(&dir, &old, &plc_url, None);
    assert!(first.status.success(), "{}", text(&first));
    let second = move_in(&dir, &old, &plc_url, Some("123456"));
    assert!(second.status.success(), "{}", text(&second));
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(store.account(&did).unwrap().unwrap().data, latest);
}
