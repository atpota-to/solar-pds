//! Tests of how a whole repo is written out: that a disk with no more room
//! is a refusal like any other, and nothing worse, that a place is taken
//! before anything is written, and that the store is free meanwhile.

use super::*;
use crate::oauth::{hold, unix_micros};
use crate::oauth_support::TempDir;
use crate::respond::{App, Auth, Config, Credentials, Grant};
use crate::space::notifier::Notifier;
use crate::space_support::{Person, add};
use solarpds_oauth::scope::Permissions;
use solarpds_oauth::tokens::SessionId;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;
use std::fs::{OpenOptions, read_dir};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Writes this many notes of 700 KB each to someone's repo in a space.
fn fill(store: &Store, account: &Account, space: SpaceRef<'_>, notes: u64) {
    let mut record = Vec::new();
    let text = "x".repeat(700_000);
    let value = format!(r#"{{"$type":"com.example.note","text":"{text}"}}"#);
    let value = solarpds_drisl::from_json(value.as_bytes()).unwrap();
    assert!(value.encode(&mut record));
    for n in 0..notes {
        let path = format!("com.example.note/n{n}");
        let write = SpaceWrite::Put {
            path: RepoPath::new(&path).unwrap(),
            record: &record,
        };
        store
            .space_write(account, space, &[write], unix_micros())
            .unwrap();
    }
}

#[test]
fn a_disk_with_no_room_left_is_a_refusal_and_leaves_nothing_behind() {
    let dir = TempDir::new("whole-full");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let ann = Person::new("ann", "home.test");
    add(&store, &ann);
    let account = store.account(&ann.did).unwrap().unwrap();
    let space = Person::new("kay", "far.test").space("main");
    let space = SpaceRef::new(&space).unwrap();
    fill(&store, &account, space, 3);
    let names = || {
        let mut names: Vec<_> = read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let before = names();
    let whose = (&account, Did::new(&ann.did).unwrap());
    let own = store.another().unwrap();

    // A file on a disk that is always full.
    let mut full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let refused = write_out(&own, whose, space, &mut full).unwrap_err();
    assert_eq!((refused.status, refused.error), (503, "NotEnoughResources"));
    assert!(!refused.message.contains("com.example"), "{refused:?}");

    // One that has room for the first records and not for the rest.
    let mut room = Room(1_000_000);
    let refused = write_out(&own, whose, space, &mut room).unwrap_err();
    assert_eq!((refused.status, refused.error), (503, "NotEnoughResources"));

    // The same connection is good for the next one, and so is the store.
    let mut file = own.scratch().unwrap();
    let (length, covered) = write_out(&own, whose, space, &mut file).unwrap();
    assert_eq!(file.metadata().unwrap().len(), length);
    assert!(length > 2_100_000, "{length}");
    let head = store.space_head(&account, space).unwrap().unwrap();
    assert_eq!(covered, commit_of(space, whose.1, &head).header());
    assert_eq!(names(), before);
}

/// Something to write to that has room for so many bytes.
struct Room(usize);

impl Write for Room {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0 == 0 {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        let taken = bytes.len().min(self.0);
        self.0 -= taken;
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_large_one_is_made_once_it_has_a_place_and_with_the_store_free() {
    let dir = TempDir::new("whole-place");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let ann = Person::new("ann", "home.test");
    add(&store, &ann);
    let account = store.account(&ann.did).unwrap().unwrap();
    let name = Person::new("kay", "far.test").space("main");
    fill(&store, &account, SpaceRef::new(&name).unwrap(), 20);
    let config = Config {
        hostname: "home.test".into(),
    };
    let app = Arc::new(Mutex::new(App::new(store, config).unwrap()));
    let memory = hold(&app).oauth().clone();
    let notifier = Notifier::new(app.clone(), memory.clone());

    let (called, method) = crate::space::method("com.atproto.space.getRepo").unwrap();
    let call = Call {
        name: called,
        method,
        query: Some(format!("space={name}&repo={}", ann.did)),
        credentials: Credentials::None,
        headers: crate::space::SpaceHeaders::default(),
        content_type: None,
        content_encoding: None,
        has_body: false,
        from: None,
        refused: None,
    };
    let caller = Caller::Account(Auth {
        account,
        grant: Grant::Oauth {
            session: SessionId::from_bytes([0; 16]),
            scopes: Permissions::new("atproto space:*?authority=*".into()),
        },
    });
    let office = || Office::new(&app, &memory, &notifier);

    // No place, and nothing is made that would have to be thrown away.
    let refused = get_repo(office(), &call, &caller, Given::Nothing).unwrap_err();
    assert_eq!((refused.status, refused.error), (503, "ServiceUnavailable"));

    // With one, the store is somebody else's soon after the place is taken,
    // and not only when all of the archive is written. How long either takes
    // is up to the machine, so it has a few tries.
    let soon = (0..5).any(|_| {
        let taken = Mutex::new(None);
        let long = |_: &App| {
            *hold(&taken) = Some(Instant::now());
            true
        };
        std::thread::scope(|scope| {
            let made = scope.spawn(|| {
                let office = office().with_places(&long);
                let response = get_repo(office, &call, &caller, Given::Nothing).unwrap();
                assert!(matches!(response.body, Body::File(_, length) if length > 14_000_000));
                Instant::now()
            });
            let taken = loop {
                let taken = *hold(&taken);
                if let Some(taken) = taken {
                    break taken;
                }
                std::hint::spin_loop();
            };
            let store = hold(&app);
            let waited = taken.elapsed();
            drop(store);
            waited * 2 < made.join().unwrap() - taken
        })
    });
    assert!(soon, "the store was held while the archive was written");
}
