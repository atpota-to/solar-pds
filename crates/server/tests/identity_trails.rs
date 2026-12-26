//! Random trails of one account and its DID: the commands that change an identity, run one
//! after the other and one inside another, by the real functions on a real store, against
//! the strict PLC directory. Its answers come late, are lost or come twice. A command is cut
//! off anywhere, and what it was about to send comes later or never. Meanwhile others do
//! things with the DID: the owner with a recovery key and another tool, whoever has a key
//! below ours, a thief who has ours, and the server that it was at before.
//!
//! After each command it is held that
//!
//! - what a command says is so: that the account is active, has moved, has other keys, or
//!   that what was taken back can never land;
//! - the DID names no signing key at this server that this store does not have, unless
//!   somebody undid a change of keys;
//! - what the store keeps no more, and the owner did not let go of, cannot land and take the
//!   account away;
//! - no write that was taken here is lost by an operation that was signed here, unless the
//!   owner was told that it could be.
//!
//! And at the end, once everybody else has stopped and the directory answers, that
//!
//! - a look is enough for an account to take no writes here that is active elsewhere;
//! - the owner gets out of whatever is left by doing what is said: nothing is on its way,
//!   nothing holds the writes back, and the account is active if its DID names it here,
//!   and is not if it does not.
//!
//! A trail that breaks one of these is printed with its seed. `SOLARPDS_TRAIL=<seed>` runs
//! that one alone, and says all that happens on it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod identity_support;

use identity_support::did::{
    HERE, HOUR as HOUR_MICROS, NOW, THERE, World, a_key, did_key, follow, name_key, way_in, way_out,
};
use identity_support::{Plc, call};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{PublicKey, SigningKey};
use solarpds_server::identity::{
    End, Halt, Part, Place, Present, Settling, key_of_ours, to_follow,
};
use solarpds_server::plc_directory;
use solarpds_store::{
    Before, By, Copied, Error, Here, Keys, Order, PowerState, RecordWrite, Seen, Settled, Store,
    Then, WriteError,
};
use solarpds_testkit::Rng;
use solarpds_testkit::plc::{Answer, Asked, Directory, How, Ledger, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How many trails there are, which take some seconds. `SOLARPDS_TRAILS` says another
/// number.
const TRAILS: u64 = 1000;

/// Where the account goes when it leaves by a command of ours, and where a thief or the
/// owner's other tool takes it.
const ELSEWHERE: &str = "https://else.example.org";

/// The rotation keys that others have: the server that the account comes from, the one that
/// it goes to, whoever is below us, and a thief.
const OLD: u8 = 40;
const NEW: u8 = 45;
const LOW: u8 = 60;
const THIEF: u8 = 66;

/// What the commands and everybody else know of beside the store and the directory.
#[derive(Default)]
struct Shared {
    /// The time here, in microseconds since 1970.
    now: u64,
    /// The pass of the door that is open.
    pass: Option<String>,
    /// Operations that somebody has signed and that are not in the directory: a tool, or
    /// the network.
    held: Vec<Value>,
    /// Those that were made by a command here.
    ours: Vec<Cid>,
    /// Those that were let go of, though they can still land.
    let_go: Vec<Cid>,
    /// Every answer that the directory could have given.
    answers: Vec<Vec<Value>>,
    /// Whether something was written since the account was copied last.
    is_written: bool,
    /// Whether the owner was told that something can still come.
    is_told: bool,
    /// Every signing key that the store had.
    had: Vec<String>,
    /// How many runs of `move-out` there were.
    runs: u8,
    /// What happened.
    lines: Vec<String>,
}

/// A command that is cut off here.
struct Cut;

/// Whoever types the commands: what it takes to run one, on a connection of its own.
#[derive(Clone)]
struct Desk {
    path: PathBuf,
    url: String,
    did: String,
    owner: SigningKey,
    /// The rotation key of the store.
    ours: SigningKey,
    shared: Arc<Mutex<Shared>>,
    /// Whether the command has been cut off.
    is_cut: Arc<AtomicBool>,
    /// How many more times the clock may be looked at before it is.
    left: Arc<AtomicU64>,
}

/// What can be typed, or done by a tool at the door.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Look,
    Change(u8),
    NewKeys,
    MoveOut,
    MoveIn,
    Activate,
    Deactivate,
    Close,
    CloseForget,
    CloseChange,
    CloseChangeForget,
    OpenIn,
    OpenOut,
    SignIn,
    Sign,
    Submit,
    Recover,
    GoOn,
    Sleep,
    Wake,
}

/// Those that are typed at random.
const TYPED: [Command; 24] = [
    Command::Look,
    Command::Look,
    Command::Change(1),
    Command::Change(2),
    Command::NewKeys,
    Command::NewKeys,
    Command::MoveOut,
    Command::MoveOut,
    Command::MoveIn,
    Command::Activate,
    Command::Deactivate,
    Command::Close,
    Command::CloseForget,
    Command::CloseChange,
    Command::CloseChangeForget,
    Command::OpenIn,
    Command::OpenOut,
    Command::SignIn,
    Command::Sign,
    Command::Submit,
    Command::Recover,
    Command::GoOn,
    Command::Sleep,
    Command::Wake,
];

/// Those that a second person at the machine would type while another command is at work.
const TAKING_BACK: [Command; 6] = [
    Command::Close,
    Command::CloseForget,
    Command::CloseChange,
    Command::CloseChangeForget,
    Command::GoOn,
    Command::Deactivate,
];

/// What a command said at its end.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Said {
    /// Something that nobody can hold it to.
    Words(String),
    /// The account is active here.
    Active,
    /// It has moved.
    Moved,
    /// The DID is as was asked for.
    Changed,
    /// This operation can never land. Whether the account, which was active before, is so
    /// again, if that was said.
    Closed(Cid, bool),
}

fn words(why: impl ToString) -> Said {
    Said::Words(why.to_string())
}

impl From<Halt> for Said {
    fn from(why: Halt) -> Said {
        words(why)
    }
}

impl From<Error> for Said {
    fn from(why: Error) -> Said {
        words(why)
    }
}

/// The rotation keys with the store's taken out and the new server's in its place.
fn handed_on(keys: &[String], ours: &[SigningKey]) -> Vec<String> {
    let ours: Vec<String> = ours.iter().map(did_key).collect();
    let new = did_key(&a_key(NEW));
    let mut all = Vec::new();
    for key in keys {
        let key = if ours.contains(key) { &new } else { key };
        if !all.contains(key) {
            all.push(key.clone());
        }
    }
    all
}

