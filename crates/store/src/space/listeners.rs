//! The services that asked to be told of what happens in a space here.
//!
//! One registers with each credential it is given, for as long as that
//! credential is good, and does so again with the next. When it does not, its
//! registration has lapsed. Nothing happens then: at the next step of the
//! space's revision it is owed one word of that in place of the news, and after
//! that nothing more, except that the space was deleted. Both are owed until
//! they are taken or given up on, and so are in the tables with what they are
//! owed for.
//!
//! A renewal is only remembered at first, since one comes from every service
//! every few minutes and a sync for each would be most of what the disk does.
//! It is written once the row says that the registration has lapsed and
//! something is about to go by that. If the server stops before, a service may
//! be told that it has lapsed though it had renewed: it asks again, as it would
//! have to have done some minutes later.
//!
//! A registration counts as whoever's made it for as long as it is live,
//! whoever renews it: an app has one for all of its people, and none of them is
//! to answer for how many others use. Once it has lapsed, and whoever made it
//! has as many others as they may, it passes to the next it is renewed for who
//! has not. That is written at once.
//!
//! Who it counts as does not say who the service is there for. If it was made for
//! a stranger and is renewed for somebody who is known in the space, it is
//! remembered that it is there for them too, and it is told with those of others
//! who are known: see [`LiveListener::is_known`].

use super::host::policy_now;
use super::told::GIVE_UP_TRIES;
use super::{Bound, Hosted, Listener, LiveListener, Outcome, Owed, SpaceError, schema};
use crate::session::micros;
use crate::{Error, Store, rev_column};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_space::Policy;
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// The most registrations one space has, lapsed ones included. When all of
/// them are live nobody else is taken but somebody who is known in the space,
/// and then one of somebody who is not makes way.
pub const MAX_LISTENERS: usize = 64;

/// How many of them may have been made by somebody who did not say who they
/// are, so that they cannot keep those who did from being told.
pub const MAX_LISTENERS_UNNAMED: usize = 48;

/// How many one account, or one network, may have that have not lapsed.
pub const MAX_LISTENERS_EACH: usize = 4;

/// How long word is tried at least before it is given up on, in microseconds:
/// 72 hours, which is what proposal 0016 asks for. It takes [`GIVE_UP_TRIES`]
/// as well, so that a server that was asleep for most of the time has tried.
const GIVE_UP_MICROS: u64 = 72 * 60 * 60 * 1_000_000;

/// How many answers are remembered at most of each kind. There are more only
/// while the disk takes no writes.
const MAX_REMEMBERED: usize = 1_024;

/// `space_listener.owed`: nothing.
const NOTHING: i64 = 0;
/// Word that the registration has lapsed.
const EXPIRY: i64 = 1;
/// Word that the space was deleted.
const DELETION: i64 = 2;
/// Nothing any more: it has been told that it has lapsed.
const TOLD: i64 = 3;

/// The registrations that are owed word, by what their rows say. The 1 and the
/// 2 stand here as they do in the index `space_listener_owed`, or SQLite would
/// not use it and would read every registration.
macro_rules! owed_listeners {
    ($which:literal) => {
        concat!(
            "SELECT l.id, l.expires, l.owed, l.owed_since, l.tries, l.endpoint, l.token,
                    s.uri, s.rev, a.did
             FROM space_listener l JOIN space s ON s.id = l.space JOIN account a ON a.id = s.host
             WHERE l.owed IN (1, 2) AND a.status IS NULL AND ",
            $which,
            " ORDER BY l.id"
        )
    };
}

/// All of them.
const OWED_LISTENERS: &str = owed_listeners!("?1 IS NULL");
/// One of them, found by its number and not among all.
const OWED_LISTENER: &str = owed_listeners!("l.id = ?1");
const _: () = assert!(EXPIRY == 1 && DELETION == 2);

