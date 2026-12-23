//! What is waited for until it is on the disk, and what is not. Only the
//! connection itself can say.

use super::*;
use crate::space::{Owed, SpaceWrite};
use solarpds_repo::{Curve, SigningKey, plc};
use solarpds_syntax::RepoPath;

/// How long the store waits for what it commits: 1 is `NORMAL`, not until it is
/// on the disk, and 2 is `FULL`, which is.
fn waits(store: &Store) -> i64 {
    let level = store
        .conn
        .query_row("PRAGMA synchronous", [], |row| row.get(0));
    level.unwrap()
}

/// How long it waited for each change of a row with a repo since this was last
/// asked.
fn waited(store: &Store) -> Vec<i64> {
    let mut found = store
        .conn
        .prepare("DELETE FROM temp.waited RETURNING level")
        .unwrap();
    let levels = found.query_map([], |row| row.get(0)).unwrap();
    levels.map(Result::unwrap).collect()
}

#[test]
fn only_what_came_of_telling_somebody_is_not_waited_for() {
    let dir = std::env::temp_dir().join(format!("told-waits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("s.db");
    let store = Store::open(&db).unwrap();
    let start = 1_790_000_000_000_000;
    let (did, kem) = ("did:web:ann.test", [7; 32]);
    let key = SigningKey::from_bytes(Curve::K256, &kem).unwrap();
    let state = plc::State::new(Vec::new(), &key.public(), "ann.test", "https://pds.test");
    let public = SigningKey::from_bytes(Curve::P256, &kem).unwrap().public();
    let mut doc = Vec::new();
    assert!(plc::document(did, &state.with_method("atproto_kem", &public)).encode(&mut doc));
    store
        .keep_published_account(did, &key, Some(&kem), None, &doc, start)
        .unwrap();
    let ann = store.account(did).unwrap().unwrap();
    let tx = store.conn.unchecked_transaction().unwrap();
    super::super::schema::ensure(&tx).unwrap();
    tx.commit().unwrap();
    store
        .conn
        .execute_batch(
            "CREATE TEMP TABLE waited (level INTEGER);
             CREATE TEMP TRIGGER waits AFTER UPDATE ON main.space_repo BEGIN
               INSERT INTO waited SELECT synchronous FROM pragma_synchronous; END",
        )
        .unwrap();
    let space = SpaceRef::new("at:space/did:web:far.test/com.example.group/room").unwrap();
    // {"$type": "com.example.note"}
    let record = b"\xa1\x65$type\x70com.example.note";
    let write = |n: u64| {
        let path = format!("com.example.note/{n}");
        let writes = [SpaceWrite::Put {
            path: RepoPath::new(&path).unwrap(),
            record,
        }];
        let done = store.space_write(&ann, space, &writes, start + n).unwrap();
        assert!(done.is_some());
        let owed = store.space_owed(2).unwrap();
        assert_eq!(owed.len(), 1, "{owed:?}");
        owed.into_iter().next().unwrap()
    };
    let outcome = |owed: &Owed, outcome| store.space_outcome(owed, outcome, start);
    assert_eq!(waits(&store), 2);
    let mut owed = write(1);
    waited(&store);
    for (n, came) in [Outcome::Again, Outcome::GivenUp, Outcome::Told]
        .iter()
        .enumerate()
    {
        outcome(&owed, *came).unwrap();
        assert_eq!((waited(&store), waits(&store)), (vec![1], 2), "{came:?}");
        // Whoever writes next waits.
        owed = write(2 + n as u64);
        assert_eq!((waited(&store), waits(&store)), (vec![2], 2), "{came:?}");
    }
    // Nor does it stay so after one that could not be written.
    let other = Connection::open(&db).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    store.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    assert!(outcome(&owed, Outcome::Told).is_err());
    assert_eq!(waits(&store), 2);
    other.execute_batch("ROLLBACK").unwrap();
    // Or was not to be, since it says nothing any more or nothing may be.
    outcome(&owed, Outcome::Told).unwrap();
    outcome(&owed, Outcome::Told).unwrap();
    assert_eq!((waited(&store), waits(&store)), (vec![1], 2));
    let asleep = crate::PowerState::Asleep;
    store.set_power(asleep, None, start).unwrap();
    outcome(&owed, Outcome::Told).unwrap();
    assert_eq!(waits(&store), 2);
    drop((store, other));
    std::fs::remove_dir_all(&dir).unwrap();
}
