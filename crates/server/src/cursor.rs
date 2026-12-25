//! Where a reader of the firehose begins, and what goes to the log of one
//! that is turned away.
//!
//! A reader comes back with a cursor, the number of the last event it read.
//! It remembers that under this server's name, and not whose store it was, so
//! the number need not be one from the store that is here now: that may be a
//! new one, or a copy put back. Numbers follow the clock
//! (`crates/store/src/write.rs`), so a cursor past the newest event here is
//! as a rule one from before today, and all that is written from now on comes
//! after it. Only one that is past the clock as well is in the future.
//!
//! Nothing here asks for the time or writes to the log, so that all of it can
//! be tested: `serve.rs` does both.

use crate::space::{Lines, Room};
use solarpds_repo::datetime;
use std::net::IpAddr;

/// How far past the clock a cursor may be and not be in the future, in
/// microseconds: five minutes. The clock its number is from may have been a
/// little ahead of this one, or this one was set back a little since.
const AHEAD_MICROS: u64 = 5 * 60 * 1_000_000;

/// The most of what a reader calls itself that goes to the log.
const MAX_AGENT: usize = 100;

/// A reader of the firehose, as far as it is known.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    /// The number of the last event it has read, if it gave one.
    pub cursor: Option<i64>,
    /// Its address, if that can be told, or the network it is in.
    pub address: Option<IpAddr>,
    /// What it calls itself in `User-Agent`.
    pub agent: Option<&'a str>,
}

/// Where a reader begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Start {
    /// With the first event after the one of this number.
    After(i64),
    /// Nowhere: its cursor is in the future.
    Future,
}

/// Where a reader with this cursor begins, if the newest event here has the
/// number `newest`.
///
/// One whose cursor is past the newest event, but not past the clock, hears of
/// everything from now on: it begins at the newest event and not at its
/// cursor, because the clock may still be a little short of that, and what is
/// written until it gets there would be left out.
pub(crate) fn start(cursor: Option<i64>, newest: i64, now_micros: u64) -> Start {
    let latest = now_micros.saturating_add(AHEAD_MICROS);
    match cursor {
        Some(cursor) if cursor <= newest => Start::After(cursor),
        Some(cursor) if u64::try_from(cursor).is_ok_and(|cursor| cursor > latest) => Start::Future,
        _ => Start::After(newest),
    }
}

/// The line for the log about a reader turned away because its cursor is in
/// the future, if there is to be one. Anybody can ask with any cursor, so only
/// the first few in a while are written.
pub(crate) fn turned_away(
    lines: &mut Lines,
    now_ms: u64,
    reader: &Reader<'_>,
    newest: i64,
) -> Option<String> {
    match lines.count(now_ms) {
        Room::Yes => Some(line(reader, newest)),
        Room::NoMore => Some(
            "more readers of the firehose are turned away with FutureCursor than are written \
             here, and the next few minutes are left out"
                .into(),
        ),
        Room::No => None,
    }
}

/// What is said of one of them.
fn line(reader: &Reader<'_>, newest: i64) -> String {
    let cursor = reader.cursor.unwrap_or_default();
    let address = reader
        .address
        .map(|address| format!(" at {address}"))
        .unwrap_or_default();
    // Whoever asks chooses this, and a terminal would act on some of what
    // could be in it.
    let agent: String = reader
        .agent
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(MAX_AGENT)
        .collect();
    let agent = if agent.is_empty() {
        agent
    } else {
        format!(" (\"{agent}\")")
    };
    let time = datetime(u64::try_from(cursor).unwrap_or(0));
    format!(
        "a reader of the firehose{address}{agent} was turned away with FutureCursor. It asks for \
         what came after event {cursor}, and the newest here is {newest}. Events are numbered by \
         the clock, and that number is from {time}. If this is a relay, the clock here was once \
         that far ahead or is behind now, and the store is a new one since or was put back from a \
         copy. The relay reads nothing from here until the clock is past that time and it is \
         asked again"
    )
}

#[cfg(test)]
#[path = "cursor_tests.rs"]
mod tests;
