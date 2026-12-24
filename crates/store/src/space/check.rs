//! Whether what is kept of repos in spaces is whole.
//!
//! Everything that is worked out from the records when they are written, and
//! kept beside them, is worked out once more from nothing: the set hash, what
//! blobs they name and what holds those. The log of operations is held against
//! the records it should lead to. And where a space's own half is here as well,
//! what its set of writers says of a repo here is held against the repo, and its
//! policy is read. Rows that go by the number of a repo or a space that is not
//! there are looked for in every table.
//!
//! What does not agree is told one at a time, since after a bad disk there may
//! be as much of it as there are records. Nothing is changed.

use super::host::policy_column;
use super::read::{cid_at, maybe_cid_at, text_at};
use super::repo::too_long;
use super::{MODULE, schema};
use crate::{Account, Error, Store};
use rusqlite::OptionalExtension;
use solarpds_drisl::Cid;
use solarpds_repo::blob_refs;
use solarpds_space::{SetHash, star};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Something that is not as it must be. All but [`Fault::BlobMissing`] mean
/// that the file has been damaged, or that this program is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// What is kept under this path is not the record that its CID is of, or is
    /// no record.
    Record(String),
    /// The set hash that is kept is not that of the records.
    SetHash,
    /// The digest in the repo's head is not that of the records. Nobody who
    /// reads the repo can take it for whole.
    Digest,
    /// The log does not have as many operations as the head says.
    LogCount,
    /// The log does not end at the head's revision.
    LogEnd,
    /// The log has an operation that does not follow on the one before it on
    /// the same record, or does not lead to the record that is there.
    LogStep(String),
    /// What is noted of the blobs that the record of this path names is not
    /// what it names.
    Names(String),
    /// This many notes of blobs are for records that are not there.
    StrayNames(u64),
    /// A record names this blob, and nothing keeps it from being let go.
    NotHeld(Cid),
    /// This blob is held for a record in a space, and none names it: it takes
    /// up room for nothing.
    HeldForNothing(Cid),
    /// A record names this blob, and it is not here. So it is while a move is
    /// under way, until it has been copied.
    BlobMissing(Cid),
    /// The file of this blob is not as long as it was when it was taken in.
    BlobLength(Cid),
    /// The space is here as well, and its set of writers has the repo at
    /// another revision than it is at, or with another digest. Somebody who
    /// follows the space never takes the repo for whole.
    Writer,
    /// The space's own revision is earlier than one that its set of writers has
    /// for it. Somebody who follows the space misses what comes next.
    SpaceRev,
    /// The space's policy is not one. Nobody is let in to the space, and whatever
    /// is asked about it is an error.
    Policy,
    /// There are rows in this table that are nobody's: they take up room for
    /// nothing.
    StrayRows(&'static str),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Record(path) => write!(f, "The record {path} is damaged."),
            Fault::SetHash => f.write_str("The set hash that is kept is not that of the records."),
            Fault::Digest => f.write_str("The repo's digest is not that of its records."),
            Fault::LogCount => {
                f.write_str("The log of operations is not as long as the repo says.")
            }
            Fault::LogEnd => {
                f.write_str("The log of operations does not end at the repo's revision.")
            }
            Fault::LogStep(path) => write!(
                f,
                "The log of operations does not lead to the record {path} as it is."
            ),
            Fault::Names(path) => write!(
                f,
                "The blobs noted for the record {path} are not those that it names."
            ),
            Fault::StrayNames(count) => {
                write!(
                    f,
                    "Blobs are noted {count} times for records that are not there."
                )
            }
            Fault::NotHeld(cid) => {
                write!(
                    f,
                    "The blob {cid} is needed, and could be deleted as unused."
                )
            }
            Fault::HeldForNothing(cid) => {
                write!(f, "The blob {cid} is kept, and nothing needs it.")
            }
            Fault::BlobMissing(cid) => write!(f, "The blob {cid} is not here."),
            Fault::BlobLength(cid) => {
                write!(f, "The file of the blob {cid} is cut short, or too long.")
            }
            Fault::Writer => {
                f.write_str("The space's list of writers does not have the repo as it is.")
            }
            Fault::SpaceRev => {
                f.write_str("The space's revision is behind that of its list of writers.")
            }
            Fault::Policy => f.write_str("The space's rule cannot be read."),
            Fault::StrayRows(table) => {
                write!(f, "The table {table} has rows that are nobody's.")
            }
        }
    }
}

/// Where a [`Fault`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaultAt<'a> {
    /// The account, unless it is no account's.
    pub did: Option<&'a str>,
    /// The space its repo is in, unless it is no one repo's.
    pub space: Option<&'a str>,
}

