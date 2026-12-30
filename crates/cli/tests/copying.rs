//! Copies of the store: the one that `solarpds copy` makes while a server runs, the one that a
//! server makes by itself, and what becomes of either once it is put back.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod upkeep;

use common::TempDir;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use upkeep::{Scene, Server, app_password, says, says_not, until};

/// When the copy in a folder is from, by its own word, in microseconds since 1970.
fn made(folder: &Path) -> i64 {
    let copy = rusqlite::Connection::open(folder.join("s.db")).unwrap();
    let since = "SELECT since FROM power WHERE state = 'asleep'";
    copy.query_row(since, [], |row| row.get(0)).unwrap()
}

/// Has the copy be so many days older than it is, and the store know of it as that.
fn age(scene: &Scene, folder: &Path, days: i64) {
    let copy = rusqlite::Connection::open(folder.join("s.db")).unwrap();
    let older = "UPDATE power SET since = since - ?1";
    copy.execute(older, [days * 86_400_000_000]).unwrap();
    drop(copy);
    let store = rusqlite::Connection::open(scene.dir.file("s.db")).unwrap();
    let made = "UPDATE secret SET value = ?1 WHERE name = 'copies made'";
    let then = self::made(folder).to_be_bytes();
    assert_eq!(store.execute(made, [then.as_slice()]).unwrap(), 1);
}

