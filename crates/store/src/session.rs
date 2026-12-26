//! Signing in: the server's secret, app passwords, the refresh tokens of the
//! sessions they open, and what the app keeps for each account.
//!
//! An account signs in with an app password, made from the command line.
//! Each is 80 random bits, which nobody can guess even with the store in
//! hand, so it is kept as a SHA-256 and needs no slow hash: a password a
//! person chose would, and there are none. The password that approves an app
//! on this server's own page is the account password, in `oauth.rs`.

use crate::{Account, Error, Store, account_row};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::sha256;
use solarpds_repo::{Curve, SigningKey};

/// How app passwords are written: lowercase base32, as the reference's are.
const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// How many app passwords an account may have at once. The page that makes them is open
/// to whoever has the account password, and the list of them is read as a whole.
pub(crate) const MAX_APP_PASSWORDS: u32 = 100;

/// Random bytes from the operating system, for whatever nobody may guess: every key,
/// password and token that is made here or in the server.
///
/// By the system's call and not from `/dev/urandom`: just after the machine has
/// started, an older kernel gives bytes from that file before it has gathered anything
/// to make them of, where the call waits for it.
pub fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut out = [0u8; N];
    fill_random(&mut out)?;
    Ok(out)
}

/// The same for as many bytes as there is room for.
pub(crate) fn fill_random(out: &mut [u8]) -> Result<(), Error> {
    Ok(getrandom::getrandom(out).map_err(std::io::Error::from)?)
}

/// Random bits as base32 letters with a dash after every `group` of them:
/// how every password made here is written. Bits short of a whole letter at
/// the end are left out.
pub(crate) fn base32_groups(bits: &[u8], group: usize) -> String {
    let mut letters = String::new();
    let mut acc: u32 = 0;
    let mut have = 0;
    for byte in bits {
        acc = (acc << 8) | u32::from(*byte);
        have += 8;
        while have >= 5 {
            have -= 5;
            let index = ((acc >> have) & 31) as usize;
            if letters.len() % (group + 1) == group {
                letters.push('-');
            }
            letters.push(char::from(BASE32.get(index).copied().unwrap_or(b'a')));
        }
    }
    letters
}

/// An app password, as listed: never the password itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPassword {
    /// The name the owner gave it.
    pub name: String,
    /// Whether it may do what only the account's owner should, such as
    /// reading direct messages.
    pub privileged: bool,
    /// When it was made, in microseconds since 1970.
    pub created: u64,
    /// What the access tokens of the sessions it opens carry, to tell it
    /// from a later app password given the same name. Not secret.
    pub token_key: String,
}

/// The sessions that an app password has open: those that can still be refreshed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordSessions {
    /// The app password's name.
    pub name: String,
    /// How many there are.
    pub sessions: u32,
    /// When the last of them ends unless it is refreshed before, in microseconds since
    /// 1970. A session is given the same time at each refresh, so this less that is when
    /// one was last refreshed or opened.
    pub expires: u64,
}

/// A refresh token that was used: who it was for, and the token that
/// replaces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refreshed {
    /// The account.
    pub account: Account,
    /// The app password the session was opened with.
    pub app_password: String,
    /// That app password's [`AppPassword::token_key`].
    pub token_key: String,
    /// The id of the token that replaces the one used.
    pub next_id: String,
}

/// What is kept of a password: the DID goes in with it, so that the same
/// password on two accounts would not show.
pub(crate) fn password_hash(did: &str, password: &str) -> [u8; 32] {
    let mut input = Vec::with_capacity(did.len() + 1 + password.len());
    input.extend_from_slice(did.as_bytes());
    input.push(b':');
    input.extend_from_slice(password.as_bytes());
    sha256(&input)
}

fn app_password_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AppPassword> {
    Ok(AppPassword {
        name: row.get(0)?,
        privileged: row.get(1)?,
        created: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
        token_key: row.get(3)?,
    })
}

/// A time as the tables keep it.
pub(crate) fn micros(value: u64) -> Result<i64, Error> {
    i64::try_from(value).map_err(|_| Error::Corrupt("a time out of range"))
}

/// Clears away an account's refresh tokens that are past their time, used
/// ones among them once their grace is over. Signing out with a token that
/// has been cleared still ends its session: its id names it.
const CLEAR_SPENT_TOKENS: &str = "DELETE FROM refresh_token WHERE account = ?1 AND expires <= ?2";

/// Takes the app password by this name away, and every session opened with it. Returns
/// whether there was one.
fn take_app_password(tx: &Transaction<'_>, account: i64, name: &str) -> Result<bool, Error> {
    let gone = tx
        .prepare_cached("DELETE FROM app_password WHERE account = ?1 AND name = ?2")?
        .execute((account, name))?;
    tx.prepare_cached("DELETE FROM refresh_token WHERE account = ?1 AND app_password = ?2")?
        .execute((account, name))?;
    Ok(gone > 0)
}

