//! What is shown of the battery and the panel: from figures to words.
//!
//! [`read`] asks the store once for all that a page needs, and everything else here
//! works from what it found. So the words can be tried with figures made by hand, and
//! without a server.
//!
//! All of it is for the owner of the box and nobody else: when the sun shines on a panel
//! says where it stands. Whoever calls anything here has seen to that, but for [`bar`] and
//! [`charge`], since how full the battery is everybody is told, and for [`tell`], which
//! other pages have their figures and their times from too.
//!
//! Nothing is shown for what is not known. What was never reported is left out with its
//! heading, an hour without a reading is not one without sun, and an old reading says how
//! it was and not how long the battery will last.

use super::html::{Html, typed};
use super::places::{Place, owners};
use crate::oauth::{Call, Office};
use crate::respond::Response;
use Said::{
    Ago, AgoShort, Bytes, Clock, ClockAndSeconds, Day, DayAndClock, For, Hour, Memory, Number,
    Tenths, Text, Watts, Whole, Zone,
};
use solarpds_store::readings::{
    DAY, Flow, HOUR, LastReading, PowerSum, Reading, last_fall, tenths,
};
use solarpds_store::{Power, Store};
use std::path::Path;

/// From when on a reading is old, in seconds: as long as the store takes a reading that
/// does not say to speak for. A reader that comes every quarter of an hour may miss a turn.
const OLD_SECS: i64 = 40 * 60;

/// How much later than the clock a reading may be, in seconds, and still be of just now:
/// clocks are put right by a little at a time.
const SAME_SECS: i64 = 60;

/// What has to come in over an hour for it to be one of sun, in thousandths of a watt.
const SHINES: u32 = 500;

/// Shows it.
pub(in crate::oauth) fn power(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let place_of = (Place::Power, Span::Week);
    owners(
        office,
        call,
        body,
        place_of,
        "Power",
        &|html, store, now, again| {
            place(html, now, store.path(), again);
            Ok(())
        },
    )
}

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

    /// When the hour began that it is now, by the clock on the owner's wall.
    fn hour(&self) -> i64 {
        let wall = self.wall(self.zone());
        wall - wall.rem_euclid(HOUR)
    }

    /// When today began.
    fn today(&self) -> i64 {
        let wall = self.wall(self.zone());
        wall - wall.rem_euclid(DAY)
    }
}

/// How much of what is kept a page needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Span {
    /// Nothing, for whoever is not the owner.
    None,
    /// The hours of today up to now, for the column. What came in and went
    /// out today is what they come to, so the day is not read.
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
    // An hour that is still to come may be there, from a clock that was ahead. It is of
    // today on no page.
    let (hour, today) = (now.hour(), now.today());
    if span == Span::Today {
        now.hours = store.power_sums(false, today, hour + HOUR)?;
    } else {
        now.hours = store.power_sums(false, hour - 2 * DAY, hour + HOUR)?;
        now.days = store.power_sums(true, today - 6 * DAY, today + DAY)?;
    }
    Ok(now)
}

/// How full the battery is, as everybody is told it, and how many seconds ago that was
/// read. One that is a moment later than now is of now.
pub(super) fn charge(power: &Power, micros: u64) -> Option<(u8, i64)> {
    let (battery, read) = power.charge(micros)?;
    let secs = micros.saturating_sub(read) / 1_000_000;
    Some((battery, i64::try_from(secs).unwrap_or(i64::MAX)))
}

/// Writes how full the battery is into the bar at the top, for everybody, and when that
/// was read if it is not of now. Nothing if nobody is told.
pub(super) fn bar(html: &mut Html, power: &Power, micros: u64) {
    let Some((battery, age)) = charge(power, micros) else {
        return;
    };
    meter(html, battery);
    let percent = Number(battery.into());
    if age > OLD_SECS {
        let says = "<span>battery was \u{1}%, \u{1}</span>";
        tell(html, says, &[percent, AgoShort(age)]);
    } else {
        tell(html, "<span>battery \u{1}%</span>", &[percent]);
    }
}

/// Writes the column at the side: today's sun, and the last reading.
pub(super) fn side(html: &mut Html, now: &Now) {
    let Some(last) = Last::of(now) else { return };
    let reading = last.reading;
    html.put("<aside>");

    let today = now.today();
    let (hours, _) = split(&now.hours, today);
    let (sun, draw) = together(hours);
    if sun.secs > 0 || draw.secs > 0 {
        html.put("<h2>Today</h2>");
    }
    if sun.secs > 0 {
        cells(html, 24, &|n| {
            let at = today + n * HOUR;
            if at == now.hour() {
                return "<b></b>";
            }
            match hours.iter().find(|hour| hour.at == at) {
                Some(hour) if hour.sun.mean() >= Some(SHINES) => "<u></u>",
                _ => "<i></i>",
            }
        });
        html.put(
            "<p class=\"r\" aria-hidden=\"true\"><b>00</b><b>06</b><b>12</b><b>18</b><b>24</b></p>",
        );
        row(html, ["Sun in", "", WH], watt_hours(sun));
    }
    if draw.secs > 0 {
        row(html, ["Drawn", "", WH], watt_hours(draw));
    }

    let is_old = last.is_old();
    html.put(match (reading.battery, is_old) {
        (None, false) => "<h2>Now</h2>",
        (None, true) => "<h2>Last reading</h2>",
        (Some(_), false) => "<h2>Battery</h2>",
        (Some(_), true) => "<h2>Battery then</h2>",
    });
    if let Some(battery) = reading.battery {
        let percent = battery.into();
        tell(html, "<p><b class=\"n\">\u{1}%</b>", &[Number(percent)]);
        if let Some(holds) = reading.capacity.map(u64::from) {
            tell(
                html,
                " <code>\u{1}\u{a0}Wh of \u{1}</code>",
                &[Whole(holds * percent / 100), Number(holds / 1_000)],
            );
        }
        html.put("</p>");
        meter(html, battery);
    }
    let when = if (-SAME_SECS..DAY).contains(&last.age) {
        AgoShort(last.age)
    } else {
        DayAndClock(last.at)
    };
    row(html, ["Read", "", ""], when);
    let then = if is_old { " then" } else { "" };
    for (what, watts) in [("Sun in", reading.sun), ("Draw", reading.draw)] {
        if let Some(watts) = watts {
            row(html, [what, then, "\u{a0}W"], Watts(watts.into()));
        }
    }
    html.put("</aside>");
}