/// What is known of registrations and is not on disk yet, by their numbers.
#[derive(Debug, Default)]
pub(crate) struct Listening {
    /// Those that have been renewed.
    renewed: RefCell<BTreeMap<i64, Renewed>>,
    /// Those that have been told what they were owed, or refused to hear it,
    /// each with what that was and since when it was owed. If it cannot be
    /// written down, it is at least not said again for as long as the server
    /// runs.
    heard: RefCell<BTreeMap<i64, (i64, i64)>>,
    /// Those that were made for one person and renewed for another who is known in
    /// the space, each with until when. This is never written down: after a
    /// restart it is known again with the next renewal, some minutes later.
    for_known: RefCell<Vec<(i64, i64)>>,
}

/// A renewal.
#[derive(Debug, Clone, Copy)]
struct Renewed {
    /// When the registration ends now.
    until: i64,
    /// When it ended by the row. If the row says something else, it has been
    /// written since, and this no longer counts.
    over: i64,
}

impl Listening {
    /// What a renewal in memory makes of a row, if there is one that counts:
    /// when it ends. One of a space that was deleted is still owed word of
    /// that.
    fn renewal(&self, id: i64, expires: i64, owed: i64) -> Option<i64> {
        self.renewed
            .borrow()
            .get(&id)
            .filter(|renewed| renewed.over == expires && owed != DELETION)
            .map(|renewed| renewed.until)
    }

    /// Forgets what there is of a row that was written or deleted. A new one
    /// may have its number by then, of which nothing is remembered yet.
    fn forget(&self, id: i64) {
        self.renewed.borrow_mut().remove(&id);
        self.heard.borrow_mut().remove(&id);
        self.for_known.borrow_mut().retain(|(one, _)| *one != id);
    }

    /// Remembers that a registration has been renewed for somebody known in the
    /// space, and forgets of which that is over. With too many of them all are
    /// forgotten, and each is known again with its next renewal.
    fn is_now_for_known(&self, id: i64, until: i64, now: i64) {
        let mut for_known = self.for_known.borrow_mut();
        for_known.retain(|(_, until)| *until > now);
        if for_known.len() >= MAX_REMEMBERED {
            for_known.clear();
        }
        match for_known.iter_mut().find(|(one, _)| *one == id) {
            Some((_, there)) => *there = until.max(*there),
            None => for_known.push((id, until)),
        }
    }

    /// Whether a registration has been renewed for somebody known in the space,
    /// and that has not ended.
    fn is_for_known(&self, id: i64, now: i64) -> bool {
        let for_known = self.for_known.borrow();
        for_known
            .iter()
            .any(|(one, until)| *one == id && *until > now)
    }
}

/// A registration, as it stands with what is in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    id: i64,
    who: String,
    /// When it ends.
    expires: i64,
    /// What it is owed.
    owed: i64,
    /// Since when.
    since: i64,
    /// Whether this comes from memory, and the row says otherwise.
    renewed: bool,
}

impl Row {
    /// Whether it is told of what happens.
    fn is_live(&self, now: i64) -> bool {
        self.owed == NOTHING && self.expires > now
    }

    /// Whether whoever made it did not say who they are.
    fn is_unnamed(&self) -> bool {
        is_unnamed(&self.who)
    }
}

/// See [`Listener::who`].
fn is_unnamed(who: &str) -> bool {
    !who.starts_with("did:")
}

/// Whether one more live registration of the same `who` is one too many.
/// `but` is the one that is to be made live again, if it is not a new one.
fn has_enough(rows: &[Row], who: &str, but: Option<i64>, now: i64) -> bool {
    let live = rows
        .iter()
        .filter(|row| row.who == who && row.is_live(now) && Some(row.id) != but);
    live.count() >= MAX_LISTENERS_EACH
}