impl Desk {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap()
    }

    fn open(&self) -> Store {
        Store::open_existing(&self.path).unwrap()
    }

    /// Stops the command here if it has been cut off.
    fn goes_on(&self) {
        let left = self.left.load(Ordering::Relaxed);
        if left == 0 || self.is_cut.load(Ordering::Relaxed) {
            self.is_cut.store(true, Ordering::Relaxed);
            resume_unwind(Box::new(Cut));
        }
        self.left.store(left - 1, Ordering::Relaxed);
    }

    /// Runs a command, and gives what it said unless it was cut off.
    fn run(&self, command: Command) -> Option<Said> {
        let said = catch_unwind(AssertUnwindSafe(|| self.typed(command)));
        let line = match &said {
            Ok(said) => format!("{command:?}: {said:?}"),
            Err(why) if why.is::<Cut>() => format!("{command:?}: is cut off"),
            Err(_) => format!("{command:?}: panics"),
        };
        self.shared().lines.push(line);
        match said {
            Ok(said) => Some(said),
            Err(why) if why.is::<Cut>() => None,
            Err(why) => resume_unwind(why),
        }
    }

    fn typed(&self, command: Command) -> Said {
        let (store, now) = (self.open(), self.shared().now);
        let settling = Settling {
            place: Place::Store(&store),
            directory: &self.url,
            read: &|_| Err("there is no did:web".into()),
            now: &|| {
                self.goes_on();
                now
            },
            say: &|line| {
                self.goes_on();
                self.shared().lines.push(format!("    {line}"));
            },
            pause: &|_| self.goes_on(),
            until: None,
            answers: None,
        };
        let said = self.does(command, &store, &settling, now);
        said.unwrap_or_else(|said| said)
    }

    /// The keys that an account is to have next, and notes that the store had them.
    fn next_keys(&self, store: &Store) -> Result<Keys, Error> {
        let keys = store.next_keys_or_new(&self.did)?;
        self.shared().had.push(did_key(&keys.signing));
        Ok(keys)
    }

    /// Notes an operation that a command has made: it is about to be kept.
    fn made(&self, op: Value) -> Result<Option<Value>, String> {
        self.shared().ours.push(plc::cid(&op).unwrap());
        Ok(Some(op))
    }

    /// The state that the DID has, if it names the account here and has a key of ours.
    fn at_home(store: &Store, now: &Present) -> Result<(State, SigningKey), String> {
        let state = now.state.clone().ok_or("it was ended")?;
        if !now.before.is_named_by(&now.seen) {
            return Err("it names another key: recover".into());
        }
        let key = key_of_ours(store, &state.rotation_keys).map_err(|e| e.to_string())?;
        Ok((state, key.ok_or("it has no key of ours")?))
    }

    fn does(
        &self,
        command: Command,
        store: &Store,
        s: &Settling<'_>,
        now: u64,
    ) -> Result<Said, Said> {
        let did = self.did.as_str();
        match command {
            Command::Look => {
                let look = s.look(did, HERE)?;
                Ok(words(format!("{:?}", look.found)))
            }
            Command::Change(name) => {
                let handle = format!("n{name}.example.org");
                self.said(s.carry_out(did, By::PlcChange, &mut |now| {
                    let (mut state, key) = Desk::at_home(store, now)?;
                    if state.handle() == Some(&handle) {
                        return Ok(None);
                    }
                    call(&mut state, &handle);
                    if let Some(named) = now.before.operation.as_ref().and_then(|there| {
                        let names = there.new_key.as_deref()?;
                        PublicKey::from_did_key(names).ok()
                    }) {
                        name_key(&mut state, &named);
                    }
                    self.made(follow(&now.log, &key, &state))
                }))
            }
            Command::NewKeys => {
                s.ready(did).or_else(|why| match why {
                    Halt::Store(Error::OnItsWay(_)) => s.seen(did),
                    why => Err(why),
                })?;
                let keys = self.next_keys(store)?;
                self.said(s.carry_out(did, By::PlcChange, &mut |now| {
                    if now.before.signing_key() == Some(did_key(&keys.signing)) {
                        return Ok(None);
                    }
                    let (mut state, key) = Desk::at_home(store, now)?;
                    name_key(&mut state, &keys.signing.public());
                    self.made(follow(&now.log, &key, &state))
                }))
            }
            Command::MoveOut => self.moves_out(store, s, now),
            Command::MoveIn | Command::Submit => {
                self.comes_in(store, now)?;
                let by = match command {
                    Command::MoveIn => By::MoveIn,
                    _ => By::LetIn,
                };
                let mut signed = None;
                let end = s.carry_out(did, by, &mut |now| {
                    if now.before.account == Here::Active {
                        return Ok(None);
                    }
                    // What was signed before is brought again.
                    if let Some(kept) = now.kept_by(by.maker()) {
                        return Ok(Some(kept));
                    }
                    if signed.is_none() {
                        signed = Some(self.old_server_signs(store, now)?);
                    }
                    Ok(signed.clone())
                });
                self.said(end)
            }
            Command::Activate => {
                let now_there = match s.ready(did) {
                    Err(Halt::Store(Error::OnItsWay(maker))) if maker.then() == Then::Arrive => {
                        return self.said(s.go_on(did));
                    }
                    found => found?,
                };
                Desk::at_home(store, &now_there).map_err(words)?;
                if now_there.seen.chain.server() != Some(HERE) {
                    return Err(words("it names another address"));
                }
                store.take_up(&now_there.before, &now_there.seen, now)?;
                Ok(Said::Active)
            }
            Command::Deactivate => {
                store.deactivate(did, now)?;
                Ok(words("inactive"))
            }
            Command::Close => self.said(s.take_back(did, false, None, false)),
            Command::CloseForget => self.said(s.take_back(did, false, None, true)),
            Command::CloseChange => self.said(s.take_back(did, true, None, false)),
            Command::CloseChangeForget => self.said(s.take_back(did, true, None, true)),
            Command::OpenIn | Command::OpenOut => {
                let there = match s.ready(did) {
                    Err(Halt::Store(Error::OnItsWay(_))) => s.seen(did)?,
                    found => found?,
                };
                let mut terms = match command {
                    Command::OpenIn => way_in(),
                    _ => way_out(),
                };
                terms.directory.clone_from(&self.url);
                terms.handle = None;
                let is_home = there.before.is_named_by(&there.seen);
                if terms.to.is_some() && !is_home && there.before.operation.is_none() {
                    return Err(words("it is not here"));
                }
                if terms.to.is_none() && there.before.account == Here::Active {
                    return Err(words("it is here already"));
                }
                let opened =
                    store.open_door(&there.before, &there.seen, &terms, None, true, now)?;
                self.shared().pass = opened.1;
                Ok(words("open"))
            }
            // The tool signs in at the door out, and copies everything.
            Command::SignIn => {
                let pass = self.shared().pass.clone().ok_or(words("no pass"))?;
                let entered = store.enter_door(did, &pass, now)?;
                if !entered.is_some_and(|(door, _)| door.is_out()) {
                    return Err(words("no such door"));
                }
                self.shared().is_written = false;
                Ok(words("copied"))
            }
            // And asks for a signature.
            Command::Sign => {
                let door = store.door(did, now)?;
                if !door.is_some_and(|door| door.is_out() && door.signed_in.is_some()) {
                    return Err(words("no such door"));
                }
                let code = store.new_door_code(did, now)?;
                let there = match s.ready(did) {
                    Err(Halt::Store(Error::OnItsWay(solarpds_store::Maker::LetOut))) => {
                        return Ok(words("the same bytes again"));
                    }
                    found => found?,
                };
                let (mut state, key) = Desk::at_home(store, &there).map_err(words)?;
                self.leaves(store, &mut state)?;
                let op = follow(&there.log, &key, &state);
                self.made(op.clone()).map_err(words)?;
                s.keep(&there, &op, By::LetOut(&code))?;
                self.shared().held.push(op);
                Ok(words("signed"))
            }
            Command::Recover => self.recovers(store, s),
            Command::GoOn => self.said(s.go_on(did)),
            Command::Sleep => {
                store.set_power(PowerState::WindingDown, None, now)?;
                Ok(words("asleep"))
            }
            Command::Wake => {
                if s.look(did, HERE).is_err() {
                    self.shared().is_told = true;
                }
                self.goes_on();
                store.set_power(PowerState::Awake, None, now)?;
                self.goes_on();
                s.settle(did)?;
                Ok(words("awake"))
            }
        }
    }

    /// Has a state name the new server.
    fn leaves(&self, store: &Store, state: &mut State) -> Result<(), Error> {
        state.services[0].1.endpoint = THERE.into();
        name_key(state, &a_key(50).public());
        state.rotation_keys = handed_on(&state.rotation_keys, &store.plc_rotation_keys()?);
        Ok(())
    }

    fn moves_out(&self, store: &Store, s: &Settling<'_>, now: u64) -> Result<Said, Said> {
        let did = self.did.as_str();
        match s.ready(did) {
            // It goes on with it below.
            Err(Halt::Store(Error::OnItsWay(solarpds_store::Maker::MoveOut))) => {
                return self.said(s.go_on(did));
            }
            Err(why) => return Err(why.into()),
            Ok(there) if !there.before.is_named_by(&there.seen) => {
                return match there.before.account {
                    Here::Inactive(_) => Ok(Said::Moved),
                    _ => Err(words("it is not here")),
                };
            }
            Ok(_) => {}
        }
        let run = {
            let mut shared = self.shared();
            shared.runs += 1;
            [shared.runs; 16]
        };
        store.hold_writes(did, &run, false, now)?;
        self.goes_on();
        let account = store.account(did)?.ok_or(Error::NoSuchAccount)?;
        self.shared().is_written = false;
        let copied = Copied {
            run,
            commit: account.commit,
            preferences: None,
        };
        let mut made = None;
        let end = s.carry_out(did, By::MoveOut(&copied), &mut |now| {
            if let Some(kept) = now.kept_by(solarpds_store::Maker::MoveOut) {
                return Ok(Some(kept));
            }
            let (mut state, key) = Desk::at_home(store, now)?;
            self.leaves(store, &mut state).map_err(|e| e.to_string())?;
            let op = self.made(follow(&now.log, &key, &state));
            made = op.iter().flatten().next().and_then(plc::cid);
            op
        });
        match (end, made) {
            // That is said only of one that can never land, and then all is as before.
            (Ok(End::Refused(_)), Some(cid)) => Ok(Said::Closed(cid, true)),
            (end, _) => self.said(end),
        }
    }

    /// Makes the account here, inactive and with keys, if there is none yet.
    fn comes_in(&self, store: &Store, now: u64) -> Result<(), Said> {
        let before = store.before(&self.did)?;
        if before.account == Here::Active || before.operation.is_some() || before.signing.is_some()
        {
            return Ok(());
        }
        let keys = self.next_keys(store)?;
        store
            .create_account_with_kem(&self.did, &keys.signing, &keys.kem, now)
            .map_err(words)?;
        store.deactivate(&self.did, now)?;
        Ok(())
    }

    /// The server that the DID names signs an operation that brings it here. It keeps it.
    fn old_server_signs(&self, store: &Store, now: &Present) -> Result<Value, String> {
        let mut state = now.state.clone().ok_or("it was ended")?;
        let is_there = |key: &SigningKey| state.rotation_keys.contains(&did_key(key));
        let key = [OLD, NEW].map(a_key).into_iter().find(is_there);
        let key = key.ok_or("the old server has no key")?;
        if state.pds() == Some(HERE) {
            return Err("it is here".into());
        }
        let signing = now.before.signing.clone().ok_or("no keys here")?;
        state.services[0].1.endpoint = HERE.into();
        name_key(&mut state, &signing);
        let ours = did_key(&store.plc_rotation_key().map_err(|e| e.to_string())?);
        state.rotation_keys.retain(|named| *named != ours);
        for named in &mut state.rotation_keys {
            if *named == did_key(&key) {
                named.clone_from(&ours);
            }
        }
        let op = follow(&now.log, &key, &state);
        self.shared().held.push(op.clone());
        self.made(op).map(Option::unwrap)
    }

    /// `recover` with the owner's key.
    fn recovers(&self, store: &Store, s: &Settling<'_>) -> Result<Said, Said> {
        let did = self.did.as_str();
        let before = store.before(did)?;
        if before.account == Here::No {
            return Err(words("no repo is here"));
        }
        let seen = s.seen(did)?;
        if seen.before.is_named_by(&seen.seen) && seen.before.operation.is_none() {
            return Err(words("there is nothing to recover: activate"));
        }
        // What is on its way may name the keys that wait. An account that was taken gets
        // new ones too.
        let keys = self.next_keys(store)?;
        let ours = store.plc_rotation_key()?;
        let kem = keys.kem_public().ok_or(words("no key for spaces"))?;
        let rotation = [did_key(&self.owner), did_key(&ours)];
        let part = Part {
            address: HERE,
            signing: &keys.signing.public(),
            spaces: Some(&kem),
            rotation: &rotation,
            handle: None,
        };
        self.said(s.carry_out(did, By::Recover, &mut |now| {
            if now.before.signing_key() == Some(did_key(&keys.signing))
                && now.before.is_named_by(&now.seen)
            {
                return Ok(None);
            }
            let ages = plc_directory::ages(&now.directory, did, None)?;
            let there = now.before.operation.as_ref();
            let not_after = there.map(|there| there.signed.prev());
            let links = now.seen.chain.links();
            let key = did_key(&self.owner);
            let found = to_follow(&now.log, links, &ages, &key, not_after);
            let after = found.ok_or("there is none to follow")?.after;
            let log = &now.log[..=after];
            let was = plc::check_log(did, log).unwrap().unwrap();
            self.made(follow(log, &self.owner, &part.put_in(&was)))
        }))
    }

    /// What a command says at its end.
    fn said(&self, end: Result<End, Halt>) -> Result<Said, Said> {
        Ok(match end? {
            End::Settled(ending) => {
                let (kept, now) = (&ending.operation, &ending.now);
                match ending.settled {
                    Settled::Landed(_) => match kept.maker.then() {
                        Then::Arrive => Said::Active,
                        Then::Leave => Said::Moved,
                        Then::Change => Said::Changed,
                    },
                    Settled::Dead { is_active_again } => {
                        let is_back = is_active_again
                            || kept.maker.then() != Then::Leave
                            || !kept.was_active
                            || !now.before.is_named_by(&now.seen);
                        Said::Closed(*kept.signed.cid(), is_back)
                    }
                    other => words(format!("{other:?}")),
                }
            }
            End::LetGo(maker) => {
                // An arrival is somebody else's to send, and that is said as well.
                let mut shared = self.shared();
                shared.is_told = true;
                shared.let_go = shared.ours.clone();
                words(format!("let go of what {} made", maker.name()))
            }
            other => words(format!("{other:?}")),
        })
    }

    /// The directory can give what it has now again, once it has something else.
    fn notes_answer(&self, directory: &Directory) {
        let log = directory.log(&self.did);
        let mut shared = self.shared();
        if shared.answers.last() != Some(&log) {
            shared.answers.push(log);
        }
    }

    /// Somebody else has a turn. `true` if the directory takes what they sent.
    fn others(&self, other: Other, directory: &Directory, rng: &mut Rng) -> bool {
        let did = self.did.clone();
        let log = directory.log(&did);
        let state = |at: usize| plc::check_log(&did, &log[..=at]).unwrap();
        let last = log.len() - 1;
        let some = match rng.chance(1, 2) {
            true => last.saturating_sub(1),
            false => rng.index(log.len()),
        };
        let (owner, low, ours) = (&self.owner, a_key(LOW), &self.ours);
        let away = |mut state: State, n: u8| {
            state.services[0].1.endpoint = ELSEWHERE.into();
            name_key(&mut state, &a_key(n).public());
            state
        };
        let op = match other {
            Other::SendsHeld => {
                let mut shared = self.shared();
                if shared.held.is_empty() {
                    return false;
                }
                let which = rng.index(shared.held.len());
                Some(shared.held.swap_remove(which))
            }
            Other::OwnerMoves => {
                state(some).map(|state| follow(&log[..=some], owner, &away(state, 51)))
            }
            Other::OwnerUndoes => state(some).map(|mut state| {
                call(&mut state, "undone.example.org");
                follow(&log[..=some], owner, &state)
            }),
            Other::OwnerNames | Other::LowNames => state(last).map(|mut state| {
                call(&mut state, "named.example.org");
                let by = match other {
                    Other::OwnerNames => owner,
                    _ => &low,
                };
                follow(&log, by, &state)
            }),
            Other::LowMoves => state(last).map(|state| follow(&log, &low, &away(state, 53))),
            Other::Thief => state(last).map(|state| {
                let mut state = away(state, 52);
                state.rotation_keys = vec![did_key(&a_key(THIEF))];
                follow(&log, ours, &state)
            }),
            Other::ThiefEnds => state(last).map(|_| {
                let prev = plc::cid(&log[last]).unwrap();
                plc::sign(&plc::tombstone(&prev), ours).unwrap()
            }),
            // The server that it was at has a key above ours there, if it left it in.
            Other::OldCallsBack => state(some)
                .filter(|state| state.pds() != Some(HERE))
                .map(|state| follow(&log[..=some], &a_key(OLD), &state)),
            Other::AnHour => return self.goes_by(1, directory),
            Other::ThreeDays => return self.goes_by(74, directory),
        };
        let Some(op) = op else { return false };
        let is_taken = directory.ledger().take(&did, &op).is_ok();
        let mut shared = self.shared();
        shared.lines.push(format!("{other:?}: {is_taken}"));
        drop(shared);
        self.notes_answer(directory);
        is_taken
    }

    /// Time goes by, here and there.
    fn goes_by(&self, hours: u64, directory: &Directory) -> bool {
        let by = Duration::from_secs(hours * 3600 + 60);
        directory.ledger().go_on(by);
        let mut shared = self.shared();
        shared.now += hours * HOUR_MICROS + 60_000_000;
        shared.lines.push(format!("{hours} hours go by"));
        true
    }

    /// An app writes a post. `false` if it is told that it cannot.
    fn writes(&self) -> bool {
        let (store, now) = (self.open(), self.shared().now);
        let Some(account) = store.account(&self.did).unwrap() else {
            return false;
        };
        // A server asks this at its head.
        if store.account_status(&account).unwrap().is_some() {
            return false;
        }
        let record = identity_support::common::record_bytes("a post");
        let write = RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: &format!("n{}", account.rev),
            record: &record,
        };
        match store.write(&self.did, &[write], now) {
            Ok(_) => true,
            Err(WriteError::Store(Error::NoWrites(_) | Error::WritesClosed)) => false,
            Err(other) => panic!("{other:?}"),
        }
    }
}

