//! What is owed by a look at every row, and what only this program can do.

use rusqlite::Connection;

/// What a store that was made by an older program cannot do.
pub mod only {
    use solarpds_store::{Account, Store};
    use solarpds_syntax::SpaceRef;

    pub fn write_told(store: &Store) -> String {
        format!("{:?}", store.space_write_told())
    }

    pub fn left(store: &Store, who: &Account, keep: &[String]) -> String {
        format!(
            "{:?}",
            store.spaces_left_but(who, &keep.iter().cloned().collect())
        )
    }

    pub fn gone(store: &Store, who: &Account, space: SpaceRef<'_>, now: u64) -> String {
        format!("{:?}", store.space_repo_gone(who, space, "", now))
    }
}

/// The numbers that are owed something, by a look at every row.
pub fn every_row(conn: &Connection) -> (Vec<(i64, bool)>, Vec<i64>) {
    let repos = conn
        .prepare(
            "SELECT r.id, EXISTS (SELECT 1 FROM account h WHERE h.status IS NULL
                                  AND substr(s.uri, 10, length(h.did) + 1) = h.did || '/')
             FROM space_repo r NOT INDEXED JOIN space s ON s.id = r.space
             JOIN account a ON a.id = r.account
             WHERE a.status IS NULL AND ifnull(r.told, -1) < r.rev
               AND NOT (r.tries >= 8 AND ifnull(r.owed_since, 1) = 0) ORDER BY r.id",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let listeners = conn
        .prepare(
            "SELECT l.id FROM space_listener l NOT INDEXED JOIN space s ON s.id = l.space
             JOIN account h ON h.id = s.host
             WHERE h.status IS NULL AND l.owed + 0 IN (1, 2) ORDER BY l.id",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    (repos, listeners)
}
