//! Keys that a DID is about to name: those made for an account and not in use yet, and
//! the store's own, with which `did:plc` operations are signed.
//!
//! A key is on the disk before anything names it, and goes away only by coming into use.
//! What names it may be with the PLC directory already although nobody here heard so, and
//! then whoever has the key is the only one who can go on.

use crate::row::Row;
use crate::session::random;
use crate::write::{key_bytes, key_from_bytes};
use crate::{Error, Store};
use rusqlite::{Connection, Transaction};
use solarpds_drisl::Value;
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_space::KemKey;
use std::fmt;

/// The kind of the rows with the keys that an account does not use yet.
const NEXT: &str = "next:";

/// The name in `secret` of the newest of the store's own keys.
const NEWEST: &str = "plc-rotation";

/// What the names of its older ones begin with: a number follows, and the last one that
/// was the newest has the highest.
const OLDER: &str = "plc-rotation:";

/// The two keys of an account: that its repo is signed with, and that its repos in spaces
/// are read with.
#[derive(Clone)]
pub struct Keys {
    /// The signing key, a K-256 one if it was made here.
    pub signing: SigningKey,
    /// The secret half of the `#atproto_kem` key, a P-256 one.
    pub kem: [u8; 32],
}

impl fmt::Debug for Keys {
    /// Without the keys, so that they cannot end up in a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Keys")
    }
}

/// Draws random bytes until they are a key. One draw in about 2^128 is none.
fn draw<K>(key: impl Fn(&[u8; 32]) -> Option<K>) -> Result<K, Error> {
    loop {
        if let Some(key) = key(&random()?) {
            return Ok(key);
        }
    }
}

/// A new K-256 key.
fn new_signing_key() -> Result<SigningKey, Error> {
    draw(|secret| SigningKey::from_bytes(Curve::K256, secret).ok())
}

impl Keys {
    /// Two new ones, from the system's random numbers. They are nowhere yet but in memory.
    pub fn draw() -> Result<Keys, Error> {
        Ok(Keys {
            signing: new_signing_key()?,
            kem: draw(|secret| KemKey::from_bytes(secret).map(|_| *secret))?,
        })
    }

    /// The public half of the key for spaces, for the DID document.
    pub fn kem_public(&self) -> Option<PublicKey> {
        KemKey::from_bytes(&self.kem).map(|key| key.public())
    }
}

/// The keys that are kept for a DID and not in use yet.
pub(crate) fn next(conn: &Connection, did: &str) -> Result<Option<Keys>, Error> {
    let Some(row) = Row::read(conn, NEXT, did)? else {
        return Ok(None);
    };
    Ok(Some(Keys {
        signing: key_from_bytes(row.bytes("signing")?.unwrap_or_default())?,
        kem: row.exactly("kem")?.ok_or(crate::row::BROKEN)?,
    }))
}

/// Gives an account these two keys in the caller's transaction: they are waiting no longer.
pub(crate) fn use_keys(
    tx: &Transaction<'_>,
    account: i64,
    did: &str,
    keys: &Keys,
) -> Result<(), Error> {
    tx.prepare_cached("UPDATE account SET signing_key = ?2 WHERE id = ?1")?
        .execute((account, key_bytes(&keys.signing)))?;
    crate::space::keep_kem_key(tx, account, &keys.kem)?;
    come_into_use(tx, did, &keys.signing)
}

/// Keeps the keys of a DID as waiting no longer, if its signing key is the one that waited.
pub(crate) fn come_into_use(
    tx: &Transaction<'_>,
    did: &str,
    signing: &SigningKey,
) -> Result<(), Error> {
    if next(tx, did)?.is_some_and(|next| next.signing.public() == signing.public()) {
        Row::remove(tx, NEXT, did)?;
    }
    Ok(())
}

/// The store's key by this name.
fn rotation_key(bytes: &[u8]) -> Result<SigningKey, Error> {
    SigningKey::from_bytes(Curve::K256, bytes)
        .map_err(|_| Error::Corrupt("the PLC rotation key is not a key"))
}

/// The older of the store's keys, the newest of them first.
fn older(conn: &Connection) -> Result<Vec<SigningKey>, Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT value FROM secret WHERE name > ?1 AND name < 'plc-rotation;' ORDER BY name DESC",
    )?;
    let mut rows = stmt.query([OLDER])?;
    let mut keys = Vec::new();
    while let Some(row) = rows.next()? {
        let bytes = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
        keys.push(rotation_key(bytes)?);
    }
    Ok(keys)
}

