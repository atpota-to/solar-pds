//! One thing after another that is done to a store with spaces, by a number
//! that says what: every function that writes in the tables of spaces. The same
//! number does the same whatever the store was before.

#![allow(dead_code)]

use super::{Drisl, SpaceCrate as rules, StoreCrate as store, SyntaxCrate as syntax, only};
use rules::{Member, Policy};
use solarpds_testkit::Rng;
use std::path::Path;
use store::space::{Hosted, Listener, Outcome, SpaceWrite};
use store::{Account, PowerState, Store};
use syntax::{Did, RepoPath, SpaceRef, Tid};

pub const ALICE: &str = "did:plc:alicealicealicealicealic";
pub const BOB: &str = "did:plc:bobbobbobbobbobbobbobbob";
const CAROL: &str = "did:plc:carolcarolcarolcarolcaro";
const DAVE: &str = "did:web:dave.test";

/// The spaces: two of an account's here, one of another's here, and one of
/// somebody who is not.
pub const SPACES: [&str; 4] = [
    "at:space/did:plc:alicealicealicealicealic/com.example.room/one",
    "at:space/did:plc:alicealicealicealicealic/com.example.room/two",
    "at:space/did:plc:bobbobbobbobbobbobbobbob/com.example.room/own",
    "at:space/did:plc:farfarfarfarfarfarfarfar/com.example.room/far",
];

const POLICIES: [&str; 5] = [
    r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#,
    r#"{"$type":"com.atproto.memberspace.policy"}"#,
    r#"{"$type":"com.atproto.memberspace.policy","publishPolicy":true,"publishMembers":true}"#,
    r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space"}"#,
    r#"{"$type":"com.atproto.personalspace.policy"}"#,
];

fn space(uri: &str) -> SpaceRef<'_> {
    SpaceRef::new(uri).unwrap()
}

fn policy(rng: &mut Rng) -> Policy {
    let json = POLICIES[rng.below(5) as usize];
    Policy::read(&Drisl::from_json(json.as_bytes()).unwrap()).unwrap()
}

/// A store that is open, and what goes on in it.
pub struct Program {
    pub store: Store,
    alice: Account,
    bob: Account,
}

impl Program {
    pub fn open(db: &Path) -> Program {
        let store = Store::open_existing(db).unwrap();
        let alice = store.account(ALICE).unwrap().unwrap();
        let bob = store.account(BOB).unwrap().unwrap();
        Program { store, alice, bob }
    }

    fn hosted(&self, uri: &str) -> Option<Hosted> {
        self.store.hosted_space(space(uri)).unwrap()
    }