/// Which registration has to go for a new one by `who`: none if there is room.
/// An error if there is not and all of those whose place it could have are
/// live.
///
/// The one that goes first is that which was told longest ago that it has
/// lapsed, and has not come back since. After those that were told it is the
/// one that lapsed longest ago.
fn has_to_go(rows: &[Row], who: &str, now: i64) -> Result<Option<i64>, SpaceError> {
    let full = SpaceError::TooMany(Bound::Listeners);
    if has_enough(rows, who, None, now) {
        return Err(full);
    }
    let unnamed = rows.iter().filter(|row| row.is_unnamed()).count();
    // One that has not said who it is can only take the place of another such
    // when those have all of theirs.
    let among_unnamed = is_unnamed(who) && unnamed >= MAX_LISTENERS_UNNAMED;
    if !among_unnamed && rows.len() < MAX_LISTENERS {
        return Ok(None);
    }
    rows.iter()
        .filter(|row| !row.is_live(now) && (!among_unnamed || row.is_unnamed()))
        .min_by_key(|row| match row.owed {
            TOLD => (false, row.since, row.id),
            _ => (true, row.expires, row.id),
        })
        .map(|row| Some(row.id))
        .ok_or(full)
}

/// Owes word to every service that has registered, lapsed or not, that the
/// space was deleted.
pub(super) fn owe_deletion(tx: &Transaction<'_>, space: i64, now_micros: u64) -> Result<(), Error> {
    tx.execute(
        "UPDATE space_listener SET owed = ?2, owed_since = ?3, tries = 0 WHERE space = ?1",
        (space, DELETION, micros(now_micros)?),
    )?;
    Ok(())
}

/// Deletes a registration. What is remembered of it is forgotten once that is
/// done for good: see [`Listening::forget`].
fn drop_listener(tx: &Transaction<'_>, id: i64) -> Result<(), Error> {
    tx.prepare_cached("DELETE FROM space_listener WHERE id = ?1")?
        .execute([id])?;
    Ok(())
}

/// Whether anybody is still owed word that the space was deleted.
pub(super) fn deletion_owed(conn: &Connection, space: i64) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM space_listener WHERE space = ?1 AND owed = ?2")?
        .exists((space, DELETION))?)
}

/// Owes nobody word any more that the space was deleted, since it is there
/// again. A registration that has lapsed meanwhile is told so at the next step,
/// like any other.
pub(super) fn undelete(tx: &Transaction<'_>, space: i64) -> Result<(), Error> {
    tx.execute(
        "UPDATE space_listener SET owed = ?2, owed_since = NULL, tries = 0
         WHERE space = ?1 AND owed = ?3",
        (space, NOTHING, DELETION),
    )?;
    Ok(())
}

/// Refuses a space that has been deleted, by that name: one that listens to it
/// is to know.
fn not_deleted(conn: &Connection, space: &Hosted) -> Result<(), SpaceError> {
    match policy_now(conn, space)? {
        Some(_) => Ok(()),
        None => Err(SpaceError::Deleted),
    }
}

/// What the row of a registration says: its number, when it ends, and what it
/// is owed.
fn known(
    conn: &Connection,
    space: i64,
    endpoint: &str,
    token: &str,
) -> Result<Option<(i64, i64, i64)>, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT id, expires, owed FROM space_listener
             WHERE space = ?1 AND endpoint = ?2 AND token = ?3",
        )?
        .query_row((space, endpoint, token), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?)
}

/// The revision of a space.
fn space_rev(conn: &Connection, space: i64) -> Result<Option<Tid>, Error> {
    let rev: Option<i64> = conn
        .prepare_cached("SELECT rev FROM space WHERE id = ?1")?
        .query_row([space], |row| row.get(0))?;
    rev.map(rev_column).transpose()
}

/// Whether somebody is known in a space that is here: see
/// [`Store::space_knows`].
fn is_known(conn: &Connection, space: &Hosted, who: &str) -> Result<bool, Error> {
    let managed = matches!(space.policy(), Some(Policy::Managed { .. }));
    let mut known = conn.prepare_cached(
        "SELECT 1 WHERE EXISTS (SELECT 1 FROM account WHERE did = ?2 AND status IS NOT 'deleted')
           OR EXISTS (SELECT 1 FROM space_member WHERE space = ?1 AND did = ?2 AND read)
           OR (?3 AND EXISTS (SELECT 1 FROM space_writer
                              WHERE space = ?1 AND did = ?2 AND removed IS NULL))",
    )?;
    Ok(known.exists((space.id, who, managed))?)
}

