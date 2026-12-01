//! 53edacf's `move-in` (crates/cli/src/moving.rs, `MoveIn::copy`) takes an
//! account that is already in the store, deactivated, to be a finished
//! copy: "was copied here already; asking for a new code", and nothing is
//! copied. But the first run makes the account (the repo is imported)
//! before it copies a single blob, so a first run that fails part way
//! through the blobs (a connection reset, a timeout, the old server
//! restarting) leaves exactly that. Run again, as anyone would after an
//! error, it copies nothing more; the second half, with the code, has the
//! old server sign the move, sends it to the PLC directory, activates the
//! account here and deactivates it there, and never looks at the blobs.
//! The images the records show are not here, and the old server, the
//! account now deactivated there, no longer serves them.
//!
//! The same end comes without any failure if the old server gives back a
//! blob whose bytes are not the ones its records name: `add_blob` says
//! `NotReferenced` and `copy_blobs` passes over it in silence.
//!
//! An old PDS and a PLC directory stand in on this machine, each a few
//! lines: the old PDS answers the calls `move-in` makes, as the reference
//! does, and signs the operation it is asked for with its rotation key.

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

/// How the old server misbehaves with blobs.
#[derive(Clone, Copy, PartialEq)]
enum Blobs {
    /// Nothing goes wrong.
    Fine,
    /// The second blob fails once, as a connection that drops would.
    FailOnce,
    /// The third blob comes back as other bytes, as a recompressed image.
    Different,
}

/// An account on an old PDS, its DID in a stand-in directory, with three
/// images. Returns the old server's URL, the DID, the blobs' CIDs, and the
/// directory's URL.
fn old_server(mode: Blobs) -> (String, String, Vec<Cid>, String) {
    let rotation = SigningKey::from_bytes(Curve::K256, &[0x21; 32]).unwrap();
    let repo_key = common::key();
    // The old server's address first, for the DID's genesis to name.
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
    let car = repo.car();
    let failed_once = Arc::new(Mutex::new(false));
    let handler: Handler = {
        let did = did.clone();
        let cids = cids.clone();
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
                    if mode == Blobs::FailOnce && n == 1 {
                        let mut failed = failed_once.lock().unwrap();
                        if !*failed {
                            *failed = true;
                            return (
                                502,
                                "application/json",
                                br#"{"error":"UpstreamFailure","message":"try again"}"#.to_vec(),
                            );
                        }
                    }
                    let mut bytes = blobs[n].0.clone();
                    if mode == Blobs::Different && n == 2 {
                        bytes[0] ^= 0xff;
                    }
                    (200, "image/png", bytes)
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
    (old_url, did, cids, plc_url)
}

/// Runs `move-in` as its documentation says, both halves, the first
/// half again if it failed. Returns each run's output and whether the
/// finishing run succeeded.
fn move_in(dir: &TempDir, old: &str, plc_url: &str) -> (Vec<String>, bool) {
    let args = [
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
    let mut said = Vec::new();
    let first = solarpds(dir, &args);
    said.push(text(&first));
    if !first.status.success() {
        let again = solarpds(dir, &args);
        said.push(text(&again));
        assert!(again.status.success(), "{said:?}");
    }
    let mut finishing = args.to_vec();
    finishing.extend(["--token", "123456"]);
    let finish = solarpds(dir, &finishing);
    said.push(text(&finish));
    (said, finish.status.success())
}

/// Which of `cids` the store holds for `did`.
fn blobs_here(dir: &TempDir, did: &str, cids: &[Cid]) -> Vec<bool> {
    let store = solarpds_store::Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(did).unwrap().unwrap();
    cids.iter()
        .map(|cid| store.blob(&account, cid).unwrap().is_some())
        .collect()
}

#[test]
fn a_first_run_cut_short_in_the_blobs_finishes_without_them() {
    let dir = TempDir::new("review11-move-in-cut-short");
    let (old, did, cids, plc_url) = old_server(Blobs::FailOnce);
    let (said, finished) = move_in(&dir, &old, &plc_url);
    for s in &said {
        eprintln!("--- {s}");
    }
    let here = blobs_here(&dir, &did, &cids);
    eprintln!("finished: {finished}; blobs here: {here:?}");
    assert!(
        !finished || here.iter().all(|h| *h),
        "the first run failed at the second of three blobs; run again it copied \
         nothing ({:?}), and the move finished with blobs here: {here:?}",
        said.get(1)
    );
}

#[test]
fn a_blob_given_back_different_is_passed_over_in_silence() {
    let dir = TempDir::new("review11-move-in-different");
    let (old, did, cids, plc_url) = old_server(Blobs::Different);
    let (said, finished) = move_in(&dir, &old, &plc_url);
    let here = blobs_here(&dir, &did, &cids);
    eprintln!("{said:?}\nfinished: {finished}; blobs here: {here:?}");
    assert!(
        !finished || here.iter().all(|h| *h),
        "the old server gave back other bytes for the third blob; the move finished, \
         saying {:?}, with blobs here: {here:?}",
        said.first()
    );
}

#[test]
fn with_nothing_going_wrong_every_blob_comes() {
    // The control: the same move, the old server well behaved.
    let dir = TempDir::new("review11-move-in-fine");
    let (old, did, cids, plc_url) = old_server(Blobs::Fine);
    let (said, finished) = move_in(&dir, &old, &plc_url);
    assert!(finished, "{said:?}");
    assert_eq!(blobs_here(&dir, &did, &cids), vec![true, true, true]);
}
