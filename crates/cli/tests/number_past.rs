//! `solarpds number-past`, run as a program: what it says it did, and what it
//! refuses. That a relay reads on after it is in `relay_after_a_copy.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_store::{PowerState, Store};
use std::process::Command;

/// Runs it with these arguments: whether it went well, and what it said.
fn number_past(dir: &TempDir, args: &[&str]) -> (bool, String) {
    let mut command = match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    };
    let output = command
        .current_dir(&dir.0)
        .arg("number-past")
        .args(args)
        .output()
        .unwrap();
    let went_well = output.status.success();
    // One of the two, and nothing in the other.
    let (said, other) = if went_well {
        (output.stdout, output.stderr)
    } else {
        (output.stderr, output.stdout)
    };
    assert!(other.is_empty(), "{args:?}");
    (went_well, String::from_utf8(said).unwrap())
}

#[test]
fn it_says_what_it_did_and_what_is_left_to_do() {
    let dir = TempDir::new("cli-number-past");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let (went_well, said) = number_past(&dir, &["s.db", "1830297600000000"]);
    assert!(went_well, "{said}");
    assert_eq!(
        said,
        "the next event here is numbered past 1830297600000000: the last number was 0\n\
         a relay that stood at 1830297600000000 reads on from there once it has been asked \
         again. `serve --crawl` asks it within twenty minutes of the next write, and `solarpds \
         request-crawl` at once. What was written here before now does not get to it\n"
    );
    assert_eq!(store.newest_event().unwrap(), 1_830_297_600_000_000);

    // Once more, and with a lower one.
    for event in ["1830297600000000", "12"] {
        let (went_well, said) = number_past(&dir, &["s.db", event]);
        assert!(went_well, "{said}");
        assert_eq!(
            said,
            "nothing was changed: the last number given out here is 1830297600000000, and the \
             next event comes after it\n"
        );
    }
}

#[test]
fn it_refuses_what_is_no_number_that_events_can_be_numbered_past() {
    let dir = TempDir::new("cli-number-past-refused");
    let store = Store::open(&dir.file("s.db")).unwrap();
    for event in [
        "0",
        "-7",
        "4503599627370497",
        "99999999999999999999",
        "2028-01-01",
        "",
    ] {
        let (went_well, said) = number_past(&dir, &["s.db", event]);
        assert!(!went_well, "{said}");
        assert_eq!(
            said,
            format!(
                "solarpds: {event:?} is not a number that events here can be numbered past, and \
                 nothing was changed: give the one from the server's log, from 1 to \
                 4503599627370496\n"
            )
        );
    }
    for args in [&["s.db"][..], &["s.db", "7", "8"]] {
        let (went_well, said) = number_past(&dir, args);
        assert!(!went_well && said.contains("solarpds number-past <store> <event>"));
    }
    // A store that is not there is not made.
    assert!(!number_past(&dir, &["none.db", "7"]).0);
    assert!(!dir.file("none.db").exists());
    store.set_power(PowerState::Asleep, None, 1).unwrap();
    let (went_well, said) = number_past(&dir, &["s.db", "7"]);
    assert!(!went_well && said.contains("solarpds wake"), "{said}");
    assert_eq!(store.newest_event().unwrap(), 0);
}
