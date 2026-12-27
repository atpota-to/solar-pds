//! Random histories of one account and its DID: operations are kept, sent, lost, undone,
//! taken back and settled by answers that may be late, against the strict PLC directory,
//! with the store closed and opened again between any two steps. After each step it holds
//! that
//!
//! - the DID never names this server with a signing key that this store does not have. If
//!   its owner undoes a change of keys by some other way, it is one that the store had;
//! - an answer that is late changes nothing;
//! - an operation that the store has let go of as dead is one that the directory takes no
//!   more;
//! - once all is settled, the account is active only if its DID names it here, unless
//!   somebody took the DID without a word, and then no writes are taken after a look.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;

use did::{HERE, NOW, World, a_key, away, come_here, did_key, follow, name_key, way_out};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::State;
use solarpds_repo::{SigningKey, plc};
use solarpds_store::{By, Copied, Error, Here, Maker, Operation, Seen, Settled, Signed, Then};
use solarpds_testkit::Rng;
use solarpds_testkit::plc::WINDOW_MS;
use std::time::Duration;

/// One history.
struct History {
    world: World,
    rng: Rng,
    /// Every answer that the directory could have given so far.
    answers: Vec<Seen>,
    /// The operations that the store let go of as dead.
    dead: Vec<Value>,
    /// The signing keys that the store ever had for the account.
    had: Vec<String>,
    /// Whether only this store's commands sign anything.
    is_alone: bool,
    /// How often each thing was seen, so that the test can say that it tried them.
    seen: std::collections::BTreeMap<&'static str, usize>,
}

impl History {
    fn count(&mut self, what: &'static str) {
        *self.seen.entry(what).or_default() += 1;
    }

    /// The key that the account is to have: its own, or the ones that wait.
    fn key(&mut self) -> SigningKey {
        if self.world.before().signing.is_none() || self.rng.below(2) == 0 {
            let keys = self.world.store.next_keys_or_new(&self.world.did);
            return keys.unwrap().signing;
        }
        let named = self.world.before().signing_key().unwrap();
        self.keys_here()
            .into_iter()
            .find(|key| did_key(key) == named)
            .unwrap()
    }

    /// The keys that the store has for the account, the one in use and the one that waits.
    fn keys_here(&self) -> Vec<SigningKey> {
        let beside = rusqlite::Connection::open(self.world.path()).unwrap();
        let bytes: Vec<u8> = beside
            .query_row("SELECT signing_key FROM account", [], |row| row.get(0))
            .unwrap();
        let curve = solarpds_repo::Curve::K256;
        let mut keys = vec![SigningKey::from_bytes(curve, &bytes[bytes.len() - 32..]).unwrap()];
        let next = self.world.store.next_keys(&self.world.did).unwrap();
        keys.extend(next.map(|next| next.signing));
        keys
    }

    /// Sends one to the directory, which may refuse it.
    fn send(&mut self, op: &Value) -> bool {
        let did = self.world.did.clone();
        let is_taken = self.world.ledger.take(&did, op).is_ok();
        if is_taken {
            self.answers.push(self.world.seen());
        }
        is_taken
    }

