//! Reading a repo in a space: its records, its log of operations, its blobs,
//! and which spaces an account has a repo in.
//!
//! Every read takes a [`SpaceHead`], so that its answer is of the repo that
//! head is of. Those that must agree are made inside one
//! [`Store::snapshot`] with the head.
//!
//! None of it asks whether the account is active, which is for the caller: one
//! that is being moved in or out is read all the same.
//!
//! Whatever there may be much of is handed to the caller one at a time, who
//! says when to stop. So a page is cut where the caller likes, by number or by
//! size, and none is held here.

use super::{MODULE, SpaceHead, SpaceOp, repo, schema};
use crate::{Account, BlobInfo, Error, Store, account_row, cid_column, rev_column, rev_value};
use rusqlite::Row;
use solarpds_drisl::Cid;
use solarpds_syntax::{Did, Nsid, SpaceRef, Tid};

/// Comes after every path: each begins with a letter.
const AFTER_EVERY_PATH: &str = "\u{7f}";

/// How large a repo in a space is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpaceSize {
    /// How many records it has.
    pub records: u64,
    /// How many bytes those are in an archive, each with its path and what
    /// goes round it.
    pub bytes: u64,
}

/// The query behind [`Store::space_records`]: the paths between two, neither
/// of which is one of them.
fn records_sql(values: bool, reverse: bool) -> &'static str {
    match (values, reverse) {
        (true, false) => {
            "SELECT path, cid, bytes FROM space_record
             WHERE repo = ?1 AND path > ?2 AND path < ?3 ORDER BY path DESC"
        }
        (true, true) => {
            "SELECT path, cid, bytes FROM space_record
             WHERE repo = ?1 AND path > ?2 AND path < ?3 ORDER BY path ASC"
        }
        (false, false) => {
            "SELECT path, cid, x'' FROM space_record
             WHERE repo = ?1 AND path > ?2 AND path < ?3 ORDER BY path DESC"
        }
        (false, true) => {
            "SELECT path, cid, x'' FROM space_record
             WHERE repo = ?1 AND path > ?2 AND path < ?3 ORDER BY path ASC"
        }
    }
}

/// The query behind [`Store::spaces_of`]: the spaces that an account has a repo
/// in, and those between two references whose authority it is.
const SPACES_SQL: &str = "
SELECT s.uri, s.policy IS NULL
FROM (SELECT space AS id FROM space_repo WHERE account = ?2
      UNION SELECT id FROM space WHERE uri > ?3 AND uri < ?4 AND host = ?2) n
CROSS JOIN space s ON s.id = n.id
WHERE s.uri > ?1 ORDER BY s.uri";

/// A CID from a column of a row.
pub(super) fn cid_at(row: &Row<'_>, at: usize) -> Result<Cid, Error> {
    cid_column(row.get_ref(at)?.as_blob().map_err(rusqlite::Error::from)?)
}

/// A CID from a column that may have none.
pub(super) fn maybe_cid_at(row: &Row<'_>, at: usize) -> Result<Option<Cid>, Error> {
    row.get_ref(at)?
        .as_blob_or_null()
        .map_err(rusqlite::Error::from)?
        .map(cid_column)
        .transpose()
}

/// Text from a column of a row.
pub(super) fn text_at<'r>(row: &'r Row<'_>, at: usize) -> Result<&'r str, Error> {
    Ok(row.get_ref(at)?.as_str().map_err(rusqlite::Error::from)?)
}

/// How many bytes a pair takes in an archive, with the byte before it and the
/// two lengths, which are varints of seven bits a byte.
fn pair_len(path: u64, record: u64) -> u64 {
    let len = |n: u64| u64::from((n | 1).ilog2() / 7 + 1);
    1 + len(path) + path + len(record) + record
}

