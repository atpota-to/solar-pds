//! What a write takes out of a repo while an export of it is going on.
//!
//! An export sends the repo as it stood when it began, a piece at a time, and the store is
//! written to in between. What a write puts there has a later revision, by which the export
//! passes it over. What a write deletes or replaces is set aside here, for each export that
//! has still to send it: see [`Export`](crate::Export).
//!
//! Only [`Store::write`] does so. A repo changes in other ways too: another process writes to
//! it, or one is taken in over it. The exports that are going on do not hear of those, and
//! end at their next piece.

use crate::{Error, Store, cid_column};
use rusqlite::{ToSql, Transaction};
use solarpds_drisl::Cid;
use solarpds_repo::write_block;
use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

/// How much may be set aside for one export and wait to be sent, in bytes. An ordinary post
/// takes out some five nodes of 300 bytes each, and the posts after it hardly any that the
/// first did not, however many there are. To delete old records takes far more, since each has
/// nodes of its own above it: some fifty likes at places all over a repo of 20,000 come to
/// more than this, and that ends the export.
///
/// Each export has its own, so that a reader who has stopped cannot use up another's.
const ROOM: u32 = 128 * 1024;

/// How far an export has got.
#[derive(Debug, Clone)]
pub(crate) enum Stage {
    /// Nothing written yet.
    Header,
    /// Tree nodes, having written those up to and including this revision
    /// and CID. The revision is as [`Going::leading`] has it.
    Nodes(Option<(i64, Cid)>),
    /// Records, having written those up to and including this revision,
    /// collection and record key. The revision is as for nodes.
    Records(Option<(i64, String, String)>),
    /// All written.
    Done,
}

/// The part of an export that a write has to know of, and changes.
#[derive(Debug)]
pub(crate) struct Going {
    pub(crate) account: i64,
    /// Only blocks written after this revision are wanted.
    pub(crate) since: Option<i64>,
    /// And none written after this one, which is that of the commit it began at.
    pub(crate) upto: i64,
    /// The commit that the repo is at, as far as the export has heard. None if it cannot
    /// go on.
    pub(crate) follows: Option<Cid>,
    /// Once a write has been made since it began, the number of an event after which there
    /// is none of this account that the export has not heard of.
    pub(crate) heard: Option<i64>,
    pub(crate) stage: Stage,
    pub(crate) aside: Blocks,
}

/// Blocks that are not in the store any more and have still to be sent.
#[derive(Debug, Default)]
pub(crate) struct Blocks {
    /// One after the other, as they go into the file.
    pub(crate) bytes: Vec<u8>,
    /// How many of them are nodes, and how many records.
    pub(crate) nodes: u64,
    pub(crate) records: u64,
}

/// An export has it, and the store finds it for as long as the export is there.
pub(crate) type Shared = Arc<Mutex<Going>>;

/// The exports that were begun with a store. Those that are gone stay in the list until the
/// next one begins.
pub(crate) type All = RefCell<Vec<Weak<Mutex<Going>>>>;

pub(crate) fn lock(going: &Mutex<Going>) -> MutexGuard<'_, Going> {
    going.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Going {
    /// What comes first in the order that the export reads in. One since a revision goes by
    /// the revision of each block. A whole one does not, and has 0 here for all of them.
    pub(crate) fn leading(&self, rev: i64) -> i64 {
        if self.since.is_some() { rev } else { 0 }
    }

    /// Whether a block of this revision belongs to the export.
    fn has(&self, rev: i64) -> bool {
        rev <= self.upto && self.since.is_none_or(|since| rev > since)
    }

    /// Whether this node is one that it has still to read.
    fn wants_node(&self, rev: i64, cid: &Cid) -> bool {
        self.has(rev)
            && match &self.stage {
                Stage::Header | Stage::Nodes(None) => true,
                Stage::Nodes(Some((r, c))) => {
                    (self.leading(rev), cid.as_bytes()) > (*r, c.as_bytes())
                }
                Stage::Records(_) | Stage::Done => false,
            }
    }

    /// Whether the record at this place is one that it has still to read.
    fn wants_record(&self, rev: i64, collection: &str, rkey: &str) -> bool {
        self.has(rev)
            && match &self.stage {
                Stage::Header | Stage::Nodes(_) | Stage::Records(None) => true,
                Stage::Records(Some((r, c, k))) => {
                    (self.leading(rev), collection, rkey) > (*r, c.as_str(), k.as_str())
                }
                Stage::Done => false,
            }
    }
}

