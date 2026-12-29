//! What is kept of the battery and the panel: the newest reading, its hours and its
//! days, how the battery last fell, and whose box it is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod old_versions;

use common::TempDir;
use rusqlite::Connection;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::readings::{
    DAY, Fall, Flow, HOUR, LastReading, PowerSum, Reading, flag, last_fall, tenths,
};
use solarpds_store::{Error, PowerState, Store};

/// Midnight by UTC, on 26 December 2026.
const MIDNIGHT: i64 = 1_798_243_200;

/// So many seconds after that midnight, as the store takes a time.
fn at(secs: i64) -> u64 {
    u64::try_from(MIDNIGHT + secs).unwrap() * 1_000_000
}

/// A new store, and where it is.
fn new(name: &str) -> (TempDir, Store) {
    let dir = TempDir::new(&format!("readings-{name}"));
    let store = Store::open(&dir.file("s.db")).unwrap();
    (dir, store)
}

/// Every hour that is kept, or every day, the newest first.
fn all(store: &Store, days: bool) -> Vec<PowerSum> {
    store.power_sums(days, i64::MIN, i64::MAX).unwrap()
}

/// A reading of all three figures, with this much in the battery.
fn both(battery: u8) -> Reading {
    Reading {
        battery: Some(battery),
        sun: Some(7_700),
        draw: Some(4_100),
        ..Reading::default()
    }
}

/// The same, over a time that it says.
fn over(secs: u32) -> Reading {
    Reading {
        measured_secs: Some(secs),
        ..both(50)
    }
}

/// Has the newest reading be one from before the machine was started again. The store
/// asks the kernel for the name of its boot, which a test cannot change.
fn started_again(dir: &TempDir) {
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let set = "UPDATE power SET read_boot = 'the one before'";
    assert_eq!(conn.execute(set, []).unwrap(), 1);
}

#[test]
fn a_day_of_readings_is_cut_at_the_hours_and_at_midnight_by_the_clock_on_the_wall() {
    let (_dir, store) = new("day");
    assert_eq!(store.last_reading().unwrap(), None);
    for n in 0..=288 {
        let reading = Reading {
            capacity: Some(288_000),
            zone: Some(3_600),
            ..both(72 - u8::try_from(n / 12).unwrap())
        };
        store.keep_reading(&reading, at(n * 300)).unwrap();
    }
    let days = all(&store, true);
    assert_eq!((days.len(), days[1].at), (2, MIDNIGHT));
    assert_eq!(days[1].draw.secs, 82_800);
    assert_eq!(days[1].draw.energy, 82_800 * 4_100);
    assert_eq!((days[1].high, days[1].low), (Some(72), Some(50)));
    assert_eq!((days[0].draw.secs, days[0].low), (3_600, Some(48)));
    let hours = all(&store, false);
    assert_eq!((hours.len(), hours[24].at), (25, MIDNIGHT + HOUR));
    let draw = hours[24].draw;
    assert_eq!((draw.mwh(), draw.mean()), (Some(4_100), Some(4_100)));
    // Only what was asked for, and from the first of it until before the last.
    let some = store.power_sums(false, MIDNIGHT + 2 * HOUR, MIDNIGHT + 5 * HOUR);
    let some: Vec<i64> = some.unwrap().iter().map(|hour| hour.at).collect();
    assert_eq!(some, [4, 3, 2].map(|n| MIDNIGHT + n * HOUR));

    // What is left out is not known, but for what stays. A capacity alone is no reading.
    let battery = Reading {
        battery: Some(3),
        ..Reading::default()
    };
    store.keep_reading(&battery, at(90_000)).unwrap();
    let forget = Reading {
        capacity: Some(0),
        ..Reading::default()
    };
    store.keep_reading(&forget, at(90_001)).unwrap();
    let last = LastReading {
        at_micros: at(90_000),
        reading: Reading {
            zone: Some(3_600),
            ..battery
        },
    };
    assert_eq!(store.last_reading().unwrap(), Some(last));
    assert_eq!(all(&store, true)[0].sun.secs, 3_600);
}

