//! OAuth's part of the store: the password an account's owner approves an
//! app with, the sessions the apps approved have, and what must be settled
//! in one transaction for each.
//!
//! The rules of the protocol are not here. They are in `crates/oauth` and
//! the server, which look at a session and say what becomes of it. What is
//! here is that they are given the session as it is at that moment and that
//! nothing comes between their looking and the writing: the page that
//! approves an app fetches things first, and the command line is another
//! process, so whatever was read before may no longer be so.
//!
//! None of it is refused while writes are closed for want of power, as
//! signing in with an app password is not, so that apps stay signed in
//! through a night.

use crate::codes::CODES;
use crate::row::Row;
use crate::session::{base32_groups, micros, password_hash, random};
use crate::{Account, Error, Store, account_row};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

/// What names a session: sixteen random bytes. Not a secret, since a token
/// needs a MAC as well.
pub type SessionId = [u8; 16];

const MINUTE: u64 = 60 * 1_000_000;
const DAY: u64 = 24 * 60 * MINUTE;

/// How long after an approval its code is good, in microseconds, and so for
/// how long pressing Allow again answers with the same one.
pub const CODE_MICROS: u64 = 5 * MINUTE;

/// The most sessions one account may have, codes not yet brought among them.
pub const MAX_OAUTH_SESSIONS: u32 = 200;

/// The most a session's texts may come to together. What the server lets
/// through is under it: a request that fits an address of 12,000 bytes, a
/// client id of 8 KiB, and 32 KiB of scopes.
const MAX_TEXT: usize = 64 * 1024;

/// Codes nobody brought are cleared after this. Twice as long as they are
/// good for: it is also how long a code brought again ends its session.
const KEEP_CODES: u64 = 10 * MINUTE;

/// How long a challenge stays used.
const KEEP_CHALLENGES: u64 = DAY;

/// How long the session of an app that has a key lasts unused: `crates/oauth`
/// refuses it from then, and here it is neither listed nor counted.
pub const KEYED_IDLE: u64 = 90 * DAY;

/// How long a session that is over is kept: it is refused by its age, so
/// leaving it costs only its bytes, and a clock put right brings it back.
const KEEP_OVER: u64 = 30 * DAY;

/// A clock further past the newest thing written than this is not trusted to
/// say what is old enough to clear. No longer than sessions that are over are
/// kept: a clock that is wrong by less then clears no session that is not
/// over by the right one too.
const CLOCK_TRUSTED: u64 = KEEP_OVER;

/// Which of the passwords made here a text has the shape of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordShape {
    /// The account password, which approves an app on this server's page.
    Account,
    /// An app password, which signs in an app that asks for a password.
    App,
    /// The pass of a door, which signs in a tool that moves an account.
    MovePass,
    /// The code that has an account's operation signed at a door out.
    MoveCode,
}

/// The password for an account that these bits make, of which nobody may know any: twenty
/// letters, which take 100 of them.
pub fn account_password(bits: &[u8; 13]) -> String {
    base32_groups(bits, 5)
}

/// Which kind of password a text looks like, whether or not it is anybody's:
/// so that someone who gives one where the other is meant can be told so.
/// Nothing is looked up.
pub fn password_shape(text: &str) -> Option<PasswordShape> {
    let text = text.trim();
    let (group, shape) = match text.len() {
        23 => (5, PasswordShape::Account),
        19 => (4, PasswordShape::App),
        27 => (6, PasswordShape::MovePass),
        26 => (8, PasswordShape::MoveCode),
        _ => return None,
    };
    let right = text.bytes().enumerate().all(|(i, byte)| {
        if i % (group + 1) == group {
            byte == b'-'
        } else {
            byte.is_ascii_alphabetic() || matches!(byte, b'2'..=b'7')
        }
    });
    right.then_some(shape)
}

/// The key an app signs its assertions with, for one that has a key: what is
/// needed to check them with nothing fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientKey {
    /// The key's id in the app's document (`kid`).
    pub id: String,
    /// Its first coordinate, in base64url.
    pub x: String,
    /// Its second.
    pub y: String,
}

