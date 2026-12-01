//! a4b4901 bounds a list of blobs that a server pages through (`copy_blobs`
//! for `listBlobs` on move-in, `send_to_new` for `listMissingBlobs` on
//! move-out, crates/cli/src/moving.rs) by the number of pages: at most
//! `blob_pages`, the blobs the records here refer to, twice over, over 500,
//! and ten more. To stop a server that lists the same blob page after page,
//! `something_new` keeps every CID listed, as a `String`, in a `BTreeSet`.
//! But a page is only bounded by the 4 MiB a JSON answer may be, about
//! 60,000 CIDs, so the set may grow by that many on every page allowed:
//! ten pages for an account with no blobs, and two more pages for every
//! 500 blobs its records refer to. A new server (or, moving in, an old one)
//! that lists distinct CIDs it made up, with a new cursor each time, makes
//! the command hold all of them until it gives up, where before a4b4901 the
//! same server kept it going for ever, in memory that did not grow. The
//! review of 9bce856 (finding 3) had the same with cursors; the cursor is
//! now capped at 1 KiB, and the CIDs took its place.
//!
//! The stand-ins are those of review13_move_out_unsure.rs, with a new
//! server whose `listMissingBlobs` is as said. The account has no blobs.
//! How much the command holds is read from /proc while it runs (Linux).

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
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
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
                        log.lock().unwrap().push((did, op, Instant::now() + LATER));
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

