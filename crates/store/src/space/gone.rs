//! What becomes of an account's repos in spaces, and of its own spaces, when the account is
//! deleted. What others wrote in its spaces is theirs and stays.

use super::{rows, schema};
use crate::Error;
use rusqlite::{OptionalExtension, Transaction};

/// The first step: the account has no repo in any space from then on and is the authority of
/// none. What was in its repos is left to be cleared, whatever was being taken in included.
///
/// Whoever listens to its spaces is told nothing: they may well go on at another server.
pub(crate) fn leave_all(tx: &Transaction<'_>, account: i64) -> Result<(), Error> {
    if !schema::present(tx)? {
        return Ok(());
    }
    if super::same::present(tx)? {
        tx.execute("DELETE FROM same_at WHERE account = ?1", [account])?;
    }
    let repos: Vec<(i64, i64)> = tx
        .prepare("DELETE FROM space_repo WHERE account = ?1 RETURNING space, rows")?
        .query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    tx.execute(
        "UPDATE space_spare SET since = NULL WHERE account = ?1",
        [account],
    )?;
    tx.execute(
        "UPDATE space SET host = NULL, policy = NULL, deleted = NULL, was_personal = 0
         WHERE host = ?1",
        [account],
    )?;
    for (space, rows) in repos {
        rows::leave(tx, account, rows)?;
        goes(tx, space)?;
    }
    Ok(())
}

/// Clears up to `most` of the rows of its repos. Says whether there may be more.
pub(crate) fn rows_go(tx: &Transaction<'_>, account: i64, most: i64) -> Result<bool, Error> {
    if !schema::present(tx)? {
        return Ok(false);
    }
    let rows: Option<i64> = tx
        .prepare_cached("SELECT rows FROM space_spare WHERE account = ?1 LIMIT 1")?
        .query_row([account], |row| row.get(0))
        .optional()?;
    if let Some(rows) = rows {
        rows::clear(tx, rows, account, most)?;
    }
    Ok(rows.is_some())
}

/// Takes the rows of its own spaces away, once nothing of theirs is left. Says whether there
/// were any.
pub(crate) fn own_spaces_go(tx: &Transaction<'_>, did: &str) -> Result<bool, Error> {
    if !schema::present(tx)? {
        return Ok(false);
    }
    let spaces: Vec<i64> = tx
        .prepare_cached(
            "SELECT id FROM space WHERE host IS NULL
               AND uri > 'at:space/' || ?1 || '/' AND uri < 'at:space/' || ?1 || '0'",
        )?
        .query_map([did], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut any = false;
    for space in spaces {
        any |= goes(tx, space)?;
    }
    Ok(any)
}

/// Takes the row of a space away that nobody here has anything to do with: another space may
/// then get its number. Its revisions begin anew if it ever comes back, after the ones there
/// were, since they go by the clock.
fn goes(tx: &Transaction<'_>, space: i64) -> Result<bool, Error> {
    let tables: Vec<String> = tx
        .prepare_cached(
            "SELECT t.name FROM sqlite_schema t JOIN pragma_table_info(t.name) c
             WHERE t.type = 'table' AND c.name = 'space' AND c.type = 'INTEGER'",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for table in tables {
        let sql = format!("SELECT 1 FROM {table} WHERE space = ?1");
        if tx.prepare_cached(&sql)?.exists([space])? {
            return Ok(false);
        }
    }
    let gone = tx
        .prepare_cached("DELETE FROM space WHERE id = ?1 AND host IS NULL")?
        .execute([space])?;
    Ok(gone > 0)
}
