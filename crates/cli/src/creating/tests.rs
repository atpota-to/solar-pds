//! `create-account --handle` against a directory that is slow, loses its answers,
//! refuses or gives back something else, and against names of the test's own.
//!
//! Nothing here waits: what would is given to the test instead, which counts it. And
//! nothing asks anybody outside. Where the public directory is named, the run is one
//! that stops before anything is sent.

#[path = "../../tests/creating/mod.rs"]
mod directory;

use super::led::{Led, Names, led};
use super::{Asked, Going, create};
use crate::store_common::TempDir;
use directory::{Directory, Get, Moment, Post};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::PAUSES;
use solarpds_store::{PowerState, Store};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const HANDLE: &str = "me.example.com";
const HOST: &str = "pds.example.com";
const NOW: u64 = 1_800_000_000_000_000;

/// No names at all: whoever asks for one fails the test.
struct Nobody;

impl Names for Nobody {
    fn texts(&self, name: &str) -> Result<Vec<String>, String> {
        panic!("somebody asked for the records of {name}");
    }

    fn page(&self, url: &str) -> Result<Option<(u16, Vec<u8>)>, String> {
        panic!("somebody asked for {url}");
    }
}

/// A store and a directory, with what a command is given.
struct World {
    dir: TempDir,
    directory: Directory,
    /// How long the runs would have waited.
    waited: RefCell<Vec<Duration>>,
}

impl World {
    fn new(name: &str) -> World {
        World {
            dir: TempDir::new(&format!("creating-{name}")),
            directory: Directory::new(),
            waited: RefCell::default(),
        }
    }

    fn path(&self) -> String {
        self.dir.file("s.db").to_str().unwrap().to_owned()
    }

    fn store(&self) -> Store {
        Store::open(&self.dir.file("s.db")).unwrap()
    }