/// How much was looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Checked {
    /// Repos in spaces.
    pub repos: u64,
    /// Records in those.
    pub records: u64,
    /// Blobs that those name, each counted once for each account.
    pub blobs: u64,
}

/// How much later than a repo here its space may have it, as a revision: five
/// minutes, with what a revision has below its time. The server a repo was moved
/// here from may have had a clock that was ahead, and its last word stands
/// until the repo is written to here.
const AHEAD: i64 = (super::writers::AHEAD_MICROS as i64) << 10;

/// The head of a repo as its row says it, whatever that is.
struct Head {
    rows: i64,
    rev: i64,
    data: Vec<u8>,
    ops: i64,
    floor: Option<i64>,
}

/// A table, and how to get from one number that its rows go by to the next: a
/// step down an index, however many rows have the number.
type Numbered = (&'static str, &'static str);

/// The numbers of rows that are a repo's or wait to be cleared, and the tables
/// that go by them.
const BY_REPO: (&str, [Numbered; 4]) = (
    "SELECT rows FROM space_repo UNION SELECT rows FROM space_spare ORDER BY 1",
    [
        (
            "space_record",
            "SELECT min(repo) FROM space_record WHERE repo > ?1",
        ),
        ("space_op", "SELECT min(repo) FROM space_op WHERE repo > ?1"),
        (
            "space_record_blob",
            "SELECT min(repo) FROM space_record_blob WHERE repo > ?1",
        ),
        (
            "space_state",
            "SELECT min(repo) FROM space_state WHERE repo > ?1",
        ),
    ],
);

/// The numbers of spaces, and the tables that go by them. A space that was
/// deleted keeps its own: those who listen to it have still to be told.
const BY_SPACE: (&str, [Numbered; 3]) = (
    "SELECT id FROM space ORDER BY 1",
    [
        (
            "space_member",
            "SELECT min(space) FROM space_member WHERE space > ?1",
        ),
        (
            "space_writer",
            "SELECT min(space) FROM space_writer WHERE space > ?1",
        ),
        (
            "space_listener",
            "SELECT min(space) FROM space_listener WHERE space > ?1",
        ),
    ],
);

