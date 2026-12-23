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
use solarpds_repo::token::base64url;
use solarpds_repo::{Curve, PublicKey, document_key};
use solarpds_space::{KemKey, Kind};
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
    /// four thousand million is not, and is drawn again.
    ///
    /// The account's DID document has to name it besides: see
    /// [`Store::spaces_on`].
    pub fn set_kem_key(&self, account: &Account, key: &[u8; 32]) -> Result<(), Error> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        keep_kem_key(&tx, account.id, key)?;
        tx.commit()?;
        Ok(())
    }

    /// Whether the account's spaces are on: it has a KEM key here, and its DID
    /// document, as it is kept here, names that key as `#atproto_kem`. Without
    /// that nobody else could read what it writes in a space, since no answer
    /// for it could be checked.
    pub fn spaces_on(&self, account: &Account) -> Result<bool, Error> {
        let Some(held) = self.kem_key(account)?.as_ref().and_then(KemKey::from_bytes) else {
            return Ok(false);
        };
        let Some(document) = self.did_doc(account)? else {
            return Ok(false);
        };
        let named = Value::decode(&document)
            .ok()
            .and_then(|document| document_key(&document, "#atproto_kem"));
        Ok(named == Some(held.public()))
    }

    /// A token of one of the two kinds spaces have, from its claims as a JSON
    /// object, signed with the account's own signing key, which never leaves
    /// the store. `None` if the store holds none.
    ///
    /// The header names the key as `#atproto`, as the reference implementation
    /// does.
    pub fn space_sign(
        &self,
        account: &Account,
        kind: Kind,
        claims: &[u8],
    ) -> Result<Option<String>, Error> {
        let Some(key) = self.held_key(account)? else {
            return Ok(None);
        };
        let typ = match kind {
            Kind::Delegation => "atproto-space-delegation+jwt",
            Kind::Credential => "atproto-space-credential+jwt",
        };
        let alg = match key.curve() {
            Curve::K256 => "ES256K",
            Curve::P256 => "ES256",
        };
        let header = format!("{{\"alg\":\"{alg}\",\"typ\":\"{typ}\",\"kid\":\"#atproto\"}}");
        let mut token = base64url(header.as_bytes());
        token.push('.');
        token.push_str(&base64url(claims));
        let signature = key.sign(token.as_bytes());
        token.push('.');
        token.push_str(&base64url(&signature));
        Ok(Some(token))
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