#[test]
fn a_gap_a_boot_and_a_clock_put_back_count_no_time() {
    let (dir, store) = new("gap");
    let keep = |reading: &Reading, secs| store.keep_reading(reading, at(secs)).unwrap();
    let measured = || all(&store, true)[0].sun.secs;
    keep(&both(50), 0);
    keep(&both(50), 2_400); // Forty minutes, which count.
    assert_eq!(measured(), 2_400);
    keep(&both(50), 4_801); // A second more, which is a gap.
    assert_eq!(measured(), 2_400);
    started_again(&dir);
    keep(&both(50), 5_000);
    assert_eq!(measured(), 2_400);
    keep(&both(50), 5_300);
    assert_eq!(measured(), 2_700);

    let before = (all(&store, false), all(&store, true));
    keep(&both(49), 1_000); // Back.
    assert_eq!((all(&store, false), all(&store, true)), before);
    let last = store.last_reading().unwrap().unwrap();
    assert_eq!((last.at_micros, last.reading), (at(1_000), both(49)));
    // Said to be over ten minutes, and five of them were spoken for.
    keep(&over(600), 1_300);
    assert_eq!(measured(), 3_000);
    // What is said counts after a start as well, and an hour at most.
    started_again(&dir);
    keep(&over(200), 1_600);
    assert_eq!(measured(), 3_200);
    keep(&over(u32::MAX), 20_000);
    assert_eq!(measured(), 6_800);
}

#[test]
fn a_clock_ahead_takes_an_hour_for_each_that_it_has_and_a_clock_behind_takes_none() {
    let (_dir, store) = new("years");
    let keep = |hour| {
        store
            .keep_reading(&over(60), at(hour * HOUR + 100))
            .unwrap()
    };
    (0..1_000).for_each(keep);
    assert_eq!(
        (all(&store, false).len(), all(&store, true).len()),
        (840, 42)
    );
    // Two months ahead, for a hundred hours and then for nine hundred: the true hours are
    // taken for old ones meanwhile, as many as there are of the others. No day goes.
    let first_ahead = MIDNIGHT + 2_400 * HOUR;
    let true_left = || {
        store
            .power_sums(false, i64::MIN, first_ahead)
            .unwrap()
            .len()
    };
    (2_400..2_500).for_each(keep);
    assert_eq!(true_left(), 740);
    (2_500..3_300).for_each(keep);
    assert_eq!((true_left(), all(&store, false).len()), (0, 840));
    assert_eq!(all(&store, true).len(), 42 + 38);
    // Right again, and 840 true ones are kept, whatever is ahead of them.
    (1_000..1_900).for_each(keep);
    let now = MIDNIGHT + 1_899 * HOUR;
    let true_ones = |from| store.power_sums(false, from, now + HOUR).unwrap().len();
    assert_eq!(true_ones(i64::MIN), 840);
    assert!(all(&store, false).len() <= 1_680);
    let days = all(&store, true).len();
    // In 1970 for some readings, as a computer that keeps no time while it is off.
    for n in 0..5 {
        let early = (300 * n + 100) * 1_000_000;
        store.keep_reading(&over(60), early).unwrap();
    }
    assert_eq!(true_ones(now - 839 * HOUR), 840);
    assert!(all(&store, true).len() >= days);
}

#[test]
fn an_hour_that_comes_twice_has_two_in_it_and_no_more() {
    let (_dir, store) = new("twice");
    // At 01:00 by UTC on 31 October 2027 it is two o'clock again in much of Europe.
    let turn = 1_824_944_400_i64;
    for n in -24_i64..=24 {
        let reading = Reading {
            zone: Some(if n < 0 { 7_200 } else { 3_600 }),
            ..both(50)
        };
        let now = u64::try_from(turn + n * 300).unwrap() * 1_000_000;
        store.keep_reading(&reading, now).unwrap();
    }
    let most = all(&store, false).iter().map(|hour| hour.sun.secs).max();
    assert!(most <= Some(7_200) && most > Some(6_500), "{most:?}");
}

#[test]
fn a_minute_has_to_pass() {
    let (_dir, store) = new("minute");
    assert!(!store.just_read(at(0)).unwrap());
    store.keep_reading(&both(50), at(0)).unwrap();
    assert!(store.just_read(at(0)).unwrap());
    assert!(store.just_read(at(59)).unwrap());
    assert!(!store.just_read(at(60)).unwrap());
    // Later than now is no reason to refuse, or a clock put back would stop them all.
    assert!(!store.just_read(at(-1)).unwrap());
}

