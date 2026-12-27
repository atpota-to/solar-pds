//! Takes a store back to how an older version of the schema left it, for
//! testing upgrades. One step for each version, newest first; a new version
//! of the schema adds its own step here.

/// What each version added, undone: the first entry takes version 16 to 15.
const STEPS: [(i64, &str); 15] = [
    (16, ""),
    (
        15,
        "DROP TABLE box_owner; DROP TABLE power_sum;
         ALTER TABLE power DROP COLUMN read; ALTER TABLE power DROP COLUMN read_boot;
         ALTER TABLE power DROP COLUMN sun; ALTER TABLE power DROP COLUMN draw;
         ALTER TABLE power DROP COLUMN capacity; ALTER TABLE power DROP COLUMN zone;",
    ),
    (
        14,
        "DROP TRIGGER event_bytes_come; DROP TRIGGER event_bytes_go;
         DROP TRIGGER event_bytes_change;
         DELETE FROM sqlite_sequence WHERE name = 'event_bytes';",
    ),
    (
        13,
        "DROP TRIGGER event_comes; DROP TRIGGER event_goes;
         DELETE FROM sqlite_sequence WHERE name IN ('event_trimmed', 'event_kept');",
    ),
    (
        12,
        "DROP TRIGGER blob_is_held; DROP TABLE module; DROP TABLE blob_hold;
         DROP TABLE account_key;",
    ),
    (
        11,
        "DROP TABLE account_password; DROP TABLE oauth_session; DROP TABLE oauth_challenge;",
    ),
    (10, "DROP TABLE power;"),
    (
        9,
        "DROP INDEX refresh_token_by_session; ALTER TABLE refresh_token DROP COLUMN session;",
    ),
    (8, "ALTER TABLE account DROP COLUMN status;"),
    (7, "ALTER TABLE app_password DROP COLUMN token_key;"),
    (
        6,
        "DROP TABLE secret; DROP TABLE app_password; DROP TABLE refresh_token;
         DROP TABLE preference;",
    ),
    (5, "ALTER TABLE blob DROP COLUMN added;"),
    (
        4,
        "DROP TABLE event; ALTER TABLE account DROP COLUMN signing_key;",
    ),
    (
        3,
        "DROP TABLE record_blob; DROP TABLE blob; DROP INDEX account_by_handle;
         ALTER TABLE account DROP COLUMN handle; ALTER TABLE account DROP COLUMN did_doc;",
    ),
    (2, "DROP INDEX node_by_rev; DROP INDEX record_by_rev;"),
];

/// Takes the store at the newest version back to `version`.
pub fn back_to(conn: &rusqlite::Connection, version: i64) {
    for (from, undo) in STEPS {
        if from > version {
            conn.execute_batch(undo)
                .unwrap_or_else(|e| panic!("undoing version {from}: {e}"));
        }
    }
    conn.pragma_update(None, "user_version", version)
        .unwrap_or_else(|e| panic!("{e}"));
}
