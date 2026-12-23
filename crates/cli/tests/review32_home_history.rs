//! Random histories of one account over three servers and one directory: it
//! writes and deletes, leaves and comes home with this program, with and without
//! its spaces, is taken to a third server by a tool that knows nothing of them,
//! gives a move up, and has any run of the program killed at any request. Each
//! run is held against a simple model of who has seen what:
//!
//! - every thing the account does to a space is an event, and each server's copy
//!   of the space has seen some of them;
//! - what a server has of a space may be replaced or deleted by a move only by
//!   what has seen all of it, or if that was asked for by name;
//! - it is then exactly what the other server has, and never half of it;
//! - if a move is done and what is there now is not what the old server had, or
//!   has not seen all that it had, the space was named in what was printed;
//! - what somebody else keeps here is never touched.
//!
//! `REVIEW32_SEED` and `REVIEW32_HISTORIES` say where to begin and how many.
//! What is not said, though nothing is lost by it, is counted and passed over: see
//! `PASSED_OVER`. With `REVIEW32_STRICT` set that is a fault as well.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod mover;
mod review31_moving;
mod review32_home;

use mover::*;
use review31_moving::Scene;
use review32_home::*;
use solarpds_space::{Member, Policy};
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::{Did, RepoPath};
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Numbers that look random and are the same for the same beginning.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Whether something that happens this often in a hundred does.
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// The servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    Here,
    Other,
    Third,
}

/// What a server has of a space.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
struct Has {
    /// Who is in it, if it is the account's own and is there.
    live: Option<Vec<String>>,
    /// The names of the account's own records in it, each of which is written
    /// once and never changed.
    notes: BTreeSet<String>,
}