/// How the directory and the power behave while a command runs.
#[derive(Debug, Clone, Copy)]
struct Mood {
    /// How often it gives an answer from before, once it has answered `after` times.
    late: u64,
    /// What becomes of the first operation that is sent.
    post: Post,
    /// The request at which the command is cut off, and whether that one is done.
    cut: Option<(u64, bool)>,
    /// The request at which something else is done from its beginning to its end.
    beside: Option<(u64, Beside)>,
    after: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Post {
    Usual,
    /// It is done, and there is no answer.
    Lost,
    /// It is not done yet, and there is no answer.
    OnTheWire,
    /// It is not done at all, and there is no answer.
    Gone,
    /// Something between sends it twice.
    Twice,
    /// It says no, and does nothing.
    Refused,
    /// It says no, and does it later.
    RefusedAndLate,
    /// It says no to all of them.
    AllRefused,
}

/// What is done while a command waits for an answer.
#[derive(Debug, Clone, Copy)]
enum Beside {
    /// Another command, and after how many looks at the clock it is cut off.
    Command(Command, u64),
    /// Somebody else has a turn.
    Other(Other),
}

impl Mood {
    const GOOD: Mood = Mood {
        late: 0,
        post: Post::Usual,
        cut: None,
        beside: None,
        after: 0,
    };

