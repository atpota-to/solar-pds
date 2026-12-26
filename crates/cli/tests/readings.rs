//! `solarpds power` with a reading of the battery and the panel: typed, and from standard
//! input, as something hands them over that may do nothing else. A server that runs
//! beside it is not woken.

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
use solarpds_store::readings::Reading;
use solarpds_store::{PowerState, Store};
use solarpds_testkit::run;
use std::io::Write;
use std::process::{Command, Output, Stdio};

const DID: &str = "did:plc:wwwwwwwwwwwwwwwwwwwwwwww";
const LINE: &[u8] = b"--battery 72 --sun 7.7 --draw 4.1 --for 300 --zone +0100\n";

fn program(dir: &TempDir) -> Command {
    let mut command = run::command(env!("CARGO_BIN_EXE_solarpds"));
    command.current_dir(&dir.0);
    command
}

fn solarpds(dir: &TempDir, args: &[&str]) -> Output {
    program(dir).args(args).output().unwrap()
}

/// Hands `line` over as a socket does, and gives back whether it was taken, and what was
/// said.
fn hand_over(dir: &TempDir, line: &[u8]) -> (bool, String) {
    let mut child = program(dir)
        .args(["power", "s.db", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It need not read all of it.
    let _ = child.stdin.take().unwrap().write_all(line);
    let ran = child.wait_with_output().unwrap();
    assert_eq!(ran.stdout, b"", "{ran:?}");
    assert!([Some(0), Some(1)].contains(&ran.status.code()), "{ran:?}");
    (ran.status.success(), String::from_utf8(ran.stderr).unwrap())
}

fn now_micros() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    u64::try_from(now.as_micros()).unwrap()
}

/// A new store with one account.
fn new(name: &str) -> TempDir {
    let dir = TempDir::new(&format!("cli-readings-{name}"));
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5a; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    dir
}

fn store(dir: &TempDir) -> Store {
    Store::open_existing(&dir.file("s.db")).unwrap()
}

/// The newest reading that is kept.
fn last(dir: &TempDir) -> Option<Reading> {
    store(dir).last_reading().unwrap().map(|last| last.reading)
}

/// Has the newest reading be one of so many seconds ago.
fn age(dir: &TempDir, secs: u64) {
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    let read = i64::try_from(now_micros() - secs * 1_000_000).unwrap();
    let set = "UPDATE power SET read = ?1";
    assert_eq!(conn.execute(set, [read]).unwrap(), 1);
}

/// What [`LINE`] says.
fn as_said() -> Reading {
    Reading {
        battery: Some(72),
        sun: Some(7_700),
        draw: Some(4_100),
        zone: Some(3_600),
        ..Reading::default()
    }
}

#[test]
fn a_line_is_taken_and_nothing_is_said() {
    let dir = new("line");
    assert_eq!(hand_over(&dir, LINE), (true, String::new()));
    assert_eq!(last(&dir), Some(as_said()));
    // By the seconds that it says, since there was none before.
    let hours = store(&dir).power_sums(false, i64::MIN, i64::MAX).unwrap();
    let secs: u32 = hours.iter().map(|hour| hour.draw.secs).sum();
    assert_eq!(secs, 300);

    // One after another, without a newline, and as long as one may be.
    for (n, line) in [
        b"--battery 71".to_vec(),
        format!("\n--battery\t70{}", " ".repeat(486)).into_bytes(),
    ]
    .iter()
    .enumerate()
    {
        age(&dir, 60);
        assert_eq!(hand_over(&dir, line), (true, String::new()));
        let battery = last(&dir).unwrap().battery;
        assert_eq!(battery, Some(71 - u8::try_from(n).unwrap()));
    }
}

#[test]
fn whoever_hands_one_over_can_do_nothing_else() {
    let dir = new("else");
    let before = std::fs::read(dir.file("s.db")).unwrap();
    let long = format!("--battery 70{}", " ".repeat(489));
    assert_eq!(long.len(), 501);
    for (line, says) in [
        (long.as_bytes(), "a reading has 500 bytes at most"),
        (b"thrifty", "\"thrifty\" is no figure of a reading"),
        (b"awake --battery 50", "\"awake\" is no figure of a reading"),
        (b"--battery 50 awake", "\"awake\" is no figure of a reading"),
        (b"/etc/passwd", "\"/etc/passwd\" is no figure of a reading"),
        (b"- --battery 50", "\"-\" is no figure of a reading"),
        (b"--battery \"50\"", "is not a percentage from 0 to 100"),
        (b"--battery=50", "\"--battery=50\" is no figure"),
        (b"--battery 101", "\"101\" is not a percentage"),
        (b"--sun", "--sun needs a number of watts"),
        (b"--sun 5 --draw -1", "\"-1\" is not a number of watts"),
        (b"\x1b[2J", "\"\\u{1b}[2J\" is no figure"),
        (b"--battery \xff", "a reading is plain text"),
        (b"", "there is no figure in what was read"),
        (b" \n\n", "there is no figure in what was read"),
        (b"--capacity 288", "there is no figure in what was read"),
    ] {
        let (is_taken, said) = hand_over(&dir, line);
        let line = String::from_utf8_lossy(line);
        assert!(!is_taken, "{line:?}");
        assert!(said.starts_with("solarpds: "), "{line:?}: {said}");
        assert!(said.contains(says), "{line:?}: {said}");
        assert_eq!(said.lines().count(), 1, "{line:?}: {said}");
    }
    // Everything is looked at before anything is kept.
    assert!(std::fs::read(dir.file("s.db")).unwrap() == before);
    assert_eq!(last(&dir), None);
}

#[test]
fn a_second_one_within_a_minute_is_not_kept_unless_it_is_typed() {
    let dir = new("minute");
    assert!(hand_over(&dir, LINE).0);
    let before = std::fs::read(dir.file("s.db")).unwrap();
    let refused = (
        false,
        "solarpds: a reading was kept less than a minute ago: this one is not\n".to_owned(),
    );
    assert_eq!(hand_over(&dir, b"--battery 3"), refused);
    // Nothing was written, in the store or beside it.
    assert!(std::fs::read(dir.file("s.db")).unwrap() == before);
    assert!(!dir.file("s.db-wal").exists());
    let ran = solarpds(&dir, &["power", "s.db", "--battery", "3"]);
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(last(&dir).unwrap().battery, Some(3));
    // That one counts as well, and once a minute has passed the next is kept.
    assert_eq!(hand_over(&dir, LINE), refused);
    age(&dir, 60);
    assert!(hand_over(&dir, LINE).0);
}

#[test]
fn readings_go_on_while_the_box_winds_down_and_sleeps() {
    let dir = new("asleep");
    for state in [
        PowerState::WindingDown,
        PowerState::Asleep,
        PowerState::Waking,
    ] {
        let at = now_micros();
        store(&dir).set_power(state, Some(600), at).unwrap();
        assert_eq!(hand_over(&dir, LINE), (true, String::new()));
        assert_eq!(last(&dir), Some(as_said()));
        let typed = solarpds(&dir, &["power", "s.db", "--battery", "14"]);
        assert!(typed.status.success(), "{typed:?}");
        let power = store(&dir).power().unwrap();
        assert_eq!(last(&dir).unwrap().battery, Some(14));
        assert_eq!(
            (power.state, power.retry_after, power.since_micros),
            (state, Some(600), at)
        );
        // The figures of a state that is refused are kept: they are so all the same.
        let refused = solarpds(&dir, &["power", "s.db", "awake", "--battery", "15"]);
        assert_eq!(refused.status.code(), Some(1));
        assert_eq!(last(&dir).unwrap().battery, Some(15));
        // And none of a state that there is not.
        let refused = solarpds(&dir, &["power", "s.db", "aweke", "--battery", "16"]);
        assert_eq!(refused.status.code(), Some(1));
        assert_eq!(last(&dir).unwrap().battery, Some(15));
        age(&dir, 60);
    }
}

#[test]
fn the_newest_reading_is_shown_and_how_long_ago_it_was() {
    let dir = new("shown");
    let show = || {
        let ran = solarpds(&dir, &["power", "s.db"]);
        assert!(ran.status.success(), "{ran:?}");
        String::from_utf8(ran.stdout).unwrap()
    };
    assert_eq!(show(), "awake: writes open\n");
    let typed = [
        "power",
        "s.db",
        "--battery",
        "65",
        "--sun",
        "27",
        "--draw",
        "4.95",
    ];
    // Whoever types figures sees at once what was kept of them.
    let ran = solarpds(&dir, &typed);
    let said = String::from_utf8(ran.stdout).unwrap();
    let kept = "awake: writes open\nbattery 65%, sun 27 W, draw 5 W, read just now (20";
    assert!(said.starts_with(kept), "{said}");
    for (secs, ago) in [
        (0, "just now"),
        (130, "2 min ago"),
        (7_190, "119 min ago"),
        (7_210, "2 h ago"),
        (172_810, "2 d ago"),
    ] {
        age(&dir, secs);
        let said = show();
        let (first, second) = said.trim_end().split_once('\n').unwrap();
        assert_eq!(first, "awake: writes open");
        let start = format!("battery 65%, sun 27 W, draw 5 W, read {ago} (20");
        assert!(second.starts_with(&start), "{second}");
        assert!(second.ends_with("Z)"), "{second}");
    }
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    conn.execute("UPDATE power SET read = read + 3600000000000", [])
        .unwrap();
    assert!(show().contains("W, read later than now, by the clock ("));
    // What is not known is not said, and what stays is no reading.
    for args in [["--draw", "7.7"], ["--capacity", "288"]] {
        let ran = solarpds(&dir, &["power", "s.db", args[0], args[1]]);
        assert!(ran.status.success(), "{ran:?}");
    }
    let second = "\ndraw 7.7 W, read just now (";
    assert!(show().contains(second), "{}", show());
    assert_eq!(last(&dir).unwrap().capacity, Some(288_000));
}

/// What it wrote, piece by piece as each was sent, to standard output or, with `fails`, to
/// standard error.
#[cfg(unix)]
fn pieces(dir: &TempDir, args: &[&str], fails: bool) -> Vec<String> {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;
    let (ours, theirs) = UnixDatagram::pair().unwrap();
    let mut program = program(dir);
    program.args(args);
    if fails {
        program.stderr(OwnedFd::from(theirs));
    } else {
        program.stdout(OwnedFd::from(theirs));
    }
    assert_eq!(program.status().unwrap().success(), !fails);
    ours.set_nonblocking(true).unwrap();
    let mut pieces = Vec::new();
    let mut piece = [0; 1_024];
    while let Ok(n) = ours.recv(&mut piece) {
        pieces.push(String::from_utf8(piece[..n].to_vec()).unwrap());
    }
    pieces
}

/// Whoever reads it may stop at the first line, as `head -1` does, or at the first piece: a
/// second would find nobody, and end the program with a panic.
#[test]
#[cfg(unix)]
fn both_lines_and_what_went_wrong_are_written_in_one_piece() {
    let dir = new("pieces");
    assert!(hand_over(&dir, LINE).0);
    let shown = pieces(&dir, &["power", "s.db"], false);
    assert_eq!(shown.len(), 1, "{shown:?}");
    let shown: Vec<&str> = shown[0].lines().collect();
    assert_eq!(shown[0], "awake: writes open");
    assert!(shown[1].starts_with("battery 72%, "), "{shown:?}");
    assert_eq!(shown.len(), 2);

    let said = pieces(&dir, &["power", "s.db", "asleep"], true);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("solarpds: asleep is set by "));
    assert!(said[0].ends_with("which do what it takes\n"), "{said:?}");
}

