//! Tests of how a whole repo is written out: that a disk with no more room
//! is a refusal like any other, and nothing worse, that a place is taken
//! before anything is written, that the store is free meanwhile, and how much
//! is written for whom.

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
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicUsize, Ordering};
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
        head_only: false,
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

/// A file of this many bytes, none of which are on the disk.
fn of_bytes(store: &Store, bytes: u64) -> File {
    let file = store.scratch().unwrap();
    file.set_len(bytes).unwrap();
    file
}

/// Asks for the archive called `of` from `network`, at a time in seconds. If
/// it has to be made it is one of this many bytes.
fn get(
    (archives, store): (&Archives, &Store),
    of: &str,
    network: Option<u64>,
    secs: u64,
    bytes: u64,
) -> Result<Made, (u16, Option<u64>)> {
    let made = archives.get(of.into(), network, secs * 1000, || {
        Ok((of_bytes(store, bytes), Ok((bytes, of.into()))))
    });
    made.map_err(|refused| {
        let wait = crate::respond::failed(&refused);
        let wait = wait.headers.iter().find(|(name, _)| *name == "retry-after");
        (refused.status, wait.map(|(_, secs)| secs.parse().unwrap()))
    })
}

/// A credential says nothing of who has it, so what is written for whoever
/// brings one is counted by network, and what an account's own app reads is
/// not counted.
#[test]
fn a_network_has_only_so_much_written_in_an_hour_and_others_lose_nothing_by_it() {
    let dir = TempDir::new("whole-hour");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let archives = Archives::new();
    let all = (&archives, &store);
    let of = |last| Some(network(Some(Ipv4Addr::new(203, 0, last, 0).into())));
    let (here, there, unknown) = (of(1), of(2), Some(network(None)));
    let large = 400 * 1024 * 1024;
    // The first three come to more than there may be, and the third is still
    // made: what counts is what went before it.
    for n in 0..3 {
        drop(get(all, &format!("a{n}"), here, 100 + n, large).unwrap());
    }
    assert_eq!(get(all, "b", here, 700, 1).unwrap_err(), (429, Some(3000)));
    // Neither one elsewhere nor an account's own app is kept from it by that,
    // nor those of whom it is not known where they are, who are one network.
    let read = get(all, "b", there, 700, 1).unwrap();
    drop(get(all, "c", None, 700, 1).unwrap());
    for n in 0..3 {
        drop(get(all, &format!("d{n}"), unknown, 700, large).unwrap());
    }
    assert_eq!(get(all, "e", unknown, 700, 1).unwrap_err().0, 429);
    // What somebody is reading already is there for all.
    let same = get(all, "b", here, 700, 1).unwrap();
    assert!(Arc::ptr_eq(&read.0, &same.0));
    // Until they have all read it.
    drop((read, same));
    assert_eq!(get(all, "b", here, 700, 1).unwrap_err().0, 429);
    // An hour after the first there may be more.
    assert_eq!(get(all, "b", here, 3699, 1).unwrap_err(), (429, Some(1)));
    drop(get(all, "b", here, 3700, 1).unwrap());
    // An account's own is not counted for anybody.
    for _ in 0..9 {
        drop(get(all, "a", None, 3700, large).unwrap());
    }
    drop(get(all, "b", here, 3700, 1).unwrap());
}

/// What did not all find room was written up to there, and is counted. Whoever
/// waited for it makes the next try.
#[test]
fn one_that_could_not_be_made_is_counted_and_is_not_given_to_anybody() {
    let dir = TempDir::new("whole-failed");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let archives = Archives::new();
    let here = Some(network(None));
    let half = |bytes| {
        let failed = archives.get("a".into(), here, 0, || {
            let why = crate::respond::internal("no room");
            Ok((of_bytes(&store, bytes), Err(why)))
        });
        failed.unwrap_err().status
    };
    assert_eq!(half(600 * 1024 * 1024), 500);
    let made = get((&archives, &store), "a", here, 0, 7).unwrap();
    assert_eq!((made.1, &*made.2), (7, "a"));
    drop(made);
    assert_eq!(half(600 * 1024 * 1024), 500);
    assert_eq!(half(1), 429);
}