/// Writes all there is to say of it, between the head and the foot of the place. The form
/// that reads the page again goes after the first few sentences, and `again` writes that.
/// `store` is where the store is, for the line that gives a first reading.
fn place(html: &mut Html, now: &Now, store: &Path, again: &dyn Fn(&mut Html)) {
    let Some(last) = Last::of(now) else {
        html.put("<p>Nobody has told this server what it draws, or how full a battery is. A small program can, every five minutes or so. To try it by hand:</p>");
        typed(html, "power", Some(store)).put(" <span>--draw</span> &lt;watts&gt;</pre><p>Or <code>--battery &lt;percent&gt;</code>, or <code>--sun &lt;watts&gt;</code>, or all of them in one line. Everybody can then see how full the battery is. The rest is for you.</p><p>In this program&#39;s repository, <code>docs/power.md</code> has the lines for a smart plug and for a laptop&#39;s own battery, and <code>docs/battery.md</code> a helper for an Anker SOLIX station.</p>");
        again(html);
        return;
    };
    if last.is_old() {
        was(html, &last);
    } else {
        is(html, now, &last);
    }
    again(html);
    hours(html, now);
    days(html, now);
}

/// Says how it is, by a reading of just now, and how long the battery would last.
fn is(html: &mut Html, now: &Now, last: &Last<'_>) {
    let Reading {
        battery, sun, draw, ..
    } = *last.reading;
    match battery {
        Some(battery) => tell(html, "<p>Battery \u{1}%, read ", &[Number(battery.into())]),
        None => _ = html.put("<p>Read "),
    }
    tell(html, "\u{1}.", &[Ago(last.age)]);
    if let Some(sun) = sun {
        let says = " \u{1}\u{a0}W comes in from the sun";
        tell(html, says, &[Watts(sun.into())]);
    }
    if let Some(draw) = draw {
        // What a battery says goes out leaves out what it uses itself.
        let says = if sun.is_some() {
            " and about \u{1}\u{a0}W is drawn"
        } else {
            " About \u{1}\u{a0}W is drawn"
        };
        tell(html, says, &[Watts(draw.into())]);
    }
    if sun.is_some() || draw.is_some() {
        html.put(".");
    }
    if battery == Some(100) && sun.is_some() {
        html.put(" It is full. A full station may say that nothing comes in.");
    }
    html.put("</p>");

    // Not from what the battery holds and what is drawn, which leaves out what it uses
    // itself: from how it fell in the last night, or in the last few hours if that was
    // faster and goes on.
    let (_, over) = split(&now.hours, now.hour());
    let Some(battery @ 1..) = battery else {
        return;
    };
    let Some(fall) = last_fall(over, battery) else {
        return;
    };
    let rate = i64::from(fall.points) * 1_000 * HOUR / (fall.to - fall.from).max(1);
    tell(
        html,
        "<p>It fell by \u{1}% an hour between \u{1} and \u{1}",
        &[
            Tenths(rate.unsigned_abs()),
            Clock(fall.from),
            Clock(fall.to),
        ],
    );
    if fall.to < now.today() {
        // Else it reads as if it had been in the last night.
        tell(html, " on \u{1}", &[Day(fall.to)]);
    }
    html.put(". At that rate");
    if sun.is_some() && fall.dark {
        html.put(", and with nothing coming in,");
    }
    let hours = (fall.lasts(battery) - last.age) / HOUR;
    html.put(" it would be empty in ");
    match hours.unsigned_abs() {
        _ if hours < 1 => _ = html.put("less than an hour"),
        1 => _ = html.put("about an hour"),
        hours @ 2..=72 => tell(html, "about \u{1} hours", &[Number(hours)]),
        hours => tell(html, "about \u{1} days", &[Number(hours / 24)]),
    }
    html.put(".</p>");
}

/// Says how it was, by a reading that is too old to say how it is, or later than now.
fn was(html: &mut Html, last: &Last<'_>) {
    html.put("<p class=\"care\"><strong>The last reading is ");
    let later = last.age < 0;
    if later {
        let says = "from \u{1}, which is later than this server&#39;s clock.";
        // With its day: it may be years later.
        tell(html, says, &[DayAndClock(last.at)]);
    } else {
        tell(html, "\u{1} old.", &[For(last.age)]);
    }
    html.put("</strong>");
    if let Some(battery) = last.reading.battery {
        let says = " The battery was at \u{1}% then.";
        tell(html, says, &[Number(battery.into())]);
    }
    html.put(" How it is now is not known. ").put(if later {
        "One of the two clocks is wrong, or was.</p>"
    } else {
        "If the helper reads it, <code>systemctl status solarpds-battery</code> says whether it still runs.</p>"
    });
}

/// Writes the last 24 hours, the one it is now among them, as a drawing and as a table.
fn hours(html: &mut Html, now: &Now) {
    // With the ones without a reading, which are as the store has one where nothing was
    // measured.
    let mut hours = Vec::new();
    for n in 0..24 {
        let at = now.hour() - n * HOUR;
        let kept = now.hours.iter().find(|hour| hour.at == at);
        let empty = PowerSum {
            at,
            ..PowerSum::default()
        };
        hours.push(*kept.unwrap_or(&empty));
    }
    let columns = columns(&hours);
    let [sun, draw, battery] = columns;
    if !(sun || draw || battery) {
        return;
    }
    html.put("<h2>The last 24 hours</h2>");

    let (mut top, mut when) = (0, 0);
    for hour in &hours {
        let most = hour.sun.mean().max(hour.draw.mean()).unwrap_or(0);
        // The first of them, if there are two.
        if most >= top {
            (top, when) = (most, hour.at);
        }
    }
    if top > 0 {
        drawing(html, &hours, columns, top.into());
    }
    html.put("<p class=\"soft\">");
    if top > 0 {
        if sun && draw {
            html.put("The bars are sun in, the line is draw. ");
        }
        tell(
            html,
            "The top is \u{1}\u{a0}W, in the hour from \u{1}. ",
            &[Tenths(top.into()), Clock(when)],
        );
    }
    // The one that it is now may have begun a moment ago, and is not missing yet.
    let over = hours.iter().skip(1);
    match over.map(|hour| u64::from(is_empty(hour))).sum() {
        0 => {}
        1 => _ = html.put("1 hour has no reading. "),
        missing => tell(html, "\u{1} hours have no reading. ", &[Number(missing)]),
    }
    tell(
        html,
        "Hours by \u{1}.</p><details><summary>Hour by hour</summary>",
        &[Zone(now.zone())],
    );
    table(html, &hours, columns, None);
    html.put("</table></details>");
}