/// An OAuth session, or a code that has not been brought yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OauthSession {
    /// What names it.
    pub id: SessionId,
    /// The account it is for, as it is now.
    pub account: Account,
    /// The app.
    pub client_id: String,
    /// The app's own key, for one that has one.
    pub client_key: Option<ClientKey>,
    /// When the app's document was last seen to list that key.
    pub key_checked: Option<u64>,
    /// The thumbprint of the key its proofs are signed with, once known.
    pub dpop_jkt: Option<String>,
    /// The scopes the app asked for, as it wrote them.
    pub asked: String,
    /// What they came to when the owner approved: what the session may do.
    pub scope: String,
    /// Where the code was sent, until it is brought.
    pub redirect_uri: Option<String>,
    /// The PKCE challenge, until the code is brought.
    pub challenge: Option<String>,
    /// Whether the app may refresh.
    pub refreshes: bool,
    /// 0 for a code not brought yet; then the generation of the refresh
    /// token that is current.
    pub generation: u32,
    /// The generation of the refresh token that was last brought, or 0. Those
    /// after it, up to `generation`, were given out and have not come back.
    pub brought: u32,
    /// When the owner approved it, in microseconds since 1970, as all times
    /// here are.
    pub created: u64,
    /// When it was last refreshed, or the code brought, or approved.
    pub refreshed: u64,
    /// When it is over, however it is used. That of an app with a key is over
    /// sooner if it goes 90 days without being refreshed.
    pub expires: u64,
}

/// What an approval makes a session of.
#[derive(Debug, Clone)]
pub struct NewSession<'a> {
    /// The app.
    pub client_id: &'a str,
    /// The key the app showed it has, for one that has one.
    pub client_key: Option<&'a ClientKey>,
    /// The thumbprint of the key of the proof that came with the request, if
    /// one did.
    pub dpop_jkt: Option<&'a str>,
    /// The scopes asked for, as they were written.
    pub asked: &'a str,
    /// What they come to.
    pub scope: &'a str,
    /// Where the code is sent.
    pub redirect_uri: &'a str,
    /// The PKCE challenge.
    pub challenge: &'a str,
    /// Whether the app may refresh.
    pub refreshes: bool,
    /// When the session is over, however it is used.
    pub expires: u64,
}

/// What became of an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approved {
    /// The session was made, and its code can be given out.
    Made(SessionId),
    /// This same approval was made a moment ago and its code has not been
    /// brought: Allow was pressed twice, and the same code is the answer.
    Again(SessionId),
    /// The request has been approved before, and is over.
    Used,
    /// The password is not the account's, or is no longer.
    WrongPassword,
}

/// What becomes of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Nothing. Nothing is written.
    Keep,
    /// It ends.
    End,
    /// Its code was brought, or it was refreshed. Either way the code's
    /// redirect URI and challenge are of no more use, and are cleared.
    Move {
        /// The generation it goes to: a later one than it is at, or the
        /// same if only its times are to change. Never 0, which is a code
        /// that nobody has brought.
        generation: u32,
        /// The generation of the refresh token that was brought, or 0 if it
        /// was the code.
        brought: u32,
        /// The thumbprint of the key its proofs are signed with, which stays
        /// as it is once there is one.
        jkt: String,
        /// When the app last came for tokens. One earlier than the session
        /// has already is passed over.
        refreshed: u64,
        /// When it is over: sooner than was said at its approval, if the app
        /// may not refresh and so has only the access token it gets here.
        expires: u64,
        /// When the app's document was last seen to list its key.
        key_checked: Option<u64>,
    },
}

/// The newest time written down, by the newest commit or the last event.
pub(crate) fn newest_written(conn: &Connection) -> Result<u64, Error> {
    Ok(crate::power::newest_written(conn)?.unwrap_or(0))
}

