//! 3577c09 has `move-in`'s second half (crates/cli/src/moving.rs,
//! `MoveIn::finish`) say what to do when the PLC directory may have taken
//! the operation that names this server: "Once it answers, look at what it
//! names: if this server, run `solarpds activate <store> <did>` and
//! deactivate the account at <from>; if <from>, nothing has moved".
//!
//! Neither half of that works as given:
//!
//! - `solarpds activate` refuses an account the store holds no DID document
//!   for ("give it one with identity first"), and the first half of
//!   `move-in` keeps none: the document is kept only after the operation is
//!   read back (`keep_identity`), which is what did not happen. So the one
//!   command the operator is told to run fails, with the directory naming
//!   this server and the account deactivated here. `move-in` run again
//!   says the same ("to make the account active here again, run `solarpds
//!   activate`"), and `identity` with the directory's document is refused
//!   too, since its key does not verify the repo's commit, until given
//!   `--any-key` (probes/cli-probe_finish_recovery.rs).
//! - `<from>` is the address given with `--from`, which is not what the
//!   directory names for the old server whenever the two differ: for an
//!   account on bsky.social, `--from https://bsky.social` and a DID document
//!   that names `https://<host>.host.bsky.network`.
//!
//! The stand-ins are those of moving_hostile.rs and the probe
//! cli-probe_finish_unsure.rs of the review of 95c974d: an old server, and
//! a directory that answers the operation with a 504 and keeps it 2.5 s
//! later, as one behind a front that timed out would.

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

fn ok_json(body: String) -> (u16, &'static str, Vec<u8>) {
    (200, "application/json", body.into_bytes())
}

/// How the directory answers the move's operation.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    /// 200, kept at once.
    Taken,
    /// 504, and kept 2.5 s later.
    TimeoutThenKept,
    /// 504, and not kept.
    TimeoutNotKept,
}

/// A PLC directory: keeps what is sent as `answer` says, gives back
/// `/<did>/log`.
fn directory(log: Arc<Mutex<Vec<Value>>>, answer: Answer) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    stand_in(
        listener,
        Arc::new(move |req: &Req| {
            if req.method == "POST" {
                let op = solarpds_drisl::from_json(&req.body).unwrap();
                match answer {
                    Answer::Taken => {
                        log.lock().unwrap().push(op);
                        return (200, "text/plain", Vec::new());
                    }
                    Answer::TimeoutThenKept => {
                        let log = log.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(2500));
                            log.lock().unwrap().push(op);
                        });
                    }
                    Answer::TimeoutNotKept => {}
                }
                return (504, "text/html", b"<h1>504 Gateway Time-out</h1>".to_vec());
            }
            let ops = log.lock().unwrap().clone();
            ok_json(String::from_utf8(json_of(&Value::Array(ops))).unwrap())
        }),
    )
}

