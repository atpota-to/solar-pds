//! Where a reader of the firehose begins, at made-up times, and what is said
//! of one that is turned away.
#![allow(clippy::unwrap_used)]

use super::*;

/// The clock.
const NOW: u64 = 1_800_000_000_000_000;
/// The same, as the number of an event.
const NUMBER: i64 = 1_800_000_000_000_000;
/// A minute, in microseconds.
const MINUTE: i64 = 60 * 1_000_000;

#[test]
fn a_reader_begins_after_its_cursor_and_without_one_from_now_on() {
    for newest in [0, 34, NUMBER - 7] {
        assert_eq!(start(None, newest, NOW), Start::After(newest));
        assert_eq!(start(Some(newest), newest, NOW), Start::After(newest));
        assert_eq!(start(Some(0), newest, NOW), Start::After(0));
    }
    assert_eq!(start(Some(33), 34, NOW), Start::After(33));
    // A cursor from another store, among the numbers here.
    let before = NUMBER - 9 * MINUTE;
    assert_eq!(start(Some(before), NUMBER, NOW), Start::After(before));
}

/// A new store under a name that a relay knows, or a copy put back: the relay
/// read further once than there is anything here.
#[test]
fn a_cursor_past_the_newest_event_and_not_past_the_clock_begins_at_the_newest() {
    for newest in [0, 34, NUMBER - 90 * MINUTE] {
        for cursor in [
            NUMBER - 60 * MINUTE,
            NUMBER,
            NUMBER + MINUTE,
            NUMBER + 5 * MINUTE,
        ] {
            assert_eq!(start(Some(cursor), newest, NOW), Start::After(newest));
        }
        for cursor in [
            NUMBER + 5 * MINUTE + 1,
            NUMBER + 600 * MINUTE,
            999_999_999_999_999_999,
        ] {
            assert_eq!(start(Some(cursor), newest, NOW), Start::Future);
        }
    }
}

/// The clock may be anything, as on a board that has not been told the time.
#[test]
fn no_cursor_up_to_the_newest_event_is_in_the_future_whatever_the_clock_says() {
    for now in [0, NOW, u64::MAX] {
        assert_eq!(start(Some(NUMBER), NUMBER, now), Start::After(NUMBER));
        assert_eq!(start(Some(12), NUMBER, now), Start::After(12));
        assert_eq!(start(None, NUMBER, now), Start::After(NUMBER));
    }
    assert_eq!(start(Some(NUMBER + 1), NUMBER, 0), Start::Future);
    assert_eq!(
        start(Some(i64::MAX), NUMBER, u64::MAX),
        Start::After(NUMBER)
    );
}

/// A reader with the cursor a clock a year ahead would have given it.
fn reader(agent: Option<&str>) -> Reader<'_> {
    Reader {
        cursor: Some(1_830_297_600_000_000),
        address: Some("203.0.113.5".parse().unwrap()),
        agent,
    }
}

#[test]
fn the_log_says_who_was_turned_away_and_what_it_means() {
    let mut lines = Lines::default();
    let said = turned_away(&mut lines, 0, &reader(Some("relay/1.0")), 34).unwrap();
    for part in [
        "at 203.0.113.5 (\"relay/1.0\") was turned away with FutureCursor",
        "after event 1830297600000000, and the newest here is 34",
        "from 2028-01-01T00:00:00.000Z",
    ] {
        assert!(said.contains(part), "{said}");
    }
    let unknown = Reader {
        address: None,
        ..reader(None)
    };
    let said = turned_away(&mut lines, 0, &unknown, 34).unwrap();
    assert!(
        said.starts_with("a reader of the firehose was turned away"),
        "{said}"
    );
    // The largest there is, which is no date anybody has.
    let largest = Reader {
        cursor: Some(i64::MAX),
        ..unknown
    };
    let said = turned_away(&mut lines, 0, &largest, 34).unwrap();
    assert!(said.contains("after event 9223372036854775807"), "{said}");
}

/// Whoever asks chooses what it calls itself, and how often it asks.
#[test]
fn a_stranger_cannot_write_what_they_like_in_the_log_or_as_much() {
    let mut lines = Lines::default();
    let agent = format!("\u{1b}[2J\tone\u{9b}31m two {}", "x".repeat(10_000));
    let said = turned_away(&mut lines, 0, &reader(Some(&agent)), 34).unwrap();
    assert!(said.contains("(\"[2Jone31m two xxx"), "{said}");
    assert!(said.is_ascii() && !said.contains(char::is_control));
    assert!(said.len() < 700, "{}", said.len());

    let written = (0..10_000)
        .filter_map(|_| turned_away(&mut lines, 1, &reader(None), 34))
        .collect::<Vec<_>>();
    assert!(written.len() < 10, "{}", written.len());
    assert!(written.last().unwrap().contains("are left out"));
    // A while later there is room again.
    let later = turned_away(&mut lines, 3_600_000, &reader(None), 34).unwrap();
    assert!(later.contains("1830297600000000"), "{later}");
}
