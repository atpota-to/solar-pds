//! Random histories of an account that moves between this server and two others, with
//! apps that write public posts wherever it is and, now and then, at a server that it
//! has left, and with answers that get lost. It comes home by this program or by another
//! one, which tells this server nothing of where it was. None can do that yet: the server
//! does not take a repo in over the network, and the stand-in for it here does.
//!
//! Each post says something that no other says, and for each server the test remembers
//! everything that was ever seen there of a post. So it can tell a post that is old from
//! one that somebody would miss. Held of every command, but where the owner has said
//! that it may be lost:
//!
//! - what is replaced had been seen by what takes its place, and what was deleted there
//!   does not come back;
//! - the owner is only asked if something was written at that server since it and this
//!   one had the same;
//! - whoever does as they are told gets on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod mover;

use common::TempDir;
use mover::*;
use serde_json::json;
use solarpds_drisl::{Value, from_json};
use solarpds_store::{RecordWrite, Store};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const POSTS: &str = "app.bsky.feed.post";
/// The names of the posts there are. They are few, so that each comes up often.
const KEYS: [&str; 4] = ["a", "b", "c", "d"];

/// Numbers that look random, and are the same for the same seed.
struct Dice(u64);

impl Dice {
    fn of(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % sides
    }

    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[usize::try_from(self.of(of.len() as u64)).unwrap()]
    }
}

/// What a server's store has of each post: what it says, or nothing.
type Posts = BTreeMap<String, String>;

struct World {
    dir: TempDir,
    directory: Directory,
    others: [Pds; 2],
    /// This server, for the program that brings it home from the other side.
    here: Pds,
    did: String,
    dice: Dice,
    /// How many posts there have been, each of which says its number.
    written: u64,
    /// What has been seen of each post at each server: here, and at the others.
    seen: [BTreeMap<String, BTreeSet<String>>; 3],
    /// Whether an app has written at each of the others since it and this one were
    /// last seen to have the same.
    touched: [bool; 2],
    /// The server that another program brought it home from, if nothing else has shown
    /// since then which one that was.
    unsaid: Option<usize>,
    /// Whether that was so of each of the others when it came home from somewhere else.
    /// Only the last repo that was taken in is kept, so what that server had is not known
    /// then: the owner may be asked for nothing, and is not told what was deleted there.
    forgotten: [bool; 2],
    /// The server that it is coming home from, or came from last.
    from: usize,
    told: Vec<String>,
}

const HERE: usize = 2;

impl World {
    fn new(seed: u64) -> World {
        let dir = TempDir::new(&format!("posts-history-{seed}"));
        let directory = Directory::start();
        let others = ["one", "two"].map(|name| Pds::start(&dir, name, &directory));
        let here = Pds::start(&dir, "here", &directory);
        let did = make_account(&dir, "here.db", "mover.test", "here.test", &directory);
        World {
            dir,
            directory,
            others,
            here,
            did,
            dice: Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            written: 0,
            seen: Default::default(),
            touched: [false; 2],
            unsaid: None,
            forgotten: [false; 2],
            from: 0,
            told: Vec::new(),
        }
    }

    fn store(&self, at: usize) -> Store {
        match self.others.get(at) {
            Some(other) => other.store(),
            None => Store::open(&self.dir.file("here.db")).unwrap(),
        }
    }

    fn has(&self, at: usize) -> Posts {
        let store = self.store(at);
        let mut all = Posts::new();
        if let Some(account) = store.account(&self.did).unwrap() {
            store
                .list_records(&account, POSTS, None, false, 1000, |rkey, _, bytes| {
                    let post = Value::decode(bytes).unwrap();
                    let Some(Value::Text(text)) = post.get("text") else {
                        panic!("a post with no text");
                    };
                    all.insert(rkey.to_owned(), text.clone());
                    true
                })
                .unwrap();
        }
        all
    }

    fn is_active(&self, at: usize) -> bool {
        active(&self.store(at), &self.did) == Some(true)
    }

    /// Puts a post at a server as this, or nothing.
    fn put(&mut self, at: usize, key: &str, text: Option<&str>) {
        let there = self.has(at).contains_key(key);
        let mut record = Vec::new();
        let post = json!({
            "$type": POSTS, "text": text.unwrap_or(""), "createdAt": "2026-12-24T01:00:00.000Z",
        });
        assert!(
            from_json(post.to_string().as_bytes())
                .unwrap()
                .encode(&mut record)
        );
        let (collection, rkey, record) = (POSTS, key, &record[..]);
        let one = match (text, there) {
            (None, false) => return,
            (None, true) => RecordWrite::Delete { collection, rkey },
            (Some(_), true) => RecordWrite::Update {
                collection,
                rkey,
                record,
            },
            (Some(_), false) => RecordWrite::Create {
                collection,
                rkey,
                record,
            },
        };
        let store = self.store(at);
        let write = || {
            store.write(&self.did, &[one], now()).unwrap();
        };
        if self.is_active(at) {
            write();
        } else {
            while_active(&store, &self.did, write);
        }
        if let Some(text) = text {
            let seen = self.seen[at].entry(key.to_owned()).or_default();
            seen.insert(text.to_owned());
        }
        if at != HERE {
            self.touched[at] = true;
        }
        let what = text.unwrap_or("nothing");
        self.told.push(format!("at {at}: {key} is {what}"));
    }

