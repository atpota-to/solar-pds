//! How long a server is left alone, by times that are made up.

use super::*;

/// Where they are.
const AT: &str = "https://two.test";
/// The least and the most luck there is.
const LUCK: [u16; 2] = [0, u16::MAX];

/// How long a server is left alone after it failed so many times in a row,
/// each time as soon as it was asked again.
fn waits(times: u32, asked: Option<u64>, luck: u16) -> Vec<u64> {
    let mut hosts = Hosts::default();
    let mut now = 5_000;
    (0..times)
        .map(|_| {
            hosts.failed(AT, asked, now, luck);
            let until = hosts.until(AT, now).unwrap();
            let wait = until - now;
            assert_eq!(hosts.until(AT, until - 1), Some(until));
            assert_eq!(hosts.until(AT, until), None, "it is over");
            now = until;
            wait
        })
        .collect()
}

#[test]
fn a_server_that_is_down_is_left_alone_for_longer_each_time_up_to_an_hour() {
    let minutes = |waits: Vec<u64>| -> Vec<u64> {
        let whole = |wait: u64| {
            assert_eq!(wait % 1000, 0);
            wait / 1000
        };
        waits.into_iter().map(whole).collect()
    };
    // From half of it to all of it, by luck, so that many who failed at one
    // moment do not all come back at another.
    assert_eq!(
        minutes(waits(9, None, LUCK[1])),
        [60, 120, 240, 480, 960, 1920, 3600, 3600, 3600]
    );
    assert_eq!(
        minutes(waits(9, None, LUCK[0])),
        [30, 60, 120, 240, 480, 960, 1800, 1800, 1800]
    );
    let some = waits(1, None, u16::MAX / 3)[0];
    assert!((39_000..41_000).contains(&some), "{some}");
    // However often it fails.
    assert_eq!(growing(MINUTE_MS, u32::MAX), HOUR_MS);
    assert_eq!(growing(MINUTE_MS, 0), MINUTE_MS);
}

#[test]
fn a_server_that_says_how_long_to_wait_is_given_that_if_it_is_longer() {
    for luck in LUCK {
        assert_eq!(waits(1, Some(600), luck), [600_000]);
        // One that wants to be asked at once is not.
        assert_eq!(waits(1, Some(0), luck), waits(1, None, luck));
        assert_eq!(waits(1, Some(20), luck), waits(1, None, luck));
        // Nor can one keep what it should hear from ever being said.
        for long in [7 * 3600, u64::MAX] {
            assert_eq!(waits(2, Some(long), luck), [6 * HOUR_MS; 2]);
        }
    }
}

#[test]
fn a_server_that_has_answered_begins_anew() {
    let mut hosts = Hosts::default();
    let mut now = 0;
    for _ in 0..5 {
        hosts.failed(AT, None, now, u16::MAX);
        now = hosts.until(AT, now).unwrap();
    }
    assert_eq!(now, 31 * MINUTE_MS);
    assert!(hosts.passed(AT));
    assert_eq!(hosts.until(AT, 0), None);
    assert!(!hosts.passed(AT), "it had not failed since");
    hosts.failed(AT, None, 0, u16::MAX);
    assert_eq!(hosts.until(AT, 0), Some(MINUTE_MS));
    // Another is another.
    assert_eq!(hosts.until("https://one.test", 0), None);
    // So does one that was not heard of for a day, and so do all of them
    // after a sleep.
    hosts.failed(AT, None, MINUTE_MS, u16::MAX);
    assert_eq!(hosts.until(AT, MINUTE_MS), Some(3 * MINUTE_MS));
    let next_day = 25 * HOUR_MS;
    hosts.failed(AT, None, next_day, u16::MAX);
    assert_eq!(hosts.until(AT, next_day), Some(next_day + MINUTE_MS));
    hosts.begin_anew();
    assert_eq!(hosts.until(AT, next_day), None);
}

