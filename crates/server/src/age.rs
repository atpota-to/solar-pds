//! How old somebody is, for an app that has to know it.
//!
//! The Bluesky app keeps a birth date with an account's preferences, and the
//! server tells apps only whether whoever has the account is over 13, 16 and
//! 18. That is worked out each time it is asked, as the reference does it: an
//! answer that was kept would be wrong from the next birthday on. No session
//! here may see the birth date or set it, since every one is an app password's
//! or an OAuth app's. `solarpds birth-date` does both, and the page of an
//! account's settings sets it.
//!
//! What another server worked out can come here with an account that moves. It
//! is kept, and given out where no birth date is kept: an app that is told
//! nothing may take a child for somebody who has not been asked yet. Where
//! there is a birth date, that counts and the copy does not.
//!
//! Everything here is told what day it is, and asks no clock.

use solarpds_drisl::{Key, Value};
use solarpds_lexicon::formats;
use solarpds_store::{Account, Store};
use std::fmt;

/// The kind of preference that holds the birth date. The reference shows it
/// only to a session opened with the account's password, never to an app
/// password's or an OAuth one, and every session here is one of those two.
pub const PERSONAL_DETAILS: &str = "app.bsky.actor.defs#personalDetailsPref";

/// The kind that says how old somebody is, which apps are given.
pub const DECLARED_AGE: &str = "app.bsky.actor.defs#declaredAgePref";

/// The birth date's field in [`PERSONAL_DETAILS`].
const BIRTH_DATE: &str = "birthDate";

/// The ages an app is told of, each with the field that says whether somebody
/// has reached it.
const AGES: [(u16, &str); 3] = [
    (13, "isOverAge13"),
    (16, "isOverAge16"),
    (18, "isOverAge18"),
];

/// The oldest that anybody is taken to be, in years. The longest that a person
/// is known to have lived is 122.
const OLDEST: u16 = 130;

/// A day of the calendar. Of two, the later is the greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    year: u16,
    month: u8,
    day: u8,
}

impl Day {
    /// A day written `yyyy-mm-dd`, if there is such a day.
    pub fn parse(text: &str) -> Option<Day> {
        let [y1, y2, y3, y4, b'-', m1, m2, b'-', d1, d2] = text.as_bytes() else {
            return None;
        };
        let digits = [y1, y2, y3, y4, m1, m2, d1, d2];
        if !digits.iter().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let two = |tens: &u8, ones: &u8| (tens - b'0') * 10 + (ones - b'0');
        let day = Day {
            year: u16::from(two(y1, y2)) * 100 + u16::from(two(y3, y4)),
            month: two(m1, m2),
            day: two(d1, d2),
        };
        (1..=day.days_in_month()).contains(&day.day).then_some(day)
    }

    /// The day it is, in UTC, at a time in microseconds since 1970.
    pub fn at(micros: u64) -> Option<Day> {
        Day::written(&solarpds_repo::datetime(micros))
    }

    /// The day a birth date names: the first part of a datetime, as it is
    /// written there. Apps write midnight in UTC.
    fn written(text: &str) -> Option<Day> {
        (text.len() == 10 || formats::datetime(text))
            .then(|| text.get(..10).and_then(Day::parse))
            .flatten()
    }

