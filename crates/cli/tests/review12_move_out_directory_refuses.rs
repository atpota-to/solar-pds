//! 4b4add0 has `move-out` deactivate the account here before it sends the
//! repo, and make it active again "should the move stop before the
//! directory is told" (crates/cli/src/moving.rs). But only a failure in
//! `send_to_new` does that. Once the repo, the blobs and the preferences
//! are at the new server, a failure in signing the operation, in checking
//! it, or in sending it to the PLC directory returns with `?`, and the
//! account stays deactivated here although the directory still names this
//! server: active nowhere. Deactivation is announced on the firehose
//! (`#account`, deactivated), so relays and AppViews take the account as
//! deactivated until someone runs `solarpds activate`; nothing in the
//! output says that is needed.
//!
//! The stand-ins are those of crates/cli/tests/moving_safely.rs, the
//! directory here able to refuse the move's operation as a busy or
//! unreachable directory would.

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
use solarpds_repo::{CarReader, Curve, SigningKey};
use solarpds_store::Store;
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
/// its URL and where the repo it was sent is kept.
fn new_server(
    did: String,
    during: Option<Box<dyn Fn() + Send + Sync>>,
    refuse_repo: bool,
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
            "com.atproto.server.activateAccount" => (200, "text/plain", Vec::new()),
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

/// What a move out did.
struct Moved {
    /// The PDS the directory names for the DID afterwards.
    endpoint: String,
    output: Output,
    /// The commit the new server was sent.
    sent: String,
    /// The commit here afterwards.
    here: String,
    /// Whether the account is active here afterwards.
    active_here: bool,
    /// What a write here while the repo arrived said, if one was tried.
    during: Option<Output>,
}

fn move_out(dir: &TempDir, write_during: bool, refuse_repo: bool, refuse_op: bool) -> Moved {
    let (plc_url, did) = account_here(dir, refuse_op);
    let during_output: Arc<Mutex<Option<Output>>> = Arc::new(Mutex::new(None));
    let during: Option<Box<dyn Fn() + Send + Sync>> = write_during.then(|| {
        let path = dir.0.clone();
        let did = did.clone();
        let kept = during_output.clone();
        Box::new(move || {
            let wrote = solarpds_in(
                &path,
                &[
                    "write",
                    "s.db",
                    &did,
                    "create",
                    "app.bsky.feed.post",
                    "during.json",
                ],
            );
            *kept.lock().unwrap() = Some(wrote);
        }) as Box<dyn Fn() + Send + Sync>
    });
    let (new_url, received) = new_server(did.clone(), during, refuse_repo);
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
    let car = received.lock().unwrap().clone();
    let sent = CarReader::new(&car)
        .map(|r| r.roots()[0].to_string())
        .unwrap_or_default();
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(&did).unwrap().unwrap();
    let active_here = store.account_status(&account).unwrap().is_none();
    let during = during_output.lock().unwrap().take();
    let (state, _) = solarpds_server::plc_directory::state(&plc_url, &did).unwrap();
    let endpoint = state
        .unwrap()
        .services
        .iter()
        .find(|(name, _)| name == "atproto_pds")
        .map(|(_, service)| service.endpoint.clone())
        .unwrap_or_default();
    Moved {
        endpoint,
        output,
        sent,
        here: account.commit.to_string(),
        active_here,
        during,
    }
}

#[test]
fn a_move_out_the_directory_refuses_leaves_the_account_active_here() {
    let dir = TempDir::new("review12-move-out-refused-op");
    let moved = move_out(&dir, false, false, true);
    assert!(!moved.output.status.success(), "{}", text(&moved.output));
    // The directory never took the operation: the DID names this server.
    assert_eq!(moved.endpoint, "https://pds.solar.test");
    assert!(
        moved.active_here,
        "the directory refused the operation and still names this server, \
         yet the account is left deactivated here; move-out said:\n{}",
        text(&moved.output)
    );
}

#[test]
fn a_move_out_the_directory_takes_ends_deactivated_here() {
    // The control: the same move, the directory taking the operation.
    let dir = TempDir::new("review12-move-out-taken-op");
    let moved = move_out(&dir, false, false, false);
    assert!(moved.output.status.success(), "{}", text(&moved.output));
    assert_ne!(moved.endpoint, "https://pds.solar.test");
    assert!(!moved.active_here);
}
