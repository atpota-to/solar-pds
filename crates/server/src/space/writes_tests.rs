//! Tests of who is told of a write, and of how long the one who wrote waits
//! for that. What is sent to others is made up here: a round of the notifier
//! that looks at what is owed, and takes as long as a test wants.

use super::*;
use crate::oauth::hold;
use crate::oauth_support::TempDir;
use crate::respond::{Config, Grant};
use crate::space::notifier::Notifier;
use crate::space_support::{Person, add, by_members, put_over};
use serde_json::json;
use solarpds_oauth::scope::Permissions;
use solarpds_oauth::tokens::SessionId;
use solarpds_store::Store;
use solarpds_store::space::Owed;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A server with one account, and a notifier whose rounds do as they are
/// told.
struct Here {
    /// The folder.
    _dir: TempDir,
    /// The server.
    app: Arc<Mutex<App>>,
    /// The account.
    ann: Person,
    /// Someone elsewhere, who has a space.
    kay: Person,
    /// What each round found to be owed, as it began.
    rounds: Mutex<Receiver<Vec<String>>>,
    /// Lets one round end.
    go_on: Sender<()>,
    /// The notifier.
    notifier: Notifier,
}

impl Here {
    /// One for the test of this name.
    fn new(name: &str) -> Here {
        let dir = TempDir::new(&format!("writes-{name}"));
        let store = Store::open(&dir.file("s.db")).unwrap();
        let ann = Person::new("ann", "home.test");
        add(&store, &ann);
        let config = Config {
            hostname: "home.test".into(),
        };
        let app = Arc::new(Mutex::new(App::new(store, config).unwrap()));
        let memory = hold(&app).oauth().clone();
        let (began, rounds) = channel();
        let (go_on, may) = channel::<()>();
        let both = Mutex::new((began, may));
        let round = move |office: Office<'_>| {
            // It takes the store, so the store has to be free by now.
            let owed = office.app().store().space_owed(9).unwrap();
            let owed = owed
                .iter()
                .map(|owed| match owed {
                    Owed::Repo { rev, .. } | Owed::Judge { rev, .. } => rev.to_string(),
                    Owed::Listener { .. } => "someone who listens".into(),
                })
                .collect();
            let both = hold(&both);
            both.0.send(owed).unwrap();
            // Until it is told to, or the test is over.
            let _ = both.1.recv();
            None
        };
        let notifier = Notifier::with(app.clone(), memory, Box::new(round));
        Here {
            _dir: dir,
            app,
            ann,
            kay: Person::new("kay", "far.test"),
            rounds: Mutex::new(rounds),
            go_on,
            notifier,
        }
    }

    /// Writes a note at `rkey` in `space`, and says when the write came to
    /// be answered and what was committed.
    fn write(&self, space: &str, rkey: &str) -> (Duration, SpaceCommitted) {
        self.does(space, &[(rkey, true)])
    }

    /// The same for a few notes at once, each of which is written or deleted.
    fn does(&self, space: &str, notes: &[(&str, bool)]) -> (Duration, SpaceCommitted) {
        let memory = hold(&self.app).oauth().clone();
        let office = Office::new(&self.app, &memory, &self.notifier);
        let app = office.app();
        let auth = Auth {
            account: app.store().account(&self.ann.did).unwrap().unwrap(),
            grant: Grant::Oauth {
                session: SessionId::from_bytes([0; 16]),
                scopes: Permissions::new("atproto".into()),
            },
        };
        let writer = Writer {
            office,
            auth: &auth,
            app,
        };
        let space = SpaceRef::new(space).unwrap();
        let made: Vec<(String, Vec<u8>)> = notes
            .iter()
            .map(|(rkey, _)| {
                let value = json!({"$type": "com.example.note", "text": rkey}).to_string();
                let value = solarpds_drisl::from_json(value.as_bytes()).unwrap();
                let mut record = Vec::new();
                assert!(value.encode(&mut record));
                (format!("com.example.note/{rkey}"), record)
            })
            .collect();
        let writes: Vec<SpaceWrite<'_>> = notes
            .iter()
            .zip(&made)
            .map(|((_, is_written), (path, record))| {
                let path = RepoPath::new(path).unwrap();
                match is_written {
                    true => SpaceWrite::Put { path, record },
                    false => SpaceWrite::Delete {
                        path,
                        or_nothing: false,
                    },
                }
            })
            .collect();
        let done = writer.write(space, &writes).unwrap().unwrap();
        let began = Instant::now();
        if let Some(repo) = writer.tell(space, Some(&done)) {
            self.notifier.poke_and_wait(repo, FIRST_WAITS);
        }
        (began.elapsed(), done)
    }

    /// What the next round found, which has to come soon.
    fn round(&self) -> Vec<String> {
        hold(&self.rounds)
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
    }
}

