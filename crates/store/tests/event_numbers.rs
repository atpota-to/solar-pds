//! The numbers of the firehose's events: they follow the clock, only ever go
//! up, and have gaps, and what was trimmed is written down and not told from
//! them.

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
use solarpds_drisl::{Encoder, Value};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Error, MAX_EVENTS_KEPT, NUMBERS_PAST, PowerState, RecordWrite, Store};
use solarpds_testkit::Rng;

const DID: &str = "did:plc:nnnnnnnnnnnnnnnnnnnnnnnn";
/// The clock when a store is made, which is also the number of its first event.
const START: u64 = 1_800_000_000_000_000;
const MINUTE: u64 = 60 * 1_000_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
/// The largest whole number that JavaScript keeps exactly.
const MOST: u64 = (1 << 53) - 1;

/// A time as the number of the event that happens then.
fn at(micros: u64) -> i64 {
    i64::try_from(micros).unwrap()
}

/// A store with one account in it, made at `START`.
fn made(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4e; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    store
}

/// A commit at this time, and the number of its event.
fn post(store: &Store, now: u64) -> i64 {
    let mut record = Vec::new();
    Encoder::new(&mut record)
        .map(1)
        .text("$type")
        .text("app.bsky.feed.post");
    // As many as there are, so that no two have one place.
    let rkey = format!("k{}", store.counts().unwrap().1);
    let create = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: &rkey,
        record: &record,
    };
    store.write(DID, &[create], now).unwrap().seq.unwrap()
}

/// An event that is no commit, at this time, and its number. Nothing is
/// trimmed at one.
fn identity(store: &Store, now: u64) -> i64 {
    let key = SigningKey::from_bytes(Curve::K256, &[0x4e; 32]).unwrap();
    let json = format!(
        r##"{{"id":"{DID}","verificationMethod":[{{"id":"#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key.public().to_multikey()
    );
    let mut doc = Vec::new();
    let value = solarpds_drisl::from_json(json.as_bytes()).unwrap();
    assert!(value.encode(&mut doc));
    store.set_identity(DID, None, &doc, now).unwrap();
    store.newest_event().unwrap()
}

