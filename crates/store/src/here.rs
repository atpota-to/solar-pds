//! What there is on this box, for its owner to look at: the accounts, and how much room
//! all of it takes.
//!
//! It is read when somebody asks and kept nowhere. The store is busy meanwhile, so what
//! would have it go through every record is not asked: how many there are, and how large.
//! An account that was deleted is not among them, though its row is there still.

use crate::oauth::idle_since;
use crate::session::micros;
use crate::{Error, SPARE_BYTES, Store};
use std::path::PathBuf;

/// An account, as whoever has the box sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountHere {
    /// Its DID.
    pub did: String,
    /// Its handle, if it has one yet.
    pub handle: Option<String>,
    /// Whether it is switched on.
    pub active: bool,
    /// When its records last changed, in microseconds since the Unix epoch, if it has any.
    pub wrote: Option<u64>,
    /// How many apps are signed in to it, by OAuth or with an app password. Those that
    /// share an app password cannot be told apart, and are one.
    pub apps: u64,
    /// How large its pictures and videos are together, in bytes.
    pub file_bytes: u64,
}

/// What there is here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllHere {
    /// The first of the accounts, by when they came.
    pub accounts: Vec<AccountHere>,
    /// Whether there are more of them.
    pub more: bool,
    /// How large the store is, in bytes, with what is not folded back into it yet.
    pub store_bytes: u64,
    /// How large the pictures and videos of all accounts are.
    pub file_bytes: u64,
    /// Whether the [room kept for a full disk](SPARE_BYTES) is there whole.
    pub has_spare: bool,
}

impl Store {
    /// Looks at what there is here, and at no more than `most` accounts one by one.
    pub fn here(&self, now_micros: u64, most: usize) -> Result<AllHere, Error> {
        // What counts as signed in is what the pages list of an account. A revision is the
        // time it was made at, and ten bits more. How large all files are is asked once,
        // since it is the same for each.
        let mut stmt = self.conn.prepare_cached(
            "SELECT (SELECT sum(size) FROM blob), did, handle, status IS NULL,
               iif(EXISTS (SELECT 1 FROM record WHERE account = a.id), rev >> 10, NULL),
               (SELECT count(*) FROM oauth_session WHERE account = a.id AND generation > 0
                  AND expires > ?1 AND (key_checked IS NULL OR refreshed > ?2))
               + (SELECT count(DISTINCT app_password) FROM refresh_token
                  WHERE account = a.id AND next_id IS NULL AND expires > ?1),
               (SELECT sum(size) FROM blob WHERE account = a.id)
             FROM account a WHERE status IS NOT 'deleted' ORDER BY id",
        )?;
        let mut rows = stmt.query((micros(now_micros)?, idle_since(now_micros)?))?;
        let bytes = |path: PathBuf| std::fs::metadata(path).map_or(0, |meta| meta.len());
        let mut log = self.path.clone().into_os_string();
        log.push("-wal");
        let mut here = AllHere {
            accounts: Vec::new(),
            more: false,
            store_bytes: bytes(self.path.clone()) + bytes(log.into()),
            file_bytes: 0,
            has_spare: bytes(crate::spare::beside(&self.path)) >= SPARE_BYTES,
        };
        while let Some(row) = rows.next()? {
            // None of these can be negative, and none is there where there is nothing.
            let number = |column| {
                let number: Option<i64> = row.get(column)?;
                Ok::<_, Error>(number.and_then(|number| u64::try_from(number).ok()))
            };
            here.file_bytes = number(0)?.unwrap_or(0);
            here.more = here.accounts.len() == most;
            if here.more {
                break;
            }
            here.accounts.push(AccountHere {
                did: row.get(1)?,
                handle: row.get(2)?,
                active: row.get(3)?,
                wrote: number(4)?,
                apps: number(5)?.unwrap_or(0),
                file_bytes: number(6)?.unwrap_or(0),
            });
        }
        Ok(here)
    }
}
