//! Review 40, the guide: the two services of docs/power.md start at the same moment.
//!
//! `solarpds-wake.service` comes after `solarpds.service`, which counts as started
//! once the program is running, long before it has looked at the store. So
//! `serve --waking` and `wake` go on side by side at every boot. `serve` reads the
//! power state, and if writes were not opened in this boot it closes them. Those were
//! two steps with nothing between them held: if `wake` opened writes in between, `serve`
//! closed them after it. `wake` had said "writes are open" and ended well, and is not
//! run again in that boot: nobody could write until somebody noticed.
//!
//! It was rare. With both started by hand in the same instant, writes were left closed
//! up to 9 times in 100. Started 450 times by systemd, which gives `serve` a
//! millisecond or so ahead, it was never seen, with syncs of 40 ms neither. `serve` now
//! looks once more under the lock that it closes them under.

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
use solarpds_testkit::run;
use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(now.as_micros()).unwrap()
}

#[test]
fn writes_that_wake_has_opened_stay_open() {
    let dir = TempDir::new("review40-wake-beside-serve");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5b; 32]).unwrap();
    store
        .create_account("did:plc:rrrrrrrrrrrrrrrrrrrrrrrr", &key, now())
        .unwrap();
    // As the night left it.
    store
        .set_power(PowerState::Asleep, Some(3600), now())
        .unwrap();

    // What `wake` does last: under the write lock it looks at the state and sets it. The
    // server starts just then, and has read the state by the time that this is committed.
    let server = RefCell::new(None);
    let opened = store
        .set_power_when(
            |power| {
                let mut serve = run::command(env!("CARGO_BIN_EXE_solarpds"));
                serve
                    .args(["serve", path.to_str().unwrap()])
                    .args(["--hostname", "pds.example.com"])
                    .args(["--listen", "127.0.0.1:0", "--waking"])
                    .stdout(Stdio::piped());
                *server.borrow_mut() = Some(serve.spawn().unwrap());
                std::thread::sleep(Duration::from_secs(2));
                power.state == PowerState::Asleep
            },
            PowerState::Awake,
            None,
            now(),
        )
        .unwrap();
    assert!(opened, "`wake` says now that writes are open");

    let mut server = server.into_inner().unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let state = store.power().unwrap().state;
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(line.starts_with("listening on"), "{line}");
    assert_eq!(
        state,
        PowerState::Awake,
        "the server has closed writes after `wake` had opened them in this boot"
    );
}

/// This one held before too. The other order: `wake` is done before the server looks.
#[test]
fn a_server_that_starts_after_wake_leaves_writes_open() {
    let dir = TempDir::new("review40-serve-after-wake");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    store.set_power(PowerState::Asleep, None, now()).unwrap();
    let woke = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .args(["wake", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(woke.status.success(), "{woke:?}");
    let mut server = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .args(["serve", path.to_str().unwrap()])
        .args(["--hostname", "pds.example.com"])
        .args(["--listen", "127.0.0.1:0", "--waking"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let state = store.power().unwrap().state;
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(line.starts_with("listening on"), "{line}");
    assert_eq!(state, PowerState::Awake);
}
