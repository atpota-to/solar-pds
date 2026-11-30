//! Writing a repo out as a CAR file.

use crate::{Error, Store, cid_column};
use solarpds_repo::{write_block, write_header};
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

impl Store {
    /// Writes the whole repo of the account with this DID to `out` as a CAR
    /// file: the commit first, then every tree node, then every record.
    ///
    /// The repo is read as it stood at one moment, even if writes happen
    /// meanwhile. One block is in memory at a time.
    ///
    /// A record that sits at two paths is written twice. Readers of CAR files
    /// are required to cope with that.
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

        for (sql, count) in [
            (
                "SELECT cid, bytes FROM node WHERE account = ?1",
                &mut report.nodes,
            ),
            (
                "SELECT cid, bytes FROM record WHERE account = ?1",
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