/// CIDs no one has, `per_page` a page, each page new, with a new cursor.
fn made_up_page(page: usize, per_page: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(per_page * 70 + 64);
    out.extend_from_slice(format!(r#"{{"cursor":"page{page}","blobs":["#).as_bytes());
    for i in 0..per_page {
        let mut digest = [0u8; 32];
        digest[..8].copy_from_slice(&(page as u64).to_be_bytes());
        digest[8..16].copy_from_slice(&(i as u64).to_be_bytes());
        let cid = solarpds_drisl::Cid::from_digest(solarpds_drisl::Codec::Raw, &digest);
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(format!(r#"{{"cid":"{cid}"}}"#).as_bytes());
    }
    out.extend_from_slice(b"]}");
    out
}

/// The pid of the command being run, and the most it was seen to hold.
static PID: AtomicU32 = AtomicU32::new(0);
static PEAK_KIB: AtomicU64 = AtomicU64::new(0);

fn look_at_memory() {
    let pid = PID.load(Ordering::SeqCst);
    if pid == 0 {
        return;
    }
    if let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) {
        for line in status.lines() {
            if let Some(v) = line.strip_prefix("VmHWM:") {
                let kib: u64 = v.trim().trim_end_matches("kB").trim().parse().unwrap_or(0);
                PEAK_KIB.fetch_max(kib, Ordering::SeqCst);
            }
        }
    }
}

/// The new PDS, which takes everything, and lists blobs as `made_up_page`
/// makes them. Returns its URL and how many pages it was asked for.
fn new_server(did: String, per_page: usize) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let rotation = SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap();
    let signing = SigningKey::from_bytes(Curve::K256, &[0x32; 32]).unwrap();
    let recommended = format!(
        r#"{{"rotationKeys":["{}"],"alsoKnownAs":["at://mover.test"],"verificationMethods":{{"atproto":"{}"}},"services":{{"atproto_pds":{{"type":"AtprotoPersonalDataServer","endpoint":"{url}"}}}}}}"#,
        rotation.public().to_did_key(),
        signing.public().to_did_key()
    );
    let pages = Arc::new(AtomicUsize::new(0));
    let asked = pages.clone();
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
            "com.atproto.repo.listMissingBlobs" => {
                // What the command holds by now: every page before this one.
                look_at_memory();
                let page = asked.fetch_add(1, Ordering::SeqCst) + 1;
                Some((200, "application/json", made_up_page(page, per_page)))
            }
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
    (url, pages)
}

/// What a move out to such a server came to.
struct Listed {
    status: std::process::ExitStatus,
    stderr: String,
    pages: usize,
    peak_kib: u64,
}

fn move_out(dir: &TempDir, per_page: usize) -> Listed {
    let (plc_url, _) = directory(Directory::Refuses);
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
    // The account's records refer to BLOBS blobs, all here.
    let blobs: usize = std::env::var("BLOBS").ok().and_then(|b| b.parse().ok()).unwrap_or(0);
    let mut files = Vec::new();
    let mut refs = Vec::new();
    for i in 0..blobs {
        let data = format!("blob {i}").into_bytes();
        let name = format!("b{i}.bin");
        std::fs::write(dir.file(&name), &data).unwrap();
        files.push(name);
        refs.push(format!(
            r#"{{"$type":"blob","ref":{{"$link":"{}"}},"mimeType":"application/octet-stream","size":{}}}"#,
            solarpds_drisl::Cid::of_raw(&data),
            data.len()
        ));
    }
    if blobs > 0 {
        let mut args = vec!["blobs", "s.db", did.as_str()];
        args.extend(files.iter().map(String::as_str));
        args.extend(["--mime", "application/octet-stream"]);
        let added = solarpds_in(&dir.0, &args);
        assert!(added.status.success(), "{}", text(&added));
        for (n, chunk) in refs.chunks(100).enumerate() {
            std::fs::write(
                dir.file("r.json"),
                format!(
                    r#"{{"$type":"test.solar.many","blobs":[{}],"createdAt":"2026-12-01T00:00:00.000Z"}}"#,
                    chunk.join(",")
                ),
            )
            .unwrap();
            let wrote = solarpds_in(
                &dir.0,
                &["write", "s.db", &did, "create", "test.solar.many", "r.json"],
            );
            assert!(wrote.status.success(), "{n}: {}", text(&wrote));
        }
    }
    let (new_url, pages) = new_server(did.clone(), per_page);
    let mut child = program()
        .current_dir(&dir.0)
        .args([
            "move-out",
            "s.db",
            &did,
            "--to",
            &new_url,
            "--password",
            "new-password",
            "--plc",
            &plc_url,
        ])
        // A line for every blob listed and not here: not kept.
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    PEAK_KIB.store(0, Ordering::SeqCst);
    PID.store(child.id(), Ordering::SeqCst);
    while child.try_wait().unwrap().is_none() {
        look_at_memory();
        std::thread::sleep(Duration::from_millis(5));
    }
    PID.store(0, Ordering::SeqCst);
    let output = child.wait_with_output().unwrap();
    Listed {
        status: output.status,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        pages: pages.load(Ordering::SeqCst),
        peak_kib: PEAK_KIB.load(Ordering::SeqCst),
    }
}

/// Far more than the command needs for an account with no blobs; under a
/// tenth of the Pi Zero 2 W's 512 MB.
const ENOUGH_KIB: u64 = 48 * 1024;

#[test]
fn a_server_listing_full_pages_of_made_up_blobs_makes_the_command_hold_them_all() {
    let dir = TempDir::new("review14-listed-memory-full");
    let listed = move_out(&dir, 59_000);
    println!(
        "59,000 a page: {} pages asked for, peak resident {} KiB; {}",
        listed.pages, listed.peak_kib, listed.stderr
    );
    assert!(!listed.status.success());
    assert!(
        listed.peak_kib < ENOUGH_KIB,
        "moving out an account with no blobs, the command held {} KiB at most \
         over {} pages, each of 59,000 CIDs the new server made up: {}",
        listed.peak_kib,
        listed.pages,
        listed.stderr
    );
}

#[test]
fn a_server_listing_one_made_up_blob_a_page_is_stopped_holding_little() {
    // The control: the same server, one CID a page, stopped by the page
    // bound with little held.
    let dir = TempDir::new("review14-listed-memory-one");
    let listed = move_out(&dir, 1);
    println!(
        "1 a page: {} pages asked for, peak resident {} KiB; {}",
        listed.pages, listed.peak_kib, listed.stderr
    );
    assert!(!listed.status.success());
    assert!(listed.stderr.contains("more pages"), "{}", listed.stderr);
    assert!(listed.peak_kib < ENOUGH_KIB, "{} KiB", listed.peak_kib);
}
