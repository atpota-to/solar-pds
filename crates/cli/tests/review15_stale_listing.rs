//! 3577c09 replaces the page bound on `listBlobs` (move-in, `copy_blobs` in
//! crates/cli/src/moving.rs) with `Listing`: a list may name at most twice
//! the blobs the records here refer to and a thousand more. A list longer
//! than that is refused, and the move-in stops before it has copied what is
//! on the pages after.
//!
//! An honest old server can list more than that. The reference PDS
//! (@atproto/pds 0.6.1) lists `record_blob`, and its `importRepo` leaves the
//! rows of the records an import deletes in that table (`deleteRecord`
//! removes the record and its backlinks only; ordinary deletes go through
//! `deleteDereferencedBlobs`, an import does not). So an account that moves
//! from the reference to here, deletes posts with images here, and moves
//! back (move-out, whose importRepo applies the deletions), has the
//! reference list those images on its next `listBlobs` though no record
//! refers to them, and it still serves them. Moving in again stops with
//! "gave com.atproto.sync.listBlobs more blobs than the records here call
//! for" once more than the account's images and a thousand were deleted.
//! Before 3577c09 the bound was ten pages of 500 and more for a larger
//! account, room for some 4,500 such names; the probe
//! reference-round-trip.py of this review shows it with the reference.
//!
//! The old server here lists as the reference does in that case: three
//! images the records refer to and `stale` that none do, in order of CID,
//! 500 a page, the last CID as cursor, and serves every one.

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

/// A PLC directory that gives back `/<did>/log`.
fn directory(log: Arc<Mutex<Vec<Value>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    stand_in(
        listener,
        Arc::new(move |_: &Req| {
            let ops = log.lock().unwrap().clone();
            ok_json(String::from_utf8(json_of(&Value::Array(ops))).unwrap())
        }),
    )
}

/// An account on an old PDS whose records refer to three images, and
/// which lists `stale` more that no record refers to. Returns the old
/// server's URL, the DID, the directory's URL, and how many times
/// `getBlob` was asked.
fn old_server(stale: usize) -> (String, String, String, Arc<Mutex<usize>>) {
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
    let plc_url = directory(Arc::new(Mutex::new(vec![genesis])));

    let mut blobs: Vec<(Vec<u8>, &str)> = (0..3u8)
        .map(|n| ((0..70_000u32).map(|i| (i as u8) ^ n).collect(), "image/png"))
        .collect();
    let repo = Repo::build_with_blobs(&did, 5, 1, &blobs);
    let car = repo.car();
    // The images of records deleted while the account was elsewhere.
    for n in 0..stale {
        blobs.push((
            format!("an image of a post deleted, {n}").into_bytes(),
            "image/png",
        ));
    }
    let mut listed: Vec<(String, usize)> = blobs
        .iter()
        .enumerate()
        .map(|(n, (b, _))| (Cid::of_raw(b).to_string(), n))
        .collect();
    // In order of CID, as the reference lists them.
    listed.sort();
    let asked = Arc::new(Mutex::new(0usize));
    let counted = asked.clone();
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
                    let limit: usize = req.param("limit").unwrap_or("500").parse().unwrap();
                    let after = req.param("cursor").unwrap_or("");
                    let page: Vec<&String> = listed
                        .iter()
                        .map(|(c, _)| c)
                        .filter(|c| c.as_str() > after)
                        .take(limit)
                        .collect();
                    let cids: Vec<String> = page.iter().map(|c| format!("\"{c}\"")).collect();
                    // The last CID as cursor, on a short page too.
                    match page.last() {
                        Some(last) => ok_json(format!(
                            r#"{{"cursor":"{last}","cids":[{}]}}"#,
                            cids.join(",")
                        )),
                        None => ok_json(r#"{"cids":[]}"#.into()),
                    }
                }
                "com.atproto.sync.getBlob" => {
                    *asked.lock().unwrap() += 1;
                    let cid = req.param("cid").unwrap();
                    let n = listed.iter().find(|(c, _)| c == cid).unwrap().1;
                    (200, blobs[n].1, blobs[n].0.clone())
                }
                "app.bsky.actor.getPreferences" => ok_json(r#"{"preferences":[]}"#.into()),
                "com.atproto.identity.requestPlcOperationSignature" => {
                    (200, "text/plain", Vec::new())
                }
                "com.atproto.sync.getLatestCommit" => ok_json(format!(
                    r#"{{"cid":"{}","rev":"{}"}}"#,
                    repo.commit_cid, repo.commit.rev
                )),
                _ => (
                    404,
                    "application/json",
                    br#"{"error":"MethodNotImplemented"}"#.to_vec(),
                ),
            }
        })
    };
    stand_in(listener, handler);
    (old_url, did, plc_url, counted)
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

/// The first half of move-in, from an old server that lists `stale`
/// images no record refers to; returns its output and how many blobs it
/// was asked for.
fn copy(name: &str, stale: usize) -> (Output, usize) {
    let dir = TempDir::new(name);
    let (old, _did, plc_url, asked) = old_server(stale);
    let copy = solarpds(&dir, &args(&old, &plc_url));
    let asked = *asked.lock().unwrap();
    (copy, asked)
}

#[test]
fn an_old_server_listing_the_images_of_deleted_posts_is_moved_from() {
    let (copy, asked) = copy("review15-stale-listing-1200", 1200);
    let said = text(&copy);
    assert!(
        copy.status.success(),
        "the old server listed the 3 images the records refer to and 1,200 of posts \
         deleted, as the reference does after a round trip; refused after {asked} blobs:\n{said}"
    );
    assert!(
        said.contains("3 blobs copied this time, 0 the records refer to not here"),
        "{said}"
    );
}

#[test]
fn control_fewer_images_of_deleted_posts() {
    let (copy, asked) = copy("review15-stale-listing-900", 900);
    let said = text(&copy);
    assert!(copy.status.success(), "{said}");
    assert!(
        said.contains("3 blobs copied this time, 0 the records refer to not here"),
        "{said}"
    );
    // At 3101bb4 each is fetched whole and dropped: 903 asked for.
    println!("getBlob asked {asked} times");
}