/// Draws what came in as bars and what went out as a line, for the hours that a table
/// under it has as well. `top` is the highest figure in them, and not 0.
fn drawing(html: &mut Html, hours: &[PowerSum], [sun, draw, _]: [bool; 3], top: u64) {
    let height = |flow: Flow| Some(100 - 96 * u64::from(flow.mean()?) / top);
    let across = || (0..).step_by(20).zip(hours.iter().rev());
    html.put("<svg viewBox=\"0 -2 480 104\" width=\"100%\" role=\"img\" aria-label=\"")
        .put(match (sun, draw) {
            (true, true) => "Sun in and draw",
            (true, false) => "Sun in",
            _ => "Draw",
        })
        .put(" in each of the last 24 hours. The figures are in the table under it.\">");
    if sun {
        html.put("<path fill=\"#ffd21f\" stroke=\"currentColor\" d=\"");
        for (x, hour) in across() {
            if let Some(y @ ..100) = height(hour.sun) {
                let bar = "M\u{1} 100V\u{1}h18V100";
                tell(html, bar, &[Number(x + 1), Number(y)]);
            }
        }
        html.put("\"/>");
    }
    if draw {
        html.put("<path fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" d=\"");
        let mut goes_on = false;
        for (x, hour) in across() {
            let y = height(hour.draw);
            if let Some(y) = y {
                // From where the hour before it ended, if that is known.
                if goes_on {
                    tell(html, "V\u{1}h20", &[Number(y)]);
                } else {
                    tell(html, "M\u{1} \u{1}h20", &[Number(x), Number(y)]);
                }
            }
            goes_on = y.is_some();
        }
        html.put("\"/>");
    }
    html.put("<path stroke=\"currentColor\" d=\"M0 100h480\"/></svg><p class=\"r\" aria-hidden=\"true\">");
    let first = hours.last().map_or(0, |hour| hour.at);
    for n in 0..5 {
        tell(html, "<b>\u{1}</b>", &[Hour(first + n * 6 * HOUR)]);
    }
    html.put("</p>");
}

/// Writes the last seven days as a table, as far as there are readings.
fn days(html: &mut Html, now: &Now) {
    let columns = columns(&now.days);
    let [sun, draw, battery] = columns;
    let Some(first) = now.days.first().filter(|_| sun || draw || battery) else {
        return;
    };
    html.put("<h2>The last seven days</h2>");
    table(html, &now.days, columns, Some(now.today()));
    if now.days.len() > 1 && (sun || draw) {
        html.put("<tr><td><b>Together</b>");
        let (all_sun, all_draw) = together(&now.days);
        for (there, all) in [(sun, all_sun), (draw, all_draw)] {
            if there {
                tell(html, "<td><b>\u{1}\u{a0}Wh</b>", &[watt_hours(all)]);
            }
        }
        if battery {
            html.put("<td>");
        }
    }
    let zone = now.zone();
    tell(
        html,
        "</table><p class=\"soft\">Days by \u{1}",
        &[Zone(zone)],
    );
    if zone.is_none() {
        html.put(", since the readings came without a zone");
    }
    html.put(".");
    if first.at == now.today() {
        html.put(" The first is not over.");
    }
    if sun && draw && battery {
        html.put(" Sun in and drawn need not add up: a battery uses some itself.");
    }
    html.put("</p>");
}

/// Writes a table of hours, or of days if it is given when today began, and leaves its
/// end to whoever may have another row for it.
fn table(html: &mut Html, rows: &[PowerSum], columns: [bool; 3], today: Option<i64>) {
    let [sun, draw, battery] = columns;
    html.put("<table><thead><tr><th>");
    html.put(if today.is_some() { "Day" } else { "Hour" });
    let drawn = if today.is_some() {
        "<th>Drawn"
    } else {
        "<th>Draw"
    };
    for (there, head) in [(sun, "<th>Sun in"), (draw, drawn), (battery, "<th>Battery")] {
        if there {
            html.put(head);
        }
    }
    html.put("</thead>");
    for row in rows {
        let when = today.map_or(Hour(row.at), |_| Day(row.at));
        tell(html, "<tr><td>\u{1}", &[when]);
        for (there, flow) in [(sun, row.sun), (draw, row.draw)] {
            if !there {
                continue;
            }
            match (flow.mean(), today) {
                (None, _) => _ = html.put("<td>no reading"),
                (Some(mean), None) => tell(html, "<td>\u{1}\u{a0}W", &[Tenths(mean.into())]),
                (Some(_), Some(today)) => {
                    tell(html, "<td>\u{1}\u{a0}Wh", &[watt_hours(flow)]);
                    let hours = u64::from(flow.secs) / 3_600;
                    if row.at < today && hours < 23 {
                        let says = ", \u{1}\u{a0}h measured";
                        tell(html, says, &[Number(hours.max(1))]);
                    }
                }
            }
        }
        if battery {
            match (row.low.zip(row.high), row.battery, today) {
                (Some((low, high)), _, Some(_)) if low < high => {
                    let says = "<td>\u{1} to \u{1}%";
                    tell(html, says, &[Number(low.into()), Number(high.into())]);
                }
                (_, Some(battery), _) => tell(html, "<td>\u{1}%", &[Number(battery.into())]),
                _ => _ = html.put("<td>no reading"),
            }
        }
    }
}

/// The newest reading, and how old it is.
struct Last<'a> {
    /// What was read.
    reading: &'a Reading,
    /// When, by the clock on the wall.
    at: i64,
    /// How many seconds ago. Less than none if it is later than now: one of two clocks is
    /// wrong, or was.
    age: i64,
}

impl Last<'_> {
    /// The newest reading there is, if there is one.
    fn of(now: &Now) -> Option<Last<'_>> {
        let last = now.last.as_ref()?;
        let secs = i64::try_from(last.at_micros / 1_000_000).unwrap_or(i64::MAX);
        let age = now.wall(None).saturating_sub(secs);
        Some(Last {
            reading: &last.reading,
            at: now.wall(now.zone()).saturating_sub(age),
            age,
        })
    }

    /// Whether it says how it was and not how it is.
    fn is_old(&self) -> bool {
        !(-SAME_SECS..=OLD_SECS).contains(&self.age)
    }
}

/// Which columns a table of these has: the sun, the draw and the battery, each if it is
/// known of any of them.
fn columns(rows: &[PowerSum]) -> [bool; 3] {
    [
        rows.iter().any(|row| row.sun.secs > 0),
        rows.iter().any(|row| row.draw.secs > 0),
        rows.iter().any(|row| row.battery.is_some()),
    ]
}

/// Whether nothing is known of it.
fn is_empty(row: &PowerSum) -> bool {
    columns(std::slice::from_ref(row)) == [false; 3]
}

/// What came in and what went out in all of these.
fn together(rows: &[PowerSum]) -> (Flow, Flow) {
    rows.iter()
        .fold((Flow::default(), Flow::default()), |(sun, draw), row| {
            (sun.and(row.sun), draw.and(row.draw))
        })
}

/// Those that began at `at` or later, and those before them. The newest is first.
fn split(rows: &[PowerSum], at: i64) -> (&[PowerSum], &[PowerSum]) {
    rows.split_at_checked(rows.partition_point(|row| row.at >= at))
        .unwrap_or_default()
}

