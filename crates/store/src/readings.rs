//! What is read of the battery and the panel, and whose box this is.
//!
//! Something beside the server, such as a small program that listens to a power
//! station, gives a reading every few minutes, and `solarpds power` keeps it here:
//! the newest one, beside the [power state](crate::PowerState), and what all of them
//! come to by the hour and by the day. Nothing acts on them. How full
//! the battery is, [everybody is told](crate::Power::charge). The rest is for the owner of
//! the box to look at, who is one of the accounts, named by [`Store::set_owner`]: when the
//! sun shines on a panel says where it stands, so nobody else is shown it.
//!
//! Hours and days are those of the clock on the wall, by the zone that the readings
//! come with. A time on the wall is written as the seconds since 1970 that a clock in
//! UTC would have to have passed to show it.
//!
//! What only works things out comes first, and what needs the store after it.

use crate::power::boot_id;
use crate::{Account, Error, Store, account_row};
use rusqlite::{ToSql, Transaction, TransactionBehavior};

/// How long an hour is, in seconds.
pub const HOUR: i64 = 3_600;
/// How long a day is, in seconds.
pub const DAY: i64 = 86_400;

/// The longest time that a reading speaks for if it does not say. A reader that comes
/// every quarter of an hour may miss a turn. After a longer silence nobody knows what
/// went on, and nothing is counted.
const MOST_SECS: i64 = 40 * 60;

/// How soon after the one before a reading comes too soon, in seconds, for
/// [`Store::just_read`].
const LEAST_SECS: u64 = 60;

/// How many hours are kept: five weeks.
const HOURS_KEPT: i64 = 840;
/// How many days are kept: ten years.
const DAYS_KEPT: i64 = 3_660;

/// What came in or went out over a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flow {
    /// The energy, in thousandths of a watt second.
    pub energy: u64,
    /// Over how many seconds it was measured. None is nothing known.
    pub secs: u32,
}

impl Flow {
    /// The energy in thousandths of a watt-hour, if any time was measured.
    pub fn mwh(self) -> Option<u64> {
        (self.secs > 0).then_some(self.energy / 3_600)
    }

    /// The mean over the time that was measured, in thousandths of a watt.
    pub fn mean(self) -> Option<u32> {
        let mean = self.energy.checked_div(self.secs.into())?;
        u32::try_from(mean).ok()
    }

    /// The two together.
    pub fn and(self, other: Flow) -> Flow {
        Flow {
            energy: self.energy.saturating_add(other.energy),
            secs: self.secs.saturating_add(other.secs),
        }
    }
}

/// What was read. Figures are the mean since the reading before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reading {
    /// The battery's charge, in percent.
    pub battery: Option<u8>,
    /// What comes in from the sun, in thousandths of a watt.
    pub sun: Option<u32>,
    /// What goes out, in thousandths of a watt.
    pub draw: Option<u32>,
    /// What the battery holds, in thousandths of a watt-hour. To keep a reading, 0 is to
    /// forget it, and `None` leaves it as it was.
    pub capacity: Option<u32>,
    /// How far the clock on the wall is ahead of UTC, in seconds. To keep a reading,
    /// `None` leaves it as it was.
    pub zone: Option<i32>,
    /// Over how many seconds the figures are the mean, if it is said: an hour at most.
    /// It is not kept, and `None` in a reading that comes out of the store.
    pub measured_secs: Option<u32>,
}

impl Reading {
    /// Whether there is a figure in it, and not only what goes with one.
    fn says_anything(&self) -> bool {
        self.battery.is_some() || self.sun.is_some() || self.draw.is_some()
    }
}

/// The newest reading, as it was kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastReading {
    /// When, in microseconds since the Unix epoch.
    pub at_micros: u64,
    /// What it said, with the capacity and the zone that stand.
    pub reading: Reading,
}

/// What the readings of an hour or a day come to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PowerSum {
    /// When it began, by the clock on the wall.
    pub at: i64,
    /// The last charge that was read in it, in percent.
    pub battery: Option<u8>,
    /// The least.
    pub low: Option<u8>,
    /// The most.
    pub high: Option<u8>,
    /// What came in from the sun.
    pub sun: Flow,
    /// What went out.
    pub draw: Flow,
}