    /// Any, with this beside if there is to be something.
    fn random(rng: &mut Rng, beside: Beside) -> Mood {
        let mut mood = Mood::GOOD;
        if rng.chance(1, 4) {
            mood.late = 1 + rng.below(7);
            mood.after = rng.below(3);
        }
        if rng.chance(1, 2) {
            mood.post = [
                Post::Lost,
                Post::OnTheWire,
                Post::OnTheWire,
                Post::Gone,
                Post::Twice,
                Post::Refused,
                Post::RefusedAndLate,
                Post::AllRefused,
            ][rng.index(8)];
        }
        if rng.chance(1, 5) {
            mood.cut = Some((rng.below(4), rng.chance(1, 2)));
        }
        if rng.chance(1, 3) {
            mood.beside = Some((rng.below(4), beside));
        }
        mood
    }
}

/// Somebody else who does something with the DID.
#[derive(Debug, Clone, Copy)]
enum Other {
    /// Somebody sends what they have.
    SendsHeld,
    OwnerMoves,
    OwnerUndoes,
    OwnerNames,
    LowNames,
    LowMoves,
    Thief,
    ThiefEnds,
    OldCallsBack,
    AnHour,
    ThreeDays,
}

/// What stands in the way of an operation that is on its way, and the time that decides
/// what becomes of it then.
const IN_THE_WAY: [Other; 4] = [
    Other::LowNames,
    Other::LowMoves,
    Other::OwnerUndoes,
    Other::ThreeDays,
];

const OTHERS: [Other; 10] = [
    Other::OwnerMoves,
    Other::OwnerUndoes,
    Other::OwnerNames,
    Other::LowNames,
    Other::LowMoves,
    Other::Thief,
    Other::ThiefEnds,
    Other::OldCallsBack,
    Other::AnHour,
    Other::ThreeDays,
];

/// How a trail begins.
struct Beginning {
    path: PathBuf,
    did: String,
    log: Vec<Value>,
    ours: SigningKey,
}

/// One trail.
struct Trail {
    desk: Desk,
    plc: Plc,
    rng: Rng,
    dir: PathBuf,
    counts: BTreeMap<String, usize>,
    /// The store as whoever judges it sees it.
    store: Store,
    /// What the DID was when that was asked last, and the operations that say so.
    there: RefCell<(Vec<Value>, Rc<There>)>,
}

/// What a DID is.
struct There {
    seen: Seen,
    state: Option<State>,
}

impl There {
    fn of(did: &str, log: &[Value]) -> Rc<There> {
        let (seen, state) = Seen::checked(did, log).unwrap();
        Rc::new(There { seen, state })
    }

