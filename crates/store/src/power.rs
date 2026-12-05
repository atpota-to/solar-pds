//! The power state, as the box's supervisor last set it through the command
//! line, and what the wake checklist asks of the store.
//!
//! A box on a solar battery goes through five states (docs/power.md):
//! awake, thrifty, winding down, asleep and waking. Asleep, nothing runs,
//! so the store keeps the other four. Writes are open while awake or
//! thrifty, and closed while winding down and while waking, until the wake
//! checklist has passed. A store that has never been told is awake, so a
//! server with no supervisor behaves as it always has.

use crate::{Error, Store, rev_column};
use rusqlite::OptionalExtension;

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
}

impl PowerState {
    /// Its name, as the command line and the status endpoint write it.
    pub fn name(self) -> &'static str {
        match self {
            PowerState::Awake => "awake",
            PowerState::Thrifty => "thrifty",
            PowerState::WindingDown => "winding-down",
            PowerState::Waking => "waking",
        }
    }

    /// The state with this name.
    pub fn parse(name: &str) -> Option<PowerState> {
        Some(match name {
            "awake" => PowerState::Awake,
            "thrifty" => PowerState::Thrifty,
            "winding-down" => PowerState::WindingDown,
            "waking" => PowerState::Waking,
            _ => return None,
        })
    }

    /// Whether writes are taken in this state.
    pub fn writes_open(self) -> bool {
        matches!(self, PowerState::Awake | PowerState::Thrifty)
    }
}

/// The power state with what came with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Power {
    /// The state.
    pub state: PowerState,
    /// The battery's charge in percent, as last given, if it was.
    pub battery: Option<u8>,
    /// How long a client refused a write should wait, in seconds, as the
    /// supervisor last said, if it did.
    pub retry_after: Option<u32>,
    /// When the state was last set, in microseconds since the Unix epoch;
    /// 0 for a store that has never been told.
    pub since_micros: u64,
}

impl Store {
    /// The power state: awake, if the store has never been told.
    pub fn power(&self) -> Result<Power, Error> {
        let row: Option<(String, Option<i64>, Option<i64>, i64)> = self
            .conn
            .prepare_cached("SELECT state, battery, retry_after, since FROM power WHERE id = 1")?
            .query_row([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?;
        let Some((state, battery, retry_after, since)) = row else {
            return Ok(Power {
                state: PowerState::Awake,
                battery: None,
                retry_after: None,
                since_micros: 0,
            });
        };
        Ok(Power {
            state: PowerState::parse(&state).ok_or(Error::Corrupt("an unknown power state"))?,
            battery: battery.and_then(|b| u8::try_from(b).ok()),
            retry_after: retry_after.and_then(|r| u32::try_from(r).ok()),
            since_micros: u64::try_from(since).unwrap_or(0),
        })
    }

    /// Sets the power state, and how long a refused client should wait. The
    /// battery's charge is kept as it was.
    pub fn set_power(
        &self,
        state: PowerState,
        retry_after: Option<u32>,
        now_micros: u64,
    ) -> Result<(), Error> {
        let now = i64::try_from(now_micros).map_err(|_| Error::Corrupt("a time out of range"))?;
        self.conn
            .prepare_cached(
                "INSERT INTO power (id, state, retry_after, since) VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT (id) DO UPDATE SET state = ?1, retry_after = ?2, since = ?3",
            )?
            .execute((state.name(), retry_after, now))?;
        Ok(())
    }

    /// Keeps the battery's charge, in percent, as the supervisor read it.
    /// The state is kept as it was.
    pub fn set_battery(&self, percent: u8) -> Result<(), Error> {
        let percent = percent.min(100);
        self.conn
            .prepare_cached(
                "INSERT INTO power (id, state, battery, since) VALUES (1, 'awake', ?1, 0)
                 ON CONFLICT (id) DO UPDATE SET battery = ?1",
            )?
            .execute([percent])?;
        Ok(())
    }

    /// When the newest commit of any account here was made, from its
    /// revision, in microseconds since the Unix epoch. A clock earlier than
    /// this would make revisions that go backwards.
    pub fn newest_revision_micros(&self) -> Result<Option<u64>, Error> {
        let newest: Option<i64> = self
            .conn
            .prepare_cached("SELECT max(rev) FROM account")?
            .query_row([], |row| row.get(0))?;
        newest
            .map(|rev| rev_column(rev).map(|rev| rev.timestamp_micros()))
            .transpose()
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
    /// power goes. Waits its turn behind a write in progress.
    pub fn checkpoint(&self) -> Result<(), Error> {
        let (busy, _, _): (i64, i64, i64) =
            self.conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
        if busy != 0 {
            return Err(Error::Busy);
        }
        Ok(())
    }
}