/// Longer than a write takes that waits for nobody, and shorter than one that
/// does.
const SOON: Duration = Duration::from_millis(1500);

#[test]
fn the_first_write_in_anothers_space_waits_until_its_host_was_told() {
    let here = Here::new("first");
    let space = here.kay.space("main");
    std::thread::scope(|scope| {
        let first = scope.spawn(|| here.write(&space, "one"));
        // It is on the disk by the time anybody is told of it.
        let owed = here.round();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!first.is_finished(), "it did not wait");
        here.go_on.send(()).unwrap();
        let (_, done) = first.join().unwrap();
        assert!(done.first && !done.told);
        assert_eq!(owed, [done.rev.to_string()]);
    });
    // Nobody waits after that, though the host is told of each. This round is
    // let go of only once the write is answered.
    let (took, done) = here.write(&space, "two");
    assert!(took < SOON, "{took:?}");
    assert!(!done.first);
    assert_eq!(here.round(), [done.rev.to_string()]);
    here.go_on.send(()).unwrap();
}

/// Somebody who left has a repo there with nothing in it.
#[test]
fn whoever_comes_back_to_a_space_waits_like_one_who_is_new_there() {
    let here = Here::new("back");
    let space = here.kay.space("main");
    let answered = |what: &(dyn Fn() -> SpaceCommitted + Sync)| -> bool {
        std::thread::scope(|scope| {
            let write = scope.spawn(what);
            here.round();
            std::thread::sleep(Duration::from_millis(150));
            let waits = !write.is_finished();
            here.go_on.send(()).unwrap();
            assert_eq!(write.join().unwrap().first, waits);
            waits
        })
    };
    let write = |rkey: &'static str| (rkey, true);
    let delete = |rkey: &'static str| (rkey, false);
    // What is written at once, and whether that waits.
    let steps: [(&[(&str, bool)], bool); 8] = [
        (&[write("one"), delete("one")], false),
        (&[write("one")], true),
        (&[write("two")], false),
        (&[delete("one")], false),
        (&[delete("two")], false),
        (&[write("one"), delete("one")], false),
        (&[write("one"), write("two")], true),
        (&[delete("one"), write("three")], false),
    ];
    for (step, waits) in steps {
        assert_eq!(answered(&|| here.does(&space, step).1), waits, "{step:?}");
    }
}

#[test]
fn a_host_that_does_not_answer_is_waited_for_three_seconds_and_no_longer() {
    let here = Here::new("slow");
    let (took, done) = here.write(&here.kay.space("main"), "one");
    assert!(done.first);
    assert!(took >= FIRST_WAITS, "{took:?}");
    assert!(took < FIRST_WAITS + SOON, "{took:?}");
    here.go_on.send(()).unwrap();
}

#[test]
fn a_write_that_nobody_elsewhere_is_to_hear_of_waits_for_nobody() {
    let here = Here::new("own");
    let space = here.ann.space("own");
    let mut policy = by_members(false, false);
    put_over(&mut policy, json!({"publishPolicy": false}));
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    let policy = solarpds_space::Policy::read(&policy).unwrap();
    {
        let app = hold(&here.app);
        let account = app.store().account(&here.ann.did).unwrap().unwrap();
        app.store()
            .space_create(
                &account,
                SpaceRef::new(&space).unwrap(),
                &policy,
                unix_micros(),
            )
            .unwrap();
    }
    let (took, done) = here.write(&space, "one");
    assert!(done.first && done.told);
    assert!(took < SOON, "{took:?}");
    // Those who listen to the space are told of the step it took.
    assert!(done.step.is_some());
    assert_eq!(here.round(), Vec::<String>::new());
    here.go_on.send(()).unwrap();
}
