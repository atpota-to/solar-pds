//! Review of 7a68956: docs/power.md says a relay that cannot be asked to
//! crawl "is said, and does not keep writes closed". `wake` asks each relay
//! before it opens writes, and the outbound client bounds each read at 30
//! seconds but not the whole answer. A relay that answers a byte at a time
//! (here a header that grows by a byte every half second) keeps `wake` in
//! its crawl requests, and writes closed, for as long as it likes: hours,
//! up to the 64 KiB a head may have.
//!
//! What is asked: writes open within 15 seconds whatever a relay does.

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
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:ssssssssssssssssssssssss";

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

fn now_micros() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros(),
    )
    .unwrap()
}

fn state(dir: &TempDir) -> PowerState {
    Store::open_existing(&dir.file("s.db"))
        .unwrap()
        .power()
        .unwrap()
        .state
}

/// A relay on this machine that reads a request, then answers it slowly:
/// with `drip`, a status line and then a header a byte every half second
/// until told to stop; without, 200 at once.
fn relay(drip: bool, stop: Arc<AtomicBool>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut got = Vec::new();
                let mut piece = [0u8; 4096];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut piece) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&piece[..n]),
                    }
                }
                if !drip {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return;
                }
                if stream.write_all(b"HTTP/1.1 200 OK\r\nx-slow: ").is_err() {
                    return;
                }
                while !stop.load(Ordering::Relaxed) {
                    if stream.write_all(b"a").is_err() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
        }
    });
    url
}

struct Waking(Child);

impl Drop for Waking {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wake_with(dir: &TempDir, relay: &str) -> Waking {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x60; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    store
        .set_power(PowerState::Waking, None, now_micros())
        .unwrap();
    drop(store);
    Waking(
        program()
            .current_dir(&dir.0)
            .args([
                "wake",
                "s.db",
                "--crawl",
                relay,
                "--hostname",
                "pds.example.com",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

/// Whether writes opened within `within`.
fn opened_within(dir: &TempDir, within: Duration) -> bool {
    let began = Instant::now();
    while began.elapsed() < within {
        if state(dir) == PowerState::Awake {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

#[test]
fn a_relay_that_answers_slowly_does_not_keep_writes_closed() {
    let dir = TempDir::new("review17-slow-relay");
    let stop = Arc::new(AtomicBool::new(false));
    let relay = relay(true, stop.clone());
    let waking = wake_with(&dir, &relay);
    let opened = opened_within(&dir, Duration::from_secs(15));
    stop.store(true, Ordering::Relaxed);
    drop(waking);
    assert!(
        opened,
        "writes still closed after 15 seconds of a relay answering a byte at a time"
    );
}

/// The control: a relay that answers at once, and writes open.
#[test]
fn control_a_relay_that_answers_lets_writes_open() {
    let dir = TempDir::new("review17-slow-relay-control");
    let stop = Arc::new(AtomicBool::new(false));
    let relay = relay(false, stop);
    let _waking = wake_with(&dir, &relay);
    assert!(opened_within(&dir, Duration::from_secs(15)));
}
