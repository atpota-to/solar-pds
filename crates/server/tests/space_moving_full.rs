//! An archive that comes to a server whose disk has no room for it: it is
//! refused and said to be, nothing of it is kept, and everyone is answered as
//! before.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use solarpds_testkit::run;
use space_support::mover::{
    ALL, REPO, archive, assert_taken, beside, bring, earlier, give, named, notes, records,
};
use space_support::oauth::{Client, TempDir};
use space_support::{Person, World, start};
use std::io::Write;
use std::process::Command;

/// Runs the test below in a process of its own that can make no file larger
/// than a few MiB, which to whoever writes one is what a full disk is.
#[test]
#[cfg(unix)]
fn a_server_with_no_room_refuses_an_archive_and_goes_on() {
    let run = Command::new("sh")
        .arg("-c")
        // Without the first, a file that would be too large ends the process.
        .arg("trap '' XFSZ; ulimit -f 8192; exec \"$0\" \"$@\" --ignored --exact --nocapture with_no_room")
        .args(run::words(std::env::current_exe().unwrap()))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    let wrong = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}{wrong}");
    assert!(said.contains("1 passed"), "{said}{wrong}");
}

#[test]
#[ignore = "run by the test above, with a limit on the size of files, or by hand with TMPDIR on a \
            small disk"]
fn with_no_room() {
    // How much room there is: a few MiB here, and as much as there is on a
    // small disk.
    let room = {
        let dir = TempDir::new("no-room");
        let mut file = std::fs::File::create(dir.file("all")).unwrap();
        let piece = vec![0u8; 64 * 1024];
        let mut room = 0;
        while file.write_all(&piece).is_ok() {
            room += piece.len();
            assert!(room < 64 * 1024 * 1024, "there is no end to it");
        }
        room
    };
    assert!(room > 1024 * 1024, "{room}");

    let world = World::new();
    let ann = Person::new("ann", "pds.test");
    let server = start(&world, "pds.test", &[&ann]);
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let space =
        |name: &str| format!("at:space/did:plc:ffffffffffffffffffffffff/com.example.room/{name}");
    let of = |name: &str, size: usize| {
        archive(&ann.did, &space(name), earlier(), &notes(size / 1_000, 960))
    };
    let small = of("small", 5_000);
    assert_taken(&bring(&session, REPO, &small), "a small one");

    // There is no room for all of it as it comes.
    let refused = bring(&session, REPO, &of("small", room + room / 8));
    assert_eq!(named(&refused), (503, "NotEnoughResources".into()));
    assert!(
        refused.text().contains("no room left"),
        "{}",
        refused.text()
    );
    assert_eq!(beside(&server), ["s.db"]);
    assert_eq!(records(&server, &ann, &space("small")), Some(notes(5, 960)));
    // What came of it is gone, and there is as much room as before.
    assert_taken(&bring(&session, REPO, &small), "a small one again");

    // There is as it comes, and sooner or later none where it is to be kept.
    let refused = (0..4).find_map(|n| {
        let name = format!("large{n}");
        let answer = bring(&session, REPO, &of(&name, room / 8 * 7));
        (answer.status != 200).then_some((name, answer))
    });
    let (name, refused) = refused.expect("there is no end to the room");
    println!("{name} of {room}: {}", refused.text());
    // SQLite calls a limit on the size of files a fault of the disk, and only a disk
    // without room a full one.
    let refused = named(&refused);
    let is_said = refused == (503, "NotEnoughResources".into());
    assert!(is_said || refused == (500, "InternalServerError".into()));
    assert_eq!(beside(&server), ["s.db"]);
    assert_eq!(records(&server, &ann, &space(&name)), None);
    // Everything that was there is, and is given.
    assert_eq!(records(&server, &ann, &space("small")), Some(notes(5, 960)));
    assert_eq!(give(&session, &ann.space("none")).status, 400);
}
