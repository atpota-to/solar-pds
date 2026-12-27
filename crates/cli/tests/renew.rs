//! `solarpds renew`, run as a program on a store that was written to while the clock was
//! ahead, and what the server says of such a one when it starts. What it does to the repo
//! is in the store's own tests.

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
use solarpds_store::{PowerState, RecordWrite, Store};
use solarpds_testkit::run;
use std::io::{BufRead, BufReader, Read};
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:nnnnnnnnnnnnnnnnnnnnnnnn";
const YEAR: u64 = 365 * 24 * 60 * 60 * 1_000_000;

/// Whether it went well, and all that it said.
fn renew(dir: &TempDir, args: &[&str]) -> (bool, String) {
    let ran = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .current_dir(&dir.0)
        .arg("renew")
        .args(args)
        .output()
        .unwrap();
    let said = [ran.stdout, ran.stderr].concat();
    (ran.status.success(), String::from_utf8(said).unwrap())
}

/// What the server says on standard error by the time it listens.
fn started(dir: &TempDir) -> String {
    let mut server = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .current_dir(&dir.0)
        .args(["serve", "s.db", "--hostname", "pds.example.com"])
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut listening = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut listening)
        .unwrap();
    assert!(listening.starts_with("listening on "), "{listening}");
    server.kill().unwrap();
    server.wait().unwrap();
    let mut said = String::new();
    let mut err = server.stderr.take().unwrap();
    err.read_to_string(&mut said).unwrap();
    said
}

#[test]
fn a_revision_from_the_future_is_told_of_and_put_right() {
    let dir = TempDir::new("cli-renew");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4e; 32]).unwrap();
    store.create_account(DID, &key, now).unwrap();
    assert_eq!(started(&dir), "");
    let (went_well, said) = renew(&dir, &["s.db", DID, "--trust-clock"]);
    assert!(
        went_well && said.starts_with("nothing was changed: "),
        "{said}"
    );

    let write = RecordWrite::Create {
        collection: "a.b.c",
        rkey: "one",
        record: &[
            0xa1, 0x65, b'$', b't', b'y', b'p', b'e', 0x65, b'a', b'.', b'b', b'.', b'c',
        ],
    };
    let far = store.write(DID, &[write], now + 5 * YEAR).unwrap().rev;
    let said = started(&dir);
    let command = format!("`solarpds renew s.db {DID} --trust-clock` puts that right");
    assert!(said.contains(&command), "{said}");

    // It asks first, and it is not done while writes are closed.
    let (went_well, said) = renew(&dir, &["s.db", DID]);
    assert!(!went_well && said.contains("Nothing was changed"), "{said}");
    store.set_power(PowerState::WindingDown, None, now).unwrap();
    let (went_well, said) = renew(&dir, &["s.db", DID, "--trust-clock"]);
    assert!(!went_well && said.contains("writes are closed"), "{said}");
    store.set_power(PowerState::Awake, None, now).unwrap();
    assert_eq!(store.account(DID).unwrap().unwrap().rev, far);

    let (went_well, said) = renew(&dir, &["s.db", DID, "--trust-clock"]);
    assert!(
        went_well && said.contains("nothing in it was changed"),
        "{said}"
    );
    let rev = store.account(DID).unwrap().unwrap().rev.timestamp_micros();
    assert!(now < rev && rev < now + YEAR, "{rev}");
    assert_eq!(started(&dir), "");
    // Nor does a box that sleeps and wakes stay closed for what is left from then: the
    // events stamped with that time are kept for some days.
    for command in ["wind-down", "wake"] {
        let ran = run::command(env!("CARGO_BIN_EXE_solarpds"))
            .current_dir(&dir.0)
            .args([command, "s.db"])
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
    }

    let (went_well, said) = renew(&dir, &["s.db"]);
    assert!(!went_well && said.contains("solarpds renew <store> <did> [--trust-clock]"));
    let (went_well, said) = renew(&dir, &["s.db", "did:web:nobody.example"]);
    assert!(
        !went_well && said.contains("no account did:web:nobody.example"),
        "{said}"
    );
}
