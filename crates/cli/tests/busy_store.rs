//! A store that another program is writing to, as while a repo is taken in at the command line:
//! the server waits for that with whoever wants to write, for a while, and whoever only reads
//! is answered meanwhile, also if it is the server itself that wants to write. `wind-down`
//! waits as well, and says for what.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod upkeep;

use rusqlite::Connection;
use solarpds_store::PowerState;
use std::time::{Duration, Instant};
use upkeep::{Scene, app_password, says, until};

/// Another program that is writing to the store: this one.
fn writer(scene: &Scene) -> Connection {
    let conn = Connection::open(scene.dir.file("s.db")).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn
}

#[test]
fn whoever_writes_waits_for_three_seconds_and_whoever_reads_does_not() {
    let scene = Scene::new("busy-short");
    let did = scene.account("ann.example.org");
    let password = app_password(&scene.store(), &did);
    let server = scene.serve();
    let (access, _) = server.sign_in(&did, &password);
    let other = writer(&scene);
    let began = Instant::now();
    std::thread::scope(|scope| {
        let posts = scope.spawn(|| {
            let (status, _, said) = server.post(&did, &access);
            assert_eq!(status, 200, "{said}");
            began.elapsed()
        });
        // All the while the server reads for others.
        while began.elapsed() < Duration::from_secs(3) {
            let asked = Instant::now();
            let path = format!("/xrpc/com.atproto.repo.describeRepo?repo={did}");
            assert_eq!(server.get(&path).0, 200);
            assert!(asked.elapsed() < Duration::from_secs(1));
            std::thread::sleep(Duration::from_millis(100));
        }
        other.execute_batch("ROLLBACK").unwrap();
        let took = posts.join().unwrap();
        assert!(took >= Duration::from_secs(3) && took < Duration::from_secs(5));
    });
}

#[test]
fn whoever_writes_is_told_when_to_come_back_after_five_seconds() {
    let scene = Scene::new("busy-long");
    let did = scene.account("ann.example.org");
    let password = app_password(&scene.store(), &did);
    let server = scene.serve();
    let (access, _) = server.sign_in(&did, &password);
    let other = writer(&scene);
    let began = Instant::now();
    let refused = |answer: (u16, String, serde_json::Value), name: &str| {
        let (status, head, said) = answer;
        assert_eq!(
            (status, said["error"].as_str()),
            (503, Some(name)),
            "{said}"
        );
        says(&head, "retry-after: ");
        let took = began.elapsed();
        // A little more on a machine that has much to do.
        assert!(took >= Duration::from_secs(5) && took < Duration::from_secs(9));
    };
    let sign_in = serde_json::json!({"identifier": did, "password": password}).to_string();
    std::thread::scope(|scope| {
        scope.spawn(|| refused(server.post(&did, &access), "ServiceUnavailable"));
        scope.spawn(|| {
            let path = "/xrpc/com.atproto.server.createSession";
            refused(server.ask("POST", path, "", &sign_in), "ServiceUnavailable");
        });
        scope.spawn(|| {
            let answer = server.ask("POST", "/oauth/par", "", "{}");
            refused(answer, "temporarily_unavailable");
        });
        while began.elapsed() < Duration::from_secs(10) {
            let asked = Instant::now();
            assert_eq!(server.get("/xrpc/com.atproto.sync.listRepos").0, 200);
            assert!(asked.elapsed() < Duration::from_secs(1));
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(server.post(&did, &access).0, 200);
}

/// A server looks at the identities as it starts, beside whoever asks it something, and tries
/// that again after a minute.
#[test]
fn a_look_that_cannot_be_written_down_has_nobody_wait_and_is_put_off() {
    let scene = Scene::new("busy-look");
    let did = scene.account("ann.example.org");
    assert_eq!(scene.store().known(&did).unwrap().looked, None);
    scene.asked();
    // Long enough for the other program to begin before the answer is there.
    scene.slow(Duration::from_secs(1));
    let server = scene.serve();
    until("the look has asked", || !scene.asked().is_empty());
    let other = writer(&scene);
    let began = Instant::now();
    // Longer than a request waits and than SQLite does by itself, one after the other and twice.
    while began.elapsed() < Duration::from_secs(13) {
        let asked = Instant::now();
        assert_eq!(server.get("/xrpc/com.atproto.sync.listRepos").0, 200);
        assert!(asked.elapsed() < Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(200));
    }
    other.execute_batch("ROLLBACK").unwrap();
    server.says("the identities of 1 of 1 accounts could not be looked at");
    server.says("That is done again beside a request");
    assert_eq!(scene.store().known(&did).unwrap().looked, None);
}

#[test]
fn winding_down_waits_for_the_other_program_and_says_so() {
    let scene = Scene::new("busy-wind-down");
    scene.account("ann.example.org");
    let other = writer(&scene);
    let began = Instant::now();
    let said = std::thread::scope(|scope| {
        let winds = scope.spawn(|| scene.bare(&["wind-down", "s.db"]).done());
        // Longer than SQLite waits by itself.
        std::thread::sleep(Duration::from_secs(8));
        other.execute_batch("ROLLBACK").unwrap();
        winds.join().unwrap()
    });
    assert!(began.elapsed() >= Duration::from_secs(8));
    says(&said, "something else is being written to the store");
    says(&said, "writes are closed");
    assert_eq!(scene.store().power().unwrap().state, PowerState::Asleep);
}