/// What one write takes out, for each export that is to go on past it: none if that cannot
/// be, for want of room or because it could not be read.
pub(crate) struct Aside(Vec<(Shared, Option<Blocks>)>);

impl Aside {
    /// Looks at a tree node that is about to go.
    fn node(&mut self, tx: &Transaction<'_>, account: i64, cid: &Cid) -> Result<(), Error> {
        self.take(
            tx,
            "SELECT rev, cid, CASE WHEN length(bytes) <= ?1 THEN bytes END FROM node
             WHERE account = ?2 AND cid = ?3",
            &[&ROOM, &account, &cid.as_bytes().as_slice()],
            &|going, rev| going.wants_node(rev, cid),
            |blocks| &mut blocks.nodes,
        )
    }

    /// Looks at the record that is at a place in the repo, if there is one, before it goes or
    /// another takes its place.
    fn record(
        &mut self,
        tx: &Transaction<'_>,
        account: i64,
        (collection, rkey): (&str, &str),
    ) -> Result<(), Error> {
        self.take(
            tx,
            "SELECT rev, cid, CASE WHEN length(bytes) <= ?1 THEN bytes END FROM record
             WHERE account = ?2 AND collection = ?3 AND rkey = ?4",
            &[&ROOM, &account, &collection, &rkey],
            &|going, rev| going.wants_record(rev, collection, rkey),
            |blocks| &mut blocks.records,
        )
    }

    /// Puts the block that a statement finds with what is for each export that wants it.
    fn take(
        &mut self,
        tx: &Transaction<'_>,
        sql: &str,
        key: &[&dyn ToSql],
        wants: &dyn Fn(&Going, i64) -> bool,
        count: fn(&mut Blocks) -> &mut u64,
    ) -> Result<(), Error> {
        // Nothing is read for nobody.
        if self.0.iter().all(|(_, blocks)| blocks.is_none()) {
            return Ok(());
        }
        let mut stmt = tx.prepare_cached(sql)?;
        let mut rows = stmt.query(key)?;
        let Some(row) = rows.next()? else {
            return Ok(());
        };
        let rev = row.get(0)?;
        let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
        // None if it is larger than all the room there is: then it is not even read.
        let bytes = row.get_ref(2)?.as_blob_or_null();
        let bytes = bytes.map_err(rusqlite::Error::from)?;
        for (going, held) in &mut self.0 {
            let going = lock(going);
            let Some(blocks) = held.as_mut().filter(|_| wants(&going, rev)) else {
                continue;
            };
            // Counted before it is held, since one write may take out two hundred large
            // records. The length that goes before a block of this size has three bytes at
            // the most.
            let had = going.aside.bytes.len() + blocks.bytes.len();
            let fits = |bytes: &&[u8]| had + 3 + Cid::LEN + bytes.len() <= ROOM as usize;
            match bytes.filter(fits) {
                Some(bytes) if write_block(&mut blocks.bytes, &cid, bytes) => *count(blocks) += 1,
                _ => *held = None,
            }
        }
        Ok(())
    }
}

impl Store {
    /// Has the writes from now on know of an export.
    pub(crate) fn note_export(&self, going: &Shared) {
        let mut all = self.going.borrow_mut();
        all.retain(|one| one.strong_count() > 0);
        all.push(Arc::downgrade(going));
    }

    /// Whether nothing has happened to the repo of an export but what the export has heard
    /// of, so that it is at the commit that the export follows.
    ///
    /// That commit alone does not say so once a write has been followed. The export passes
    /// over what is newer than the commit it began at, and if the repo as it is now was taken
    /// in over itself, every block of it is: the file would end as if it were whole. No repo is
    /// taken in over that of an active account, though, and there is an event of each account
    /// that was deactivated or deleted. So there may be none that the export has not heard of.
    pub(crate) fn is_followed(&self, going: &mut Going) -> Result<bool, Error> {
        let Some(commit) = &going.follows else {
            return Ok(false);
        };
        // No number is greater than NULL, which stands for an export under which nobody wrote.
        let is_followed = self
            .conn
            .prepare_cached(
                "SELECT 1 FROM account WHERE id = ?1 AND commit_cid = ?2 AND NOT EXISTS
                     (SELECT 1 FROM event WHERE seq > ?3 AND account = ?1)",
            )?
            .exists((going.account, commit.as_bytes().as_slice(), going.heard))?;
        // The events of other accounts were looked through too, and need not be the next time.
        if is_followed && going.heard.is_some() {
            going.heard = Some(self.newest_event()?);
        }
        Ok(is_followed)
    }

