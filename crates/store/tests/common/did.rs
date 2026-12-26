//! Shared by the tests of identities on their way: a store with one account, and the
//! strict PLC directory that has its DID.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::common::TempDir;
use solarpds_drisl::{Cid, Key, Value};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_store::{
    Account, Before, By, DOOR_BYTES, Destination, Error, Keys, Operation, RecordWrite, Seen,
    Settled, Signed, Store, Terms, WriteError,
};
use solarpds_testkit::plc::Ledger;
use std::path::PathBuf;

pub const NOW: u64 = 1_800_000_000_000_000;
pub const MINUTE: u64 = 60 * 1_000_000;
pub const HOUR: u64 = 60 * MINUTE;
pub const HERE: &str = "https://pds.example.com";
pub const THERE: &str = "https://new.example.net";
pub const PLC: &str = "https://plc.example.com";
pub const HANDLE: &str = "me.example.org";

/// A key of somebody, by a number.
pub fn a_key(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap()
}

pub fn did_key(key: &SigningKey) -> String {
    key.public().to_did_key()
}

/// A store with an account whose DID names this server, the owner's key first and then the
/// store's as rotation keys.
pub struct World {
    pub dir: TempDir,
    pub store: Store,
    pub ledger: Ledger,
    pub did: String,
    /// The owner's own rotation key, above the store's.
    pub owner: SigningKey,
    /// The store's, as it was when the DID began.
    pub ours: SigningKey,
}

impl World {
    pub fn path(&self) -> PathBuf {
        self.dir.file("s.db")
    }

    /// The account is active here and the DID names it.
    pub fn new(name: &str) -> World {
        let mut world = World::elsewhere(name);
        let keys = Keys::draw().unwrap();
        world.ledger = Ledger::default();
        world.did = begin(
            &mut world.ledger,
            &world.owner,
            &world.ours,
            HERE,
            &keys.signing,
            Some(&keys.kem_public().unwrap()),
        );
        let store = &world.store;
        store
            .create_account_with_kem(&world.did, &keys.signing, &keys.kem, NOW)
            .unwrap();
        let seen = world.seen();
        store
            .set_identity(&world.did, seen.handle.as_deref(), &seen.document, NOW)
            .unwrap();
        world
    }

    /// The DID names another server, with keys of its own, and no account is here. The
    /// other server's rotation key is what `ours` is in the DID.
    pub fn elsewhere(name: &str) -> World {
        let dir = TempDir::new(name);
        let store = Store::open(&dir.file("s.db")).unwrap();
        let (owner, ours) = (a_key(1), store.plc_rotation_key().unwrap());
        let mut ledger = Ledger::default();
        let did = begin(&mut ledger, &owner, &a_key(40), THERE, &a_key(41), None);
        World {
            dir,
            store,
            ledger,
            did,
            owner,
            ours,
        }
    }

    /// Closes the store and opens it again, as another process would.
    pub fn reopen(&mut self) {
        // The one that there is lets go of the file only when it is replaced.
        self.store = Store::open_existing(&self.path()).unwrap();
    }

    pub fn another(&self) -> Store {
        Store::open_existing(&self.path()).unwrap()
    }

    pub fn before(&self) -> Box<Before> {
        self.store.before(&self.did).unwrap()
    }

    pub fn seen(&self) -> Seen {
        see(&self.did, &self.ledger.log(&self.did))
    }

    pub fn state(&self) -> State {
        self.ledger.state(&self.did).unwrap()
    }

    pub fn account(&self) -> Account {
        self.store.account(&self.did).unwrap().unwrap()
    }

    pub fn is_active(&self) -> bool {
        self.store
            .account(&self.did)
            .unwrap()
            .is_some_and(|account| self.store.account_status(&account).unwrap().is_none())
    }

    /// An operation after the last one, signed by `by`, that changes this.
    pub fn next(&self, by: &SigningKey, change: impl FnOnce(&mut State)) -> Value {
        let mut state = self.state();
        change(&mut state);
        follow(&self.ledger.log(&self.did), by, &state)
    }

    /// The same, held against the chain.
    pub fn signed(&self, by: &SigningKey, change: impl FnOnce(&mut State)) -> Signed {
        self.check(&self.next(by, change))
    }

    pub fn check(&self, op: &Value) -> Signed {
        Signed::checked(&self.ledger.log(&self.did), op).unwrap()
    }

    /// Keeps an operation as things stand.
    pub fn keep(&self, new: &Signed, by: By<'_>) -> Result<Box<Operation>, Error> {
        self.store
            .keep(&self.before(), &self.seen(), new, by, PLC, NOW)
    }

    pub fn settle(&self) -> Settled {
        self.settle_by(&self.seen(), false).unwrap()
    }