/// A time from a column.
fn time_column(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// A session's id from a column.
fn id_column(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionId> {
    row.get(0)
}

/// The session named `id`, with its account.
fn read_session(conn: &Connection, id: &SessionId) -> Result<Option<OauthSession>, Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.id, a.did, a.commit_cid, a.rev, a.data_cid, a.handle,
                s.generation, s.refreshes, s.created, s.refreshed, s.expires, s.key_checked,
                s.dpop_jkt, s.key_id, s.key_x, s.key_y, s.client_id, s.redirect_uri,
                s.challenge, s.asked, s.scope, s.brought
         FROM oauth_session s JOIN account a ON a.id = s.account WHERE s.id = ?1",
    )?;
    let mut rows = stmt.query([id.as_slice()])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let client_key = match (row.get(13)?, row.get(14)?, row.get(15)?) {
        (Some(id), Some(x), Some(y)) => Some(ClientKey { id, x, y }),
        (None, None, None) => None,
        // Taking it for an app without a key would ask less of it.
        _ => return Err(Error::Corrupt("part of a client's key is missing")),
    };
    Ok(Some(OauthSession {
        id: *id,
        account: account_row(row)?,
        client_id: row.get(16)?,
        client_key,
        key_checked: row.get::<_, Option<i64>>(11)?.map(time_column),
        dpop_jkt: row.get(12)?,
        asked: row.get(19)?,
        scope: row.get(20)?,
        redirect_uri: row.get(17)?,
        challenge: row.get(18)?,
        refreshes: row.get(7)?,
        generation: row.get(6)?,
        brought: row.get(21)?,
        created: time_column(row.get(8)?),
        refreshed: time_column(row.get(9)?),
        expires: time_column(row.get(10)?),
    }))
}

/// The time a session of an app with a key must have been refreshed after not
/// to be over by `now`.
pub(crate) fn idle_since(now: u64) -> Result<i64, Error> {
    micros(now.saturating_sub(KEYED_IDLE))
}

/// Clears what is of no more use, before a session is made: there are no
/// timers, so this is when.
///
/// Not while writes are closed, when the clock may not be right yet, nor when
/// it is so far past the newest thing written that it may be wrong: a clock
/// months ahead would take every session for one long over, and what is left
/// uncleared is refused by its age all the same.
fn clear_old(tx: &Transaction<'_>, now: u64) -> Result<(), Error> {
    match crate::power::open_for_writes(tx) {
        Err(Error::WritesClosed) => return Ok(()),
        other => other?,
    }
    if now > newest_written(tx)?.saturating_add(CLOCK_TRUSTED) {
        return Ok(());
    }
    let before = |age: u64| micros(now.saturating_sub(age));
    tx.prepare_cached(
        "DELETE FROM oauth_session WHERE (generation = 0 AND created < ?1) OR expires < ?2
            OR (key_checked IS NOT NULL AND refreshed < ?3)",
    )?
    .execute((
        before(KEEP_CODES)?,
        before(KEEP_OVER)?,
        before(KEYED_IDLE + KEEP_OVER)?,
    ))?;
    tx.prepare_cached("DELETE FROM oauth_challenge WHERE used < ?1")?
        .execute([before(KEEP_CHALLENGES)?])?;
    Ok(())
}

/// What says in the table of used challenges that `account` has used this one.
/// Whoever sees somebody's request on its way can read the challenge in it, and
/// so have it used for an account of their own, which must not use it up for
/// anybody else.
fn used_by(account: &Account, challenge: &str) -> String {
    format!("{} {challenge}", account.did)
}

/// Whether what `new` would make is what `there` is, all but when: the same
/// request, approved again. Its owner and its challenge are known to be the
/// same.
fn same_approval(there: &OauthSession, new: &NewSession<'_>) -> bool {
    there.client_id == new.client_id
        && there.client_key.as_ref() == new.client_key
        && there.dpop_jkt.as_deref() == new.dpop_jkt
        && there.asked == new.asked
        && there.scope == new.scope
        && there.redirect_uri.as_deref() == Some(new.redirect_uri)
        && there.refreshes == new.refreshes
}

/// Ends every way in to an account that anybody was given: its app passwords and what was
/// signed in with them, its own password, and the sessions of apps. For an account that has
/// moved: whoever could write as it before is not asked for again.
pub(crate) fn end_sign_ins(tx: &Transaction<'_>, account: i64) -> Result<(), Error> {
    for sql in [
        "DELETE FROM app_password WHERE account = ?1",
        "DELETE FROM refresh_token WHERE account = ?1",
        "DELETE FROM account_password WHERE account = ?1",
    ] {
        tx.execute(sql, [account])?;
    }
    end_all(tx, account).map(|_| ())
}

/// Ends every session of an account, and gives back what named them.
fn end_all(conn: &Connection, account: i64) -> Result<Vec<SessionId>, Error> {
    let mut stmt =
        conn.prepare_cached("DELETE FROM oauth_session WHERE account = ?1 RETURNING id")?;
    let ids = stmt.query_map([account], id_column)?;
    Ok(ids.collect::<Result<_, _>>()?)
}