#[test]
fn a_reading_leaves_the_state_as_it_is_and_is_taken_while_writes_are_closed() {
    let (_dir, store) = new("state");
    store.keep_reading(&both(64), at(0)).unwrap();
    let power = store.power().unwrap();
    assert_eq!((power.state, power.since_micros), (PowerState::Awake, 0));
    store
        .set_power(PowerState::Asleep, Some(7_200), at(10))
        .unwrap();
    // A charge past full is kept as full.
    store.keep_reading(&both(250), at(300)).unwrap();
    let power = store.power().unwrap();
    assert_eq!(
        (power.state, power.retry_after, power.since_micros),
        (PowerState::Asleep, Some(7_200), at(10))
    );
    // And a state leaves the reading.
    store.set_power(PowerState::Waking, None, at(400)).unwrap();
    let last = store.last_reading().unwrap().unwrap();
    assert_eq!((last.at_micros, last.reading), (at(300), both(100)));
}

#[test]
fn a_store_from_before_comes_up_with_its_state_and_no_reading() {
    let (dir, store) = new("before");
    store.keep_reading(&both(64), at(0)).unwrap();
    store.set_power(PowerState::Thrifty, None, at(10)).unwrap();
    let before = store.power().unwrap();
    drop(store);
    let conn = Connection::open(dir.file("s.db")).unwrap();
    old_versions::back_to(&conn, 14);
    drop(conn);
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let after = store.power().unwrap();
    assert_eq!((before.battery, after.battery), (Some((64, at(0))), None));
    let state = |power: solarpds_store::Power| (power.state, power.since_micros);
    assert_eq!(state(after), state(before));
    // It had how full the battery was, and not when that was read, so it is no reading.
    assert_eq!(store.last_reading().unwrap(), None);
    assert_eq!((all(&store, false), all(&store, true)), (vec![], vec![]));
    store.keep_reading(&both(63), at(300)).unwrap();
    assert_eq!(all(&store, false).len(), 1);
}

#[test]
fn the_owner_is_an_account_that_is_here_or_nobody() {
    let (dir, store) = new("owner");
    let made = |did: &str| {
        let key = SigningKey::from_bytes(Curve::K256, &[9; 32]).unwrap();
        store.create_account(did, &key, at(0)).unwrap();
        store.account(did).unwrap().unwrap()
    };
    let (ada, bo) = (made("did:web:ada.test"), made("did:web:bo.test"));
    assert_eq!(store.owner().unwrap(), None);
    store.set_owner(Some(&ada)).unwrap();
    assert_eq!(store.owner().unwrap().as_ref(), Some(&ada));
    store.set_owner(Some(&bo)).unwrap();
    assert_eq!(store.owner().unwrap().as_ref(), Some(&bo));

    // One that is gone is not the owner, and its number does not make another so.
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let gone = "DELETE FROM account WHERE did = 'did:web:bo.test'";
    assert_eq!(conn.execute(gone, []).unwrap(), 1);
    assert_eq!(store.owner().unwrap(), None);
    let refused = store.set_owner(Some(&bo));
    assert!(matches!(refused, Err(Error::NoSuchAccount)), "{refused:?}");

    store.set_owner(Some(&ada)).unwrap();
    store.set_owner(None).unwrap();
    assert_eq!(store.owner().unwrap(), None);
}