    /// Keeps an operation of some kind, if the store lets it.
    fn keep(&mut self) {
        let kind = self.rng.below(6);
        let key = self.key();
        let world = &self.world;
        let (ours, owner) = (world.ours.clone(), world.owner.clone());
        let signer = if self.rng.below(2) == 0 {
            &owner
        } else {
            &ours
        };
        // The owner's key can put a change in the place of what a lower one signed.
        let log = world.ledger.log(&world.did);
        let seen = world.seen();
        let mut lower = seen.chain.links().iter().skip(1);
        let before = lower.position(|link| link.place > 0);
        let before =
            before.filter(|_| did_key(signer) == did_key(&owner) && self.rng.below(2) == 0);
        let changed = |change: &dyn Fn(&mut State)| {
            let mut state = world.state();
            change(&mut state);
            let after = before.unwrap_or(log.len() - 1);
            world.check(&follow(&log[..=after], signer, &state))
        };
        let kept: Result<Box<Operation>, Error> = match kind {
            0 => {
                let run = [1; 16];
                let held = world.store.hold_writes(&world.did, &run, false, NOW);
                held.and_then(|()| {
                    let copied = Copied {
                        run,
                        commit: world.account().commit,
                        preferences: None,
                    };
                    world.keep(&world.signed(signer, away), By::MoveOut(&copied))
                })
            }
            1 => {
                let (before, seen) = (world.before(), world.seen());
                let terms = way_out();
                let opened = world
                    .store
                    .open_door(&before, &seen, &terms, None, false, NOW);
                opened.and_then(|_| {
                    let code = world.store.new_door_code(&world.did, NOW)?;
                    world.keep(&world.signed(&ours, away), By::LetOut(&code))
                })
            }
            2 => {
                let name = format!("at://n{}.example.org", self.rng.below(1000));
                let new = changed(&|state| state.also_known_as = vec![name.clone()]);
                world.keep(&new, By::PlcChange)
            }
            3 => {
                let new = changed(&|state| name_key(state, &key.public()));
                world.keep(&new, By::PlcChange)
            }
            4 => {
                let new = world.signed(signer, |state| come_here(state, &key.public(), &ours));
                world.keep(&new, By::MoveIn)
            }
            _ => {
                let log = world.ledger.log(&world.did);
                let after = self.rng.index(log.len());
                let mut state = world.state();
                come_here(&mut state, &key.public(), &ours);
                let op = follow(&log[..=after], &owner, &state);
                match Signed::checked(&log, &op) {
                    Ok(new) => world.keep(&new, By::Recover),
                    Err(_) => return,
                }
            }
        };
        match kept {
            Ok(kept) => {
                self.count("kept");
                let links = kept.followed.links();
                if kept.maker == Maker::PlcChange
                    && links.last().unwrap().cid != *kept.signed.prev()
                {
                    self.count("before a lower one");
                }
                assert!(kept.maker.then() == Then::Change || !self.world.is_active());
            }
            Err(
                Error::OnItsWay(_)
                | Error::OtherKey
                | Error::DoorOpen
                | Error::Changed
                | Error::BadOperation,
            ) => self.count("not kept"),
            Err(other) => panic!("{other:?}"),
        }
    }

    /// Whether what follows the operation that the kept one follows came more than 72 hours
    /// ago.
    fn is_past(&self) -> bool {
        let world = &self.world;
        let Some(kept) = world.before().operation else {
            return false;
        };
        let standing: Vec<_> = world
            .ledger
            .audit(&world.did)
            .filter(|there| !there.nullified)
            .collect();
        let after = standing
            .iter()
            .position(|there| there.cid == *kept.signed.prev());
        after
            .and_then(|after| standing.get(after + 1))
            .is_some_and(|next| world.ledger.now_ms() - next.came_ms > WINDOW_MS)
    }

    /// Settles by the newest answer, or by one from before.
    fn settle(&mut self) {
        let newest = self.answers.len() - 1;
        let which = if self.rng.below(3) == 0 {
            self.rng.index(self.answers.len())
        } else {
            newest
        };
        let is_past = which == newest && self.is_past();
        let before = self.world.before();
        let known = self.world.store.known(&self.world.did).unwrap();
        let answer = self.answers[which].clone();
        let settled = self.world.settle_by(&answer, is_past);
        match settled {
            Err(Error::Behind) => {
                assert_ne!(which, newest);
                assert_eq!(self.world.before(), before);
                assert_eq!(self.world.store.known(&self.world.did).unwrap(), known);
                self.count("late");
            }
            Ok(Settled::Dead { is_active_again }) => {
                let gone = before.operation.unwrap();
                self.dead.push(Value::decode(gone.signed.bytes()).unwrap());
                self.are_dead(&self.dead[self.dead.len() - 1..]);
                assert_eq!(
                    self.world.is_active(),
                    is_active_again || {
                        gone.maker.then() == Then::Change && before.account == Here::Active
                    }
                );
                self.count("dead");
            }
            Ok(Settled::Landed(_)) => self.count("landed"),
            Ok(Settled::Overtaken) => self.count("overtaken"),
            Ok(Settled::InTheWay(_)) => self.count("in the way"),
            Ok(Settled::Waits) => self.count("waits"),
            Ok(Settled::Nothing) => {}
            Err(other) => panic!("{other:?}"),
        }
    }

