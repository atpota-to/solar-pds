//! `solarpds power`, `wind-down` and `wake`, as a box's supervisor runs
//! them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{PowerState, Store};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

const DID: &str = "did:plc:wwwwwwwwwwwwwwwwwwwwwwww";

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

fn now_micros() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros(),
    )
    .unwrap()
}

/// A store with one account whose first commit was made at `at`.
fn store_with_account(dir: &TempDir, at: u64) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5a; 32]).unwrap();
    store.create_account(DID, &key, at).unwrap();
}

fn state(dir: &TempDir) -> PowerState {
    Store::open_existing(&dir.file("s.db"))
        .unwrap()
        .power()
        .unwrap()
        .state
}

/// A relay on this machine that answers every request 200 and keeps the
/// bodies it was sent.
fn relay() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            // The head, and as much body as it says.
            loop {
                let n = stream.read(&mut piece).unwrap_or(0);
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&piece[..n]);
                if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&got[..end]).to_ascii_lowercase();
                    let length: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    if got.len() >= end + 4 + length {
                        let first = head.lines().next().unwrap_or_default().to_owned();
                        let body = String::from_utf8_lossy(&got[end + 4..end + 4 + length]);
                        kept.lock().unwrap().push(format!("{first} {body}"));
                        break;
                    }
                }
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    (url, asked)
}

#[test]
fn the_state_shown_and_set() {
    let dir = TempDir::new("cli-power-shown");
    store_with_account(&dir, now_micros());
    let shown = solarpds(&dir, &["power", "s.db"]);
    assert!(shown.status.success(), "{}", text(&shown));
    assert_eq!(text(&shown).trim(), "awake: writes open");
    let set = solarpds(&dir, &["power", "s.db", "thrifty", "--battery", "30"]);
    assert!(set.status.success(), "{}", text(&set));
    let said = text(&set);
    let (state_of, reading) = said.split_once('\n').unwrap();
    assert!(
        state_of.starts_with("thrifty: writes open, since "),
        "{said}"
    );
    assert!(
        reading.starts_with("battery 30%, read just now ("),
        "{said}"
    );
    // Neither a state the commands below set, nor a charge past full.
    for args in [
        &["power", "s.db", "waking"][..],
        &["power", "s.db", "asleep"][..],
        &["power", "s.db", "--battery", "101"][..],
    ] {
        let refused = solarpds(&dir, args);
        assert!(!refused.status.success(), "{args:?}: {}", text(&refused));
    }
    assert_eq!(state(&dir), PowerState::Thrifty);
}

#[test]
fn winding_down_and_waking() {
    let dir = TempDir::new("cli-power-cycle");
    store_with_account(&dir, now_micros());
    let wound = solarpds(&dir, &["wind-down", "s.db", "--retry-after", "600"]);
    assert!(wound.status.success(), "{}", text(&wound));
    assert!(
        text(&wound).contains("the store is checkpointed: the power can go"),
        "{}",
        text(&wound)
    );
    let power = Store::open_existing(&dir.file("s.db"))
        .unwrap()
        .power()
        .unwrap();
    // Asleep: wound down, and the power can go.
    assert_eq!(
        (power.state, power.retry_after),
        (PowerState::Asleep, Some(600))
    );
    // Writes closed open only through the wake checklist.
    let refused = solarpds(&dir, &["power", "s.db", "awake"]);
    assert!(!refused.status.success());
    assert!(
        text(&refused).contains("run `solarpds wake`"),
        "{}",
        text(&refused)
    );
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert!(
        text(&woken).ends_with("writes are open\n"),
        "{}",
        text(&woken)
    );
    assert_eq!(state(&dir), PowerState::Awake);
}

