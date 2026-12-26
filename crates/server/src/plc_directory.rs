//! The PLC directory, which keeps every `did:plc`'s operations, asked over
//! HTTPS: a DID's operations read and checked, and a new one sent.
//!
//! Nothing read from the directory is believed until it has been checked:
//! a chain of operations is checked whole, as [`plc::check_log`] checks it,
//! so a directory that lied could only withhold, not forge.

use solarpds_drisl::{Cid, Value, from_plain_json};
use solarpds_repo::plc::{self, State};
use std::time::{Duration, Instant};

/// Where the directory is unless told otherwise.
pub const DEFAULT: &str = "https://plc.directory";

/// The largest chain of operations read, in bytes. Each is about a kilobyte.
const MAX_LOG: usize = 1024 * 1024;

/// How long the directory is waited for each time that a DID is looked for.
const FIND: Duration = Duration::from_secs(10);

/// Whether `did` is a `did:plc` as the directory makes them: 24 letters of
/// lowercase base32. Nothing else is put in a URL.
pub fn checked(did: &str) -> Result<&str, String> {
    let fine = did.strip_prefix("did:plc:").is_some_and(|id| {
        id.len() == 24
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    });
    if fine {
        Ok(did)
    } else {
        Err(format!("{did:?} is not a did:plc"))
    }
}

fn url(base: &str, did: &str, path: &str) -> Result<String, String> {
    Ok(format!(
        "{}/{}{path}",
        base.trim_end_matches('/'),
        checked(did)?
    ))
}

/// The bounds of a question, all of which is over by `until` if that is given. Without that an
/// answer has to keep coming all the same: a command would wait for one that comes a byte at a
/// time for as long as whoever sends it likes.
fn limits(until: Option<Instant>) -> solarpds_fetch::Limits {
    solarpds_fetch::Limits {
        max_answer: MAX_LOG,
        deadline: until,
        paced: true,
        ..solarpds_fetch::Limits::default()
    }
}

fn said(answer: &solarpds_fetch::Answer) -> String {
    let text = solarpds_fetch::printable(&answer.body, 300);
    format!("{} {}", answer.status, text.trim())
}

/// What the directory answers at `/<did>` and this, whatever it says.
fn ask(
    base: &str,
    did: &str,
    path: &str,
    until: Option<Instant>,
) -> Result<solarpds_fetch::Answer, String> {
    solarpds_fetch::request("GET", &url(base, did, path)?, &[], &[], &limits(until))
        .map_err(|e| format!("asking the PLC directory for {did}: {e}"))
}

/// The operations in such an answer.
fn operations(did: &str, answer: &solarpds_fetch::Answer) -> Result<Vec<Value>, String> {
    if answer.status != 200 {
        return Err(format!(
            "the PLC directory, asked for {did}: {}",
            said(answer)
        ));
    }
    match from_plain_json(&answer.body) {
        Ok(Value::Array(ops)) => Ok(ops),
        _ => Err(format!(
            "the PLC directory, asked for {did}, did not give a list of operations"
        )),
    }
}

/// A DID's operations, as the directory gives them at `/<did>/log`, not
/// yet checked.
pub fn log(base: &str, did: &str) -> Result<Vec<Value>, String> {
    log_by(base, did, None)
}

/// The same, given up on at `until` if that is given.
pub fn log_by(base: &str, did: &str, until: Option<Instant>) -> Result<Vec<Value>, String> {
    operations(did, &ask(base, did, "/log", until)?)
}

