//! The power state, as the box's supervisor last set it through the command
//! line, and what the wake checklist asks of the store.
//!
//! A box on a solar battery goes through five states (docs/power.md):
//! awake, thrifty, winding down, asleep and waking. Asleep is kept once
//! `wind-down` has finished, and is what a store halted that way says when
//! it starts again. Writes are open while awake or thrifty, and closed
//! otherwise, until the wake checklist has passed. A store that has never
//! been told is awake, so a server with no supervisor behaves as it always
//! has.

use crate::readings::fit;
use crate::{Error, Store, rev_column};
use rusqlite::{Connection, OptionalExtension};
use std::sync::atomic::{AtomicBool, Ordering};

/// What [`hold_writes`] was told last.
static HELD: AtomicBool = AtomicBool::new(false);

/// Keeps writes closed in this program whatever the store says, or stops doing so. For a
/// microcontroller, whose card can refuse to have it written down that they are closed and take
/// other writes a moment later. It does nothing where other programs can write as well.
pub fn hold_writes(held: bool) {
    HELD.store(held, Ordering::SeqCst);
}

fn are_held() -> bool {
    crate::LONE && HELD.load(Ordering::SeqCst)
}

/// Refuses a change to the repo while writes are closed. Looked at inside
/// the caller's own transaction, under the write lock, so that a change
/// that begins after `wind-down` has closed writes is refused, and one
/// that began before is finished, and checkpointed, first.
pub(crate) fn open_for_writes(conn: &Connection) -> Result<(), Error> {
    if are_held() {
        return Err(Error::WritesClosed);
    }
    let closed: Option<String> = conn
        .prepare_cached(
            "SELECT state FROM power WHERE id = 1 AND state IN ('winding-down', 'waking', 'asleep')",
        )?
        .query_row([], |row| row.get(0))
        .optional()?;
    match closed {
        Some(_) => Err(Error::WritesClosed),
        None => Ok(()),
    }
}

/// The power table's row as it is read: state, retry_after, since, boot, battery and read.
type PowerRow = (
    String,
    Option<i64>,
    i64,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

/// This boot of the machine, as the kernel names it, where it does: a state
/// set since the machine last started is told from one left from before.
pub(crate) fn boot_id() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
}

/// The state the server is in, as the supervisor sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerState {
    /// Everything on.
    Awake,
    /// Low on power: what can wait, waits.
    Thrifty,
    /// About to be halted: no new writes, so that what is written is
    /// checkpointed and safe when the power goes.
    WindingDown,
    /// Back up, and not yet through the wake checklist: no writes until the
    /// clock is trusted and the store checked.
    Waking,
    /// Wound down: writes closed and the store checkpointed, so that the
    /// power can go. What a store halted that way is in when it starts
    /// again.
    Asleep,
}

impl PowerState {
    /// Its name, as the command line and the status endpoint write it.
    pub fn name(self) -> &'static str {
        match self {
            PowerState::Awake => "awake",
            PowerState::Thrifty => "thrifty",
            PowerState::WindingDown => "winding-down",
            PowerState::Waking => "waking",
            PowerState::Asleep => "asleep",
        }
    }

    /// The state with this name.
    pub fn parse(name: &str) -> Option<PowerState> {
        Some(match name {
            "awake" => PowerState::Awake,
            "thrifty" => PowerState::Thrifty,
            "winding-down" => PowerState::WindingDown,
            "waking" => PowerState::Waking,
            "asleep" => PowerState::Asleep,
            _ => return None,
        })
    }

    /// Whether writes are taken in this state.
    pub fn writes_open(self) -> bool {
        matches!(self, PowerState::Awake | PowerState::Thrifty)
    }
}

/// The power state with what came with it, and how full the battery is: what everybody may
/// be told. The rest of the reading is the owner's, and [`Store::last_reading`] has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Power {
    /// The state.
    pub state: PowerState,
    /// How long a client refused a write should wait, in seconds, as the
    /// supervisor last said, if it did.
    pub retry_after: Option<u32>,
    /// Since when it has been so, in microseconds since the Unix epoch; 0 for a
    /// store that has never been told.
    pub since_micros: u64,
    /// Whether the state was set since the machine last started, as far as
    /// can be told: false where the kernel does not name its boots. Moving
    /// between awake and thrifty does not count: for those, it says whether
    /// `wake` opened writes in this boot.
    pub set_this_boot: bool,
    /// How full the battery was when it was last read, in percent, and when that was, in
    /// microseconds since the Unix epoch. For whoever is to be told, see [`Power::charge`].
    pub battery: Option<(u8, u64)>,
}