/// The newest of the store's keys, if it has one yet.
fn newest(conn: &Connection) -> Result<Option<SigningKey>, Error> {
    let mut stmt = conn.prepare_cached("SELECT value FROM secret WHERE name = ?1")?;
    let mut rows = stmt.query([NEWEST])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let bytes = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
    rotation_key(bytes).map(Some)
}

/// Refuses the first operation of a new DID if it names rotation keys and the newest of the
/// store's is not among them: another was made since whoever wrote it looked, and the
/// one before is to be let go of.
pub(crate) fn names_the_newest(conn: &Connection, operation: &[u8]) -> Result<(), Error> {
    let operation = Value::decode(operation).ok();
    let Some(Value::Array(named)) = operation.as_ref().and_then(|op| op.get("rotationKeys")) else {
        // The directory takes none that names no keys.
        return Ok(());
    };
    let newest = newest(conn)?.map(|key| Value::Text(key.public().to_did_key()));
    if newest.is_some_and(|newest| named.contains(&newest)) {
        Ok(())
    } else {
        Err(Error::OldStoreKey)
    }
}

impl Store {
    /// The key this server signs `did:plc` operations with, for the accounts
    /// whose DIDs list it among their rotation keys: one for the whole store,
    /// made the first time it is asked for, as the reference keeps one for
    /// the whole server. Whoever has it can move those accounts anywhere. It is the
    /// newest, if there have been several: see [`Store::plc_rotation_keys`].
    ///
    /// Refused if the store's files can be read by other users.
    pub fn plc_rotation_key(&self) -> Result<SigningKey, Error> {
        self.check_private()?;
        rotation_key(&self.secret(NEWEST)?)
    }

    /// Every such key that this store has or had, the newest first. All of them are ours:
    /// a DID that lists an older one is still this server's to sign for. Only the newest is
    /// ever given to a DID.
    pub fn plc_rotation_keys(&self) -> Result<Vec<SigningKey>, Error> {
        let mut keys = vec![self.plc_rotation_key()?];
        keys.extend(older(&self.conn)?);
        Ok(keys)
    }

    /// Makes a new one, which is the newest from then on, and keeps the one before for
    /// good. Gives the newest. If that is by now another than `before`, somebody has
    /// made it in the meantime, and no further one is made.
    ///
    /// Refused while a new account is begun here ([`Error::Begun`]) or a door is open
    /// ([`Error::DoorOpen`]): either may be about to give the old one to a DID. What is
    /// begun later is refused by [`Store::begin_account`] unless it names the new one.
    pub fn new_plc_rotation_key(
        &self,
        before: &PublicKey,
        now_micros: u64,
    ) -> Result<SigningKey, Error> {
        let tx = self.changing()?;
        let old = newest(&tx)?.ok_or(Error::OldStoreKey)?;
        if old.public() != *before {
            return Ok(old);
        }
        crate::begun::refuse_any(&tx)?;
        crate::door::refuse_any(&tx, now_micros)?;
        let new = new_signing_key()?;
        tx.prepare_cached(
            "INSERT INTO secret (name, value)
             SELECT ?1 || printf('%06d', count(*)), ?2 FROM secret
             WHERE name > ?1 AND name < 'plc-rotation;'",
        )?
        .execute((OLDER, old.to_bytes()))?;
        tx.prepare_cached("UPDATE secret SET value = ?2 WHERE name = ?1")?
            .execute((NEWEST, new.to_bytes()))?;
        tx.commit()?;
        Ok(new)
    }

    /// The keys that were made for a DID and are not in use yet, if there are any.
    pub fn next_keys(&self, did: &str) -> Result<Option<Keys>, Error> {
        next(&self.conn, did)
    }

    /// The same, made now if there are none. They are on the disk when this returns, and
    /// only then may anything name them. They come into use in the transaction in which the
    /// operation that names them is found to have landed, or in which the account comes here
    /// ([`Store::account_arrives`]). Until then every command that needs new keys is given
    /// these, so that a run that was cut short and the next one never name different ones.
    pub fn next_keys_or_new(&self, did: &str) -> Result<Keys, Error> {
        let tx = self.changing()?;
        if let Some(keys) = next(&tx, did)? {
            return Ok(keys);
        }
        let keys = Keys::draw()?;
        let mut row = Row::default();
        row.put_bytes("signing", Some(&key_bytes(&keys.signing)));
        row.put_bytes("kem", Some(&keys.kem));
        row.write(&tx, NEXT, did)?;
        tx.commit()?;
        Ok(keys)
    }
}
