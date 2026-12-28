//! Writing a repo out as a CAR file.

use crate::aside::{Blocks, Going, Shared, Stage, lock};
use crate::{Account, Error, Store, cid_column, rev_value};
use solarpds_drisl::Cid;
use solarpds_repo::{write_block, write_header};
use solarpds_syntax::Tid;
use std::io::Write;
use std::sync::{Arc, Mutex};

/// What an export wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportReport {
    /// Tree nodes written.
    pub nodes: u64,
    /// Records written.
    pub records: u64,
    /// Bytes written in all.
    pub bytes: u64,
}

/// Tree nodes past a given CID, in the order of the table's key.
const NODES_SQL: &str = "SELECT rev, cid, bytes FROM node
    WHERE account = ?1 AND cid > ?2 ORDER BY cid";

/// Records past a given collection and record key, in the order of the
/// table's key.
const RECORDS_SQL: &str = "SELECT rev, collection, rkey, cid, bytes FROM record
    WHERE account = ?1 AND (collection, rkey) > (?2, ?3)
    ORDER BY collection, rkey";

/// Tree nodes past a given revision and CID, in the order of the index on
/// revision. Only what is written after a revision is read, so a diff costs
/// what it holds and not what the repo holds.
const NODES_SINCE_SQL: &str = "SELECT rev, cid, bytes FROM node
    WHERE account = ?1 AND (rev, cid) > (?2, ?3) ORDER BY rev, cid";

/// Records past a given revision, collection and record key, in the order of
/// the index on revision.
const RECORDS_SINCE_SQL: &str = "SELECT rev, collection, rkey, cid, bytes FROM record
    WHERE account = ?1 AND (rev, collection, rkey) > (?2, ?3, ?4)
    ORDER BY rev, collection, rkey";

/// Sorts after every CID at a revision: a stored CID always begins with its
/// version, which is 1.
const AFTER_EVERY_CID: &[u8] = &[0xff];

/// Sorts after every collection at a revision: collections are NSIDs, which
/// are ASCII letters, digits, dots and hyphens.
const AFTER_EVERY_COLLECTION: &str = "\u{7f}";

/// An export in progress: a repo being written out a piece at a time.
///
/// It is of the repo as it stood when the export began, also if [`Store::write`] changes it
/// meanwhile. What a write puts there is of a later revision than the export's, and is passed
/// over. What it takes out before the export has got to it is set aside for the export, in
/// memory: for ordinary posts a few kilobytes at the most, however many are made. An export
/// for which more than 128 KiB would have to wait so has to end, and so has one whose repo
/// changes in any other way: see [`Store::export_next`].
///
/// Beside that it holds the commit and a position, so it costs next to nothing to keep while
/// a slow reader takes what has been written so far, and nothing to drop if the reader goes
/// away. Made by [`Store::export_start`] and advanced by [`Store::export_next`]. It cannot be
/// copied, since what is set aside for it is sent once.
#[derive(Debug)]
pub struct Export {
    commit: Cid,
    /// The commit's bytes: none if it was not the account's any more, or could not be read.
    commit_bytes: Option<Vec<u8>>,
    /// Nothing was written after `since`: the commit is the whole answer.
    commit_only: bool,
    /// Where it is, which writes look at, and what they have set aside for it.
    going: Shared,
    report: ExportReport,
}

impl Export {
    /// What has been written so far. Blocks that were set aside are counted once all of them
    /// have been written.
    pub fn report(&self) -> ExportReport {
        self.report
    }

    /// Whether the export is the commit and nothing else, because nothing
    /// was written after the revision asked about. Such an export is a few
    /// hundred bytes.
    pub fn commit_only(&self) -> bool {
        self.commit_only
    }

    /// Whether the export is complete.
    pub fn is_done(&self) -> bool {
        matches!(lock(&self.going).stage, Stage::Done)
    }
}

