//! Whether an account is active here. One being moved in is not until it is
//! activated; one moved away is deactivated. A deactivated account keeps its
//! repo and its blobs, and takes no writes; relays are told of each change
//! on the firehose, as the reference tells them.

use crate::write::append_event;
use crate::{Account, Error, Store};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_repo::{Event, write_block, write_header};

/// The status a deactivated account has, as `#account` events and
/// `getRepoStatus` name it.
pub const DEACTIVATED: &str = "deactivated";

impl Store {
    /// Why the account is not active, if it is not: `deactivated`. `None`
    /// for an active account.
    pub fn account_status(&self, account: &Account) -> Result<Option<String>, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT status FROM account WHERE id = ?1")?
            .query_row([account.id], |row| row.get(0))
            .optional()?
            .flatten())
    }

    /// Deactivates an account: its repo stays, and takes no writes, and
    /// relays are told it is not active. Nothing happens to one already
    /// deactivated.
    pub fn deactivate(&self, did: &str, now_micros: u64) -> Result<(), Error> {
        self.ending(|tx| {
            crate::power::open_for_writes(tx)?;
            let Some((id, status)) = status_of(tx, did)? else {
                return Err(Error::NoSuchAccount);
            };
            if status.as_deref() == Some(DEACTIVATED) {
                return Ok(());
            }
            tx.execute(
                "UPDATE account SET status = ?2 WHERE id = ?1",
                (id, DEACTIVATED),
            )?;
            append_event(
                tx,
                id,
                now_micros,
                &Event::Account {
                    did,
                    active: false,
                    status: Some(DEACTIVATED),
                },
            )?;
            Ok(())
        })?;
        self.announce();
        Ok(())
    }

    /// Activates an account, as when one moved in is ready: relays are told
    /// it is active, who it is, and where its repo stands, in that order, as
    /// the reference tells them, so that one that has never seen it can
    /// start from its current commit, which is signed anew if it is not signed
    /// with the account's key here. What others here wrote in its spaces is
    /// judged here from then on. Nothing happens to one already active.
    pub fn activate(&self, did: &str, now_micros: u64) -> Result<(), Error> {
        self.activate_with(did, None, now_micros)
    }

    /// Keeps the handle and the DID document that an account has from now on, and
    /// activates it, both or neither: a document that names this server is kept of
    /// nobody whose move was cut off just before the end.
    pub fn activate_as(
        &self,
        did: &str,
        handle: Option<&str>,
        did_doc: &[u8],
        now_micros: u64,
    ) -> Result<(), Error> {
        self.activate_with(did, Some((handle, did_doc)), now_micros)
    }

    /// Activates an account, with this for its handle and its document if they are given.
    fn activate_with(
        &self,
        did: &str,
        identity: Option<(Option<&str>, &[u8])>,
        now_micros: u64,
    ) -> Result<(), Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if let Some((handle, did_doc)) = identity {
            crate::identity_in(&tx, did, handle, did_doc, now_micros)?;
        }
        let Some((id, status)) = status_of(&tx, did)? else {
            return Err(Error::NoSuchAccount);
        };
        if status.is_none() {
            tx.commit()?;
            return Ok(());
        }
        crate::write::sign_head(&tx, id, now_micros)?;
        let (commit, rev, commit_bytes, handle): (Vec<u8>, i64, Vec<u8>, Option<String>) = tx
            .query_row(
                "SELECT commit_cid, rev, commit_bytes, handle FROM account WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        let commit = crate::cid_column(&commit)?;
        let rev = crate::rev_column(rev)?;
        // The CAR file a #sync event carries: the signed commit alone.
        let mut blocks = Vec::new();
        write_header(&mut blocks, &commit);
        if !write_block(&mut blocks, &commit, &commit_bytes) {
            return Err(Error::Corrupt("a stored commit is too large"));
        }
        tx.execute("UPDATE account SET status = NULL WHERE id = ?1", [id])?;
        crate::space::judge_from_now(&tx, id)?;
        crate::space::none_to_follow(&tx, id)?;
        append_event(
            &tx,
            id,
            now_micros,
            &Event::Account {
                did,
                active: true,
                status: None,
            },
        )?;
        append_event(
            &tx,
            id,
            now_micros,
            &Event::Identity {
                did,
                handle: handle.as_deref(),
            },
        )?;
        append_event(
            &tx,
            id,
            now_micros,
            &Event::Sync {
                did,
                rev,
                blocks: &blocks,
            },
        )?;
        tx.commit()?;
        self.say(crate::ACTIVE);
        Ok(())
    }
}

fn status_of(tx: &Transaction<'_>, did: &str) -> Result<Option<(i64, Option<String>)>, Error> {
    Ok(tx
        .prepare_cached("SELECT id, status FROM account WHERE did = ?1")?
        .query_row([did], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?)
}