    /// Reads what a write is about to take out, in its transaction and before it changes
    /// anything, for the exports of the account that have still to send it.
    ///
    /// It is theirs only once the write is committed ([`Store::hand_over`]), so one that fails
    /// has changed nothing for them. That something cannot be set aside ends exports, and does
    /// not keep anybody from writing.
    pub(crate) fn set_aside<'a>(
        &self,
        tx: &Transaction<'_>,
        account: i64,
        nodes: &[Cid],
        mut records: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<Aside, Error> {
        let mut aside = Aside(Vec::new());
        let read = (|| {
            for one in self.going.borrow().iter().filter_map(Weak::upgrade) {
                let mut going = lock(&one);
                // One that has missed something ends at its next piece, and wants nothing.
                if going.account == account && self.is_followed(&mut going)? {
                    drop(going);
                    aside.0.push((one, Some(Blocks::default())));
                }
            }
            nodes
                .iter()
                .try_for_each(|cid| aside.node(tx, account, cid))?;
            records.try_for_each(|place| aside.record(tx, account, place))
        })();
        match read {
            // After an error such as the disk's, SQLite may have taken the whole transaction
            // back. What the write did next would then be kept a statement at a time, so this
            // one does end it.
            Err(e) if tx.is_autocommit() => return Err(e),
            Err(_) => aside.0.iter_mut().for_each(|(_, blocks)| *blocks = None),
            Ok(()) => {}
        }
        Ok(aside)
    }

    /// Gives the exports what is theirs, once the write that took it out is committed. They
    /// follow its commit from now on, and have heard of its event.
    pub(crate) fn hand_over(&self, aside: Aside, commit: Cid, event: i64) {
        for (going, blocks) in aside.0 {
            let mut going = lock(&going);
            if let Some(blocks) = &blocks {
                let held = &mut going.aside;
                held.bytes.extend_from_slice(&blocks.bytes);
                held.nodes += blocks.nodes;
                held.records += blocks.records;
            } else {
                going.aside = Blocks::default();
            }
            going.follows = blocks.map(|_| commit);
            going.heard = Some(event);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{Export, RecordWrite};
    use solarpds_drisl::Encoder;
    use solarpds_repo::{Curve, SigningKey};

    const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    const POST: &str = "app.bsky.feed.post";
    const NOW: u64 = 1_800_000_000_000_000;

    /// Has `test` look at a store with an account that has a post of ten bytes, whose record
    /// key is `small`, and one that is larger than the room for an export.
    fn with_posts(name: &str, test: impl FnOnce(&Store)) {
        let dir = std::env::temp_dir().join(format!("aside-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("s.db")).unwrap();
        let key = SigningKey::from_bytes(Curve::P256, &[7; 32]).unwrap();
        store.create_account(DID, &key, NOW).unwrap();
        for (rkey, size) in [("small", 10), ("large", ROOM as usize)] {
            let mut record = Vec::new();
            let mut map = Encoder::new(&mut record);
            map.map(2).text("text").text(&"x".repeat(size));
            map.text("$type").text(POST);
            let made = RecordWrite::Create {
                collection: POST,
                rkey,
                record: &record,
            };
            store.write(DID, &[made], NOW).unwrap();
        }
        test(&store);
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn begin(store: &Store) -> Export {
        let account = store.account(DID).unwrap().unwrap();
        store.export_start(&account, None)
    }

    /// Anybody may ask for a repo as often as they like, and every write goes through the list.
    #[test]
    fn exports_that_are_gone_leave_the_list() {
        with_posts("gone", |store| {
            for _ in 0..100 {
                begin(store);
            }
            let _one = begin(store);
            assert_eq!(store.going.borrow().len(), 1);
            // One that is the commit alone never needs to be in it.
            let account = store.account(DID).unwrap().unwrap();
            let _alone = store.export_start(&account, Some(account.rev));
            assert_eq!(store.going.borrow().len(), 1);
        });
    }

    /// What waits for an export that cannot go on is let go with the write that ends it, and
    /// not when its reader next takes something, which may be long after.
    #[test]
    fn nothing_is_kept_for_an_export_that_has_ended() {
        with_posts("ended", |store| {
            let _export = begin(store);
            let going = store.going.borrow().first().and_then(Weak::upgrade);
            let going = going.unwrap();
            let held = |rkey| {
                let gone = RecordWrite::Delete {
                    collection: POST,
                    rkey,
                };
                store.write(DID, &[gone], NOW).unwrap();
                lock(&going).aside.bytes.capacity()
            };
            assert!(held("small") > 0);
            assert_eq!(held("large"), 0);
            assert!(lock(&going).follows.is_none());
        });
    }
}
