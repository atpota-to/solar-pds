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
    let said = |reader| turned_away(&mut TurnedAway::default(), 0, &reader, 34).unwrap();
    assert_eq!(
        said(reader(Some("relay/1.0"))),
        "a reader of the firehose at 203.0.113.5 (\"relay/1.0\") was turned away with \
         FutureCursor. It asks for what came after event 1830297600000000, and the newest here is \
         34. That number is from 2028-01-01T00:00:00.000Z, and what is written here until then \
         never gets to it. For a relay you have asked, and for nobody else: see that the clock is \
         right, run `solarpds number-past <store> 1830297600000000`, and ask the relay again"
    );
    let unknown = |cursor| Reader {
        cursor: Some(cursor),
        address: None,
        agent: None,
    };
    let begins = "a reader of the firehose was turned away";
    assert!(said(unknown(NUMBER)).starts_with(begins));
    // The largest that the command takes, and one that it does not.
    let most = *NUMBERS_PAST.end();
    assert!(said(unknown(most)).contains("`solarpds number-past <store> 4503599627370496`"));
    assert!(said(unknown(most + 1)).ends_with(" never gets to it"));
    // The largest there is, which is no date anybody has.
    assert!(said(unknown(i64::MAX)).contains("after event 9223372036854775807"));
}

/// Whoever asks chooses what it calls itself, and how often it asks.
#[test]
fn a_stranger_cannot_write_what_they_like_in_the_log_or_as_much() {
    let mut lines = TurnedAway::default();
    let agent = format!("\u{1b}[2J\tone\u{9b}31m two {}", "x".repeat(10_000));
    let said = turned_away(&mut lines, 0, &reader(Some(&agent)), 34).unwrap();
    assert!(said.contains("(\"[2Jone31m two xxx"), "{said}");
    assert!(said.is_ascii() && !said.contains(char::is_control));
    assert!(said.len() < 700, "{}", said.len());

    // With another cursor each time.
    let asks = |n: i64| Reader {
        cursor: Some(1_830_297_600_000_001 + n),
        ..reader(None)
    };
    let written = (0..10_000)
        .filter_map(|n| turned_away(&mut lines, 1, &asks(n), 34))
        .collect::<Vec<_>>();
    assert!(written.len() < 10, "{}", written.len());
    assert!(written.last().unwrap().contains("are left out"));
    // A while later there is room again.
    let later = turned_away(&mut lines, 3_600_000, &asks(10_000), 34).unwrap();
    assert!(later.contains("1830297600010001"), "{later}");
}

/// A relay comes back with the same cursor each time it is asked, for as long as
/// a year.
#[test]
fn the_same_cursor_from_the_same_address_is_said_once_a_day() {
    const HOUR: u64 = 60 * 60 * 1000;
    let relays = [1, 2, 3].map(|n| Reader {
        cursor: Some(1_830_297_600_000_000 + n),
        ..reader(None)
    });
    let mut told = TurnedAway::default();
    let mut said = [0; 3];
    // Three relays, each asked three times an hour for ten days.
    for n in 0..10 * 24 * 3 {
        for (relay, said) in relays.iter().zip(&mut said) {
            let line = turned_away(&mut told, 5 * HOUR + n * HOUR / 3, relay, 34 + n as i64);
            *said += i32::from(line.is_some());
        }
    }
    assert_eq!(said, [10; 3]);
    // One that was left out is not taken for one that was said.
    let mut told = TurnedAway::default();
    let asks = |n: i64| Reader {
        cursor: Some(1_830_297_600_000_000 + n),
        ..reader(None)
    };
    for n in 0..20 {
        turned_away(&mut told, HOUR, &asks(n), 34);
    }
    assert!(turned_away(&mut told, 2 * HOUR, &asks(19), 34).is_some());
    assert_eq!(turned_away(&mut told, 2 * HOUR, &asks(8), 34), None);
    // Nor is another reader, who had read as far.
    let other = Reader {
        address: Some("198.51.100.4".parse().unwrap()),
        ..asks(8)
    };
    assert!(turned_away(&mut told, 2 * HOUR, &other, 34).is_some());
}
