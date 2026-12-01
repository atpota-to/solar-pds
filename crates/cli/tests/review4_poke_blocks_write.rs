//! Review of the step 3 fixes: `solarpds write` hangs, after committing,
//! when whatever holds `<store>.poke` is not reading it.
//!
//! After each commit the store sends one byte to `<store>.poke` with a
//! blocking `send_to` (`Store::announce`, `crates/store/src/lib.rs`). On
//! Linux a Unix datagram socket queues at most `net.unix.max_dgram_qlen`
//! datagrams (10 by default, 11 in practice) for a receiver; past that a
//! blocking sender sleeps until the receiver reads, with no timeout. So when
//! the server has been stopped (Ctrl-Z in the terminal it runs in, `kill
//! -STOP`, a debugger) or is otherwise not reading, or any other process of
//! the owner's has bound that path, the twelfth write blocks for ever. Its
//! commit is already made, so an owner who gives up with Ctrl-C and tries
//! again posts twice.
//!
//! Here a socket bound at `<store>.poke` and never read stands in for the
//! stopped server. Five more writes than the queue holds are each given 10
//! seconds.
//!
//! Changed from the reviewer's to run the program through
//! `SOLARPDS_TEST_RUNNER`, as the other command-line tests do, so that it
//! also runs under emulation for ARM.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::os::unix::net::UnixDatagram;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:hhhhhhhhhhhhhhhhhhhhhhhh";

fn solarpds(dir: &TempDir) -> Command {
    let mut command = match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    };
    command.current_dir(&dir.0);
    command
}

#[test]
fn a_write_returns_when_nobody_reads_the_poke_socket() {
    let dir = TempDir::new("review4-poke-blocks");
    let made = solarpds(&dir)
        .args(["create-account", "s.db", DID])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    std::fs::write(
        dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"hi","createdAt":"2026-12-01T00:00:00.000Z"}"#,
    )
    .unwrap();
    // Bound and never read, as by a server that has been stopped.
    let _stopped = UnixDatagram::bind(dir.file("s.db.poke")).unwrap();

    // How many datagrams the kernel queues for a receiver that is not
    // reading, and five more.
    let queue: u32 = std::fs::read_to_string("/proc/sys/net/unix/max_dgram_qlen")
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(10);
    for n in 1..=queue + 5 {
        let mut child = solarpds(&dir)
            .args([
                "write",
                "s.db",
                DID,
                "create",
                "app.bsky.feed.post",
                "post.json",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let began = Instant::now();
        let finished = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if began.elapsed() > Duration::from_secs(10) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if finished.is_none() {
            let _ = child.kill();
            let _ = child.wait();
            let store = solarpds_store::Store::open_existing(&dir.file("s.db")).unwrap();
            let (_, newest) = store.event_range().unwrap().unwrap();
            panic!(
                "write {n} had not returned after 10 s; its commit was made all the same \
                 (newest event {newest}: three for the account, then one per write)"
            );
        }
        assert!(finished.unwrap().success(), "write {n} failed");
    }
}