/// The session a refresh token belongs to, from its id: the part before
/// the dot, or the whole id for a session's first token. Token ids are
/// base64url, which has no dot.
fn session_of(id: &str) -> &str {
    id.split_once('.').map_or(id, |(session, _)| session)
}

impl Store {
    /// The secret by this name, made the first time it is asked for: 32
    /// random bytes that never leave the store. With the ones that a server asks for
    /// as it starts, anybody could sign in to every account.
    ///
    /// Refused if the store's files can be read by other users.
    pub fn secret(&self, name: &str) -> Result<[u8; 32], Error> {
        self.check_private()?;
        let read = |store: &Store| -> Result<Option<Vec<u8>>, Error> {
            Ok(store
                .conn
                .prepare_cached("SELECT value FROM secret WHERE name = ?1")?
                .query_row([name], |row| row.get(0))
                .optional()?)
        };
        let value = match read(self)? {
            Some(value) => value,
            None => {
                // Two processes may make one at once; the first kept wins.
                self.conn
                    .prepare_cached("INSERT OR IGNORE INTO secret (name, value) VALUES (?1, ?2)")?
                    .execute((name, random::<32>()?.as_slice()))?;
                read(self)?.ok_or(Error::Corrupt("a secret was not kept"))?
            }
        };
        value
            .try_into()
            .map_err(|_| Error::Corrupt("a secret is not 32 bytes"))
    }

    /// The key this server signs `did:plc` operations with, for the accounts
    /// whose DIDs list it among their rotation keys: one for the whole store,
    /// made the first time it is asked for, as the reference keeps one for
    /// the whole server. Whoever has it can move those accounts anywhere.
    ///
    /// Refused if the store's files can be read by other users.
    pub fn plc_rotation_key(&self) -> Result<SigningKey, Error> {
        let bytes = self.secret("plc-rotation")?;
        SigningKey::from_bytes(Curve::K256, &bytes)
            .map_err(|_| Error::Corrupt("the PLC rotation key is not a key"))
    }