    /// How many days there are in this month, or none if it is no month.
    fn days_in_month(self) -> u8 {
        let leap = self.year.is_multiple_of(4)
            && (!self.year.is_multiple_of(100) || self.year.is_multiple_of(400));
        match self.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => 0,
        }
    }

    /// How old somebody who was born on this day is on another, in whole years,
    /// or `None` if they are not born by then. Who was born on 29 February is a
    /// year older on 1 March in a year without that day, as in the reference.
    pub fn age_on(self, today: Day) -> Option<u16> {
        let years = today.year.checked_sub(self.year)?;
        if (today.month, today.day) >= (self.month, self.day) {
            Some(years)
        } else {
            years.checked_sub(1)
        }
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Whether a preference is of this kind.
fn is(preference: &Value, kind: &str) -> bool {
    matches!(preference.get("$type"), Some(Value::Text(t)) if t == kind)
}

/// The birth date in a list of preferences. One that cannot be read counts as
/// none.
pub fn birth_date(preferences: &[Value]) -> Option<Day> {
    preferences
        .iter()
        .filter(|p| is(p, PERSONAL_DETAILS))
        .find_map(|p| match p.get(BIRTH_DATE) {
            Some(Value::Text(text)) => Day::written(text),
            _ => None,
        })
}

/// All in a list of preferences that has a birth date in it, whether or not that
/// can be read.
pub fn dated(preferences: &[Value]) -> Vec<Value> {
    preferences
        .iter()
        .filter(|p| is(p, PERSONAL_DETAILS) && p.get(BIRTH_DATE).is_some())
        .cloned()
        .collect()
}

/// How old whoever these preferences are of is said to be, as an app is told it
/// on a day; `today` is `None` where the clock does not say.
///
/// Worked out from the birth date if there is one. If that is after today, this
/// machine's clock is wrong, and nothing is said: that somebody is not yet 13
/// would be a guess. With no birth date it is what another server said, if one
/// did.
pub fn declared(preferences: &[Value], today: Option<Day>) -> Option<Value> {
    let Some(born) = birth_date(preferences) else {
        return preferences.iter().find(|p| is(p, DECLARED_AGE)).cloned();
    };
    let age = born.age_on(today?)?;
    let kind = (Key::from("$type"), Value::Text(DECLARED_AGE.into()));
    let ages = AGES.map(|(years, field)| (Key::from(field), Value::Bool(age >= years)));
    Some(Value::Map([kind].into_iter().chain(ages).collect()))
}

/// What an app reads in that: each age, and whether somebody has reached it.
pub fn reached(declared: &Value) -> [(u16, bool); 3] {
    AGES.map(|(years, field)| (years, declared.get(field) == Some(&Value::Bool(true))))
}

/// The preferences with this birth date in them, or with none.
///
/// What another server worked out goes: it was of the birth date before this,
/// and would come back into view if this one were taken out.
pub fn with_birth_date(preferences: Vec<Value>, born: Option<Day>) -> Vec<Value> {
    let mut kept: Vec<Value> = preferences
        .into_iter()
        .filter(|p| !is(p, PERSONAL_DETAILS) && !is(p, DECLARED_AGE))
        .collect();
    if let Some(born) = born {
        // As the Bluesky app writes it: midnight in UTC, to the millisecond.
        let midnight = format!("{born}T00:00:00.000Z");
        kept.push(Value::Map(
            [
                (Key::from("$type"), Value::Text(PERSONAL_DETAILS.into())),
                (Key::from(BIRTH_DATE), Value::Text(midnight)),
            ]
            .into_iter()
            .collect(),
        ));
    }
    kept
}

/// The preferences that are kept, as a list.
pub fn list(kept: Option<&[u8]>) -> Result<Vec<Value>, String> {
    match kept.map(Value::decode).transpose() {
        Ok(None) => Ok(Vec::new()),
        Ok(Some(Value::Array(items))) => Ok(items),
        Ok(Some(_)) => Err("the preferences kept are not a list".into()),
        Err(e) => Err(format!("the preferences kept: {e}")),
    }
}

/// The birth date somebody typed, if it can be one.
pub fn typed(text: &str, today: Day) -> Result<Day, String> {
    let born = Day::parse(text).ok_or_else(|| {
        format!("{text:?} is not a day: give the birth date as yyyy-mm-dd, such as 1990-05-17")
    })?;
    match born.age_on(today) {
        None => Err(format!(
            "{born} has not come yet: by this machine's clock it is {today}"
        )),
        Some(years) if years > OLDEST => Err(format!("{born} is {years} years ago")),
        Some(_) => Ok(born),
    }
}

/// Keeps this birth date with an account's preferences, in the place of the one there is, or
/// none. Says whether anything was changed: to take out what is not there changes nothing.
pub fn keep(
    store: &Store,
    account: &Account,
    born: Option<Day>,
) -> Result<bool, Box<dyn std::error::Error>> {
    let mut is_new = true;
    store.change_preferences(account, |kept| {
        let before = list(kept)?;
        let count = before.len();
        let after = with_birth_date(before, born);
        is_new = born.is_some() || after.len() != count;
        let mut bytes = Vec::new();
        if !Value::Array(after).encode(&mut bytes) {
            return Err(Box::<dyn std::error::Error>::from(
                "the preferences kept cannot be written",
            ));
        }
        Ok(bytes)
    })?;
    Ok(is_new)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    /// The day somebody wrote.
    fn day(text: &str) -> Day {
        Day::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    /// Preferences written as JSON.
    fn list(json: &str) -> Vec<Value> {
        match solarpds_drisl::from_json(json.as_bytes()).unwrap() {
            Value::Array(list) => list,
            other => panic!("{other:?}"),
        }
    }

    /// The preferences of somebody with this birth date, as an app writes it.
    fn born(at: &str) -> Vec<Value> {
        list(&format!(
            r#"[{{"$type":"{PERSONAL_DETAILS}","birthDate":"{at}"}}]"#
        ))
    }

    /// What an app is told of these on a day: over 13, 16 and 18.
    fn told(preferences: &[Value], today: &str) -> Option<[bool; 3]> {
        let declared = declared(preferences, Some(day(today)))?;
        assert_eq!(
            declared.get("$type"),
            Some(&Value::Text(DECLARED_AGE.into()))
        );
        Some(reached(&declared).map(|(_, is)| is))
    }

    #[test]
    fn somebody_is_a_year_older_from_their_birthday_on() {
        let kept = born("2010-05-17T00:00:00.000Z");
        for (today, over) in [
            ("2010-05-17", [false, false, false]),
            ("2023-05-16", [false, false, false]),
            ("2023-05-17", [true, false, false]),
            ("2024-12-31", [true, false, false]),
            ("2026-04-30", [true, false, false]),
            ("2026-05-16", [true, false, false]),
            ("2026-05-17", [true, true, false]),
            ("2028-05-16", [true, true, false]),
            ("2028-05-17", [true, true, true]),
            ("2090-01-01", [true, true, true]),
        ] {
            assert_eq!(told(&kept, today), Some(over), "{today}");
        }
        // Everybody over 18 is over 16 and 13 too, on any day of a year.
        for (today, years) in [("2026-01-01", 35), ("2026-12-30", 35), ("2026-12-31", 36)] {
            assert_eq!(day("1990-12-31").age_on(day(today)), Some(years), "{today}");
        }
    }

    #[test]
    fn who_was_born_on_the_29th_of_february_is_older_on_the_1st_of_march() {
        let leap = day("2008-02-29");
        assert_eq!(leap.age_on(day("2026-02-28")), Some(17));
        assert_eq!(leap.age_on(day("2026-03-01")), Some(18));
        assert_eq!(leap.age_on(day("2028-02-28")), Some(19));
        assert_eq!(leap.age_on(day("2028-02-29")), Some(20));
    }

    #[test]
    fn a_clock_from_before_somebody_was_born_says_nothing_of_their_age() {
        let mut kept = born("1990-05-17T00:00:00.000Z");
        kept.extend(list(&format!(
            r#"[{{"$type":"{DECLARED_AGE}","isOverAge13":true}}]"#
        )));
        for today in ["1970-01-01", "1990-05-16", "1989-12-31"] {
            assert_eq!(told(&kept, today), None, "{today}");
        }
        assert_eq!(told(&kept, "1990-05-17"), Some([false; 3]));
        assert_eq!(declared(&kept, None), None);
    }

    #[test]
    fn what_another_server_worked_out_counts_only_without_a_birth_date() {
        let copy = format!(
            r#"{{"$type":"{DECLARED_AGE}","isOverAge13":true,"isOverAge16":false,"isOverAge18":false}}"#
        );
        let alone = list(&format!("[{copy}]"));
        assert_eq!(told(&alone, "2090-01-01"), Some([true, false, false]));
        // Whichever of the two comes first.
        for both in [
            format!(
                r#"[{copy},{{"$type":"{PERSONAL_DETAILS}","birthDate":"1990-01-01T00:00:00Z"}}]"#
            ),
            format!(
                r#"[{{"$type":"{PERSONAL_DETAILS}","birthDate":"1990-01-01T00:00:00Z"}},{copy}]"#
            ),
        ] {
            assert_eq!(told(&list(&both), "2026-01-01"), Some([true; 3]), "{both}");
        }
        // One that cannot be read is no birth date.
        for wrong in ["\"soon\"", "\"\"", "null", "19900101", "{}"] {
            let kept = list(&format!(
                r#"[{{"$type":"{PERSONAL_DETAILS}","birthDate":{wrong}}},{copy}]"#
            ));
            assert_eq!(birth_date(&kept), None, "{wrong}");
            assert_eq!(told(&kept, "2090-01-01"), Some([true, false, false]));
        }
        assert_eq!(told(&[], "2026-01-01"), None);
    }

    #[test]
    fn a_birth_date_is_read_as_the_day_that_is_written() {
        for text in [
            "1990-05-17T00:00:00.000Z",
            "1990-05-17T23:59:59Z",
            "1990-05-17T00:00:00+09:00",
            "1990-05-17",
        ] {
            assert_eq!(birth_date(&born(text)), Some(day("1990-05-17")), "{text}");
        }
        for text in [
            "1990-02-30T00:00:00.000Z",
            "1990-05-17T",
            "1990-05-17 00:00:00",
            "17.05.1990",
            "1990-5-17",
        ] {
            assert_eq!(birth_date(&born(text)), None, "{text}");
        }
    }

    #[test]
    fn only_days_that_there_are_can_be_read() {
        for text in ["2000-02-29", "2024-02-29", "1999-12-31", "0000-01-01"] {
            assert_eq!(day(text).to_string(), text);
        }
        for text in [
            "1900-02-29",
            "2026-02-29",
            "2026-04-31",
            "2026-13-01",
            "2026-00-10",
            "2026-01-00",
            "2026-01-32",
            "2026-1-01",
            "+026-01-01",
            "2026/01/01",
            "2026-01-01 ",
            "",
            "éééééé",
        ] {
            assert_eq!(Day::parse(text), None, "{text:?}");
        }
        assert_eq!(Day::at(0), Some(day("1970-01-01")));
        assert_eq!(Day::at(1_800_000_000_000_000), Some(day("2027-01-15")));
        assert_eq!(Day::at(u64::MAX), None);
    }

    #[test]
    fn a_new_birth_date_takes_the_place_of_all_that_was_said_of_an_age() {
        let other = r#"{"$type":"app.bsky.actor.defs#adultContentPref","enabled":true}"#;
        let kept = list(&format!(
            r#"[{{"$type":"{PERSONAL_DETAILS}","birthDate":"1980-01-01T00:00:00.000Z"}},{other},{{"$type":"{DECLARED_AGE}","isOverAge18":true}}]"#
        ));
        let set = with_birth_date(kept.clone(), Some(day("2012-03-04")));
        assert_eq!(
            set,
            list(&format!(
                r#"[{other},{{"$type":"{PERSONAL_DETAILS}","birthDate":"2012-03-04T00:00:00.000Z"}}]"#
            ))
        );
        assert_eq!(birth_date(&set), Some(day("2012-03-04")));
        assert_eq!(with_birth_date(kept, None), list(&format!("[{other}]")));
    }
}
