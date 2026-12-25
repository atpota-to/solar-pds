//! Review of `create-account --handle` and `--forget` as they are at 08e9473: many random
//! histories of them with the program itself, against a directory that lags, loses its
//! answers, refuses, and answers for others. Runs are killed at any instant, two go at
//! once, writes are closed and opened, and what was begun is given up.
//!
//! After each step it is compared with what must be so: every DID that the directory has
//! has its keys here, with an account or with one that is begun, unless it was given up by
//! name; there is one DID for a handle; an account here is one that the directory has,
//! with the key that it names; and what a run said is what it did. No key is in anything
//! that is printed.
//!
//! One thing is left out, as its author names it as a risk: that the directory takes an
//! operation, a 4xx comes back for it, and the DID is not to be seen until the last look.
//! `review40_account_refused_though_taken` has that one.
//!
//! This holds, and is kept for that.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod creating;

use common::TempDir;
use creating::{Directory, Get, Post};
use solarpds_store::{Begun, PowerState, Store};
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const NOW: u64 = 1_800_000_000_000_000;
const HANDLES: [&str; 2] = ["me.example.com", "you.example.com"];
const HOSTS: [&str; 2] = ["pds.example.com", "other.example.com"];

/// Numbers from a seed, the same each time.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[usize::try_from(self.below(all.len() as u64)).unwrap()]
    }
}

/// Every way that a key is likely to be written.
fn written(key: &[u8]) -> Vec<String> {
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    let list = format!("{key:?}");
    let list = list.trim_matches(['[', ']']).to_owned();
    vec![
        hex.to_uppercase(),
        hex,
        list,
        solarpds_repo::token::base64url(key),
        solarpds_repo::token::base64url(key)
            .replace('-', "+")
            .replace('_', "/"),
    ]
}

struct World {
    seed: u64,
    dir: TempDir,
    directory: Directory,
    dice: Dice,
    /// What was given up by name.
    given_up: BTreeSet<String>,
    /// Everything that was ever begun, by DID.
    seen: BTreeMap<String, Begun>,
    closed: bool,
    told: Vec<String>,
}