/// How long ago each operation of a DID came, those that were undone among them: when the
/// directory says that it came, at `/<did>/log/audit`, against the time that it gives for
/// this answer. This machine's clock has no part in it. What does not say when it came is
/// left out.
///
/// Nobody signed any of this, so it is to be believed for no more than an age.
pub fn ages(base: &str, did: &str, until: Option<Instant>) -> Result<Vec<(Cid, Duration)>, String> {
    let answer = ask(base, did, "/log/audit", until)?;
    let all = operations(did, &answer)?;
    let now = answer.header("date").and_then(time);
    let now = now.ok_or("the PLC directory does not say what time it is")?;
    let age = |one: &Value| match (one.get("cid"), one.get("createdAt")) {
        (Some(Value::Text(cid)), Some(Value::Text(came))) => {
            let age = now.saturating_sub(time(came)?);
            Some((Cid::parse(cid).ok()?, Duration::from_secs(age)))
        }
        _ => None,
    };
    Ok(all.iter().filter_map(age).collect())
}

/// The seconds since 1970 of a time as the directory writes one,
/// `2026-12-25T18:30:00.000Z`, or as HTTP does, `Fri, 25 Dec 2026 18:30:00 GMT`.
fn time(text: &str) -> Option<u64> {
    let number = |from: usize, len: usize| {
        let digits = text.get(from..from.checked_add(len)?)?;
        digits.bytes().try_fold(0u64, |n, b| {
            b.is_ascii_digit().then(|| n * 10 + u64::from(b - b'0'))
        })
    };
    let (year, month, day, clock) = if text.ends_with(" GMT") {
        let at = "JanFebMarAprMayJunJulAugSepOctNovDec".find(text.get(8..11)?)?;
        let month = at.is_multiple_of(3).then_some(at / 3 + 1)?;
        let month = u64::try_from(month).ok()?;
        (number(12, 4)?, month, number(5, 2)?, 17)
    } else if text.ends_with('Z') {
        (number(0, 4)?, number(5, 2)?, number(8, 2)?, 11)
    } else {
        return None;
    };
    let (hour, minute) = (number(clock, 2)?, number(clock + 3, 2)?);
    let second = number(clock + 6, 2)?;
    if year < 1970
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // Counted in years that begin in March, so that a leap day is the last of its year.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
    // From 1 March of the year 0 to 1 January 1970, and a day since they are counted from 1.
    let days = days - 719_469;
    Some(((days * 24 + hour) * 60 + minute) * 60 + second)
}

/// What a DID is now, if the directory has it, for one that it may not have yet.
/// `None` if it says that it does not, with a 404 or a list with nothing in it. What
/// it has is checked, and one that has been ended is an error.
///
/// All of it is over in [`FIND`], as this is for asking several times.
pub fn find(base: &str, did: &str) -> Result<Option<State>, String> {
    let answer = ask(base, did, "/log", Some(Instant::now() + FIND))?;
    if answer.status == 404 {
        return Ok(None);
    }
    let ops = operations(did, &answer)?;
    if ops.is_empty() {
        return Ok(None);
    }
    let state = plc::check_log(did, &ops).map_err(|e| format!("{did}: {e}"))?;
    state
        .map(Some)
        .ok_or_else(|| format!("{did} has been tombstoned"))
}

/// What a DID is now, from its operations, checked: `None` if it has been
/// tombstoned. Also gives the operations, for the next to follow.
pub fn state(base: &str, did: &str) -> Result<(Option<State>, Vec<Value>), String> {
    let ops = log(base, did)?;
    let state = plc::check_log(did, &ops).map_err(|e| format!("{did}: {e}"))?;
    Ok((state, ops))
}

/// Sends a signed operation for `did` to the directory, which checks it
/// and keeps it, or says why not.
pub fn submit(base: &str, did: &str, op: &Value) -> Result<(), SubmitError> {
    submit_by(base, did, op, None)
}