/// Shares the time from `from` to `to` out over the hours, or the days, that it touches:
/// when each began and how many seconds of it. The last is the one that `to` is in, if
/// with no seconds.
fn shares(from: i64, to: i64, size: i64) -> impl Iterator<Item = (i64, u32)> {
    let first = from - from.rem_euclid(size);
    let last = to - to.rem_euclid(size);
    (0..=(last - first) / size).map(move |n| {
        let at = first + n * size;
        let secs = (at + size).min(to) - at.max(from);
        (at, u32::try_from(secs).unwrap_or(0))
    })
}

/// For how many seconds up to `now` a reading speaks: those it says it was measured
/// over, but none that the one before it spoke for, which was made at `was`. If it does
/// not say, for those since that one, if it is not long ago and the machine was not
/// started in between. `None`: the clock went back, and nothing of it goes into an hour
/// or a day.
fn speaks_for(measured: Option<u32>, was: Option<i64>, same_boot: bool, now: i64) -> Option<i64> {
    let since = was.map(|was| now - was);
    if since.is_some_and(|since| since < 0) {
        return None;
    }
    Some(match measured {
        Some(secs) => i64::from(secs).min(HOUR).min(since.unwrap_or(HOUR)),
        None => since
            .filter(|since| same_boot && *since <= MOST_SECS)
            .unwrap_or(0),
    })
}

/// How the battery fell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fall {
    /// When it began to, by the clock on the wall.
    pub from: i64,
    /// Until when.
    pub to: i64,
    /// By how many points of a hundred.
    pub points: u8,
    /// Whether nothing came in meanwhile.
    pub dark: bool,
}

/// By how many points it has to fall to say anything: a percentage is whole, so of five
/// points one may be wrong.
const LEAST_POINTS: u8 = 5;
/// The least number of hours that a fall is looked for in.
const LEAST_HOURS: usize = 2;
/// The most.
const MOST_HOURS: usize = 14;
/// The most that are looked at for how it falls just now. Whatever drew a lot for an hour is
/// forgotten after these.
const LATELY_HOURS: usize = 4;
/// Less than this, in thousandths of a watt, is nothing coming in.
const DARK: u32 = 500;

impl Fall {
    /// How it fell from the end of the oldest of these hours to that of the newest, which is
    /// first, if that is enough to say anything by, there is no gap in them and it rose in
    /// none.
    fn over(hours: &[PowerSum], dark: bool) -> Option<Fall> {
        let (last, first) = (hours.first()?, hours.last()?);
        let points = first.battery?.saturating_sub(last.battery?);
        let took = last.at - first.at;
        let is_whole = usize::try_from(took / HOUR).is_ok_and(|n| n + 1 == hours.len())
            && hours.is_sorted_by_key(|hour| hour.battery);
        (is_whole && hours.len() > LEAST_HOURS && points >= LEAST_POINTS).then_some(Fall {
            from: first.at + HOUR,
            to: last.at + HOUR,
            points,
            dark,
        })
    }

    /// In how many seconds a battery with this much left is empty at this rate.
    pub fn lasts(&self, battery: u8) -> i64 {
        (self.to - self.from) * i64::from(battery) / i64::from(self.points.max(1))
    }
}

/// How it falls, by whole hours that are over, the newest first: as in the last hours in
/// which nothing came in, or as in the last few of all, if that was faster. `battery` is
/// how full it is now.
///
/// By night only what is drawn counts, so that is the rate to go by for the next one. But
/// more may be drawn by day, and under a grey sky the little that comes in does not make up
/// for it. Once the battery is fuller again than those few hours left it, they say nothing
/// of what is to come.
pub fn last_fall(hours: &[PowerSum], battery: u8) -> Option<Fall> {
    let night = in_the_dark(hours)?;
    // Over as few hours as it takes to say anything.
    let lately = (LEAST_HOURS..=LATELY_HOURS).find_map(|n| Fall::over(hours.get(..=n)?, false));
    let is_faster = |fall: &Fall| fall.to > night.to && fall.lasts(100) < night.lasts(100);
    let goes_on = hours.first()?.battery >= Some(battery);
    let lately = lately.filter(|fall| goes_on && is_faster(fall));
    Some(lately.unwrap_or(night))
}