/// What a server does wrong while the program runs.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fault {
    None,
    /// Its list leaves this space out.
    LeavesOut(String),
    /// Its list ends after so many, and says that this is all.
    EndsEarly(usize),
    /// Its list comes in pages of so many, with nothing of where repos stand.
    Pages(usize),
    /// It answers this method with an error for this space.
    Ill(&'static str, String),
    /// It breaks off after so many bytes of an answer to this method for this
    /// space.
    Cut(&'static str, String, usize),
}

/// What a server with a fault says, if it is not what it would.
fn faulty(fault: &Fault, pds: &Pds, req: &Req) -> Option<Reply> {
    let listed = |limit: Option<usize>| {
        let mut query = req.query.clone();
        if let Some(limit) = limit {
            query.insert("limit".into(), limit.to_string());
        }
        let asked = Req {
            method: req.method.clone(),
            nsid: req.nsid.clone(),
            query,
            who: req.who.clone(),
            body: Vec::new(),
        };
        serde_json::from_slice::<serde_json::Value>(&pds.answer(&asked).body).unwrap()
    };
    let of_it = |method: &str, uri: &str| {
        req.nsid == format!("com.atproto.space.{method}") && req.asked("space") == uri
    };
    // The stand-in does not know what to say of a repo that is not there.
    if req.nsid == "com.atproto.space.getBlob" {
        let store = pds.store();
        let who = store.account(&req.who).unwrap()?;
        let head = store.space_head(&who, space(req.asked("space"))).unwrap();
        if head.is_none() {
            return Some(Reply::error(
                400,
                "RepoNotFound",
                "Could not find repo for space",
            ));
        }
    }
    match fault {
        Fault::LeavesOut(uri) if req.nsid == LIST => {
            let mut page = listed(None);
            let all = page["spaces"].as_array_mut()?;
            all.retain(|one| one["space"] != uri.as_str());
            Some(Reply::json(&page))
        }
        Fault::EndsEarly(some) if req.nsid == LIST => {
            let mut page = listed(None);
            page["spaces"].as_array_mut()?.truncate(*some);
            page.as_object_mut()?.remove("cursor");
            Some(Reply::json(&page))
        }
        Fault::Pages(some) if req.nsid == LIST => {
            let mut page = listed(Some(*some));
            for one in page["spaces"].as_array_mut()? {
                one.as_object_mut()?.remove("data");
            }
            Some(Reply::json(&page))
        }
        Fault::Ill(method, uri) if of_it(method, uri) => Some(Reply::error(
            500,
            "InternalServerError",
            "Internal Server Error",
        )),
        Fault::Cut(method, uri, after) if of_it(method, uri) => Some(pds.answer(req).cut(*after)),
        _ => None,
    }
}

struct World {
    scene: Scene,
    third: Pds,
    dice: Dice,
    at: At,
    /// The account's own spaces.
    own: Vec<String>,
    /// All the spaces it writes in.
    all: Vec<String>,
    /// That of the one who stays here.
    theirs: String,
    /// What the one who stays here has written in the account's own spaces.
    guest: BTreeMap<String, Vec<String>>,
    /// Which events each server's copy of a space has seen.
    seen: BTreeMap<(At, String), BTreeSet<u32>>,
    /// What each server's copy has been, and what it came from was before that.
    past: BTreeMap<(At, String), BTreeSet<Has>>,
    events: u32,
    /// Those of them that made a space. They all make the same one, and as long as
    /// nobody was let in to it and nothing written, one is as good as another.
    makes: BTreeSet<u32>,
    /// What has been done, for whoever reads a failure.
    told: Vec<String>,
    /// The spaces of which what is here was given up by name since the last move.
    asked: BTreeSet<String>,
    /// The servers that a move here has been begun from since the account was
    /// last active here.
    begun: BTreeSet<At>,
    /// What the other servers answer wrongly in the next run.
    fault: Fault,
    /// The faults that other tests hold.
    known: BTreeMap<&'static str, usize>,
    strict: bool,
}

/// The event that wrote a record.
fn event_of(path: &str) -> u32 {
    path.rsplit_once("/n").unwrap().1.parse().unwrap()
}

/// What is passed over unless `REVIEW32_STRICT` is set. An account that leaves is
/// not told that the other server has something from before of a space of which
/// nothing is here: nothing of that is touched.
const PASSED_OVER: [&str; 1] = ["still-there"];

const PICTURES: [&[u8]; 3] = [b"picture one", b"picture two", b"picture three"];

impl World {
    fn new(seed: u64) -> World {
        let scene = Scene::going(&format!("h{seed}"));
        let third = third(&scene, "third");
        let own = vec![room(&scene.did, "a-shown"), room(&scene.did, "b-quiet")];
        let theirs = room(&scene.stays, "theirs");
        let mut all = own.clone();
        all.extend([theirs.clone(), room(FAR, "far")]);
        let here = scene.here();
        found(&here, &scene.stays, &theirs, &[&scene.did], false);
        write(&here, &scene.stays, &theirs, "letters", "years", &[]);
        drop(here);
        World {
            scene,
            third,
            dice: Dice(seed),
            at: At::Here,
            own,
            all,
            theirs,
            guest: BTreeMap::new(),
            seen: BTreeMap::new(),
            past: BTreeMap::new(),
            events: 0,
            makes: BTreeSet::new(),
            told: Vec::new(),
            asked: BTreeSet::new(),
            begun: BTreeSet::new(),
            fault: Fault::None,
            known: BTreeMap::new(),
            strict: std::env::var("REVIEW32_STRICT").is_ok(),
        }
    }

    fn store(&self, at: At) -> Store {
        match at {
            At::Here => self.scene.here(),
            At::Other => self.scene.other.store(),
            At::Third => self.third.store(),
        }
    }

    fn pds(&self, at: At) -> &Pds {
        match at {
            At::Here => panic!("this one is no other server"),
            At::Other => &self.scene.other,
            At::Third => &self.third,
        }
    }

    fn has(&self, at: At) -> BTreeMap<String, Has> {
        let store = self.store(at);
        self.all
            .iter()
            .map(|uri| {
                let live = self
                    .own
                    .contains(uri)
                    .then(|| members(&store, uri))
                    .flatten();
                let notes = records(&store, &self.scene.did, uri).unwrap_or_default();
                let notes = notes
                    .into_keys()
                    .filter(|path| path.starts_with(NOTE))
                    .collect();
                (uri.clone(), Has { live, notes })
            })
            .collect()
    }

    fn saw(&self, at: At, uri: &str) -> BTreeSet<u32> {
        self.seen
            .get(&(at, uri.to_owned()))
            .cloned()
            .unwrap_or_default()
    }

    /// Something is done to a space where the account is.
    fn event(&mut self, uri: &str, what: String) {
        self.events += 1;
        let event = self.events;
        self.told
            .push(format!("[{event}] at {:?}: {what} {uri}", self.at));
        self.seen
            .entry((self.at, uri.to_owned()))
            .or_default()
            .insert(event);
        let is = self.has(self.at)[uri].clone();
        self.past
            .entry((self.at, uri.to_owned()))
            .or_default()
            .insert(is);
    }

    /// Whether what a server has of a space was just this at some time.
    fn had(&self, at: At, uri: &str, what: &Has) -> bool {
        self.past
            .get(&(at, uri.to_owned()))
            .is_some_and(|past| past.contains(what))
    }

    /// Whether nothing is lost of a copy that has seen these if one takes its place
    /// that has seen those.
    fn is_in(&self, these: &BTreeSet<u32>, those: &BTreeSet<u32>) -> bool {
        these
            .difference(those)
            .all(|event| self.makes.contains(event))
    }

    #[track_caller]
    fn wrong(&self, why: &str) -> ! {
        panic!("{why}\n\nThe history:\n{}", self.told.join("\n"));
    }

    /// A fault of one of these kinds. Those in [`PASSED_OVER`] are counted, and
    /// any other is one.
    #[track_caller]
    fn known(&mut self, id: &'static str, why: &str) {
        if self.strict || !PASSED_OVER.contains(&id) {
            self.wrong(&format!("{id}: {why}"));
        }
        self.told.push(format!("({id}: {why})"));
        *self.known.entry(id).or_default() += 1;
    }

    /// The account does something in a space where it is.
    fn live(&mut self) {
        if self.dice.chance(15) {
            // Somebody else here writes in one of the account's own.
            let uri = self.dice.one(&self.own).clone();
            let wrote = self.guest.entry(uri.clone()).or_default();
            let key = format!("g{:03}", wrote.len());
            wrote.push(key.clone());
            let picture: &[u8] = PICTURES[0];
            write(
                &self.scene.here(),
                &self.scene.stays,
                &uri,
                &key,
                &key,
                &[picture],
            );
            self.told
                .push(format!("somebody else here writes {key} in {uri}"));
            return;
        }
        let uri = self.dice.one(&self.all).clone();
        let store = self.store(self.at);
        let did = self.scene.did.clone();
        let own = self.own.contains(&uri);
        let has = self.has(self.at)[&uri].clone();
        let hosted = store.hosted_space(space(&uri)).unwrap();
        if own && has.live.is_none() {
            // Made, or made again.
            let who = store.account(&did).unwrap().unwrap();
            let shown = uri.ends_with("a-shown");
            let policy = serde_json::json!({
                "$type": "com.atproto.memberspace.policy",
                "publishPolicy": shown, "publishMembers": shown,
            });
            let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
            store
                .space_create(&who, space(&uri), &Policy::read(&policy).unwrap(), now())
                .unwrap();
            if !self.has(self.at)[&uri].notes.is_empty() {
                self.wrong(&format!(
                    "made-again: {uri} is made and has records from before it left"
                ));
            }
            self.event(&uri, "makes".into());
            self.makes.insert(self.events);
            return;
        }
        match self.dice.below(if own { 12 } else { 7 }) {
            0..=4 => {
                let key = format!("n{}", self.events + 1);
                let picture = *self.dice.one(&PICTURES);
                let some = self.dice.chance(40);
                let pictures = if some { vec![picture] } else { vec![] };
                write(&store, &did, &uri, &key, &key, &pictures);
                self.event(
                    &uri,
                    format!("writes {key} ({} pictures) in", pictures.len()),
                );
            }
            5 | 6 => {
                let some: Vec<String> = has.notes.iter().cloned().collect();
                if some.is_empty() {
                    return;
                }
                let gone = if self.dice.chance(40) {
                    some
                } else {
                    vec![self.dice.one(&some).clone()]
                };
                let who = store.account(&did).unwrap().unwrap();
                let writes: Vec<SpaceWrite<'_>> = gone
                    .iter()
                    .map(|path| SpaceWrite::Delete {
                        path: RepoPath::new(path).unwrap(),
                        or_nothing: false,
                    })
                    .collect();
                store
                    .space_write(&who, space(&uri), &writes, now())
                    .unwrap()
                    .unwrap();
                self.event(&uri, format!("deletes {gone:?} in"));
            }
            7..=9 => {
                let member = Member {
                    read: true,
                    write: true,
                };
                let event = self.events + 1;
                let letters: String = event
                    .to_string()
                    .chars()
                    .map(|c| char::from(b'a' + (c as u8 - b'0')))
                    .collect();
                let who = format!("did:plc:{:a<24}", format!("member{letters}z"));
                let hosted = hosted.unwrap();
                store
                    .space_members_put(&hosted, &[(Did::new(&who).unwrap(), member)], now())
                    .unwrap();
                self.event(&uri, format!("lets {who} in to"));
            }
            _ => {
                store.space_delete(&hosted.unwrap(), now()).unwrap();
                self.event(&uri, "DELETES".into());
            }
        }
    }

    /// Runs the program, and may kill it at some request it makes. Says whether
    /// it was killed.
    fn run(&mut self, mut command: Command, kill: Option<(usize, u64)>) -> (Ran, bool) {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let child: Arc<Mutex<Option<Child>>> = Arc::default();
        let asked = Arc::new(AtomicUsize::new(0));
        let fault = std::mem::replace(&mut self.fault, Fault::None);
        {
            let (at, after) = kill.unwrap_or((usize::MAX, 0));
            let twist = |pds: Option<&Pds>| {
                let (child, asked) = (child.clone(), asked.clone());
                let (pds, fault) = (pds.cloned(), fault.clone());
                move |req: &Req| {
                    if asked.fetch_add(1, Ordering::SeqCst) == at {
                        let child = child.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_micros(after));
                            if let Some(child) = child.lock().unwrap().as_mut() {
                                _ = child.kill();
                            }
                        });
                    }
                    pds.as_ref().and_then(|pds| faulty(&fault, pds, req))
                }
            };
            self.scene.other.twist(twist(Some(&self.scene.other)));
            self.third.twist(twist(Some(&self.third)));
            self.scene.directory.twist(twist(None));
        }
        *child.lock().unwrap() = Some(command.spawn().unwrap());
        while child
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none()
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        let output = child
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .wait_with_output()
            .unwrap();
        self.scene.other.straight();
        self.third.straight();
        self.scene.directory.straight();
        // A request may still be answered.
        std::thread::sleep(Duration::from_millis(2));
        let killed = std::os::unix::process::ExitStatusExt::signal(&output.status).is_some();
        let ran = Ran::of(&output);
        assert!(!ran.said.contains("panicked"), "{}", ran.said);
        (ran, killed)
    }

    /// What goes wrong at the old server in the next run.
    fn what(&mut self) -> Fault {
        if !self.dice.chance(35) {
            return Fault::None;
        }
        let uri = self.dice.one(&self.all).clone();
        let methods = ["getLatestCommit", "getRepo", "exportSpaceMeta", "getBlob"];
        let method = *self.dice.one(&methods);
        match self.dice.below(6) {
            0 | 1 => Fault::LeavesOut(uri),
            2 => Fault::EndsEarly(self.dice.below(3)),
            3 => Fault::Pages(1 + self.dice.below(2)),
            4 => Fault::Ill(method, uri),
            _ => Fault::Cut(method, uri, self.dice.below(200)),
        }
    }

    /// Whether and when a run is killed.
    fn when(&mut self) -> Option<(usize, u64)> {
        self.dice.chance(35).then(|| {
            let at = self.dice.below(26);
            let after = match self.dice.below(3) {
                0 => 0,
                1 => self.dice.next() % 3_000,
                _ => self.dice.next() % 25_000,
            };
            (at, after)
        })
    }

    /// What somebody else keeps here is as they left it.
    fn neighbour(&self) {
        let here = self.scene.here();
        if members(&here, &self.theirs) != Some(vec![self.scene.did.clone()])
            || notes(&here, &self.scene.stays, &self.theirs) != ["letters"]
        {
            self.wrong("what somebody else keeps here is not as they left it");
        }
        for (uri, wrote) in &self.guest {
            if notes(&here, &self.scene.stays, uri) != *wrote {
                self.wrong(&format!(
                    "what somebody else wrote in {uri} is not as it was"
                ));
            }
        }
    }

    /// Holds what a run changed at `to` against what `from` had, and against who
    /// had seen what.
    fn hold(
        &mut self,
        (from, to): (At, At),
        (source, before): (&BTreeMap<String, Has>, &BTreeMap<String, Has>),
        stays: &dyn Fn(&str) -> bool,
        said: &str,
    ) {
        self.neighbour();
        let after = self.has(to);
        if to == At::Here {
            self.begun.insert(from);
        }
        for uri in self.all.clone() {
            let (was, is, theirs) = (&before[&uri], &after[&uri], &source[&uri]);
            let (saw, other) = (self.saw(to, &uri), self.saw(from, &uri));
            if was != is {
                if stays(&uri) {
                    self.wrong(&format!("{uri} was to stay as it is at {to:?}: {said}"));
                }
                // One of its own that a list leaves out, which is there.
                let gone = was.live.is_some() && is.live.is_none();
                if gone && theirs.live.is_some() && to == At::Here {
                    self.known("unasked", &format!("{uri} is deleted here: {said}"));
                    continue;
                }
                if is.notes != was.notes && is.notes != theirs.notes {
                    self.wrong(&format!(
                        "{uri} at {to:?} is neither as it was nor as at {from:?}: {:?}\n{said}",
                        is.notes
                    ));
                }
                if is.live != was.live && is.live != theirs.live {
                    self.wrong(&format!(
                        "who is in {uri} at {to:?} is neither as it was nor as at {from:?}\n{said}"
                    ));
                }
                // What there is nothing of cannot be lost: it is not there, or nobody is
                // in it, and nothing is written. Nor is what is there still, or what the
                // other had just so itself, whatever was done and undone since. But what
                // was deleted is not to come back in a space that is still there.
                let nobody = was.live.as_ref().is_none_or(|all| all.is_empty());
                let nothing = nobody && was.notes.is_empty();
                let still = was.notes.is_subset(&is.notes)
                    && was.live.as_ref().is_none_or(|all| {
                        let now = is.live.as_deref().unwrap_or_default();
                        is.live.is_some() && all.iter().all(|did| now.contains(did))
                    });
                let mut new = is.notes.difference(&was.notes);
                let back = new.any(|path| saw.contains(&event_of(path)));
                let kept = *was == Has::default()
                    || (!back && (nothing || still || self.had(from, &uri, was)));
                if !kept && !self.is_in(&saw, &other) && !self.asked.contains(&uri) {
                    let why = format!(
                        "{uri} at {to:?} had seen {saw:?} and was replaced by what had seen only \
                         {other:?} at {from:?}, unasked:\nwas {was:?}\nis {is:?}\n{said}"
                    );
                    if to == At::Here && self.begun.iter().any(|at| *at != from) {
                        self.known("given-up", &why);
                    } else if to != At::Here {
                        self.known("back-again", &why);
                    } else {
                        self.wrong(&why);
                    }
                }
            }
            // What was deleted at this server, and is there again.
            let back: Vec<&String> = is
                .notes
                .difference(&was.notes)
                .filter(|path| saw.contains(&event_of(path)))
                .collect();
            if !back.is_empty() && !self.asked.contains(&uri) && to == At::Here {
                let why =
                    format!("{back:?} was deleted at {to:?} in {uri} and is there again: {said}");
                if was.notes.is_empty() {
                    self.known("live-again", &why);
                } else {
                    self.wrong(&why);
                }
            }
            // The first half of one of its own, whose repo did not come.
            let half = is.live.is_some()
                && is.live != was.live
                && is.live == theirs.live
                && is.notes.is_empty();
            if is == theirs || half {
                // Not what wrote a record that has not come yet.
                let yet = |event: &u32| {
                    let path = format!("{NOTE}/n{event}");
                    theirs.notes.contains(&path) && !is.notes.contains(&path)
                };
                let saw = self.seen.entry((to, uri.clone())).or_default();
                if was != is {
                    saw.clear();
                }
                saw.extend(other.into_iter().filter(|event| !yet(event)));
                // Half of it has not been what the other was.
                let past = self.past.get(&(from, uri.clone())).cloned();
                let past = past.filter(|_| !half || is == theirs).unwrap_or_default();
                let mine = self.past.entry((to, uri.clone())).or_default();
                if was != is {
                    mine.clear();
                }
                mine.extend(past);
                mine.insert(is.clone());
            }
        }
    }

    /// A move that is done: what is not as it was where it came from has been
    /// named.
    fn done(&mut self, (from, to): (At, At), was: &BTreeMap<String, Has>, said: &str) {
        let is = self.has(to);
        let all_left = said.contains("--without-spaces asks");
        for uri in self.all.clone() {
            let same = is[&uri] == was[&uri];
            let all = self.saw(from, &uri).is_subset(&self.saw(to, &uri));
            if from == At::Here && !same && !all_left {
                // It says nothing of what the other server has from before.
                if was[&uri] == Has::default() {
                    self.known("still-there", &uri);
                    continue;
                }
                let nothing = was[&uri].live == is[&uri].live && was[&uri].notes.is_empty();
                if nothing && !said.contains(&uri) {
                    self.known("mixed", &format!("{uri}: {:?}", is[&uri]));
                    continue;
                }
            }
            let let_go = self.own.contains(&uri) && is[&uri].live.is_none();
            if let_go && !same && was[&uri] == Has::default() && !said.contains(&uri) {
                // One that was let go of here, and left out of a move since.
                self.known("rest", &format!("{uri}: {:?}", is[&uri]));
                continue;
            }
            let from_there = self.saw(from, &uri);
            if !self.own.contains(&uri) && was[&uri].notes.is_empty() && !said.contains(&uri) {
                // Nothing is lost by what is here staying, but what was deleted
                // there may be among it.
                let mut left = is[&uri].notes.iter();
                if !all_left && left.any(|path| from_there.contains(&event_of(path))) {
                    self.known("deleted-there", &format!("{uri}: {:?}", is[&uri]));
                }
                continue;
            }
            if !same && !all && !all_left && !said.contains(&uri) {
                self.wrong(&format!(
                    "{uri} is not at {to:?} as it was at {from:?}, which had seen {:?} and not \
                     only {:?}, and nothing says so:\nwas {:?}\nis {:?}\n{said}",
                    self.saw(from, &uri),
                    self.saw(to, &uri),
                    was[&uri],
                    is[&uri]
                ));
            }
        }
        let at =
            [At::Here, At::Other, At::Third].map(|at| active(&self.store(at), &self.scene.did));
        if at.iter().filter(|at| **at == Some(true)).count() != 1 {
            self.wrong(&format!("it is active at {at:?}"));
        }
        // Every picture that what came names is there.
        let store = self.store(to);
        let who = store.account(&self.scene.did).unwrap().unwrap();
        let mut missing = Vec::new();
        store
            .space_missing_blobs(&who, &mut |cid, space| {
                missing.push((cid.to_string(), space.to_owned()));
            })
            .unwrap();
        for (cid, space) in missing {
            if !all_left && !said.contains(&format!("{space} is left at")) {
                let had = is.get(&space) == was.get(&space);
                if had {
                    self.wrong(&format!("{cid} of {space} is not at {to:?}:\n{said}"));
                }
            }
        }
        self.at = to;
        self.asked.clear();
        self.begun.clear();
    }

    /// Whether the directory names this server.
    fn is_named_here(&self) -> bool {
        self.scene.directory.endpoint(&self.scene.did) == "https://here.test"
    }

    /// Goes from here to the other server.
    fn leave(&mut self) {
        let without = self.dice.chance(20);
        let (mut leave, mut replace) = (BTreeSet::<String>::new(), BTreeSet::<String>::new());
        let mut let_go = BTreeSet::<String>::new();
        self.told
            .push(format!("LEAVES for Other, without spaces: {without}"));
        let mut all_said = String::new();
        let first = self.has(At::Here);
        for round in 0.. {
            if round == 30 {
                self.wrong(&format!("move-out does not come to an end:\n{all_said}"));
            }
            let kill = if round < 6 { self.when() } else { None };
            let (before, here) = (self.has(At::Other), self.has(At::Here));
            let named = self.is_named_here();
            let mut command = solarpds(&self.scene.dir, &self.scene.out_args());
            if without {
                command.arg("--without-spaces");
            }
            for uri in &leave {
                command.args(["--leave-space", uri]);
            }
            for uri in &replace {
                command.args(["--replace-space", uri]);
            }
            for uri in &let_go {
                command.args(["--let-go", uri]);
            }
            self.asked.extend(replace.iter().cloned());
            let (ran, killed) = self.run(command, kill);
            all_said += &ran.said;
            self.told.push(format!(
                "  move-out leave {leave:?} replace {replace:?} let go {let_go:?} {} {}",
                if killed {
                    format!("killed at {kill:?}")
                } else {
                    format!("ok {}", ran.ok)
                },
                if named { "" } else { "(finishing)" }
            ));
            let left = leave.clone();
            self.hold(
                (At::Here, At::Other),
                (&here, &before),
                &move |uri| without || left.contains(uri),
                &ran.said,
            );
            // What is here stays, but that its own spaces are let go of once the
            // other server has seen all that was done here.
            let now = self.has(At::Here);
            for uri in &self.all {
                if now[uri].notes != here[uri].notes {
                    self.wrong(&format!("{uri} has other records here after move-out"));
                }
                if now[uri].live != here[uri].live {
                    let there = self.has(At::Other)[uri].live.is_some()
                        && (self.had(At::Other, uri, &here[uri])
                            || self.is_in(&self.saw(At::Here, uri), &self.saw(At::Other, uri)));
                    if without
                        || leave.contains(uri)
                        || now[uri].live.is_some()
                        || (!there && !let_go.contains(uri))
                    {
                        self.wrong(&format!("{uri} was let go of here:\n{}", ran.said));
                    }
                }
            }
            if ran.ok {
                break;
            }
            if killed {
                continue;
            }
            let mut any = false;
            for uri in self.all.clone() {
                if ran.said.contains(&format!("--replace-space {uri} to have")) {
                    // Nothing was changed at either server by a run that asks.
                    if self.has(At::Other) != before || now != here {
                        self.wrong(&format!("something was changed first:\n{}", ran.said));
                    }
                    self.told.push(format!("    asks of {uri}"));
                    if self.dice.chance(50) {
                        leave.insert(uri);
                    } else {
                        replace.insert(uri);
                    }
                    any = true;
                } else if ran.said.contains(&format!("{uri} is not let go of here")) {
                    self.told.push(format!("    does not let go of {uri}"));
                    any |= let_go.insert(uri);
                }
            }
            if !any {
                self.wrong(&format!("move-out stopped: {}", ran.said));
            }
        }
        self.done((At::Here, At::Other), &first, &all_said);
    }

    /// Comes here. Says whether it did, or gave it up.
    fn come(&mut self) {
        let from = self.at;
        let without = self.dice.chance(12);
        let (mut leave, mut replace) = (BTreeSet::<String>::new(), BTreeSet::<String>::new());
        self.told.push(format!(
            "COMES here from {from:?}, without spaces: {without}"
        ));
        let mut all_said = String::new();
        for round in 0.. {
            if round == 40 {
                self.wrong(&format!("move-in does not come to an end:\n{all_said}"));
            }
            if round > 0 && self.dice.chance(12) {
                self.told.push("GIVES UP coming here".into());
                return;
            }
            // The first run.
            let kill = if round < 8 { self.when() } else { None };
            let mut words: Vec<String> = in_from(&self.scene, self.pds(from))
                .into_iter()
                .map(str::to_owned)
                .collect();
            if without {
                words.push("--without-spaces".into());
            }
            for uri in &leave {
                words.extend(["--leave-space".into(), uri.clone()]);
            }
            for uri in replace.iter().filter(|_| !without) {
                words.extend(["--replace-space".into(), uri.clone()]);
            }
            self.asked.extend(replace.iter().cloned());
            if round < 8 {
                self.fault = self.what();
            }
            let fault = self.fault.clone();
            let before = self.has(At::Here);
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let command = solarpds(&self.scene.dir, &words);
            let (ran, killed) = self.run(command, kill);
            all_said += &ran.said;
            self.told.push(format!(
                "  move-in leave {leave:?} replace {replace:?} {fault:?} {}",
                if killed {
                    format!("killed at {kill:?}")
                } else {
                    format!("ok {}", ran.ok)
                },
            ));
            let left = leave.clone();
            let stays = move |uri: &str| without || left.contains(uri);
            self.hold(
                (from, At::Here),
                (&self.has(from), &before),
                &stays,
                &ran.said,
            );
            if killed {
                continue;
            }
            if !ran.ok {
                // What is offered is taken.
                let mut any = false;
                for uri in self.all.clone() {
                    if !ran.said.contains(&format!("--replace-space {uri} to have")) {
                        continue;
                    }
                    any = true;
                    self.told.push(format!("    asks of {uri}"));
                    self.export(&ran.said, &uri);
                    if self.dice.chance(50) {
                        leave.insert(uri);
                    } else {
                        replace.insert(uri);
                    }
                }
                if !any && fault == Fault::None {
                    self.wrong(&format!("move-in stopped: {}", ran.said));
                }
                continue;
            }
            // Something may be done in between.
            for _ in 0..self.dice.below(6).saturating_sub(3) {
                self.live();
            }
            let second = ran
                .said
                .lines()
                .find_map(|line| line.strip_prefix("  solarpds move-in "))
                .unwrap_or_else(|| self.wrong(&format!("no second command: {}", ran.said)))
                .replace("<password>", "the-password")
                .replace("<code>", "12345");
            if self.finish(from, &second, &stays, &mut all_said) {
                self.done((from, At::Here), &self.has(from), &all_said);
                return;
            }
        }
    }

    /// The second run, until it is done or says that the first has to be run
    /// again.
    fn finish(
        &mut self,
        from: At,
        second: &str,
        stays: &dyn Fn(&str) -> bool,
        all_said: &mut String,
    ) -> bool {
        for round in 0.. {
            if round == 30 {
                self.wrong(&format!(
                    "the second run does not come to an end:\n{all_said}"
                ));
            }
            let kill = if round < 5 { self.when() } else { None };
            if round < 5 {
                self.fault = self.what();
            }
            let fault = self.fault.clone();
            let before = self.has(At::Here);
            let mut command = Command::new("sh");
            command.current_dir(&self.scene.dir.0).args([
                "-c",
                &format!("exec {} move-in {second}", env!("CARGO_BIN_EXE_solarpds")),
            ]);
            let named = self.is_named_here();
            let (ran, killed) = self.run(command, kill);
            *all_said += &ran.said;
            self.told.push(format!(
                "  second run {fault:?} {} {}",
                if killed {
                    format!("killed at {kill:?}")
                } else {
                    format!("ok {}", ran.ok)
                },
                if named { "(finishing)" } else { "" },
            ));
            self.hold(
                (from, At::Here),
                (&self.has(from), &before),
                stays,
                &ran.said,
            );
            if ran.ok {
                // What a list left out in this run nobody could know of.
                if matches!(fault, Fault::LeavesOut(_) | Fault::EndsEarly(_)) {
                    *all_said += &self.all.join(" ");
                }
                return true;
            }
            if killed {
                // It may go on being used where it was. Once it is active here too,
                // what is done there is not brought: `docs/identity.md` says so.
                let is = |at| active(&self.store(at), &self.scene.did) == Some(true);
                let there = is(from) && !is(At::Here);
                if there && self.dice.chance(40) {
                    self.live();
                }
                continue;
            }
            if !named && fault != Fault::None {
                return false;
            }
            if !named && ran.said.contains("without --token") {
                return false;
            }
            self.wrong(&format!("the second run stopped: {}", ran.said));
        }
        false
    }

    /// The command that is offered for keeping what is here does.
    fn export(&self, said: &str, uri: &str) {
        let Some(at) = said.find("`solarpds spaces export ") else {
            return;
        };
        let line = said[at + 1..].split('`').next().unwrap();
        if !line.contains(uri) {
            return;
        }
        let file = self.scene.dir.file("kept.star");
        _ = std::fs::remove_file(&file);
        let line = line
            .strip_prefix("solarpds")
            .unwrap()
            .replace("<file>", "kept.star");
        let ran = Command::new("sh")
            .current_dir(&self.scene.dir.0)
            .args(["-c", &format!("{}{line}", env!("CARGO_BIN_EXE_solarpds"))])
            .output()
            .unwrap();
        if !ran.status.success() || file.metadata().map_or(0, |file| file.len()) == 0 {
            self.wrong(&format!("{line} did not work: {}", Ran::of(&ran).said));
        }
    }

    /// Another tool takes it from one of the other two to the other.
    fn other_tool(&mut self) {
        let (from, to) = match self.at {
            At::Other => (At::Other, At::Third),
            _ => (At::Third, At::Other),
        };
        self.told
            .push(format!("ANOTHER TOOL takes it from {from:?} to {to:?}"));
        moved_by_another_tool(&self.scene, self.pds(from), self.pds(to));
        self.at = to;
    }

    fn go(&mut self) {
        for _ in 0..3 {
            self.live();
        }
        for _ in 0..7 {
            match self.at {
                At::Here => self.leave(),
                _ if self.dice.chance(25) => self.other_tool(),
                _ => self.come(),
            }
            for _ in 0..self.dice.below(5) {
                self.live();
            }
        }
        let args = ["spaces", "check", "here.db"];
        let ran = Ran::of(&solarpds(&self.scene.dir, &args).output().unwrap());
        // A move that was given up may have left some pictures out.
        let given_up = !self.begun.is_empty() && ran.said.contains("nothing is damaged");
        if !ran.ok && !given_up {
            self.wrong(&format!("the store is not whole: {}", ran.said));
        }
    }
}

#[test]
fn nothing_is_lost_or_comes_back_unasked_in_any_history() {
    let number = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(or)
    };
    let (seed, histories) = (number("REVIEW32_SEED", 1), number("REVIEW32_HISTORIES", 6));
    let mut known: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failed = Vec::new();
    for seed in seed..seed + histories {
        let done = std::panic::catch_unwind(|| {
            let mut world = World::new(seed);
            world.go();
            if std::env::var("REVIEW32_TELL").is_ok() {
                println!("{seed}:\n{}", world.told.join("\n"));
            }
            world.known
        });
        match done {
            Ok(some) => {
                for (id, times) in some {
                    *known.entry(id).or_default() += times;
                }
            }
            Err(_) => failed.push(seed),
        }
    }
    println!("{histories} histories; seen on the way: {known:?}; failed: {failed:?}");
    assert!(failed.is_empty(), "failed with the seeds {failed:?}");
}