/// A folder for copies on another file system than the store's, if this machine has one that
/// tests can write in.
fn elsewhere(scene: &Scene, name: &str) -> Option<TempDir> {
    let shm = Path::new("/dev/shm");
    let here = scene.dir.0.metadata().unwrap().dev();
    if shm.metadata().ok()?.dev() == here {
        return None;
    }
    let folder: PathBuf = shm.join(format!("solarpds-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder).ok()?;
    Some(TempDir(folder))
}

/// The page of the box, as its owner sees it.
fn the_box(server: &Server, did: &str, password: &str) -> String {
    let form = format!("handle={did}&password={password}");
    let mut stream = TcpStream::connect(&server.address).unwrap();
    write!(
        stream,
        "POST /box HTTP/1.1\r\nHost: here.test\r\nOrigin: https://here.test\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{form}",
        form.len()
    )
    .unwrap();
    let mut page = String::new();
    stream.read_to_string(&mut page).unwrap();
    says(&page, "HTTP/1.1 200");
    page
}

#[test]
fn a_copy_that_was_made_while_a_server_ran_can_be_put_back() {
    let scene = Scene::new("copy-put-back");
    let did = scene.account("ann.example.org");
    let password = app_password(&scene.store(), &did);
    let server = scene.serve();
    let (access, _) = server.sign_in(&did, &password);
    let (status, _, posted) = server.post(&did, &access);
    assert_eq!(status, 200);
    let stick = scene.dir.file("stick");
    std::fs::create_dir(&stick).unwrap();
    let ran = scene.bare(&["copy", "s.db", "stick"]);
    says(&ran.said, "is on the same disk as the store");
    says(&ran.done(), "/stick/s.db, which has ");
    // The server goes on writing.
    assert_eq!(server.post(&did, &access).0, 200);
    drop(server);

    for name in ["s.db", "s.db-wal", "s.db-shm"] {
        let _ = std::fs::remove_file(scene.dir.file(name));
    }
    std::fs::copy(stick.join("s.db"), scene.dir.file("s.db")).unwrap();
    let said = scene.bare(&["power", "s.db"]).done();
    says(&said, "asleep");
    says(&scene.bare(&["wake", "s.db"]).done(), "writes are open");
    let server = scene.serve();
    let (access, _) = server.sign_in(&did, &password);
    let uri = posted["uri"].as_str().unwrap();
    let rkey = uri.rsplit('/').next().unwrap();
    let query = format!("repo={did}&collection=com.example.note&rkey={rkey}");
    let found = server.get(&format!("/xrpc/com.atproto.repo.getRecord?{query}"));
    assert_eq!(found.0, 200, "{}", found.1);
    assert_eq!(server.post(&did, &access).0, 200);
}

#[test]
fn a_folder_that_is_no_good_is_named_with_why() {
    let scene = Scene::new("copy-refused");
    scene.account("ann.example.org");
    for (folder, why) in [
        ("none", "none: No such file or directory"),
        (".", "is where the store is"),
        ("s.db", "is not a folder"),
    ] {
        scene.bare(&["copy", "s.db", folder]).stopped(&[why]);
    }
    let usage = "copy <store> <folder>";
    scene.bare(&["copy", "s.db"]).stopped(&[usage]);
}

#[test]
fn a_server_makes_one_a_day_and_none_where_a_disk_is_missing() {
    let scene = Scene::new("copy-daily");
    let did = scene.account("ann.example.org");
    let store = scene.store();
    let account = store.account(&did).unwrap().unwrap();
    let password = store
        .set_account_password(&account, true, upkeep::now())
        .unwrap();
    scene.bare(&["owner", "s.db", &did]).done();
    let stick = scene.dir.file("stick");
    let serve = || {
        let server = Server::of(&scene, &["--plc", &scene.plc.url, "--copy-to", "stick"]);
        server.get("/xrpc/_health");
        server
    };

    // It is not there, and then it is a folder that nothing is mounted on.
    let server = serve();
    server.says("no copy of the store was made: ");
    let page = the_box(&server, &did, &password);
    says(&page, "None yet in ");
    says(&page, "No new copy could be made.");
    drop(server);
    std::fs::create_dir(&stick).unwrap();
    let server = serve();
    server.says("is on this machine's own disk. If another disk is to be there");
    drop(server);
    assert_eq!(std::fs::read_dir(&stick).unwrap().count(), 0);

    // Somebody means it. One that is young stays, and one that is old is made anew.
    scene.bare(&["copy", "s.db", "stick"]).done();
    let first = made(&stick);
    let server = serve();
    until("the copy was looked at", || {
        the_box(&server, &did, &password).contains("<b>Copy</b><span>Made ")
    });
    assert_eq!(made(&stick), first);
    says_not(&server.log(), "copy");
    drop(server);
    age(&scene, &stick, 2);
    let server = serve();
    until("a new one was made", || made(&stick) > first);
    server.says("is on the same disk as the store, and is lost along with it");
    let page = the_box(&server, &did, &password);
    says(&page, "Of the copy: ");
    says(&page, "/stick</span>");
}

#[test]
fn a_server_makes_the_first_by_itself_on_another_disk() {
    let scene = Scene::new("copy-first");
    scene.account("ann.example.org");
    let Some(stick) = elsewhere(&scene, "copy-first") else {
        eprintln!("skipped: this machine has no other file system to write in");
        return;
    };
    let folder = stick.0.to_str().unwrap();
    let server = Server::of(&scene, &["--plc", &scene.plc.url, "--copy-to", folder]);
    // Nobody asked for anything yet, and a server at rest does nothing.
    std::thread::sleep(Duration::from_millis(300));
    assert!(!stick.file("s.db").exists());
    server.get("/xrpc/_health");
    until("the copy was made", || stick.file("s.db").exists());
    assert!(made(&stick.0) > 0);
    says_not(&server.log(), "copy");
}

/// Whoever closes the box down waits for no copy.
#[test]
fn a_copy_that_is_being_made_ends_when_the_box_goes_to_sleep() {
    let scene = Scene::new("copy-ended");
    let did = scene.account("ann.example.org");
    let stick = scene.dir.file("stick");
    std::fs::create_dir(&stick).unwrap();
    scene.bare(&["copy", "s.db", "stick"]).done();
    age(&scene, &stick, 2);
    let before = made(&stick);
    // A video of 3 GB, all of it noughts and none of it on the disk, takes some seconds.
    let video = solarpds_drisl::Cid::of_raw(b"not what the file has").to_string();
    let folder = scene.dir.file(&format!("s.db.blobs/{did}"));
    std::fs::create_dir_all(&folder).unwrap();
    let file = std::fs::File::create(folder.join(&video)).unwrap();
    file.set_len(3 << 30).unwrap();
    let cid = solarpds_drisl::Cid::parse(&video).unwrap();
    let db = rusqlite::Connection::open(scene.dir.file("s.db")).unwrap();
    // Young enough to be waiting for a post that shows it.
    let added = i64::try_from(upkeep::now()).unwrap();
    db.execute(
        "INSERT INTO blob (account, cid, mime, size, added)
         SELECT id, ?1, 'video/mp4', ?2, ?3 FROM account",
        (cid.as_bytes().as_slice(), 3_i64 << 30, added),
    )
    .unwrap();
    drop(db);

    let server = Server::of(&scene, &["--plc", &scene.plc.url, "--copy-to", "stick"]);
    server.get("/xrpc/_health");
    let partial = stick.join("s.db.partial");
    let coming = || {
        let folders = std::fs::read_dir(stick.join("s.db.blobs"));
        folders
            .is_ok_and(|mut all| all.any(|one| one.unwrap().path().join(".incoming-copy").exists()))
    };
    until("it is at the video", || {
        assert_eq!(server.log(), "");
        partial.exists() && coming()
    });
    let began = Instant::now();
    says(
        &scene.bare(&["wind-down", "s.db"]).done(),
        "the power can go",
    );
    until("it has ended", || !partial.exists());
    assert!(began.elapsed() < Duration::from_secs(3));
    assert_eq!(made(&stick), before);
    // It was meant to end, and there is nothing to be said of it.
    says_not(&server.log(), "copy");
}