    /// Makes an app password for the account and returns it: the only time
    /// it is ever seen. A name may be used once per account, and an account may have a
    /// hundred.
    pub fn create_app_password(
        &self,
        account: &Account,
        name: &str,
        privileged: bool,
        now_micros: u64,
    ) -> Result<String, Error> {
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(Error::BadName);
        }
        self.check_private()?;
        // 80 random bits, sixteen base32 letters in four groups.
        let letters = base32_groups(&random::<10>()?, 4);
        let token_key: String = random::<16>()?.iter().map(|b| format!("{b:02x}")).collect();
        let added = self
            .conn
            .prepare_cached(
                // Counted here, so that no two at once can both be the last.
                "INSERT OR IGNORE INTO app_password
                 (account, name, hash, privileged, created, token_key)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6
                 WHERE (SELECT count(*) FROM app_password WHERE account = ?1) < ?7",
            )?
            .execute((
                account.id,
                name,
                password_hash(&account.did, &letters).as_slice(),
                privileged,
                micros(now_micros)?,
                token_key,
                MAX_APP_PASSWORDS,
            ))?;
        if added > 0 {
            return Ok(letters);
        }
        let is_taken = self.app_passwords(account)?.iter().any(|p| p.name == name);
        Err(if is_taken {
            Error::NameTaken(name.to_owned())
        } else {
            Error::TooMany
        })
    }

    /// The account's app passwords, oldest first.
    pub fn app_passwords(&self, account: &Account) -> Result<Vec<AppPassword>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT name, privileged, created, token_key FROM app_password WHERE account = ?1
             ORDER BY created, name",
        )?;
        let rows = stmt.query_map([account.id], app_password_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The app password `password` is, if it is one of the account's.
    pub fn check_app_password(
        &self,
        account: &Account,
        password: &str,
    ) -> Result<Option<AppPassword>, Error> {
        let hash = password_hash(&account.did, &password.to_ascii_lowercase());
        Ok(self
            .conn
            .prepare_cached(
                "SELECT name, privileged, created, token_key FROM app_password
                 WHERE account = ?1 AND hash = ?2",
            )?
            .query_row((account.id, hash.as_slice()), app_password_row)
            .optional()?)
    }

    /// Whether the account still has the app password by this name and
    /// with this [`AppPassword::token_key`].
    pub fn has_app_password(
        &self,
        account: &Account,
        name: &str,
        token_key: &str,
    ) -> Result<bool, Error> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT 1 FROM app_password WHERE account = ?1 AND name = ?2 AND token_key = ?3",
            )?
            .query_row((account.id, name, token_key), |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Whether the account still has an app password with this
    /// [`AppPassword::token_key`], whatever its name.
    pub fn has_app_password_key(&self, account: &Account, token_key: &str) -> Result<bool, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT 1 FROM app_password WHERE account = ?1 AND token_key = ?2")?
            .query_row((account.id, token_key), |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Takes an app password away, and every session opened with it.
    /// Returns whether there was one.
    pub fn revoke_app_password(&self, account: &Account, name: &str) -> Result<bool, Error> {
        self.ending(|tx| take_app_password(tx, account.id, name))
    }

    /// The same for the one that was made at this time, in microseconds since 1970: a name
    /// may have characters that nobody can type or see. Gives back its name, or `None` if
    /// there is none.
    pub fn revoke_app_password_made(
        &self,
        account: &Account,
        created: u64,
    ) -> Result<Option<String>, Error> {
        // Whoever asks may have made the number up.
        let Ok(created) = i64::try_from(created) else {
            return Ok(None);
        };
        self.ending(|tx| {
            // One, if a clock that stood still ever gave two the same time.
            let name: Option<String> = tx
                .prepare_cached(
                    "SELECT name FROM app_password WHERE account = ?1 AND created = ?2
                     ORDER BY name LIMIT 1",
                )?
                .query_row((account.id, created), |row| row.get(0))
                .optional()?;
            if let Some(name) = &name {
                take_app_password(tx, account.id, name)?;
            }
            Ok(name)
        })
    }

    /// The sessions that are open with each of the account's app passwords, by name. One
    /// that has none is not there.
    pub fn app_password_sessions(
        &self,
        account: &Account,
        now_micros: u64,
    ) -> Result<Vec<PasswordSessions>, Error> {
        // A token that was used is still there for its grace, and the one that took its
        // place is the session.
        let mut stmt = self.conn.prepare_cached(
            "SELECT app_password, count(*), max(expires) FROM refresh_token
             WHERE account = ?1 AND next_id IS NULL AND expires > ?2
             GROUP BY app_password",
        )?;
        let sessions = stmt
            .query_map((account.id, micros(now_micros)?), |row| {
                Ok(PasswordSessions {
                    name: row.get(0)?,
                    sessions: row.get(1)?,
                    expires: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(sessions)
    }

    /// Keeps a refresh token that has been given out, and clears away the
    /// account's tokens that have expired.
    pub fn keep_refresh_token(
        &self,
        id: &str,
        account: &Account,
        app_password: &str,
        expires_micros: u64,
        now_micros: u64,
    ) -> Result<(), Error> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        tx.prepare_cached(CLEAR_SPENT_TOKENS)?
            .execute((account.id, micros(now_micros)?))?;
        tx.prepare_cached(
            "INSERT OR IGNORE INTO refresh_token (id, account, app_password, expires, session)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute((
            id,
            account.id,
            app_password,
            micros(expires_micros)?,
            session_of(id),
        ))?;
        tx.commit()?;
        Ok(())
    }

    /// Uses a refresh token: if it is still good, and its app password
    /// still there, it is kept only `grace_micros` longer, and the token
    /// that replaces it is kept until `next_expires_micros`. A token used
    /// twice, as by two requests at once, names the same replacement both
    /// times. `None` if it is not good. The replacement's id is
    /// `candidate_next` after the session's id and a dot, so that the
    /// session can be found from any of its tokens.
    pub fn use_refresh_token(
        &self,
        id: &str,
        candidate_next: &str,
        now_micros: u64,
        grace_micros: u64,
        next_expires_micros: u64,
    ) -> Result<Option<Refreshed>, Error> {
        let now = micros(now_micros)?;
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let found: Option<(i64, String, String, i64, Option<String>, String)> = tx
            .prepare_cached(
                "SELECT t.account, t.app_password, p.token_key, t.expires, t.next_id, t.session
                 FROM refresh_token t
                 JOIN app_password p ON p.account = t.account AND p.name = t.app_password
                 WHERE t.id = ?1",
            )?
            .query_row([id], |row| {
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
        let Some((account_id, app_password, token_key, expires, next, session)) = found else {
            return Ok(None);
        };
        if expires <= now {
            return Ok(None);
        }
        let next_id = match next {
            // Used before, within its grace: the same replacement, if that
            // is still good. If it is gone it was signed out, and this token
            // must not bring it back.
            Some(next_id) => {
                let still_there = tx
                    .prepare_cached("SELECT 1 FROM refresh_token WHERE id = ?1")?
                    .query_row([&next_id], |_| Ok(()))
                    .optional()?
                    .is_some();
                if !still_there {
                    return Ok(None);
                }
                next_id
            }
            None => {
                let next_id = format!("{session}.{}", session_of(candidate_next));
                let grace_end = expires.min(now.saturating_add(micros(grace_micros)?));
                tx.prepare_cached(
                    "UPDATE refresh_token SET expires = ?2, next_id = ?3 WHERE id = ?1",
                )?
                .execute((id, grace_end, &next_id))?;
                tx.prepare_cached(
                    "INSERT INTO refresh_token (id, account, app_password, expires, session)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute((
                    &next_id,
                    account_id,
                    &app_password,
                    micros(next_expires_micros)?,
                    &session,
                ))?;
                next_id
            }
        };
        // Tokens of this account that are past their time, used ones among
        // them once their grace is over, are of no more use.
        tx.prepare_cached(CLEAR_SPENT_TOKENS)?
            .execute((account_id, now))?;
        let account = tx
            .prepare_cached(
                "SELECT id, did, commit_cid, rev, data_cid, handle FROM account WHERE id = ?1",
            )?
            .query_row([account_id], |row| Ok(account_row(row)))
            .optional()?
            .transpose()?
            .ok_or(Error::NoSuchAccount)?;
        tx.commit()?;
        Ok(Some(Refreshed {
            account,
            app_password,
            token_key,
            next_id,
        }))
    }

    /// Ends a session: its refresh token is no longer good, and nor is any
    /// token of the same session, before it or after it. A token used
    /// within the last two hours is still good for a request that raced
    /// it, and must not bring the session back, however far back it is;
    /// and one signed out with after it was used, even once it has been
    /// cleared away, must not leave its replacement good. Returns whether
    /// there was one.
    pub fn revoke_refresh_token(&self, id: &str) -> Result<bool, Error> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        // A token kept from before sessions were written down names its
        // session in its row; any other names it in its id.
        let session: String = tx
            .prepare_cached("SELECT session FROM refresh_token WHERE id = ?1")?
            .query_row([id], |row| row.get(0))
            .optional()?
            .unwrap_or_else(|| session_of(id).to_owned());
        let gone = tx
            .prepare_cached("DELETE FROM refresh_token WHERE session = ?1")?
            .execute([&session])?;
        tx.commit()?;
        Ok(gone > 0)
    }

    /// The account's preferences for the app, as canonical DRISL, if it
    /// has saved any.
    pub fn preferences(&self, account: &Account) -> Result<Option<Vec<u8>>, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT bytes FROM preference WHERE account = ?1")?
            .query_row([account.id], |row| row.get(0))
            .optional()?)
    }

    /// Saves the account's preferences for the app, as canonical DRISL.
    pub fn set_preferences(&self, account: &Account, bytes: &[u8]) -> Result<(), Error> {
        self.put_preferences(account, bytes, false)
    }

    /// Changes the account's preferences for the app. `change` is given those
    /// that are kept, as canonical DRISL, or nothing where none are, and says
    /// what is kept in their place. Nobody else changes them in between: an app
    /// that saves its settings and the command that sets a birth date each leave
    /// what the other wrote. It is not asked while writes are closed.
    pub fn change_preferences<E: From<Error>>(
        &self,
        account: &Account,
        change: impl FnOnce(Option<&[u8]>) -> Result<Vec<u8>, E>,
    ) -> Result<(), E> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(Error::from)?;
        crate::power::open_for_writes(&tx)?;
        let kept = self.preferences(account)?;
        write_preferences(&tx, account.id, &change(kept.as_deref())?)?;
        tx.commit().map_err(Error::from)?;
        Ok(())
    }

    /// Saves the preferences that another server has, for an account that is brought from
    /// there. That there is a server which has them is kept: see
    /// [`Elsewhere::given`](crate::Elsewhere::given).
    pub fn bring_preferences(&self, account: &Account, bytes: &[u8]) -> Result<(), Error> {
        self.put_preferences(account, bytes, true)
    }

    fn put_preferences(
        &self,
        account: &Account,
        bytes: &[u8],
        are_brought: bool,
    ) -> Result<(), Error> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        write_preferences(&tx, account.id, bytes)?;
        if are_brought {
            crate::elsewhere::given_preferences(&tx, account.id, bytes)?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// Puts `bytes` in the place of the preferences an account has.
fn write_preferences(conn: &Connection, account: i64, bytes: &[u8]) -> Result<(), Error> {
    conn.prepare_cached("INSERT OR REPLACE INTO preference (account, bytes) VALUES (?1, ?2)")?
        .execute((account, bytes))?;
    Ok(())
}