/// Whether a registration passes to `who`, for whom it is renewed: if it has
/// lapsed, and whoever it counts as has as many others as they may, and `who`
/// has not. Else all of an app's people would be refused for how many one of
/// them has. Those who did not say who they are get no more places by it than
/// they may have.
fn passes_on(rows: &[Row], id: i64, who: &str, now: i64) -> bool {
    let unnamed = rows.iter().filter(|row| row.is_unnamed()).count();
    rows.iter().find(|row| row.id == id).is_some_and(|row| {
        !row.is_live(now)
            && has_enough(rows, &row.who, Some(id), now)
            && !has_enough(rows, who, Some(id), now)
            && (!is_unnamed(who) || row.is_unnamed() || unnamed < MAX_LISTENERS_UNNAMED)
    })
}

/// Which registration gives way to a new one of `who` when all there can be
/// are live. If that is somebody known in the space, and has not as many as
/// they may, it is one of somebody who is not: of whoever has the most of
/// those the one that ends first. An error if there is none.
fn gives_way(
    conn: &Connection,
    space: &Hosted,
    rows: &[Row],
    who: &str,
    now: i64,
) -> Result<i64, SpaceError> {
    let full = SpaceError::TooMany(Bound::Listeners);
    if has_enough(rows, who, None, now) || !is_known(conn, space, who)? {
        return Err(full);
    }
    let mut strangers = Vec::new();
    for row in rows {
        if !is_known(conn, space, &row.who)? {
            strangers.push(row);
        }
    }
    let has = |who: &str| strangers.iter().filter(|row| row.who == who).count();
    strangers
        .iter()
        .min_by_key(|row| (Reverse(has(&row.who)), row.expires, row.id))
        .map(|row| row.id)
        .ok_or(full)
}

impl Store {
    /// The registrations of a space, at most [`MAX_LISTENERS`], as they stand
    /// with what is in memory.
    fn registrations(&self, conn: &Connection, space: i64) -> Result<Vec<Row>, Error> {
        let mut stmt = conn.prepare_cached(
            "SELECT id, who, expires, owed, owed_since FROM space_listener WHERE space = ?1",
        )?;
        let mut found = stmt.query([space])?;
        let mut rows = Vec::new();
        while let Some(row) = found.next()? {
            let (id, expires, owed) = (row.get(0)?, row.get(2)?, row.get(3)?);
            let renewal = self.listening.renewal(id, expires, owed);
            rows.push(Row {
                id,
                who: row.get(1)?,
                expires: renewal.unwrap_or(expires),
                owed: renewal.map_or(owed, |_| NOTHING),
                since: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
                renewed: renewal.is_some(),
            });
        }
        Ok(rows)
    }

    /// Owes word to every service whose registration has lapsed and that has
    /// not been told so, inside the transaction of a step that it would have
    /// been told of.
    pub(super) fn lapse(
        &self,
        tx: &Transaction<'_>,
        space: i64,
        now_micros: u64,
    ) -> Result<(), Error> {
        let now = micros(now_micros)?;
        for row in self.registrations(tx, space)? {
            if row.owed == NOTHING && row.expires <= now {
                tx.prepare_cached(
                    "UPDATE space_listener SET expires = ?2, owed = ?3, owed_since = ?4, tries = 0
                     WHERE id = ?1",
                )?
                .execute((row.id, row.expires, EXPIRY, now))?;
            } else if row.renewed {
                // The row still says that it has lapsed, or is about to.
                tx.prepare_cached(
                    "UPDATE space_listener SET expires = ?2, owed = ?3, owed_since = NULL,
                       tries = 0
                     WHERE id = ?1 AND expires <= ?4",
                )?
                .execute((row.id, row.expires, NOTHING, now))?;
            }
        }
        Ok(())
    }