    /// The signing key that it names.
    fn key(&self) -> Option<String> {
        self.state.as_ref()?.signing_key().map(str::to_owned)
    }

    fn is_here(&self) -> bool {
        self.state.as_ref().and_then(State::pds) == Some(HERE)
    }
}

type Broken = Result<(), String>;

fn breaks(letter: char, what: impl std::fmt::Display) -> Broken {
    Err(format!("({letter}) {what}"))
}

impl Trail {
    fn new(seed: u64, from: &Beginning, plc: &Plc, base: &Path) -> Trail {
        let dir = base.join(format!("{seed}"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.db");
        std::fs::copy(&from.path, &path).unwrap();
        plc.usual();
        let mut ledger = Ledger::default();
        for op in &from.log {
            // They are from long ago.
            ledger.take_good(&from.did, op);
            ledger.go_on(Duration::from_secs(100 * 3600));
        }
        *plc.directory.ledger() = ledger;
        let store = Store::open_existing(&path).unwrap();
        let had = store.before(&from.did);
        let shared = Shared {
            now: NOW,
            answers: vec![from.log.clone()],
            had: had.unwrap().signing_key().into_iter().collect(),
            ..Shared::default()
        };
        Trail {
            desk: Desk {
                path,
                url: plc.directory.url.clone(),
                did: from.did.clone(),
                owner: a_key(1),
                ours: from.ours.clone(),
                shared: Arc::new(Mutex::new(shared)),
                is_cut: Arc::default(),
                left: Arc::new(AtomicU64::new(1000)),
            },
            plc: plc.clone(),
            rng: Rng::new(seed),
            dir,
            counts: BTreeMap::new(),
            store,
            there: RefCell::new((from.log.clone(), There::of(&from.did, &from.log))),
        }
    }

    fn count(&mut self, what: impl Into<String>) {
        *self.counts.entry(what.into()).or_default() += 1;
    }

    fn log(&self) -> Vec<Value> {
        self.plc.directory.log(&self.desk.did)
    }

    /// What the DID is now.
    fn there(&self) -> Rc<There> {
        let log = self.log();
        let mut there = self.there.borrow_mut();
        if there.0 != log {
            *there = (log.clone(), There::of(&self.desk.did, &log));
        }
        there.1.clone()
    }

    /// What there is here.
    fn before(&self) -> Box<Before> {
        self.store.before(&self.desk.did).unwrap()
    }

    /// A command that has something to do as things are, for the most part.
    fn picks(&mut self) -> Command {
        let (before, now) = (self.before(), self.desk.shared().now);
        let there = self.there();
        let is_home = before.is_named_by(&there.seen);
        let is_out = self.store.door(&self.desk.did, now).unwrap();
        let is_out = is_out.map(|door| door.is_out());
        let some: &[Command] = match (&before.operation, is_out) {
            _ if self.rng.chance(1, 3) => &TYPED,
            _ if self.store.power().unwrap().state != PowerState::Awake => &[Command::Wake],
            (Some(kept), _) if kept.maker.then() == Then::Change => &[
                Command::GoOn,
                Command::Change(1),
                Command::NewKeys,
                Command::CloseChange,
            ],
            (Some(_), _) => &[
                Command::GoOn,
                Command::Close,
                Command::CloseForget,
                Command::Look,
                Command::Recover,
            ],
            (None, Some(true)) => &[Command::SignIn, Command::Sign, Command::Sign],
            (None, Some(false)) => &[Command::Submit, Command::Submit, Command::Close],
            (None, None) if is_home => &[
                Command::Change(1),
                Command::Change(2),
                Command::NewKeys,
                Command::MoveOut,
                Command::OpenOut,
                Command::Activate,
            ],
            _ => &[
                Command::MoveIn,
                Command::OpenIn,
                Command::Recover,
                Command::Deactivate,
            ],
        };
        some[self.rng.index(some.len())]
    }

    /// Somebody else, who has something to do as things are, for the most part.
    fn picks_other(&mut self) -> Other {
        let has_some = !self.desk.shared().held.is_empty();
        let is_out = self.before().operation.is_some();
        match self.rng.below(4) {
            0..=1 if has_some => Other::SendsHeld,
            1 | 2 if is_out => IN_THE_WAY[self.rng.index(IN_THE_WAY.len())],
            _ => OTHERS[self.rng.index(OTHERS.len())],
        }
    }

    /// What is done while this command waits: the same once more, somebody who takes it
    /// back, any other, or something that is not done from here.
    fn picks_beside(&mut self, command: Command) -> Beside {
        let command = match self.rng.below(4) {
            0 => command,
            1 => TAKING_BACK[self.rng.index(TAKING_BACK.len())],
            2 => self.picks(),
            _ => return Beside::Other(self.picks_other()),
        };
        let is_cut = self.rng.chance(1, 4);
        Beside::Command(command, if is_cut { self.rng.below(8) } else { 1000 })
    }

    /// Has the directory behave so from now on.
    fn behave(&self, mood: Mood) {
        let (desk, shared) = (self.desk.clone(), self.desk.shared.clone());
        let mut rng = Rng::new(self.rng.clone().next_u64());
        let mut others = rng.clone();
        let (mut requests, mut gets, mut late, mut posts) = (0, 0, mood.late, 0);
        self.plc.twist(move |directory, asked| {
            let mut how = |directory: &Directory, asked: &Asked| {
                if asked.path.ends_with("/log") {
                    gets += 1;
                    if gets > mood.after && late > 0 {
                        late -= 1;
                        let answers = &shared.lock().unwrap().answers;
                        let old = &answers[rng.index(answers.len())];
                        return How::Says(Answer::json(200, json(&Value::Array(old.clone()))));
                    }
                }
                if !asked.is_post() {
                    return How::Usual;
                }
                posts += 1;
                if posts > 1 && mood.post != Post::AllRefused {
                    return How::Usual;
                }
                let no = || How::Says(Answer::refusal(400, "Too many operations"));
                match mood.post {
                    Post::Usual => How::Usual,
                    Post::Lost => How::DoesAndSays(Answer::timeout()),
                    Post::OnTheWire | Post::RefusedAndLate => {
                        shared.lock().unwrap().held.push(asked.op());
                        match mood.post {
                            Post::OnTheWire => How::HangsUp,
                            _ => no(),
                        }
                    }
                    Post::Gone => How::HangsUp,
                    Post::Twice => {
                        let mut ledger = directory.ledger();
                        ledger.answer("POST", &asked.path, &asked.body);
                        How::Usual
                    }
                    Post::Refused | Post::AllRefused => no(),
                }
            };
            if desk.is_cut.load(Ordering::Relaxed) {
                return How::HangsUp;
            }
            if let Some((at, beside)) = mood.beside
                && at == requests
            {
                desk.shared().lines.push("  meanwhile".into());
                match beside {
                    Beside::Other(other) => {
                        desk.others(other, directory, &mut others);
                    }
                    Beside::Command(command, left) => {
                        let beside = Desk {
                            is_cut: Arc::default(),
                            left: Arc::new(AtomicU64::new(left)),
                            ..desk.clone()
                        };
                        beside.run(command);
                    }
                }
                desk.shared().lines.push("  until here".into());
            }
            let said = match mood.cut {
                Some((at, is_done)) if at == requests => {
                    desk.is_cut.store(true, Ordering::Relaxed);
                    match is_done {
                        true => how(directory, asked),
                        false => How::HangsUp,
                    }
                }
                _ => how(directory, asked),
            };
            requests += 1;
            let line = format!("    {} {}: {}", asked.method, asked.path, briefly(&said));
            desk.shared().lines.push(line);
            said
        });
    }

    /// Types a command while the directory behaves so.
    fn types(&mut self, command: Command, mood: Mood) -> Option<Said> {
        self.desk.is_cut.store(false, Ordering::Relaxed);
        self.desk.left.store(1000, Ordering::Relaxed);
        self.behave(mood);
        let said = self.desk.run(command);
        self.plc.usual();
        self.desk.notes_answer(&self.plc.directory);
        said
    }

    /// Somebody else has a turn.
    fn others(&mut self, other: Other) {
        if self.desk.others(other, &self.plc.directory, &mut self.rng) {
            self.count(format!("{other:?}"));
        }
    }

    /// Whether what the store knows of the DID is what it is.
    fn is_current(&self) -> bool {
        let known = self.store.known(&self.desk.did).unwrap().chain;
        known.is_some_and(|known| known.order(&self.there().seen.chain) == Order::Same)
    }

    /// Whether the account has been taken away from here by an operation that was made here,
    /// and nobody else has done anything since.
    fn is_moved_by_us(&self) -> bool {
        let log = self.log();
        let is_here = |op: &Value| plc::state_of(op).is_ok_and(|state| state.pds() == Some(HERE));
        let Some(last) = log.iter().rposition(is_here) else {
            return false;
        };
        let ours = &self.desk.shared().ours;
        let mut since = log[last + 1..].iter();
        last + 1 < log.len() && since.all(|op| ours.contains(&plc::cid(op).unwrap()))
    }

    /// An app writes, if it is let.
    fn writes(&mut self) {
        let is_taken = self.desk.writes();
        let mut shared = self.desk.shared();
        shared.lines.push(format!("an app writes: {is_taken}"));
        shared.is_written |= is_taken;
        drop(shared);
        if is_taken {
            self.count("writes");
        }
    }

    /// What has to be so at any time.
    fn holds(&self) -> Broken {
        let before = self.before();
        let next = self.store.next_keys(&self.desk.did).unwrap();
        let next = next.map(|keys| did_key(&keys.signing));
        let here: Vec<String> = before.signing_key().into_iter().chain(next).collect();
        let mut shared = self.desk.shared();
        for key in &here {
            if !shared.had.contains(key) {
                shared.had.push(key.clone());
            }
        }
        let there = self.there();
        if there.is_here() {
            let named = there.key().unwrap();
            let is_undone = self
                .plc
                .directory
                .ledger()
                .audit(&self.desk.did)
                .any(|taken| taken.nullified);
            if !here.contains(&named) && !(is_undone && shared.had.contains(&named)) {
                return breaks(
                    'c',
                    "the DID names a signing key that the store does not have",
                );
            }
        }
        let is_lost = shared.is_written && !shared.is_told;
        let mut held = shared.held.clone();
        held.retain(|op| {
            let cid = plc::cid(op).unwrap();
            shared.ours.contains(&cid) && !shared.let_go.contains(&cid)
        });
        drop(shared);
        if held.iter().any(|op| self.can_hurt(&before, &here, op)) {
            return breaks('f', "what is not kept any more can still land");
        }
        if is_lost && self.is_moved_by_us() {
            return breaks(
                'd',
                "a write that was taken here is lost, and nobody was told",
            );
        }
        Ok(())
    }

    /// Whether an operation that was made here, and that somebody has, can still land and
    /// would do harm then, though the store has forgotten it: it has the account leave, or
    /// names a signing key that is not here.
    ///
    /// One that names a key from before is let through if it undoes what somebody else did.
    /// Such a change was refused and yet kept by the directory, or lost on its way, and gave
    /// its place to another that follows what the others did. If it comes within 72 hours of
    /// that after all, the DID is as if they had undone a change of keys, and `recover` has it
    /// back.
    fn can_hurt(&self, before: &Before, here: &[String], op: &Value) -> bool {
        let did = &self.desk.did;
        let mut ledger = self.plc.directory.ledger().clone();
        if let Some(kept) = &before.operation {
            if Some(*kept.signed.cid()) == plc::cid(op) {
                return false;
            }
            // Another has taken its place, and is what will be.
            let kept = Value::decode(kept.signed.bytes()).unwrap();
            let _ = ledger.take(did, &kept);
        }
        let log = ledger.log(did);
        let is_there = |there: &Value| plc::cid(there) == plc::cid(op);
        if ledger.audit(did).any(|taken| is_there(&taken.op)) || ledger.take(did, op).is_err() {
            return false;
        }
        let state = plc::state_of(op).unwrap();
        if state.pds() != Some(HERE) {
            return true;
        }
        let named = state.signing_key().unwrap().to_owned();
        let undone = log.get(ledger.log(did).len() - 1).and_then(plc::cid);
        let shared = self.desk.shared();
        let is_by_others = undone.is_some_and(|cid| !shared.ours.contains(&cid));
        !here.contains(&named) && !(is_by_others && shared.had.contains(&named))
    }

    /// What a command has said is so.
    fn is_so(&mut self, said: &Said) -> Broken {
        let (did, before) = (self.desk.did.clone(), self.before());
        let is_active = before.account == Here::Active;
        let there = self.there();
        let is_named = before.is_named_by(&there.seen);
        let is_current = self.is_current();
        match said {
            Said::Words(_) => {}
            Said::Active if is_current && !(is_active && is_named) => {
                return breaks('f', "it says active, and it is not so");
            }
            Said::Moved if is_active && is_current && !is_named => {
                return breaks('f', "it says moved, and the account is active here");
            }
            Said::Changed if is_current && !is_named => {
                return breaks('f', "it says changed, and the DID names another key");
            }
            Said::Closed(cid, is_back) => {
                let mut ledger = self.plc.directory.ledger().clone();
                let ops: Vec<Value> = self.desk.shared().held.clone();
                let is_it = |op: &&Value| plc::cid(op).as_ref() == Some(cid);
                if let Some(op) = ops.iter().find(is_it)
                    && ledger.take(&did, op).is_ok()
                {
                    return breaks('f', "it says closed, and the operation can still land");
                }
                let mut links = there.seen.chain.links().iter();
                if links.any(|link| link.cid == *cid) {
                    return breaks('f', "it says closed, and the operation has landed");
                }
                if !is_back {
                    return breaks('f', "it says closed, and the account is not active again");
                }
            }
            _ => {}
        }
        if is_current && is_active && is_named && before.operation.is_none() {
            let now = self.desk.shared().now;
            let no = self.store.no_writes(&did, now).unwrap();
            if no.is_some_and(|no| no.why == solarpds_store::Why::Elsewhere) {
                return breaks(
                    'f',
                    "the DID names the account's key, and it takes no writes",
                );
            }
        }
        Ok(())
    }

    /// One thing after the other.
    fn walk(&mut self) -> Broken {
        for _ in 0..3 + self.rng.below(8) {
            // More is done by others while something is on its way.
            let is_out = self.before().operation.is_some();
            let said = match self.rng.below(10) {
                0 | 1 => {
                    let other = self.picks_other();
                    self.others(other);
                    None
                }
                2 => {
                    self.writes();
                    None
                }
                3..=5 if is_out => {
                    let other = self.picks_other();
                    self.others(other);
                    None
                }
                _ => {
                    let command = self.picks();
                    let beside = self.picks_beside(command);
                    let mood = Mood::random(&mut self.rng, beside);
                    let said = self.types(command, mood);
                    let how = match &said {
                        None => "cut",
                        Some(Said::Words(_)) => "words",
                        Some(Said::Active) => "Active",
                        Some(Said::Moved) => "Moved",
                        Some(Said::Changed) => "Changed",
                        Some(Said::Closed(..)) => "Closed",
                    };
                    self.count(how);
                    if how != "words" {
                        self.count(format!("{command:?}: {how}"));
                    }
                    said
                }
            };
            self.holds()?;
            if let Some(said) = said {
                self.is_so(&said)?;
            }
        }
        self.ends()
    }

    /// Whether all is as it should be: nothing is on its way, no door is open, and the
    /// account is active if its DID names it here, and else is not.
    fn is_good(&self) -> bool {
        let store = &self.store;
        let (did, now) = (&self.desk.did, self.desk.shared().now);
        let (before, there) = (self.before(), self.there());
        if before.operation.is_some()
            || store.door(did, now).unwrap().is_some()
            || store.power().unwrap().state != PowerState::Awake
        {
            return false;
        }
        let is_active = before.account == Here::Active;
        if !there.is_here() {
            return !is_active;
        }
        is_active
            && before.is_named_by(&there.seen)
            && store.no_writes(did, now).unwrap().is_none()
            && self.desk.writes()
    }

    /// Everybody else has stopped, and the owner sets all right.
    fn ends(&mut self) -> Broken {
        self.types(Command::Wake, Mood::GOOD);
        self.types(Command::Look, Mood::GOOD);
        let before = self.before();
        if !before.is_named_by(&self.there().seen) && self.desk.writes() {
            return breaks(
                'a',
                "it is active here and elsewhere, and a look changes nothing",
            );
        }
        let has_row = before.operation.is_some();
        let way = [
            Command::GoOn,
            Command::CloseChange,
            Command::Close,
            Command::Activate,
        ];
        for command in way {
            if self.is_good() {
                break;
            }
            // Who has left turns the account off, as the look says.
            let before = self.before();
            if before.account == Here::Active && !before.is_named_by(&self.there().seen) {
                self.types(Command::Deactivate, Mood::GOOD);
                continue;
            }
            self.types(command, Mood::GOOD);
        }
        // What a run of `move-out` that was cut off holds back is over in an hour, and a
        // door in two weeks at most.
        if !self.is_good() {
            self.desk.goes_by(1, &self.plc.directory);
        }
        if self.is_good() {
            self.count("good");
            return Ok(());
        }
        // Only an account whose keys are gone, or that was never whole here, is left.
        let (before, named) = (self.before(), self.there().key());
        let is_gone = named.is_some() && before.signing_key() != named;
        if is_gone && before.operation.is_none() {
            let had = self.desk.shared().had.clone();
            if !had.contains(&named.unwrap()) {
                return breaks('c', "the DID names a key that the store never had");
            }
            self.types(Command::Recover, Mood::GOOD);
            if self.is_good() {
                self.count("recovered");
                return Ok(());
            }
        }
        breaks(
            if has_row { 'e' } else { 'b' },
            format!("nothing that the owner does gets out: {before:?}"),
        )
    }
}

/// What the directory did, for a line.
fn briefly(how: &How) -> String {
    match how {
        How::Usual => "as usual".into(),
        How::Says(answer) => format!("says {} and does nothing", answer.status),
        How::DoesAndSays(answer) => format!("does it and says {}", answer.status),
        How::HangsUp => "hangs up".into(),
    }
}

/// The stores and DIDs that trails begin with: an account that lives here, one with a key
/// below ours too, and one that is to come here.
fn beginnings(base: &Path) -> Vec<Beginning> {
    let from = |world: World, n: usize, low: bool| {
        let mut ledger = world.ledger.clone();
        if low {
            let mut state = world.state();
            state.rotation_keys.push(did_key(&a_key(LOW)));
            let op = follow(&ledger.log(&world.did), &world.owner, &state);
            ledger.take_good(&world.did, &op);
        }
        let path = base.join(format!("from-{n}.db"));
        let there = world.path();
        let beginning = Beginning {
            path: path.clone(),
            did: world.did.clone(),
            log: ledger.log(&world.did),
            ours: world.ours.clone(),
        };
        // Whole in one file once nobody has it open.
        let World { store, dir, .. } = world;
        drop(store);
        std::fs::copy(there, path).unwrap();
        drop(dir);
        beginning
    };
    vec![
        from(World::new("trails-home"), 0, false),
        from(World::new("trails-low"), 1, true),
        from(World::elsewhere("trails-in"), 2, false),
    ]
}

/// Runs a trail and gives what broke, with all that happened, and how often each thing was
/// seen.
fn run(seed: u64, from: &[Beginning], plc: &Plc, base: &Path) -> (Broken, BTreeMap<String, usize>) {
    // Half of them have a key below ours.
    let which = [0, 1, 1, 2][usize::try_from(seed % 4).unwrap()];
    let mut trail = Trail::new(seed, &from[which], plc, base);
    let broken = catch_unwind(AssertUnwindSafe(|| trail.walk()));
    let broken = broken.unwrap_or_else(|_| Err("it panicked".into()));
    let lines = trail.desk.shared().lines.join("\n");
    std::fs::remove_dir_all(&trail.dir).unwrap();
    let broken = broken.map_err(|why| format!("seed {seed}: {why}\n{lines}"));
    if std::env::var("SOLARPDS_TRAIL").is_ok() {
        println!("{lines}");
    }
    (broken, trail.counts)
}

/// Where the stores are: in memory if there is such a place, since each step is written to
/// the disk before the next.
struct Base(PathBuf);

impl Base {
    fn new() -> Base {
        let memory = PathBuf::from("/dev/shm");
        let base = match memory.is_dir() {
            true => memory,
            false => std::env::temp_dir(),
        };
        let base = base.join(format!("solarpds-trails-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        Base(base)
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn no_order_of_commands_answers_and_accidents_breaks_an_identity() {
    let base = Base::new();
    let from = beginnings(&base.0);
    if let Ok(seed) = std::env::var("SOLARPDS_TRAIL") {
        let (broken, _) = run(seed.parse().unwrap(), &from, &Plc::start(), &base.0);
        if let Err(why) = broken {
            panic!("{}", why.lines().next().unwrap());
        }
        return;
    }
    let trails = std::env::var("SOLARPDS_TRAILS").map_or(TRAILS, |n| n.parse().unwrap());
    let (next, found) = (AtomicU64::new(0), Mutex::new(Vec::new()));
    let counts: Mutex<BTreeMap<String, usize>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let plc = Plc::start();
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= trails {
                        return;
                    }
                    let (broken, seen) = run(seed, &from, &plc, &base.0);
                    let mut counts = counts.lock().unwrap();
                    for (what, n) in seen {
                        *counts.entry(what).or_default() += n;
                    }
                    if let Err(why) = broken {
                        found.lock().unwrap().push(why);
                    }
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    let counts = counts.into_inner().unwrap();
    println!("{counts:?}");
    found.sort_by_key(String::len);
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for why in &found {
        let first = why.lines().next().unwrap();
        let what = first.split_once(": ").unwrap().1;
        *kinds.entry(what.split(": ").next().unwrap()).or_default() += 1;
    }
    assert!(
        found.is_empty(),
        "{} of {trails} trails: {kinds:#?}\n{}",
        found.len(),
        found[0]
    );
    // It is worth nothing if it does not get anywhere. In a thousand trails there are at least
    // so many of these.
    for (what, least) in [
        ("Active", 200),
        ("Moved", 50),
        ("Changed", 100),
        ("Closed", 15),
        ("cut", 100),
        ("writes", 100),
        ("SendsHeld", 20),
        ("Thief", 20),
        ("OwnerUndoes", 20),
        ("LowMoves", 5),
        ("Recover: Active", 2),
        ("good", 900),
    ] {
        let n = counts.get(what).copied().unwrap_or(0);
        let trails = usize::try_from(trails).unwrap();
        assert!(n * 1000 >= least * trails, "{what}: {n} in {trails}");
    }
}
