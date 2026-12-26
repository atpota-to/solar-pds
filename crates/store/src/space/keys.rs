//! The keys spaces need of an account, and what is signed with them.
//!
//! An account's repo in a space is not signed. Somebody who reads it asks for
//! a MAC on the answer, made with a key agreed with the account's
//! `#atproto_kem` key: a P-256 key that its DID document names, that is made
//! here, and that is never the key its repo is signed with.

use super::schema;
use crate::{Account, Error, Store};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::Value;
use solarpds_repo::{PublicKey, document_key};
use solarpds_space::{KemKey, Kind, sign_token};
use solarpds_syntax::Did;

/// The key's name in `account_key`, which is its name in a DID document
/// without the `#`.
const KEM: &str = "atproto_kem";

/// Keeps an account's KEM key in the caller's transaction, in the place of
/// the one it had.
pub(crate) fn keep_kem_key(
    tx: &Transaction<'_>,
    account: i64,
    key: &[u8; 32],
) -> Result<(), Error> {
    if KemKey::from_bytes(key).is_none() {
        return Err(Error::BadKey);
    }
    tx.prepare_cached(
        "INSERT OR REPLACE INTO account_key (account, name, key) VALUES (?1, ?2, ?3)",
    )?
    .execute((account, KEM, key.as_slice()))?;
    Ok(())
}

/// The same only if it has none yet.
pub(crate) fn keep_kem_key_or(
    tx: &Transaction<'_>,
    account: i64,
    key: &[u8; 32],
) -> Result<(), Error> {
    tx.prepare_cached(
        "INSERT OR IGNORE INTO account_key (account, name, key) VALUES (?1, ?2, ?3)",
    )?
    .execute((account, KEM, key.as_slice()))?;
    Ok(())
}

/// Whether a DID document, as it is kept, names this key as `#atproto_kem`.
fn names(document: &[u8], held: &[u8; 32]) -> bool {
    let named = Value::decode(document)
        .ok()
        .and_then(|document| document_key(&document, "#atproto_kem"));
    KemKey::from_bytes(held).is_some_and(|held| named == Some(held.public()))
}

/// See [`Store::spaces_off`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpacesOff {
    /// How many accounts are active.
    pub active: u64,
    /// How many of those have their spaces off.
    pub off: u64,
    /// The DID of one of them.
    pub one: Option<String>,
}

impl Store {
    /// The secret half of the account's `#atproto_kem` key, if it has one.
    pub fn kem_key(&self, account: &Account) -> Result<Option<[u8; 32]>, Error> {
        let key: Option<Vec<u8>> = self
            .conn
            .prepare_cached("SELECT key FROM account_key WHERE account = ?1 AND name = ?2")?
            .query_row((account.id, KEM), |row| row.get(0))
            .optional()?;
        key.map(|key| {
            key.try_into()
                .map_err(|_| Error::Corrupt("a stored KEM key is not 32 bytes"))
        })
        .transpose()
    }

    /// Keeps the account's `#atproto_kem` key, in the place of the one it had.
    /// Refuses bytes that are no P-256 key ([`Error::BadKey`]): one draw in
    /// four thousand million is not, and is drawn again. Refused while an operation is on
    /// its way, which names a key.
    ///
    /// The account's DID document has to name it besides: see
    /// [`Store::spaces_on`].
    pub fn set_kem_key(&self, account: &Account, key: &[u8; 32]) -> Result<(), Error> {
        let tx = self.changing()?;
        crate::operation::refuse(&tx, &account.did)?;
        keep_kem_key(&tx, account.id, key)?;
        tx.commit()?;
        Ok(())
    }

    /// The account's `#atproto_kem` key: the one it has, or else this one, which
    /// is kept for it from then on. So a key that has been published, or is
    /// about to be, is never lost to another one: not even if two programs ask
    /// at the same moment.
    ///
    /// Refuses bytes that are no key as [`Store::set_kem_key`] does.
    pub fn kem_key_or(&self, account: &Account, new: &[u8; 32]) -> Result<[u8; 32], Error> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if let Some(held) = self.kem_key(account)? {
            return Ok(held);
        }
        crate::power::open_for_writes(&tx)?;
        keep_kem_key(&tx, account.id, new)?;
        tx.commit()?;
        Ok(*new)
    }

    /// Whether the account's spaces are on: it has a KEM key here, and its DID
    /// document, as it is kept here, names that key as `#atproto_kem`. Without
    /// that nobody else could read what it writes in a space, since no answer
    /// for it could be checked.
    pub fn spaces_on(&self, account: &Account) -> Result<bool, Error> {
        let Some(held) = self.kem_key(account)? else {
            return Ok(false);
        };
        Ok(self
            .did_doc(account)?
            .is_some_and(|document| names(&document, &held)))
    }

    /// How many of the accounts that are active have their spaces off, and one
    /// of those, for whoever runs the server to be told of all of them at once.
    pub fn spaces_off(&self) -> Result<SpacesOff, Error> {
        let mut found = SpacesOff::default();
        let mut stmt = self.conn.prepare(
            "SELECT a.did, k.key, a.did_doc
             FROM account a LEFT JOIN account_key k ON k.account = a.id AND k.name = ?1
             WHERE a.status IS NULL",
        )?;
        let mut rows = stmt.query([KEM])?;
        while let Some(row) = rows.next()? {
            found.active += 1;
            // An account without a key has no document read for it.
            let on = match row.get::<_, Option<Vec<u8>>>(1)?.map(<[u8; 32]>::try_from) {
                Some(Ok(held)) => row
                    .get_ref(2)?
                    .as_blob_or_null()
                    .map_err(rusqlite::Error::from)?
                    .is_some_and(|document| names(document, &held)),
                Some(Err(_)) | None => false,
            };
            if !on {
                found.off += 1;
                if found.one.is_none() {
                    found.one = Some(row.get(0)?);
                }
            }
        }
        Ok(found)
    }

    /// A token of one of the two kinds spaces have, from its claims as a JSON
    /// object, signed with the account's own signing key, which never leaves
    /// the store. `None` if the store holds none.
    pub fn space_sign(
        &self,
        account: &Account,
        kind: Kind,
        claims: &[u8],
    ) -> Result<Option<String>, Error> {
        Ok(self
            .held_key(account)?
            .map(|key| sign_token(kind, claims, &key)))
    }

    /// The key that what an account signs is checked against, if the account
    /// is here and active: then its own store knows it better than any look-up.
    /// `None` for every other, one deactivated here included: it may have moved
    /// away, and is looked up like a stranger's.
    pub fn account_key(&self, did: Did<'_>) -> Result<Option<PublicKey>, Error> {
        match self.account(did.as_str())? {
            Some(account) if self.account_status(&account)?.is_none() => {
                self.service_token_key(&account)
            }
            _ => Ok(None),
        }
    }

    /// Whether the store has tables for spaces, which it has once anything has
    /// been written to one.
    pub fn has_spaces(&self) -> Result<bool, Error> {
        schema::present(&self.conn)
    }
}
