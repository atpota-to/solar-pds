//! 4b4add0's `MoveIn::copy` (crates/cli/src/moving.rs) says that, run
//! again, "a repo older than the old server's ... is copied again". It
//! does not compare which is older: whenever the account is here and
//! deactivated and its revision is not the old server's, the old server's
//! repo replaces it (`Store::replace_repo`), records and tree. A repo here
//! that is newer than the old server's is replaced by the older one, and
//! what was written here since is gone from the store.
//!
//! What it takes: the account here deactivated (by `solarpds deactivate`,
//! or as a move that stopped left it), an old server that still has a
//! copy, and that copy signed with the key the DID names now, which is so
//! after a round trip (moved out from here and back with no write there,
//! the copy there is this store's export). Then `move-in --from` that
//! server, as someone who wants the account active again might run, loses
//! every record written here since. Nothing checks which repo is newer,
//! nor that the DID names the old server rather than this one.
//!
//! The scene of review11_move_back_in.rs turned round: the store holds the
//! account with two posts more than the old server's copy.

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

/// Where the directory says the account is, as after it moved away.
const ELSEWHERE: &str = "https://elsewhere.test";

/// The DID, named in a stand-in directory, and two repos of it: the older
/// with five records, the newer with two posts more. The store holds
/// `here`, deactivated; the old server holds `there`. Returns the old
/// server's URL, the directory's, the DID, and the commits of the older and
/// newer repos.
///
/// The directory names `named` as the DID's PDS. Moving in, the account has
/// moved away from here, so the directory names another server. The review
/// had it name this one, which move-in now refuses on its own, as the last
/// test here shows.
fn scene(dir: &TempDir, newer_here: bool, named: &str) -> (String, String, String, Cid, Cid) {
    let state = State::new(
        vec![rotation().public().to_did_key()],
        &common::key().public(),
        "mover.test",
        named,
    );
    let genesis = plc::sign(&state.operation(None), &rotation()).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let log = Arc::new(Mutex::new(vec![genesis]));
    let plc_url = directory(log.clone());
    let older = Repo::build(&did, 5, 1);
    let mut records = older.records.clone();
    for n in 0..2 {
        let post = common::record_bytes(&format!("written here, {n}"));
        records.insert(
            format!("app.bsky.feed.post/3mmmmmmmmmm2{n}"),
            (Cid::of_drisl(&post), post),
        );
    }
    let later = Tid::from_parts(older.commit.rev.timestamp_micros() + 60_000_000, 0).unwrap();
    let newer = Repo::from_records(&did, records, later);
    let (older_commit, newer_commit) = (older.commit_cid, newer.commit_cid);
    let (here, there) = if newer_here {
        (newer, older)
    } else {
        (older, newer)
    };
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    store
        .import_repo(
            &mut &here.car()[..],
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
    drop(store);
    let old = old_server(there, log);
    (old, plc_url, did, older_commit, newer_commit)
}

/// The records of the account in the store.
fn records_here(dir: &TempDir, did: &str) -> usize {
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(did).unwrap().unwrap();
    store
        .collections(&account)
        .unwrap()
        .iter()
        .map(|c| {
            store
                .list_records(&account, c, None, false, usize::MAX, |_, _, _| true)
                .unwrap()
        })
        .sum()
}

#[test]
fn move_in_does_not_replace_a_newer_repo_with_an_older_one() {
    let dir = TempDir::new("review12-move-in-older");
    let (old, plc_url, did, older, newer) = scene(&dir, true, ELSEWHERE);
    let before = records_here(&dir, &did);
    let copied = move_in(&dir, &old, &plc_url, None);
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let here = store.account(&did).unwrap().unwrap().commit;
    let after = records_here(&dir, &did);
    assert_ne!(older, newer);
    assert_eq!(
        here,
        newer,
        "the store held the newer repo ({before} records); move-in replaced it with the old \
         server's older one ({after} records left). It said:\n{}",
        text(&copied)
    );
}

#[test]
fn move_in_replaces_an_older_repo_with_the_newer_one() {
    // The control: the case the code is for, the old server's repo newer.
    let dir = TempDir::new("review12-move-in-newer");
    let (old, plc_url, did, _, newer) = scene(&dir, false, ELSEWHERE);
    let copied = move_in(&dir, &old, &plc_url, None);
    assert!(copied.status.success(), "{}", text(&copied));
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(store.account(&did).unwrap().unwrap().commit, newer);
}

#[test]
fn move_in_refuses_while_the_directory_names_this_server() {
    // The account here is then the one that counts, however it came to be
    // deactivated: it is to be activated, not copied over.
    let dir = TempDir::new("review12-move-in-names-here");
    let (old, plc_url, did, older, _) = scene(&dir, false, "https://pds.solar.test");
    let copied = move_in(&dir, &old, &plc_url, None);
    assert!(!copied.status.success(), "{}", text(&copied));
    assert!(
        text(&copied).contains("names this server"),
        "{}",
        text(&copied)
    );
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(store.account(&did).unwrap().unwrap().commit, older);
}