    /// Registers a service to be told of what happens in a space, or renews a
    /// registration, which its endpoint and its token make together. Answers
    /// with the space's revision, if it has one: what the service has not to
    /// have missed.
    ///
    /// A renewal is only remembered, unless the service was owed word or had
    /// been told that it had lapsed, or a registration that had lapsed passes to
    /// `who`. While writes are closed every renewal is, and a new registration is
    /// refused, as is one that would have to pass to somebody.
    ///
    /// Whether the service is there and knows the token is for the caller to
    /// have asked, unless [`Store::space_has_listener`].
    pub fn space_listen(
        &self,
        space: &Hosted,
        listener: Listener<'_>,
        now_micros: u64,
    ) -> Result<Option<Tid>, SpaceError> {
        let Listener {
            endpoint, token, ..
        } = listener;
        let who = listener.who;
        let (until, now) = (micros(listener.expires_micros)?, micros(now_micros)?);
        if let Some((id, expires, NOTHING)) = known(&self.conn, space.id, endpoint, token)? {
            let rows = self.registrations(&self.conn, space.id)?;
            if !passes_on(&rows, id, who, now) {
                return self.renew(space, id, who, (until, expires), &rows, now);
            }
        }
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let closed = match crate::power::open_for_writes(&tx) {
            Err(Error::WritesClosed) => true,
            other => other.map(|()| false)?,
        };
        not_deleted(&tx, space)?;
        // Again, now that nobody else can write.
        let row = known(&tx, space.id, endpoint, token)?;
        let rows = self.registrations(&tx, space.id)?;
        if closed {
            drop(tx);
            return match row {
                Some((id, expires, _)) => self.renew(space, id, who, (until, expires), &rows, now),
                None => Err(SpaceError::Store(Error::WritesClosed)),
            };
        }
        // The row that is not what is remembered of it any more.
        let written = match row {
            Some((id, _, _)) => {
                let had = rows.iter().find(|row| row.id == id);
                let had = had.ok_or(Error::Corrupt("a registration is not among its space's"))?;
                let who = if passes_on(&rows, id, who, now) {
                    who
                } else {
                    &had.who
                };
                if !had.is_live(now) && has_enough(&rows, who, Some(id), now) {
                    return Err(SpaceError::TooMany(Bound::Listeners));
                }
                tx.prepare_cached(
                    "UPDATE space_listener SET expires = ?2, owed = ?3, owed_since = NULL,
                       tries = 0, who = ?4
                     WHERE id = ?1",
                )?
                .execute((id, until.max(had.expires), NOTHING, who))?;
                Some(id)
            }
            None => {
                let goes = match has_to_go(&rows, who, now) {
                    Err(SpaceError::TooMany(_)) => Some(gives_way(&tx, space, &rows, who, now)?),
                    other => other?,
                };
                if let Some(id) = goes {
                    drop_listener(&tx, id)?;
                }
                tx.prepare_cached(
                    "INSERT INTO space_listener (space, endpoint, token, who, expires)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute((space.id, endpoint, token, who, until))?;
                goes
            }
        };
        let is_for_known = row.is_some() && is_known(&tx, space, who)?;
        // Read once the registration stands, so that nothing falls between.
        let rev = space_rev(&tx, space.id)?;
        tx.commit()?;
        if let Some(id) = written {
            self.listening.forget(id);
            if is_for_known {
                self.listening.is_now_for_known(id, until, now);
            }
        }
        Ok(rev)
    }

    /// Remembers that a registration has been renewed for `who` until later than
    /// it was, over what its row says. `rows` are all of its space's.
    fn renew(
        &self,
        space: &Hosted,
        id: i64,
        who: &str,
        (until, over): (i64, i64),
        rows: &[Row],
        now: i64,
    ) -> Result<Option<Tid>, SpaceError> {
        not_deleted(&self.conn, space)?;
        let row = rows.iter().find(|row| row.id == id);
        if let Some(row) = row {
            if !row.is_live(now) && has_enough(rows, &row.who, Some(id), now) {
                return Err(SpaceError::TooMany(Bound::Listeners));
            }
            if until > row.expires || row.owed != NOTHING {
                let full = {
                    let mut renewed = self.listening.renewed.borrow_mut();
                    renewed.insert(id, Renewed { until, over });
                    renewed.len() >= MAX_REMEMBERED
                };
                if full {
                    self.write_renewed()?;
                }
            }
            if row.who != who && is_known(&self.conn, space, who)? {
                self.listening.is_now_for_known(id, until, now);
            }
        }
        Ok(space_rev(&self.conn, space.id)?)
    }

    /// Writes down every renewal that is remembered. While writes are closed
    /// they stay remembered.
    fn write_renewed(&self) -> Result<(), Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        match crate::power::open_for_writes(&tx) {
            Err(Error::WritesClosed) => return Ok(()),
            other => other?,
        }
        {
            let mut write = tx.prepare(
                "UPDATE space_listener SET expires = ?2, owed = ?3, owed_since = NULL, tries = 0
                 WHERE id = ?1 AND expires = ?4 AND owed != ?5",
            )?;
            for (id, renewed) in &*self.listening.renewed.borrow() {
                write.execute((id, renewed.until, NOTHING, renewed.over, DELETION))?;
            }
        }
        tx.commit()?;
        self.listening.renewed.borrow_mut().clear();
        Ok(())
    }