impl Power {
    /// How full the battery is, in percent, and when that was read, as everybody is told it.
    /// Nothing a day after it was read: a figure that was typed once to try it would stand
    /// there for ever. And nothing for a reading that is over a minute later than now.
    pub fn charge(&self, now_micros: u64) -> Option<(u8, u64)> {
        self.battery.filter(|&(_, read)| {
            read <= now_micros.saturating_add(60_000_000)
                && now_micros.saturating_sub(read) < 86_400_000_000
        })
    }
}

/// [`Store::newest_revision_micros`], for whoever has only the connection.
pub(crate) fn newest_written(conn: &Connection) -> Result<Option<u64>, Error> {
    let rev: Option<i64> = conn
        .prepare_cached("SELECT max(rev) FROM account")?
        .query_row([], |row| row.get(0))?;
    let rev = rev
        .map(|rev| rev_column(rev).map(|rev| rev.timestamp_micros()))
        .transpose()?;
    let event: Option<i64> = conn
        .prepare_cached("SELECT time FROM event ORDER BY seq DESC LIMIT 1")?
        .query_row([], |row| row.get(0))
        .optional()?;
    Ok(rev.max(event.and_then(|time| u64::try_from(time).ok())))
}

impl Store {
    /// The power state: awake, if the store has never been told.
    pub fn power(&self) -> Result<Power, Error> {
        let mut power = self.power_kept()?;
        if are_held() && power.state.writes_open() {
            power.state = PowerState::Waking;
        }
        Ok(power)
    }