impl Store {
    /// The records of a repo in a space, or of one collection of it, by path:
    /// from the last to the first, or with `reverse` from the first to the
    /// last. `after` is the path of the record the last page ended with, in
    /// whichever direction; it need not be there any more.
    ///
    /// `each` is given a record's path, its CID and its bytes, and ends the
    /// page by saying no. Without `values` the bytes are none, and are not read
    /// from the disk either.
    pub fn space_records(
        &self,
        head: &SpaceHead,
        collection: Option<Nsid<'_>>,
        after: Option<&str>,
        reverse: bool,
        values: bool,
        each: &mut dyn FnMut(&str, &Cid, &[u8]) -> bool,
    ) -> Result<(), Error> {
        // A collection's own slash, and so the empty path, are no records'.
        let (mut from, mut to) = match collection {
            Some(collection) => (
                format!("{collection}/"),
                repo::after_collection(collection.as_str()),
            ),
            None => (String::new(), AFTER_EVERY_PATH.to_owned()),
        };
        if let Some(after) = after {
            if reverse && after > from.as_str() {
                after.clone_into(&mut from);
            } else if !reverse && after < to.as_str() {
                after.clone_into(&mut to);
            }
        }
        let mut stmt = self.conn.prepare_cached(records_sql(values, reverse))?;
        let mut rows = stmt.query((head.rows, from, to))?;
        while let Some(row) = rows.next()? {
            let bytes = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
            if !each(text_at(row, 0)?, &cid_at(row, 1)?, bytes) {
                break;
            }
        }
        Ok(())
    }

    /// How large a repo in a space is. Stops counting once it is past `most`
    /// bytes, so that asking whether a repo is small does not read a large one:
    /// a size over `most` says only that it is over it.
    pub fn space_size(&self, head: &SpaceHead, most: u64) -> Result<SpaceSize, Error> {
        // SQLite knows how long a record is without reading it.
        let mut stmt = self.conn.prepare_cached(
            "SELECT length(path), length(bytes) FROM space_record WHERE repo = ?1 ORDER BY path",
        )?;
        let mut rows = stmt.query([head.rows])?;
        let mut size = SpaceSize::default();
        while let Some(row) = rows.next()?
            && size.bytes <= most
        {
            size.records += 1;
            // Paths are ASCII, so their characters are their bytes.
            let len = |at| -> Result<u64, Error> {
                Ok(u64::try_from(row.get::<_, i64>(at)?).unwrap_or(0))
            };
            size.bytes += pair_len(len(0)?, len(1)?);
        }
        Ok(size)
    }

    /// The operations of a repo in a space after one of them, by its revision
    /// and position, or from the first there ever was; somebody who has only a
    /// revision has all of it, which is `(rev, u32::MAX)`.
    ///
    /// Says no, and gives none, if the log does not go back that far. It does
    /// not if `after` is less than `(floor, u32::MAX)`, or is not given and
    /// there is a floor: see `oplog`. Whoever asked has to read the whole repo.
    pub fn space_ops(
        &self,
        head: &SpaceHead,
        after: Option<(Tid, u32)>,
        each: &mut dyn FnMut(SpaceOp) -> bool,
    ) -> Result<bool, Error> {
        if head
            .floor
            .is_some_and(|floor| after.is_none_or(|after| after < (floor, u32::MAX)))
        {
            return Ok(false);
        }
        let (rev, idx) = match after {
            // A revision too large to be kept is later than every one that is.
            Some((rev, idx)) => (rev_value(rev).unwrap_or(i64::MAX), i64::from(idx)),
            None => (-1, 0),
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT rev, idx, path, cid, prev FROM space_op
             WHERE repo = ?1 AND (rev, idx) > (?2, ?3) ORDER BY rev, idx",
        )?;
        let mut rows = stmt.query((head.rows, rev, idx))?;
        while let Some(row) = rows.next()? {
            let op = SpaceOp {
                rev: rev_column(row.get(0)?)?,
                idx: row.get(1)?,
                path: row.get(2)?,
                cid: maybe_cid_at(row, 3)?,
                prev: maybe_cid_at(row, 4)?,
            };
            if !each(op) {
                break;
            }
        }
        Ok(true)
    }