    /// Whether somebody is known in a space that is here: whoever has an
    /// account here, as its authority does, who is on its list and may read
    /// it, and, where an app says who may, who writes in it. In a space that
    /// anybody may write in that says nothing, since a stranger is a writer
    /// by saying so once.
    pub fn space_knows(&self, space: &Hosted, who: Did<'_>) -> Result<bool, Error> {
        is_known(&self.conn, space, who.as_str())
    }

    /// Whether a service has registered with this endpoint and this token
    /// before, even if that has lapsed. It is then not asked again whether it
    /// knows of it.
    pub fn space_has_listener(
        &self,
        space: &Hosted,
        endpoint: &str,
        token: &str,
    ) -> Result<bool, Error> {
        Ok(known(&self.conn, space.id, endpoint, token)?.is_some())
    }

    /// Drops a registration, as when its service asks for a credential again
    /// for `who`, by the name [`Listener::who`] has, and is refused one. Nothing
    /// happens if there is none.
    ///
    /// An app has one for all of its people, and so whoever is refused may ask
    /// with one that is somebody else's. That stays: they answer for it, and it
    /// lapses if the app does not ask for them again. Those who did not say who
    /// they are cannot be told apart, since a network is not a person.
    ///
    /// While writes are closed it is only no longer renewed, and so lapses.
    pub fn space_unlisten(
        &self,
        space: &Hosted,
        endpoint: &str,
        token: &str,
        who: &str,
    ) -> Result<(), Error> {
        let Some((id, _, _)) = known(&self.conn, space.id, endpoint, token)? else {
            return Ok(());
        };
        let rows = self.registrations(&self.conn, space.id)?;
        let is_theirs = |row: &Row| row.who == who || row.is_unnamed() && is_unnamed(who);
        if !rows.iter().any(|row| row.id == id && is_theirs(row)) {
            return Ok(());
        }
        self.listening.forget(id);
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        match crate::power::open_for_writes(&tx) {
            Err(Error::WritesClosed) => return Ok(()),
            other => other?,
        }
        tx.prepare_cached(
            "DELETE FROM space_listener
             WHERE space = ?1 AND endpoint = ?2 AND token = ?3 AND owed != ?4",
        )?
        .execute((space.id, endpoint, token, DELETION))?;
        tx.commit()?;
        Ok(())
    }