/// Writes a row of cells, which a screen reader leaves out: the words beside them say
/// it. The style sheet fills `b` with ink and `u` with yellow, and `i` is empty.
fn cells(html: &mut Html, count: i64, cell: &dyn Fn(i64) -> &'static str) {
    html.put("<span class=\"m\" aria-hidden=\"true\">");
    for n in 0..count {
        html.put(cell(n));
    }
    html.put("</span>");
}

/// Writes how full the battery is as twenty cells.
fn meter(html: &mut Html, percent: u8) {
    let full = (i64::from(percent) + 2) / 5;
    cells(html, 20, &|n| if n < full { "<b></b>" } else { "<i></i>" });
}

/// Writes a line of the column: what it is, whether that is of an old reading, and its
/// figure across from it, with its unit.
fn row(html: &mut Html, [what, then, unit]: [&str; 3], figure: Said<'_>) {
    tell(
        html,
        "<p class=\"r\"><span>\u{1}\u{1}</span> <b>\u{1}\u{1}</b></p>",
        &[Text(what), Text(then), figure, Text(unit)],
    );
}

/// What stands after watt-hours, on one line with them.
const WH: &str = "\u{a0}Wh";

/// What came in or went out, in whole watt-hours.
fn watt_hours(flow: Flow) -> Said<'static> {
    Whole(flow.mwh().unwrap_or(0))
}

/// Something that goes in at a mark, and how it is said there. Times are as a clock on the
/// wall has them, in seconds, and [`For`] and what is ago in seconds as well.
#[derive(Clone, Copy)]
pub(super) enum Said<'a> {
    /// As it stands.
    Text(&'a str),
    /// A whole number.
    Number(u64),
    /// Thousandths, as the nearest whole number.
    Whole(u64),
    /// Thousandths, with one digit after the point.
    Tenths(u64),
    /// Thousandths of a watt, of one moment, which is no better than to a whole one. But a
    /// small board draws less than one: below ten it is to a tenth, if there is any.
    Watts(u64),
    /// `Sat 26 Dec`, on one line.
    Day(i64),
    /// `13:42`.
    Clock(i64),
    /// `Sat 26 Dec, 13:42`.
    DayAndClock(i64),
    /// `13:42:05`.
    ClockAndSeconds(i64),
    /// `13`.
    Hour(i64),
    /// What the clock is called that is so far ahead of UTC: `UTC`, `UTC+1`, `UTC-3:30`.
    Zone(Option<i32>),
    /// Bytes, in millions of them: `212 MB`.
    Bytes(u64),
    /// Memory, in units of 1,024 bytes, as boards are sold by it: `7.9 GB` of 1,073,741,824
    /// bytes each, or `432 MB` if it is less than one.
    Memory(u64),
    /// `5 hours`.
    For(i64),
    /// `5 hours ago`.
    Ago(i64),
    /// `5 h ago`.
    AgoShort(i64),
}

impl Said<'_> {
    /// The words for it.
    fn words(self) -> String {
        match self {
            Text(text) => text.into(),
            Number(number) => number.to_string(),
            Whole(thousandths) => (thousandths.saturating_add(500) / 1_000).to_string(),
            Tenths(thousandths) => tenths(thousandths),
            Watts(thousandths @ ..10_000) => {
                let watts = tenths(thousandths);
                watts.strip_suffix(".0").unwrap_or(&watts).into()
            }
            Watts(thousandths) => Whole(thousandths).words(),
            Day(at) => day(&written(at)),
            Clock(at) => part(&written(at), 17, 22).into(),
            DayAndClock(at) => {
                let date = written(at);
                format!("{}, {}", day(&date), part(&date, 17, 22))
            }
            Hour(at) => part(&written(at), 17, 19).into(),
            Zone(zone) => zone_name(zone.unwrap_or(0)),
            ClockAndSeconds(at) => part(&written(at), 17, 25).into(),
            Bytes(bytes) => match bytes.saturating_add(500_000) / 1_000_000 {
                0 if bytes > 0 => "under 1\u{a0}MB".into(),
                n => format!("{n}\u{a0}MB"),
            },
            Memory(kib) => match kib.saturating_add(512) / 1_024 {
                mib @ ..1_024 => format!("{mib}\u{a0}MB"),
                _ => tenths(kib.saturating_mul(1_000) / 1_048_576) + "\u{a0}GB",
            },
            For(secs) => lasting(secs, false),
            Ago(..60) => "just now".into(),
            Ago(secs) => lasting(secs, false) + " ago",
            AgoShort(..60) => "just now".into(),
            AgoShort(secs) => lasting(secs, true) + " ago",
        }
    }
}

/// Writes markup with one of these wherever it has the character U+0001, as
/// [`Html::fill`] does with text. The words are made here and nowhere else, so that a
/// sentence with three figures is one call.
pub(super) fn tell(html: &mut Html, markup: &'static str, values: &[Said<'_>]) {
    html.each(markup, values.len(), &|html, n| {
        if let Some(value) = values.get(n) {
            html.say(&value.words());
        }
    });
}

/// How long that is, in words or, if it is to be `short`, in signs.
fn lasting(secs: i64, short: bool) -> String {
    let (n, sign, word) = match secs {
        ..60 => return "less than a minute".into(),
        60..7_200 => (secs / 60, "min", "minute"),
        7_200..172_800 => (secs / 3_600, "h", "hour"),
        _ => (secs / 86_400, "d", "day"),
    };
    if short {
        return format!("{n}\u{a0}{sign}");
    }
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {word}{s}")
}

/// A time on a wall in full, which the parts are taken from:
/// `Sat, 26 Dec 2026 13:42:05 GMT`. One before 1970 is the start of it.
fn written(at: i64) -> String {
    let mut date = Vec::new();
    solarpds_http::http_date(u64::try_from(at).unwrap_or(0), &mut date);
    String::from_utf8_lossy(&date).into_owned()
}

/// A part of a time that is written in full.
fn part(date: &str, from: usize, to: usize) -> &str {
    date.get(from..to).unwrap_or_default()
}

/// The day of a time that is written in full.
fn day(date: &str) -> String {
    let number = part(date, 5, 7).trim_start_matches('0');
    format!(
        "{}\u{a0}{number}\u{a0}{}",
        part(date, 0, 3),
        part(date, 8, 11)
    )
}