    /// The command, with what differs from the plain one.
    fn run_with(&self, change: impl FnOnce(&mut Asked<'_>)) -> Result<(), String> {
        let path = self.path();
        let mut asked = Asked {
            path: &path,
            handle: HANDLE.to_owned(),
            hostname: HOST.to_owned(),
            directory: self.directory.url.clone(),
            recovery: Vec::new(),
            any_handle: false,
        };
        change(&mut asked);
        asked.create(&Nobody, &|wait| self.waited.borrow_mut().push(wait))
    }

    fn run(&self) -> Result<(), String> {
        self.run_with(|_| {})
    }

    /// The DIDs that are begun here.
    fn begun(&self) -> Vec<String> {
        let all = self.store().begun_accounts().unwrap();
        all.into_iter().map(|one| one.did).collect()
    }

    /// That there is one DID, its account is here, whole, and nothing is left begun.
    fn is_made(&self) -> String {
        let kept = self.directory.kept();
        assert_eq!(kept.len(), 1, "{kept:?}");
        let (did, op) = &kept[0];
        let store = self.store();
        assert_eq!(store.account_dids().unwrap(), std::slice::from_ref(did));
        let account = store.account(did).unwrap().unwrap();
        assert_eq!(account.handle.as_deref(), Some(HANDLE));
        let key = store.signing_key_public(&account).unwrap().unwrap();
        assert_eq!(
            op["verificationMethods"]["atproto"].as_str(),
            Some(key.to_did_key().as_str())
        );
        assert!(store.spaces_on(&account).unwrap());
        assert!(store.did_doc(&account).unwrap().is_some());
        assert_eq!(self.begun(), Vec::<String>::new());
        did.clone()
    }

    /// That nothing is made, and one is begun.
    fn is_begun(&self) -> String {
        assert!(self.store().account_dids().unwrap().is_empty());
        let begun = self.begun();
        assert_eq!(begun.len(), 1, "{begun:?}");
        begun[0].clone()
    }
}

/// The words of a command, as this program is given them.
fn words(command: &str) -> Vec<String> {
    let words = command.split(' ').map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(words[..2], ["solarpds", "create-account"]);
    words[2..].to_vec()
}

/// The commands that were said, each on a line of its own.
fn commands(said: &str) -> Vec<&str> {
    said.lines()
        .filter_map(|line| line.strip_prefix("  "))
        .collect()
}

#[test]
fn a_directory_that_gives_it_back_at_once_is_not_waited_for() {
    let world = World::new("plain");
    world.run().unwrap();
    world.is_made();
    assert!(world.waited.borrow().is_empty());
    assert_eq!(world.directory.asked(), 1);
}

/// It says 404 for a while after it took the operation, or cannot be reached, or has
/// something in front of it that answers for it.
#[test]
fn a_directory_that_lags_is_asked_again() {
    for (name, get) in [
        ("missing", Get::Missing),
        ("empty", Get::Empty),
        ("lost", Get::Lose),
        ("busy", Get::Say(502)),
        ("nonsense", Get::Say(200)),
    ] {
        for times in 1..=PAUSES.len() {
            let world = World::new(&format!("lags-{name}-{times}"));
            world.directory.next_gets(&vec![get; times]);
            world.run().unwrap();
            world.is_made();
            assert_eq!(*world.waited.borrow(), PAUSES[..times], "{name}");
        }
    }
}

/// Longer than anybody waits for it: the DID is public, and the next run finishes it.
#[test]
fn a_directory_that_lags_for_long_leaves_nothing_lost() {
    for (name, get, says) in [
        ("missing", Get::Missing, "does not give it back"),
        ("lost", Get::Lose, "could not be asked for it since"),
    ] {
        let world = World::new(&format!("lags-long-{name}"));
        world.directory.next_gets(&vec![get; PAUSES.len() + 1]);
        let said = world.run().unwrap_err();
        let did = world.is_begun();
        assert_eq!(world.directory.kept()[0].0, did);
        assert!(
            said.contains(&did) && said.contains("public for good"),
            "{said}"
        );
        assert!(
            said.contains(says) && said.contains("Nothing is lost"),
            "{said}"
        );
        assert!(said.contains("Run this same command again"), "{said}");
        // It is there by then, so that nothing more is sent.
        world.run().unwrap();
        assert_eq!(world.is_made(), did);
        assert_eq!(world.directory.came().len(), 1);
    }
}

/// The directory still says that it is not there when the next run asks, and refuses it
/// when it is sent again, as the reference does.
#[test]
fn a_directory_that_still_lags_at_the_next_run_is_waited_for() {
    let world = World::new("lags-on");
    let long = vec![Get::Missing; PAUSES.len() + 1];
    world.directory.next_gets(&long);
    world.run().unwrap_err();
    let did = world.is_begun();
    world
        .directory
        .next_gets(&[Get::Missing, Get::Missing, Get::Missing]);
    world.run().unwrap();
    assert_eq!(world.is_made(), did);
    assert_eq!(world.directory.came().len(), 2);

    // And for longer than that.
    let world = World::new("lags-on-and-on");
    world.directory.next_gets(&long);
    world.run().unwrap_err();
    let did = world.is_begun();
    let longer = vec![Get::Missing; PAUSES.len() + 2];
    world.directory.next_gets(&longer);
    let said = world.run().unwrap_err();
    assert_eq!(world.is_begun(), did);
    assert!(said.contains("refused"), "{said}");
    assert!(said.contains("is not known"), "{said}");
    assert!(said.contains(&format!("--forget {did}")), "{said}");
    world.run().unwrap();
    assert_eq!(world.is_made(), did);
}

/// It took the operation, and what came back did not say so.
#[test]
fn an_answer_that_is_lost_or_wrong_is_not_believed() {
    for (name, post) in [
        ("lost", Post::JudgeAndLose),
        ("502", Post::JudgeAndSay(502)),
        ("400", Post::JudgeAndSay(400)),
        ("409", Post::JudgeAndSay(409)),
    ] {
        let world = World::new(&format!("answer-{name}"));
        world.directory.next_posts(&[post]);
        world.run().unwrap();
        world.is_made();
        assert_eq!(world.directory.came().len(), 1);
    }
}

/// The operation got lost on its way, and nobody can say so.
#[test]
fn an_operation_that_is_lost_is_sent_again_by_the_next_run() {
    let world = World::new("lost");
    world.directory.next_posts(&[Post::Lose]);
    let said = world.run().unwrap_err();
    let did = world.is_begun();
    assert!(said.contains("is not known"), "{said}");
    assert!(world.directory.kept().is_empty());
    world.run().unwrap();
    assert_eq!(world.is_made(), did);
    let came = world.directory.came();
    assert_eq!(came.len(), 2);
    assert_eq!(came[0], came[1]);
}

/// Refused, as far as can be told: what is kept of it stays all the same, since something
/// in between may have sent it twice. The commands that go on with it and that give it up
/// are both said, and do so.
#[test]
fn an_operation_that_is_refused_is_kept_until_it_is_given_up() {
    for status in [400, 429] {
        let world = World::new(&format!("refused-{status}"));
        world.directory.next_posts(&[Post::Refuse(status)]);
        let said = world.run().unwrap_err();
        assert!(said.contains("refused"), "{said}");
        assert!(said.contains("Nothing is lost"), "{said}");
        // Not before it had the time to show up.
        assert_eq!(*world.waited.borrow(), PAUSES);
        let did = world.is_begun();
        let ways = commands(&said);
        assert_eq!(ways.len(), 2, "{said}");
        if status == 429 {
            create(&words(ways[0])).unwrap();
            assert_eq!(world.is_made(), did);
            continue;
        }
        create(&words(ways[1])).unwrap();
        assert!(world.begun().is_empty());
        world
            .run_with(|asked| asked.hostname = "other.example.com".to_owned())
            .unwrap();
        assert_ne!(world.is_made(), did);
    }
}

/// Something in between sent it twice and passed on that the second was refused, and the
/// directory shows it late: until the last look it may be there.
#[test]
fn a_refusal_is_not_believed_before_the_last_look() {
    let world = World::new("refused-late");
    world.directory.next_posts(&[Post::JudgeAndSay(400)]);
    world.directory.next_gets(&[Get::Missing; PAUSES.len()]);
    world.run().unwrap();
    world.is_made();
}

/// Refused, and then it cannot be asked: something in between may have sent it twice.
#[test]
fn a_refusal_that_cannot_be_made_sure_of_forgets_nothing() {
    let world = World::new("refused-unsure");
    world.directory.next_posts(&[Post::JudgeAndSay(400)]);
    world
        .directory
        .next_gets(&vec![Get::Lose; PAUSES.len() + 1]);
    let said = world.run().unwrap_err();
    let did = world.is_begun();
    assert!(
        said.contains("refused") && said.contains("is not known"),
        "{said}"
    );
    world.run().unwrap();
    assert_eq!(world.is_made(), did);
}

/// Nobody is there: nothing went, and a wrong address does not stay.
#[test]
fn a_directory_that_is_not_there_leaves_nothing_begun() {
    let world = World::new("nobody-there");
    let said = world
        .run_with(|asked| asked.directory = "http://127.0.0.1:1".to_owned())
        .unwrap_err();
    assert!(said.contains("Nothing was published"), "{said}");
    assert!(world.begun().is_empty());
    let said = world
        .run_with(|asked| asked.directory = "plc.example.com".to_owned())
        .unwrap_err();
    assert!(said.contains("Nothing was published"), "{said}");
    assert!(world.begun().is_empty());
    world.run().unwrap();
    world.is_made();
}

/// A run that goes on with it cannot tell what became of it either, if the directory does
/// not answer by then.
#[test]
fn a_run_that_goes_on_while_the_directory_is_away_changes_nothing() {
    let world = World::new("away");
    world.directory.next_posts(&[Post::Lose]);
    world.run().unwrap_err();
    let did = world.is_begun();
    world.directory.next_gets(&[Get::Lose]);
    let said = world.run().unwrap_err();
    assert_eq!(world.is_begun(), did);
    assert!(said.contains("once the PLC directory answers"), "{said}");
    assert_eq!(world.directory.came().len(), 1);
    // Refused this time. The first may be on its way still, so it stays.
    world.directory.next_posts(&[Post::Refuse(400)]);
    let said = world.run().unwrap_err();
    assert_eq!(world.is_begun(), did);
    assert!(said.contains("refused"), "{said}");
    world.run().unwrap();
    assert_eq!(world.is_made(), did);
}

/// Asked for otherwise than it was begun: it is said what is begun, with the commands
/// that go on with it and that give it up. Both do.
#[test]
fn other_options_than_the_first_time_are_not_guessed_about() {
    let recovery = |n: u8| {
        let key = SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap();
        key.public().to_did_key()
    };
    let elsewhere = Directory::new();
    type Change<'a> = Box<dyn Fn(&mut Asked<'_>) + 'a>;
    let changes: Vec<(&str, Change<'_>)> = vec![
        (
            "host",
            Box::new(|asked| asked.hostname = "other.example.com".to_owned()),
        ),
        (
            "directory",
            Box::new(|asked| asked.directory = elsewhere.url.clone()),
        ),
        (
            "without",
            Box::new(|asked| {
                asked.recovery.pop();
            }),
        ),
        ("order", Box::new(|asked| asked.recovery.reverse())),
    ];
    for (name, change) in changes {
        let world = World::new(&format!("otherwise-{name}"));
        let keys = |asked: &mut Asked<'_>| asked.recovery = vec![recovery(3), recovery(4)];
        world.directory.next_posts(&[Post::Lose]);
        world.run_with(keys).unwrap_err();
        let did = world.is_begun();
        let said = world
            .run_with(|asked| {
                keys(asked);
                change(asked);
            })
            .unwrap_err();
        assert!(
            said.contains("otherwise than it is asked for now"),
            "{said}"
        );
        assert_eq!(world.is_begun(), did);
        assert_eq!(world.directory.came().len(), 1);
        assert!(elsewhere.came().is_empty());

        let commands = commands(&said);
        assert_eq!(commands.len(), 2, "{said}");
        if name == "host" {
            create(&words(commands[1])).unwrap();
            assert!(world.begun().is_empty());
            // Then it is what the command says now that is made, with another DID.
            world
                .run_with(|asked| {
                    keys(asked);
                    change(asked);
                })
                .unwrap();
            assert_ne!(world.is_made(), did);
        } else {
            create(&words(commands[0])).unwrap();
            assert_eq!(world.is_made(), did);
            let op = &world.directory.kept()[0].1;
            assert_eq!(op["rotationKeys"][0].as_str(), Some(&*recovery(3)));
            assert_eq!(op["rotationKeys"][1].as_str(), Some(&*recovery(4)));
        }
    }
}