    /// Does what `seed` says at a time. `kept` are the archives there have
    /// been. Gives what it was, for a test to say.
    pub fn act(&self, seed: u64, now: u64, kept: &mut Vec<(String, Vec<u8>)>) -> String {
        let mut rng = Rng::new(seed);
        let rng = &mut rng;
        let uri = SPACES[[0, 0, 0, 1, 1, 2, 3][rng.below(7) as usize]];
        let who = if rng.chance(1, 3) {
            &self.alice
        } else {
            &self.bob
        };
        let owner = if uri == SPACES[2] {
            &self.bob
        } else {
            &self.alice
        };
        let someone = [ALICE, BOB, CAROL, DAVE][rng.below(4) as usize];
        let did = Did::new(someone).unwrap();
        let what = rng.below(40);
        let done: String = match what {
            0..=8 => {
                let mut bytes = Vec::new();
                let json = format!(r#"{{"$type":"com.example.note","n":{}}}"#, seed >> 12);
                assert!(
                    Drisl::from_json(json.as_bytes())
                        .unwrap()
                        .encode(&mut bytes)
                );
                let path = RepoPath::new(
                    ["com.example.note/a", "com.example.note/b"][rng.below(2) as usize],
                )
                .unwrap();
                let write = if rng.chance(1, 6) {
                    SpaceWrite::Delete {
                        path,
                        or_nothing: true,
                    }
                } else {
                    SpaceWrite::Put {
                        path,
                        record: &bytes,
                    }
                };
                said(
                    self.store
                        .space_write(who, space(uri), &[write], now)
                        .map(|_| ()),
                )
            }
            9 => said(
                self.store
                    .space_clear(who, space(uri), &|_| true, now)
                    .map(|_| ()),
            ),
            10 | 11 => said(
                self.store
                    .space_create(owner, space(uri), &policy(rng), now)
                    .map(|_| ()),
            ),
            12..=14 | 24 => {
                // The answers to some of what is owed, in some order.
                let owed = self.store.space_owed(usize::MAX).unwrap();
                let mut said = Vec::new();
                for owed in &owed {
                    let outcome = match rng.below(8) {
                        0..=2 => Outcome::Told,
                        3 => Outcome::Refused,
                        4 | 5 => Outcome::Again,
                        6 => Outcome::GivenUp,
                        _ => continue,
                    };
                    if let store::space::Owed::Judge {
                        space: uri,
                        did,
                        rev,
                        data,
                        ..
                    } = owed
                        && let Some(hosted) = self.hosted(uri)
                        && outcome == Outcome::Told
                    {
                        // As the server judges, for whom an app has said yes.
                        let did = Did::new(did).unwrap();
                        let policy = hosted.policy().cloned();
                        let _ =
                            self.store
                                .space_wrote(&hosted, policy.as_ref(), did, *rev, data, now);
                    }
                    said.push(outcome);
                    self.store.space_outcome(owed, outcome, now).unwrap();
                }
                format!("{said:?}")
            }
            15 | 16 => {
                // A host that cannot be told, for longer than anybody waits.
                let owed = self.store.space_owed(usize::MAX).unwrap();
                for owed in &owed {
                    for i in 0..9 {
                        let later = now + i * 24 * 3600 * 1_000_000;
                        self.store
                            .space_outcome(owed, Outcome::Again, later)
                            .unwrap();
                    }
                }
                "nobody can be told".into()
            }
            17 => {
                let state = [PowerState::Asleep, PowerState::Awake, PowerState::Awake]
                    [rng.below(3) as usize];
                said(self.store.set_power(state, None, now))
            }
            18 | 19 => said(self.store.set_power(PowerState::Awake, None, now)),
            20 => said(
                self.store
                    .deactivate([ALICE, BOB][rng.below(2) as usize], now),
            ),
            21..=23 => {
                let _ = self.store.activate(BOB, now);
                said(self.store.activate(ALICE, now))
            }
            25 => said(self.store.space_renew(now).map(|_| ())),
            26 => {
                let _ = self.store.deactivate(ALICE, now);
                let keep = if rng.chance(1, 2) {
                    vec![SPACES[0].to_owned()]
                } else {
                    Vec::new()
                };
                only::left(&self.store, &self.alice, &keep)
            }
            27 => {
                let _ = self.store.deactivate(ALICE, now);
                only::gone(&self.store, &self.alice, space(uri), now)
            }
            28 | 29 => {
                let mut out = Vec::new();
                if let Some(hosted) = self.hosted(uri)
                    && self.store.space_meta_export(&hosted, &mut out).is_ok()
                {
                    kept.push((uri.to_owned(), out));
                }
                "copied".into()
            }
            30 | 31 => {
                if kept.is_empty() {
                    return "nothing to bring".into();
                }
                let (uri, bytes) = &kept[rng.below(kept.len() as u64) as usize];
                let owner = if uri == SPACES[2] {
                    &self.bob
                } else {
                    &self.alice
                };
                said(
                    self.store
                        .space_meta_import(owner, space(uri), &mut &bytes[..], now)
                        .map(|_| ()),
                )
            }
            // What is left is for a space that is here.
            _ => match self.hosted(uri) {
                None => "no such space here".into(),
                Some(hosted) => match what {
                    32 => said(
                        self.store
                            .space_update(&hosted, &policy(rng), now)
                            .map(|_| ()),
                    ),
                    33 => said(self.store.space_delete(&hosted, now)),
                    34 => {
                        let may = Member {
                            read: true,
                            write: rng.chance(2, 3),
                        };
                        said(
                            self.store
                                .space_members_put(&hosted, &[(did, may)], now)
                                .map(|_| ()),
                        )
                    }
                    35 => said(
                        self.store
                            .space_members_remove(&hosted, &[did], now)
                            .map(|_| ()),
                    ),
                    // Nobody but this server says what those here wrote.
                    36 if [ALICE, BOB].contains(&someone) => "is here".into(),
                    36 => {
                        let rev = Tid::from_parts(now - rng.below(5_000_000), 3).unwrap();
                        said(
                            self.store
                                .space_wrote(&hosted, None, did, rev, &[7; 32], now)
                                .map(|_| ()),
                        )
                    }
                    37 => said(
                        self.store
                            .space_writer_remove(&hosted, did, now)
                            .map(|_| ()),
                    ),
                    _ => {
                        let endpoint = ["https://a.test", "https://b.test"][rng.below(2) as usize];
                        if rng.chance(1, 5) {
                            said(
                                self.store
                                    .space_unlisten(&hosted, endpoint, "secret", someone),
                            )
                        } else {
                            let expires_micros = now + rng.below(20 * 60 * 1_000_000);
                            let listener = Listener {
                                endpoint,
                                token: "secret",
                                who: someone,
                                expires_micros,
                            };
                            said(self.store.space_listen(&hosted, listener, now).map(|_| ()))
                        }
                    }
                },
            },
        };
        format!("{what} {uri} {someone}: {done}")
    }

    /// What [`Program::act`] would do for this seed, by its number.
    pub fn what(seed: u64) -> u64 {
        let mut rng = Rng::new(seed);
        rng.below(7);
        rng.chance(1, 3);
        rng.below(4);
        rng.below(40)
    }

    /// The numbers of the repos and the registrations that are owed something,
    /// as the store finds them.
    pub fn owed(&self) -> (Vec<(i64, bool)>, Vec<i64>) {
        use store::space::Owed;
        let (mut repos, mut listeners) = (Vec::new(), Vec::new());
        for owed in self.store.space_owed(usize::MAX).unwrap() {
            match owed {
                Owed::Repo { repo, .. } => repos.push((repo, false)),
                Owed::Judge { repo, .. } => repos.push((repo, true)),
                Owed::Listener { row, .. } => listeners.push(row),
            }
        }
        (repos, listeners)
    }

    /// Everything the check of a store finds.
    pub fn faults(&self) -> Vec<String> {
        let mut found = Vec::new();
        self.store
            .space_check(&mut |at, fault| found.push(format!("{at:?} {fault}")))
            .unwrap();
        found
    }
}

fn said<T: std::fmt::Debug, E: std::fmt::Display>(result: Result<T, E>) -> String {
    match result {
        Ok(_) => "done".into(),
        Err(e) => e.to_string(),
    }
}
