//! What it takes to see that nothing is owed. The server asks this after every
//! commit to a public repo, with the store in hand.

use super::*;
use rusqlite::StatementStatus;

/// The steps SQLite takes to look for the repos whose heads are owed, in a
/// store with so many repos in spaces, `owed` of them with something owed.
fn steps(repos: i64, owed: i64) -> i32 {
    let dir = std::env::temp_dir().join(format!("owed-{}-{repos}-{owed}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(&dir.join("s.db")).unwrap();
    let key = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::K256, &[7; 32]).unwrap();
    store
        .create_account("did:web:ann.test", &key, 1_790_000_000_000_000)
        .unwrap();
    let tx = store.conn.unchecked_transaction().unwrap();
    schema::ensure(&tx).unwrap();
    for i in 1..=repos {
        let uri = format!("at:space/did:web:g{i}.test/com.example.group/room");
        tx.execute("INSERT INTO space (id, uri) VALUES (?1, ?2)", (i, uri))
            .unwrap();
        let told = (i > owed).then_some(1000);
        tx.execute(
            "INSERT INTO space_repo (space, account, rows, rev, data, ops, told)
             SELECT ?1, id, ?1, 1000, zeroblob(32), 1, ?2 FROM account",
            (i, told),
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let mut found = 0;
    store
        .space_each_owed(&mut |_| {
            found += 1;
            true
        })
        .unwrap();
    assert_eq!(found, owed);
    // The statement it used is kept, with its counts.
    let asked = store.conn.prepare_cached(OWED_REPOS).unwrap();
    let steps = asked.get_status(StatementStatus::VmStep);
    drop(asked);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
    steps
}

/// A server whose people are in a thousand spaces, all of them up to date,
/// should not read through all thousand each time one of them posts in public.
#[test]
fn that_nothing_is_owed_is_seen_without_reading_every_repo() {
    let (few, many) = (steps(10, 0), steps(1000, 0));
    assert!(
        many < 3 * few,
        "{few} steps with 10 repos, {many} with 1000"
    );
}