impl Store {
    /// Begins an export of the account's whole repo as a CAR file: the
    /// commit first, then every tree node, then every record.
    ///
    /// With `since`, only the commit and the blocks written after that
    /// revision are included. Those come in the order they were written,
    /// not in the order of a whole export.
    ///
    /// What a write takes out meanwhile comes next, wherever the export has
    /// got to, so a record can come before a node then. It is set aside from
    /// this call on, so an export that is not to be sent should be dropped.
    ///
    /// A record that sits at two paths is written twice. Readers of CAR
    /// files are required to cope with that.
    pub fn export_start(&self, account: &Account, since: Option<Tid>) -> Export {
        // A revision too large to be stored is later than every block.
        let since = since.map(|rev| rev_value(rev).unwrap_or(i64::MAX));
        // No block is newer than the commit that holds it, so a revision at
        // or past the commit's leaves nothing to look for.
        let commit_only = match (since, rev_value(account.rev)) {
            (Some(since), Some(rev)) => since >= rev,
            _ => false,
        };
        // Asked for together with whether it is still the account's. If it is not, that
        // is said by the first piece, as it is of a change at any other time.
        let commit_bytes = self
            .conn
            .prepare_cached("SELECT commit_bytes FROM account WHERE id = ?1 AND commit_cid = ?2")
            .and_then(|mut stmt| {
                stmt.query_row((account.id, account.commit.as_bytes().as_slice()), |row| {
                    row.get(0)
                })
            })
            .ok();
        let going = Arc::new(Mutex::new(Going {
            account: account.id,
            since,
            upto: rev_value(account.rev).unwrap_or(i64::MAX),
            follows: Some(account.commit),
            heard: None,
            stage: Stage::Header,
            aside: Blocks::default(),
        }));
        // An export of the commit alone has all that it needs already.
        if !commit_only {
            self.note_export(&going);
        }
        Export {
            commit: account.commit,
            commit_bytes,
            commit_only,
            going,
            report: ExportReport {
                nodes: 0,
                records: 0,
                bytes: 0,
            },
        }
    }

    /// Appends the next piece of an export to `out`, until at least `target`
    /// bytes have been added or there are no more. Returns whether the
    /// export has more to give.
    ///
    /// What has been set aside for the export goes first, and of that no
    /// more than `target` bytes at a time, so that such a piece may end
    /// within a block. What comes from the store are whole blocks: one is
    /// always added if any is left, however small the target.
    ///
    /// Each piece is read from one moment. If the repo has changed since the
    /// export began, other than by [`Store::write`] on this same store, or
    /// if there was no room for what a write took out, the pieces would no
    /// longer fit together. So the call fails with [`Error::Changed`] and
    /// the export has to be started again. Callers that need the whole
    /// export from one moment regardless can use [`Store::export_repo`].
    ///
    /// A call that fails leaves `out` and the export as they were.
    pub fn export_next(
        &self,
        export: &mut Export,
        out: &mut Vec<u8>,
        target: usize,
    ) -> Result<bool, Error> {
        let start = out.len();
        let shared = Arc::clone(&export.going);
        let mut going = lock(&shared);
        let before = (going.stage.clone(), export.report);
        // One read transaction, so the check that nothing has changed and
        // the reads that follow it all see the same snapshot.
        let result = self
            .conn
            .unchecked_transaction()
            .map_err(Error::from)
            .and_then(|tx| {
                let step = self.export_step(export, &mut going, out, target)?;
                tx.commit()?;
                Ok(step)
            });
        match result {
            Ok((more, sent)) => {
                // Only now that the piece cannot fail any more.
                going.aside.bytes.drain(..sent);
                if going.aside.bytes.is_empty() {
                    let sent = std::mem::take(&mut going.aside);
                    export.report.nodes += sent.nodes;
                    export.report.records += sent.records;
                }
                export.report.bytes += (out.len() - start) as u64;
                Ok(more)
            }
            Err(e) => {
                out.truncate(start);
                (going.stage, export.report) = before;
                Err(e)
            }
        }
    }

