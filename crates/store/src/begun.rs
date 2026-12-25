//! Accounts that have been begun and are not here yet: a new `did:plc`, with
//! all it takes to go on with it.
//!
//! The first operation of a `did:plc` makes it public for good as soon as the
//! PLC directory has it, and it names keys that are made for it a moment
//! before. So those keys, the operation itself and what was asked for are on
//! the disk before the operation is sent. Whatever happens then, the lost
//! answer, the power going, the program being stopped, the same DID can be gone
//! on with. The entry goes in the same transaction that the account comes in.
//!
//! They are few, one as a rule and none most of the time, so they have no table
//! of their own: each is a row of `secret`, named after its DID.

use crate::write::{key_bytes, key_from_bytes};
use crate::{Error, Store};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::{Key, Map, Value};
use solarpds_repo::SigningKey;
use std::fmt;

/// What the names of these rows begin with. The DID follows.
const NAME: &str = "begun-account:";

/// An account that has been begun: a DID that the PLC directory may have by now,
/// and what it takes to go on with it.
#[derive(Clone)]
pub struct Begun {
    /// The DID that the operation makes.
    pub did: String,
    /// The handle, in lower case.
    pub handle: String,
    /// The host name of this server that was given for it.
    pub hostname: String,
    /// The address of the PLC directory that the operation is for.
    pub directory: String,
    /// The DID's first operation, signed, as canonical DRISL.
    pub operation: Vec<u8>,
    /// The key that the account's repo is to be signed with.
    pub signing: SigningKey,
    /// The secret half of the key that its repos in spaces are to be read with.
    pub kem: [u8; 32],
}

impl fmt::Debug for Begun {
    /// Without the keys, so that they cannot end up in a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Begun")
            .field("did", &self.did)
            .field("handle", &self.handle)
            .field("hostname", &self.hostname)
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

impl Begun {
    /// As it is kept. `sends` is how many runs were about to send the operation.
    fn encoded(&self, sends: i64) -> Result<Vec<u8>, Error> {
        let bytes = |bytes: &[u8]| Value::Bytes(bytes.to_vec());
        let text = |text: &str| Value::Text(text.to_owned());
        let entries = [
            ("did", text(&self.did)),
            ("handle", text(&self.handle)),
            ("hostname", text(&self.hostname)),
            ("directory", text(&self.directory)),
            ("operation", bytes(&self.operation)),
            ("signing", bytes(&key_bytes(&self.signing))),
            ("kem", bytes(&self.kem)),
            ("sends", Value::Int(sends)),
        ];
        let entries = entries
            .into_iter()
            .map(|(key, value)| (Key(key.to_owned()), value))
            .collect();
        let mut out = Vec::new();
        // The names differ, and there is no link among them.
        let map = Map::from_entries(entries).map_err(|_| BROKEN)?;
        if Value::Map(map).encode(&mut out) {
            Ok(out)
        } else {
            Err(BROKEN)
        }
    }

