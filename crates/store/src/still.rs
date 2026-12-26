//! Why no writes to an account are taken for a while, in the row `still:<did>`.
//!
//! While an account is copied to another server, what is written here would be left
//! behind, and after its DID names another server or key nobody would believe it. The
//! account stays active and is read as ever, and relays are told nothing.
//!
//! The row has a place for each reason, and each goes with what it was for and leaves the
//! others. A place that has an end is over by itself, so that a program that was stopped
//! shuts nobody out for good.
//!
//! Two reasons are in no place here, since they are plain from what else is kept: that an
//! operation is on its way, and that the DID names another key than the account has.

use crate::door::{self, DoorId};
use crate::operation::{Operation, Then};
use crate::row::{self, Row};
use crate::{Error, Store};
use rusqlite::{Connection, OptionalExtension};
use solarpds_drisl::Value;
use solarpds_repo::PublicKey;
use std::time::{SystemTime, UNIX_EPOCH};

/// The kind of these rows.
pub(crate) const STILL: &str = "still:";

/// The place of a door out that somebody has signed in at.
pub(crate) const DOOR: &str = "door";

/// The place of a run of `move-out`.
pub(crate) const RUN: &str = "run";

const HOUR: u64 = 60 * 60 * 1_000_000;

/// How long a run has no writes taken at a time, in microseconds: an hour.
pub const RUN_MICROS: u64 = HOUR;

/// Why no writes to an account are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Somebody has signed in at a door out: a tool is copying it.
    Door,
    /// `move-out` is copying it.
    MoveOut,
    /// An operation is on its way that names a new signing key: nobody can say with which
    /// key a write has to be signed.
    NewKeys,
    /// An operation is on its way that names another server.
    Leaving,
    /// The newest that is known of its DID names another signing key than the one here, or
    /// the DID was ended.
    Elsewhere,
}

/// That no writes to an account are taken, and until when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoWrites {
    /// Why.
    pub why: Why,
    /// When it is over by itself, in microseconds since 1970, if it ever is.
    pub until: Option<u64>,
}

impl std::fmt::Display for NoWrites {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.why {
            Why::Door | Why::MoveOut => {
                "this account is being copied to another server, and nothing can be written to it \
                 here until that is done or given up"
            }
            Why::NewKeys => {
                "this account is being given new keys, and nothing can be written to it until its \
                 DID names them"
            }
            Why::Leaving => "this account is on its way to another server",
            Why::Elsewhere => "this account's identity is with another server now",
        })
    }
}

/// The later of the clock's time and the newest that the store has written down. With no
/// time given the clock is asked.
pub(crate) fn latest(conn: &Connection, now_micros: Option<u64>) -> Result<u64, Error> {
    let now = now_micros.unwrap_or_else(|| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        now.map_or(0, |now| u64::try_from(now.as_micros()).unwrap_or(u64::MAX))
    });
    Ok(crate::oauth::newest_written(conn)?.max(now))
}

/// Whether what has this end, and was to last for `most` at the longest, is not over yet.
///
/// The latest time that is known goes back once, when a repo that was written to while the
/// clock was ahead [is brought back](Store::bring_back). An end that was made by that time
/// is further away then than any is made, and is over: or a door would be open for a year,
/// or an account take no writes for one. An hour more than the longest is borne.
pub(crate) fn lasts(end: u64, most: u64, time: u64) -> bool {
    time < end && end.saturating_sub(time) <= most.saturating_add(HOUR)
}

/// The name of the end of a place.
fn end_of(place: &str) -> &'static str {
    if place == DOOR { "door-end" } else { "run-end" }
}

/// Has a door or a run hold the writes back until then, in the place of the one before.
pub(crate) fn hold(
    conn: &Connection,
    did: &str,
    place: &str,
    by: &DoorId,
    end: u64,
) -> Result<(), Error> {
    let places = [
        (place, Value::Bytes(by.to_vec())),
        (end_of(place), row::number(end)),
    ];
    Row::set(conn, STILL, did, &places)
}

/// Empties the place of a door or a run.
pub(crate) fn let_go(conn: &Connection, did: &str, place: &str) -> Result<(), Error> {
    let places = [(place, Value::Null), (end_of(place), Value::Null)];
    Row::set(conn, STILL, did, &places)
}

/// Until when a place holds the writes back, if it does at this moment.
fn holds(
    conn: &Connection,
    row: &Row,
    place: &str,
    now_micros: Option<u64>,
) -> Result<Option<u64>, Error> {
    let end = row.number(end_of(place));
    row.check()?;
    let most = if place == DOOR {
        door::MOST
    } else {
        RUN_MICROS
    };
    match end {
        Some(end) if lasts(end, most, latest(conn, now_micros)?) => Ok(Some(end)),
        _ => Ok(None),
    }
}

/// Refuses a row that does not read.
pub(crate) fn check(conn: &Connection, did: &str) -> Result<(), Error> {
    let row = Row::read_or_new(conn, STILL, did)?;
    for place in [DOOR, RUN] {
        let _: (Option<DoorId>, _) = (row.exactly(place), row.number(end_of(place)));
    }
    row.check()
}