/// The number and the time of every event that is kept, oldest first.
fn kept(conn: &Connection) -> Vec<(i64, i64)> {
    conn.prepare_cached("SELECT seq, time FROM event ORDER BY seq")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A number the store has written down about its events.
fn noted(conn: &Connection, name: &str) -> i64 {
    conn.query_row(
        "SELECT seq FROM sqlite_sequence WHERE name = ?1",
        [name],
        |row| row.get(0),
    )
    .unwrap()
}

/// Whether a reader that stands at `cursor` is told that it has missed
/// something, and the number it hears of next.
fn next(store: &Store, cursor: i64) -> (bool, i64) {
    let next = store.next_events(cursor, 1).unwrap();
    (next.missed, next.events[0].0)
}

#[test]
fn a_number_is_the_time_or_one_more_than_the_last() {
    let dir = TempDir::new("numbers-clock");
    let store = made(&dir);
    // Who it is, that it is active and its first commit, all at one moment.
    let first: Vec<i64> = store
        .events_after(0, 9)
        .unwrap()
        .into_iter()
        .map(|(seq, _)| seq)
        .collect();
    assert_eq!(first, [0, 1, 2].map(|n| at(START) + n));
    let hour = at(START + HOUR);
    assert_eq!(post(&store, START + HOUR), hour);
    // The clock stands still, is set back a little, is set back a week, and
    // is that of a board that has not been told the time.
    assert_eq!(post(&store, START + HOUR), hour + 1);
    assert_eq!(post(&store, START + HOUR - MINUTE), hour + 2);
    assert_eq!(post(&store, START - 7 * DAY), hour + 3);
    assert_eq!(post(&store, 0), hour + 4);
    // And is right again.
    let right = START + 2 * HOUR;
    assert_eq!(post(&store, right), at(right));
    // Once far ahead, the numbers go on from there until it is that time.
    let ahead = START + 365 * DAY;
    assert_eq!(identity(&store, ahead), at(ahead));
    assert_eq!(post(&store, right + HOUR), at(ahead) + 1);
    assert_eq!(post(&store, ahead - 1), at(ahead) + 2);
    assert_eq!(post(&store, ahead + 3), at(ahead) + 3);
    assert_eq!(post(&store, ahead + DAY), at(ahead + DAY));

    // The number in the frame is the one in the table.
    for (seq, frame) in store.events_after(0, 100).unwrap() {
        let end = (1..frame.len())
            .find(|&n| Value::decode(&frame[..n]).is_ok())
            .unwrap();
        let body = Value::decode(&frame[end..]).unwrap();
        assert_eq!(body.get("seq"), Some(&Value::Int(seq)));
    }
}

/// Past 2^53 - 1 two numbers would be one to a reader written in JavaScript,
/// so a clock that says it is later than that is not believed.
#[test]
fn a_clock_that_says_it_is_after_the_year_2255_is_not_followed() {
    let dir = TempDir::new("numbers-most");
    let store = made(&dir);
    let last = at(START) + 2;
    assert_eq!(identity(&store, MOST + 1), last + 1);
    assert_eq!(identity(&store, i64::MAX as u64), last + 2);
    let later = START + DAY;
    assert_eq!(identity(&store, later), at(later));
    assert_eq!(identity(&store, MOST), at(MOST));
}

/// A relay remembers the last number that it read under this server's name.
/// What is written once a copy was put back, or in a new store, comes after it.
#[test]
fn what_is_written_after_a_copy_is_put_back_comes_after_what_was_read_before() {
    let dir = TempDir::new("numbers-copy");
    let store = made(&dir);
    post(&store, START + HOUR);
    drop(store);
    std::fs::copy(dir.file("s.db"), dir.file("copy.db")).unwrap();
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let read = (0..50)
        .map(|n| post(&store, START + DAY + n * MINUTE))
        .last()
        .unwrap();
    drop(store);

    let store = Store::open_existing(&dir.file("copy.db")).unwrap();
    assert!(store.newest_event().unwrap() < read);
    let now = START + 2 * DAY;
    let again = post(&store, now);
    assert!(again > read);
    // And the relay is not told that it missed anything trimmed: nothing was.
    assert_eq!(next(&store, read), (false, again));

    let new = Store::open(&dir.file("new.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4f; 32]).unwrap();
    new.create_account("did:plc:other", &key, now).unwrap();
    assert_eq!(next(&new, read), (false, at(now)));
}

/// A relay has read an event with a number from a year ahead, and this store is
/// a new one: `solarpds number-past`, while a server has the store open.
#[test]
fn the_next_event_is_numbered_past_the_one_that_was_asked_for() {
    let dir = TempDir::new("numbers-past");
    let server = made(&dir);
    let command = Store::open_existing(&dir.file("s.db")).unwrap();
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let last = post(&server, START + HOUR);
    let read = at(START + 365 * DAY);
    assert_eq!(command.number_past(read).unwrap(), last);
    // It has to count as the newest, so that whoever has read it is not in the
    // future, and as nothing that was trimmed.
    assert_eq!(server.newest_event().unwrap(), read);
    assert!(server.next_events(read, 1).unwrap().events.is_empty());
    let now = START + 2 * HOUR;
    assert_eq!(post(&server, now), read + 1);
    assert_eq!(next(&server, read), (false, read + 1));
    assert_eq!(next(&server, last), (false, read + 1));
    assert_eq!(noted(&conn, "event_kept"), 5);

    // Numbers never go down, and none is given twice.
    for lower in [1, last, read, read + 1] {
        assert_eq!(command.number_past(lower).unwrap(), read + 1);
        assert_eq!(server.newest_event().unwrap(), read + 1);
    }
    // Numbers that a stranger may have made up, and the largest there is.
    for wrong in [i64::MIN, -1, 0, NUMBERS_PAST.end() + 1, i64::MAX] {
        assert_eq!(command.number_past(wrong).unwrap(), read + 1);
        assert_eq!(server.newest_event().unwrap(), read + 1);
    }
    let most = *NUMBERS_PAST.end();
    assert_eq!(command.number_past(most).unwrap(), read + 1);
    assert_eq!(post(&server, now), most + 1);

    // As any other write, not while the box is winding down.
    server
        .set_power(PowerState::WindingDown, None, now)
        .unwrap();
    let closed = command.number_past(most);
    assert!(matches!(closed, Err(Error::WritesClosed)), "{closed:?}");
}

/// Where nothing was written yet, and in a store that has just been made.
#[test]
fn a_store_without_events_can_be_numbered_past_one_too() {
    let dir = TempDir::new("numbers-past-none");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let read = at(START + DAY);
    assert_eq!(store.number_past(read).unwrap(), 0);
    let key = SigningKey::from_bytes(Curve::K256, &[0x4e; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    assert_eq!(next(&store, read), (false, read + 1));
}

/// Whichever of the four rows is missing, two programs open the store at the
/// same moment, and each number is there once and is right.
#[test]
fn a_number_that_is_missing_is_worked_out_again_and_the_others_are_left() {
    const NAMES: [&str; 4] = ["event", "event_trimmed", "event_kept", "event_bytes"];
    let dir = TempDir::new("numbers-missing");
    let store = made(&dir);
    // The first three are trimmed four days on.
    let first = post(&store, START + 4 * DAY);
    let last = post(&store, START + 4 * DAY + HOUR);
    drop(store);
    let conn = Connection::open(dir.file("s.db")).unwrap();
    let rows = || -> Vec<(String, i64)> {
        conn.prepare("SELECT name, seq FROM sqlite_sequence ORDER BY name")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let bytes = noted(&conn, "event_bytes");
    for missing in 1..16 {
        // Numbers that are there are not worked out again: these say more than
        // the events do.
        for (name, seq) in [
            ("event", last + 9),
            ("event_trimmed", 7),
            ("event_kept", 2),
            ("event_bytes", 5),
        ] {
            conn.execute(
                "UPDATE sqlite_sequence SET seq = ?2 WHERE name = ?1",
                (name, seq),
            )
            .unwrap();
        }
        let gone = |n: usize| missing & (1 << n) != 0;
        for (n, name) in NAMES.iter().enumerate().filter(|(n, _)| gone(*n)) {
            let changed = conn.execute("DELETE FROM sqlite_sequence WHERE name = ?1", [name]);
            assert_eq!(changed.unwrap(), 1, "{n}");
        }
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| Store::open_existing(&dir.file("s.db")).unwrap());
            }
        });
        let expected = [
            ("event", if gone(0) { last } else { last + 9 }),
            ("event_bytes", if gone(3) { bytes } else { 5 }),
            ("event_kept", 2),
            ("event_trimmed", if gone(1) { first - 1 } else { 7 }),
        ];
        assert_eq!(rows(), expected.map(|(name, seq)| (name.into(), seq)));
    }
    // Where nothing is missing nothing is written: the store opens at once while
    // another process holds it for a long write, as an import does.
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = std::time::Instant::now();
    Store::open_existing(&dir.file("s.db")).unwrap();
    assert!(began.elapsed() < std::time::Duration::from_secs(5));
}

/// A store of version 12, whose numbers begin at 1 and have no gaps, with
/// `gone` of its events trimmed.
fn of_version_12(dir: &TempDir, events: i64, gone: i64) -> Connection {
    drop(made(dir));
    let conn = Connection::open(dir.file("s.db")).unwrap();
    old_versions::back_to(&conn, 12);
    conn.execute_batch("DELETE FROM event; UPDATE sqlite_sequence SET seq = 0")
        .unwrap();
    for n in 0..events {
        // As that version adds one.
        conn.execute(
            "INSERT INTO event (account, time, frame) VALUES (1, ?1, x'')",
            [at(START) + n],
        )
        .unwrap();
    }
    conn.execute("DELETE FROM event WHERE seq <= ?1", [gone])
        .unwrap();
    conn
}

#[test]
fn an_older_store_keeps_its_numbers_and_goes_on_by_the_clock() {
    let dir = TempDir::new("numbers-old");
    let conn = of_version_12(&dir, 30, 4);
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(noted(&conn, "event_trimmed"), 4);
    assert_eq!(noted(&conn, "event_kept"), 26);
    assert_eq!(store.newest_event().unwrap(), 30);
    assert_eq!(kept(&conn).first().unwrap().0, 5);
    // Whoever has read the last of the trimmed ones has missed nothing.
    assert_eq!(next(&store, 3), (true, 5));
    assert_eq!(next(&store, 4), (false, 5));
    let now = START + HOUR;
    assert_eq!(post(&store, now), at(now));
    assert_eq!(next(&store, 29), (false, 30));
    assert_eq!(next(&store, 30), (false, at(now)));
    // Four days on, all but the new ones go, the last of the old ones too.
    let later = START + 4 * DAY;
    post(&store, later);
    assert_eq!(kept(&conn), [(at(later), at(later))]);
    assert_eq!(noted(&conn, "event_trimmed"), at(now));
    assert_eq!(next(&store, at(now) - 1), (true, at(later)));
    assert_eq!(next(&store, at(now)), (false, at(later)));
}

#[test]
fn an_older_store_without_events_is_brought_up_to_date_as_well() {
    // None yet, and none any more.
    for (events, last) in [(0, 0), (7, 7)] {
        let dir = TempDir::new(&format!("numbers-none-{events}"));
        let conn = of_version_12(&dir, events, events);
        let store = Store::open_existing(&dir.file("s.db")).unwrap();
        assert_eq!(noted(&conn, "event_trimmed"), last);
        assert_eq!(noted(&conn, "event_kept"), 0);
        assert_eq!(store.newest_event().unwrap(), last);
        assert!(store.next_events(0, 1).unwrap().events.is_empty());
        let first = post(&store, 0);
        assert_eq!(first, last + 1);
        assert_eq!(next(&store, last), (false, first));
    }
}

/// A server of version 12 that has the store open goes on as it was: it numbers
/// one after the last, and trims by the numbers. What is written down is kept
/// right all the same.
#[test]
fn a_program_of_version_12_leaves_what_is_noted_right() {
    let dir = TempDir::new("numbers-both");
    let old = of_version_12(&dir, 100, 0);
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let ours = post(&store, START + HOUR);
    old.execute_batch(
        "INSERT INTO event (account, time, frame) VALUES (1, 1800000000000000, x'');
         UPDATE event SET frame = x'00' WHERE seq = last_insert_rowid();
         DELETE FROM event WHERE seq <= 64;",
    )
    .unwrap();
    assert_eq!(store.newest_event().unwrap(), ours + 1);
    assert_eq!(noted(&old, "event_trimmed"), 64);
    assert_eq!(noted(&old, "event_kept"), 100 + 1 + 1 - 64);
    assert_eq!(next(&store, 63), (true, 65));
    assert_eq!(next(&store, 64), (false, 65));
    assert_eq!(post(&store, START), ours + 2);
}

/// The log as a plain list, with the rules on top of it.
struct Model {
    /// The number and the time of every event there ever was.
    all: Vec<(i64, i64)>,
    /// How many of them, from the front, are gone.
    gone: usize,
}

impl Model {
    /// One more event.
    fn add(&mut self, now: u64) {
        let (last, newest) = *self.all.last().unwrap();
        let carried = newest > at(now) && newest - at(now) <= at(5 * MINUTE);
        let number = if now <= MOST {
            at(now).max(last + 1)
        } else {
            last + 1
        };
        let time = if carried { newest } else { at(now) };
        self.all.push((number, time));
    }

    /// What a commit clears away.
    fn trim(&mut self, now: u64) {
        let kept = &self.all[self.gone..];
        let is_old = |time: i64| time < at(now.saturating_sub(3 * DAY));
        let is_ahead = |time: i64| time > at(now + 3 * DAY);
        let mut old = 0;
        while old < kept.len() {
            // The event itself, or the first after a run that is far ahead.
            let look = kept[old..].iter().take(1025);
            let by = look.clone().position(|&(_, time)| !is_ahead(time));
            match by {
                Some(by) if is_old(kept[old + by].1) => old += by.max(1),
                _ => break,
            }
        }
        let over = kept.len().saturating_sub(MAX_EVENTS_KEPT as usize);
        self.gone += old.max(over).min(64);
    }
}

/// Thousands of events with a clock that does as it likes: the log is what the
/// plain list says, and a reader at any number is told that it missed something
/// exactly when an event after that number is gone.
#[test]
fn the_log_is_a_plain_list_whatever_the_clock_does() {
    let mut rng = Rng::new(0x006e_756d_6265_7273);
    // How often each thing worth trying came up.
    let (mut by_age, mut by_count, mut by_run) = (0, 0, 0);
    let (mut told, mut gaps) = (0, 0);
    for round in 0..8 {
        let dir = TempDir::new(&format!("numbers-model-{round}"));
        let store = made(&dir);
        let mut conn = Connection::open(dir.file("s.db")).unwrap();
        let mut now = START;
        let is_full = round == 7;
        if is_full {
            // Nearly as many as are kept, with gaps, at an ordinary time.
            let tx = conn.transaction().unwrap();
            for n in 1..=MAX_EVENTS_KEPT - 20 {
                let number = at(START) + 1_000 * n;
                tx.prepare_cached(
                    "INSERT INTO event (seq, account, time, frame) VALUES (?1, 1, ?1, x'')",
                )
                .unwrap()
                .execute([number])
                .unwrap();
            }
            tx.commit().unwrap();
            now = START + HOUR;
        }
        let mut model = Model {
            all: kept(&conn),
            gone: 0,
        };
        for step in 0..if is_full { 60 } else { 300 } {
            let clock = match rng.below(if is_full { 20 } else { 40 }) {
                // Set back, by minutes and by days, or not set at all.
                0 => now - rng.below(10) * MINUTE,
                1 => now - rng.below(9) * DAY,
                2 => rng.below(2 * DAY),
                // Ahead, for this one event.
                3 => now + rng.below(10) * MINUTE,
                4 | 5 if !is_full => now + 300 * DAY + rng.below(DAY),
                6 if step > 200 => MOST + rng.below(3),
                // Nothing was written for a while.
                7..=10 if !is_full => {
                    now += rng.below(3) * DAY;
                    now
                }
                _ => {
                    now += rng.below(5 * MINUTE);
                    now
                }
            };
            // The revisions run out where the numbers do, and only a commit
            // has one.
            let before = model.gone;
            if rng.below(4) == 0 || clock > now + DAY {
                let number = identity(&store, clock);
                model.add(clock);
                assert_eq!(number, model.all.last().unwrap().0);
            } else {
                let number = post(&store, clock);
                model.add(clock);
                assert_eq!(number, model.all.last().unwrap().0);
                model.trim(clock);
            }
            let left = &model.all[model.gone..];
            let trimmed = model.all[..model.gone]
                .last()
                .map_or(0, |(number, _)| *number);
            if model.gone > before {
                *(if is_full { &mut by_count } else { &mut by_age }) += 1;
                let went = &model.all[before..model.gone];
                by_run += i32::from(went.iter().any(|(_, time)| *time > at(clock + 3 * DAY)));
            }
            assert!(kept(&conn) == left, "round {round}, step {step}");
            assert_eq!(noted(&conn, "event_kept"), at(left.len() as u64));
            assert_eq!(noted(&conn, "event_trimmed"), trimmed);
            for _ in 0..4 {
                // At an event, beside one, or at the edge of what is gone.
                let near = match rng.below(3) {
                    0 => trimmed,
                    1 => left[0].0,
                    _ => model.all[rng.below(model.all.len() as u64) as usize].0,
                };
                let cursor = near + at(rng.below(3)) - 1;
                let is_after = |(number, _): &&(i64, i64)| *number > cursor;
                let next = store.next_events(cursor, usize::MAX).unwrap();
                let heard: Vec<i64> = next.events.iter().map(|(seq, _)| *seq).collect();
                let there: Vec<i64> = left.iter().filter(is_after).map(|(n, _)| *n).collect();
                assert_eq!(heard, there[..there.len().min(64)], "after {cursor}");
                if let Some(first) = heard.first() {
                    let missed = model.all[..model.gone].iter().any(|one| is_after(&one));
                    assert_eq!(next.missed, missed, "after {cursor}");
                    told += i32::from(missed);
                    gaps += i32::from(!missed && *first > cursor + 1);
                }
            }
        }
    }
    let seen = (by_age, by_count, by_run, told, gaps);
    assert!(by_age > 100 && by_count > 20 && by_run > 20, "{seen:?}");
    assert!(told > 500 && gaps > 500, "{seen:?}");
}
