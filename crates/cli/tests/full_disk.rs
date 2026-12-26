//! A disk that is full, with the real program: whoever filled it can be signed out all
//! the same, by the room that the server has kept for that, an app is told what is
//! wrong, and the store is whole whatever was cut short.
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

use solarpds_store::Store;
use solarpds_testkit::run;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const PROGRAM: &str = env!("CARGO_BIN_EXE_solarpds");
const DID: &str = "did:web:a.example.com";
/// What the inner tests are told the disk by.
const DISK: &str = "SOLARPDS_TEST_SMALL_DISK";
const SPARE: u64 = 16 << 20;

/// Runs one of the tests below in a process of its own, for which there is a disk of 64
/// MiB.
fn on_a_small_disk(test: &str) {
    let disk = std::env::temp_dir().join(format!("solarpds-small-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&disk).unwrap();
    let small = "mount -t tmpfs -o size=64m,mode=0700 tmpfs \"$1\"";
    let ran = run::mounted(small, &disk, std::env::current_exe().unwrap()).map(|mut command| {
        command
            .args(["--ignored", "--exact", "--nocapture", test])
            .env(DISK, &disk)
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

#[test]
fn an_app_that_fills_the_disk_is_signed_out() {
    on_a_small_disk("signed_out");
}

#[test]
fn and_so_is_a_second_one_that_fills_what_was_given_up_for_the_first() {
    on_a_small_disk("two_apps");
}

#[test]
fn a_store_that_nobody_has_open_is_opened_on_a_full_disk_to_end_something() {
    on_a_small_disk("opened_to_end");
}

#[test]
fn what_a_move_holds_back_is_let_go_of_on_a_full_disk() {
    on_a_small_disk("let_go_of");
}

#[test]
fn somebody_elses_file_is_not_given_up() {
    on_a_small_disk("somebody_elses");
}

#[test]
fn a_reading_is_not_worth_the_room_that_is_kept() {
    on_a_small_disk("a_reading");
}

/// The small disk, with a store on it.
struct Disk {
    folder: PathBuf,
}

impl Disk {
    fn new() -> Disk {
        let folder = PathBuf::from(std::env::var_os(DISK).unwrap());
        let disk = Disk { folder };
        disk.done(&["create-account", disk.store(), DID]);
        disk
    }

    fn store(&self) -> &'static str {
        let path = self.folder.join("s.db").to_str().unwrap().to_owned();
        Box::leak(path.into_boxed_str())
    }

    fn spare(&self) -> PathBuf {
        self.folder.join("s.db.spare")
    }

    fn run(&self, args: &[&str]) -> Output {
        run::command(PROGRAM).args(args).output().unwrap()
    }

    fn done(&self, args: &[&str]) -> String {
        let ran = self.run(args);
        assert!(ran.status.success(), "{args:?}: {ran:?}");
        String::from_utf8(ran.stdout).unwrap()
    }

    fn app_password(&self, name: &str) -> String {
        let said = self.done(&["app-password", self.store(), DID, "create", name]);
        let is_one = |word: &&str| word.len() == 19 && word.matches('-').count() == 3;
        said.split_whitespace().find(is_one).unwrap().to_owned()
    }

    /// Somebody has a file of so many MiB there.
    fn film(&self, mib: usize) {
        std::fs::write(self.folder.join("films"), vec![1; mib << 20]).unwrap();
    }

    /// Fills the disk to its last byte, with that file.
    fn fill(&self) {
        let mut file = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.folder.join("films"))
            .unwrap();
        for size in [1 << 20, 4096, 1] {
            while file.write_all(&vec![1; size]).is_ok() {}
        }
    }

    fn make_room(&self) {
        std::fs::remove_file(self.folder.join("films")).unwrap();
    }

    fn serve(&self) -> Server {
        let mut child = run::command(PROGRAM)
            .args(["serve", self.store(), "--hostname", "pds.example.com"])
            .args(["--listen", "127.0.0.1:0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut listening = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut listening)
            .unwrap();
        let address = listening.trim().rsplit(' ').next().unwrap().to_owned();
        Server { child, address }
    }
}

struct Server {
    child: Child,
    address: String,
}

impl Server {
    /// The status and the body.
    fn post(&self, method: &str, token: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        write!(
            stream,
            "POST /xrpc/com.atproto.{method} HTTP/1.1\r\nHost: pds.example.com\r\n\
             Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{token}\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        (head[9..12].parse().unwrap(), body.to_owned())
    }

    fn sign_in(&self, password: &str) -> String {
        let who = format!(r#"{{"identifier":"{DID}","password":"{password}"}}"#);
        let (status, body) = self.post("server.createSession", "", &who);
        assert_eq!(status, 200, "{body}");
        let token = body.split_once(r#""accessJwt":""#).unwrap().1;
        let token = token.split_once('"').unwrap().0;
        format!("Authorization: Bearer {token}\r\n")
    }

    fn write(&self, token: &str, bytes: usize) -> (u16, String) {
        let text = "x".repeat(bytes);
        let body = format!(
            r#"{{"repo":"{DID}","validate":false,"collection":"com.example.a","record":{{"$type":"com.example.a","t":"{text}"}}}}"#
        );
        self.post("repo.createRecord", token, &body)
    }

    /// What it said on standard error.
    fn end(mut self) -> String {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        let mut log = String::new();
        let mut err = self.child.stderr.take().unwrap();
        err.read_to_string(&mut log).unwrap();
        log
    }
}

/// However the test ends, the server does with it.
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

#[test]
#[ignore = "run by a test above, on a small disk"]
fn signed_out() {
    let disk = Disk::new();
    let (phone, laptop) = (disk.app_password("phone"), disk.app_password("laptop"));
    let server = disk.serve();
    assert_eq!(size(&disk.spare()), SPARE);
    let (phone, laptop) = (server.sign_in(&phone), server.sign_in(&laptop));
    disk.film(24);
    let refused = loop {
        let answer = server.write(&phone, 900_000);
        if answer.0 != 200 {
            break answer;
        }
    };
    let full = (
        503,
        r#"{"error":"NotEnoughResources","message":"This server has no room left on its disk."}"#
            .to_owned(),
    );
    assert_eq!(refused, full);
    disk.fill();
    assert_eq!(server.write(&laptop, 10), full);
    // Nothing that an app can ask for uses what is kept.
    server.post("server.deleteSession", &phone, "");
    assert_eq!(size(&disk.spare()), SPARE);

    // The app goes on at it, three times over, while it is signed out.
    let (is_out, tried) = (AtomicBool::new(false), AtomicU64::new(0));
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                loop {
                    let (status, body) = server.write(&phone, 900_000);
                    if status == 400 && body.contains("Token") {
                        break;
                    }
                    tried.fetch_add(1, Ordering::Relaxed);
                    let is_out = is_out.load(Ordering::Relaxed);
                    assert!(!is_out, "it can still write: {status} {body}");
                }
            });
        }
        while tried.load(Ordering::Relaxed) < 20 {
            std::thread::yield_now();
        }
        let said = disk.done(&["app-password", disk.store(), DID, "revoke", "phone"]);
        assert!(said.contains("the disk is full"), "{said}");
        // Each may have one on the way.
        std::thread::sleep(std::time::Duration::from_secs(1));
        is_out.store(true, Ordering::Relaxed);
    });
    assert_eq!(size(&disk.spare()), SPARE - (2 << 20));

    // With room it goes on as before, and the next start keeps as much again.
    disk.make_room();
    assert_eq!(server.write(&laptop, 10).0, 200);
    server.end();
    let server = disk.serve();
    assert_eq!(size(&disk.spare()), SPARE);
    // Winding down needs more than a revocation: all that is in the log goes into
    // the store's own file.
    while server.write(&laptop, 900_000).0 == 200 {}
    disk.fill();
    let said = disk.done(&["wind-down", disk.store()]);
    assert!(said.contains("the store is checkpointed"), "{said}");
    assert!(said.contains("the disk is full"), "{said}");
    // The log is empty, and what was in it is in the store.
    assert_eq!(size(&disk.folder.join("s.db-wal")), 0);
    let log = server.end();
    disk.make_room();
    let said = disk.done(&["wake", disk.store()]);
    assert!(said.contains("quick check found nothing wrong"), "{said}");
    assert!(log.contains("full"), "{log}");
}

#[test]
#[ignore = "run by a test above, on a small disk"]
fn two_apps() {
    let disk = Disk::new();
    let names = ["phone", "laptop"];
    let passwords = names.map(|name| disk.app_password(name));
    let server = disk.serve();
    let tokens = passwords.map(|password| server.sign_in(&password));
    disk.film(24);
    let (is_over, tried) = (AtomicBool::new(false), AtomicU64::new(0));
    let (server, disk) = std::thread::scope(|scope| {
        for token in &tokens {
            let (server, is_over, tried) = (&server, &is_over, &tried);
            // What is too large for the room that is left leaves some for the smaller.
            scope.spawn(move || {
                while !is_over.load(Ordering::Relaxed) {
                    for bytes in [900_000, 30_000, 300] {
                        while server.write(token, bytes).0 == 200 {}
                        tried.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        let goes_on = |more| {
            let until = tried.load(Ordering::Relaxed) + more;
            while tried.load(Ordering::Relaxed) < until {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        goes_on(20);
        for name in names {
            let ran = disk.run(&["app-password", disk.store(), DID, "revoke", name]);
            is_over.store(!ran.status.success(), Ordering::Relaxed);
            assert!(ran.status.success(), "{name}: {ran:?}");
            // The other one takes what that has left.
            while server.write(&tokens[1], 30_000).0 == 200 {}
            goes_on(60);
        }
        is_over.store(true, Ordering::Relaxed);
        (&server, &disk)
    });
    for token in &tokens {
        assert_eq!(server.write(token, 10).0, 400);
    }
    // The disk is as full as it was, and there is some for what else is to be done.
    disk.fill();
    disk.done(&["sessions", disk.store(), DID, "revoke-all"]);
    disk.done(&["deactivate", disk.store(), DID]);
    let left = size(&disk.spare());
    assert!((SPARE / 2..SPARE).contains(&left), "{left}");
    disk.done(&["wind-down", disk.store()]);
}

#[test]
#[ignore = "run by a test above, on a small disk"]
fn opened_to_end() {
    let disk = Disk::new();
    let password = disk.app_password("phone");
    let server = disk.serve();
    server.sign_in(&password);
    server.end();
    // It is opened and closed once more, after which there is nothing beside it.
    disk.done(&["accounts", disk.store()]);
    assert!(!disk.folder.join("s.db-shm").exists());
    disk.fill();
    // What only looks has no use of the room, and says what is wrong.
    for look in [
        &["accounts", disk.store()][..],
        &["app-password", disk.store(), DID, "list"],
    ] {
        let ran = disk.run(look);
        assert_eq!(
            String::from_utf8(ran.stderr).unwrap(),
            "solarpds: database: database or disk is full\n"
        );
    }
    assert_eq!(size(&disk.spare()), SPARE);
    // Whoever does not know the name by heart hears that some was used.
    let ran = disk.run(&["app-password", disk.store(), DID, "revoke", "phome"]);
    assert_eq!(ran.status.code(), Some(1));
    let said = String::from_utf8(ran.stdout).unwrap();
    let left = "Of the 16 MiB in";
    assert!(
        said.contains(left) && said.contains("14 are left"),
        "{said}"
    );
    disk.done(&["password", disk.store(), DID]);
    // There is room for the next as well.
    disk.done(&["app-password", disk.store(), DID, "revoke", "phone"]);
    disk.done(&["sessions", disk.store(), DID, "revoke-all"]);
    disk.done(&["deactivate", disk.store(), DID]);

    // All of that took one part. A server that starts while there is no room for the
    // rest leaves what there is as it is, and the next one with room fills it up.
    let left = SPARE - (2 << 20);
    assert_eq!(size(&disk.spare()), left);
    let not_all = "s.db.spare has not all the room that is to be kept free";
    let server = disk.serve();
    assert_eq!(size(&disk.spare()), left);
    let log = server.end();
    assert!(log.contains(not_all), "{log}");
    disk.make_room();
    assert_eq!(disk.serve().end(), "");
    assert_eq!(size(&disk.spare()), SPARE);

    // On a disk that never had that much there is no part of it.
    std::fs::remove_file(disk.spare()).unwrap();
    disk.film(56);
    let server = disk.serve();
    server.post("server.createSession", "", "{}");
    assert!(!disk.spare().exists());
    let log = server.end();
    assert!(log.contains(not_all), "{log}");
}

#[test]
#[ignore = "run by a test above, on a small disk"]
fn let_go_of() {
    let disk = Disk::new();
    let server = disk.serve();
    let store = Store::open_existing(Path::new(disk.store())).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    store.hold_writes(DID, &[1; 16], false, now).unwrap();
    disk.fill();
    assert!(store.no_writes(DID, now).unwrap().is_some());
    let said = disk.done(&["let-out", disk.store(), DID, "--close"]);
    assert!(said.contains("14 are left"), "{said}");
    assert_eq!(store.no_writes(DID, now).unwrap(), None);
    server.end();
}

#[test]
#[ignore = "run by a test above, on a small disk"]
fn somebody_elses() {
    let disk = Disk::new();
    disk.app_password("phone");
    // A copy that somebody has called so, and then a link.
    let theirs = std::fs::read(disk.store()).unwrap();
    for is_link in [false, true] {
        let _ = std::fs::remove_file(disk.spare());
        if is_link {
            let copy = disk.folder.join("copy.db");
            std::fs::write(&copy, &theirs).unwrap();
            std::os::unix::fs::symlink(copy, disk.spare()).unwrap();
        } else {
            std::fs::write(disk.spare(), &theirs).unwrap();
        }
        let server = disk.serve();
        server.post("server.createSession", "", "{}");
        let log = server.end();
        assert!(log.contains("not a file of this program's"), "{log}");
        disk.fill();
        let ran = disk.run(&["app-password", disk.store(), DID, "revoke", "phone"]);
        assert!(!ran.status.success(), "{ran:?}");
        let said = String::from_utf8(ran.stderr).unwrap();
        assert!(said.contains("full"), "{said}");
        assert!(std::fs::read(disk.spare()).unwrap() == theirs);
        disk.make_room();
    }
    // What was left of one that was cut short is made anew.
    std::fs::remove_file(disk.spare()).unwrap();
    std::fs::write(disk.spare(), "This file is kept by sol").unwrap();
    let server = disk.serve();
    assert_eq!(size(&disk.spare()), SPARE);
    assert_eq!(server.end(), "");
}

#[test]
#[ignore = "run by a test above, on a small disk"]
fn a_reading() {
    let disk = Disk::new();
    let typed = |battery| disk.run(&["power", disk.store(), "--battery", battery]);
    let handed = |line: &str| {
        let mut child = run::command(PROGRAM)
            .args(["power", disk.store(), "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(line.as_bytes()).unwrap();
        drop(input);
        child.wait_with_output().unwrap()
    };
    let is_refused = |ran: Output| {
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert_eq!(ran.stdout, b"");
        assert_eq!(
            String::from_utf8(ran.stderr).unwrap(),
            "solarpds: database: database or disk is full\n"
        );
        assert_eq!(size(&disk.spare()), SPARE);
    };
    // With a server that has the store open, and without one.
    let server = disk.serve();
    disk.fill();
    is_refused(typed("50"));
    is_refused(handed("--battery 50"));
    server.end();
    disk.make_room();
    disk.done(&["accounts", disk.store()]);
    assert!(!disk.folder.join("s.db-shm").exists());
    disk.fill();
    is_refused(typed("50"));
    is_refused(handed("--battery 50"));
    disk.make_room();
    // None was kept, or this would come too soon.
    let ran = handed("--battery 50");
    assert!(ran.status.success(), "{ran:?}");
    let shown = disk.done(&["power", disk.store()]);
    assert!(shown.contains("\nbattery 50%, read just now ("), "{shown}");
}