/// The same is meant where only the way of writing it is another.
#[test]
fn the_same_written_otherwise_is_the_same() {
    let world = World::new("same");
    world.directory.next_posts(&[Post::Lose]);
    let args = |handle: &str, host: &str, slash: &str| {
        let url = format!("{}{slash}", world.directory.url);
        let path = world.path();
        ["--handle", handle, "--hostname", host, "--plc", &url]
            .into_iter()
            .chain([path.as_str(), "--any-handle"])
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    // The first through the library, so that nothing waits.
    world.run().unwrap_err();
    let did = world.is_begun();
    create(&args("Me.Example.com", "PDS.example.com", "/")).unwrap();
    assert_eq!(world.is_made(), did);
}

/// Two people at once: each goes on with their own.
#[test]
fn two_begun_for_two_handles_stay_apart() {
    let world = World::new("two");
    world.directory.next_posts(&[Post::Lose, Post::Lose]);
    world.run().unwrap_err();
    let mine = world.is_begun();
    let other = |asked: &mut Asked<'_>| asked.handle = "you.example.com".to_owned();
    world.run_with(other).unwrap_err();
    let begun = world.begun();
    assert_eq!(begun.len(), 2);
    let yours = begun.iter().find(|did| **did != mine).unwrap().clone();
    world.run_with(other).unwrap();
    assert_eq!(world.begun(), std::slice::from_ref(&mine));
    assert_eq!(world.directory.kept()[0].0, yours);
    world.run().unwrap();
    assert!(world.begun().is_empty());
    let store = world.store();
    let who = |handle: &str| store.account_by_handle(handle).unwrap().unwrap().did;
    assert_eq!(who(HANDLE), mine);
    assert_eq!(who("you.example.com"), yours);
    assert_eq!(world.directory.kept().len(), 2);
}

/// Somebody with a recovery key was there before the account was finished.
#[test]
fn a_did_that_is_something_else_by_now_is_not_made_an_account_of() {
    let world = World::new("changed");
    let recovery = SigningKey::from_bytes(Curve::K256, &[5; 32]).unwrap();
    let keys = |asked: &mut Asked<'_>| asked.recovery = vec![recovery.public().to_did_key()];
    world
        .directory
        .next_gets(&vec![Get::Missing; PAUSES.len() + 1]);
    world.run_with(keys).unwrap_err();
    let did = world.is_begun();
    let first = world.store().begun_accounts().unwrap()[0].operation.clone();
    let first = solarpds_drisl::Value::decode(&first).unwrap();
    let mut state: State = plc::state_of(&first).unwrap();
    state.services[0].1.endpoint = "https://elsewhere.example.com".to_owned();
    let next = state.operation(plc::cid(&first).as_ref());
    world
        .directory
        .add(&did, &plc::sign(&next, &recovery).unwrap());
    let said = world.run_with(keys).unwrap_err();
    assert!(said.contains("something else"), "{said}");
    assert!(said.contains("https://elsewhere.example.com"), "{said}");
    assert_eq!(world.is_begun(), did);
    assert_eq!(world.directory.came().len(), 1);
    // It can only be given up, or put back by whoever changed it.
    create(&words(commands(&said)[0])).unwrap();
    assert!(world.begun().is_empty());
}

/// While writes are closed nothing is sent, neither for a new one nor for one that is
/// begun, and nothing is lost by it.
#[test]
fn writes_closed_meanwhile_are_waited_out() {
    let world = World::new("closed");
    let power = |state| world.store().set_power(state, None, NOW).unwrap();
    power(PowerState::Asleep);
    let said = world.run().unwrap_err();
    assert!(said.contains("writes are closed"), "{said}");
    assert!(world.begun().is_empty());
    power(PowerState::Awake);
    world.directory.next_posts(&[Post::Lose]);
    world.run().unwrap_err();
    let did = world.is_begun();
    power(PowerState::Waking);
    let said = world.run().unwrap_err();
    assert!(said.contains("writes are closed"), "{said}");
    assert!(
        said.contains(&did) && said.contains("is kept until then"),
        "{said}"
    );
    let given_up = create(&words(&super::forget(&world.path(), &did))).unwrap_err();
    assert!(given_up.contains("writes are closed"), "{given_up}");
    assert_eq!(world.is_begun(), did);
    assert_eq!(
        (world.directory.came().len(), world.directory.asked()),
        (1, 5)
    );
    power(PowerState::Thrifty);
    world.run().unwrap();
    assert_eq!(world.is_made(), did);
}

/// Writes close between two steps of a run, whichever it is.
#[test]
fn writes_that_close_in_the_middle_of_a_run_lose_nothing() {
    for moment in 0..6 {
        for begun_before in [false, true] {
            let world = World::new(&format!("closes-{moment}-{begun_before}"));
            if begun_before {
                world.directory.next_posts(&[Post::Lose]);
                world.run().unwrap_err();
            }
            drop(world.store());
            let db = world.dir.file("s.db");
            world.directory.at(move |n, _| {
                if n == moment {
                    let store = Store::open(&db).unwrap();
                    store.set_power(PowerState::WindingDown, None, NOW).unwrap();
                }
            });
            let ran = world.run();
            world.directory.at_no_moment();
            world
                .store()
                .set_power(PowerState::Awake, None, NOW)
                .unwrap();
            if ran.is_err() {
                world.is_begun();
                world.run().unwrap();
            }
            world.is_made();
        }
    }
}

/// The command once more after it is done, as where it was stopped before it could say so.
#[test]
fn a_run_after_the_last_says_that_it_is_done() {
    let world = World::new("done");
    world.run().unwrap();
    let did = world.is_made();
    let said = world.run().unwrap_err();
    assert!(
        said.contains(&did) && said.contains("is here already"),
        "{said}"
    );
    assert_eq!(world.is_made(), did);
    assert_eq!(world.directory.came().len(), 1);
}

/// Somebody else here was given the handle while the DID was begun.
#[test]
fn a_handle_that_is_taken_here_meanwhile_is_said() {
    let world = World::new("taken");
    world
        .directory
        .next_gets(&vec![Get::Missing; PAUSES.len() + 1]);
    world.run().unwrap_err();
    let did = world.is_begun();
    let other = "did:web:other.example.com";
    let store = world.store();
    let key = SigningKey::from_bytes(Curve::K256, &[6; 32]).unwrap();
    store.create_account(other, &key, NOW).unwrap();
    store
        .set_identity(other, Some(HANDLE), b"\xa0", NOW)
        .unwrap();
    let said = world.run().unwrap_err();
    assert!(said.contains(other) && said.contains(&did), "{said}");
    assert!(said.contains("Nothing was done"), "{said}");
    assert_eq!(world.begun(), std::slice::from_ref(&did));
    // Once it has another one, this goes on.
    store.set_identity(other, None, b"\xa0", NOW).unwrap();
    world.run().unwrap();
    assert!(world.begun().is_empty());
    let mine = store.account_by_handle(HANDLE).unwrap().unwrap();
    assert_eq!(mine.did, did);
}

/// The first run is refused, since another run has been there before it, and the directory
/// does not show it yet.
#[test]
fn a_run_that_is_overtaken_forgets_nothing() {
    let world = World::new("overtaken");
    let db = world.dir.file("s.db");
    world.directory.next_posts(&[Post::JudgeAndSay(400)]);
    world
        .directory
        .next_gets(&vec![Get::Missing; PAUSES.len() + 1]);
    world.directory.at(move |n, _| {
        if n == 0 {
            // As far as another run comes before it sends.
            let store = Store::open(&db).unwrap();
            let did = store.begun_accounts().unwrap()[0].did.clone();
            assert!(store.send_begun_again(&did).unwrap());
        }
    });
    world.run().unwrap_err();
    let did = world.is_begun();
    world.directory.at_no_moment();
    world.run().unwrap();
    assert_eq!(world.is_made(), did);
}

/// The store got another key for its operations between the reading of it and the keeping of
/// what was signed with it: somebody has a copy of the old one. Nothing is kept with that, and
/// what is begun after it goes by the new one.
#[test]
fn an_account_is_not_begun_with_a_key_that_the_store_has_let_go_of() {
    let world = World::new("old-key");
    let (path, store) = (world.path(), world.store());
    let asked = Asked {
        path: &path,
        handle: HANDLE.to_owned(),
        hostname: HOST.to_owned(),
        directory: "http://127.0.0.1:1".to_owned(),
        recovery: Vec::new(),
        any_handle: false,
    };
    let old = store.plc_rotation_key().unwrap();
    let new = store.new_plc_rotation_key(&old.public(), 1).unwrap();
    assert!(asked.begin_with(&store, &old).unwrap().is_none());
    assert!(world.begun().is_empty());
    let (begun, again) = asked.begin(&store).unwrap();
    assert!(!again);
    let state = plc::state_of(&solarpds_drisl::Value::decode(&begun.operation).unwrap()).unwrap();
    assert_eq!(state.rotation_keys, [new.public().to_did_key()]);
}

/// What the first run began, as it goes on with it, for a directory where nobody is.
fn going_nowhere<'a>(store: &'a Store, path: &'a str) -> Going<'a> {
    let asked = Asked {
        path,
        handle: HANDLE.to_owned(),
        hostname: HOST.to_owned(),
        directory: "http://127.0.0.1:1".to_owned(),
        recovery: Vec::new(),
        any_handle: false,
    };
    let (begun, again) = asked.begin(store).unwrap();
    assert!(!again);
    Going::new(store, path, begun, again).unwrap()
}

/// Nothing of the first run's went out. It forgets what it began, unless another run went
/// on with it meanwhile: what that one sent may have been taken. It waits for nothing.
#[test]
fn only_the_run_that_was_alone_with_it_forgets_it() {
    for overtaken in [false, true] {
        let world = World::new(&format!("alone-{overtaken}"));
        let (path, store) = (world.path(), world.store());
        let going = going_nowhere(&store, &path);
        if overtaken {
            assert!(store.send_begun_again(&going.begun.did).unwrap());
        }
        let said = going.go_on(&|_| panic!("it waits")).unwrap_err();
        assert_eq!(said.contains("Nothing was published"), !overtaken, "{said}");
        assert_eq!(said.contains("Nothing is lost"), overtaken, "{said}");
        assert_eq!(world.begun().is_empty(), !overtaken);
    }
}

/// Nothing of a later run's goes out, and the one before it sent the same: that is waited
/// for, and nothing is forgotten.
#[test]
fn a_later_run_waits_for_what_was_sent_before() {
    let world = World::new("sent-before");
    let (path, store) = (world.path(), world.store());
    // It says that the DID is not there, and nobody is there when the operation comes.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut going = going_nowhere(&store, &path);
    going.begun.directory = format!("http://{}", listener.local_addr().unwrap());
    going.again = true;
    let answers = std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        drop(listener);
        let mut asked = Vec::new();
        while !asked.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            asked.extend(byte);
        }
        let missing = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n";
        stream.write_all(missing).unwrap();
    });
    let waited = RefCell::new(Vec::new());
    let said = going
        .go_on(&|wait| waited.borrow_mut().push(wait))
        .unwrap_err();
    answers.join().unwrap();
    assert_eq!(*waited.borrow(), PAUSES, "{said}");
    assert!(said.contains("is not known"), "{said}");
    assert_eq!(world.is_begun(), going.begun.did);
}