    /// Returns whether there is more, and how much was sent of what is set
    /// aside.
    fn export_step(
        &self,
        export: &mut Export,
        going: &mut Going,
        out: &mut Vec<u8>,
        target: usize,
    ) -> Result<(bool, usize), Error> {
        let start = out.len();
        // Zero would never be reached by adding nothing, and nothing would
        // ever be added.
        let target = target.max(1);
        let full = |out: &Vec<u8>| out.len() - start >= target;
        let too_large = || Error::Corrupt("a stored block is too large to export");
        // An export of the commit alone has it already.
        let reads_on = !export.commit_only && !matches!(going.stage, Stage::Done);
        if reads_on && !self.is_followed(going)? {
            return Err(Error::Changed);
        }

        if matches!(going.stage, Stage::Header) {
            let bytes = export.commit_bytes.as_ref().ok_or(Error::Changed)?;
            write_header(out, &export.commit);
            if !write_block(out, &export.commit, bytes) {
                return Err(too_large());
            }
            going.stage = if export.commit_only {
                Stage::Done
            } else {
                Stage::Nodes(None)
            };
        }

        // What is not in the store any more goes first, to make room for more.
        let aside = &going.aside.bytes;
        let sent = aside.len().min(target.saturating_sub(out.len() - start));
        out.extend_from_slice(aside.get(..sent).unwrap_or_default());
        if sent < aside.len() {
            return Ok((true, sent));
        }

        // While nobody has written there is nothing newer to pass over, and revisions are not
        // looked at.
        let upto = going.heard.map_or(i64::MAX, |_| going.upto);
        let is_whole = going.since.is_none();
        if let Stage::Nodes(last) = &mut going.stage {
            // The rows come in the order of a key, so each call picks up
            // exactly where the one before stopped.
            let mut stmt;
            let mut rows = match going.since {
                None => {
                    stmt = self.conn.prepare_cached(NODES_SQL)?;
                    // An empty value sorts before every CID.
                    let after: &[u8] = last.as_ref().map_or(&[], |(_, cid)| cid.as_bytes());
                    stmt.query((going.account, after))?
                }
                Some(since) => {
                    stmt = self.conn.prepare_cached(NODES_SINCE_SQL)?;
                    let (rev, after) = last
                        .as_ref()
                        .map_or((since, AFTER_EVERY_CID), |(rev, cid)| {
                            (*rev, cid.as_bytes())
                        });
                    stmt.query((going.account, rev, after))?
                }
            };
            let mut more = false;
            loop {
                if full(out) {
                    more = true;
                    break;
                }
                let Some(row) = rows.next()? else {
                    break;
                };
                let rev: i64 = row.get(0)?;
                if rev > upto {
                    // One since a revision reads in the order that all was
                    // written in, so nothing of its own comes after this.
                    if !is_whole {
                        break;
                    }
                    continue;
                }
                let rev = if is_whole { 0 } else { rev };
                let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
                let bytes = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
                if !write_block(out, &cid, bytes) {
                    return Err(too_large());
                }
                *last = Some((rev, cid));
                export.report.nodes += 1;
            }
            if more {
                return Ok((true, sent));
            }
            going.stage = Stage::Records(None);
        }

        if let Stage::Records(last) = &mut going.stage {
            let mut stmt;
            let mut rows = match going.since {
                None => {
                    stmt = self.conn.prepare_cached(RECORDS_SQL)?;
                    // No collection is named by the empty string, so it
                    // stands for the place before the first.
                    let (collection, rkey) = last
                        .as_ref()
                        .map(|(_, c, r)| (c.as_str(), r.as_str()))
                        .unwrap_or_default();
                    stmt.query((going.account, collection, rkey))?
                }
                Some(since) => {
                    stmt = self.conn.prepare_cached(RECORDS_SINCE_SQL)?;
                    let (rev, collection, rkey) = last
                        .as_ref()
                        .map_or((since, AFTER_EVERY_COLLECTION, ""), |(rev, c, r)| {
                            (*rev, c.as_str(), r.as_str())
                        });
                    stmt.query((going.account, rev, collection, rkey))?
                }
            };
            let mut reached: Option<(i64, String, String)> = None;
            let mut more = false;
            loop {
                if full(out) {
                    more = true;
                    break;
                }
                let Some(row) = rows.next()? else {
                    break;
                };
                let rev: i64 = row.get(0)?;
                if rev > upto {
                    if !is_whole {
                        break;
                    }
                    continue;
                }
                let rev = if is_whole { 0 } else { rev };
                let cid = cid_column(row.get_ref(3)?.as_blob().map_err(rusqlite::Error::from)?)?;
                let bytes = row.get_ref(4)?.as_blob().map_err(rusqlite::Error::from)?;
                if !write_block(out, &cid, bytes) {
                    return Err(too_large());
                }
                let collection = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
                let rkey = row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?;
                // Keep the two strings and overwrite them, so that noting
                // the place costs no allocation per record.
                match &mut reached {
                    Some((r, c, k)) => {
                        *r = rev;
                        c.clear();
                        c.push_str(collection);
                        k.clear();
                        k.push_str(rkey);
                    }
                    None => reached = Some((rev, collection.to_owned(), rkey.to_owned())),
                }
                export.report.records += 1;
            }
            drop(rows);
            if reached.is_some() {
                *last = reached;
            }
            if more {
                return Ok((true, sent));
            }
            going.stage = Stage::Done;
        }
        Ok((false, sent))
    }