impl Store {
    /// Looks through every repo in a space, of every account, and all that
    /// hangs on them, and gives `each` what is not as it must be and where.
    ///
    /// Each repo is read as of one moment, and others may write between two of
    /// them. Every record is read and hashed, so this takes a while. What
    /// cannot be read as what it should be is a fault like any other, and does
    /// not end the check. A file that SQLite cannot read is another matter: see
    /// [`Store::quick_check`](crate::Store::quick_check).
    pub fn space_check(&self, each: &mut dyn FnMut(FaultAt<'_>, Fault)) -> Result<Checked, Error> {
        let mut checked = Checked::default();
        if !schema::present(&self.conn)? {
            return Ok(checked);
        }
        let mut last = 0;
        while let Some(repo) = self.repo_after(last)? {
            self.snapshot(|store| store.check_repo(repo, &mut checked, each))?;
            last = repo;
        }
        let mut last = String::new();
        while let [account] = &self.accounts_page(Some(&last), 1)?[..] {
            self.snapshot(|store| store.check_holds(account, &mut checked, each))?;
            last.clone_from(&account.did);
        }
        self.snapshot(|store| store.check_spaces(each))?;
        self.snapshot(|store| store.check_policies(each))?;
        for (known, tables) in [(BY_REPO.0, &BY_REPO.1[..]), (BY_SPACE.0, &BY_SPACE.1[..])] {
            self.snapshot(|store| store.check_numbers(known, tables, each))?;
        }
        Ok(checked)
    }

    /// The number of the repo after this one.
    fn repo_after(&self, last: i64) -> Result<Option<i64>, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT min(id) FROM space_repo WHERE id > ?1")?
            .query_row([last], |row| row.get(0))?)
    }

    /// Looks through one repo.
    fn check_repo(
        &self,
        repo: i64,
        checked: &mut Checked,
        each: &mut dyn FnMut(FaultAt<'_>, Fault),
    ) -> Result<(), Error> {
        let (did, space, head) = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT a.did, s.uri, r.rows, r.rev, r.data, r.ops, r.floor
                 FROM space_repo r LEFT JOIN space s ON s.id = r.space
                 LEFT JOIN account a ON a.id = r.account
                 WHERE r.id = ?1",
            )?;
            let mut found = stmt.query([repo])?;
            let Some(row) = found.next()? else {
                return Ok(());
            };
            let head = Head {
                rows: row.get(2)?,
                rev: row.get(3)?,
                data: row.get(4)?,
                ops: row.get(5)?,
                floor: row.get(6)?,
            };
            let did: Option<String> = row.get(0)?;
            let space: Option<String> = row.get(1)?;
            (did, space, head)
        };
        let at = FaultAt {
            did: did.as_deref(),
            space: space.as_deref(),
        };
        if did.is_none() || space.is_none() {
            each(at, Fault::StrayRows("space_repo"));
        }
        checked.repos += 1;
        self.check_records(&head, checked, &mut |fault| each(at, fault))?;
        self.check_log(&head, &mut |fault| each(at, fault))?;
        self.check_writer(repo, &head, &mut |fault| each(at, fault))
    }

    /// Holds what the space's set of writers has for a repo against the repo, if
    /// the space's own half is here too.
    ///
    /// That the set has an earlier revision is no fault but for the authority
    /// itself, whose own word always counts: anybody else may have been refused
    /// since, by the policy or by the app it leaves it to. Nor is it one that
    /// the set has none. Whoever was taken out is passed over: that may have been at
    /// another server, which says no more than that it was, and nothing is served by it.
    fn check_writer(
        &self,
        repo: i64,
        head: &Head,
        each: &mut dyn FnMut(Fault),
    ) -> Result<(), Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT w.repo_rev, w.data, s.host = a.id, a.status IS NULL
             FROM space_repo r JOIN space s ON s.id = r.space JOIN account a ON a.id = r.account
             JOIN space_writer w ON w.space = s.id AND w.did = a.did
             WHERE r.id = ?1 AND w.removed IS NULL
               AND s.host IS NOT NULL AND s.policy IS NOT NULL",
        )?;
        let mut found = stmt.query([repo])?;
        let Some(row) = found.next()? else {
            return Ok(());
        };
        let rev: i64 = row.get(0)?;
        let data = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
        let (own, active): (bool, bool) = (row.get(2)?, row.get(3)?);
        let agrees = if rev == head.rev {
            data == head.data
        } else if own {
            false
        } else {
            // One that is not active may have moved away, and gone on there.
            !active || rev.saturating_sub(head.rev) <= AHEAD
        };
        if !agrees {
            each(Fault::Writer);
        }
        Ok(())
    }

    /// Looks at each space whose authority is here.
    fn check_spaces(&self, each: &mut dyn FnMut(FaultAt<'_>, Fault)) -> Result<(), Error> {
        let mut stmt = self.conn.prepare(
            "SELECT s.uri, a.did FROM space s LEFT JOIN account a ON a.id = s.host
             WHERE s.host IS NOT NULL AND EXISTS (
               SELECT 1 FROM space_writer w
               WHERE w.space = s.id AND w.space_rev > ifnull(s.rev, 0))",
        )?;
        let mut found = stmt.query([])?;
        while let Some(row) = found.next()? {
            let did: Option<String> = row.get(1)?;
            let at = FaultAt {
                did: did.as_deref(),
                space: Some(text_at(row, 0)?),
            };
            each(at, Fault::SpaceRev);
        }
        Ok(())
    }

    /// Reads the policy of each space that has one.
    fn check_policies(&self, each: &mut dyn FnMut(FaultAt<'_>, Fault)) -> Result<(), Error> {
        let mut stmt = self.conn.prepare(
            "SELECT s.uri, a.did, s.policy FROM space s LEFT JOIN account a ON a.id = s.host
             WHERE s.policy IS NOT NULL",
        )?;
        let mut found = stmt.query([])?;
        while let Some(row) = found.next()? {
            if text_at(row, 2).and_then(policy_column).is_err() {
                let did: Option<String> = row.get(1)?;
                let at = FaultAt {
                    did: did.as_deref(),
                    space: Some(text_at(row, 0)?),
                };
                each(at, Fault::Policy);
            }
        }
        Ok(())
    }

    /// Hashes every record again, and holds what is kept beside them against
    /// them.
    fn check_records(
        &self,
        head: &Head,
        checked: &mut Checked,
        each: &mut dyn FnMut(Fault),
    ) -> Result<(), Error> {
        let mut hash = SetHash::empty();
        let mut noted = 0u64;
        let mut stmt = self
            .conn
            .prepare("SELECT path, cid, bytes FROM space_record WHERE repo = ?1 ORDER BY path")?;
        let mut names = self
            .conn
            .prepare("SELECT cid FROM space_record_blob WHERE repo = ?1 AND path = ?2")?;
        let mut rows = stmt.query([head.rows])?;
        while let Some(row) = rows.next()? {
            checked.records += 1;
            let path = text_at(row, 0)?;
            let bytes = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
            let kept = cid_at(row, 1).ok();
            match star::record(path.as_bytes(), bytes) {
                Ok((_, cid)) if kept == Some(cid) => {}
                _ => each(Fault::Record(path.to_owned())),
            }
            // As the head was worked out: from the CID that is kept.
            if let Some(cid) = &kept {
                hash.add(path, cid).map_err(too_long)?;
            }
            let named: BTreeSet<Cid> = blob_refs(bytes)
                .unwrap_or_default()
                .into_iter()
                .map(|found| found.cid)
                .collect();
            let mut here = BTreeSet::new();
            let mut readable = true;
            let mut found = names.query((head.rows, path))?;
            while let Some(row) = found.next()? {
                noted += 1;
                match cid_at(row, 0) {
                    Ok(cid) => _ = here.insert(cid),
                    Err(_) => readable = false,
                }
            }
            if named != here || !readable {
                each(Fault::Names(path.to_owned()));
            }
        }
        let state: Option<Vec<u8>> = self
            .conn
            .prepare_cached("SELECT state FROM space_state WHERE repo = ?1")?
            .query_row([head.rows], |row| row.get(0))
            .optional()?;
        // An empty repo has none.
        let state = state.unwrap_or_else(|| SetHash::empty().as_bytes().to_vec());
        if state != hash.as_bytes() {
            each(Fault::SetHash);
        }
        if head.data != hash.data() {
            each(Fault::Digest);
        }
        let all: i64 = self
            .conn
            .prepare_cached("SELECT count(*) FROM space_record_blob WHERE repo = ?1")?
            .query_row([head.rows], |row| row.get(0))?;
        let stray = u64::try_from(all).unwrap_or(0).saturating_sub(noted);
        if stray != 0 {
            each(Fault::StrayNames(stray));
        }
        Ok(())
    }

    /// Follows the log back from its end. The last operation on each record
    /// must have led to what is there, and each before it to what the next
    /// began with.
    ///
    /// What it remembers is the records that the log names, and a log is let
    /// grow no longer than some thousands.
    fn check_log(&self, head: &Head, each: &mut dyn FnMut(Fault)) -> Result<(), Error> {
        let mut wanted: BTreeMap<String, Option<Cid>> = BTreeMap::new();
        let (mut count, mut end) = (0i64, None);
        let mut stmt = self.conn.prepare(
            "SELECT o.path, o.cid, o.prev, o.rev, r.cid
             FROM space_op o LEFT JOIN space_record r ON r.repo = o.repo AND r.path = o.path
             WHERE o.repo = ?1 ORDER BY o.rev DESC, o.idx DESC",
        )?;
        let mut rows = stmt.query([head.rows])?;
        while let Some(row) = rows.next()? {
            count += 1;
            if end.is_none() {
                end = Some(row.get::<_, i64>(3)?);
            }
            let path = text_at(row, 0)?;
            let before = maybe_cid_at(row, 2);
            // The CID of a record that cannot be read is a fault of its own.
            let led_to = match wanted.get(path) {
                Some(wanted) => Some(*wanted),
                None => maybe_cid_at(row, 4).ok(),
            };
            if maybe_cid_at(row, 1).ok() != led_to || before.is_err() {
                each(Fault::LogStep(path.to_owned()));
            }
            wanted.insert(path.to_owned(), before.unwrap_or_default());
        }
        // A log that nothing was let go from begins before there was a record.
        if head.floor.is_none() {
            for (path, before) in wanted {
                if before.is_some() {
                    each(Fault::LogStep(path));
                }
            }
        }
        if count != head.ops {
            each(Fault::LogCount);
        }
        // Emptied, it goes back to the revision that emptied it.
        if end.or(head.floor) != Some(head.rev) {
            each(Fault::LogEnd);
        }
        Ok(())
    }

    /// Looks at each blob that an account's records in spaces name, or that is
    /// held for one.
    fn check_holds(
        &self,
        account: &Account,
        checked: &mut Checked,
        each: &mut dyn FnMut(FaultAt<'_>, Fault),
    ) -> Result<(), Error> {
        let no_space = FaultAt {
            did: Some(&account.did),
            space: None,
        };
        // Rows that wait to be cleared hold what they name as well, and are no
        // repo's: a blob that only those name is not counted.
        let named_by = |table: &str| {
            format!(
                "EXISTS (SELECT 1 FROM {table} n WHERE n.account = ?1 AND EXISTS (
                   SELECT 1 FROM space_record_blob b WHERE b.repo = n.rows AND b.cid = h.cid))"
            )
        };
        let mut held = self.conn.prepare(&format!(
            "SELECT h.cid, {}, {} FROM blob_hold h
             WHERE h.account = ?1 AND h.module = ?2 ORDER BY h.cid",
            named_by("space_repo"),
            named_by("space_spare")
        ))?;
        let mut rows = held.query((account.id, MODULE.0))?;
        while let Some(row) = rows.next()? {
            if row.get(1)? {
                checked.blobs += 1;
            } else if !row.get::<_, bool>(2)? {
                each(
                    no_space,
                    match cid_at(row, 0) {
                        Ok(cid) => Fault::HeldForNothing(cid),
                        Err(_) => Fault::StrayRows("blob_hold"),
                    },
                );
            }
        }

        let mut last = i64::MIN;
        while let Some((space, rows)) = self
            .conn
            .prepare_cached(
                "SELECT space, rows FROM space_repo WHERE account = ?1 AND space > ?2
                 ORDER BY space LIMIT 1",
            )?
            .query_row((account.id, last), |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?
        {
            self.check_named(account, space, rows, checked, each)?;
            last = space;
        }
        Ok(())
    }

    /// Looks at each blob that one repo names. A fault is told of only at the
    /// first of the account's repos that names the blob: it is one blob.
    fn check_named(
        &self,
        account: &Account,
        space: i64,
        rows: i64,
        checked: &mut Checked,
        each: &mut dyn FnMut(FaultAt<'_>, Fault),
    ) -> Result<(), Error> {
        let mut named = self.conn.prepare_cached(
            "SELECT DISTINCT cid,
                    EXISTS (SELECT 1 FROM blob_hold h
                            WHERE h.account = ?1 AND h.cid = b.cid AND h.module = ?2)
             FROM space_record_blob b WHERE repo = ?3 ORDER BY cid",
        )?;
        let mut before = self.conn.prepare_cached(
            "SELECT 1 FROM space_repo r WHERE r.account = ?1 AND r.space < ?2
               AND EXISTS (SELECT 1 FROM space_record_blob b WHERE b.repo = r.rows AND b.cid = ?3)",
        )?;
        let mut rows = named.query((account.id, MODULE.0, rows))?;
        while let Some(row) = rows.next()? {
            // One that cannot be read is a fault of the record's.
            let Ok(cid) = cid_at(row, 0) else {
                continue;
            };
            let held: bool = row.get(1)?;
            let here = self.blob_held(account, &cid)?.map(|(_, size)| size);
            // Only its length: to read every picture would take hours.
            let whole = here.is_none_or(|size| {
                std::fs::metadata(self.blob_dir(account).join(cid.to_string()))
                    .is_ok_and(|file| i64::try_from(file.len()) == Ok(size))
            });
            if (held && here.is_some() && whole)
                || before.exists((account.id, space, cid.as_bytes().as_slice()))?
            {
                continue;
            }
            let uri: Option<String> = self
                .conn
                .prepare_cached("SELECT uri FROM space WHERE id = ?1")?
                .query_row([space], |row| row.get(0))
                .optional()?;
            let at = FaultAt {
                did: Some(&account.did),
                space: uri.as_deref(),
            };
            if !held {
                checked.blobs += 1;
                each(at, Fault::NotHeld(cid));
            }
            if here.is_none() {
                each(at, Fault::BlobMissing(cid));
            }
            if !whole {
                each(at, Fault::BlobLength(cid));
            }
        }
        Ok(())
    }

    /// Looks for rows in these tables whose number is none of those that `known`
    /// asks for.
    fn check_numbers(
        &self,
        known: &str,
        tables: &[Numbered],
        each: &mut dyn FnMut(FaultAt<'_>, Fault),
    ) -> Result<(), Error> {
        // In order, as the tables have theirs.
        let mut known = self.conn.prepare(known)?;
        let nobody = FaultAt {
            did: None,
            space: None,
        };
        for (table, next) in tables {
            let mut next = self.conn.prepare(next)?;
            let mut last = i64::MIN;
            let mut known = known.query([])?;
            let mut at: Option<i64> = None;
            while let Some(number) = next.query_row([last], |row| row.get::<_, Option<i64>>(0))? {
                while at.is_none_or(|at| at < number)
                    && let Some(row) = known.next()?
                {
                    at = Some(row.get(0)?);
                }
                if at != Some(number) {
                    each(nobody, Fault::StrayRows(table));
                    break;
                }
                last = number;
            }
        }
        Ok(())
    }
}
