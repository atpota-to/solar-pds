//! Review of 72dbb28: the store now refuses `set_identity` while writes
//! are closed. `move-out` (crates/cli/src/moving.rs) sends the repo and the
//! blobs to the new server, sends the operation that names the new server
//! to the PLC directory, and then keeps the new document here
//! (`keep_identity`, a `set_identity`) before it asks the new server to
//! activate the account. A `wind-down` while the repo is on its way (the
//! battery reaches 15% during a long move on a Pi) makes that local
//! bookkeeping fail after the directory has taken the operation: the
//! command stops with "writes are closed", `activateAccount` is never
//! asked, and the account is deactivated here and at the new server while
//! the directory names the new one: active nowhere. Run again after `wake`,
//! `move-out` refuses, since the operation it sent left this store's
//! rotation key out ("rotation keys do not include this store's"), so the
//! way back is to ask the new server by hand. Before 72dbb28 the move
//! finished whatever the state.
//!
//! The stand-ins are those of review12_move_out_directory_refuses.rs.
//!
//! What is asked: once the directory names the new server, the new server
//! has been asked to activate the account.

#![allow(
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
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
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

/// A PLC directory: keeps what is sent, gives back `/<did>/log`. With
/// `refuse_later`, every operation after the first is refused with a 429,
/// as a directory that is overloaded answers. (The review had a 503; a 503
/// may come from a proxy that passed the operation on, and is taken since
/// as no answer, review14_proxy_503.rs.)
fn directory(refuse_later: bool) -> String {
    let log: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    stand_in(
        listener,
        Arc::new(move |req: &Req| {
            let did = req.path.trim_start_matches('/').trim_end_matches("/log");
            if req.method == "POST" && refuse_later && !log.lock().unwrap().is_empty() {
                return (429, "text/plain", b"try again later".to_vec());
            }
            if req.method == "POST" {
                log.lock().unwrap().push((
                    did.to_owned(),
                    solarpds_drisl::from_json(&req.body).unwrap(),
                ));
                return ok_json(String::new());
            }
            let ops: Vec<Value> = log
                .lock()
                .unwrap()
                .iter()
                .filter(|(d, _)| d == did)
                .map(|(_, op)| op.clone())
                .collect();
            ok_json(String::from_utf8(json_of(&Value::Array(ops))).unwrap())
        }),
    )
}

