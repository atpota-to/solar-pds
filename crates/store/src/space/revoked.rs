//! The credentials that no longer count for repos here, because the authority
//! of the space they are for has taken them back.
//!
//! A credential ends by itself within the hour, so that is all the longer it is
//! remembered. Kept is not its id but the start of a hash of it, since the id is
//! as long as whoever made it liked.

use super::{Bound, SpaceError, schema};
use crate::session::micros;
use crate::{Error, Store};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::sha256;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// The most credentials that can be taken back for one space at once.
pub const MAX_REVOKED: usize = 1_000;

/// How long one is remembered, in microseconds: 65 minutes. A credential for a
/// space lasts an hour at most, and its times are judged with a little to
/// spare.
const REMEMBER_MICROS: u64 = 65 * 60 * 1_000_000;

/// What the row of a credential goes by: the start of the hash of its id.
type Short = [u8; 16];

/// Those taken back while nothing could be written, by space and id, each with
/// until when. There are at most [`MAX_REVOKED`] of all spaces together, and
/// whoever sent them was told to send them again.
#[derive(Debug, Default)]
pub(crate) struct Revoked(RefCell<BTreeMap<(String, Short), i64>>);

impl Revoked {
    /// Remembers some of one space until a time, unless that would be too
    /// many. Those that have ended go.
    fn remember(
        &self,
        space: &str,
        ids: &[Short],
        (now, until): (i64, i64),
    ) -> Result<(), SpaceError> {
        let mut all = self.0.borrow_mut();
        all.retain(|_, until| *until > now);
        let mut new = ids.to_vec();
        new.retain(|id| !all.contains_key(&(space.to_owned(), *id)));
        new.sort_unstable();
        new.dedup();
        if all.len() + new.len() > MAX_REVOKED {
            return Err(SpaceError::TooMany(Bound::Revoked));
        }
        all.extend(ids.iter().map(|id| ((space.to_owned(), *id), until)));
        Ok(())
    }

    /// Whether one is remembered.
    fn has(&self, space: &str, id: Short) -> bool {
        let all = self.0.borrow();
        !all.is_empty() && all.contains_key(&(space.to_owned(), id))
    }
}

/// See [`Short`].
fn short(jti: &str) -> Short {
    let mut id = [0; 16];
    for (to, from) in id.iter_mut().zip(sha256(jti.as_bytes())) {
        *to = from;
    }
    id
}

/// Whether an account here has a repo in a space: nobody else's credentials
/// for it are ever shown here.
fn has_repo(conn: &Connection, space: &str) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM space s CROSS JOIN account a
             JOIN space_repo r ON r.account = a.id AND r.space = s.id
             WHERE s.uri = ?1 LIMIT 1",
        )?
        .query_row([space], |_| Ok(()))
        .optional()?
        .is_some())
}

impl Store {
    /// Whether anybody with an account here has a repo in a space.
    pub fn space_has_repo(&self, space: &str) -> Result<bool, Error> {
        Ok(schema::present(&self.conn)? && has_repo(&self.conn, space)?)
    }

    /// Remembers that a space's authority has taken credentials back, by their
    /// ids, for 65 minutes: longer than any lasts. Nothing happens for a space
    /// that nobody here has a repo in.
    ///
    /// They count from here on also when this fails with
    /// [`Error::WritesClosed`], but only until the server stops. So whoever
    /// sent them is to be told that it has not worked, and to send them again.
    pub fn space_revoke(
        &self,
        space: &str,
        jtis: &[&str],
        now_micros: u64,
    ) -> Result<(), SpaceError> {
        if jtis.is_empty() || !self.space_has_repo(space)? {
            return Ok(());
        }
        if jtis.len() > MAX_REVOKED {
            return Err(SpaceError::TooMany(Bound::Revoked));
        }
        let ids: Vec<Short> = jtis.iter().map(|jti| short(jti)).collect();
        let now = micros(now_micros)?;
        let until = micros(now_micros.saturating_add(REMEMBER_MICROS))?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        match crate::power::open_for_writes(&tx) {
            Err(Error::WritesClosed) => {
                self.revoked.remember(space, &ids, (now, until))?;
                return Err(SpaceError::Store(Error::WritesClosed));
            }
            other => other?,
        }
        // Of every space, so that nothing is left of one that is never heard
        // of again.
        tx.execute("DELETE FROM space_revoked WHERE until <= ?1", [now])?;
        for id in &ids {
            tx.prepare_cached(
                "INSERT INTO space_revoked (space, jti, until) VALUES (?1, ?2, ?3)
                 ON CONFLICT (space, jti) DO UPDATE SET until = excluded.until",
            )?
            .execute((space, id.as_slice(), until))?;
        }
        let all: i64 = tx
            .prepare_cached("SELECT count(*) FROM space_revoked WHERE space = ?1")?
            .query_row([space], |row| row.get(0))?;
        if usize::try_from(all).is_ok_and(|all| all > MAX_REVOKED) {
            return Err(SpaceError::TooMany(Bound::Revoked));
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether a credential for a space has been taken back. That is of
    /// interest while the credential would otherwise count, and not known for
    /// long after.
    pub fn space_is_revoked(&self, space: &str, jti: &str) -> Result<bool, Error> {
        if !schema::present(&self.conn)? {
            return Ok(false);
        }
        let id = short(jti);
        Ok(self.revoked.has(space, id)
            || self
                .conn
                .prepare_cached("SELECT 1 FROM space_revoked WHERE space = ?1 AND jti = ?2")?
                .exists((space, id.as_slice()))?)
    }
}
