//! Writing a repo out as a CAR file.

use crate::{Account, Error, Store, cid_column, rev_value};
use solarpds_drisl::Cid;
use solarpds_repo::{write_block, write_header};
use solarpds_syntax::Tid;
use std::io::Write;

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
const NODES_SQL: &str = "SELECT cid, bytes FROM node
    WHERE account = ?1 AND cid > ?2 AND rev > ?3 ORDER BY cid";

/// Records past a given collection and record key, in the order of the
/// table's key.
const RECORDS_SQL: &str = "SELECT collection, rkey, cid, bytes FROM record
    WHERE account = ?1 AND (collection, rkey) > (?2, ?3) AND rev > ?4
    ORDER BY collection, rkey";

/// How far an export has got.
#[derive(Debug, Clone)]
enum Stage {
    /// Nothing written yet.
    Header,
    /// Tree nodes, having written those up to and including this CID.
    Nodes(Option<Cid>),
    /// Records, having written those up to and including this collection
    /// and record key.
    Records(Option<(String, String)>),
    /// All written.
    Done,
}

/// An export in progress: a repo being written out a piece at a time.
///
/// It holds a position and nothing else, so it costs nothing to keep while
/// a slow reader takes what has been written so far, and nothing to drop if
/// the reader goes away. Made by [`Store::export_start`] and advanced by
/// [`Store::export_next`].
#[derive(Debug, Clone)]
pub struct Export {
    account: i64,
    commit: Cid,
    /// Only blocks written after this revision are wanted.
    since: Option<i64>,
    stage: Stage,
    report: ExportReport,
}

impl Export {
    /// What has been written so far.
    pub fn report(&self) -> ExportReport {
        self.report
    }

    /// Whether the export is complete.
    pub fn is_done(&self) -> bool {
        matches!(self.stage, Stage::Done)
    }
}

impl Store {
    /// Begins an export of the account's whole repo as a CAR file: the
    /// commit first, then every tree node, then every record.
    ///
    /// With `since`, only the commit and the blocks written after that
    /// revision are included.
    ///
    /// A record that sits at two paths is written twice. Readers of CAR
    /// files are required to cope with that.
    pub fn export_start(&self, account: &Account, since: Option<Tid>) -> Export {
        Export {
            account: account.id,
            commit: account.commit,
            // A revision too large to be stored is later than every block.
            since: since.map(|rev| rev_value(rev).unwrap_or(i64::MAX)),
            stage: Stage::Header,
            report: ExportReport {
                nodes: 0,
                records: 0,
                bytes: 0,
            },
        }
    }

    /// Appends the next piece of an export to `out`: whole blocks, until at
    /// least `target` bytes have been added or there are no more. One block
    /// is always added if any is left, however small the target. Returns
    /// whether the export has more to give.
    ///
    /// Each call reads the store as it is at that moment. If the repo has
    /// been written to since the export began, the pieces would no longer
    /// fit together, so the call fails with [`Error::Changed`] and the export
    /// has to be started again. Callers that need the whole export from one
    /// moment regardless can use [`Store::export_repo`].
    pub fn export_next(
        &self,
        export: &mut Export,
        out: &mut Vec<u8>,
        target: usize,
    ) -> Result<bool, Error> {
        let start = out.len();
        let result = self.export_step(export, out, target);
        if result.is_err() {
            out.truncate(start);
        }
        export.report.bytes += (out.len() - start) as u64;
        result
    }

    fn export_step(
        &self,
        export: &mut Export,
        out: &mut Vec<u8>,
        target: usize,
    ) -> Result<bool, Error> {
        let start = out.len();
        // Zero would never be reached by adding nothing, and nothing would
        // ever be added.
        let full = |out: &Vec<u8>| out.len() - start >= target.max(1);
        let too_large = || Error::Corrupt("a stored block is too large to export");
        if !matches!(export.stage, Stage::Done) {
            let commit: Option<Vec<u8>> = self
                .conn
                .prepare_cached("SELECT commit_cid FROM account WHERE id = ?1")?
                .query_row([export.account], |row| row.get(0))
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            if commit.as_deref() != Some(export.commit.as_bytes()) {
                return Err(Error::Changed);
            }
        }
        // Blocks carry the revision they were written in. With no `since`,
        // every one is later than this.
        let since = export.since.unwrap_or(-1);

        if matches!(export.stage, Stage::Header) {
            let bytes: Vec<u8> = self
                .conn
                .prepare_cached("SELECT commit_bytes FROM account WHERE id = ?1")?
                .query_row([export.account], |row| row.get(0))?;
            write_header(out, &export.commit);
            if !write_block(out, &export.commit, &bytes) {
                return Err(too_large());
            }
            export.stage = Stage::Nodes(None);
        }

        if let Stage::Nodes(last) = &mut export.stage {
            // The rows come in the order of the table's key, so each call
            // picks up exactly where the one before stopped.
            let mut stmt = self.conn.prepare_cached(NODES_SQL)?;
            // An empty value sorts before every CID.
            let after: &[u8] = last.as_ref().map_or(&[], |cid| cid.as_bytes());
            let mut rows = stmt.query((export.account, after, since))?;
            let mut more = false;
            loop {
                if full(out) {
                    more = true;
                    break;
                }
                let Some(row) = rows.next()? else {
                    break;
                };
                let cid = cid_column(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?)?;
                let bytes = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
                if !write_block(out, &cid, bytes) {
                    return Err(too_large());
                }
                *last = Some(cid);
                export.report.nodes += 1;
            }
            if more {
                return Ok(true);
            }
            export.stage = Stage::Records(None);
        }

        if let Stage::Records(last) = &mut export.stage {
            let mut stmt = self.conn.prepare_cached(RECORDS_SQL)?;
            // No collection is named by the empty string, so it stands for
            // the place before the first.
            let (collection, rkey) = last
                .as_ref()
                .map(|(c, r)| (c.as_str(), r.as_str()))
                .unwrap_or_default();
            let mut rows = stmt.query((export.account, collection, rkey, since))?;
            let mut reached: Option<(String, String)> = None;
            let mut more = false;
            loop {
                if full(out) {
                    more = true;
                    break;
                }
                let Some(row) = rows.next()? else {
                    break;
                };
                let cid = cid_column(row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?)?;
                let bytes = row.get_ref(3)?.as_blob().map_err(rusqlite::Error::from)?;
                if !write_block(out, &cid, bytes) {
                    return Err(too_large());
                }
                let collection = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
                let rkey = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
                // Keep the two strings and overwrite them, so that noting
                // the place costs no allocation per record.
                match &mut reached {
                    Some((c, r)) => {
                        c.clear();
                        c.push_str(collection);
                        r.clear();
                        r.push_str(rkey);
                    }
                    None => reached = Some((collection.to_owned(), rkey.to_owned())),
                }
                export.report.records += 1;
            }
            drop(rows);
            if reached.is_some() {
                *last = reached;
            }
            if more {
                return Ok(true);
            }
            export.stage = Stage::Done;
        }
        Ok(false)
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
    /// [`Store::export_next`]. It does not go through that, because it can
    /// do better: with a writer that takes everything at once there is no
    /// need to find the place again for each piece, or to hold a piece.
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