    /// The head of the archive a repo came from, its revision and its digest,
    /// until the repo is first written to here. By them a move that is run
    /// again sees whether anything has been written where it came from.
    ///
    /// It is let go when the account is deactivated. So a repo of an account
    /// that is not active and has one was brought by the move that is under way,
    /// and not by one before it. Or it is the repo's own head: then the account
    /// has moved away, the repo has gone along, and this is what it was then.
    /// One that is brought always gets a later revision than it had.
    pub fn space_source(&self, head: &SpaceHead) -> Result<Option<(Tid, [u8; 32])>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT source_rev, source_data FROM space_repo
             WHERE id = ?1 AND source_rev IS NOT NULL",
        )?;
        let mut rows = stmt.query([head.repo])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let data = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
        Ok(Some((rev_column(row.get(0)?)?, repo::digest_column(data)?)))
    }

    /// Whether a record of a repo names a blob, whether or not that is here.
    pub fn space_names(&self, head: &SpaceHead, cid: &Cid) -> Result<bool, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT 1 FROM space_record_blob WHERE repo = ?1 AND cid = ?2 LIMIT 1")?
            .exists((head.rows, cid.as_bytes().as_slice()))?)
    }

    /// Whether a repo has a record in it that the account wrote, and not only
    /// those that the policy and the members of a space of its own are published
    /// as.
    pub fn space_written(&self, head: &SpaceHead) -> Result<bool, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT path FROM space_record WHERE repo = ?1 AND path >= ?2 ORDER BY path LIMIT 1",
        )?;
        let mut from = String::new();
        loop {
            let mut rows = stmt.query((head.rows, &from))?;
            let Some(row) = rows.next()? else {
                return Ok(false);
            };
            let path = text_at(row, 0)?;
            if !repo::published(path) {
                return Ok(true);
            }
            let (collection, _) = path.split_once('/').unwrap_or((path, ""));
            from = repo::after_collection(collection);
        }
    }

    /// A blob that is here and that a record of this very repo names. No other
    /// is given: that the store has it for something else is nobody's business
    /// who may read only this.
    pub fn space_blob(&self, head: &SpaceHead, cid: &Cid) -> Result<Option<BlobInfo>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT a.id, a.did, a.commit_cid, a.rev, a.data_cid, a.handle, b.mime, b.size
             FROM space_repo r JOIN account a ON a.id = r.account
             JOIN blob b ON b.account = r.account AND b.cid = ?3
             WHERE r.id = ?1
               AND EXISTS (SELECT 1 FROM space_record_blob WHERE repo = ?2 AND cid = ?3)",
        )?;
        let mut rows = stmt.query((head.repo, head.rows, cid.as_bytes().as_slice()))?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let size: i64 = row.get(7)?;
        Ok(Some(BlobInfo {
            cid: *cid,
            mime: row.get(6)?,
            size: u64::try_from(size).map_err(|_| Error::Corrupt("a blob's size is negative"))?,
            path: self.blob_dir(&account_row(row)?).join(cid.to_string()),
        }))
    }

    /// The blobs the records of a repo in a space name, here or not, each
    /// once, in order of CID, after one of them.
    pub fn space_blobs(
        &self,
        head: &SpaceHead,
        after: Option<&Cid>,
        each: &mut dyn FnMut(&Cid) -> bool,
    ) -> Result<(), Error> {
        // From each blob to the next, however many records name it.
        let mut stmt = self.conn.prepare_cached(
            "SELECT cid FROM space_record_blob WHERE repo = ?1 AND cid > ?2 ORDER BY cid LIMIT 1",
        )?;
        let mut last = after.copied();
        loop {
            // An empty value sorts before every CID.
            let from: &[u8] = last.as_ref().map_or(&[], |cid| cid.as_bytes().as_slice());
            let mut rows = stmt.query((head.rows, from))?;
            let Some(row) = rows.next()? else {
                return Ok(());
            };
            let cid = cid_at(row, 0)?;
            if !each(&cid) {
                return Ok(());
            }
            last = Some(cid);
        }
    }

    /// The spaces an account has a repo in or is the authority of, by their
    /// references in order, after one of them: those of one authority, or of
    /// one type, if either is given.
    ///
    /// A space of its own that the account has deleted is not among them, and nor
    /// is one that it has taken along to another server and not brought back.
    /// One that somebody else has deleted is, for whoever has a repo in it: the
    /// repo is still theirs, and nobody has to tell them.
    pub fn spaces_of(
        &self,
        account: &Account,
        authority: Option<Did<'_>>,
        kind: Option<Nsid<'_>>,
        after: Option<&str>,
        each: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error> {
        if !schema::present(&self.conn)? {
            return Ok(());
        }
        let own = format!("at:space/{}/", account.did);
        let prefix = authority.map(|authority| format!("at:space/{authority}/"));
        // Nothing before the first of the authority's can be one of them.
        let from = after
            .unwrap_or_default()
            .max(prefix.as_deref().unwrap_or_default());
        // By the account and not along all the spaces that anybody here is in.
        // Its own are those that begin with its DID.
        let mut stmt = self.conn.prepare_cached(SPACES_SQL)?;
        // The character after a slash.
        let end = format!("at:space/{}0", account.did);
        let mut rows = stmt.query((from, account.id, &own, end))?;
        while let Some(row) = rows.next()? {
            let uri = text_at(row, 0)?;
            if prefix
                .as_ref()
                .is_some_and(|prefix| !uri.starts_with(prefix))
            {
                break;
            }
            if row.get(1)? && uri.starts_with(&own) {
                continue;
            }
            if let Some(kind) = kind {
                let space =
                    SpaceRef::new(uri).map_err(|_| Error::Corrupt("a stored space's reference"))?;
                if space.kind() != kind {
                    continue;
                }
            }
            if !each(uri) {
                break;
            }
        }
        Ok(())
    }

    /// The blobs an account's records in spaces name that are not here, each
    /// once, in order of CID, with a space it is named in: what a move has
    /// still to copy. `each` may take the blob in as it is told of it.
    pub fn space_missing_blobs(
        &self,
        account: &Account,
        each: &mut dyn FnMut(&Cid, &str),
    ) -> Result<(), Error> {
        if !schema::present(&self.conn)? {
            return Ok(());
        }
        let mut last: Option<Cid> = None;
        loop {
            let from: &[u8] = last.as_ref().map_or(&[], |cid| cid.as_bytes().as_slice());
            // A blob may be held for rows that are only waiting to be cleared.
            // No repo names it then.
            let found: Option<(Cid, Option<String>)> = {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT h.cid,
                       (SELECT s.uri FROM space_repo r JOIN space s ON s.id = r.space
                        WHERE r.account = h.account
                          AND EXISTS (SELECT 1 FROM space_record_blob n
                                      WHERE n.repo = r.rows AND n.cid = h.cid)
                        LIMIT 1)
                     FROM blob_hold h
                     WHERE h.account = ?1 AND h.cid > ?2 AND h.module = ?3
                       AND NOT EXISTS (SELECT 1 FROM blob b
                                       WHERE b.account = h.account AND b.cid = h.cid)
                     ORDER BY h.cid LIMIT 1",
                )?;
                let mut rows = stmt.query((account.id, from, MODULE.0))?;
                match rows.next()? {
                    Some(row) => Some((cid_at(row, 0)?, row.get(1)?)),
                    None => None,
                }
            };
            let Some((cid, space)) = found else {
                return Ok(());
            };
            if let Some(space) = space {
                each(&cid, &space);
            }
            last = Some(cid);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// How SQLite goes about a query, a step a line.
    fn plan(sql: &str) -> Vec<String> {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::schema::prepare(&conn, true).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        schema::ensure(&tx).unwrap();
        let mut stmt = tx.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let any = vec![1i64; stmt.parameter_count()];
        stmt.query_map(rusqlite::params_from_iter(any), |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// A page of a large repo costs what the page has, and not what the repo
    /// has.
    #[test]
    fn a_page_of_records_is_found_and_not_sorted() {
        for values in [true, false] {
            for reverse in [true, false] {
                let plan = plan(records_sql(values, reverse));
                assert_eq!(plan.len(), 1, "{plan:?}");
                assert!(
                    plan.iter().all(|step| step.starts_with("SEARCH")),
                    "{plan:?}"
                );
            }
        }
    }

    /// Others may be in a hundred thousand spaces that this account is not in.
    #[test]
    fn an_accounts_spaces_are_found_without_reading_everybodys() {
        let plan = plan(SPACES_SQL);
        let scans: Vec<&String> = plan
            .iter()
            .filter(|step| step.starts_with("SCAN"))
            .collect();
        assert!(scans.iter().all(|step| *step == "SCAN n"), "{plan:?}");
    }
}
