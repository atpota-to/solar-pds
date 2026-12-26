//! What is shown of the battery and the panel: from figures to words.
//!
//! [`read`] asks the store once for all that a page needs, and everything else here
//! works from what it found. So the words can be tried with figures made by hand, and
//! without a server.
//!
//! All of it is for the owner of the box and nobody else: when the sun shines on a panel
//! says where it stands. Whoever calls anything here has seen to that, but for the words
//! for a time, which every page has by UTC.
//!
//! The bar, the column and the place itself are not drawn yet.

use super::html::Html;
use solarpds_store::Store;
use solarpds_store::readings::{DAY, HOUR, LastReading, PowerSum};

/// The time of a page, and what there was in the store for it.
pub(super) struct Now {
    /// The time by the clock of this machine, in microseconds since 1970.
    pub micros: u64,
    /// The newest reading. `None`: nothing was ever read, or it is not to be shown.
    pub last: Option<LastReading>,
    /// By the hour, the newest first: see [`Span`].
    pub hours: Vec<PowerSum>,
    /// By the day, the newest first: see [`Span`].
    pub days: Vec<PowerSum>,
}

impl Now {
    /// The time and nothing else, as it is for everybody but the owner.
    pub(super) fn at(micros: u64) -> Now {
        Now {
            micros,
            last: None,
            hours: Vec::new(),
            days: Vec::new(),
        }
    }

    /// How far the clock on the owner's wall is ahead of UTC, in seconds, if the readings
    /// came with that.
    pub(super) fn zone(&self) -> Option<i32> {
        self.last.as_ref().and_then(|last| last.reading.zone)
    }

    /// What a clock on the wall shows that is so far ahead of UTC, as [`PowerSum::at`]
    /// has its times.
    pub(super) fn wall(&self, zone: Option<i32>) -> i64 {
        let secs = i64::try_from(self.micros / 1_000_000).unwrap_or(i64::MAX);
        secs.saturating_add(zone.unwrap_or(0).into())
    }
}

/// How much of what is kept a page needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the place that needs a week is not there yet")
)]
pub(super) enum Span {
    /// Nothing, for whoever is not the owner.
    None,
    /// The hours of today, for the bar and the column. What came in and went out today
    /// is what they come to, so the day is not read.
    Today,
    /// The hours of two days, with the one that it is now, and the last seven days, with
    /// today.
    Week,
}

/// Reads it. By the owner's own clock, if the readings came with its zone.
pub(super) fn read(store: &Store, micros: u64, span: Span) -> Result<Now, solarpds_store::Error> {
    let mut now = Now::at(micros);
    if span == Span::None {
        return Ok(now);
    }
    now.last = store.last_reading()?;
    if now.last.is_none() {
        // No reading, so no hours of any.
        return Ok(now);
    }
    let wall = now.wall(now.zone());
    let (hour, today) = (wall - wall.rem_euclid(HOUR), wall - wall.rem_euclid(DAY));
    if span == Span::Today {
        now.hours = store.power_sums(false, today, today + DAY)?;
    } else {
        now.hours = store.power_sums(false, hour - 2 * DAY, hour + HOUR)?;
        now.days = store.power_sums(true, today - 6 * DAY, today + DAY)?;
    }
    Ok(now)
}

/// Writes how full the battery is into the bar at the top, and when that was read.
/// Nothing without a battery.
pub(super) fn bar(_html: &mut Html, _now: &Now) {}

/// Writes the column at the side: today's sun, and the last reading.
pub(super) fn side(_html: &mut Html, _now: &Now) {}

/// Writes all there is to say of it, between the head and the foot of the place.
#[expect(dead_code, reason = "the place is not there yet")]
pub(super) fn place(_html: &mut Html, _now: &Now) {}

/// A time on a wall in full, which the parts below are taken from:
/// `Sat, 26 Dec 2026 13:42:05 GMT`. One before 1970 is the start of it.
fn written(at: i64) -> String {
    let mut date = Vec::new();
    solarpds_http::http_date(u64::try_from(at).unwrap_or(0), &mut date);
    String::from_utf8_lossy(&date).into_owned()
}