    /// Writes the whole repo of the account with this DID to `out` as a CAR
    /// file: the commit first, then every tree node, then every record.
    ///
    /// The repo is read as it stood at one moment, even if writes happen
    /// meanwhile. One block is in memory at a time.
    ///
    /// A record that sits at two paths is written twice. Readers of CAR files
    /// are required to cope with that.
    ///
    /// This writes the same bytes as taking the export in pieces with
    /// [`Store::export_next`], if the account is not written to meanwhile. It
    /// does not go through that, because it can do better: with a writer that
    /// takes everything at once there is no need to find the place again for
    /// each piece, or to hold a piece.
    pub fn export_repo(&self, did: &str, out: &mut dyn Write) -> Result<ExportReport, Error> {
        // One read transaction, so every query sees the same snapshot.
        let tx = self.conn.unchecked_transaction()?;
        let account = self.account(did)?.ok_or(Error::NoSuchAccount)?;
        let mut report = ExportReport {
            nodes: 0,
            records: 0,
            bytes: 0,
        };
        let mut buf = Vec::new();
        write_header(&mut buf, &account.commit);
        write_block(&mut buf, &account.commit, &self.commit_bytes(&account)?);
        out.write_all(&buf)?;
        report.bytes += buf.len() as u64;

        // The same order as the pieces come in: each table by its key.
        for (sql, count) in [
            (
                "SELECT cid, bytes FROM node WHERE account = ?1 ORDER BY cid",
                &mut report.nodes,
            ),
            (
                "SELECT cid, bytes FROM record WHERE account = ?1 ORDER BY collection, rkey",
                &mut report.records,
            ),
        ] {
            let mut stmt = tx.prepare_cached(sql)?;
            let mut rows = stmt.query([account.id])?;
            while let Some(row) = rows.next()? {
                let cid = cid_column(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?)?;
                let bytes = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
                buf.clear();
                if !write_block(&mut buf, &cid, bytes) {
                    return Err(Error::Corrupt("a stored block is too large to export"));
                }
                out.write_all(&buf)?;
                report.bytes += buf.len() as u64;
                *count += 1;
            }
        }
        out.flush()?;
        tx.commit()?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    /// Each piece of an export must start where the last one stopped by
    /// going straight there through the table's key. A plan that scans to
    /// find its place would make a large export cost the square of its size,
    /// and one that sorts would hold the whole repo at once.
    #[test]
    fn each_piece_starts_where_the_last_stopped() {
        let conn = Connection::open_in_memory().unwrap();
        crate::schema::prepare(&conn, true).unwrap();
        for (sql, expected) in [
            (
                NODES_SQL,
                "SEARCH node USING PRIMARY KEY (account=? AND cid>?)",
            ),
            (
                RECORDS_SQL,
                "SEARCH record USING PRIMARY KEY (account=? AND (collection,rkey)>(?,?))",
            ),
            (
                NODES_SINCE_SQL,
                "SEARCH node USING INDEX node_by_rev (account=? AND (rev,cid)>(?,?))",
            ),
            (
                RECORDS_SINCE_SQL,
                "SEARCH record USING INDEX record_by_rev (account=? AND (rev,collection,rkey)>(?,?,?))",
            ),
        ] {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            // The plan does not depend on the values, only on their being
            // there.
            let values = vec![rusqlite::types::Value::Null; stmt.parameter_count()];
            let plan: Vec<String> = stmt
                .query_map(rusqlite::params_from_iter(values), |row| row.get(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(plan, [expected], "{sql}");
        }
    }
}