/// Given up while a run waits for the directory: that run has the keys, and finishes.
/// One that has yet to send does not.
#[test]
fn one_that_is_given_up_in_the_middle_of_a_run() {
    let world = World::new("given-up");
    let db = world.dir.file("s.db");
    world.directory.next_posts(&[Post::Lose]);
    world.run().unwrap_err();
    let did = world.is_begun();
    let forget = move |n, _| {
        if n == 0 {
            let store = Store::open(&db).unwrap();
            let did = store.begun_accounts().unwrap()[0].did.clone();
            assert!(store.forget_begun_account(&did, false).unwrap());
        }
    };
    // In the look before it is sent.
    world.directory.at(forget.clone());
    let said = world.run().unwrap_err();
    assert!(said.contains(&did) && said.contains("given up"), "{said}");
    assert_eq!(world.directory.came().len(), 1);
    // While it is sent.
    world.directory.at(forget);
    world.run().unwrap();
    assert_ne!(world.is_made(), did);
}

/// Two runs at once where nobody is at the directory's address. The first forgets what it
/// began, and the second, which has read it by then, does not bring it back.
#[test]
fn a_run_that_sent_nothing_brings_nothing_back() {
    let world = World::new("nothing-back");
    let (path, store) = (world.path(), world.store());
    let mut second = going_nowhere(&store, &path);
    second.again = true;
    let still = second.go_on(&|_| {}).unwrap_err();
    assert!(still.contains("Nothing is lost"), "{still}");
    assert_eq!(world.is_begun(), second.begun.did);
    assert!(store.forget_begun_account(&second.begun.did, true).unwrap());
    let said = second.go_on(&|_| {}).unwrap_err();
    assert!(said.contains("is no longer kept here"), "{said}");
    assert!(world.begun().is_empty());
}