/// An account on an old PDS, its DID in a stand-in directory, with three
/// images. The DID's genesis names `endpoint` for its PDS, or the old
/// server's own address. Returns the old server's URL, the DID and the
/// directory's URL.
fn old_server(endpoint: Option<&str>, answer: Answer) -> (String, String, String) {
    let rotation = SigningKey::from_bytes(Curve::K256, &[0x21; 32]).unwrap();
    let repo_key = common::key();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let old_url = format!("http://{}", listener.local_addr().unwrap());
    let state = State::new(
        vec![rotation.public().to_did_key()],
        &repo_key.public(),
        "mover.test",
        endpoint.unwrap_or(&old_url),
    );
    let genesis = plc::sign(&state.operation(None), &rotation).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let log = Arc::new(Mutex::new(vec![genesis]));
    let plc_url = directory(log.clone(), answer);

    let blobs: Vec<(Vec<u8>, &str)> = (0..3u8)
        .map(|n| ((0..70_000u32).map(|i| (i as u8) ^ n).collect(), "image/png"))
        .collect();
    let cids: Vec<Cid> = blobs.iter().map(|(b, _)| Cid::of_raw(b)).collect();
    let repo = Repo::build_with_blobs(&did, 5, 1, &blobs);
    let car = repo.car();
    let handler: Handler = {
        let did = did.clone();
        Arc::new(move |req: &Req| {
            let nsid = req.path.trim_start_matches("/xrpc/");
            match nsid {
                "com.atproto.server.createSession" => ok_json(format!(
                    r#"{{"did":"{did}","handle":"mover.test","accessJwt":"access","refreshJwt":"refresh","active":true}}"#
                )),
                "com.atproto.sync.getRepo" => (200, "application/vnd.ipld.car", car.clone()),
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
                    repo.commit_cid, repo.commit.rev
                )),
                "com.atproto.identity.signPlcOperation" => {
                    // As the reference does: the fields asked for, after the
                    // last operation, signed with the server's rotation key.
                    let asked = solarpds_drisl::from_json(&req.body).unwrap();
                    let wanted = plc::state_of(&asked).unwrap();
                    let prev = plc::cid(log.lock().unwrap().last().unwrap()).unwrap();
                    let op = plc::sign(&wanted.operation(Some(&prev)), &rotation).unwrap();
                    let json = String::from_utf8(json_of(&op)).unwrap();
                    ok_json(format!(r#"{{"operation":{json}}}"#))
                }
                "com.atproto.server.deactivateAccount" => (200, "text/plain", Vec::new()),
                _ => (
                    404,
                    "application/json",
                    br#"{"error":"MethodNotImplemented"}"#.to_vec(),
                ),
            }
        })
    };
    stand_in(listener, handler);
    (old_url, did, plc_url)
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

/// Both halves of the move; returns what the second said.
fn move_in(dir: &TempDir, old: &str, plc_url: &str) -> Output {
    let copy = solarpds(dir, &args(old, plc_url));
    assert!(copy.status.success(), "{}", text(&copy));
    let mut finishing = args(old, plc_url);
    finishing.extend(["--token", "the-code"]);
    solarpds(dir, &finishing)
}

fn active_here(dir: &TempDir, did: &str) -> bool {
    let store = solarpds_store::Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(did).unwrap().unwrap();
    store.account_status(&account).unwrap().is_none()
}

#[test]
fn the_advice_after_an_unknown_answer_makes_the_account_active_here() {
    let dir = TempDir::new("review15-finish-advice-activate");
    let (old, did, plc_url) = old_server(None, Answer::TimeoutThenKept);
    let finish = move_in(&dir, &old, &plc_url);
    let said = text(&finish);
    // The directory answers, and names this server.
    let start = Instant::now();
    while named(&plc_url, &did) != "https://pds.solar.test" {
        assert!(start.elapsed() < Duration::from_secs(20), "never kept");
        std::thread::sleep(Duration::from_millis(200));
    }
    if active_here(&dir, &did) {
        // Finished after all, as a fix that waits for the directory would.
        return;
    }
    // What finish says to do: run the same command again. (The review
    // found it said to run `solarpds activate`, which cannot work: the
    // store keeps no DID document until the directory gives the new one
    // back.)
    assert!(said.contains("run this same command again"), "{said}");
    let mut finishing = args(&old, &plc_url);
    finishing.extend(["--token", "the-code"]);
    let again = solarpds(&dir, &finishing);
    assert!(
        again.status.success(),
        "with the directory naming this server, running finish again fails:\n{}\n\
         finish had said:\n{said}",
        text(&again)
    );
    assert!(active_here(&dir, &did));
}

#[test]
fn the_advice_names_what_the_directory_names_for_the_old_server() {
    let dir = TempDir::new("review15-finish-advice-endpoint");
    // As for an account on bsky.social: signed in to at one address, named
    // in the DID document by another.
    let (old, did, plc_url) = old_server(Some("https://old.pds.test"), Answer::TimeoutNotKept);
    let finish = move_in(&dir, &old, &plc_url);
    let said = text(&finish);
    assert!(!finish.status.success(), "{said}");
    assert!(said.contains("may have taken the operation"), "{said}");
    std::thread::sleep(Duration::from_millis(500));
    // Nothing moved: the directory names the old server as it did.
    assert_eq!(named(&plc_url, &did), "https://old.pds.test");
    assert!(
        said.contains("https://old.pds.test"),
        "with nothing moved the directory names https://old.pds.test, which the advice \
         never mentions, so the operator cannot match it to either case:\n{said}"
    );
}

#[test]
fn control_a_finish_the_directory_answers_leaves_the_account_active_here() {
    let dir = TempDir::new("review15-finish-advice-control");
    let (old, did, plc_url) = old_server(None, Answer::Taken);
    let finish = move_in(&dir, &old, &plc_url);
    assert!(finish.status.success(), "{}", text(&finish));
    assert_eq!(named(&plc_url, &did), "https://pds.solar.test");
    assert!(active_here(&dir, &did));
    // And the store has what `activate` checks.
    let again = solarpds(&dir, &["activate", "s.db", &did]);
    assert!(again.status.success(), "{}", text(&again));
}