    /// The other way about, with how many runs were about to send it.
    fn decoded(value: &[u8]) -> Result<(Begun, i64), Error> {
        let value = Value::decode(value).map_err(|_| BROKEN)?;
        let text = |key: &str| match value.get(key) {
            Some(Value::Text(text)) => Ok(text.clone()),
            _ => Err(BROKEN),
        };
        let bytes = |key: &str| match value.get(key) {
            Some(Value::Bytes(bytes)) => Ok(bytes.as_slice()),
            _ => Err(BROKEN),
        };
        let Some(Value::Int(sends)) = value.get("sends") else {
            return Err(BROKEN);
        };
        let begun = Begun {
            did: text("did")?,
            handle: text("handle")?,
            hostname: text("hostname")?,
            directory: text("directory")?,
            operation: bytes("operation")?.to_vec(),
            signing: key_from_bytes(bytes("signing")?)?,
            kem: bytes("kem")?.try_into().map_err(|_| BROKEN)?,
        };
        Ok((begun, *sends))
    }
}

/// What is said of a row that does not read as one.
const BROKEN: Error = Error::Corrupt("what is kept of an account that was begun is malformed");

/// The name of the row for a DID.
fn name(did: &str) -> String {
    format!("{NAME}{did}")
}

/// All that there are, in order of DID.
fn all(conn: &Connection) -> Result<Vec<Begun>, Error> {
    // `;` is the character after `:`.
    let mut found = conn.prepare_cached(
        "SELECT value FROM secret WHERE name > 'begun-account:' AND name < 'begun-account;'
         ORDER BY name",
    )?;
    let values = found
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<Vec<u8>>, _>>()?;
    values
        .iter()
        .map(|value| Begun::decoded(value).map(|(begun, _)| begun))
        .collect()
}

/// The one for a DID, if there is one, with how many runs were about to send it.
fn one(conn: &Connection, did: &str) -> Result<Option<(Begun, i64)>, Error> {
    let value: Option<Vec<u8>> = conn
        .prepare_cached("SELECT value FROM secret WHERE name = ?1")?
        .query_row([name(did)], |row| row.get(0))
        .optional()?;
    value.as_deref().map(Begun::decoded).transpose()
}

/// Takes the one for a DID away, in the caller's transaction. Says whether there was
/// one.
pub(crate) fn remove(tx: &Transaction<'_>, did: &str) -> Result<bool, Error> {
    let gone = tx
        .prepare_cached("DELETE FROM secret WHERE name = ?1")?
        .execute([name(did)])?;
    Ok(gone > 0)
}

impl Store {
    /// The accounts that have been begun and are not here yet, in order of DID.
    pub fn begun_accounts(&self) -> Result<Vec<Begun>, Error> {
        all(&self.conn)
    }

    /// Keeps an account that is about to be published. It is on the disk when this
    /// returns, and only then may its operation be sent: this counts as the first time
    /// that it is.
    ///
    /// There is never more than one for a handle. If another run has begun one
    /// meanwhile, that one is given and this one is not kept; the caller goes on with
    /// the other, or not at all.
    ///
    /// Refused if an account here has the handle, while writes are closed, and if the
    /// store's files can be read by other users.
    pub fn begin_account(&self, new: &Begun) -> Result<Option<Begun>, Error> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if let Some(other) = all(&tx)?
            .into_iter()
            .find(|other| other.handle == new.handle)
        {
            return Ok(Some(other));
        }
        let is_taken: bool = tx
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM account WHERE handle = ?1)")?
            .query_row([&new.handle], |row| row.get(0))?;
        if is_taken {
            return Err(Error::HandleTaken(new.handle.clone()));
        }
        tx.prepare_cached("INSERT INTO secret (name, value) VALUES (?1, ?2)")?
            .execute((name(&new.did), new.encoded(1)?))?;
        tx.commit()?;
        Ok(None)
    }

    /// Notes that the operation of an account that was begun is about to be sent once
    /// more. It must not be if this says no: then another run has finished it, or it
    /// has been forgotten. Refused while writes are closed.
    pub fn send_begun_again(&self, did: &str) -> Result<bool, Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        let Some((begun, sends)) = one(&tx, did)? else {
            return Ok(false);
        };
        tx.prepare_cached("UPDATE secret SET value = ?2 WHERE name = ?1")?
            .execute((name(did), begun.encoded(sends.saturating_add(1))?))?;
        tx.commit()?;
        Ok(true)
    }

    /// Forgets an account that was begun, and says whether it did. Its keys are gone
    /// with it, so this is for one that whoever runs the server gives up.
    ///
    /// With `only_if_unsent` it is for the run that began it and knows that the
    /// directory did not take the operation: if another run was about to send it since,
    /// that one may have had it taken, and nothing is forgotten.
    ///
    /// Refused while writes are closed.
    pub fn forget_begun_account(&self, did: &str, only_if_unsent: bool) -> Result<bool, Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if only_if_unsent && !matches!(one(&tx, did)?, Some((_, 1))) {
            return Ok(false);
        }
        let gone = remove(&tx, did)?;
        tx.commit()?;
        Ok(gone)
    }
}