/// Looks for the last hours in which it fell while nothing came in.
fn in_the_dark(hours: &[PowerSum]) -> Option<Fall> {
    let mut end = 0;
    while end + 1 < hours.len() {
        let mut n = end;
        // hours[n] fell from what the hour before it ended with.
        while let (Some(this), Some(before)) = (hours.get(n), hours.get(n + 1)) {
            let dark = this.sun.mean().unwrap_or(0) < DARK;
            // A full station may say that nothing comes in though the sun shines, so an
            // hour that began full tells nothing.
            let fell = this
                .battery
                .zip(before.battery)
                .is_some_and(|(this, before)| this <= before && before < 100);
            if !(dark && fell && before.at == this.at - HOUR && n - end < MOST_HOURS) {
                break;
            }
            n += 1;
        }
        if let Some(fall) = Fall::over(hours.get(end..=n)?, true) {
            return Some(fall);
        }
        end = n.max(end + 1);
    }
    None
}

/// A whole number of digits and nothing else. Rust's own reader takes a sign as well.
fn whole(text: &str) -> Option<u32> {
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| digits)
}

/// A number with a point in it or without, in thousandths. No sign, no exponent, no `inf`
/// and no `nan`. Digits after the third behind the point are left out.
fn thousandths(text: &str, most: u32) -> Option<u32> {
    let (before, after) = text.split_once('.').unwrap_or((text, "0"));
    let (kept, rest) = after.split_at_checked(after.len().min(3))?;
    if !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let worth = match kept.len() {
        1 => 100,
        2 => 10,
        _ => 1,
    };
    let value = whole(before)?
        .checked_mul(1_000)?
        .checked_add(whole(kept)? * worth)?;
    (value <= most.checked_mul(1_000)?).then_some(value)
}

/// How far a clock on the wall is ahead of UTC, in seconds, as `date +%z` writes it:
/// `+0100`, `-0330`.
fn zone(text: &str) -> Option<i32> {
    let (sign, rest) = match text.split_at_checked(1)? {
        ("+", rest) => (1, rest),
        ("-", rest) => (-1, rest),
        _ => return None,
    };
    let both = whole(rest).filter(|_| rest.len() == 4)?;
    let (hours, minutes) = (both / 100, both % 100);
    let secs = i32::try_from(hours * 3_600 + minutes * 60).ok()?;
    (hours <= 14 && minutes < 60).then_some(sign * secs)
}

