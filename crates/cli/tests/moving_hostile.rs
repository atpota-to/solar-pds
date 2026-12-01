//! `move-in` against an old server that misbehaves: one that gives the
//! same `listBlobs` cursor over again, which would keep the copy going for
//! ever, and one whose refusals carry control characters, which a terminal
//! could take as commands. And what the second half says of the rotation
//! keys the move does not keep, and a password read from standard input.
//!
//! The stand-ins are those of review11_move_in_missing_blobs.rs.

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
    /// Every page of `listBlobs` gives the same cursor.
    RepeatCursor,
    /// The second blob is refused with control characters in the message.
    Escapes,
}

/// An account on an old PDS, its DID in a stand-in directory, with three
/// images. Returns the old server's URL, the DID, the blobs' CIDs, and the
/// directory's URL.
fn old_server(mode: Blobs) -> (String, String, Vec<Cid>, String, String) {
    let rotation = SigningKey::from_bytes(Curve::K256, &[0x21; 32]).unwrap();
    let rotation_did_key = rotation.public().to_did_key();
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
    let list_calls = Arc::new(Mutex::new(0u32));
    let counted = list_calls.clone();
    let handler: Handler = {
        let did = did.clone();
        let cids = cids.clone();
        Arc::new(move |req: &Req| {
            let nsid = req.path.trim_start_matches("/xrpc/");
            match nsid {
                "com.atproto.server.createSession"
                    if !String::from_utf8_lossy(&req.body).contains("\"the-password\"") =>
                {
                    (
                        401,
                        "application/json",
                        br#"{"error":"AuthenticationRequired"}"#.to_vec(),
                    )
                }
                "com.atproto.server.createSession" => ok_json(format!(
                    r#"{{"did":"{did}","handle":"mover.test","accessJwt":"access","refreshJwt":"refresh","active":true}}"#
                )),
                "com.atproto.sync.getRepo" => (200, "application/vnd.ipld.car", car.clone()),
                "com.atproto.sync.listBlobs" if mode == Blobs::RepeatCursor => {
                    let mut asked = list_calls.lock().unwrap();
                    *asked += 1;
                    if *asked > 50 {
                        return (500, "application/json", br#"{"error":"Enough"}"#.to_vec());
                    }
                    ok_json(format!(r#"{{"cids":["{}"],"cursor":"again"}}"#, cids[0]))
                }
                "com.atproto.sync.listBlobs" => {
                    let list: Vec<String> = cids.iter().map(|c| format!("\"{c}\"")).collect();
                    ok_json(format!(r#"{{"cids":[{}]}}"#, list.join(",")))
                }
                "com.atproto.sync.getBlob" => {
                    let cid = req.param("cid").unwrap();
                    let n = cids.iter().position(|c| c.to_string() == cid).unwrap();
                    if mode == Blobs::Escapes && n == 1 {
                        return (
                            400,
                            "application/json",
                            b"{\"error\":\"Odd\",\"message\":\"\\u001b[2J\\u001b]0;owned\\u0007\"}"
                                .to_vec(),
                        );
                    }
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
    LIST_CALLS.with(|c| *c.borrow_mut() = Some(counted));
    (old_url, did, cids, plc_url, rotation_did_key)
}

thread_local! {
    /// How many times the old server was asked for `listBlobs`, for the
    /// test that made it.
    static LIST_CALLS: std::cell::RefCell<Option<Arc<Mutex<u32>>>> =
        const { std::cell::RefCell::new(None) };
}

fn list_calls() -> u32 {
    LIST_CALLS.with(|c| *c.borrow().as_ref().unwrap().lock().unwrap())
}

/// Runs `move-in` as its documentation says, both halves, the first
/// half again if it failed. Returns each run's output and whether the
/// finishing run succeeded.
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

#[test]
fn a_listing_that_never_ends_is_not_asked_for() {
    // move-in copies the blobs the records name, each by its CID, and does
    // not ask the old server to list them, so a listing that repeats its
    // cursor for ever does not matter.
    let dir = TempDir::new("moving-hostile-cursor");
    let (old, did, cids, plc_url, _) = old_server(Blobs::RepeatCursor);
    let first = solarpds(&dir, &args(&old, &plc_url));
    assert!(first.status.success(), "{}", text(&first));
    assert_eq!(list_calls(), 0);
    let store = solarpds_store::Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(&did).unwrap().unwrap();
    for cid in &cids {
        assert!(store.blob(&account, cid).unwrap().is_some(), "{cid}");
    }
}

#[test]
fn control_characters_from_the_old_server_are_escaped() {
    let dir = TempDir::new("moving-hostile-escapes");
    let (old, _, _, plc_url, _) = old_server(Blobs::Escapes);
    // The refused blob is said and passed over, since e8dafcf's review; the
    // refusal is what is checked here.
    let first = solarpds(&dir, &args(&old, &plc_url));
    let said = text(&first);
    assert!(
        !said.contains('\u{1b}') && !said.contains('\u{7}'),
        "{said:?}"
    );
    assert!(said.contains("\\u{1b}[2J"), "{said:?}");
}

#[test]
fn the_rotation_keys_the_move_drops_are_named() {
    let dir = TempDir::new("moving-hostile-rotation");
    let (old, _, _, plc_url, old_rotation) = old_server(Blobs::Fine);
    let first = solarpds(&dir, &args(&old, &plc_url));
    assert!(first.status.success(), "{}", text(&first));
    let mut finishing = args(&old, &plc_url);
    finishing.extend(["--token", "123456"]);
    let finish = solarpds(&dir, &finishing);
    assert!(finish.status.success(), "{}", text(&finish));
    assert!(
        text(&finish).contains("keeps none of these rotation keys"),
        "{}",
        text(&finish)
    );
    assert!(text(&finish).contains(&old_rotation), "{}", text(&finish));
}

/// Runs the program with `input` on its standard input.
fn solarpds_with_input(dir: &TempDir, args: &[&str], input: &[u8]) -> Output {
    let mut child = program()
        .current_dir(&dir.0)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn a_password_is_read_from_standard_input() {
    let dir = TempDir::new("moving-hostile-stdin");
    let (old, _, _, plc_url, _) = old_server(Blobs::Fine);
    let mut asked = args(&old, &plc_url);
    let at = asked.iter().position(|a| *a == "the-password").unwrap();
    asked[at] = "-";
    let read = solarpds_with_input(&dir, &asked, b"the-password\n");
    assert!(read.status.success(), "{}", text(&read));
    let wrong = solarpds_with_input(&dir, &asked, b"another\n");
    assert!(!wrong.status.success(), "{}", text(&wrong));
    let none = solarpds_with_input(&dir, &asked, b"");
    assert!(
        text(&none).contains("found no password on standard input"),
        "{}",
        text(&none)
    );
}