/// Given up while its operation is on the way, and not to be seen for longer than the run
/// waits: the run has the only keys of a DID that is public, and keeps them again.
#[test]
fn one_that_is_given_up_before_it_is_seen_is_kept_again() {
    let world = World::new("kept-again");
    let db = world.dir.file("s.db");
    world
        .directory
        .next_gets(&vec![Get::Missing; PAUSES.len() + 1]);
    world.directory.at(move |n, _| {
        if n == 0 {
            let store = Store::open(&db).unwrap();
            let did = store.begun_accounts().unwrap()[0].did.clone();
            assert!(store.forget_begun_account(&did, false).unwrap());
        }
    });
    let said = world.run().unwrap_err();
    world.directory.at_no_moment();
    let did = world.is_begun();
    assert_eq!(world.directory.kept()[0].0, did);
    assert!(
        said.contains(&format!("{did} was given up with --forget while this ran")),
        "{said}"
    );
    assert!(said.contains("is kept again"), "{said}");
    assert!(said.contains("has to be given up first"), "{said}");
    world.run().unwrap();
    assert_eq!(world.is_made(), did);

    // The same where the directory has it, and the account cannot be made.
    let world = World::new("kept-again-taken");
    let db = world.dir.file("s.db");
    world.directory.at(move |n, _| {
        if n == 0 {
            let store = Store::open(&db).unwrap();
            let did = store.begun_accounts().unwrap()[0].did.clone();
            assert!(store.forget_begun_account(&did, false).unwrap());
            let other = "did:web:other.example.com";
            let key = SigningKey::from_bytes(Curve::K256, &[6; 32]).unwrap();
            store.create_account(other, &key, NOW).unwrap();
            store
                .set_identity(other, Some(HANDLE), b"\xa0", NOW)
                .unwrap();
        }
    });
    let said = world.run().unwrap_err();
    assert!(said.contains("could not be made here"), "{said}");
    assert!(said.contains("is kept again"), "{said}");
    assert_eq!(world.begun(), [world.directory.kept()[0].0.clone()]);
}