/// What the clock is called that is so many seconds ahead of UTC.
fn zone_name(zone: i32) -> String {
    let minutes = zone.unsigned_abs() / 60;
    let (hours, rest) = (minutes / 60, minutes % 60);
    let mut name = "UTC".to_owned();
    if minutes > 0 {
        name += if zone > 0 { "+" } else { "-" };
        name += &hours.to_string();
    }
    if rest > 0 {
        name += if rest < 10 { ":0" } else { ":" };
        name += &rest.to_string();
    }
    name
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
        let says = |at| DayAndClock(at).words().replace('\u{a0}', "_");
        assert_eq!(says(NOW), "Sat_26_Dec, 13:42");
        assert_eq!(says(0), "Thu_1_Jan, 00:00");
        assert_eq!(says(-1), "Thu_1_Jan, 00:00");
        for (zone, name) in [
            (None, "UTC"),
            (Some(0), "UTC"),
            (Some(3_600), "UTC+1"),
            (Some(-28_800), "UTC-8"),
            (Some(20_700), "UTC+5:45"),
            (Some(-12_600), "UTC-3:30"),
            (Some(300), "UTC+0:05"),
        ] {
            assert_eq!(Zone(zone).words(), name);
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

    /// A made-up week, on Saturday 26 December at 13:42 by the clock on the wall: a battery
    /// of 288 Wh, a panel and a small board. By the hour from the one it is now: the last
    /// charge that was read in it, and what came in and what went out, each as what twelve
    /// readings of whole watts come to.
    const HOURS: [(u8, u64, u64); 25] = [
        (65, 179, 32),
        (61, 332, 50),
        (53, 315, 48),
        (47, 263, 50),
        (41, 176, 51),
        (39, 57, 46),
        (40, 0, 50),
        (42, 0, 51),
        (44, 0, 47),
        (46, 0, 47),
        (48, 0, 50),
        (51, 0, 46),
        (53, 0, 43),
        (55, 0, 52),
        (57, 0, 50),
        (59, 0, 51),
        (62, 0, 53),
        (64, 0, 44),
        (66, 0, 53),
        (68, 0, 49),
        (71, 0, 45),
        (73, 12, 53),
        (75, 109, 48),
        (73, 197, 48),
        (70, 274, 51),
    ];
    /// The same by the day: the least and the most charge, and what came in and went out.
    const DAYS: [(u8, u8, u64, u64); 7] = [
        (39, 65, 1_322, 663),
        (44, 75, 1_659, 1_157),
        (38, 79, 2_014, 1_155),
        (21, 73, 2_392, 1_149),
        (39, 65, 932, 1_159),
        (42, 82, 1_948, 1_154),
        (45, 79, 1_735, 1_140),
    ];

    /// So many watts for each five minutes of so many seconds.
    fn flow(watts: u64, secs: u32) -> Flow {
        Flow {
            energy: watts * 300_000,
            secs,
        }
    }

    /// The week, as it is read for the owner.
    fn week() -> Now {
        let (hour, today) = (NOW - NOW % HOUR, NOW - NOW % DAY);
        let hours = HOURS.iter().zip((0..).step_by(3_600));
        let days = DAYS.iter().zip((0..).step_by(86_400));
        Now {
            micros: u64::try_from(NOW).unwrap() * 1_000_000,
            last: Some(LastReading {
                at_micros: u64::try_from(NOW - 130).unwrap() * 1_000_000,
                reading: Reading {
                    battery: Some(65),
                    sun: Some(27_000),
                    draw: Some(5_000),
                    capacity: Some(288_000),
                    zone: Some(0),
                    measured_secs: None,
                },
            }),
            hours: hours
                .map(|(&(battery, sun, draw), before)| PowerSum {
                    at: hour - before,
                    battery: Some(battery),
                    low: Some(battery),
                    high: Some(battery),
                    sun: flow(sun, if before == 0 { 2_100 } else { 3_600 }),
                    draw: flow(draw, if before == 0 { 2_100 } else { 3_600 }),
                })
                .collect(),
            days: days
                .map(|(&(low, high, sun, draw), before)| PowerSum {
                    at: today - before,
                    battery: Some(low),
                    low: Some(low),
                    high: Some(high),
                    sun: flow(sun, if before == 0 { 48_900 } else { 86_400 }),
                    draw: flow(draw, if before == 0 { 48_900 } else { 86_400 }),
                })
                .collect(),
        }
    }

    impl Now {
        /// The same with another newest reading, made so many seconds ago.
        fn reading(mut self, age: i64, change: impl Fn(&mut Reading)) -> Now {
            let last = self.last.as_mut().unwrap();
            last.at_micros = u64::try_from(NOW - age).unwrap() * 1_000_000;
            change(&mut last.reading);
            self
        }

        /// The same with other hours and days.
        fn sums(mut self, change: impl Fn(&mut PowerSum)) -> Now {
            self.hours.iter_mut().chain(&mut self.days).for_each(change);
            self
        }
    }

    /// The markup of the bar, the place and the column.
    fn drawn(now: &Now) -> [String; 3] {
        let [mut top, mut main, mut aside] = [Html::new(), Html::new(), Html::new()];
        let battery = now.last.as_ref().and_then(|last| {
            let percent = last.reading.battery?;
            Some((percent, last.at_micros))
        });
        let power = Power {
            state: solarpds_store::PowerState::Awake,
            retry_after: None,
            since_micros: 0,
            set_this_boot: false,
            battery,
        };
        bar(&mut top, &power, now.micros);
        place(&mut main, now, Path::new("/s.db"), &|html| {
            html.put("<hr>[again]");
        });
        side(&mut aside, now);
        [top, main, aside].map(|html| html.text().to_owned())
    }

    /// What is to be read of it: a space for each tag, and none twice.
    fn words(now: &Now) -> [String; 3] {
        drawn(now).map(|markup| {
            let text = markup.split('<').map(|part| {
                let (_, text) = part.split_once('>').unwrap_or(("", part));
                text
            });
            let text = text.collect::<Vec<_>>().join(" ").replace('\u{a0}', "_");
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        })
    }

    /// The first few sentences of the place.
    fn sentences(now: &Now) -> String {
        let [_, main, _] = words(now);
        main.split_once(" [again]").unwrap().0.to_owned()
    }

    #[test]
    fn a_week_of_a_battery_and_a_panel_is_said_in_words_and_figures() {
        let [bar, main, side] = words(&week());
        assert_eq!(bar, "battery 65%");
        assert_eq!(
            main,
            "Battery 65%, read 2 minutes ago. 27_W comes in from the sun and about 5_W is drawn. \
             It fell by 2.2% an hour between 18:00 and 08:00. At that rate, and with \
             nothing coming in, it would be empty in about 29 hours. [again] \
             The last 24 hours 14 20 02 08 14 The bars are sun in, the line is draw. The top is \
             27.7_W, in the hour from 12:00. Hours by UTC. \
             Hour by hour Hour Sun in Draw Battery 13 25.6_W 4.6_W 65% 12 27.7_W 4.2_W 61% \
             11 26.3_W 4.0_W 53% 10 21.9_W 4.2_W 47% 09 14.7_W 4.3_W 41% 08 4.8_W 3.8_W 39% \
             07 0.0_W 4.2_W 40% 06 0.0_W 4.3_W 42% 05 0.0_W 3.9_W 44% 04 0.0_W 3.9_W 46% \
             03 0.0_W 4.2_W 48% 02 0.0_W 3.8_W 51% 01 0.0_W 3.6_W 53% 00 0.0_W 4.3_W 55% \
             23 0.0_W 4.2_W 57% 22 0.0_W 4.3_W 59% 21 0.0_W 4.4_W 62% 20 0.0_W 3.7_W 64% \
             19 0.0_W 4.4_W 66% 18 0.0_W 4.1_W 68% 17 0.0_W 3.8_W 71% 16 1.0_W 4.4_W 73% \
             15 9.1_W 4.0_W 75% 14 16.4_W 4.0_W 73% \
             The last seven days Day Sun in Drawn Battery Sat_26_Dec 110_Wh 55_Wh 39 to 65% \
             Fri_25_Dec 138_Wh 96_Wh 44 to 75% Thu_24_Dec 168_Wh 96_Wh 38 to 79% \
             Wed_23_Dec 199_Wh 96_Wh 21 to 73% Tue_22_Dec 78_Wh 97_Wh 39 to 65% \
             Mon_21_Dec 162_Wh 96_Wh 42 to 82% Sun_20_Dec 145_Wh 95_Wh 45 to 79% \
             Together 1000_Wh 631_Wh Days by UTC. The first is not over. Sun in and drawn need \
             not add up: a battery uses some itself."
        );
        assert_eq!(
            side,
            "Today 00 06 12 18 24 Sun in 110_Wh Drawn 55_Wh Battery 65% 187_Wh of 288 \
             Read 2_min ago Sun in 27_W Draw 5_W"
        );
    }

    #[test]
    fn the_drawing_and_the_cells_show_the_hours_that_the_table_has() {
        let [bar, main, side] = drawn(&week());
        let hours = "M1 100V44h18V100M21 100V69h18V100M41 100V97h18V100M361 100V84h18V100\
                     M381 100V50h18V100M401 100V24h18V100M421 100V9h18V100M441 100V4h18V100\
                     M461 100V12h18V100";
        assert!(main.contains(&format!("d=\"{hours}\"")), "{main}");
        assert!(main.contains("d=\"M0 87h20V87h20V85h20V87h20V86h20"));
        assert_eq!(main.matches("<path").count(), 3);
        let full = "<b></b>".repeat(13) + &"<i></i>".repeat(7) + "</span>";
        assert!(bar.contains(&full) && side.contains(&full));
        // Eight dark hours, five of sun, and the one it is now.
        let day = "<i></i>".repeat(8) + &"<u></u>".repeat(5) + "<b></b>" + &"<i></i>".repeat(10);
        assert!(side.contains(&format!("{day}</span>")), "{side}");

        // The line breaks off where nothing is known, and the bar is not there.
        let mut gap = week();
        let known = gap
            .hours
            .iter_mut()
            .filter(|hour| (2..5).contains(&(hour.at % DAY / HOUR)));
        known.for_each(|hour| (hour.sun, hour.draw, hour.battery) = Default::default());
        let [_, main, _] = drawn(&gap);
        assert!(main.contains("V88h20M300 87h20"), "{main}");
        let [_, main, _] = words(&gap);
        assert!(main.contains(" 3 hours have no reading. Hours by UTC."));
        assert!(main.contains("04 no reading no reading no reading 03 no"));
        // A gap ends the fall as well.
        assert!(
            main.contains("fell by 2.2% an hour between 17:00 and 02:00."),
            "{main}"
        );
    }

    #[test]
    fn an_old_reading_says_how_it_was_and_not_how_it_is() {
        let old = "How it is now is not known. If the helper reads it, systemctl status \
                   solarpds-battery says whether it still runs.";
        // A clock at 40 minutes, and one that is a minute behind, are let pass.
        for age in [-60, 0, 59, 2_400] {
            let now = week().reading(age, |_| {});
            assert!(sentences(&now).starts_with("Battery 65%, read "), "{age}");
            let [bar, _, side] = words(&now);
            assert!(!bar.contains("was") && !side.contains("then"), "{age}");
        }
        for (age, says, bar, read) in [
            (
                2_401,
                "is 40 minutes old.",
                "battery was 65%, 40_min ago",
                "40_min ago",
            ),
            (
                18_060,
                "is 5 hours old.",
                "battery was 65%, 5_h ago",
                "5_h ago",
            ),
            (
                259_200,
                "is 3 days old.",
                // By then nobody is told it but the owner, at the side.
                "",
                "Wed_23_Dec, 13:42",
            ),
        ] {
            let now = week().reading(age, |_| {});
            let expected = format!("The last reading {says} The battery was at 65% then. {old}");
            assert_eq!(sentences(&now), expected);
            let [top, _, side] = words(&now);
            assert_eq!(top, bar);
            let last = format!(
                "Battery then 65% 187_Wh of 288 Read {read} Sun in then 27_W Draw then 5_W"
            );
            assert!(side.ends_with(&last), "{side}");
        }

        let now = week().reading(-61, |_| {});
        assert_eq!(
            sentences(&now),
            "The last reading is from Sat_26_Dec, 13:43, which is later than this \
             server&#39;s clock. The battery was at 65% then. How it is now is not known. One of \
             the two clocks is wrong, or was."
        );
        let [bar, _, side] = words(&now);
        assert_eq!(bar, "");
        assert!(
            side.contains("Read Sat_26_Dec, 13:43 Sun in then"),
            "{side}"
        );
    }

    #[test]
    fn what_was_never_reported_is_left_out_with_its_heading() {
        // A plug in the wall tells what is drawn and nothing else.
        let plug = week()
            .reading(130, |read| (read.battery, read.sun) = (None, None))
            .sums(|sum| {
                (sum.battery, sum.low, sum.high) = (None, None, None);
                sum.sun = Flow::default();
            });
        let [bar, main, side] = words(&plug);
        assert_eq!(bar, "");
        assert!(main.starts_with("Read 2 minutes ago. About 5_W is drawn. [again] The last"));
        assert!(main.contains(" 14 The top is 4.6_W, in the hour from 13:00. Hours by UTC."));
        assert!(main.contains("Hour Draw 13 4.6_W 12 4.2_W"));
        assert!(main.contains("Day Drawn Sat_26_Dec 55_Wh Fri_25_Dec 96_Wh"));
        assert!(main.contains("Together 631_Wh Days"));
        assert_eq!(side, "Today Drawn 55_Wh Now Read 2_min ago Draw 5_W");
        let [_, main, side] = drawn(&plug);
        assert!(main.contains("aria-label=\"Draw in each"));
        assert_eq!(main.matches("<path").count(), 2);
        assert!(!side.contains("class=\"m\""));

        // A panel alone.
        let panel = week()
            .reading(3_000, |read| (read.battery, read.draw) = (None, None))
            .sums(|sum| {
                (sum.battery, sum.low, sum.high) = (None, None, None);
                sum.draw = Flow::default();
            });
        let [_, main, side] = words(&panel);
        assert!(main.starts_with("The last reading is 50 minutes old. How it is now is not"));
        assert!(main.contains("Hour Sun in 13 25.6_W") && main.contains("Together 1000_Wh Days"));
        assert!(side.ends_with("Sun in 110_Wh Last reading Read 50_min ago Sun in then 27_W"));
        let panel = panel.reading(60, |_| {});
        assert_eq!(
            sentences(&panel),
            "Read 1 minute ago. 27_W comes in from the sun."
        );

        // A battery alone, by a clock that says no zone: a laptop's own.
        let alone = week()
            .reading(20, |read| {
                (read.sun, read.draw, read.capacity, read.zone) = Default::default();
            })
            .sums(|sum| (sum.sun, sum.draw) = Default::default());
        let [bar, main, side] = words(&alone);
        assert_eq!(bar, "battery 65%");
        assert!(main.starts_with(
            "Battery 65%, read just now. It fell by 2.1% an hour between 19:00 and 09:00. \
             At that rate it would be empty in about 31 hours. [again] The last 24 hours Hours \
             by UTC. Hour by hour Hour Battery 13 65% 12 61%"
        ));
        assert!(main.ends_with(
            "Sun_20_Dec 45 to 79% Days by UTC, since the readings came without a zone. The first \
             is not over."
        ));
        assert_eq!(side, "Battery 65% Read just now");
        assert!(!drawn(&alone).concat().contains("<svg"));
    }

    #[test]
    fn noughts_are_not_drawn_and_a_kettle_is_named_by_its_hour() {
        let noughts = week()
            .reading(130, |read| {
                (read.battery, read.sun, read.draw) = (Some(0), Some(0), Some(0));
            })
            .sums(|sum| {
                (sum.battery, sum.low, sum.high) = (Some(0), Some(0), Some(0));
                (sum.sun.energy, sum.draw.energy) = (0, 0);
            });
        let [bar, main, side] = words(&noughts);
        assert_eq!(bar, "battery 0%");
        assert!(main.starts_with(
            "Battery 0%, read 2 minutes ago. 0_W comes in from the sun and about 0_W is drawn. \
             [again] The last 24 hours Hours by UTC. Hour by hour"
        ));
        assert!(main.contains("Sat_26_Dec 0_Wh 0_Wh 0% Fri"), "{main}");
        assert!(side.contains("Battery 0% 0_Wh of 288 Read"));
        assert!(!drawn(&noughts).concat().contains("<svg"));

        let mut kettle = week();
        let hour = kettle
            .hours
            .iter_mut()
            .find(|hour| hour.battery == Some(40));
        hour.unwrap().draw = Flow {
            energy: 10_000_000 * 3_600,
            secs: 3_600,
        };
        let [_, main, _] = words(&kettle);
        assert!(main.contains("The top is 10000.0_W, in the hour from 07:00."));
        let [_, main, _] = drawn(&kettle);
        // Beside it no sun is high enough for a bar, and the rest of the line is flat.
        assert!(main.contains("stroke=\"currentColor\" d=\"\"/>"), "{main}");
        assert!(main.contains("d=\"M0 100h20V100h20") && main.contains("V100h20V4h20V100h20"));
    }

    #[test]
    fn how_long_it_lasts_is_said_in_hours_up_to_three_days() {
        // By so many hours of the night in which it fell by five points.
        let lasts = |battery, hours| {
            let mut now = week().reading(130, |read| read.battery = Some(battery));
            let hour = now.hour();
            now.hours = (0..=hours)
                .map(|n| PowerSum {
                    at: hour - (n + 1) * HOUR,
                    battery: Some(if n == hours { 95 } else { 90 }),
                    ..PowerSum::default()
                })
                .collect();
            let says = sentences(&now);
            let (_, says) = says.split_once("empty in ").unwrap_or(("", "never."));
            says.trim_end_matches('.').to_owned()
        };
        for (battery, hours, says) in [
            (2, 2, "less than an hour"),
            (4, 2, "about an hour"),
            (6, 2, "about 2 hours"),
            (70, 3, "about 41 hours"),
            (91, 4, "about 72 hours"),
            (92, 4, "about 3 days"),
            (100, 14, "about 11 days"),
            // An empty one, and one of which too little is known.
            (0, 2, "never"),
            (50, 1, "never"),
        ] {
            assert_eq!(lasts(battery, hours), says, "{battery} {hours}");
        }
        // The hour that it is now is not over, and says nothing yet.
        let mut now = week();
        let hour = now.hour();
        now.hours.truncate(3);
        for (n, sum) in now.hours.iter_mut().enumerate() {
            sum.sun = Flow::default();
            sum.battery = [Some(80), Some(90), Some(95)].get(n).copied().flatten();
        }
        assert_eq!(now.hours.first().unwrap().at, hour);
        assert!(!sentences(&now).contains("fell"));

        let full = week().reading(130, |read| (read.battery, read.sun) = (Some(100), Some(0)));
        assert_eq!(
            sentences(&full),
            "Battery 100%, read 2 minutes ago. 0_W comes in from the sun and about 5_W is drawn. \
             It is full. A full station may say that nothing comes in. It fell by 2.2% an hour \
             between 18:00 and 08:00. At that rate, and with nothing coming in, it would be empty \
             in about 45 hours."
        );
        let full = full.reading(130, |read| read.sun = None);
        assert!(!sentences(&full).contains("It is full."));
    }

    #[test]
    fn hours_and_days_are_those_of_the_wall_the_clock_hangs_on() {
        // Midnight by UTC-8, where it has just become Saturday.
        let midnight = NOW - NOW % DAY;
        let mut now = week().reading(130, |read| read.zone = Some(-28_800));
        now.micros = u64::try_from(midnight + 8 * HOUR).unwrap() * 1_000_000;
        now.last.as_mut().unwrap().at_micros = now.micros - 60_000_000;
        for hour in &mut now.hours {
            hour.at -= 13 * HOUR;
        }
        now.days.remove(0);
        let [_, main, side] = words(&now);
        assert!(main.contains(" 01 07 13 19 01 "), "{main}");
        assert!(main.contains("Hours by UTC-8.") && main.contains("Hour Sun in Draw Battery 00 "));
        // It ended to fall on the day before, which is said.
        let fell = "It fell by 2.2% an hour between 05:00 and 19:00 on Fri_25_Dec. At that rate";
        assert!(main.contains(fell), "{main}");
        // There is no day yet that is not over.
        assert!(main.contains(
            "Sun_20_Dec 145_Wh 95_Wh 45 to 79% Together 890_Wh 576_Wh Days by UTC-8. Sun in"
        ));
        assert!(
            side.starts_with("Today 00 06 12 18 24 Sun in 15_Wh Drawn 3_Wh Battery"),
            "{side}"
        );
        let [_, _, side] = drawn(&now);
        assert!(side.contains("aria-hidden=\"true\"><b></b><i></i>"));

        // Days that are not whole say so, but for the one that has an hour more, or one
        // less, as each year has.
        let mut now = week();
        for (day, hours) in now.days.iter_mut().zip([1, 25, 23, 22, 5, 0, 24]) {
            day.sun.secs = hours * 3_600;
            day.draw.secs = (hours * 3_600).saturating_sub(1);
        }
        let [_, main, _] = words(&now);
        for says in [
            "Sat_26_Dec 110_Wh 55_Wh 39",
            "Fri_25_Dec 138_Wh 96_Wh 44",
            "Thu_24_Dec 168_Wh 96_Wh, 22_h measured 38",
            "Wed_23_Dec 199_Wh, 22_h measured 96_Wh, 21_h measured 21",
            "Tue_22_Dec 78_Wh, 5_h measured 97_Wh, 4_h measured 39",
            "Mon_21_Dec no reading no reading 42",
            "Sun_20_Dec 145_Wh 95_Wh 45",
        ] {
            assert!(main.contains(says), "{says}: {main}");
        }
        now.days.truncate(1);
        now.days.first_mut().unwrap().at -= DAY;
        now.days.first_mut().unwrap().sun.secs = 600;
        let [_, main, _] = words(&now);
        assert!(
            main.contains("Fri_25_Dec 110_Wh, 1_h measured 55_Wh, 1_h measured"),
            "{main}"
        );
        assert!(!main.contains("Together"));
    }

    #[test]
    fn where_nothing_is_known_there_is_no_table_of_nothing() {
        // The very first reading: over what time it is the mean is not known.
        let mut now = week().reading(0, |read| {
            (read.battery, read.sun, read.capacity) = Default::default();
        });
        now.hours.truncate(1);
        now.days.truncate(1);
        let now = now.sums(|sum| {
            *sum = PowerSum {
                at: sum.at,
                ..PowerSum::default()
            }
        });
        let [bar, main, side] = words(&now);
        assert_eq!(bar, "");
        assert_eq!(main, "Read just now. About 5_W is drawn. [again]");
        assert_eq!(side, "Now Read just now Draw 5_W");

        // Nothing for two days, and something before.
        let mut now = week().reading(3 * DAY, |_| {});
        now.hours.clear();
        now.days.drain(..3);
        let [_, main, side] = words(&now);
        assert!(
            !main.contains("24 hours") && !main.contains("not over"),
            "{main}"
        );
        let days = "[again] The last seven days Day Sun in Drawn Battery Wed_23_Dec 199_Wh";
        assert!(main.contains(days));
        assert!(side.starts_with("Battery then"));

        // One that began a while ago.
        let mut now = week();
        now.hours.truncate(3);
        now.hours.remove(1);
        let [_, main, _] = words(&now);
        assert!(main.contains(" 22 hours have no reading. "));
        let mut now = week();
        now.hours.remove(1);
        let [_, main, _] = words(&now);
        assert!(main.contains(" 1 hour has no reading. "));
        // The hour that has just begun is not missing yet.
        let mut now = week();
        now.hours.remove(0);
        let [_, main, _] = words(&now);
        assert!(!main.contains("no reading. "), "{main}");

        // Nothing ever. The line does nothing if it is sent as it stands.
        let [bar, main, side] = drawn(&Now::at(week().micros));
        assert!(bar.is_empty() && side.is_empty());
        assert!(main.starts_with("<p>Nobody has told this server what it draws"));
        assert!(main.contains("<pre>solarpds power /s.db <span>--draw</span> &lt;watts&gt;</pre>"));
        assert!(main.contains("In this program&#39;s repository, <code>docs/power.md</code> has"));
        assert!(main.ends_with("station.</p><hr>[again]"));
    }

    #[test]
    fn a_small_draw_is_said_to_a_tenth_of_a_watt() {
        for (sun, draw, says) in [
            (3_400, 420, "3.4_W comes in from the sun and about 0.4_W"),
            (9_949, 9_951, "9.9_W comes in from the sun and about 10_W"),
            (12_600, 49, "13_W comes in from the sun and about 0_W"),
        ] {
            let now = week().reading(130, |read| {
                (read.sun, read.draw) = (Some(sun), Some(draw));
            });
            let [_, main, side] = words(&now);
            assert!(main.contains(&format!("{says} is drawn.")), "{main}");
            let of = |at: usize| says.split(' ').nth(at).unwrap();
            let both = format!("Sun in {} Draw {}", of(0), of(8));
            assert!(side.ends_with(&both), "{side}");
        }
    }

    /// A grey day, with more drawn than by night.
    #[test]
    fn a_battery_that_falls_by_day_is_not_said_to_last_as_long_as_by_night() {
        let mut now = week().reading(130, |read| {
            (read.battery, read.sun) = (Some(29), Some(1_500))
        });
        for (hour, battery) in now.hours.iter_mut().zip([29, 30, 36, 41, 47]) {
            hour.battery = Some(battery);
            hour.sun = flow(18, 3_600);
        }
        assert!(sentences(&now).ends_with(
            "It fell by 5.5% an hour between 11:00 and 13:00. At that rate it would be empty in \
             about 5 hours."
        ));
        // Then the sun comes out, and it fills up. What fell this morning is no way to say
        // how long it lasts.
        let now = now.reading(130, |read| {
            (read.battery, read.sun) = (Some(33), Some(60_000))
        });
        assert!(sentences(&now).ends_with(
            "It fell by 2.2% an hour between 18:00 and 08:00. At that rate, and with nothing \
             coming in, it would be empty in about 14 hours."
        ));
    }

    /// The hours that a clock had that was ahead stay where they are when it is put right.
    #[test]
    fn hours_that_are_still_to_come_are_not_of_today_on_any_page() {
        let name = format!("solarpds-{}-page-to-come", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("s.db")).unwrap();
        let at = |secs: i64| u64::try_from(secs * 1_000_000).unwrap();
        let reading = Reading {
            sun: Some(10_000),
            draw: Some(5_000),
            measured_secs: Some(1_800),
            ..Reading::default()
        };
        // From four hours ahead, and then right. The first after that counts no time.
        for secs in [4 * HOUR, 5 * HOUR, 0, 1_800] {
            store.keep_reading(&reading, at(NOW + secs)).unwrap();
        }
        for span in [Span::Today, Span::Week] {
            let mut html = Html::new();
            side(&mut html, &read(&store, at(NOW + 1_800), span).unwrap());
            let says = "<b>5\u{a0}Wh</b>";
            assert!(html.text().contains(says), "{span:?}: {}", html.text());
            assert_eq!(html.text().matches("<u></u>").count(), 1, "{span:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