#[test]
fn a_line_of_figures_is_read_and_what_is_wrong_in_one_is_said() {
    let line = "--battery 72 --sun 7.7 --draw 4.1 --for 288 --zone +0100 --capacity 288";
    let (mut reading, mut any) = (Reading::default(), false);
    let words: Vec<&str> = line.split(' ').collect();
    for pair in words.chunks(2) {
        assert!(flag(&mut reading, &mut any, pair[0], Some(pair[1])).unwrap());
    }
    assert!(any);
    let wanted = Reading {
        measured_secs: Some(288),
        zone: Some(3_600),
        capacity: Some(288_000),
        ..both(72)
    };
    assert_eq!(reading, wanted);
    for (name, value, says) in [
        (
            "--battery",
            "101",
            "\"101\" is not a percentage from 0 to 100",
        ),
        (
            "--battery",
            "72.0",
            "\"72.0\" is not a percentage from 0 to 100",
        ),
        ("--sun", "-3", "a number of watts from 0 to 10000"),
        ("--sun", "nan", "\"nan\" is not"),
        ("--sun", "1e3", "\"1e3\" is not"),
        ("--sun", "7,7", "as 7.7 is"),
        ("--sun", ".5", "\".5\" is not"),
        ("--draw", "10000.001", "\"10000.001\" is not"),
        ("--draw", "99999999999", "\"99999999999\" is not"),
        ("--for", "3601", "a number of seconds from 0 to 3600"),
        ("--capacity", "", "\"\" is not a number of watt-hours"),
        ("--zone", "Europe/Berlin", "`date +%z` says it"),
        ("--zone", "+1\u{e9}0", "as +0100 is"),
        ("--zone", "\u{e9}0100", "as +0100 is"),
        ("--zone", "+0160", "as +0100 is"),
        ("--zone", "+1500", "as +0100 is"),
        ("--zone", "", "as +0100 is"),
    ] {
        let wrong = flag(&mut reading, &mut any, name, Some(value)).unwrap_err();
        assert!(wrong.contains(says), "{name} {value}: {wrong}");
    }
    let wrong = flag(&mut reading, &mut any, "--sun", None).unwrap_err();
    assert!(
        wrong.starts_with("--sun needs a number of watts"),
        "{wrong}"
    );
    // Nothing of what was wrong is in it, and another word is somebody else's.
    assert_eq!(reading, wanted);
    for other in ["thrifty", "--board", "-", "--log"] {
        assert!(!flag(&mut reading, &mut any, other, None).unwrap());
    }
    // What goes with a figure is none.
    let mut any = false;
    for (name, value) in [("--for", "60"), ("--capacity", "0.25"), ("--zone", "-0330")] {
        assert!(flag(&mut reading, &mut any, name, Some(value)).unwrap());
    }
    assert!(!any);
    assert_eq!((reading.capacity, reading.zone), (Some(250), Some(-12_600)));
    assert_eq!(
        [0, 49, 50, 7_700, 27_650].map(tenths),
        ["0.0", "0.0", "0.1", "7.7", "27.7"]
    );
}

/// Whole hours with these charges at their ends and this sun, the oldest first, as the
/// store gives them: the newest first. 4 W is drawn throughout.
fn hours(levels: &[u8], sun: &[u32]) -> Vec<PowerSum> {
    let hour = |n: usize, level: u8, sun: u32| PowerSum {
        at: i64::try_from(n).unwrap() * HOUR,
        battery: Some(level),
        low: Some(level),
        high: Some(level),
        sun: Flow {
            energy: u64::from(sun) * 3_600,
            secs: 3_600,
        },
        draw: Flow {
            energy: 4_000 * 3_600,
            secs: 3_600,
        },
    };
    let mut hours: Vec<PowerSum> = levels
        .iter()
        .zip(sun)
        .enumerate()
        .map(|(n, (level, sun))| hour(n, *level, *sun))
        .collect();
    hours.reverse();
    hours
}

/// How it falls while it is as full as the newest of these hours left it.
fn falls(hours: &[PowerSum]) -> Option<Fall> {
    let battery = hours.first().and_then(|hour| hour.battery);
    last_fall(hours, battery.unwrap_or(0))
}

