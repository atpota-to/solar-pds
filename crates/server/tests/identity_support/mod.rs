//! Shared by the tests of identities on their way: a store with one account, and the
//! strict PLC directory asked over HTTP, which a test can have be late, lose what it is
//! sent, or do something else meanwhile.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../../store/tests/common/mod.rs"]
pub mod common;
#[path = "../../../store/tests/common/did.rs"]
pub mod did;

use did::{NOW, World, follow};
use solarpds_drisl::Value;
use solarpds_repo::SigningKey;
use solarpds_repo::plc::State;
use solarpds_server::identity::{Place, Settling};
use solarpds_store::Store;
use solarpds_testkit::plc::{Asked, Directory, How};
use std::cell::{Cell, RefCell};
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a test has the directory do with a request.
type Twist = Box<dyn FnMut(&Directory, &Asked) -> How + Send>;

/// A directory whose ways can be changed while it runs.
#[derive(Clone)]
pub struct Plc {
    pub directory: Directory,
    twist: Arc<Mutex<Option<Twist>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Plc {
    pub fn start() -> Plc {
        let twist = Arc::new(Mutex::new(None::<Twist>));
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let (slot, heard) = (twist.clone(), asked.clone());
        let directory = Directory::start_with(move |directory, request| {
            let what = request.path.trim_start_matches('/');
            let what = what.strip_prefix(request.did()).unwrap();
            heard
                .lock()
                .unwrap()
                .push(format!("{} {what}", request.method).trim().to_owned());
            // It is not there while it is asked, so that it can ask the directory itself.
            let Some(mut twist) = slot.lock().unwrap().take() else {
                return How::Usual;
            };
            let how = twist(directory, request);
            slot.lock().unwrap().get_or_insert(twist);
            how
        });
        Plc {
            directory,
            twist,
            asked,
        }
    }

    /// Has it do this with each request from now on.
    pub fn twist(&self, twist: impl FnMut(&Directory, &Asked) -> How + Send + 'static) {
        *self.twist.lock().unwrap() = Some(Box::new(twist));
    }

    /// Has it do what the reference does.
    pub fn usual(&self) {
        *self.twist.lock().unwrap() = None;
    }

    /// What was asked since the last time that this was asked, such as `GET /log` or `POST`.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

/// A store with an account, and the directory.
pub struct Home {
    world: World,
    pub plc: Plc,
    /// The time by the store's clock.
    pub now: Cell<u64>,
    /// What was said.
    pub said: RefCell<Vec<String>>,
    /// How often was waited.
    pub pauses: Cell<usize>,
}

impl Deref for Home {
    type Target = World;

    fn deref(&self) -> &World {
        &self.world
    }
}

impl DerefMut for Home {
    fn deref_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Home {
    fn of(world: World, plc: &Plc) -> Home {
        for op in world.ledger.log(&world.did) {
            plc.directory.take(&world.did, &op);
        }
        Home {
            world,
            plc: plc.clone(),
            now: Cell::new(NOW),
            said: RefCell::default(),
            pauses: Cell::new(0),
        }
    }

    /// The account is active here and the DID names it.
    pub fn new(name: &str) -> Home {
        Home::at(name, &Plc::start())
    }

    /// The same at a directory that there is.
    pub fn at(name: &str, plc: &Plc) -> Home {
        Home::of(World::new(name), plc)
    }

    /// The DID names another server, and no account is here.
    pub fn elsewhere(name: &str, plc: &Plc) -> Home {
        Home::of(World::elsewhere(name), plc)
    }

    /// Does something with what a command has.
    pub fn with<T>(&self, act: impl FnOnce(&Settling<'_>) -> T) -> T {
        self.with_store(Place::Store(&self.world.store), act)
    }

    /// The same with the store somewhere else.
    pub fn with_store<T>(&self, place: Place<'_>, act: impl FnOnce(&Settling<'_>) -> T) -> T {
        act(&Settling {
            place,
            directory: &self.plc.directory.url,
            read: &|url| panic!("{url} was read"),
            now: &|| self.now.get(),
            say: &|line| self.said.borrow_mut().push(line.to_owned()),
            pause: &|_| self.pauses.set(self.pauses.get() + 1),
            until: None,
            answers: None,
        })
    }

    /// The operations of the DID.
    pub fn log(&self) -> Vec<Value> {
        self.plc.directory.log(&self.did)
    }

    /// What the DID is now.
    pub fn state_now(&self) -> State {
        self.plc.directory.state(&self.did)
    }

    /// Somebody else changes the DID.
    pub fn by_others(&self, by: &SigningKey, change: impl FnOnce(&mut State)) {
        let op = next(&self.plc.directory, &self.did, by, change);
        self.plc.directory.take(&self.did, &op);
    }

    /// Lets this much time go by, here and there.
    pub fn go_on(&self, by: Duration) {
        self.plc.directory.ledger().go_on(by);
        self.now
            .set(self.now.get() + u64::try_from(by.as_micros()).unwrap());
    }

    /// Whether an operation is on its way.
    pub fn is_out(&self) -> bool {
        self.before().operation.is_some()
    }

    /// Another process has the store open.
    pub fn beside(&self) -> Store {
        self.world.another()
    }
}

/// An operation after the last one, signed by `by`, that changes this.
pub fn next(
    directory: &Directory,
    did: &str,
    by: &SigningKey,
    change: impl FnOnce(&mut State),
) -> Value {
    let mut state = directory.state(did);
    change(&mut state);
    follow(&directory.log(did), by, &state)
}

/// Names a handle.
pub fn call(state: &mut State, handle: &str) {
    state.also_known_as = vec![format!("at://{handle}")];
}