    fn step(&mut self) {
        match self.rng.below(12) {
            0..=2 => self.keep(),
            3..=4 => {
                if let Some(kept) = self.world.before().operation {
                    self.send(&Value::decode(kept.signed.bytes()).unwrap());
                }
            }
            // Taken back by the key that signed it, or a higher one.
            5 => {
                if let Some(kept) = self.world.before().operation {
                    let log = self.world.ledger.log(&self.world.did);
                    let is_there = |cid: &Cid| log.iter().any(|op| plc::cid(op).unwrap() == *cid);
                    let last = kept.followed.links().last().unwrap();
                    if is_there(kept.signed.prev()) && is_there(&last.cid) {
                        let by = match last.cid != *kept.signed.prev() {
                            true => self.world.owner.clone(),
                            false => self.world.ours.clone(),
                        };
                        let op = self.world.taken_back(&by);
                        self.send(&op);
                    }
                }
            }
            // The owner undoes something with another program.
            6 if !self.is_alone => {
                let log = self.world.ledger.log(&self.world.did);
                let after = self.rng.index(log.len());
                let was = plc::check_log(&self.world.did, &log[..=after]);
                let was = was.unwrap().unwrap();
                let op = follow(&log[..=after], &self.world.owner, &was);
                if self.send(&op) {
                    self.count("undone");
                }
            }
            // Somebody takes the DID elsewhere with the store's key.
            7 if !self.is_alone && self.rng.below(3) == 0 => {
                let op = self.world.next(&self.world.ours, |state| {
                    away(state);
                    name_key(state, &a_key(66).public());
                });
                self.send(&op);
            }
            8 if self.rng.below(3) == 0 => {
                self.world.ledger.go_on(Duration::from_secs(73 * 60 * 60));
            }
            _ => self.settle(),
        }
        self.world.reopen();
        self.holds();
    }

    /// What is so after every step.
    fn holds(&mut self) {
        let seen = self.world.seen();
        let here: Vec<String> = self.keys_here().iter().map(did_key).collect();
        self.had.extend_from_slice(&here);
        if seen.chain.server() == Some(HERE) {
            let named = seen.chain.signing_key().unwrap().to_owned();
            let keys = if self.is_alone { &here } else { &self.had };
            assert!(keys.contains(&named), "{named} is not among {keys:?}");
        }
        for op in &self.dead {
            let is_it = |link: &solarpds_store::Link| link.cid == plc::cid(op).unwrap();
            assert!(!seen.chain.links().iter().any(is_it), "a dead one landed");
        }
    }

    /// The directory takes none of those that the store let go of as dead.
    fn are_dead(&self, some: &[Value]) {
        for op in some {
            let mut ledger = self.world.ledger.clone();
            assert!(ledger.take(&self.world.did, op).is_err());
        }
    }

    /// Settles until nothing is left to settle, and looks once more.
    fn end(&mut self) {
        let is_past = self.is_past();
        self.world.settle_by(&self.world.seen(), is_past).unwrap();
        let before = self.world.before();
        if before.operation.is_some() {
            return;
        }
        let seen = self.world.seen();
        self.world.store.looked(&before, &seen, None, NOW).unwrap();
        let is_here = before.is_named_by(&seen);
        if self.world.is_active() && !is_here {
            assert!(self.world.post().is_err(), "its writes are nobody's");
        }
        if is_here && seen.chain.server() == Some(HERE) {
            // Whatever happened, the account can be active again.
            self.world.store.take_up(&before, &seen, NOW).unwrap();
            assert!(self.world.is_active());
            self.world.post().unwrap();
        } else if seen.chain.server() == Some(HERE) {
            // Its owner undid a change of its keys: `recover` names one that is here.
            self.count("back to an older key");
            assert!(!self.is_alone);
            let named = self.world.before().signing.unwrap();
            let op = self.world.next(&self.world.owner, |state| {
                name_key(state, &named);
            });
            self.world
                .keep(&self.world.check(&op), By::Recover)
                .unwrap();
            self.world.send();
            assert!(matches!(self.world.settle(), Settled::Landed(_)));
            self.world.post().unwrap();
        }
    }
}

#[test]
fn no_history_loses_a_key_or_acts_on_what_is_late() {
    let mut seen = std::collections::BTreeMap::new();
    for seed in 0..60 {
        let world = World::new(&format!("histories-{seed}"));
        let answers = vec![world.seen()];
        let mut history = History {
            world,
            rng: Rng::new(seed),
            answers,
            dead: Vec::new(),
            had: Vec::new(),
            is_alone: seed % 3 == 0,
            seen: Default::default(),
        };
        for _ in 0..30 {
            history.step();
        }
        history.are_dead(&history.dead);
        history.end();
        for (what, times) in history.seen {
            *seen.entry(what).or_insert(0) += times;
        }
    }
    println!("{seen:?}");
    for what in [
        "kept",
        "not kept",
        "late",
        "dead",
        "landed",
        "overtaken",
        "in the way",
        "waits",
        "undone",
        "before a lower one",
    ] {
        assert!(seen.contains_key(what), "{what}: {seen:?}");
    }
}
