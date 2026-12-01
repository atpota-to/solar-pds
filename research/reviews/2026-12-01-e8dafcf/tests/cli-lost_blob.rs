//! e8dafcf has `move-in`'s first half (crates/cli/src/moving.rs,
//! `copy_blobs`) ask the old server for every blob the records here refer to
//! and do not have, by its CID, where it used to ask only for the blobs the
//! old server listed. A `getBlob` that is refused stops the first half, as
//! before, before the old server is asked to email the code. So a blob the
//! old server cannot give, one it has lost for good, stops every run of the
//! first half at the same place: the blobs after it (in order of CID) are
//! never copied, no code is asked for, and the second half, the only place
//! `--leave-missing-blobs` is taken, is never reached. docs/identity.md says
//! the flag is "for one the old server has lost for good", and the fix for
//! the review of 53edacf (finding 1) wants such a blob to end in the second
//! half refusing unless the flag is given.
//!
//! The stand-in old server answers `getBlob` for the lost blob as the
//! reference PDS (@atproto/pds 0.6.1) does for one it has no file or row
//! for: 400 `InvalidRequest`, "Blob not found". It lists only the blobs it
//! holds, as a server that lists its files would; the reference lists the
//! lost one too (from `record_blob`), so against it the first half stopped
//! before e8dafcf as well.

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


fn ok_json(body: String) -> (u16, &'static str, Vec<u8>) {
    (200, "application/json", body.into_bytes())
}

/// A PLC directory that takes what it is sent and gives back `/<did>/log`.
fn directory(log: Arc<Mutex<Vec<Value>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    stand_in(
        listener,
        Arc::new(move |req: &Req| {
            if req.method == "POST" {
                log.lock()
                    .unwrap()
                    .push(solarpds_drisl::from_json(&req.body).unwrap());
                return (200, "text/plain", Vec::new());
            }
            let ops = log.lock().unwrap().clone();
            ok_json(String::from_utf8(json_of(&Value::Array(ops))).unwrap())
        }),
    )
}

/// The old server, as far as a test needs to see it.
struct Old {
    url: String,
    did: String,
    /// The three images' CIDs, in order of CID.
    cids: Vec<Cid>,
    plc: String,
    /// The CIDs `getBlob` was asked for, in order.
    asked: Arc<Mutex<Vec<String>>>,
    /// How many times the code was asked for.
    codes: Arc<Mutex<usize>>,
}

