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
//! While there is one, nothing else can make an account of its DID: that would sign with
//! another key than the one that the operation names.
//!
//! They are few, one as a rule and none most of the time, so they have no table
//! of their own: each is a row of `secret`, named after its DID.

use crate::row::{BROKEN, Row};
use crate::write::{key_bytes, key_from_bytes};
use crate::{Error, Store};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use solarpds_repo::SigningKey;
use std::fmt;

/// The kind of these rows.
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
    /// The one in a row, with how many runs were about to send its operation.
    fn of(row: &Row) -> Option<(Begun, u64)> {
        let begun = Begun {
            did: row.text("did")?,
            handle: row.text("handle")?,
            hostname: row.text("hostname")?,
            directory: row.text("directory")?,
            operation: row.bytes("operation")?.to_vec(),
            signing: key_from_bytes(row.bytes("signing")?).ok()?,
            kem: row.exactly("kem")?,
        };
        Some((begun, row.number("sends")?))
    }

    /// The one for a DID. It has to be the one that its row is named after.
    fn read(conn: &Connection, did: &str) -> Result<Option<(Begun, u64)>, Error> {
        match Row::read_as(conn, NAME, did, Begun::of)? {
            Some((begun, _)) if begun.did != did => Err(BROKEN),
            read => Ok(read),
        }
    }

    /// Keeps it, as sent by this many runs, in the caller's transaction.
    fn keep(&self, tx: &Transaction<'_>, sends: u64) -> Result<(), Error> {
        let mut row = Row::default();
        row.put_text("did", Some(&self.did));
        row.put_text("handle", Some(&self.handle));
        row.put_text("hostname", Some(&self.hostname));
        row.put_text("directory", Some(&self.directory));
        row.put_bytes("operation", Some(&self.operation));
        row.put_bytes("signing", Some(&key_bytes(&self.signing)));
        row.put_bytes("kem", Some(&self.kem));
        row.put_number("sends", Some(sends));
        row.write(tx, NAME, &self.did)
    }
}

/// The rows that there are, in order of DID: each with the DID that it is named after, and
/// what is in it if that reads.
fn all(conn: &Connection) -> Result<Vec<(String, Option<Begun>)>, Error> {
    let mut all = Vec::new();
    for (did, begun) in Row::all_as(conn, NAME, Begun::of)? {
        let begun = begun.map(|(begun, _)| begun);
        let begun = begun.filter(|begun| begun.did == did);
        all.push((did, begun));
    }
    Ok(all)
}

/// Whether there is one for a DID, readable or not.
fn is_begun(conn: &Connection, did: &str) -> Result<bool, Error> {
    Ok(crate::row::value(conn, &[NAME, did].concat())?.is_some())
}

/// Refuses a DID that is begun, for whatever makes an account of it otherwise than by
/// going on with that.
pub(crate) fn refuse(conn: &Connection, did: &str) -> Result<(), Error> {
    if is_begun(conn, did)? {
        return Err(Error::Begun(did.to_owned()));
    }
    Ok(())
}

/// Refuses while there is one for any DID.
pub(crate) fn refuse_any(conn: &Connection) -> Result<(), Error> {
    match Row::all(conn, NAME)?.into_iter().next() {
        Some((did, _)) => Err(Error::Begun(did)),
        None => Ok(()),
    }
}

/// Takes the one for a DID away, in the caller's transaction. Says whether there was
/// one.
pub(crate) fn remove(tx: &Transaction<'_>, did: &str) -> Result<bool, Error> {
    Row::remove(tx, NAME, did)
}

impl Store {
    /// The accounts that have been begun and are not here yet, in order of DID, without
    /// those of [`Store::broken_begun_accounts`].
    pub fn begun_accounts(&self) -> Result<Vec<Begun>, Error> {
        let all = all(&self.conn)?;
        Ok(all.into_iter().filter_map(|(_, begun)| begun).collect())
    }

    /// The DIDs of those of which the entry does not read, as where the store's file is
    /// damaged. Nothing can go on with such a one, and it is in nobody's way but its own.
    pub fn broken_begun_accounts(&self) -> Result<Vec<String>, Error> {
        let all = all(&self.conn)?;
        let broken = all.into_iter().filter(|(_, begun)| begun.is_none());
        Ok(broken.map(|(did, _)| did).collect())
    }

    /// Keeps an account that is about to be published. It is on the disk when this
    /// returns, and only then may its operation be sent: this counts as the first time
    /// that it is.
    ///
    /// There is never more than one for a handle. If another run has begun one
    /// meanwhile, that one is given and this one is not kept; the caller goes on with
    /// the other, or not at all.
    ///
    /// Refused if an account here has the handle, while writes are closed, if the
    /// store's files can be read by other users, and if the operation names rotation keys
    /// but not the newest of the store's own ([`Error::OldStoreKey`]): then it is to be
    /// made again.
    pub fn begin_account(&self, new: &Begun) -> Result<Option<Begun>, Error> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if let Some(other) = all(&tx)?
            .into_iter()
            .filter_map(|(_, begun)| begun)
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
        crate::keys::names_the_newest(&tx, &new.operation)?;
        // Of one that does not read the keys may still be what somebody needs.
        refuse(&tx, &new.did)?;
        new.keep(&tx, 1)?;
        tx.commit()?;
        Ok(None)
    }

    /// Puts one back that was forgotten while a run was at work on it, and says whether it
    /// did. The DID may be public, and nobody else has its keys, so this is done whatever
    /// the power state, as [`Store::keep_published_account`] is. It counts as sent by
    /// several runs, so that none forgets it by itself.
    ///
    /// Does nothing if it is still there, or if the account is here. If another was begun
    /// for the handle meanwhile, both are kept. Refused, if there is something to do and
    /// the store's files can be read by other users.
    pub fn begin_account_again(&self, begun: &Begun) -> Result<bool, Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if is_begun(&tx, &begun.did)? || crate::write::is_here(&tx, &begun.did)? {
            return Ok(false);
        }
        self.check_private()?;
        begun.keep(&tx, 2)?;
        tx.commit()?;
        Ok(true)
    }

    /// Notes that the operation of an account that was begun is about to be sent once
    /// more. It must not be if this says no: then another run has finished it, or it
    /// has been forgotten. Refused while writes are closed.
    pub fn send_begun_again(&self, did: &str) -> Result<bool, Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        let Some((begun, sends)) = Begun::read(&tx, did)? else {
            return Ok(false);
        };
        begun.keep(&tx, sends.saturating_add(1))?;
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
    /// The keys are off the disk afterwards, unless somebody was reading just then.
    ///
    /// Refused while writes are closed.
    pub fn forget_begun_account(&self, did: &str, only_if_unsent: bool) -> Result<bool, Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if only_if_unsent && Begun::read(&tx, did)?.is_none_or(|(_, sends)| sends != 1) {
            return Ok(false);
        }
        let gone = remove(&tx, did)?;
        tx.commit()?;
        self.empty_log();
        Ok(gone)
    }
}