/// The new PDS. When the repo arrives, `during` runs, if given. Returns
/// its URL and where the repo it was sent is kept; `activated` is set
/// when it is asked to activate the account.
fn new_server(
    did: String,
    during: Option<Box<dyn Fn() + Send + Sync>>,
    refuse_repo: bool,
    activated: Arc<Mutex<bool>>,
) -> (String, Arc<Mutex<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let rotation = SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap();
    let signing = SigningKey::from_bytes(Curve::K256, &[0x32; 32]).unwrap();
    let recommended = format!(
        r#"{{"rotationKeys":["{}"],"alsoKnownAs":["at://mover.test"],"verificationMethods":{{"atproto":"{}"}},"services":{{"atproto_pds":{{"type":"AtprotoPersonalDataServer","endpoint":"{url}"}}}}}}"#,
        rotation.public().to_did_key(),
        signing.public().to_did_key()
    );
    let received = Arc::new(Mutex::new(Vec::new()));
    let kept = received.clone();
    let handler: Handler = Arc::new(
        move |req: &Req| match req.path.trim_start_matches("/xrpc/") {
            "com.atproto.server.describeServer" => {
                ok_json(r#"{"did":"did:web:new.test","availableUserDomains":[".test"]}"#.into())
            }
            "com.atproto.server.createSession" => (
                401,
                "application/json",
                br#"{"error":"AuthenticationRequired","message":"Invalid identifier or password"}"#
                    .to_vec(),
            ),
            "com.atproto.server.createAccount" => ok_json(format!(
                r#"{{"did":"{did}","handle":"mover.test","accessJwt":"access","refreshJwt":"refresh"}}"#
            )),
            "com.atproto.repo.importRepo" => {
                *kept.lock().unwrap() = req.body.clone();
                if let Some(during) = &during {
                    during();
                }
                if refuse_repo {
                    (
                        500,
                        "application/json",
                        br#"{"error":"InternalServerError"}"#.to_vec(),
                    )
                } else {
                    (200, "text/plain", Vec::new())
                }
            }
            "com.atproto.repo.listMissingBlobs" => ok_json(r#"{"blobs":[]}"#.into()),
            "app.bsky.actor.putPreferences" => (200, "text/plain", Vec::new()),
            "com.atproto.identity.getRecommendedDidCredentials" => ok_json(recommended.clone()),
            "com.atproto.server.activateAccount" => {
                *activated.lock().unwrap() = true;
                (200, "text/plain", Vec::new())
            }
            _ => (
                404,
                "application/json",
                br#"{"error":"MethodNotImplemented"}"#.to_vec(),
            ),
        },
    );
    stand_in(listener, handler);
    (url, received)
}

/// An account made here with a new did:plc, with one post. Returns the
/// directory's URL and the DID.
fn account_here(dir: &TempDir, refuse_later: bool) -> (String, String) {
    let plc_url = directory(refuse_later);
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
    for (name, words) in [
        ("before.json", "written before"),
        ("during.json", "written during the move"),
    ] {
        std::fs::write(
            dir.file(name),
            format!(r#"{{"$type":"app.bsky.feed.post","text":"{words}","createdAt":"2026-12-01T00:00:00.000Z"}}"#),
        )
        .unwrap();
    }
    let wrote = solarpds_in(
        &dir.0,
        &[
            "write",
            "s.db",
            &did,
            "create",
            "app.bsky.feed.post",
            "before.json",
        ],
    );
    assert!(wrote.status.success(), "{}", text(&wrote));
    (plc_url, did)
}

fn move_out(dir: &TempDir, wind_down_during: bool) -> (Output, String, bool) {
    let (plc_url, did) = account_here(dir, false);
    let during: Option<Box<dyn Fn() + Send + Sync>> = wind_down_during.then(|| {
        let path = dir.0.clone();
        Box::new(move || {
            let wound = solarpds_in(&path, &["wind-down", "s.db"]);
            assert!(wound.status.success(), "{}", text(&wound));
        }) as Box<dyn Fn() + Send + Sync>
    });
    let activated = Arc::new(Mutex::new(false));
    let (new_url, _) = new_server(did.clone(), during, false, activated.clone());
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
    let (state, _) = solarpds_server::plc_directory::state(&plc_url, &did).unwrap();
    let endpoint = state
        .unwrap()
        .services
        .iter()
        .find(|(name, _)| name == "atproto_pds")
        .map(|(_, service)| service.endpoint.clone())
        .unwrap_or_default();
    let activated = *activated.lock().unwrap();
    (output, endpoint, activated)
}

#[test]
fn a_wind_down_during_a_move_out_does_not_leave_the_account_active_nowhere() {
    let dir = TempDir::new("review18-move-out-wind-down");
    let (output, endpoint, activated) = move_out(&dir, true);
    let named_new = endpoint != "https://pds.solar.test";
    assert!(
        !named_new || activated,
        "the directory names {endpoint}, the account is deactivated here, and the new server \
         was never asked to activate it; move-out said:\n{}",
        text(&output)
    );
}

/// The control: the same move with writes open throughout finishes, and
/// the new server is asked to activate the account.
#[test]
fn control_a_move_out_with_writes_open_activates_at_the_new_server() {
    let dir = TempDir::new("review18-move-out-wind-down-control");
    let (output, endpoint, activated) = move_out(&dir, false);
    assert!(output.status.success(), "{}", text(&output));
    assert_ne!(endpoint, "https://pds.solar.test");
    assert!(activated);
}