    /// Forgets what is remembered of a space's registrations, before all of
    /// them are deleted. If that comes to nothing in the end, what is lost is
    /// that some were renewed in a space that was to be let go of.
    pub(super) fn forget_listeners(&self, tx: &Transaction<'_>, space: i64) -> Result<(), Error> {
        let mut stmt = tx.prepare_cached("SELECT id FROM space_listener WHERE space = ?1")?;
        let mut found = stmt.query([space])?;
        while let Some(row) = found.next()? {
            self.listening.forget(row.get(0)?);
        }
        Ok(())
    }

    /// The services that are to be told of what happens in a space, each with
    /// where it is told and its secret: those whose registrations have not
    /// ended. None while the space's authority, who tells them, is not active.
    pub fn space_listeners(
        &self,
        space: &str,
        now_micros: u64,
    ) -> Result<Vec<(String, String)>, Error> {
        let listening = self.listening_now(space, now_micros)?.into_iter();
        Ok(listening
            .map(|(_, listener)| (listener.endpoint, listener.token))
            .collect())
    }

    /// The same, each with when its registration ends and whether it is there for
    /// somebody known in the space.
    pub fn space_listening(
        &self,
        space: &str,
        now_micros: u64,
    ) -> Result<Vec<LiveListener>, Error> {
        let hosted = match SpaceRef::new(space) {
            Ok(space) => self.hosted_space(space)?,
            Err(_) => None,
        };
        let Some(hosted) = hosted else {
            return Ok(Vec::new());
        };
        let listening = self.listening_now(space, now_micros)?.into_iter();
        listening
            .map(|(who, mut listener)| {
                listener.is_known = listener.is_known || is_known(&self.conn, &hosted, &who)?;
                Ok(listener)
            })
            .collect()
    }