#[test]
fn whoever_asks_while_one_is_made_waits_for_it_and_makes_no_other() {
    let dir = TempDir::new("whole-shared");
    let store = Mutex::new(Store::open(&dir.file("s.db")).unwrap());
    let archives = Archives::new();
    let made = AtomicUsize::new(0);
    let ask = |of: &str| {
        archives.get(of.into(), None, 0, || {
            let file = of_bytes(&hold(&store), 5);
            made.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(50));
            Ok((file, Ok((5, of.into()))))
        })
    };
    let files: Vec<Made> = std::thread::scope(|scope| {
        let hands: Vec<_> = (0..8).map(|_| scope.spawn(|| ask("a"))).collect();
        hands
            .into_iter()
            .map(|hand| hand.join().unwrap().unwrap())
            .collect()
    });
    assert_eq!(made.load(Ordering::SeqCst), 1);
    assert!(files.iter().all(|one| Arc::ptr_eq(&one.0, &files[0].0)));
    // Another is another, and once nobody reads it nothing is kept of it but
    // its name, until the next is asked for.
    let other = ask("b").unwrap();
    assert!(!Arc::ptr_eq(&other.0, &files[0].0));
    assert_eq!(hold(&archives.there).len(), 2);
    drop((files, other));
    drop(ask("c").unwrap());
    assert_eq!(hold(&archives.there).len(), 1);
}

/// Whom what counts for, by who asks: with a credential, or by an app the
/// account is signed in to. A question for the head alone costs nobody
/// anything.
#[test]
fn whoever_has_a_credential_is_counted_by_network_and_the_accounts_own_app_is_not() {
    let dir = TempDir::new("whole-whose");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let ann = Person::new("ann", "home.test");
    add(&store, &ann);
    let account = store.account(&ann.did).unwrap().unwrap();
    let name = Person::new("kay", "far.test").space("main");
    let space = SpaceRef::new(&name).unwrap();
    fill(&store, &account, space, 2);
    let whose = (&account, Did::new(&ann.did).unwrap());
    let of = commit_of(
        space,
        whose.1,
        &store.space_head(&account, space).unwrap().unwrap(),
    )
    .header();
    let config = Config {
        hostname: "home.test".into(),
    };
    let app = Arc::new(Mutex::new(App::new(store, config).unwrap()));
    let memory = hold(&app).oauth().clone();
    let notifier = Notifier::new(app.clone(), memory.clone());
    let office = Office::new(&app, &memory, &notifier);

    let (called, method) = crate::space::method("com.atproto.space.getRepo").unwrap();
    let from = |last| Some(Ipv4Addr::new(203, 0, last, 0).into());
    let call = |from, head_only| Call {
        name: called,
        method,
        head_only,
        query: None,
        credentials: Credentials::None,
        headers: crate::space::SpaceHeaders::default(),
        content_type: None,
        content_encoding: None,
        has_body: false,
        from,
        refused: None,
    };
    let auth = Auth {
        account: account.clone(),
        grant: Grant::Oauth {
            session: SessionId::from_bytes([0; 16]),
            scopes: Permissions::new("atproto space:*?authority=*".into()),
        },
    };
    let (own, other) = (Reader::Account(&auth), Reader::Syncer(account.clone()));
    let ask = |reader: &Reader<'_>, call: &Call| {
        let made = large(office, call, reader, whose, space, of.clone());
        made.map(|(body, _)| match body {
            Body::File(_, length) => ("file", length),
            Body::Length(length) => ("length", length),
            other => panic!("{other:?}"),
        })
        .map_err(|refused| (refused.status, refused.error))
    };
    let written = || {
        let archives = &memory.spaces.archives;
        let written = hold(&archives.written);
        let now_ms = memory.now_ms();
        [from(1), from(2)].map(|from| written.wait(network(from), now_ms).is_some())
    };
    let ("file", length) = ask(&other, &call(from(1), false)).unwrap() else {
        panic!("it is not in a file");
    };
    // As if that had been a gigabyte.
    let archives = &memory.spaces.archives;
    hold(&archives.written).count(network(from(1)), 1022 * 1024 * 1024, memory.now_ms());
    assert_eq!(written(), [true, false]);
    let refused = ask(&other, &call(from(1), false)).unwrap_err();
    assert_eq!(refused, (429, "RateLimitExceeded"));
    assert_eq!(ask(&other, &call(from(2), false)), Ok(("file", length)));
    assert_eq!(ask(&own, &call(from(1), false)), Ok(("file", length)));
    assert_eq!(ask(&other, &call(from(1), true)), Ok(("length", length)));
}