#[test]
fn what_is_newer_than_the_last_failure_waits_for_a_minute_and_makes_no_wait_longer() {
    let mut hosts = Hosts::default();
    let rev = |n: u64| Some(Tid::from_parts(1_790_000_000_000_000 + n, 0).unwrap());
    let mut now = 0;
    for _ in 0..7 {
        hosts.failed(AT, None, now, u16::MAX);
        hosts.missed(AT, rev(5));
        now = hosts.until(AT, now).unwrap();
    }
    hosts.failed(AT, None, now, u16::MAX);
    let hour = now + HOUR_MS;
    // Only what is newer, and nothing that is no word of a repo.
    for old in [None, rev(4), rev(5)] {
        assert_eq!(hosts.until_with(AT, old, now), Some(hour));
    }
    let soon = now + MINUTE_MS;
    assert_eq!(hosts.until_with(AT, rev(6), now), Some(soon));
    assert_eq!(hosts.until_with(AT, rev(6), soon), None);
    assert_eq!(hosts.until(AT, soon), Some(hour));
    // That was not taken either. The next minute begins, for what is newer
    // still, and the hour ends when it would have.
    hosts.failed(AT, None, soon, u16::MAX);
    hosts.missed(AT, rev(6));
    assert_eq!(hosts.until_with(AT, rev(6), soon), Some(hour));
    assert_eq!(hosts.until_with(AT, rev(7), soon), Some(soon + MINUTE_MS));
    // What is known of the newest is not forgotten for something older, nor
    // for something that has no revision.
    for old in [None, rev(1)] {
        hosts.missed(AT, old);
        assert_eq!(hosts.until_with(AT, rev(6), soon), Some(hour));
    }
    // Whoever says how long is given that long by everything.
    hosts.failed(AT, Some(7200), soon + MINUTE_MS, u16::MAX);
    let asked = soon + MINUTE_MS + 2 * HOUR_MS;
    for rev in [None, rev(9)] {
        assert_eq!(hosts.until_with(AT, rev, soon), Some(asked));
    }
    // Nothing is tried twice within the least there is between two tries.
    let mut hosts = Hosts::default();
    hosts.failed(AT, None, 0, u16::MAX);
    hosts.failed(AT, None, MINUTE_MS - 1, u16::MAX);
    assert_eq!(hosts.until(AT, MINUTE_MS), Some(2 * MINUTE_MS - 1));
}

#[test]
fn after_one_failure_what_is_newer_waits_for_seconds_and_after_the_next_for_a_minute() {
    let rev = |n: u64| Some(Tid::from_parts(1_790_000_000_000_000 + n, 0).unwrap());
    for luck in LUCK {
        let mut hosts = Hosts::default();
        hosts.failed(AT, None, 0, luck);
        hosts.missed(AT, rev(1));
        assert_eq!(hosts.until_with(AT, rev(2), 0), Some(SOON_MS));
        assert_eq!(hosts.until_with(AT, rev(2), SOON_MS), None);
        // What it should have heard then waits as it did.
        let minute = pause(1, None, luck);
        assert_eq!(hosts.until_with(AT, rev(1), SOON_MS), Some(minute));
        // It is down after all.
        hosts.failed(AT, None, SOON_MS, luck);
        hosts.missed(AT, rev(2));
        for rev in [rev(2), rev(3)] {
            let until = hosts.until_with(AT, rev, SOON_MS);
            assert_eq!(until, Some(SOON_MS + minute));
        }
        // The same if that is found out when the wait was over.
        let mut hosts = Hosts::default();
        hosts.failed(AT, None, 0, luck);
        hosts.failed(AT, None, minute, luck);
        assert_eq!(hosts.until_with(AT, rev(3), minute), Some(2 * minute));
        // One that has answered since begins anew.
        hosts.passed(AT);
        hosts.failed(AT, None, 0, luck);
        assert_eq!(hosts.until_with(AT, rev(3), 0), Some(SOON_MS));
        // Whoever says how long is given that long by what is newer too.
        let mut hosts = Hosts::default();
        hosts.failed(AT, Some(60), 0, luck);
        assert_eq!(hosts.until_with(AT, rev(1), 0), Some(MINUTE_MS));
        let mut hosts = Hosts::default();
        hosts.failed(AT, Some(u64::MAX), 0, luck);
        assert_eq!(hosts.until_with(AT, rev(1), 0), Some(6 * HOUR_MS));
    }
}

#[test]
fn a_crowd_of_servers_that_are_down_takes_no_more_room_than_there_is() {
    let mut hosts = Hosts::default();
    hosts.failed("the first", Some(3600), 0, 0);
    hosts.failed("the shortest", None, 0, 0);
    for n in 0..5000 {
        hosts.failed(&format!("https://{n}.test"), None, 1 + n, 0);
        hosts.is_at(&format!("did:web:{n}.test"), &format!("https://{n}.test"));
    }
    assert_eq!((hosts.failed.len(), hosts.known.len()), (MOST, MOST));
    // The one whose wait is over first is the one that goes.
    assert!(hosts.until("the first", 0).is_some());
    assert!(hosts.until("the shortest", 0).is_none());
    assert!(hosts.until("https://4999.test", 0).is_some());
    // One that is there already takes nobody's place.
    hosts.failed("the first", Some(3600), 0, 0);
    assert_eq!(hosts.failed.len(), MOST);
}

#[test]
fn what_stands_for_a_server_is_that_server_until_it_may_have_moved() {
    let mut hosts = Hosts::default();
    assert_eq!(hosts.place_of("did:web:ann.test"), "did:web:ann.test");
    hosts.is_at("did:web:ann.test", AT);
    assert_eq!(hosts.place_of("did:web:ann.test"), AT);
    hosts.is_at("did:web:ann.test", "https://three.test");
    assert_eq!(hosts.place_of("did:web:ann.test"), "https://three.test");
    hosts.may_have_moved("did:web:ann.test");
    assert_eq!(hosts.place_of("did:web:ann.test"), "did:web:ann.test");
}