/// The same, given up on at `until` if that is given.
pub fn submit_by(
    base: &str,
    did: &str,
    op: &Value,
    until: Option<Instant>,
) -> Result<(), SubmitError> {
    let mut bytes = Vec::new();
    if !op.encode(&mut bytes) {
        return Err(SubmitError::NotSent(
            "the operation could not be written".into(),
        ));
    }
    let mut json = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut json).map_err(|e| SubmitError::NotSent(e.to_string()))?;
    let url = url(base, did, "").map_err(SubmitError::NotSent)?;
    let answer = solarpds_fetch::request(
        "POST",
        &url,
        &[("content-type", "application/json")],
        &json,
        &limits(until),
    )
    .map_err(|e| {
        let why = format!("sending {did}'s operation to the PLC directory: {e}");
        match e {
            // Nothing reached the directory.
            solarpds_fetch::Error::Url | solarpds_fetch::Error::Connect(_) => {
                SubmitError::NotSent(why)
            }
            _ => SubmitError::Unknown(why),
        }
    })?;
    match answer.status {
        200..=299 => Ok(()),
        // Refused. A 5xx is not taken as a refusal, 503 included: a proxy
        // in front of the directory may answer one after passing the
        // operation on, when the directory is slow to answer.
        400..=499 => Err(SubmitError::Refused(format!(
            "the PLC directory refused {did}'s operation: {}",
            said(&answer)
        ))),
        _ => Err(SubmitError::Unknown(format!(
            "the PLC directory, sent {did}'s operation, answered {}",
            said(&answer)
        ))),
    }
}

/// Why an operation sent to the directory did not go in, as far as can be
/// told: a move that has taken an account away from where it was must know
/// whether the directory may have taken it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitError {
    /// It never reached the directory.
    NotSent(String),
    /// The directory, or what stands in front of it, said no: a 4xx.
    Refused(String),
    /// It was sent, and no answer says whether it was taken: the
    /// connection failed or timed out after it went, or something in
    /// front of the directory answered for it.
    Unknown(String),
}

impl core::fmt::Display for SubmitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            SubmitError::NotSent(why) | SubmitError::Refused(why) | SubmitError::Unknown(why) => {
                f.write_str(why)
            }
        }
    }
}

impl From<SubmitError> for String {
    fn from(e: SubmitError) -> String {
        e.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{limits, time};

    /// Nobody gives a command a time by which it is to be over.
    #[test]
    fn an_answer_has_to_keep_coming_where_nothing_else_ends_it() {
        assert!(limits(None).paced);
    }

    #[test]
    fn both_ways_to_write_a_time_are_read_as_the_same() {
        for (seconds, one, other) in [
            (0, "1970-01-01T00:00:00Z", "Thu, 01 Jan 1970 00:00:00 GMT"),
            (
                784_111_777,
                "1994-11-06T08:49:37.000Z",
                "Sun, 06 Nov 1994 08:49:37 GMT",
            ),
            (
                951_827_696,
                "2000-02-29T12:34:56.999Z",
                "Tue, 29 Feb 2000 12:34:56 GMT",
            ),
            (
                1_798_223_400,
                "2026-12-25T18:30:00.123Z",
                "Fri, 25 Dec 2026 18:30:00 GMT",
            ),
        ] {
            assert_eq!(time(one), Some(seconds), "{one}");
            assert_eq!(time(other), Some(seconds), "{other}");
        }
        // Each day of a leap year and the one after it follows the one before.
        let mut header = Vec::new();
        for day in 0..800 {
            let seconds = 1_700_000_000 + day * 86_400;
            header.clear();
            solarpds_http::http_date(seconds, &mut header);
            assert_eq!(time(std::str::from_utf8(&header).unwrap()), Some(seconds));
        }
    }

    #[test]
    fn what_is_no_time_is_none() {
        for text in [
            "",
            "GMT",
            " GMT",
            "Z",
            "2026-12-25",
            "2026-13-25T18:30:00Z",
            "2026-12-25T24:30:00Z",
            "1969-12-31T23:59:59Z",
            "2026-12-25T18:30:00+01:00",
            "Fri, 25 anF 2026 18:30:00 GMT",
            "Fri, 25 D\u{e9}c 2026 18:30:00 GMT",
            "Friday, 25-Dec-26 18:30:00 GMT",
        ] {
            assert_eq!(time(text), None, "{text:?}");
        }
    }
}
