//! A server with nothing to do for now, and with one of everything that it
//! still means to do some time: is it ever woken?

use super::hosts::MINUTE_MS;
use super::round::tests::{HOUR_MS, READER, after, is_running, note, owed, settle, two};
use crate::oauth_support::now;
use crate::space_support::{Ill, Person, by_members};
use std::time::Duration;

/// How often the threads of the notifier's in this process have been woken so
/// far, all together, and how many there are.
fn wakes() -> (u64, usize) {
    let (mut count, mut threads) = (0, 0);
    for task in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let read = |name: &str| std::fs::read_to_string(task.path().join(name)).unwrap_or_default();
        if !matches!(read("comm").trim(), "notifier" | "notice") {
            continue;
        }
        threads += 1;
        count += read("status")
            .lines()
            .filter(|line| line.contains("ctxt_switches"))
            .filter_map(|line| line.split_whitespace().last()?.parse::<u64>().ok())
            .sum::<u64>();
    }
    (count, threads)
}

/// Ben's server owes one host something that it has given up on, and another
/// something that it tries once an hour. It keeps a space itself, where a
/// writer elsewhere could not be asked, and where a listener does not answer.
/// To be run by itself: threads of other tests would be counted as well.
#[test]
#[ignore = "counts the threads of the whole process, so it is run alone"]
fn with_one_of_everything_still_to_do_nothing_wakes_the_server_for_a_minute() {
    let two = two();
    for host in ["home.test", "third.test", "reader.test"] {
        two.world.make(host, Ill::Down);
    }
    two.ben_writes("given up on");
    settle(&two.away);
    for _ in 0..12 {
        after(&two.away, 2 * HOUR_MS);
    }
    two.away.set_clock(now() + 8 * 24 * 3600);
    after(&two.away, 2 * HOUR_MS);
    assert_eq!(owed(&two.away), [] as [u32; 0]);
    let third = Person::new("third", "third.test");
    third.publish(&two.world);
    let path = "com.example.note/one";
    let word = note("tried again");
    let theirs = third.space("a");
    two.away.server.write(&two.ben, &theirs, path, &word);
    for _ in 0..12 {
        after(&two.away, 2 * HOUR_MS);
    }
    assert_eq!(owed(&two.away).len(), 1);
    // Ann's server has the listener and the writer.
    two.listen("secret");
    two.home.server.keep_space(
        &two.ann,
        &two.ann.space("list"),
        &by_members(true, true),
        &[],
    );
    two.world.make("away.test", Ill::Down);
    two.world.make("home.test", Ill::Down);
    for n in 0..4 {
        two.hears_of(&two.ben.did, n);
        settle(&two.home);
        two.home.memory.skip_ms(10 * MINUTE_MS);
    }
    assert!(two.world.count_asked(READER) >= 2);
    let store = two.home.server.store();
    let at = now() * 1_000_000;
    for state in [
        solarpds_store::PowerState::Asleep,
        solarpds_store::PowerState::Awake,
    ] {
        store.set_power(state, None, at).unwrap();
        settle(&two.home);
    }
    for _ in 0..8 {
        after(&two.home, HOUR_MS);
    }
    let next = |here: &crate::space::caller::tests::Here| {
        let next_ms = here.notifier().state().desk.next_ms();
        next_ms.map(|next_ms| next_ms.saturating_sub(here.memory.now_ms()))
    };
    let (home, away) = (next(&two.home), next(&two.away));
    eprintln!("the next look is in so many ms: {home:?} and {away:?}");
    assert!(is_running(&two.home) && is_running(&two.away));
    assert!(home.into_iter().chain(away).all(|ms| ms > 70_000));
    let looks = || {
        let looked =
            |here: &crate::space::caller::tests::Here| here.notifier().state().desk.looked();
        looked(&two.home) + looked(&two.away)
    };
    std::thread::sleep(Duration::from_secs(1));
    let before = (wakes(), looks());
    std::thread::sleep(Duration::from_secs(60));
    let later = (wakes(), looks());
    eprintln!("woken, threads and looks: {before:?} and a minute later {later:?}");
    assert_eq!(before, later);
}