    /// The registrations of a space that have not ended, each with who made it.
    /// Whether that is somebody known is not looked at here, and only whether it
    /// has been renewed for somebody else who is.
    fn listening_now(
        &self,
        space: &str,
        now_micros: u64,
    ) -> Result<Vec<(String, LiveListener)>, Error> {
        let mut listeners = Vec::new();
        if !schema::present(&self.conn)? {
            return Ok(listeners);
        }
        let now = micros(now_micros)?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT l.id, l.expires, l.owed, l.who, l.endpoint, l.token
             FROM space s JOIN account a ON a.id = s.host JOIN space_listener l ON l.space = s.id
             WHERE s.uri = ?1 AND s.policy IS NOT NULL AND a.status IS NULL",
        )?;
        let mut found = stmt.query([space])?;
        while let Some(row) = found.next()? {
            let (id, expires, owed) = (row.get(0)?, row.get(1)?, row.get(2)?);
            let renewal = self.listening.renewal(id, expires, owed);
            let (expires, owed) = renewal.map_or((expires, owed), |until| (until, NOTHING));
            if owed == NOTHING && expires > now {
                let listener = LiveListener {
                    endpoint: row.get(4)?,
                    token: row.get(5)?,
                    expires_micros: u64::try_from(expires).unwrap_or(0),
                    is_known: self.listening.is_for_known(id, now),
                };
                listeners.push((row.get(3)?, listener));
            }
        }
        Ok(listeners)
    }

    /// The listeners' half of [`Store::space_each_owed`], or one of them.
    /// Returns whether `each` wants more.
    pub(super) fn each_owed_listener(
        &self,
        only: Option<i64>,
        each: &mut dyn FnMut(Owed) -> bool,
    ) -> Result<bool, Error> {
        let mut stmt = self.conn.prepare_cached(match only {
            None => OWED_LISTENERS,
            Some(_) => OWED_LISTENER,
        })?;
        let mut found = stmt.query([only])?;
        while let Some(row) = found.next()? {
            let (id, owed) = (row.get(0)?, row.get(2)?);
            let since: i64 = row.get::<_, Option<i64>>(3)?.unwrap_or(0);
            let heard = self.listening.heard.borrow().get(&id) == Some(&(owed, since));
            if heard || self.listening.renewal(id, row.get(1)?, owed).is_some() {
                continue;
            }
            let more = each(Owed::Listener {
                row: id,
                space: row.get(7)?,
                authority: row.get(9)?,
                endpoint: row.get(5)?,
                token: row.get(6)?,
                deleted: owed == DELETION,
                space_rev: row.get::<_, Option<i64>>(8)?.map(rev_column).transpose()?,
                owed_since: u64::try_from(since).ok(),
                tries: u32::try_from(row.get::<_, i64>(4)?).unwrap_or(u32::MAX),
            });
            if !more {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// What came of telling a service what it was owed: `deleted` and `since`
    /// say which word that was. If it is owed another by now, or none, nothing
    /// changes.
    ///
    /// A service that takes word of a lapse keeps its registration, and can
    /// renew it. One that will not hear it, or cannot be told for long enough,
    /// has none any more, and neither has one that knows the space is gone.
    pub(super) fn listener_outcome(
        &self,
        id: i64,
        deleted: bool,
        since: Option<u64>,
        outcome: Outcome,
        now_micros: u64,
    ) -> Result<(), Error> {
        let since = micros(since.unwrap_or(0))?;
        let what = if deleted { DELETION } else { EXPIRY };
        let still = |conn: &Connection| -> Result<Option<i64>, Error> {
            let found: Option<(i64, i64)> = conn
                .prepare_cached(
                    "SELECT tries, expires FROM space_listener
                     WHERE id = ?1 AND owed = ?2 AND owed_since = ?3",
                )?
                .query_row((id, what, since), |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            Ok(found
                .filter(|(_, expires)| self.listening.renewal(id, *expires, what).is_none())
                .map(|(tries, _)| tries))
        };
        if still(&self.conn)?.is_none() {
            return Ok(());
        }
        let has_failed = matches!(outcome, Outcome::Again | Outcome::TooSoon);
        if !has_failed {
            let mut heard = self.listening.heard.borrow_mut();
            if heard.len() >= MAX_REMEMBERED {
                heard.clear();
            }
            heard.insert(id, (what, since));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        match crate::power::open_for_writes(&tx) {
            // An answer is remembered, and a failure does not count: after
            // waking it is tried again.
            Err(Error::WritesClosed) => return Ok(()),
            other => other?,
        }
        let Some(tries) = still(&tx)? else {
            return Ok(());
        };
        let tries = tries.saturating_add(1);
        let long = since <= micros(now_micros.saturating_sub(GIVE_UP_MICROS))?;
        let is_gone = match outcome {
            Outcome::Told if !deleted => {
                tx.prepare_cached(
                    "UPDATE space_listener SET owed = ?2, owed_since = ?3, tries = 0 WHERE id = ?1",
                )?
                .execute((id, TOLD, micros(now_micros)?))?;
                false
            }
            _ if has_failed && !(long && tries >= GIVE_UP_TRIES && outcome == Outcome::Again) => {
                tx.prepare_cached("UPDATE space_listener SET tries = ?2 WHERE id = ?1")?
                    .execute((id, tries))?;
                false
            }
            _ => {
                drop_listener(&tx, id)?;
                true
            }
        };
        tx.commit()?;
        if is_gone {
            self.listening.forget(id);
        } else {
            // A renewal stays remembered: it does not count while word is owed
            // that the space was deleted, and does again once the space is back.
            self.listening.heard.borrow_mut().remove(&id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that slips a parameter in, or says it in other words, would read
    /// every registration again and nobody would hear of it.
    #[test]
    fn those_that_are_owed_word_are_found_by_their_index() {
        let plan = schema::plan(OWED_LISTENERS);
        assert!(
            plan[0].contains("SCAN l USING INDEX space_listener_owed"),
            "{plan:?}"
        );
        assert!(!plan.iter().any(|step| step.contains("TEMP B-TREE")));
    }
}
