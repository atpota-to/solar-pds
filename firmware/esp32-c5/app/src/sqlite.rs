//! Tells SQLite what kind of system it is on.

use rusqlite::ffi;

/// Has SQLite keep its locks and the index of its log within this program, with what it
/// calls `unix-excl`: the chip has neither locks on files nor memory that programs share.
/// Several connections in this program can have the store open, and no other program can.
pub fn one_program() -> Result<(), String> {
    // SAFETY: the name ends in a zero, and what SQLite finds by it is its own and stays.
    // It is called before any database is opened.
    let done = unsafe {
        let found = ffi::sqlite3_vfs_find(c"unix-excl".as_ptr());
        if found.is_null() {
            return Err("SQLite was built without `unix-excl`".into());
        }
        ffi::sqlite3_vfs_register(found, 1)
    };
    if done == ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(format!("SQLite's error {done}"))
    }
}