/// To open a pipe is to wait for whoever writes in it, and a supervisor would wait for
/// this command until the battery is empty.
#[test]
#[cfg(unix)]
fn a_pipe_in_the_place_of_its_lock_is_named_and_not_waited_for() {
    let dir = TempDir::new("wind-down-pipe");
    store_with_account(&dir, now_micros());
    let pipe = dir.file("s.db.wind-down");
    let made = Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    for command in ["wind-down", "wake"] {
        let mut child = program()
            .current_dir(&dir.0)
            .args([command, "s.db"])
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let began = std::time::Instant::now();
        while child.try_wait().unwrap().is_none() {
            if began.elapsed() > std::time::Duration::from_secs(10) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{command} waits for the pipe");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let ran = child.wait_with_output().unwrap();
        assert_eq!(ran.status.code(), Some(1));
        let said = String::from_utf8(ran.stderr).unwrap();
        assert!(
            said.ends_with("s.db.wind-down: it is not a plain file\n"),
            "{said}"
        );
    }
}

#[test]
fn a_clock_behind_the_newest_commit_keeps_writes_closed() {
    let dir = TempDir::new("cli-power-clock");
    // A commit an hour from now, as a store holds after a clock that ran
    // ahead, or a board that woke at 1970.
    store_with_account(&dir, now_micros() + 3_600_000_000);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(!woken.status.success(), "{}", text(&woken));
    assert!(
        text(&woken)
            .contains("earlier than the newest time here, a commit's, an event's or a space's"),
        "{}",
        text(&woken)
    );
    assert_eq!(state(&dir), PowerState::Waking);
}

/// What is in spaces has revisions by the same clock, which nobody would see
/// from the commits and the events: a clock behind those is as wrong.
#[test]
fn a_clock_behind_what_is_in_spaces_keeps_writes_closed() {
    use solarpds_store::space::SpaceWrite;
    let dir = TempDir::new("cli-power-clock-spaces");
    let (now, ahead) = (now_micros(), now_micros() + 3_600_000_000);
    store_with_account(&dir, now - 1_000_000);
    let uri = format!("at:space/{DID}/com.example.room/diary");
    let write = |rkey: &str, at: u64| {
        let store = Store::open_existing(&dir.file("s.db")).unwrap();
        let account = store.account(DID).unwrap().unwrap();
        let space = solarpds_syntax::SpaceRef::new(&uri).unwrap();
        let policy = br#"{"$type":"com.atproto.personalspace.policy"}"#;
        let policy = solarpds_drisl::from_json(policy).unwrap();
        let policy = solarpds_space::Policy::read(&policy).unwrap();
        if store.hosted_space(space).unwrap().is_none() {
            store.space_create(&account, space, &policy, at).unwrap();
        }
        let mut record = Vec::new();
        let value = solarpds_drisl::from_json(br#"{"$type":"com.example.note"}"#).unwrap();
        assert!(value.encode(&mut record));
        let path = format!("com.example.note/{rkey}");
        let write = SpaceWrite::Put {
            path: solarpds_syntax::RepoPath::new(&path).unwrap(),
            record: &record,
        };
        let done = store.space_write(&account, space, &[write], at).unwrap();
        done.unwrap().rev.timestamp_micros()
    };
    write("a", now);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));

    write("b", ahead);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(!woken.status.success(), "{}", text(&woken));
    let said = text(&woken);
    assert!(said.contains(&solarpds_repo::datetime(ahead)), "{said}");
    assert_eq!(state(&dir), PowerState::Waking);
    let woken = solarpds(&dir, &["wake", "s.db", "--trust-clock"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert_eq!(state(&dir), PowerState::Awake);
    assert!(write("c", now_micros()) > ahead);
}

#[test]
fn relays_are_asked_to_read_the_server_again() {
    let dir = TempDir::new("cli-power-crawl");
    store_with_account(&dir, now_micros());
    let (relay, asked) = relay();
    // One relay that answers, and one that is not there: that one is said,
    // and does not keep writes closed.
    let gone = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let woken = solarpds(
        &dir,
        &[
            "wake",
            "s.db",
            "--crawl",
            &relay,
            "--crawl",
            &gone,
            "--hostname",
            "pds.example.com",
        ],
    );
    assert!(woken.status.success(), "{}", text(&woken));
    let said = text(&woken);
    assert!(
        said.contains(&format!("{relay} was asked to read pds.example.com")),
        "{said}"
    );
    assert!(
        said.contains(&format!("{gone} could not be asked")),
        "{said}"
    );
    assert_eq!(state(&dir), PowerState::Awake);
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].starts_with("post /xrpc/com.atproto.sync.requestcrawl")
            && asked[0].contains(r#"{"hostname":"pds.example.com"}"#),
        "{asked:?}"
    );
    // A relay with no name to give it is a mistake.
    let usage = solarpds(&dir, &["wake", "s.db", "--crawl", &relay]);
    assert!(!usage.status.success(), "{}", text(&usage));
}

#[test]
fn serve_waking_closes_writes_before_it_listens() {
    let dir = TempDir::new("cli-power-serve-waking");
    store_with_account(&dir, now_micros());
    let mut server = program()
        .current_dir(&dir.0)
        .args([
            "serve",
            "s.db",
            "--hostname",
            "pds.test",
            "--listen",
            "127.0.0.1:0",
            "--waking",
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut out = std::io::BufReader::new(server.stdout.take().unwrap());
    std::io::BufRead::read_line(&mut out, &mut line).unwrap();
    assert!(line.starts_with("listening on "), "{line}");
    assert_eq!(state(&dir), PowerState::Waking);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert_eq!(state(&dir), PowerState::Awake);
    server.kill().unwrap();
    let _ = server.wait();
}

/// Started again in the boot that writes were opened in, as after a crash, it has
/// nothing to close and waits for nobody: an import may have the store for a while.
#[test]
fn serve_waking_with_writes_open_starts_beside_another_write() {
    let dir = TempDir::new("cli-power-serve-beside-a-write");
    store_with_account(&dir, now_micros());
    let first_line = || {
        let mut server = program()
            .current_dir(&dir.0)
            .args(["serve", "s.db", "--hostname", "pds.test"])
            .args(["--listen", "127.0.0.1:0", "--waking"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut out = std::io::BufReader::new(server.stdout.take().unwrap());
        std::io::BufRead::read_line(&mut out, &mut line).unwrap();
        server.kill().unwrap();
        let _ = server.wait();
        line.starts_with("listening on ")
    };
    assert!(first_line());
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));

    // Its look at the power is under the write lock, and takes as long as the server.
    let store = Store::open(&dir.file("s.db")).unwrap();
    let started = std::cell::Cell::new(false);
    let look = |_: &solarpds_store::Power| {
        started.set(first_line());
        false
    };
    store
        .set_power_when(look, PowerState::Awake, None, now_micros())
        .unwrap();
    assert!(started.get());
    assert_eq!(store.power().unwrap().state, PowerState::Awake);
}