/// An account on an old PDS with three images, its DID in a stand-in
/// directory. With `lost`, the old server has lost the image that comes
/// first in order of CID.
fn old_server(lost: bool) -> Old {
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
    let mut cids: Vec<Cid> = blobs.iter().map(|(b, _)| Cid::of_raw(b)).collect();
    let repo = Repo::build_with_blobs(&did, 5, 1, &blobs);
    let car = repo.car();
    cids.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let gone = if lost { Some(cids[0]) } else { None };
    let asked = Arc::new(Mutex::new(Vec::new()));
    let codes = Arc::new(Mutex::new(0));
    let handler: Handler = {
        let did = did.clone();
        let asked = asked.clone();
        let codes = codes.clone();
        Arc::new(move |req: &Req| {
            let nsid = req.path.trim_start_matches("/xrpc/");
            match nsid {
                "com.atproto.server.createSession" => ok_json(format!(
                    r#"{{"did":"{did}","handle":"mover.test","accessJwt":"access","refreshJwt":"refresh","active":true}}"#
                )),
                "com.atproto.sync.getRepo" => (200, "application/vnd.ipld.car", car.clone()),
                "com.atproto.sync.listBlobs" => {
                    let list: Vec<String> = blobs
                        .iter()
                        .map(|(b, _)| Cid::of_raw(b))
                        .filter(|c| Some(*c) != gone)
                        .map(|c| format!("\"{c}\""))
                        .collect();
                    ok_json(format!(r#"{{"cids":[{}]}}"#, list.join(",")))
                }
                "com.atproto.sync.getBlob" => {
                    let cid = req.param("cid").unwrap().to_owned();
                    asked.lock().unwrap().push(cid.clone());
                    if gone.is_some_and(|g| g.to_string() == cid) {
                        // As the reference answers for a blob it has no
                        // file or row for.
                        return (
                            400,
                            "application/json",
                            br#"{"error":"InvalidRequest","message":"Blob not found"}"#.to_vec(),
                        );
                    }
                    let found = blobs
                        .iter()
                        .find(|(b, _)| Cid::of_raw(b).to_string() == cid);
                    match found {
                        Some((bytes, _)) => (200, "image/png", bytes.clone()),
                        None => (
                            400,
                            "application/json",
                            br#"{"error":"BlobNotFound","message":"Blob not found"}"#.to_vec(),
                        ),
                    }
                }
                "app.bsky.actor.getPreferences" => ok_json(r#"{"preferences":[]}"#.into()),
                "com.atproto.identity.requestPlcOperationSignature" => {
                    *codes.lock().unwrap() += 1;
                    (200, "text/plain", Vec::new())
                }
                "com.atproto.sync.getLatestCommit" => ok_json(format!(
                    r#"{{"cid":"{}","rev":"{}"}}"#,
                    repo.commit_cid, repo.commit.rev
                )),
                "com.atproto.identity.signPlcOperation" => {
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
    Old {
        url: old_url,
        did,
        cids,
        plc: plc_url,
        asked,
        codes,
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

/// Which of `cids` the store holds for `did`.
fn blobs_here(dir: &TempDir, did: &str, cids: &[Cid]) -> Vec<bool> {
    let store = solarpds_store::Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(did).unwrap().unwrap();
    cids.iter()
        .map(|cid| store.blob(&account, cid).unwrap().is_some())
        .collect()
}

fn active_here(dir: &TempDir, did: &str) -> bool {
    let store = solarpds_store::Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(did).unwrap().unwrap();
    store.account_status(&account).unwrap().is_none()
}

#[test]
fn a_blob_the_old_server_has_lost_can_be_left_behind() {
    let dir = TempDir::new("review16-lost-blob");
    let old = old_server(true);
    let args = args(&old.url, &old.plc);
    // The first half, run twice, as its message says to when a blob is
    // not here.
    let first = solarpds(&dir, &args);
    let again = solarpds(&dir, &args);
    let here = blobs_here(&dir, &old.did, &old.cids);
    let said = format!(
        "first run:\n{}\nsecond run:\n{}\ngetBlob asked for: {:?}\n\
         blobs here, in order of CID: {here:?}\ncodes asked for: {}",
        text(&first),
        text(&again),
        old.asked.lock().unwrap(),
        old.codes.lock().unwrap()
    );
    assert!(
        first.status.success() && again.status.success(),
        "the old server has lost one of three images for good; every run of the first half \
         stops at it, before the code is asked for, so --leave-missing-blobs can never be \
         given to the second half:\n{said}"
    );
    assert_eq!(here, vec![false, true, true], "{said}");
    assert!(*old.codes.lock().unwrap() >= 1, "{said}");
    // The second half refuses without the flag...
    let mut finishing = args.clone();
    finishing.extend(["--token", "the-code"]);
    let refused = solarpds(&dir, &finishing);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(
        text(&refused).contains("--leave-missing-blobs"),
        "{}",
        text(&refused)
    );
    // ...and moves the account given it.
    finishing.push("--leave-missing-blobs");
    let finished = solarpds(&dir, &finishing);
    assert!(finished.status.success(), "{}", text(&finished));
    assert!(active_here(&dir, &old.did));
}

#[test]
fn control_with_every_blob_there_both_halves_go_through() {
    let dir = TempDir::new("review16-lost-blob-control");
    let old = old_server(false);
    let args = args(&old.url, &old.plc);
    let first = solarpds(&dir, &args);
    assert!(first.status.success(), "{}", text(&first));
    assert_eq!(*old.codes.lock().unwrap(), 1);
    assert_eq!(
        blobs_here(&dir, &old.did, &old.cids),
        vec![true, true, true]
    );
    let mut finishing = args.clone();
    finishing.extend(["--token", "the-code"]);
    let finished = solarpds(&dir, &finishing);
    assert!(finished.status.success(), "{}", text(&finished));
    assert!(active_here(&dir, &old.did));
}
