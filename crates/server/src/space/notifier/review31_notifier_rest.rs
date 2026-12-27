//! What the notifier costs while there is nothing to do: how often its thread
//! wakes with word owed to a server that has been gone for a week, and
//! whether there is a thread at all when those who listened have let their
//! registrations lapse.

use super::round::tests::{HOME, HOUR_MS, READER, after, asked_at, owed, rests, says, settle, two};
use crate::oauth_support::now;
use crate::space_support::{Ill, until};
use std::time::Duration;

/// How often each thread of the notifier's in this process has been woken so
/// far, by its number.
fn wakes() -> Vec<(String, u64)> {
    let mut all = Vec::new();
    for task in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let read = |name: &str| std::fs::read_to_string(task.path().join(name)).unwrap_or_default();
        if !matches!(read("comm").trim(), "notifier" | "notice") {
            continue;
        }
        let count = read("status")
            .lines()
            .filter(|line| line.contains("ctxt_switches"))
            .filter_map(|line| line.split_whitespace().last()?.parse::<u64>().ok())
            .sum();
        all.push((task.file_name().to_string_lossy().into_owned(), count));
    }
    all
}

/// To be run by itself: threads of other tests would be counted as well.
#[test]
#[ignore = "counts the threads of the whole process, so it is run alone"]
fn a_server_gone_for_a_week_is_knocked_at_once_an_hour_and_nothing_wakes_between() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    for n in 0..5 {
        let space = two.ann.space(&format!("s{n}"));
        two.away.server.write(
            &two.ben,
            &space,
            "com.example.note/a",
            &super::round::tests::note("a"),
        );
    }
    two.ben_writes("a");
    settle(&two.away);
    let mut knocks = Vec::new();
    for _ in 0..7 * 24 {
        two.world.asked();
        for _ in 0..12 {
            after(&two.away, HOUR_MS / 12);
        }
        knocks.push(two.world.count_asked(HOME));
    }
    let most = knocks[2..].iter().max().unwrap();
    assert!(*most <= 2, "{knocks:?}");
    eprintln!(
        "knocks in each hour of the week: {knocks:?}, and still owed: {:?}",
        owed(&two.away)
    );
    std::thread::sleep(Duration::from_millis(200));
    let before = wakes();
    std::thread::sleep(Duration::from_secs(20));
    let later = wakes();
    eprintln!("woken before and after twenty seconds: {before:?}, {later:?}");
    assert_eq!(before, later);
}

#[test]
#[ignore = "counts the threads of the whole process, so it is run alone"]
fn when_all_who_listened_have_lapsed_there_is_no_thread() {
    let two = two();
    two.world.does(READER, |_| says(200, ""));
    for n in 0..4 {
        two.listen(&format!("t{n}"));
    }
    let db = rusqlite::Connection::open(&two.home.server.path).unwrap();
    let past = i64::try_from((now() - 5) * 1_000_000).unwrap();
    db.execute("UPDATE space_listener SET expires = ?1", [past])
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(wakes(), [], "nothing has happened since");
    two.hears_of("did:web:far.test", 1);
    until("they are not told", || owed(&two.home).is_empty());
    rests(&two.home);
    until("a thread is left", || wakes().is_empty());
    assert_eq!(asked_at(&two.world, READER).len(), 4);
}
