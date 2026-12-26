//! What an app is told whose write there is no room for on the disk: that this is why,
//! when to come back, and what the try has cost it, in a space as in the public repo. And
//! that a large repo in a space cannot be read whole there, as the docs say, where a small
//! one can. That the store is whole after such a refusal, and how an app that has filled the disk
//! is signed out, is tried with the program itself, in the command line's `full_disk.rs`.
//!
//! The disk is a small one in memory that only this test sees. Only root can have such
//! a one, so without it nothing is tried here, and that is said.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_testkit::run;
use space_support::oauth::{Client, Reply};
use space_support::{Person, World, by_members, start};
use std::io::Write;
use std::time::{Duration, Instant};

const SCOPE: &str = "atproto repo:com.example.note space:*?authority=*&collection=*&manage=update";

#[test]
fn an_app_whose_write_has_no_room_is_told_what_it_cost_and_when_to_come_back() {
    let disk = std::env::temp_dir().join(format!("solarpds-said-{}", std::process::id()));
    std::fs::create_dir_all(&disk).unwrap();
    let small = "mount -t tmpfs -o size=16m,mode=0700 tmpfs \"$1\"";
    let ran = run::mounted(small, &disk, std::env::current_exe().unwrap()).map(|mut command| {
        command
            .args(["--ignored", "--exact", "--nocapture", "on_a_full_disk"])
            .env("TMPDIR", &disk)
            .output()
    });
    std::fs::remove_dir(&disk).unwrap();
    let Some(ran) = ran else { return };
    let ran = ran.unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    let wrong = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}{wrong}");
    assert!(said.contains("1 passed"), "{said}{wrong}");
}

/// How many files are open here that have no name any more. The server is in this process,
/// and what it writes a large repo to is such a file until the reader is done with it.
fn nameless() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|file| std::fs::read_link(file.ok()?.path()).ok())
        .filter(|path| path.to_string_lossy().ends_with(" (deleted)"))
        .count()
}

/// What an answer says is left for the hour, if it says so.
fn left(reply: &Reply) -> Option<u64> {
    let left = reply.header("ratelimit-remaining")?;
    Some(left.parse().unwrap())
}

#[test]
#[ignore = "run by the test above, on a small disk"]
fn on_a_full_disk() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let server = start(&world, "one.test", &[&ann]);
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, SCOPE);
    let space = ann.space("den");
    server.keep_space(&ann, &space, &by_members(false, false), &[]);
    let public = |text: &str| {
        let body = json!({
            "repo": ann.did, "collection": "com.example.note", "record": {"text": text},
        });
        session.post("com.atproto.repo.createRecord", &body)
    };
    let in_space = |text: &str| {
        let body = json!({
            "repo": ann.did, "space": space, "collection": "com.example.note",
            "record": {"text": text},
        });
        session.post("com.atproto.space.createRecord", &body)
    };
    for reply in [public("hello"), in_space("hello")] {
        assert_eq!((reply.status, left(&reply)), (200, Some(4_997)));
    }

    let wide = ann.space("wide");
    server.keep_space(&ann, &wide, &by_members(false, false), &[]);
    let long = "x".repeat(300_000);
    for n in 0..4 {
        let path = format!("com.example.note/n{n}");
        let record = json!({"$type": "com.example.note", "text": long});
        server.write(&ann, &wide, &path, &record);
    }
    let whole = |space: &str| {
        let space = space.replace(':', "%3A").replace('/', "%2F");
        let path = format!(
            "/xrpc/com.atproto.space.getRepo?space={space}&repo={}",
            ann.did
        );
        session.call("GET", &path, "", "")
    };
    let before = nameless();
    assert_eq!(whole(&wide).status, 200);
    // The file goes a moment after its last byte has come. If the disk were filled before
    // that, there would be room again afterwards.
    let late = Instant::now() + Duration::from_secs(20);
    while nameless() > before {
        assert!(Instant::now() < late, "the file of a repo is still there");
        std::thread::sleep(Duration::from_millis(5));
    }

    // Somebody has a film there, of the size that is left.
    let film = std::env::temp_dir().join("film");
    let mut film = std::fs::File::create(film).unwrap();
    for size in [1 << 20, 4096, 1] {
        while film.write_all(&vec![1; size]).is_ok() {}
    }
    for reply in [public(&long), in_space(&long)] {
        assert_eq!(reply.error(), (503, "NotEnoughResources".into()));
        assert_eq!(left(&reply), Some(4_994), "{:?}", reply.headers);
        assert_eq!(reply.header("retry-after"), Some("60"));
    }
    let refused = whole(&wide);
    assert_eq!(refused.error(), (503, "NotEnoughResources".into()));
    assert_eq!(refused.header("retry-after"), Some("60"));
    assert_eq!(whole(&space).status, 200);
}