impl Store {
    /// The time to judge OAuth's ages by: the clock's, `wall_micros`, or the
    /// newest time the store has written down if that is later. A board with
    /// no clock of its own can wake in 1970, and time must not run
    /// backwards for a session because of it.
    pub fn oauth_now(&self, wall_micros: u64) -> Result<u64, Error> {
        Ok(self.oauth_newest()?.max(wall_micros))
    }

    /// The newest time the store has written down of a commit or an event.
    ///
    /// The sessions' own times are not among them. One app that was signed in
    /// to while the clock was ahead would else take every other with it as
    /// soon as the clock is a second behind. How late it is for a session by
    /// what its own row says is for that session alone.
    pub fn oauth_newest(&self) -> Result<u64, Error> {
        newest_written(&self.conn)
    }

    /// Makes the account's password, in place of the one it had if it had
    /// one, and returns it: the only time it is ever seen. The apps approved
    /// with the one before are signed out, unless `keep_sessions`.
    ///
    /// The codes it signed in with are gone after it, if it had them. This is for whoever has
    /// the machine, and is what helps somebody who has lost their phone.
    ///
    /// Refused if the store's files can be read by other users.
    pub fn set_account_password(
        &self,
        account: &Account,
        keep_sessions: bool,
        now_micros: u64,
    ) -> Result<String, Error> {
        let password = account_password(&random()?);
        self.replace_password(account, &password, [keep_sessions, false], now_micros)?;
        Ok(password)
    }

    /// The same with a password that [`account_password`] has made, for whoever has to have
    /// seen it before it counts. The codes stay as they are. Refused if it is of another shape.
    pub fn set_account_password_to(
        &self,
        account: &Account,
        password: &str,
        keep_sessions: bool,
        now_micros: u64,
    ) -> Result<(), Error> {
        if password_shape(password) != Some(PasswordShape::Account) {
            return Err(Error::BadKey);
        }
        self.replace_password(account, password, [keep_sessions, true], now_micros)
    }