    /// An app writes something, or deletes it.
    fn write(&mut self, at: usize) {
        let key = *self.dice.one(&KEYS);
        if self.dice.of(4) == 0 {
            return self.put(at, key, None);
        }
        self.written += 1;
        let text = format!("number {}", self.written);
        self.put(at, key, Some(&text));
    }

    /// What somebody would miss if what one server has took the place of what another
    /// has: what the first never saw, and what was deleted at the second.
    fn missed(&self, from: (usize, &Posts), to: (usize, &Posts)) -> Vec<String> {
        let nothing = BTreeSet::new();
        let seen = |at: usize, key: &str| self.seen[at].get(key).unwrap_or(&nothing).clone();
        let mut missed = Vec::new();
        for key in KEYS {
            match (from.1.get(key), to.1.get(key)) {
                (new, old) if new == old => {}
                (_, Some(old)) if !seen(from.0, key).contains(old) => {
                    missed.push(format!("{key}, which was {old}"));
                }
                (Some(new), None) if seen(to.0, key).contains(new) => {
                    missed.push(format!("{key}, which had been deleted"));
                }
                _ => {}
            }
        }
        missed
    }

    /// What one has seen of whatever is the same at two of them, the other has as well.
    fn meet(&mut self, one: usize, other: usize) {
        let (a, b) = (self.has(one), self.has(other));
        for key in KEYS {
            if a.get(key) == b.get(key) {
                let both: BTreeSet<String> = [one, other]
                    .into_iter()
                    .flat_map(|at| self.seen[at].get(key).cloned().unwrap_or_default())
                    .collect();
                self.seen[one].insert(key.to_owned(), both.clone());
                self.seen[other].insert(key.to_owned(), both);
            }
        }
    }

    /// Runs the program.
    fn run(&mut self, args: &[&str]) -> Ran {
        let ran = Ran::of(&solarpds(&self.dir, args).output().unwrap());
        let ok = if ran.ok { "" } else { " (stopped)" };
        self.told
            .push(format!("{}{ok}\n{}", args.join(" "), ran.said));
        ran
    }

    /// Has one of the requests of the next command be done, or not, and answered with an
    /// error. Gives whether it has come to that.
    fn trouble(&mut self, at: usize) -> Arc<AtomicBool> {
        let had = Arc::new(AtomicBool::new(false));
        self.others[at].straight();
        if self.dice.of(3) != 0 {
            return had;
        }
        let mut left = self.dice.of(25);
        let done = self.dice.of(2) == 0;
        let (other, was) = (self.others[at].clone(), had.clone());
        self.others[at].twist(move |req| {
            if was.load(Ordering::SeqCst) || left != 0 {
                left = left.saturating_sub(1);
                return None;
            }
            was.store(true, Ordering::SeqCst);
            if done {
                other.answer(req);
            }
            Some(Reply::error(504, "GatewayTimeout", "it took too long"))
        });
        had
    }

    #[track_caller]
    fn ill(&self, what: &str) -> ! {
        panic!("{what}\n── what happened ──\n{}", self.told.join("\n"));
    }

    /// It is home from one of the others: `said` is whether this server knows which.
    fn is_home(&mut self, at: usize, said: bool) {
        self.touched[at] = false;
        if let Some(before) = self.unsaid
            && before != at
        {
            self.forgotten[before] = true;
        }
        self.forgotten[at] = false;
        self.unsaid = (!said).then_some(at);
    }

    /// What of this the owner is not told of, and is to be. Where it cannot be known that
    /// something was deleted there, that is said of it: if it is not known that it was
    /// there, or if nothing is there any more, which can be a repo that was made anew.
    fn untold(
        &self,
        mut missed: Vec<String>,
        (at, there): (usize, &Posts),
        said: &str,
    ) -> Vec<String> {
        let is_told = |key: &str| {
            let named = format!("{POSTS}/{key}");
            let words = "written here or deleted there";
            let mut lines = said.lines();
            (self.unsaid == Some(at) || there.is_empty())
                && lines.any(|line| line.contains(words) && line.contains(&named))
        };
        missed.retain(|one| {
            let key = one.split(',').next().unwrap();
            !(one.ends_with("deleted") && (self.forgotten[at] || is_told(key)))
        });
        missed
    }