/// Thousandths as people read them, with one place after the point: `7.7`.
pub fn tenths(thousandths: u64) -> String {
    let tenths = thousandths.saturating_add(50) / 100;
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// Takes a flag of the command line that is a figure of a reading, or one of those that
/// go with it, and puts it in `reading`. `any` is set once there was a figure. `false`: it
/// is no such flag. An error says what the value should be.
pub fn flag(
    reading: &mut Reading,
    any: &mut bool,
    name: &str,
    value: Option<&str>,
) -> Result<bool, String> {
    let (most, such_as) = match name {
        "--battery" => (100, "a percentage from 0 to 100"),
        "--sun" | "--draw" => (10_000, "a number of watts from 0 to 10000, as 7.7 is"),
        "--for" => (3_600, "a number of seconds from 0 to 3600"),
        "--capacity" => (1_000_000, "a number of watt-hours, as 288 is"),
        "--zone" => (
            0,
            "how far a clock is from UTC, as +0100 is: `date +%z` says it",
        ),
        _ => return Ok(false),
    };
    let value = value.ok_or_else(|| format!("{name} needs {such_as}"))?;
    let found = match name {
        "--zone" => zone(value),
        _ => thousandths(value, most).and_then(|n| i32::try_from(n).ok()),
    };
    // Whole numbers only for these two, and a point at all is not one.
    let whole = matches!(name, "--battery" | "--for");
    let Some(found) = found.filter(|_| !whole || !value.contains('.')) else {
        return Err(format!("{value:?} is not {such_as}"));
    };
    let plain = u32::try_from(found).ok();
    match name {
        "--battery" => reading.battery = u8::try_from(found / 1_000).ok(),
        "--sun" => reading.sun = plain,
        "--draw" => reading.draw = plain,
        "--for" => reading.measured_secs = plain.map(|n| n / 1_000),
        "--capacity" => reading.capacity = plain,
        _ => reading.zone = Some(found),
    }
    *any |= matches!(name, "--battery" | "--sun" | "--draw");
    Ok(true)
}

/// Adds a share of a reading to its hour or its day. Where the row would come to have an
/// hour more in it than there is, it stays as it is: the clock went back. That hour more
/// is for the one that comes twice in autumn, and for its day.
const ADD: &str = "INSERT INTO power_sum AS p
    VALUES (?1, ?2, ?3, ?3, ?3, ifnull(?4 * ?6, 0), iif(?4 IS NULL, 0, ?6),
        ifnull(?5 * ?6, 0), iif(?5 IS NULL, 0, ?6))
    ON CONFLICT DO UPDATE SET battery = ifnull(excluded.battery, battery),
        low = min(ifnull(low, excluded.low), ifnull(excluded.low, low)),
        high = max(ifnull(high, excluded.high), ifnull(excluded.high, high)),
        sun = sun + excluded.sun, sun_secs = sun_secs + excluded.sun_secs,
        draw = draw + excluded.draw, draw_secs = draw_secs + excluded.draw_secs
    WHERE max(sun_secs, draw_secs) + ?6 <= ?7";

/// Drops the hours, or the days, beyond the newest ?2 of those that began before ?3.
const DROP_OLD: &str = "DELETE FROM power_sum WHERE day = ?1 AND at <=
    (SELECT at FROM power_sum WHERE day = ?1 AND at < ?3 ORDER BY at DESC LIMIT 1 OFFSET ?2)";

/// A number that the store has, if it is there and is one of these.
pub(crate) fn fit<T: TryFrom<i64>>(number: Option<i64>) -> Option<T> {
    number.and_then(|number| number.try_into().ok())
}

/// What came in or went out, from its two columns.
fn flow(energy: Option<i64>, secs: Option<i64>) -> Flow {
    Flow {
        energy: fit(energy).unwrap_or(0),
        secs: fit(secs).unwrap_or(0),
    }
}

impl Store {
    /// What a query gives whose columns are numbers and nothing else: `columns` of them for
    /// each row, one row after the other. All that is read here is read by this.
    fn numbers(
        &self,
        sql: &str,
        params: &[&dyn ToSql],
        columns: usize,
    ) -> Result<Vec<Option<i64>>, Error> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let mut rows = stmt.query(params)?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            for column in 0..columns {
                all.push(row.get(column)?);
            }
        }
        Ok(all)
    }

    /// Runs one that writes, and says how many rows it wrote or took away.
    fn run(&self, sql: &str, params: &[&dyn ToSql]) -> Result<usize, Error> {
        Ok(self.conn.prepare_cached(sql)?.execute(params)?)
    }

    /// Whether a reading was kept less than a minute ago. To be looked at before
    /// anything is written, by whoever takes readings from something it does not trust:
    /// each writes to the disk. One that is later than now, since the clock went back,
    /// does not count.
    pub fn just_read(&self, now_micros: u64) -> Result<bool, Error> {
        let last = self.last_reading()?;
        let since = last.and_then(|last| now_micros.checked_sub(last.at_micros));
        Ok(since.is_some_and(|since| since < LEAST_SECS * 1_000_000))
    }

    /// Keeps a reading, and adds it to its hour and its day.
    ///
    /// What it leaves out is not known, but for the capacity and the zone, which stay. So
    /// one thing alone may give them. With no figure in it, only those two are kept, and
    /// the newest reading stays.
    ///
    /// A server that runs on the store is told nothing, or it would wake each time: it
    /// looks when it is asked. It is taken while writes are closed as well.
    pub fn keep_reading(&self, reading: &Reading, now_micros: u64) -> Result<(), Error> {
        let now_micros =
            i64::try_from(now_micros).map_err(|_| Error::Corrupt("a time out of range"))?;
        let now = now_micros / 1_000_000;
        // Not by `ending`: a reading is not worth the room that is kept for a full disk.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let boot = boot_id();
        // First, so that there is a row. What it says of the reading is still of the one
        // before.
        self.run(
            "INSERT INTO power (id, state, since, capacity, zone)
             VALUES (1, 'awake', 0, nullif(?1, 0), ?2)
             ON CONFLICT DO UPDATE SET capacity = nullif(ifnull(?1, capacity), 0),
               zone = ifnull(?2, zone)",
            &[&reading.capacity, &reading.zone],
        )?;
        if !reading.says_anything() {
            return Ok(tx.commit()?);
        }
        let stands = self.numbers(
            "SELECT read / 1000000, read_boot = ?1, zone FROM power",
            &[&boot],
            3,
        )?;
        let &[was, same_boot, zone] = stands.as_slice() else {
            return Err(Error::Corrupt("the row of the power state is gone"));
        };
        let battery = reading.battery.map(|percent| percent.min(100));
        if let Some(secs) = speaks_for(reading.measured_secs, was, same_boot == Some(1), now) {
            let local = now + zone.unwrap_or(0);
            for (day, size, kept) in [(0, HOUR, HOURS_KEPT), (1, DAY, DAYS_KEPT)] {
                for (at, part) in shares(local - secs, local, size) {
                    // What the battery has now belongs to the hour that it is now.
                    let battery = battery.filter(|_| at + size > local);
                    self.run(
                        ADD,
                        &[
                            &day,
                            &at,
                            &battery,
                            &reading.sun,
                            &reading.draw,
                            &part,
                            &(size + HOUR),
                        ],
                    )?;
                }
                // By number and not by time, and none for what is later than tomorrow. So a
                // clock that was years behind takes nothing away, and one that was ahead a
                // true hour for each that there were readings in, but no day: there is room
                // for ten years of those.
                self.run(DROP_OLD, &[&day, &kept, &(local + DAY)])?;
            }
        }
        self.run(
            "UPDATE power SET battery = ?1, read = ?2, read_boot = ?3, sun = ?4, draw = ?5",
            &[&battery, &now_micros, &boot, &reading.sun, &reading.draw],
        )?;
        Ok(tx.commit()?)
    }

    /// The newest reading, if there was one.
    pub fn last_reading(&self) -> Result<Option<LastReading>, Error> {
        let kept = self.numbers(
            "SELECT read, battery, sun, draw, capacity, zone FROM power",
            &[],
            6,
        )?;
        let &[Some(read), battery, sun, draw, capacity, zone] = kept.as_slice() else {
            return Ok(None);
        };
        Ok(Some(LastReading {
            at_micros: read.try_into().unwrap_or(0),
            reading: Reading {
                battery: fit(battery),
                sun: fit(sun),
                draw: fit(draw),
                capacity: fit(capacity),
                zone: fit(zone),
                measured_secs: None,
            },
        }))
    }

    /// What the readings come to by the hour, or by the day if `days`, for those that
    /// began at `from` or later and before `to`, by the clock on the wall. The newest is
    /// first, and one without a reading is not there.
    pub fn power_sums(&self, days: bool, from: i64, to: i64) -> Result<Vec<PowerSum>, Error> {
        let kept = self.numbers(
            "SELECT at, battery, low, high, sun, sun_secs, draw, draw_secs FROM power_sum
             WHERE day = ?1 AND at >= ?2 AND at < ?3 ORDER BY at DESC",
            &[&days, &from, &to],
            8,
        )?;
        let mut sums = Vec::new();
        for row in kept.chunks_exact(8) {
            if let &[Some(at), battery, low, high, sun, sun_secs, draw, draw_secs] = row {
                sums.push(PowerSum {
                    at,
                    battery: fit(battery),
                    low: fit(low),
                    high: fit(high),
                    sun: flow(sun, sun_secs),
                    draw: flow(draw, draw_secs),
                });
            }
        }
        Ok(sums)
    }

    /// The account that is named as the owner of the box, if one is and it is still here.
    pub fn owner(&self) -> Result<Option<Account>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, did, commit_cid, rev, data_cid, handle FROM account
             WHERE id = (SELECT account FROM box_owner)",
        )?;
        let mut rows = stmt.query([])?;
        rows.next()?.map(account_row).transpose()
    }

    /// Names it in the place of whoever was, or nobody.
    pub fn set_owner(&self, account: Option<&Account>) -> Result<(), Error> {
        let Some(account) = account else {
            self.run("DELETE FROM box_owner", &[])?;
            return Ok(());
        };
        // By its row as it is by now: it may have been deleted since it was asked for.
        let named = self.run(
            "INSERT OR REPLACE INTO box_owner (id, account)
             SELECT 1, id FROM account WHERE id = ?1 AND status IS NOT 'deleted'",
            &[&account.id],
        )?;
        if named == 0 {
            return Err(Error::NoSuchAccount);
        }
        Ok(())
    }
}