    fn replace_password(
        &self,
        account: &Account,
        password: &str,
        [keep_sessions, keep_codes]: [bool; 2],
        now_micros: u64,
    ) -> Result<(), Error> {
        self.check_private()?;
        let hash = password_hash(&account.did, password);
        self.ending(|tx| {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO account_password (account, hash, made)
                 VALUES (?1, ?2, ?3)",
            )?
            .execute((account.id, hash.as_slice(), micros(now_micros)?))?;
            if !keep_codes {
                Row::remove(tx, CODES, &account.did)?;
            }
            if !keep_sessions {
                end_all(tx, account.id)?;
            }
            Ok(())
        })
    }

    /// Takes the account's password away, so that no app can be approved,
    /// and signs out every app that was. Returns whether there was one.
    pub fn remove_account_password(&self, account: &Account) -> Result<bool, Error> {
        self.ending(|tx| {
            let gone = tx
                .prepare_cached("DELETE FROM account_password WHERE account = ?1")?
                .execute([account.id])?;
            end_all(tx, account.id)?;
            Ok(gone > 0)
        })
    }

    /// What is kept of the account's password, if it has one: a hash that is
    /// another for every password made.
    pub fn account_password_hash(&self, account: &Account) -> Result<Option<[u8; 32]>, Error> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT p.hash FROM account_password p JOIN account a ON a.id = p.account
                 WHERE a.id = ?1 AND a.did = ?2",
            )?
            .query_row((account.id, &account.did), |row| row.get(0))
            .optional()?)
    }

    /// Checks the account's password. If it is right, what is kept of it is
    /// returned, for [`Store::approve`] to compare again: the password may be
    /// changed in between. Capitals and spaces around it do not matter.
    pub fn check_account_password(
        &self,
        account: &Account,
        password: &str,
    ) -> Result<Option<[u8; 32]>, Error> {
        // Whatever was typed, only something of the right length is hashed.
        if password_shape(password) != Some(PasswordShape::Account) {
            return Ok(None);
        }
        let hash = password_hash(&account.did, &password.trim().to_ascii_lowercase());
        Ok(self
            .account_password_hash(account)?
            .filter(|kept| *kept == hash))
    }

    /// Whether this account has approved a request with this challenge already.
    pub fn oauth_challenge_used(&self, account: &Account, challenge: &str) -> Result<bool, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT 1 FROM oauth_challenge WHERE challenge = ?1")?
            .query_row([used_by(account, challenge)], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Makes the session an owner has approved, as a code to be brought.
    ///
    /// `password_hash` is what [`Store::check_account_password`] returned,
    /// and `now_micros` is [`Store::oauth_now`]'s. In one transaction: the
    /// password is still that one, this account has not used the challenge, the
    /// session is made, and the challenge is used. Unless the answer is
    /// [`Approved::Made`], nothing is written.
    pub fn approve(
        &self,
        account: &Account,
        password_hash: &[u8; 32],
        new: &NewSession<'_>,
        now_micros: u64,
    ) -> Result<Approved, Error> {
        let key = new.client_key;
        let texts = [
            new.client_id,
            new.asked,
            new.scope,
            new.redirect_uri,
            new.challenge,
            new.dpop_jkt.unwrap_or_default(),
            key.map_or("", |key| &key.id),
            key.map_or("", |key| &key.x),
            key.map_or("", |key| &key.y),
        ];
        if texts.iter().map(|text| text.len()).sum::<usize>() > MAX_TEXT {
            return Err(Error::TooLong);
        }
        let now = micros(now_micros)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if self.account_password_hash(account)?.as_ref() != Some(password_hash) {
            return Ok(Approved::WrongPassword);
        }
        clear_old(&tx, now_micros)?;
        let used = used_by(account, new.challenge);
        let before: Option<SessionId> = tx
            .prepare_cached("SELECT session FROM oauth_challenge WHERE challenge = ?1")?
            .query_row([&used], id_column)
            .optional()?;
        if let Some(id) = before {
            let again = read_session(&tx, &id)?.is_some_and(|there| {
                there.generation == 0
                    && now_micros.saturating_sub(there.created) <= CODE_MICROS
                    && same_approval(&there, new)
            });
            return Ok(if again {
                Approved::Again(id)
            } else {
                Approved::Used
            });
        }
        // Room for this one, made before it is there: were it cleared with
        // the rest, it could be the one to go, if a clock once ahead made
        // the others look newer. Those that are over go first.
        tx.prepare_cached(
            "DELETE FROM oauth_session WHERE id IN
               (SELECT id FROM oauth_session WHERE account = ?1
                ORDER BY expires > ?3 AND (key_checked IS NULL OR refreshed > ?4) DESC,
                    refreshed DESC, id LIMIT -1 OFFSET ?2)",
        )?
        .execute((
            account.id,
            MAX_OAUTH_SESSIONS - 1,
            now,
            micros(now_micros.saturating_sub(KEYED_IDLE))?,
        ))?;
        let id: SessionId = random()?;
        tx.prepare_cached(
            "INSERT INTO oauth_session (id, account, generation, brought, refreshes, created,
                refreshed, expires, key_checked, dpop_jkt, key_id, key_x, key_y, client_id,
                redirect_uri, challenge, asked, scope)
             VALUES (?1, ?2, 0, 0, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        )?
        .execute((
            id.as_slice(),
            account.id,
            new.refreshes,
            now,
            micros(new.expires)?,
            key.map(|_| now),
            new.dpop_jkt,
            key.map(|key| &key.id),
            key.map(|key| &key.x),
            key.map(|key| &key.y),
            new.client_id,
            new.redirect_uri,
            new.challenge,
            new.asked,
            new.scope,
        ))?;
        tx.prepare_cached(
            "INSERT INTO oauth_challenge (challenge, session, used) VALUES (?1, ?2, ?3)",
        )?
        .execute((used, id.as_slice(), now))?;
        tx.commit()?;
        Ok(Approved::Made(id))
    }

    /// The session with this id, whether or not it is over: one row, found
    /// by its key, with its account's.
    pub fn oauth_session(&self, id: &SessionId) -> Result<Option<OauthSession>, Error> {
        read_session(&self.conn, id)
    }

    /// Settles what becomes of a session, in one transaction. `decide` is
    /// shown it as it is with nobody else able to change it, and what it
    /// answers is done. Returns the session as it then is, or as it was if it
    /// has ended; `None`, with `decide` not asked, if there is none.
    ///
    /// `decide` must be quick and must not use the store: every other write
    /// waits for it. With [`Change::Keep`] nothing is written, and the
    /// storage is not made to sync.
    pub fn turn(
        &self,
        id: &SessionId,
        decide: impl FnOnce(&OauthSession) -> Change,
    ) -> Result<Option<OauthSession>, Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let Some(mut session) = read_session(&tx, id)? else {
            return Ok(None);
        };
        match decide(&session) {
            Change::Keep => return Ok(Some(session)),
            Change::End => {
                tx.prepare_cached("DELETE FROM oauth_session WHERE id = ?1")?
                    .execute([id.as_slice()])?;
                tx.commit()?;
                return Ok(Some(session));
            }
            Change::Move {
                generation,
                brought,
                jkt,
                refreshed,
                expires,
                key_checked,
            } => {
                if generation < session.generation.max(1) {
                    return Err(Error::Corrupt("an OAuth session went back a generation"));
                }
                if session.dpop_jkt.as_ref().is_some_and(|there| *there != jkt) {
                    return Err(Error::Corrupt("an OAuth session changed its key"));
                }
                session.generation = generation;
                session.brought = brought;
                session.dpop_jkt = Some(jkt);
                session.redirect_uri = None;
                session.challenge = None;
                // A clock that has gone back does not take a session back
                // with it: it would look long unused once the clock is right.
                session.refreshed = session.refreshed.max(refreshed);
                session.expires = expires;
                session.key_checked = key_checked;
            }
        }
        tx.prepare_cached(
            "UPDATE oauth_session SET generation = ?2, dpop_jkt = ?3, redirect_uri = ?4,
                challenge = ?5, refreshed = ?6, expires = ?7, key_checked = ?8, brought = ?9
             WHERE id = ?1",
        )?
        .execute((
            id.as_slice(),
            session.generation,
            &session.dpop_jkt,
            &session.redirect_uri,
            &session.challenge,
            micros(session.refreshed)?,
            micros(session.expires)?,
            session.key_checked.map(micros).transpose()?,
            session.brought,
        ))?;
        tx.commit()?;
        Ok(Some(session))
    }

    /// Shows `each` of the account's sessions, the oldest first: not codes
    /// nobody has brought, nor what is over by `now_micros`.
    ///
    /// They are read one at a time, since each can be tens of kilobytes.
    pub fn list_oauth_sessions(
        &self,
        account: &Account,
        now_micros: u64,
        mut each: impl FnMut(&OauthSession),
    ) -> Result<(), Error> {
        let ids: Vec<SessionId> = self
            .conn
            .prepare_cached(
                "SELECT id FROM oauth_session
                 WHERE account = ?1 AND generation > 0 AND expires > ?2
                   AND (key_checked IS NULL OR refreshed > ?3)
                 ORDER BY created, id",
            )?
            .query_map(
                (account.id, micros(now_micros)?, idle_since(now_micros)?),
                id_column,
            )?
            .collect::<Result<_, _>>()?;
        for id in ids {
            // One ended since, by another process, is passed over.
            if let Some(session) = read_session(&self.conn, &id)? {
                each(&session);
            }
        }
        Ok(())
    }

    /// Ends one of the account's sessions. Returns whether the account had
    /// one of that id: another account's is left alone.
    pub fn end_oauth_session(&self, account: &Account, id: &SessionId) -> Result<bool, Error> {
        self.ending(|tx| {
            let gone = tx
                .prepare_cached("DELETE FROM oauth_session WHERE id = ?1 AND account = ?2")?
                .execute((id.as_slice(), account.id))?;
            Ok(gone > 0)
        })
    }

    /// Ends everything that signs in to an account, in one transaction: its app passwords
    /// and their sessions, its own password, and the apps' sessions, codes not yet brought
    /// among them. What a running server remembers by the ids of those says nothing about any
    /// other session, and is forgotten in its turn.
    pub fn end_sign_ins(&self, account: &Account) -> Result<(), Error> {
        self.ending(|tx| end_sign_ins(tx, account.id))
    }

    /// Ends all of the account's sessions, codes not yet brought among them,
    /// and returns the ids they had, for whoever keeps something by them.
    pub fn end_oauth_sessions(&self, account: &Account) -> Result<Vec<SessionId>, Error> {
        self.ending(|tx| end_all(tx, account.id))
    }
}