    pub fn settle_by(&self, seen: &Seen, is_past: bool) -> Result<Settled, Error> {
        self.store.settle(&self.before(), seen, is_past, NOW)
    }

    /// The directory takes what is kept.
    pub fn send(&mut self) {
        let kept = self.before().operation.unwrap();
        self.take(&Value::decode(kept.signed.bytes()).unwrap());
    }

    pub fn take(&mut self, op: &Value) {
        let did = self.did.clone();
        self.ledger.take_good(&did, op);
    }

    /// The operation that takes back the one that is kept: it says what was so before.
    pub fn taken_back(&self, by: &SigningKey) -> Value {
        let kept = self.before().operation.unwrap();
        let log = self.ledger.log(&self.did);
        let after = position(&log, kept.signed.prev());
        let last = position(&log, &kept.followed.links().last().unwrap().cid);
        let was = plc::check_log(&self.did, &log[..=last]).unwrap().unwrap();
        follow(&log[..=after], by, &was)
    }

    /// Opens a door and gives its pass.
    pub fn open(&self, terms: &Terms) -> String {
        let (before, seen) = (self.before(), self.seen());
        let opened = self
            .store
            .open_door(&before, &seen, terms, None, false, NOW)
            .unwrap();
        opened.1.unwrap()
    }

    /// Writes a post, as an app does.
    pub fn post(&self) -> Result<(), WriteError> {
        let record = super::common::record_bytes("a post");
        let write = RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: &format!("n{}", self.account().rev),
            record: &record,
        };
        self.store.write(&self.did, &[write], NOW).map(|_| ())
    }

    /// How many events there are.
    pub fn events(&self) -> usize {
        self.store.events_after(0, 1000).unwrap().len()
    }
}

/// Moves a DID's state to the other server.
pub fn away(state: &mut State) {
    state.services[0].1.endpoint = THERE.into();
    name_key(state, &a_key(50).public());
}

/// Has a state name this signing key.
pub fn name_key(state: &mut State, key: &PublicKey) {
    *state = std::mem::replace(state, empty()).with_method("atproto", key);
}

fn empty() -> State {
    State {
        rotation_keys: Vec::new(),
        verification_methods: Vec::new(),
        also_known_as: Vec::new(),
        services: Vec::new(),
    }
}

/// Has a state name these keys and this server.
pub fn come_here(state: &mut State, signing: &PublicKey, ours: &SigningKey) {
    state.services[0].1.endpoint = HERE.into();
    name_key(state, signing);
    let last = state.rotation_keys.len() - 1;
    state.rotation_keys[last] = did_key(ours);
}

pub fn position(log: &[Value], cid: &Cid) -> usize {
    log.iter()
        .position(|op| plc::cid(op).unwrap() == *cid)
        .unwrap()
}

/// An operation after the last of these.
pub fn follow(log: &[Value], by: &SigningKey, state: &State) -> Value {
    let prev = plc::cid(log.last().unwrap()).unwrap();
    plc::sign(&state.operation(Some(&prev)), by).unwrap()
}

/// The same with another word for what kind it is, as nobody honest makes one.
pub fn of_kind(kind: &str, log: &[Value], by: &SigningKey, state: &State) -> Value {
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let Value::Map(mut op) = state.operation(Some(&prev)) else {
        panic!("no map");
    };
    op.insert(Key("type".into()), Value::Text(kind.into()));
    plc::sign(&Value::Map(op), by).unwrap()
}

pub fn see(did: &str, log: &[Value]) -> Seen {
    Seen::checked(did, log).unwrap().0
}

/// Begins a DID, and gives it.
pub fn begin(
    ledger: &mut Ledger,
    owner: &SigningKey,
    server: &SigningKey,
    at: &str,
    signing: &SigningKey,
    kem: Option<&PublicKey>,
) -> String {
    let rotation = vec![did_key(owner), did_key(server)];
    let mut state = State::new(rotation, &signing.public(), HANDLE, at);
    if let Some(kem) = kem {
        state = state.with_method("atproto_kem", kem);
    }
    let op = plc::sign(&state.operation(None), owner).unwrap();
    let did = plc::did_for_genesis(&op).unwrap();
    ledger.take_good(&did, &op);
    did
}

/// What the owner says of a door in.
pub fn way_in() -> Terms {
    Terms {
        to: None,
        handle: Some(HANDLE.into()),
        directory: PLC.into(),
        recovery_keys: Vec::new(),
        drop_keys: Vec::new(),
        leave_missing_blobs: false,
        replace_posts: false,
        most: DOOR_BYTES,
    }
}

/// And of one out.
pub fn way_out() -> Terms {
    Terms {
        to: Some(Destination {
            address: THERE.into(),
            in_did: THERE.into(),
            server: "did:web:new.example.net".into(),
        }),
        ..way_in()
    }
}