/// The same where others can read the store by then: no key goes in, and it is said that
/// they are gone with this run.
#[cfg(unix)]
#[test]
fn keys_that_cannot_be_kept_again_are_said_to_be_gone() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("gone");
    let db = world.dir.file("s.db");
    world
        .directory
        .next_gets(&vec![Get::Missing; PAUSES.len() + 1]);
    let mode = |mode| std::fs::Permissions::from_mode(mode);
    let file = db.clone();
    world.directory.at(move |n, _| {
        if n == 0 {
            let store = Store::open(&file).unwrap();
            let did = store.begun_accounts().unwrap()[0].did.clone();
            assert!(store.forget_begun_account(&did, false).unwrap());
            std::fs::set_permissions(&file, mode(0o644)).unwrap();
        }
    });
    let said = world.run().unwrap_err();
    world.directory.at_no_moment();
    let did = world.directory.kept()[0].0.clone();
    assert!(
        said.contains(&format!("{did} was given up with --forget while this ran")),
        "{said}"
    );
    assert!(said.contains("its keys are gone"), "{said}");
    assert!(said.contains("chmod 600"), "{said}");
    assert!(!said.contains("Nothing is lost"), "{said}");
    assert!(world.begun().is_empty());
}

/// One was given up while a run was at work on it, and another begun for the same handle
/// before that run put the first back. The same command goes on with neither, and names
/// both. Once one is given up it goes on with the other.
#[test]
fn of_two_begun_for_one_handle_neither_is_gone_on_with() {
    for keep in 0..2 {
        let world = World::new(&format!("two-for-one-{keep}"));
        let store = world.store();
        world.directory.next_posts(&[Post::Lose, Post::Lose]);
        world.run().unwrap_err();
        let first = store.begun_accounts().unwrap().remove(0);
        assert!(store.forget_begun_account(&first.did, false).unwrap());
        world.run().unwrap_err();
        assert!(store.begin_account_again(&first).unwrap());
        let begun = world.begun();
        assert_eq!(begun.len(), 2);

        let (came, asked) = (world.directory.came().len(), world.directory.asked());
        let said = world.run().unwrap_err();
        assert!(said.contains("Nothing was done"), "{said}");
        assert_eq!(world.directory.came().len(), came);
        assert_eq!(world.directory.asked(), asked);
        assert_eq!(world.begun(), begun);
        // A command for each, in the order in which they are named.
        let ways = commands(&said);
        assert_eq!(ways.len(), 2, "{said}");
        for (did, way) in begun.iter().zip(&ways) {
            assert!(way.ends_with(&format!("--forget {did}")), "{said}");
        }
        create(&words(ways[1 - keep])).unwrap();
        world.run().unwrap();
        assert_eq!(world.is_made(), begun[keep]);
    }
}

/// Another run finishes it while this one still waits: then this one has nothing to
/// complain of, and leaves nothing begun.
#[test]
fn a_run_that_another_has_finished_for_says_that_it_is_made() {
    let world = World::new("finished-for");
    let db = world.dir.file("s.db");
    world
        .directory
        .next_gets(&vec![Get::Missing; PAUSES.len() + 1]);
    world.directory.at(move |n, _| {
        // Its operation is taken, and it has looked twice.
        if n == 6 {
            let store = Store::open(&db).unwrap();
            let one = store.begun_accounts().unwrap().remove(0);
            store
                .keep_published_account(
                    &one.did,
                    &one.signing,
                    Some(&one.kem),
                    Some(&one.handle),
                    b"\xa0",
                    NOW,
                )
                .unwrap();
        }
    });
    world.run().unwrap();
    assert!(world.begun().is_empty());
    let account = world.store().account_by_handle(HANDLE).unwrap().unwrap();
    assert_eq!(account.did, world.directory.kept()[0].0);
}