/// Whoever listens beside the store hears of a state, and of no reading.
#[test]
#[cfg(unix)]
fn a_server_is_told_of_a_state_and_not_of_a_reading() {
    let dir = new("told");
    let socket = std::os::unix::net::UnixDatagram::bind(store(&dir).poke_path()).unwrap();
    socket.set_nonblocking(true).unwrap();
    let is_told = || socket.recv(&mut [0; 8]).is_ok();
    assert!(hand_over(&dir, LINE).0);
    for args in [["--battery", "50"], ["--zone", "-0330"]] {
        let ran = solarpds(&dir, &["power", "s.db", args[0], args[1]]);
        assert!(ran.status.success(), "{ran:?}");
        assert!(!is_told());
    }
    let ran = solarpds(&dir, &["power", "s.db", "thrifty"]);
    assert!(ran.status.success(), "{ran:?}");
    assert!(is_told());
}

/// How often every thread of a program has gone to sleep, once all of them do.
#[cfg(target_os = "linux")]
fn at_rest(pid: u32) -> u64 {
    let look = || -> Option<u64> {
        let mut ran = 0;
        for task in std::fs::read_dir(format!("/proc/{pid}/task")).unwrap() {
            let status = std::fs::read_to_string(task.unwrap().path().join("status")).unwrap();
            let of = |name: &str| {
                let line = status.lines().find(|line| line.starts_with(name)).unwrap();
                line.split_whitespace().nth(1).unwrap().to_owned()
            };
            if of("State:") != "S" {
                return None;
            }
            ran += of("voluntary_ctxt_switches:").parse::<u64>().unwrap();
        }
        Some(ran)
    };
    let began = std::time::Instant::now();
    loop {
        let before = look();
        std::thread::sleep(std::time::Duration::from_millis(400));
        match before {
            Some(ran) if look() == before => return ran,
            _ => assert!(began.elapsed().as_secs() < 60, "it does not come to rest"),
        }
    }
}

#[test]
#[cfg(target_os = "linux")]
fn a_server_sleeps_on_beside_readings() {
    use std::io::{BufRead, BufReader};
    let dir = new("idle");
    let mut server = program(&dir)
        .args(["serve", "s.db", "--hostname", "pds.test"])
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let asleep = std::panic::catch_unwind(|| {
        assert!(line.starts_with("listening on "), "{line}");
        let before = at_rest(server.id());
        for _ in 0..12 {
            assert_eq!(hand_over(&dir, LINE), (true, String::new()));
            age(&dir, 60);
        }
        (before, at_rest(server.id()))
    });
    server.kill().unwrap();
    server.wait().unwrap();
    let (before, after) = asleep.unwrap();
    assert_eq!(before, after, "a reading wakes the server");
}