/// Whether a run of `move-out` still holds the writes back, and no other has since.
pub(crate) fn is_held_by(
    conn: &Connection,
    did: &str,
    run: &DoorId,
    now_micros: u64,
) -> Result<bool, Error> {
    let row = Row::read_or_new(conn, STILL, did)?;
    Ok(row.exactly(RUN) == Some(*run) && holds(conn, &row, RUN, Some(now_micros))?.is_some())
}

/// The public half of the key of an account that is active. One that is not has nobody
/// write to it but whoever brings it here, and then its DID still names another key; and one
/// without a key is a copy that nobody can write to.
fn active_key(conn: &Connection, did: &str) -> Result<Option<PublicKey>, Error> {
    let key: Option<Vec<u8>> = conn
        .prepare_cached("SELECT signing_key FROM account WHERE did = ?1 AND status IS NULL")?
        .query_row([did], |row| row.get(0))
        .optional()?
        .flatten();
    let key = key.as_deref().map(crate::write::key_from_bytes);
    Ok(key.transpose()?.map(|key| key.public()))
}

/// Why no writes to an account with this key are taken at this moment, if so. What has no
/// end is said before what has one.
fn why(
    conn: &Connection,
    did: &str,
    key: Option<&PublicKey>,
    now_micros: Option<u64>,
) -> Result<Option<NoWrites>, Error> {
    let of = |why, until| Ok(Some(NoWrites { why, until }));
    if let Some(operation) = Operation::read(conn, did)? {
        match operation.maker.then() {
            Then::Leave => return of(Why::Leaving, None),
            Then::Change if operation.new_key.is_some() => return of(Why::NewKeys, None),
            _ => {}
        }
    }
    // Asked afresh each time: whatever changes the key or what is known opens or shuts it.
    if let Some(key) = key
        && crate::chain::names_another(conn, did, key)?
    {
        return of(Why::Elsewhere, None);
    }
    let Some(row) = Row::read(conn, STILL, did)? else {
        return Ok(None);
    };
    for (place, why) in [(DOOR, Why::Door), (RUN, Why::MoveOut)] {
        if let Some(end) = holds(conn, &row, place, now_micros)? {
            return of(why, Some(end));
        }
    }
    Ok(None)
}

/// Refuses a change to what an account has written, to its preferences or to its spaces
/// while none is taken. Asked in the transaction of the change, so that nothing comes
/// between, and after whether the account is active.
pub(crate) fn takes_writes(
    conn: &Connection,
    did: &str,
    now_micros: Option<u64>,
) -> Result<(), Error> {
    takes_writes_by(conn, did, active_key(conn, did)?.as_ref(), now_micros)
}

/// The same for whoever has the public half of the account's key at hand, which takes as
/// long to work out as a signature.
pub(crate) fn takes_writes_by(
    conn: &Connection,
    did: &str,
    key: Option<&PublicKey>,
    now_micros: Option<u64>,
) -> Result<(), Error> {
    match why(conn, did, key, now_micros)? {
        Some(no) => Err(Error::NoWrites(no)),
        None => Ok(()),
    }
}

impl Store {
    /// Why no writes to an account are taken at this moment, if so. That it is not active
    /// is not among it, nor that writes are closed for want of power.
    pub fn no_writes(&self, did: &str, now_micros: u64) -> Result<Option<NoWrites>, Error> {
        let key = active_key(&self.conn, did)?;
        why(&self.conn, did, key.as_ref(), Some(now_micros))
    }

    /// Has no writes to an account taken for a run of `move-out`, from now for
    /// [`RUN_MICROS`]. `run` is anything random. A run that begins takes the place of one
    /// before it, which may have been cut short, and that one can keep no operation any
    /// more. A run that is at it says so `again` before the time is over.
    ///
    /// Refused if it is said again and another run has begun since ([`Error::Changed`]),
    /// while a door is open ([`Error::DoorOpen`]) or an operation is on its way
    /// ([`Error::OnItsWay`]), and while writes are closed.
    pub fn hold_writes(
        &self,
        did: &str,
        run: &DoorId,
        again: bool,
        now_micros: u64,
    ) -> Result<(), Error> {
        let tx = self.changing()?;
        if !crate::write::is_here(&tx, did)? {
            return Err(Error::NoSuchAccount);
        }
        crate::operation::refuse(&tx, did)?;
        crate::door::refuse(&tx, did, now_micros)?;
        let row = Row::read_or_new(&tx, STILL, did)?;
        if again && row.exactly(RUN) != Some(*run) {
            return Err(Error::Changed);
        }
        let end = latest(&tx, Some(now_micros))?.saturating_add(RUN_MICROS);
        hold(&tx, did, RUN, run, end)?;
        tx.commit()?;
        Ok(())
    }

    /// Takes writes again after [`Store::hold_writes`], if no other run has begun since:
    /// for one that stops before it has kept an operation.
    pub fn let_writes(&self, did: &str, run: &DoorId) -> Result<(), Error> {
        let tx = self.changing()?;
        let row = Row::read_or_new(&tx, STILL, did)?;
        if row.exactly(RUN) == Some(*run) {
            let_go(&tx, did, RUN)?;
            tx.commit()?;
        }
        Ok(())
    }
}