/// An account of the DID was made in another way, with another key, as an older version of
/// this program let happen. The DID is not published for it, and the account is not taken
/// for the one that was begun.
#[test]
fn an_account_with_another_key_is_not_taken_for_this_one() {
    let world = World::new("another-key");
    world.directory.next_posts(&[Post::Lose]);
    world.run().unwrap_err();
    let did = world.is_begun();
    let store = world.store();
    let rename = |from: &str, to: &str| {
        let conn = rusqlite::Connection::open(world.dir.file("s.db")).unwrap();
        let sql = "UPDATE secret SET name = ?2 || ?3 WHERE name = ?1 || ?3";
        assert_eq!(conn.execute(sql, (from, to, &did)).unwrap(), 1);
    };
    rename("begun-account:", "aside:");
    let key = SigningKey::from_bytes(Curve::K256, &[8; 32]).unwrap();
    store.create_account(&did, &key, NOW).unwrap();
    rename("aside:", "begun-account:");

    let came = world.directory.came().len();
    let said = world.run().unwrap_err();
    assert!(said.contains("another signing key"), "{said}");
    assert_eq!(world.directory.came().len(), came);
    assert!(world.directory.kept().is_empty());
    assert_eq!(world.begun(), std::slice::from_ref(&did));
    // What is said gives up the one and leaves the other.
    create(&words(commands(&said)[0])).unwrap();
    assert!(world.begun().is_empty());
    let account = store.account(&did).unwrap().unwrap();
    assert_eq!(
        store.signing_key_public(&account).unwrap(),
        Some(key.public())
    );
}

/// The operation that is kept is not that of the DID: nobody else is stopped by that, and
/// whoever it was begun for is told how to be rid of it.
#[test]
fn an_operation_that_does_not_read_stops_only_its_own() {
    let world = World::new("broken-operation");
    world.directory.next_posts(&[Post::Lose]);
    world.run().unwrap_err();
    let store = world.store();
    let mut one = store.begun_accounts().unwrap().remove(0);
    assert!(store.forget_begun_account(&one.did, false).unwrap());
    one.did = ONE.to_owned();
    store.begin_account(&one).unwrap();
    world
        .run_with(|asked| asked.handle = "you.example.com".to_owned())
        .unwrap();
    let said = world.run().unwrap_err();
    assert!(
        said.contains(ONE) && said.contains("does not read"),
        "{said}"
    );
    assert_eq!(world.directory.kept().len(), 1);
    create(&words(commands(&said)[0])).unwrap();
    assert!(world.begun().is_empty());
}

/// Two runs at once make one DID between them, whatever order things happen in, and
/// neither fails.
#[test]
fn two_runs_at_once_make_one_did() {
    let mut went_on = 0;
    for round in 0..12 {
        let world = World::new(&format!("at-once-{round}"));
        drop(world.store());
        let (path, url) = (world.path(), world.directory.url.clone());
        let run = move || {
            let asked = Asked {
                path: &path,
                handle: HANDLE.to_owned(),
                hostname: HOST.to_owned(),
                directory: url.clone(),
                recovery: Vec::new(),
                any_handle: false,
            };
            asked.create(&Nobody, &|_| {})
        };
        let runs: Vec<_> = (0..3).map(|_| std::thread::spawn(run.clone())).collect();
        let ends: Vec<_> = runs.into_iter().map(|run| run.join().unwrap()).collect();
        world.is_made();
        // One that came when it was all done says that.
        for end in &ends {
            if let Err(said) = end {
                assert!(said.contains("is here already"), "{said}");
            }
        }
        went_on += ends.iter().filter(|end| end.is_ok()).count();
    }
    assert!(went_on >= 12, "{went_on}");
}

#[test]
fn what_is_not_begun_is_not_given_up() {
    let world = World::new("forget-nothing");
    let forget = |did: &str| create(&[world.path(), "--forget".to_owned(), did.to_owned()]);
    assert!(forget("did:plc:x").unwrap_err().contains("no store"));
    drop(world.store());
    let said = forget("did:plc:x").unwrap_err();
    assert!(said.contains("there is none"), "{said}");
    world.directory.next_posts(&[Post::Lose]);
    world.run().unwrap_err();
    let did = world.is_begun();
    let said = forget("did:plc:x").unwrap_err();
    assert!(said.contains(&did) && said.contains(HANDLE), "{said}");
    assert_eq!(world.is_begun(), did);
    // Once its account is here, that is what is said, and it stays.
    world.run().unwrap();
    let said = forget(&did).unwrap_err();
    assert!(said.contains("has an account here"), "{said}");
    assert_eq!(world.is_made(), did);
}

#[test]
fn giving_up_takes_no_other_word() {
    for more in [
        &["--handle", HANDLE][..],
        &["--hostname", HOST],
        &["--plc", "http://127.0.0.1:1"],
        &["--any-handle"],
        &["another"],
    ] {
        let mut args = vec!["s.db", "--forget", "did:plc:x"];
        args.extend(more);
        let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
        assert!(create(&args).unwrap_err().starts_with("usage:"), "{more:?}");
    }
}

/// Names of the test's own, which count how often each is asked for.
#[derive(Default)]
struct Own {
    texts: Option<Vec<&'static str>>,
    page: Option<(u16, &'static str)>,
    page_fails: bool,
    asked: RefCell<Vec<String>>,
}

impl Names for Own {
    fn texts(&self, name: &str) -> Result<Vec<String>, String> {
        self.asked.borrow_mut().push(name.to_owned());
        match &self.texts {
            Some(texts) => Ok(texts.iter().map(|text| (*text).to_owned()).collect()),
            None => Err("no answer in time".to_owned()),
        }
    }