    fn power_kept(&self) -> Result<Power, Error> {
        let row: Option<PowerRow> = self
            .conn
            .prepare_cached(
                "SELECT state, retry_after, since, boot, battery, read FROM power WHERE id = 1",
            )?
            .query_row([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .optional()?;
        let Some((state, retry_after, since, boot, battery, read)) = row else {
            return Ok(Power {
                state: PowerState::Awake,
                retry_after: None,
                since_micros: 0,
                set_this_boot: false,
                battery: None,
            });
        };
        Ok(Power {
            state: PowerState::parse(&state).ok_or(Error::Corrupt("an unknown power state"))?,
            retry_after: retry_after.and_then(|r| u32::try_from(r).ok()),
            since_micros: u64::try_from(since).unwrap_or(0),
            set_this_boot: boot.is_some() && boot == boot_id(),
            // A charge from before it was kept when it was read is no reading.
            battery: fit(battery).zip(fit(read)),
        })
    }

    /// Sets the power state, and how long a refused client should wait. The
    /// newest reading is kept as it was, and so is the boot writes were
    /// opened in when the state only moves between awake and thrifty. Awake or
    /// thrifty set once more is no change: it has been so since it was first
    /// set, unless that is later than now. Each of the others says when it was
    /// last set, since that is how one wind-down is told from the next. The
    /// first row, on a store never told, is given no boot for those: writes
    /// were not opened by `wake` in this boot, and the store may have been
    /// left awake by a battery that ran out.
    pub fn set_power(
        &self,
        state: PowerState,
        retry_after: Option<u32>,
        now_micros: u64,
    ) -> Result<(), Error> {
        if self.conn.is_autocommit() {
            self.ending(|_| self.put_power(state, retry_after, now_micros))?;
        } else {
            // Within a transaction of the caller's there can be no other.
            self.put_power(state, retry_after, now_micros)?;
        }
        // A server running on the store may have something to send now, or
        // has to stop sending.
        self.announce();
        Ok(())
    }

    /// The same, saying nothing: for a caller still in its transaction.
    fn put_power(
        &self,
        state: PowerState,
        retry_after: Option<u32>,
        now_micros: u64,
    ) -> Result<(), Error> {
        let now = i64::try_from(now_micros).map_err(|_| Error::Corrupt("a time out of range"))?;
        self.conn
            .prepare_cached(
                "INSERT INTO power (id, state, retry_after, since, boot)
                 VALUES (1, ?1, ?2, ?3, CASE WHEN ?1 IN ('awake', 'thrifty') THEN NULL ELSE ?4 END)
                 ON CONFLICT (id) DO UPDATE SET state = ?1, retry_after = ?2,
                   since = CASE WHEN ?1 IN ('awake', 'thrifty') AND state = ?1
                                  AND since BETWEEN 1 AND ?3 THEN since ELSE ?3 END,
                   boot = CASE WHEN ?1 IN ('awake', 'thrifty') AND state IN ('awake', 'thrifty')
                               THEN boot ELSE ?4 END",
            )?
            .execute((state.name(), retry_after, now, boot_id()))?;
        Ok(())
    }

    /// Sets the power state only if the power as it is now passes `when`,
    /// looked at and set under the write lock, so that a `wind-down` cannot
    /// be undone by a change decided before it. Returns whether it was set.
    pub fn set_power_when(
        &self,
        when: impl Fn(&Power) -> bool,
        state: PowerState,
        retry_after: Option<u32>,
        now_micros: u64,
    ) -> Result<bool, Error> {
        let set = self.ending(|_| {
            let is_so = when(&self.power()?);
            if is_so {
                self.put_power(state, retry_after, now_micros)?;
            }
            Ok(is_so)
        })?;
        if set {
            self.announce();
        }
        Ok(set)
    }

    /// Gives uploads that no record has taken up a fresh hour, from now, as
    /// waking does: the hour they had may have run out while the box slept,
    /// and a client posting again after it wakes should find its image.
    pub fn renew_unused_uploads(&self, now_micros: u64) -> Result<(), Error> {
        let now = i64::try_from(now_micros).map_err(|_| Error::Corrupt("a time out of range"))?;
        self.conn
            .prepare_cached(
                "UPDATE blob SET added = ?1
                 WHERE added IS NOT NULL
                   AND NOT EXISTS (SELECT 1 FROM record_blob r
                                   WHERE r.account = blob.account AND r.cid = blob.cid)
                   AND NOT EXISTS (SELECT 1 FROM blob_hold h
                                   WHERE h.account = blob.account AND h.cid = blob.cid)",
            )?
            .execute([now])?;
        Ok(())
    }

    /// The newest time the store has written down, in microseconds since
    /// the Unix epoch: the newest commit's revision, or the last event on
    /// the firehose, as an account's activation or a new handle, whichever
    /// is later. A clock earlier than this would make revisions, or event
    /// times, that go backwards.
    ///
    /// The last event, and not the one with the latest time. Events are in the
    /// order they happened, so one with a later time than the last is from a clock
    /// that was ahead, and has been put right since. To look for it would be to read
    /// the whole log as well: 82 MB for 20,000 events of 3 KB, where this is asked for
    /// at every token and every request.
    pub fn newest_revision_micros(&self) -> Result<Option<u64>, Error> {
        newest_written(&self.conn)
    }

    /// SQLite's quick check of the whole file: `None` if it found nothing
    /// wrong, or what it found.
    pub fn quick_check(&self) -> Result<Option<String>, Error> {
        let mut stmt = self.conn.prepare("PRAGMA quick_check")?;
        let found: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(match found.as_slice() {
            [ok] if ok == "ok" => None,
            _ => Some(found.join("; ")),
        })
    }

    /// Moves everything in the write-ahead log into the database file and
    /// empties the log, so that the file alone holds the store when the
    /// power goes. [`Error::Busy`] if a write or a reader held it for more
    /// than a tenth of a second. On a full disk, the room that is kept for that is given
    /// up as [`Store::open_to_end`] says.
    pub fn checkpoint(&self) -> Result<(), Error> {
        loop {
            match self.checkpoint_once() {
                Err(e) if self.use_spare(&e) => {}
                done => return done,
            }
        }
    }

    /// The same after a key was taken out, since the log has the pages as they were
    /// before. Done as well as can be: what is asked for has been written already, and
    /// a log that somebody is reading just now is written over as it goes on.
    pub(crate) fn empty_log(&self) {
        let _ = self.checkpoint();
    }

    /// The same as [`Store::checkpoint`], as far as the disk has room for it.
    fn checkpoint_once(&self) -> Result<(), Error> {
        // A tenth of a second at most behind a writer or a reader, not the
        // five seconds other work waits: while the checkpoint waits it holds
        // the write lock, and every sign-in would wait with it. The caller
        // tries again.
        self.conn
            .busy_timeout(std::time::Duration::from_millis(100))?;
        let found = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            });
        self.conn.busy_timeout(crate::schema::WAIT)?;
        let (busy, _, _) = found?;
        if busy != 0 {
            return Err(Error::Busy);
        }
        Ok(())
    }
}