impl World {
    fn new(seed: u64) -> World {
        World {
            seed,
            dir: TempDir::new(&format!("r40-histories-{seed}")),
            directory: Directory::new(),
            dice: Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            given_up: BTreeSet::new(),
            seen: BTreeMap::new(),
            closed: false,
            told: Vec::new(),
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.dir.file("s.db")).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_solarpds"));
        command
            .args(args)
            .current_dir(self.dir.file("."))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn create(&self, handle: &str, host: &str) -> Command {
        let url = self.directory.url.as_str();
        let words = ["create-account", "s.db", "--handle", handle];
        self.command(&[&words[..], &["--hostname", host, "--plc", url]].concat())
    }

    /// Whatever the directory does next.
    fn weather(&mut self) {
        // What is worst for the keys, often enough: it is taken, nobody says so, and it is
        // not to be seen for longer than a run waits.
        if self.dice.below(4) == 0 {
            let post = self
                .dice
                .of(&[Post::JudgeAndLose, Post::JudgeAndSay(502), Post::Judge]);
            self.directory.next_posts(&[post]);
            let lag = if self.dice.below(2) == 0 { 5 } else { 7 };
            self.directory.next_gets(&[Get::Missing; 7][..lag]);
            return;
        }
        let posts: Vec<Post> = (0..self.dice.below(3))
            .map(|_| {
                self.dice.of(&[
                    Post::Judge,
                    Post::JudgeAndLose,
                    Post::JudgeAndSay(200),
                    Post::JudgeAndSay(400),
                    Post::JudgeAndSay(502),
                    Post::JudgeAndSay(302),
                    Post::Refuse(400),
                    Post::Refuse(429),
                    Post::Refuse(503),
                    Post::Lose,
                ])
            })
            .collect();
        // At times longer than a run waits.
        let lag = self.dice.below(8);
        let gets: Vec<Get> = (0..lag)
            .map(|_| {
                self.dice.of(&[
                    Get::Missing,
                    Get::Missing,
                    Get::Empty,
                    Get::Lose,
                    Get::Say(502),
                    Get::Say(200),
                    Get::Say(301),
                ])
            })
            .collect();
        // But never where a refusal of what was taken would be believed.
        let taken_and_refused = posts.contains(&Post::JudgeAndSay(400));
        self.directory.next_posts(&posts);
        self.directory
            .next_gets(if taken_and_refused { &[] } else { &gets });
    }

    fn said(&mut self, what: &str, output: &Output) -> String {
        let both = [output.stdout.as_slice(), &output.stderr].concat();
        let said = String::from_utf8(both).unwrap();
        self.told
            .push(format!("{what} ({}): {said}", output.status));
        said
    }

    #[track_caller]
    fn holds(&self, is: bool, what: &str) {
        assert!(is, "seed {}: {what}\n{}", self.seed, self.told.join("\n"));
    }

    /// What must be so whenever nothing runs.
    fn look(&mut self) {
        let store = self.store();
        let begun = store.begun_accounts().unwrap();
        for one in &begun {
            self.seen.insert(one.did.clone(), one.clone());
        }
        let accounts = store.account_dids().unwrap();
        let kept = self.directory.kept();
        let mut by_handle: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (did, op) in &kept {
            let handle = op["alsoKnownAs"][0].as_str().unwrap().to_owned();
            if !self.given_up.contains(did) {
                by_handle.entry(handle).or_default().push(did.clone());
            }
            let public = op["verificationMethods"]["atproto"].as_str().unwrap();
            let spaces = op["verificationMethods"]["atproto_kem"].as_str().unwrap();
            let one = begun.iter().find(|one| one.did == *did);
            let account = store.account(did).unwrap();
            self.holds(
                one.is_some() || account.is_some() || self.given_up.contains(did),
                &format!("{did} is public, and its keys are nowhere"),
            );
            self.holds(
                one.is_none() || account.is_none(),
                "it is here and begun as well",
            );
            if let Some(one) = one {
                self.holds(one.signing.public().to_did_key() == public, "another key");
            }
            if let Some(account) = account {
                let key = store.signing_key_public(&account).unwrap().unwrap();
                self.holds(key.to_did_key() == public, "the account has another key");
                let kem = store.kem_key(&account).unwrap().unwrap();
                let kem = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::P256, &kem);
                let kem = kem.unwrap().public().to_did_key();
                self.holds(kem == spaces, "the account has another key for spaces");
                self.holds(
                    op["alsoKnownAs"][0].as_str().unwrap().strip_prefix("at://")
                        == account.handle.as_deref(),
                    "the account has another handle",
                );
                self.holds(store.did_doc(&account).unwrap().is_some(), "no document");
            }
        }
        for (handle, dids) in &by_handle {
            self.holds(dids.len() == 1, &format!("{handle} has {dids:?}"));
        }
        for did in &accounts {
            self.holds(
                kept.iter().any(|(public, _)| public == did),
                "an account of a DID that is not public",
            );
        }
        let secret: Vec<String> = self
            .seen
            .values()
            .flat_map(|one| [written(&one.signing.to_bytes()), written(&one.kem)].concat())
            .collect();
        for told in &self.told {
            self.holds(
                !secret.iter().any(|key| told.contains(key)),
                "a key is told",
            );
        }
    }