    /// The owner was told of what is here now and was not before, and let it come: it is as
    /// if it had been written anew, also for a server where it had been deleted.
    fn is_wanted(&mut self, before: &[Posts; 3]) {
        for (key, text) in self.has(HERE) {
            for (at, had) in before.iter().enumerate() {
                if before[HERE].get(&key) != Some(&text)
                    && !had.contains_key(&key)
                    && let Some(seen) = self.seen[at].get_mut(&key)
                {
                    seen.remove(&text);
                }
            }
        }
    }

    /// Looks at what a command has made of what each had.
    fn judge(&mut self, before: &[Posts; 3], at: usize, asked_for: bool, said: &str) {
        for to in 0..3 {
            let is = self.has(to);
            if is == before[to] {
                continue;
            }
            let from = if to == HERE { at } else { HERE };
            // Of what came from there one by one the rest is as it was.
            for key in KEYS {
                let of = |posts: &Posts| posts.get(key).cloned();
                if of(&is) != of(&before[to]) && of(&is) != of(&before[from]) {
                    self.ill(&format!("{key} at {to} is from nowhere"));
                }
            }
            let missed = self.missed((from, &is), (to, &before[to]));
            let missed = self.untold(missed, (at, &before[at]), said);
            if !missed.is_empty() && !asked_for {
                self.ill(&format!("at {to} there was {}", missed.join("; ")));
            }
        }
        for key in KEYS {
            for to in [at, HERE] {
                let from = if to == HERE { at } else { HERE };
                let is = self.has(to).get(key).cloned();
                if is != before[to].get(key).cloned() {
                    let more = self.seen[from].get(key).cloned().unwrap_or_default();
                    self.seen[to]
                        .entry(key.to_owned())
                        .or_default()
                        .extend(more);
                }
            }
        }
        self.meet(at, HERE);
    }

    /// Goes to one of the others, doing as the program says until it is there or a
    /// request fails.
    fn go(&mut self, at: usize) {
        let url = self.others[at].url.clone();
        let did = self.did.clone();
        let plc = self.directory.url.clone();
        let (mut all, mut replace) = (false, false);
        for _ in 0..6 {
            let trouble = self.trouble(at);
            let before = [self.has(0), self.has(1), self.has(2)];
            let was_there = active(&self.store(at), &did).is_some();
            let mut args = vec![
                "move-out",
                "--yes",
                "here.db",
                &did,
                "--to",
                &url,
                "--password",
                "p",
                "--plc",
                &plc,
            ];
            if replace {
                args.push("--replace-posts");
            }
            let ran = self.run(&args);
            self.judge(&before, at, replace, &ran.said);
            if ran.ok {
                self.touched[at] = false;
                self.forgotten[at] = false;
                self.unsaid = self.unsaid.filter(|from| *from != at);
                assert!(self.is_active(at) && !self.is_active(HERE));
                return;
            }
            if trouble.load(Ordering::SeqCst) {
                // Whoever tries again later.
                self.others[at].straight();
                if !self.is_active(HERE) {
                    return;
                }
                continue;
            }
            if !ran.said.contains("--replace-posts moves without") {
                self.ill("it did not go, and did not say why");
            }
            if !was_there || !(self.touched[at] || self.forgotten[at]) {
                self.ill("it asks about posts, and nothing was written there");
            }
            // Whoever sees that all is here as it is to be says so, and so does
            // now and then somebody who does not care.
            let missed = self.missed((HERE, &self.has(HERE)), (at, &self.has(at)));
            if missed.is_empty() || self.dice.of(5) == 0 {
                replace = true;
                continue;
            }
            all = all || ran.said.contains(" --all`");
            self.do_as_told(at, all, &ran.said);
        }
        self.ill("it never goes");
    }

    /// Fetches what is there, and sees to the rest by hand as its owner would.
    fn do_as_told(&mut self, at: usize, all: bool, said: &str) {
        let (url, did) = (self.others[at].url.clone(), self.did.clone());
        if said.contains("`solarpds bring-posts") {
            let trouble = self.trouble(at);
            let before = [self.has(0), self.has(1), self.has(2)];
            let mut args = vec![
                "bring-posts",
                "here.db",
                &did,
                "--from",
                &url,
                "--password",
                "p",
            ];
            if all {
                args.push("--all");
            }
            let ran = self.run(&args);
            self.others[at].straight();
            self.judge(&before, at, all, &ran.said);
            assert_eq!(self.has(at), before[at]);
            if self.forgotten[at] {
                self.is_wanted(&before);
            }
            if trouble.load(Ordering::SeqCst) {
                return;
            }
            if ran.ok && self.has(HERE) != self.has(at) {
                // Then what differs is newer here.
                let missed = self.missed((HERE, &self.has(HERE)), (at, &self.has(at)));
                let missed = self.untold(missed, (at, &before[at]), &ran.said);
                if !missed.is_empty() {
                    self.ill(&format!(
                        "all is said to be here, but {}",
                        missed.join("; ")
                    ));
                }
            }
        }
        // Whatever is still another there, the owner has as it is there, or decides to
        // keep it as it is here, with a word in it that is new.
        let there = self.has(at);
        for key in KEYS {
            let (ours, theirs) = (self.has(HERE).get(key).cloned(), there.get(key).cloned());
            let missed = self.missed((HERE, &self.has(HERE)), (at, &there));
            if ours != theirs && missed.iter().any(|one| one.starts_with(key)) {
                self.put(HERE, key, theirs.as_deref());
            }
        }
        self.meet(at, HERE);
    }