    fn page(&self, url: &str) -> Result<Option<(u16, Vec<u8>)>, String> {
        self.asked.borrow_mut().push(url.to_owned());
        if self.page_fails {
            return Err("the answer could not be read".to_owned());
        }
        Ok(self
            .page
            .map(|(status, body)| (status, body.as_bytes().to_vec())))
    }
}

const ONE: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "did:web:other.example.com";

/// Whom it leads to, if to anybody.
fn to(led: Led) -> Option<String> {
    match led {
        Led::To(did, _) => Some(did),
        Led::Nowhere => None,
        Led::Unknown(why) => panic!("{why}"),
    }
}

#[test]
fn a_handle_leads_where_other_servers_see_it_lead() {
    let one = "did=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    let own = |texts: &[&'static str], page| Own {
        texts: Some(texts.to_vec()),
        page,
        ..Own::default()
    };
    // The record alone, and before the page.
    let names = own(&["v=spf1 -all", one], Some((200, OTHER)));
    assert_eq!(to(led(&names, HANDLE, HOST)).as_deref(), Some(ONE));
    assert_eq!(*names.asked.borrow(), ["_atproto.me.example.com"]);
    // Two records: nobody takes either, and they are somebody's.
    let names = own(&[one, "did=did:web:other.example.com"], None);
    let both = format!("{ONE} and {OTHER}");
    assert_eq!(to(led(&names, HANDLE, HOST)), Some(both));
    // The page, as it is written by hand.
    for page in [
        "did:web:other.example.com",
        "  did:web:other.example.com \n",
        "did:web:other.example.com\r\nand more",
    ] {
        let names = own(&["did=", "did=nobody", "other"], Some((200, page)));
        assert_eq!(to(led(&names, HANDLE, HOST)).as_deref(), Some(OTHER));
        assert_eq!(
            *names.asked.borrow(),
            [
                "_atproto.me.example.com",
                "https://me.example.com/.well-known/atproto-did"
            ]
        );
    }
    // Nowhere: nothing there, no page, or one for people.
    for page in [
        None,
        Some((404, OTHER)),
        Some((410, OTHER)),
        Some((200, "")),
        Some((200, "<html>did:web:other.example.com</html>")),
        Some((200, "did:")),
    ] {
        assert_eq!(led(&own(&[], page), HANDLE, HOST), Led::Nowhere);
    }
}

#[test]
fn a_handle_that_nobody_could_be_asked_about_is_not_taken_for_free() {
    let unknown = |names: &Own| match led(names, HANDLE, HOST) {
        Led::Unknown(why) => why,
        other => panic!("{other:?}"),
    };
    // The name servers did not answer. The page may still say whose it is.
    let mut names = Own::default();
    let why = unknown(&names);
    assert!(
        why.contains("_atproto.me.example.com: no answer in time"),
        "{why}"
    );
    assert!(!why.contains("https"), "{why}");
    names.page = Some((200, OTHER));
    assert_eq!(to(led(&names, HANDLE, HOST)).as_deref(), Some(OTHER));
    // A page that is somewhere else, or away for now, or kept from programs, or does not
    // read.
    for status in [204, 301, 308, 401, 403, 408, 429, 500, 502] {
        let names = Own {
            texts: Some(vec![]),
            page: Some((status, "")),
            ..Own::default()
        };
        let why = unknown(&names);
        assert!(why.contains(&status.to_string()), "{why}");
        // On this server's own host it is this server's, which does not run yet.
        assert_eq!(led(&names, HANDLE, HANDLE), Led::Nowhere);
        assert_eq!(led(&names, HANDLE, "Me.Example.com"), Led::Nowhere);
    }
    let names = Own {
        texts: Some(vec![]),
        page_fails: true,
        ..Own::default()
    };
    assert!(unknown(&names).contains("could not be read"));
    assert_eq!(led(&names, HANDLE, HANDLE), Led::Nowhere);
}

/// With the public directory the handle is looked up, and one that is somebody else's
/// stops it before anything is made or kept. The run gets no further than that, so that
/// nobody is asked.
#[test]
fn a_handle_that_is_somebody_elses_is_not_published() {
    let world = World::new("somebody-elses");
    let path = world.path();
    let asked = |hostname: &str, directory: &str, any_handle| Asked {
        path: &path,
        handle: HANDLE.to_owned(),
        hostname: hostname.to_owned(),
        directory: directory.to_owned(),
        recovery: Vec::new(),
        any_handle,
    };
    let theirs = || Own {
        texts: Some(vec!["did=did:web:other.example.com"]),
        ..Own::default()
    };
    for host in [HOST, HANDLE] {
        let said = asked(host, "https://plc.directory", false)
            .create(&theirs(), &|_| panic!("it waits"))
            .unwrap_err();
        assert!(
            said.contains(&format!("leads to {OTHER} already")),
            "{said}"
        );
        assert!(said.contains("_atproto.me.example.com"), "{said}");
        assert!(said.contains("--any-handle"), "{said}");
        assert!(world.begun().is_empty());
        assert!(world.store().account_dids().unwrap().is_empty());
    }
    // It is not looked up if that is asked for, nor where another directory is used,
    // which knows nothing of public names.
    let looked_up = |asked: Asked<'_>| {
        let names = theirs();
        let refused = asked.is_nobodys(&names).is_err();
        assert_eq!(refused, !names.asked.borrow().is_empty());
        refused
    };
    assert!(looked_up(asked(HOST, "https://PLC.directory", false)));
    assert!(!looked_up(asked(HOST, "https://plc.directory", true)));
    assert!(!looked_up(asked(HOST, "https://plc.example.com", false)));
    // Nobody's, and nobody who could say: both go on.
    for texts in [Some(vec![]), None] {
        let names = Own {
            texts,
            ..Own::default()
        };
        asked(HOST, "https://plc.directory", false)
            .is_nobodys(&names)
            .unwrap();
        assert_eq!(names.asked.borrow().len(), 2);
    }
}

/// How many moments a run has, so that the tests that go through them go through all.
#[test]
fn a_run_has_as_many_moments_as_are_tried() {
    let world = World::new("moments");
    world.directory.next_posts(&[Post::Lose]);
    world.run().unwrap_err();
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    world.directory.at(move |_, moment| {
        if moment == Moment::Come {
            counted.fetch_add(1, Ordering::Relaxed);
        }
    });
    world.run().unwrap();
    // The look, the operation, and the look at what came of it.
    assert_eq!(count.load(Ordering::Relaxed), 3);
}