    /// That what a run said is so, where nothing else ran meanwhile.
    fn is_true(&self, said: &str, ok: bool, handle: &str, host: &str) {
        let store = self.store();
        let named: BTreeSet<&str> = said
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == ':'))
            .filter(|word| word.starts_with("did:plc:"))
            .collect();
        let public = |did: &str| self.directory.kept().iter().any(|(kept, _)| kept == did);
        let begun = store.begun_accounts().unwrap();
        if ok {
            let account = store.account_by_handle(handle).unwrap();
            self.holds(account.is_some(), "it says that it is made");
            let did = account.unwrap().did;
            self.holds(
                said.contains(&format!("created {did}, hosted at https://{host}, ")),
                "another",
            );
            let kept = self.directory.kept();
            let (_, op) = kept.iter().find(|(kept, _)| *kept == did).unwrap();
            self.holds(
                op["services"]["atproto_pds"]["endpoint"] == format!("https://{host}"),
                "another host",
            );
        }
        if said.contains("Nothing was published") || said.contains("nothing published") {
            // The last that is named is the one that this is said of.
            for did in &named {
                let other = begun.iter().any(|one| one.did == *did)
                    || store.account(did).unwrap().is_some();
                self.holds(!public(did) || other, "it is published");
            }
        }
        if let Some(at) = said.find("this store has the keys of ") {
            let did = said[at..].split(' ').nth(6).unwrap();
            self.holds(
                begun.iter().any(|one| one.did == did),
                "it says that the keys are here",
            );
        }
        if said.contains("is public for good by that") {
            self.holds(
                named.iter().any(|did| begun.iter().any(|b| b.did == **did)),
                "which",
            );
        }
    }

    fn step(&mut self) {
        self.weather();
        let handle = self.dice.of(&HANDLES);
        // The other host seldom, or nothing comes to an end.
        let host = HOSTS[usize::from(self.dice.below(6) == 0)];
        match self.dice.below(12) {
            // Killed at some instant.
            0..=3 => {
                let mut child = self.create(handle, host).spawn().unwrap();
                std::thread::sleep(Duration::from_micros(self.dice.below(60_000)));
                let _ = child.kill();
                let output = child.wait_with_output().unwrap();
                self.said("killed", &output);
            }
            // Two at once.
            4 => {
                let one = self.create(handle, host).spawn().unwrap();
                std::thread::sleep(Duration::from_micros(self.dice.below(20_000)));
                let two = self.create(handle, HOSTS[0]).spawn().unwrap();
                for child in [one, two] {
                    let output = child.wait_with_output().unwrap();
                    self.said("one of two", &output);
                }
            }
            5 | 6 => {
                let begun = self.store().begun_accounts().unwrap();
                if let Some(one) = begun.first() {
                    let args = ["create-account", "s.db", "--forget", &one.did];
                    let output = self.command(&args).output().unwrap();
                    self.said("give up", &output);
                    self.holds(
                        output.status.success() != self.closed,
                        "whether it is given up",
                    );
                    if output.status.success() {
                        self.given_up.insert(one.did.clone());
                    }
                }
            }
            7 => {
                self.closed = !self.closed;
                let state = if self.closed {
                    PowerState::Asleep
                } else {
                    PowerState::Awake
                };
                self.store().set_power(state, None, NOW).unwrap();
            }
            _ => {
                let came = self.directory.came().len();
                let output = self.create(handle, host).output().unwrap();
                let said = self.said(&format!("{handle} at {host}"), &output);
                if self.closed {
                    self.holds(self.directory.came().len() == came, "sent while closed");
                    self.holds(!output.status.success(), "made while closed");
                }
                self.is_true(&said, output.status.success(), handle, host);
            }
        }
        self.look();
    }

    /// In the end the directory is well, and every one that is begun comes to its account.
    fn end(&mut self) {
        self.directory.next_posts(&[]);
        self.directory.next_gets(&[]);
        self.store()
            .set_power(PowerState::Awake, None, NOW)
            .unwrap();
        for one in self.store().begun_accounts().unwrap() {
            let output = self.create(&one.handle, &one.hostname).output().unwrap();
            let said = self.said("the end", &output);
            self.holds(output.status.success(), "it does not come to an end");
            self.is_true(&said, true, &one.handle, &one.hostname);
        }
        self.look();
        self.holds(self.store().begun_accounts().unwrap().is_empty(), "left");
    }
}

/// `REVIEW40_HISTORIES` has more of them, `REVIEW40_SEED` others.
#[test]
fn whatever_happens_no_did_is_public_without_its_keys() {
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let all = number("REVIEW40_HISTORIES").unwrap_or(48);
    let first = number("REVIEW40_SEED").unwrap_or(1);
    // Most of it is waiting for a directory that lags, so there are more at once than
    // there are processors.
    let next = std::sync::atomic::AtomicU64::new(first);
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed >= first + all {
                        return;
                    }
                    let mut world = World::new(seed);
                    for _ in 0..8 {
                        world.step();
                    }
                    world.end();
                }
            });
        }
    });
}