    /// Comes home from one of the others.
    fn come(&mut self, at: usize) {
        let url = self.others[at].url.clone();
        let (did, plc) = (self.did.clone(), self.directory.url.clone());
        self.from = at;
        let mut token = self.lives() == HERE;
        for turn in 0..12 {
            let trouble = self.trouble(at);
            let before = [self.has(0), self.has(1), self.has(2)];
            let mut args = vec![
                "move-in",
                "here.db",
                "--from",
                &url,
                "--handle",
                &did,
                "--password",
                "p",
                "--hostname",
                "here.test",
                "--plc",
                &plc,
            ];
            if token {
                args.extend(["--token", "12345-ABCDE"]);
            }
            let ran = self.run(&args);
            self.judge(&before, at, false, &ran.said);
            if ran.ok && token {
                // The answer that was lost may be the one that says which server it is.
                self.is_home(at, !trouble.load(Ordering::SeqCst));
                assert!(self.is_active(HERE) && !self.is_active(at));
                return;
            }
            if trouble.load(Ordering::SeqCst) {
                self.others[at].straight();
                if self.is_active(HERE) && self.dice.of(2) == 0 {
                    // It never hears that the account has left, and an app goes on there.
                    self.is_home(at, false);
                    self.write(at);
                    self.store(at).deactivate(&did, now()).unwrap();
                    return;
                }
                continue;
            }
            if !ran.ok {
                // Something was written there since it was copied.
                if !ran.said.contains("has been written to") {
                    self.ill("it did not come, and did not say why");
                }
                token = false;
                continue;
            }
            token = true;
            if turn < 6 && self.dice.of(4) == 0 {
                self.write(at);
            }
        }
        self.ill("it never comes");
    }

    /// Comes home by a program that this server knows nothing of: the other server's own,
    /// that sends it. Whatever is here gives way to it.
    fn is_brought(&mut self, at: usize) {
        let (did, plc) = (self.did.clone(), self.directory.url.clone());
        let (from, to) = (["one.db", "two.db"][at], self.here.url.clone());
        self.from = at;
        let before = [self.has(0), self.has(1), self.has(2)];
        let ran = self.run(&[
            "move-out",
            "--yes",
            from,
            &did,
            "--to",
            &to,
            "--password",
            "p",
            "--plc",
            &plc,
            "--replace-posts",
            "--replace-preferences",
        ]);
        self.judge(&before, at, true, &ran.said);
        if !ran.ok {
            self.ill("it was not brought");
        }
        self.is_home(at, false);
        assert!(self.is_active(HERE) && !self.is_active(at));
    }

    /// Where the account lives.
    fn lives(&self) -> usize {
        let at = self.directory.endpoint(&self.did);
        let other = self.others.iter().position(|other| other.url == at);
        other.unwrap_or(HERE)
    }

    fn step(&mut self) {
        let lives = self.lives();
        if !self.is_active(lives) {
            // A move that got as far as the directory is finished by being run again.
            return match lives {
                HERE => self.come(self.from),
                there => self.go(there),
            };
        }
        match self.dice.of(6) {
            0..=2 => self.write(lives),
            3 => {
                // An app that is still signed in at a server that it has left.
                let at = usize::try_from(self.dice.of(2)).unwrap();
                if at != lives && active(&self.store(at), &self.did) == Some(false) {
                    self.write(at);
                }
            }
            _ if lives == HERE => {
                let at = usize::try_from(self.dice.of(2)).unwrap();
                self.go(at);
            }
            4 => self.is_brought(lives),
            _ => self.come(lives),
        }
    }
}

#[test]
fn nothing_public_is_lost_or_comes_back_unasked_in_any_history() {
    let number = |name: &str, or: u64| {
        let given = std::env::var(name).ok().and_then(|n| n.parse().ok());
        given.unwrap_or(or)
    };
    let from = number("POSTS_SEED", 1);
    for seed in from..from + number("POSTS_HISTORIES", 8) {
        let mut world = World::new(seed);
        world.told.push(format!("seed {seed}"));
        for _ in 0..number("POSTS_STEPS", 24) {
            world.step();
        }
    }
}
