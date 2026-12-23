//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! Anyone may push a request to `/oauth/par` in the name of an app this
//! server has never heard of, and the server then goes to read that app's
//! document. When the document's server cannot be reached,
//! `crates/server/src/oauth/clients.rs`, `unread`, writes a line to the log
//! with the whole address the stranger gave, which may be 2,048 bytes long.
//! Each address is new, so remembering for a minute that the last one failed
//! holds nothing back.
//!
//! One network has thirty turns in five minutes, which is 64 KB of log and
//! 18 MB a day. Between networks there is no limit but the three turns there
//! are at once, and a turn is over as soon as a name does not resolve. The
//! log is standard error, which on a box is the system's journal or a file:
//! on the SD card that docs/oauth.md says a stranger's request leaves nothing
//! on. The comment beside the same line for permission sets, in `sets.rs`,
//! says that "a stranger must not be able to fill the log".
//!
//! The log is the standard error of the whole process, so each test here runs
//! this program again, as a server with strangers at it, and reads what that
//! one wrote.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, form, request, start};
use solarpds_server::Trouble;
use std::process::Command;

/// Says to be the server, and how many strangers there are.
const STRANGERS: &str = "REVIEW21_STORE_STRANGERS";
/// How many requests there are in all.
const REQUESTS: usize = 300;
/// What is thought a fair amount to write for all of them: more than the
/// thirty lines one network can cause.
const FAIR: usize = 80_000;

/// The server, with a few hundred requests from this many networks. A test
/// so that it can be asked for by name; by itself it does nothing.
#[test]
fn the_server_that_the_other_tests_here_start() {
    let Ok(networks) = std::env::var(STRANGERS) else {
        return;
    };
    let networks: usize = networks.parse().unwrap();
    let server = start("review21-store-log");
    let mut answers = Vec::new();
    for n in 0..REQUESTS {
        let mut app = Client::public(1);
        app.id = format!("https://a{n}.example.com/");
        app.id.push_str(&"c".repeat(2048 - app.id.len()));
        server.world.fail(
            &app.id,
            Trouble::Unreachable("connecting: failed to lookup address information".into()),
        );
        let fields = form(&[
            ("client_id", app.id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", app.redirect_uri.as_str()),
            ("scope", "atproto"),
            ("code_challenge", app.challenge().as_str()),
            ("code_challenge_method", "S256"),
        ]);
        let from = n % networks;
        let headers = format!(
            "Content-Type: application/x-www-form-urlencoded\r\n\
             X-Forwarded-For: 2001:db8:{from:x}::1\r\n"
        );
        answers.push(request(&server, "POST", "/oauth/par", &headers, &fields).status);
    }
    // Refused, all of them: as an app that cannot be read, or as too many.
    assert!(answers.iter().all(|status| matches!(status, 400 | 429)));
}

/// This program again, under what runs it if that is needed: built for ARM, it
/// cannot be started by itself on another machine.
fn this_program() -> Command {
    let program = std::env::current_exe().unwrap();
    let runner = std::env::var("SOLARPDS_TEST_RUNNER").unwrap_or_default();
    let mut words = runner.split_whitespace();
    let Some(first) = words.next() else {
        return Command::new(program);
    };
    let mut command = Command::new(first);
    command.args(words).arg(program);
    command
}

/// What a server writes to its log with so many networks at it.
fn log(networks: usize) -> String {
    let output = this_program()
        .args([
            "--exact",
            "the_server_that_the_other_tests_here_start",
            "--nocapture",
        ])
        .env(STRANGERS, networks.to_string())
        .output()
        .unwrap();
    let log = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{log}");
    log
}

#[test]
fn strangers_from_many_networks_cannot_fill_the_log() {
    let log = log(REQUESTS);
    assert!(
        log.len() <= FAIR,
        "{REQUESTS} requests that nobody here asked for left {} bytes in {} lines",
        log.len(),
        log.lines().count()
    );
}

#[test]
fn a_stranger_from_one_network_is_held_to_its_thirty_turns_and_the_log_says_why_the_first_failed() {
    let log = log(1);
    assert!(log.contains("reading https://a0.example.com/"), "{log}");
    assert!(log.contains("failed to lookup"), "{log}");
    assert!(log.len() <= FAIR, "{}", log.len());
}