/// The day of a time on a wall: `Sat 26 Dec`.
pub(super) fn day(at: i64) -> String {
    let date = written(at);
    let part = |from: usize, to: usize| date.get(from..to).unwrap_or_default();
    let number = part(5, 7).trim_start_matches('0');
    format!("{} {number} {}", part(0, 3), part(8, 11))
}

/// The time of day of a time on a wall: `13:42`.
pub(super) fn clock(at: i64) -> String {
    written(at).get(17..22).unwrap_or_default().to_owned()
}

/// What the clock is called that a time is by: `UTC`, `UTC+1`, `UTC-3:30`.
pub(super) fn zone_name(zone: Option<i32>) -> String {
    let zone = zone.unwrap_or(0);
    if zone == 0 {
        return "UTC".into();
    }
    let sign = if zone > 0 { '+' } else { '-' };
    let minutes = zone.unsigned_abs() / 60;
    match minutes % 60 {
        0 => format!("UTC{sign}{}", minutes / 60),
        rest => format!("UTC{sign}{}:{rest:02}", minutes / 60),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solarpds_store::readings::Reading;

    /// Saturday 26 December 2026, 13:42 by UTC.
    const NOW: i64 = 1_798_292_520;

    #[test]
    fn a_time_is_said_as_people_say_one() {
        assert_eq!(
            (day(NOW), clock(NOW)),
            ("Sat 26 Dec".into(), "13:42".into())
        );
        assert_eq!(day(0), "Thu 1 Jan");
        assert_eq!((day(-1), clock(-1)), ("Thu 1 Jan".into(), "00:00".into()));
        for (zone, name) in [
            (None, "UTC"),
            (Some(0), "UTC"),
            (Some(3_600), "UTC+1"),
            (Some(-28_800), "UTC-8"),
            (Some(20_700), "UTC+5:45"),
            (Some(-12_600), "UTC-3:30"),
        ] {
            assert_eq!(zone_name(zone), name);
        }
    }

    #[test]
    fn a_page_reads_no_more_than_it_shows_and_nothing_for_who_is_not_the_owner() {
        let dir = std::env::temp_dir().join(format!("solarpds-{}-page-power", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("s.db")).unwrap();
        let at = |secs: i64| u64::try_from(secs * 1_000_000).unwrap();
        let before = read(&store, at(NOW), Span::Week).unwrap();
        assert!(before.last.is_none() && before.hours.is_empty() && before.zone().is_none());

        // Ten days of readings, one for each half hour, by a clock ten hours ahead: where
        // that hangs it is 23:42.
        let reading = Reading {
            battery: Some(65),
            sun: Some(2_000),
            zone: Some(36_000),
            measured_secs: Some(1_800),
            ..Reading::default()
        };
        for n in (0..480).rev() {
            store.keep_reading(&reading, at(NOW - n * 1_800)).unwrap();
        }
        let now = |span| read(&store, at(NOW), span).unwrap();
        let none = now(Span::None);
        assert!(none.last.is_none() && none.hours.is_empty() && none.days.is_empty());

        let wall = NOW + 36_000;
        let midnight = wall - wall.rem_euclid(DAY);
        let today = now(Span::Today);
        assert_eq!(today.wall(today.zone()), wall);
        assert_eq!(today.last.unwrap().at_micros, at(NOW));
        assert_eq!(today.hours.len(), 24);
        assert_eq!(today.hours.first().unwrap().at, midnight + 23 * HOUR);
        assert_eq!(today.hours.last().unwrap().at, midnight);
        assert!(today.days.is_empty());

        let week = now(Span::Week);
        assert_eq!((week.hours.len(), week.days.len()), (49, 7));
        assert_eq!(week.hours.first().unwrap().at, midnight + 23 * HOUR);
        assert_eq!(week.days.first().unwrap().at, midnight);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