#[test]
fn the_fall_of_a_night() {
    // The sun until the third hour, and then dark.
    let sun = [9_000, 9_000, 9_000, 0, 0, 0, 0, 0, 0];
    let night = hours(&[80, 85, 88, 86, 84, 82, 79, 77, 75], &sun);
    let fall = falls(&night).unwrap();
    assert_eq!((fall.from, fall.to), (3 * HOUR, 9 * HOUR));
    assert_eq!((fall.points, fall.dark), (13, true));
    assert_eq!(fall.lasts(75), 6 * HOUR * 75 / 13);
    // Too little to say anything by, and an hour that is not there.
    assert_eq!(falls(&hours(&[60, 59, 58, 57], &[0; 4])), None);
    assert_eq!(falls(&[]), None);
    let mut hole = night.clone();
    hole.remove(3);
    assert_eq!(falls(&hole), None);
    // The morning after, that night is still how it last fell.
    let sun = [0, 0, 0, 0, 0, 9_000, 9_000];
    let morning = hours(&[88, 86, 84, 82, 79, 80, 84], &sun);
    let fall = falls(&morning).unwrap();
    assert_eq!((fall.from, fall.points), (HOUR, 9));
    // Never over more than fourteen hours, and the newest of them.
    let long: Vec<u8> = (60..=99).rev().collect();
    let fall = falls(&hours(&long, &[0; 40])).unwrap();
    assert_eq!((fall.to - fall.from, fall.to), (14 * HOUR, 40 * HOUR));
}

/// More may be drawn by day, and a little sun does not make up for it.
#[test]
fn a_battery_that_falls_faster_by_day_than_by_night_falls_as_it_does_now() {
    // From eight in the evening: twelve dark hours by 1.2 an hour, and then six grey ones.
    let mut levels: Vec<u8> = (0..=12).map(|n| 78 - n * 6 / 5).collect();
    let mut sun = vec![0; 13];
    levels.extend([58, 52, 47, 41, 36, 30]);
    sun.extend([1_500; 6]);
    let fall = falls(&hours(&levels, &sun)).unwrap();
    // The last two hours are enough to go by, and are what it does now.
    assert_eq!((fall.from, fall.to), (17 * HOUR, 19 * HOUR));
    assert_eq!((fall.points, fall.lasts(30) / HOUR), (11, 5));
    assert!(!fall.dark);

    // Slowly, it takes some hours to say so.
    levels.truncate(13);
    levels.extend([62, 60, 59, 57]);
    sun.truncate(17);
    let fall = falls(&hours(&levels, &sun)).unwrap();
    assert_eq!((fall.from, fall.to), (14 * HOUR, 17 * HOUR));
    assert_eq!(fall.points, 5);

    // As slowly as at night, or up and down again, and it is the night that tells.
    for day in [[63, 62, 61, 60], [70, 72, 71, 70]] {
        levels.truncate(13);
        levels.extend(day);
        let fall = falls(&hours(&levels, &sun)).unwrap();
        assert_eq!((fall.from, fall.to), (HOUR, 13 * HOUR), "{day:?}");
    }
    // A kettle at one o'clock is forgotten by five.
    for (after, is_dark) in [(3, false), (4, true)] {
        levels.truncate(13);
        levels.push(50);
        levels.extend(vec![50; after]);
        let fall = falls(&hours(&levels, &[&*sun, &[1_500; 9]].concat())).unwrap();
        assert_eq!(fall.dark, is_dark, "{after}");
    }
    // And so is one that the sun has made up for in part since.
    levels.truncate(13);
    levels.extend([50, 56, 56]);
    assert!(falls(&hours(&levels, &sun)).unwrap().dark);
    // Fuller again than the last hour left it, it is not on its way to empty any more.
    levels.truncate(13);
    levels.extend([58, 52, 47, 41]);
    for (now, is_dark) in [(38, false), (41, false), (42, true)] {
        let fall = last_fall(&hours(&levels, &sun), now).unwrap();
        assert_eq!(fall.dark, is_dark, "{now}");
    }
    // Nothing is made up for an hour that is not there.
    let mut hole = hours(&levels, &sun);
    hole.remove(1);
    assert_eq!(falls(&hole).unwrap().to, 13 * HOUR);
}

#[test]
fn a_full_battery_in_daylight_is_not_a_night() {
    // Full from the third hour on, when the station says that nothing comes in though the
    // sun shines, and dark from the eighth.
    let levels = [80, 90, 100, 100, 100, 100, 100, 97, 95, 93, 91, 88];
    let mut sun = [0; 12];
    sun[..2].fill(18_000);
    let fall = falls(&hours(&levels, &sun)).unwrap();
    assert_eq!((fall.from, fall.points), (8 * HOUR, 9));
    // By 2.25 an hour. With the full hours in it, it would be 66 and not 39.
    assert_eq!(fall.lasts(88) / HOUR, 39);
    assert!(fall.to - fall.from < DAY);
}
