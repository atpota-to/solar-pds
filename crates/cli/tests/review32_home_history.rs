//! Random histories of one account over three servers and one directory. Each of
//! the three is one of this program's own, so that a move may be made by either
//! end of it, and is another server to the two others. The account writes and
//! deletes, makes spaces and deletes them, moves with and without its spaces, is
//! taken along by a tool that knows nothing of them, gives a move up and goes on
//! where it was, and has any run of the program killed at any request. A store is
//! put back from a copy. Each run is held against a simple model of who has seen
//! what:
//!
//! - every thing the account does to a space is an event, and each server's copy
//!   of the space has seen some of them;
//! - what a server has of a space may be replaced or deleted by a move only by
//!   what has seen all of it, or if that was asked for by name;
//! - it is then exactly what the other server has, and never half of it;
//! - if a move is done and what is there now is not what the old server had, or
//!   has not seen all that it had, the space was named in what was printed;
//! - some of what is printed can be held against what is so;
//! - what somebody else keeps here is never touched, nor what a server has that
//!   the move has nothing to do with.
//!
//! `REVIEW32_SEED` and `REVIEW32_HISTORIES` say where to begin and how many. With
//! `REVIEW32_TELL` set each history is told, and with `REVIEW32_ASKS` how often a
//! question was asked that whoever knows it all would not have had to. What
//! `REVIEW32_PRELOAD` names is loaded into the program and is to kill it at that
//! one of its writes that `KILL_AT_WRITE` says.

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
use solarpds_testkit::run;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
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

/// The servers. Somebody else has an account at the first, and stays there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    Here,
    Other,
    Third,
}

const SERVERS: [At; 3] = [At::Here, At::Other, At::Third];

impl At {
    /// The name it is reached by.
    fn host(self) -> &'static str {
        match self {
            At::Here => "here.test",
            At::Other => "other.test",
            At::Third => "third.test",
        }
    }

    /// Its address, as an identity names it.
    fn address(self) -> String {
        format!("https://{}", self.host())
    }

    /// Its store's file.
    fn db(self) -> &'static str {
        match self {
            At::Here => "here.db",
            At::Other => "other.db",
            At::Third => "third.db",
        }
    }
}

/// What a server has of a space.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
struct Has {
    /// Who is in it, if it is the account's own and is there, and whether that is
    /// shown.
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
    /// It answers this method with an error, for whatever space.
    AllIll(&'static str),
}

/// What a server with a fault says, if it is not what it would. One that `hides`
/// what is empty has no repo where nothing is written.
fn faulty(fault: &Fault, hides: bool, at: At, pds: &Pds, req: &Req) -> Option<Reply> {
    let listed = |limit: Option<usize>| {
        let mut query = req.query.clone();
        if let Some(limit) = limit {
            query.insert("limit".into(), limit.to_string());
        }
        let asked = Req {
            method: req.method.clone(),
            nsid: req.nsid.clone(),
            query,
            headers: BTreeMap::new(),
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
    if req.nsid == "com.atproto.identity.getRecommendedDidCredentials" {
        let mut said: serde_json::Value = serde_json::from_slice(&pds.answer(req).body).unwrap();
        said["services"]["atproto_pds"]["endpoint"] = at.address().into();
        return Some(Reply::json(&said));
    }
    let of_repo = ["getLatestCommit", "getRepo"].map(|name| format!("com.atproto.space.{name}"));
    if hides && of_repo.contains(&req.nsid) {
        let store = pds.store();
        let who = store.account(&req.who).unwrap()?;
        let head = store.space_head(&who, space(req.asked("space"))).unwrap();
        if head.is_some_and(|head| head.data == solarpds_store::space::nothing_written()) {
            return Some(Reply::error(400, "RepoNotFound", "Could not find repo"));
        }
    }
    match fault {
        Fault::None if hides && req.nsid == LIST => {
            let mut page = listed(None);
            for one in page["spaces"].as_array_mut()? {
                let one = one.as_object_mut()?;
                one.remove("data");
                one.remove("repoRev");
            }
            Some(Reply::json(&page))
        }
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
        Fault::AllIll(method) if req.nsid.ends_with(&format!(".{method}")) => Some(Reply::error(
            500,
            "InternalServerError",
            "Internal Server Error",
        )),
        _ => None,
    }
}

/// Which events each server's copy of a space has seen.
type Seen = BTreeMap<(At, String), BTreeSet<u32>>;
/// What each server's copy has been, and what it came from was before that.
type Past = BTreeMap<(At, String), BTreeSet<Has>>;

/// A copy of a server's store, with what is known of it.
struct Copied {
    dir: PathBuf,
    seen: Seen,
    past: Past,
    deleted: BTreeSet<(At, String)>,
    guest: BTreeMap<String, Vec<String>>,
    /// How often the account had moved by then.
    moves: u32,
}

/// What a server that was put back had seen of a space and no longer has, and what
/// its copy had been. If anything became of the space there since, it says the same
/// as one where all of that was changed again.
#[derive(Default)]
struct Forgot {
    seen: BTreeSet<u32>,
    past: BTreeSet<Has>,
    /// Whether anything became of the space there since.
    since: bool,
}

struct World {
    scene: Scene,
    servers: [Pds; 3],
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
    seen: Seen,
    /// What of that nothing but the server's own store tells: what was brought was
    /// what it had, so it stands as it did, and another server that asks cannot know
    /// what became of it in between.
    faint: Seen,
    past: Past,
    /// The spaces of its own that a server knows to be deleted, and did not only
    /// let go of.
    deleted: BTreeSet<(At, String)>,
    events: u32,
    /// Those of them that made a space. They all make the same one, and as long as
    /// nobody was let in to it and nothing written, one is as good as another.
    makes: BTreeSet<u32>,
    /// What has been done, for whoever reads a failure.
    told: Vec<String>,
    /// The spaces of which what a server has was given up by name since the
    /// account was last active there.
    asked: BTreeSet<(At, String)>,
    /// Where the account went on with what a server had of a space from before, since
    /// it was told to leave there what it had where it came from: which server that
    /// was, and what its copy had seen. All but that one hear of what was chosen.
    chosen: BTreeMap<(At, String), (At, BTreeSet<u32>)>,
    /// What was seen of a space of its own that was deleted at a server, once the
    /// account has left that: nothing is known of it there any more.
    over: Seen,
    /// What a server that was put back does not know any more of a space.
    forgot: BTreeMap<(At, String), Forgot>,
    /// The spaces that a server still has as the account left it, which no other was
    /// told of: it moved with a tool that knows of none, or was told to leave them.
    apart: BTreeSet<(At, String)>,
    /// How often the account has moved.
    moves: u32,
    /// The copies that were made of stores.
    copies: BTreeMap<At, Copied>,
    /// The servers whose store was put back from one.
    old: BTreeSet<At>,
    /// The server that says of a repo with nothing in it that there is none.
    hides: Option<At>,
    /// The spaces in which the account had no repo at a server when the last run
    /// began, or one of which that server says so.
    bare: BTreeSet<(At, String)>,
    /// Whether that run was one of `move-out`, which asks another server what it
    /// has. What that deleted of the account's own it says no more of than what it
    /// never had, and what is here goes there all the same.
    out: bool,
    /// What the other server answers wrongly in the next run.
    fault: Fault,
    /// How many questions were asked, and how many of those need not have been.
    asks: [usize; 2],
}

/// A policy by which who is in the space is shown in it, or is not.
fn policy(shown: bool) -> Policy {
    let policy = serde_json::json!({
        "$type": "com.atproto.memberspace.policy",
        "publishPolicy": shown, "publishMembers": shown,
    });
    Policy::read(&solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap()).unwrap()
}

/// The event that let somebody in.
fn let_in_by(did: &str) -> Option<u32> {
    let letters = did.strip_prefix("did:plc:member2")?.split('z').next()?;
    let digits: String = letters
        .chars()
        .map(|c| char::from(c as u8 - b'a' + b'0'))
        .collect();
    digits.parse().ok()
}

/// The event that wrote a record.
fn event_of(path: &str) -> u32 {
    path.rsplit_once("/n").unwrap().1.parse().unwrap()
}

const PICTURES: [&[u8]; 3] = [b"picture one", b"picture two", b"picture three"];

/// Copies a folder, or a file.
fn copy(from: &Path, to: &Path) {
    if !from.is_dir() {
        std::fs::copy(from, to).unwrap();
        return;
    }
    std::fs::create_dir_all(to).unwrap();
    for file in std::fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        copy(&file.path(), &to.join(file.file_name()));
    }
}

impl World {
    fn new(seed: u64) -> World {
        let scene = Scene::going(&format!("h{seed}"));
        let servers = [
            Pds::start(&scene.dir, "here", &scene.directory),
            scene.other.clone(),
            third(&scene, "third"),
        ];
        let own = vec![room(&scene.did, "a-shown"), room(&scene.did, "b-quiet")];
        let theirs = room(&scene.stays, "theirs");
        let mut all = own.clone();
        all.extend([theirs.clone(), room(FAR, "far")]);
        let here = scene.here();
        found(&here, &scene.stays, &theirs, &[&scene.did], false);
        write(&here, &scene.stays, &theirs, "letters", "years", &[]);
        drop(here);
        let mut dice = Dice(seed);
        let hides = dice.chance(40).then(|| *dice.one(&SERVERS));
        World {
            scene,
            servers,
            dice,
            at: At::Here,
            own,
            all,
            theirs,
            guest: BTreeMap::new(),
            seen: BTreeMap::new(),
            faint: BTreeMap::new(),
            past: BTreeMap::new(),
            deleted: BTreeSet::new(),
            events: 0,
            makes: BTreeSet::new(),
            told: vec![format!("({hides:?} hides what is empty)")],
            asked: BTreeSet::new(),
            chosen: BTreeMap::new(),
            forgot: BTreeMap::new(),
            over: Seen::new(),
            apart: BTreeSet::new(),
            moves: 0,
            copies: BTreeMap::new(),
            old: BTreeSet::new(),
            hides,
            bare: BTreeSet::new(),
            out: false,
            fault: Fault::None,
            asks: [0; 2],
        }
    }

    fn pds(&self, at: At) -> &Pds {
        &self.servers[at as usize]
    }

    fn store(&self, at: At) -> Store {
        self.pds(at).store()
    }

    fn is_active(&self, at: At) -> Option<bool> {
        active(&self.store(at), &self.scene.did)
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
                    .flatten()
                    .map(|mut all| {
                        let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
                        if hosted.policy().unwrap().record().is_some() {
                            all.push("shown".into());
                        }
                        all
                    });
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
        self.faint.remove(&(self.at, uri.to_owned()));
        self.changed(self.at, uri);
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
        let of = (at, uri.to_owned());
        let forgot = self.forgot.get(&of).filter(|forgot| forgot.since);
        self.past.get(&of).is_some_and(|past| past.contains(what))
            || forgot.is_some_and(|forgot| forgot.past.contains(what))
    }

    /// What a server seems to have seen, to whoever asks it.
    fn tells(&self, at: At, uri: &str) -> BTreeSet<u32> {
        let mut saw = self.saw(at, uri);
        if let Some(forgot) = self.forgot.get(&(at, uri.to_owned()))
            && forgot.since
        {
            saw.extend(&forgot.seen);
        }
        saw
    }

    /// Something became of a space at a server.
    fn changed(&mut self, at: At, uri: &str) {
        if let Some(forgot) = self.forgot.get_mut(&(at, uri.to_owned())) {
            forgot.since = true;
        }
    }

    /// Whether nothing is lost of a copy that has seen these if one takes its place
    /// that has seen those.
    fn is_in(&self, these: &BTreeSet<u32>, those: &BTreeSet<u32>) -> bool {
        these
            .difference(those)
            .all(|event| self.makes.contains(event))
    }

    /// Keeps what the program said, if a history is to be told with it.
    fn said(&mut self, said: &str) {
        if std::env::var("REVIEW32_SAID").is_ok() {
            let lines = said.lines().map(|line| format!("      | {line}"));
            self.told.extend(lines);
        }
    }

    #[track_caller]
    fn wrong(&self, why: &str) -> ! {
        panic!("{why}\n\nThe history:\n{}", self.told.join("\n"));
    }

    /// The account does something in a space where it is.
    fn live(&mut self) {
        // Whoever stays here is told of nothing by a store that was put back.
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
            store
                .space_create(&who, space(&uri), &policy(uri.ends_with("a-shown")), now())
                .unwrap();
            if !self.has(self.at)[&uri].notes.is_empty() {
                self.wrong(&format!(
                    "made-again: {uri} is made and has records from before it left"
                ));
            }
            self.deleted.remove(&(self.at, uri.clone()));
            self.event(&uri, "makes".into());
            self.makes.insert(self.events);
            return;
        }
        match self.dice.below(if own { 15 } else { 7 }) {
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
                let who = format!("did:plc:{:a<24}", format!("member2{letters}z"));
                let hosted = hosted.unwrap();
                store
                    .space_members_put(&hosted, &[(Did::new(&who).unwrap(), member)], now())
                    .unwrap();
                self.event(&uri, format!("lets {who} in to"));
            }
            10 | 11 => {
                store.space_delete(&hosted.unwrap(), now()).unwrap();
                self.deleted.insert((self.at, uri.clone()));
                self.event(&uri, "DELETES".into());
            }
            12 | 13 => {
                let mut all = has.live.unwrap();
                all.retain(|did| did != "shown");
                if all.is_empty() {
                    return;
                }
                let gone = self.dice.one(&all).clone();
                let gone = Did::new(&gone).unwrap();
                store
                    .space_members_remove(&hosted.unwrap(), &[gone], now())
                    .unwrap();
                self.event(&uri, format!("puts {gone} out of"));
            }
            _ => {
                let shown = !has.live.unwrap().contains(&"shown".to_owned());
                store
                    .space_update(&hosted.unwrap(), &policy(shown), now())
                    .unwrap();
                self.event(&uri, format!("shows who is in ({shown})"));
            }
        }
    }

    /// Runs the program, and may kill it at some request it makes. Says whether
    /// it was killed.
    fn run(&mut self, mut command: Command, kill: Option<(usize, u64)>) -> (Ran, bool) {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        self.bare.clear();
        for at in SERVERS {
            let store = self.store(at);
            for uri in &self.all {
                let repo = records(&store, &self.scene.did, uri);
                let own = self.own.contains(uri) && members(&store, uri).is_none();
                let hidden = self.hides == Some(at) || (self.out && own);
                if repo.is_none_or(|all| all.is_empty() && hidden) {
                    self.bare.insert((at, uri.clone()));
                }
            }
        }
        let mut kill = kill;
        if let (Some(_), Ok(preload)) = (kill, std::env::var("REVIEW32_PRELOAD"))
            && self.dice.chance(60)
        {
            let most = 1 << self.dice.below(12);
            let at = 1 + self.dice.below(most);
            command.env("LD_PRELOAD", preload);
            command.env("KILL_AT_WRITE", at.to_string());
            kill = None;
        }
        let child: Arc<Mutex<Option<Child>>> = Arc::default();
        let asked = Arc::new(AtomicUsize::new(0));
        let fault = std::mem::replace(&mut self.fault, Fault::None);
        let (at, after) = kill.unwrap_or((usize::MAX, 0));
        let twist = |of: Option<At>| {
            let (child, asked, fault) = (child.clone(), asked.clone(), fault.clone());
            let of = of.map(|of| (of, self.hides == Some(of), self.pds(of).clone()));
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
                let (of, hides, pds) = of.as_ref()?;
                faulty(&fault, *hides, *of, pds, req)
            }
        };
        for of in SERVERS {
            self.pds(of).twist(twist(Some(of)));
        }
        self.scene.directory.twist(twist(None));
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
        for of in SERVERS {
            self.pds(of).straight();
        }
        self.scene.directory.straight();
        // A request may still be answered.
        std::thread::sleep(Duration::from_millis(2));
        let killed = std::os::unix::process::ExitStatusExt::signal(&output.status).is_some();
        let ran = Ran::of(&output);
        assert!(!ran.said.contains("panicked"), "{}", ran.said);
        (ran, killed)
    }

    /// What goes wrong at the other server in the next run.
    fn what(&mut self, leaving: bool) -> Fault {
        if !self.dice.chance(35) {
            return Fault::None;
        }
        let uri = self.dice.one(&self.all).clone();
        let methods = ["getLatestCommit", "getRepo", "exportSpaceMeta", "getBlob"];
        let method = *self.dice.one(&methods);
        let takes = ["importSpaceMeta", "importRepo", "uploadBlob", "deleteSpace"];
        if leaving && self.dice.chance(25) {
            return Fault::AllIll(self.dice.one(&takes));
        }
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
        for uri in self.all.clone() {
            let (was, is, theirs) = (&before[&uri], &after[&uri], &source[&uri]);
            let (mut saw, mut other) = (self.saw(to, &uri), self.tells(from, &uri));
            if let Some((_, knew)) = self
                .chosen
                .get(&(from, uri.clone()))
                .filter(|(left, _)| *left != to)
            {
                other.extend(knew);
            }
            if let (true, Some(faint)) = (self.out, self.faint.get(&(to, uri.clone()))) {
                saw.retain(|event| !faint.contains(event));
            }
            if let Some(over) = self.over.get(&(to, uri.clone())) {
                saw.retain(|event| !over.contains(event));
            }
            let asked = self.asked.contains(&(to, uri.clone()));
            if was != is {
                self.changed(to, &uri);
                self.over.remove(&(to, uri.clone()));
                if stays(&uri) {
                    self.wrong(&format!("{uri} was to stay as it is at {to:?}: {said}"));
                }
                // One of its own that a list leaves out, which is there.
                let gone = was.live.is_some() && is.live.is_none();
                if gone && theirs.live.is_some() {
                    self.wrong(&format!("{uri} is deleted at {to:?}, unasked: {said}"));
                }
                // A space of its own that is made anew starts with nothing in it, and
                // the repo follows.
                let anew = is.notes.is_empty() && was.live.is_none() && is.live.is_some();
                if is.notes != was.notes && is.notes != theirs.notes && !anew {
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
                let who = |has: &Has| has.live.clone().unwrap_or_default();
                let let_in = who(is).into_iter().filter(|did| !who(was).contains(did));
                let back = new.any(|path| saw.contains(&event_of(path)))
                    || let_in
                        .filter_map(|did| let_in_by(&did))
                        .any(|by| saw.contains(&by));
                // Where there is no repo there is nothing to tell it by that the space was
                // deleted and made again.
                let bare = self.bare.contains(&(to, uri.clone()));
                // Nor is there anything to tell it by that somebody was let in and put
                // out again there, if this server did not hear of it.
                let who_only = self.out
                    && was.notes == is.notes
                    && self.apart.contains(&(to, uri.clone()))
                    && self.had(from, &uri, was);
                let kept = *was == Has::default()
                    || who_only
                    || (!back && (nothing || still))
                    || ((!back || bare) && self.had(from, &uri, was));
                // A server that was put back, and has nothing of it in somebody else's
                // space, says the same as one where all of it was deleted.
                let lost = self.old.contains(&from)
                    && !self.own.contains(&uri)
                    && self.bare.contains(&(from, uri.clone()));
                if !kept && !self.is_in(&saw, &other) && !asked && !lost {
                    self.wrong(&format!(
                        "{uri} at {to:?} had seen {saw:?} and was replaced by what had seen only \
                         {other:?} at {from:?}, unasked:\nwas {was:?}\nis {is:?}\n{said}"
                    ));
                }
                if self.own.contains(&uri) {
                    match is.live {
                        Some(_) => self.deleted.remove(&(to, uri.clone())),
                        None => self.deleted.insert((to, uri.clone())),
                    };
                }
            }
            // What was deleted at this server, and is there again.
            let back: Vec<&String> = is
                .notes
                .difference(&was.notes)
                .filter(|path| saw.contains(&event_of(path)))
                .collect();
            // Where there is nothing at all there is nothing to tell that by.
            let bare = self.bare.contains(&(to, uri.clone()));
            if !back.is_empty() && !asked && !bare && !self.is_in(&saw, &other) {
                self.wrong(&format!(
                    "{back:?} was deleted at {to:?} in {uri} and is there again: {said}"
                ));
            }
            // The first half of one of its own, whose repo did not come.
            let half = is.live.is_some()
                && is.live != was.live
                && is.live == theirs.live
                && is.notes.is_empty();
            if is == theirs {
                self.apart.remove(&(to, uri.clone()));
            }
            if is == theirs || half {
                // Not what wrote a record that has not come yet.
                let yet = |event: &u32| {
                    let path = format!("{NOTE}/n{event}");
                    theirs.notes.contains(&path) && !is.notes.contains(&path)
                };
                let faint = self.faint.entry((to, uri.clone())).or_default();
                // One that was let go of and comes back as it was stands as it did, too.
                let stood = was.live.is_none() || was.live == is.live;
                if was.notes == is.notes && stood {
                    let saw = self.seen.get(&(to, uri.clone()));
                    let new = other
                        .iter()
                        .filter(|event| !saw.is_some_and(|saw| saw.contains(event)));
                    faint.extend(new.copied());
                } else {
                    faint.clear();
                }
                let saw = self.seen.entry((to, uri.clone())).or_default();
                // Whoever says that the one is to take the place of the other knows both,
                // and what nothing can be told of is not known to be gone.
                if was != is && !asked && !bare {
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

    /// Holds what the program said of spaces, when it ran at `ran` and asked
    /// `other`, against what is so. Of that server it speaks as of what it had
    /// `then`, and of this one as of what it had `before`.
    fn so(
        &self,
        (ran, other): (At, At),
        (before, then): (&BTreeMap<String, Has>, &BTreeMap<String, Has>),
        said: &str,
    ) {
        let (is, there) = (self.has(ran), self.has(other));
        for uri in &self.all {
            let lines = said.lines().filter(|line| line.contains(uri.as_str()));
            let own = self.own.contains(uri);
            for line in lines {
                let so = if line.contains("has been deleted at") {
                    self.deleted.contains(&(other, uri.clone())) && then[uri].live.is_none()
                } else if line.contains(" has nothing of ") && line.contains(" any more") {
                    then[uri].notes.is_empty()
                } else if line.starts_with("copied what") {
                    is[uri] == then[uri]
                } else if line.contains("nothing is here of it that has not been there") {
                    self.is_in(&self.saw(ran, uri), &self.tells(other, uri))
                        || self.had(other, uri, &before[uri])
                } else if line.contains("is deleted there too") {
                    there[uri].live.is_none()
                } else if line.contains("is here, and not at") {
                    then[uri].live.is_none() && (own || then[uri].notes.is_empty())
                } else {
                    continue;
                };
                if !so {
                    self.wrong(&format!(
                        "at {ran:?} it said of what is at {other:?}, which is not so:\n  {line}\n\
                         here {:?}\nthere {:?}",
                        is[uri], then[uri]
                    ));
                }
            }
        }
    }

    /// Counts a question about a space, of which what is at `to` may be replaced
    /// by what is at `from`, and whether it was one: whoever has seen all that the
    /// other has is the later.
    fn asks(&mut self, (from, to): (At, At), uri: &str) {
        let (one, other) = (self.saw(from, uri), self.saw(to, uri));
        let clear = self.is_in(&one, &other) || self.is_in(&other, &one);
        self.asks[usize::from(clear)] += 1;
        self.told.push(format!(
            "    asks of {uri}{}",
            if clear {
                format!(", and need not have: {one:?} at {from:?}, {other:?} at {to:?}")
            } else {
                String::new()
            }
        ));
    }

    /// A move that is done: what is not as it was where it came from has been
    /// named.
    fn done(
        &mut self,
        (from, to): (At, At),
        was: &BTreeMap<String, Has>,
        left: &BTreeSet<String>,
        said: &str,
    ) {
        let is = self.has(to);
        self.chosen.retain(|(at, _), _| *at != to);
        for uri in left.iter().filter(|uri| is[*uri] != Has::default()) {
            let knew = self.saw(from, uri);
            self.chosen.insert((to, uri.clone()), (from, knew));
        }
        let all_left = said.contains("--without-spaces asks");
        for uri in self
            .all
            .iter()
            .filter(|uri| all_left || left.contains(*uri))
        {
            self.apart.insert((from, uri.clone()));
        }
        for uri in self.all.clone() {
            let same = is[&uri] == was[&uri];
            // Of one of its own that is at neither nothing is read by anybody.
            let neither = self.own.contains(&uri) && is[&uri].live.is_none();
            let neither = neither && was[&uri].live.is_none();
            // A line names three of them, and how many more there are.
            let more = said.lines().any(|line| {
                line.contains("has something from before at") && line.contains(" more that is")
            });
            if same || all_left || neither || said.contains(&uri) || more {
                continue;
            }
            let all = self.is_in(&self.saw(from, &uri), &self.saw(to, &uri));
            // An account that is not where its own space is has not to be told so
            // each time that it moves.
            if all && was[&uri] != Has::default() {
                continue;
            }
            self.wrong(&format!(
                "{uri} is not at {to:?} as it was at {from:?}, which had seen {:?} and not \
                 only {:?}, and nothing says so:\nwas {:?}\nis {:?}\n{said}",
                self.saw(from, &uri),
                self.saw(to, &uri),
                was[&uri],
                is[&uri]
            ));
        }
        let at = SERVERS.map(|at| self.is_active(at));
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
            if !all_left && !said.contains(&format!("{space} is left at")) && !said.contains(&cid) {
                let had = is.get(&space) == was.get(&space);
                if had {
                    self.wrong(&format!("{cid} of {space} is not at {to:?}:\n{said}"));
                }
            }
        }
        // A server that the account has left does not know any more what of its own
        // it had deleted there.
        let left = self.has(from);
        for uri in &self.own {
            if left[uri] == Has::default() {
                let saw = self.saw(from, uri);
                self.over.insert((from, uri.clone()), saw);
            }
        }
        self.at = to;
        self.moves += 1;
        self.asked.retain(|(at, _)| *at != to);
    }

    /// Whether the directory names this server.
    fn is_named(&self, at: At) -> bool {
        self.scene.directory.endpoint(&self.scene.did) == at.address()
    }

    /// Runs a command of the program on a server's store that has nothing to do
    /// with a move.
    fn does(&mut self, args: &[&str]) {
        let ran = Ran::of(&solarpds(&self.scene.dir, args).output().unwrap());
        self.told.push(format!("  {args:?}"));
        if !ran.ok {
            self.wrong(&format!("{args:?}: {}", ran.said));
        }
    }

    /// Goes from where it is to another server, by the program there. A move
    /// that was stopped may be given up.
    fn leave(&mut self, to: At) {
        let from = self.at;
        let without = self.dice.chance(15);
        let (mut leave, mut replace) = (BTreeSet::<String>::new(), BTreeSet::<String>::new());
        let mut let_go = BTreeSet::<String>::new();
        self.told.push(format!(
            "LEAVES {from:?} for {to:?}, without spaces: {without}"
        ));
        self.out = true;
        let mut all_said = String::new();
        if without {
            all_said += "--without-spaces asks";
        }
        let mut left_out = false;
        let mut first = self.has(from);
        let (did, url) = (self.scene.did.clone(), self.pds(to).url.clone());
        let plc = self.scene.directory.url.clone();
        for round in 0.. {
            if round == 40 {
                self.wrong(&format!("move-out does not come to an end:\n{all_said}"));
            }
            if round > 0 && self.is_named(from) && self.dice.chance(25) {
                // It goes on where it is for a while, or for good.
                self.does(&["move-out", from.db(), &did, "--close", "--plc", &plc]);
                if self.dice.chance(30) {
                    self.told.push(format!("GIVES UP going to {to:?}"));
                    return;
                }
                self.live();
                first = self.has(from);
            }
            let kill = if round < 8 { self.when() } else { None };
            if round < 8 {
                self.fault = self.what(true);
            }
            let fault = self.fault.clone();
            let (before, here) = (self.has(to), self.has(from));
            let named = self.is_named(from);
            let mut args = vec!["move-out", "--yes", from.db(), &did, "--to", &url];
            args.extend(["--password", "the-password", "--plc", &plc]);
            let mut command = solarpds(&self.scene.dir, &args);
            command.args(["--address-in-did", &to.address()]);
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
            self.asked
                .extend(replace.iter().map(|uri| (to, uri.clone())));
            let (ran, killed) = self.run(command, kill);
            all_said += &ran.said;
            self.said(&ran.said);
            self.told.push(format!(
                "  move-out leave {leave:?} replace {replace:?} let go {let_go:?} {fault:?} {} {}",
                if killed {
                    format!("killed at {kill:?}")
                } else {
                    format!("ok {}", ran.ok)
                },
                if named { "" } else { "(finishing)" }
            ));
            let left = leave.clone();
            self.hold(
                (from, to),
                (&here, &before),
                &move |uri| without || left.contains(uri),
                &ran.said,
            );
            // What is here stays, but that its own spaces are let go of once the
            // other server has seen all that was done here.
            let now = self.has(from);
            for uri in self.all.clone() {
                if now[&uri].notes != here[&uri].notes {
                    self.wrong(&format!("{uri} has other records here after move-out"));
                }
                if now[&uri].live != here[&uri].live {
                    let there = self.has(to)[&uri].live.is_some()
                        && (self.had(to, &uri, &here[&uri])
                            || self.is_in(&self.saw(from, &uri), &self.tells(to, &uri)));
                    if without
                        || leave.contains(&uri)
                        || now[&uri].live.is_some()
                        || (!there && !let_go.contains(&uri))
                    {
                        self.wrong(&format!("{uri} was let go of here:\n{}", ran.said));
                    }
                }
            }
            self.so((from, to), (&here, &before), &ran.said);
            left_out |= matches!(fault, Fault::LeavesOut(_) | Fault::EndsEarly(_));
            if ran.ok {
                // What a list left out, and of which nothing is here, nobody could
                // know of.
                if left_out {
                    let (is, had) = (self.has(to), &first);
                    let unknown =
                        |uri: &&String| had[*uri] == Has::default() && is[*uri] != had[*uri];
                    for uri in self.all.iter().filter(unknown) {
                        all_said += uri;
                    }
                }
                break;
            }
            if killed {
                continue;
            }
            let mut any = false;
            for uri in self.all.clone() {
                if ran.said.contains(&format!("--replace-space {uri} to have")) {
                    // Nothing was changed at either server by a run that asks.
                    if self.has(to) != before || now != here {
                        self.wrong(&format!("something was changed first:\n{}", ran.said));
                    }
                    if fault == Fault::None {
                        self.asks((from, to), &uri);
                    }
                    if self.dice.chance(50) {
                        leave.insert(uri);
                    } else {
                        replace.insert(uri);
                    }
                    any = true;
                } else if ran.said.contains(&format!("{uri} is not let go of here"))
                    && fault == Fault::None
                {
                    self.told.push(format!("    does not let go of {uri}"));
                    any |= let_go.insert(uri);
                }
            }
            if !any && fault == Fault::None {
                self.wrong(&format!("move-out stopped: {}", ran.said));
            }
        }
        self.done((from, to), &first, &leave, &all_said);
    }

    /// Comes to a server, by the program there, or gives it up.
    fn come(&mut self, to: At) {
        let from = self.at;
        let without = self.dice.chance(12);
        let (mut leave, mut replace) = (BTreeSet::<String>::new(), BTreeSet::<String>::new());
        self.told.push(format!(
            "COMES to {to:?} from {from:?}, without spaces: {without}"
        ));
        self.out = false;
        let mut all_said = String::new();
        for round in 0.. {
            if round == 40 {
                self.wrong(&format!("move-in does not come to an end:\n{all_said}"));
            }
            if round > 0 && self.dice.chance(12) {
                self.told.push(format!("GIVES UP coming to {to:?}"));
                return;
            }
            // The first run.
            let kill = if round < 8 { self.when() } else { None };
            let mut words = vec!["move-in", to.db(), "--from", &self.pds(from).url];
            words.extend(["--handle", "mover.test", "--password", "the-password"]);
            words.extend(["--hostname", to.host(), "--plc", &self.scene.directory.url]);
            if without {
                words.push("--without-spaces");
            }
            for uri in &leave {
                words.extend(["--leave-space", uri]);
            }
            for uri in replace.iter().filter(|_| !without) {
                words.extend(["--replace-space", uri]);
            }
            let command = solarpds(&self.scene.dir, &words);
            self.asked
                .extend(replace.iter().map(|uri| (to, uri.clone())));
            if round < 8 {
                self.fault = self.what(false);
            }
            let fault = self.fault.clone();
            let (before, there) = (self.has(to), self.has(from));
            let (ran, killed) = self.run(command, kill);
            all_said += &ran.said;
            self.said(&ran.said);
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
            if self.has(from) != there {
                self.wrong(&format!("something was changed at {from:?}:\n{}", ran.said));
            }
            self.hold((from, to), (&there, &before), &stays, &ran.said);
            self.so((to, from), (&before, &there), &ran.said);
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
                    if fault == Fault::None {
                        self.asks((from, to), &uri);
                    }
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
                .replace("--password -", "--password the-password")
                .replace("<code>", "12345");
            if self.finish((from, to), &second, &stays, &mut all_said) {
                self.done((from, to), &self.has(from), &leave, &all_said);
                return;
            }
        }
    }

    /// The second run, until it is done or says that the first has to be run
    /// again.
    fn finish(
        &mut self,
        (from, to): (At, At),
        second: &str,
        stays: &dyn Fn(&str) -> bool,
        all_said: &mut String,
    ) -> bool {
        let mut second = second.to_owned();
        for round in 0.. {
            if round == 30 {
                self.wrong(&format!(
                    "the second run does not come to an end:\n{all_said}"
                ));
            }
            let kill = if round < 5 { self.when() } else { None };
            if round < 5 {
                self.fault = self.what(false);
            }
            let fault = self.fault.clone();
            let (before, there) = (self.has(to), self.has(from));
            let mut command = Command::new("sh");
            command.current_dir(&self.scene.dir.0).args([
                "-c",
                &format!(
                    "exec {} move-in {second}",
                    run::typed(env!("CARGO_BIN_EXE_solarpds"))
                ),
            ]);
            let named = self.is_named(to);
            let (ran, killed) = self.run(command, kill);
            *all_said += &ran.said;
            self.said(&ran.said);
            self.told.push(format!(
                "  second run {fault:?} {} {}",
                if killed {
                    format!("killed at {kill:?}")
                } else {
                    format!("ok {}", ran.ok)
                },
                if named { "(finishing)" } else { "" },
            ));
            if self.has(from) != there {
                self.wrong(&format!("something was changed at {from:?}:\n{}", ran.said));
            }
            self.hold((from, to), (&there, &before), stays, &ran.said);
            self.so((to, from), (&before, &there), &ran.said);
            // What a list left out in the run that made the move nobody could know of.
            if self.is_named(to) && matches!(fault, Fault::LeavesOut(_) | Fault::EndsEarly(_)) {
                *all_said += &self.all.join(" ");
            }
            if ran.ok {
                return true;
            }
            if killed {
                // It may go on being used where it was. Once it is active here too,
                // what is done there is not brought: `docs/identity.md` says so.
                let is = |at| self.is_active(at) == Some(true);
                let there = is(from) && !is(to);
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
            // The directory has another address for this server than the one that is given
            // here, and a name is asked about then. Two commands are printed, and either is
            // to lead on: the one for the address in the log, with what was said of spaces
            // before, as it is told to be given again, or the one for this address. The log's
            // address is a name that nobody has, so its stand-in is asked in its place.
            if named
                && ran
                    .said
                    .contains("his finishes the move, with any word for the code")
            {
                let other_way = self.dice.chance(50);
                let command = |said: &str| {
                    let line = said
                        .lines()
                        .find_map(|line| line.strip_prefix("  solarpds move-in "))
                        .unwrap_or_else(|| self.wrong(&format!("no command: {}", ran.said)))
                        .replace("--password -", "--password the-password")
                        .replace("<code>", "12345");
                    SERVERS.iter().fold(line, |line, at| {
                        line.replace(
                            &format!("--from {} ", at.address()),
                            &format!("--from {} ", self.pds(*at).url),
                        )
                    })
                };
                second = match ran.said.split_once("If the two are one server") {
                    Some((other, _)) if other_way => {
                        let mut words = second.split(' ');
                        let mut line = command(other);
                        while let Some(word) = words.next() {
                            if word == "--without-spaces" {
                                line = format!("{line} {word}");
                            } else if word == "--leave-space" {
                                line = format!("{line} {word} {}", words.next().unwrap());
                            }
                        }
                        line
                    }
                    Some((_, one)) => command(one),
                    None => command(&ran.said),
                };
                self.told.push(format!("    goes on with {second}"));
                continue;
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
            .args([
                "-c",
                &format!("{}{line}", run::typed(env!("CARGO_BIN_EXE_solarpds"))),
            ])
            .output()
            .unwrap();
        if !ran.status.success() || file.metadata().map_or(0, |file| file.len()) == 0 {
            self.wrong(&format!("{line} did not work: {}", Ran::of(&ran).said));
        }
    }

    /// Another tool takes it from one server to another.
    fn other_tool(&mut self, to: At) {
        let from = self.at;
        self.told
            .push(format!("ANOTHER TOOL takes it from {from:?} to {to:?}"));
        let mut named = self.pds(to).clone();
        named.url = to.address();
        moved_by_another_tool(&self.scene, self.pds(from), &named);
        self.apart
            .extend(self.all.iter().map(|uri| (from, uri.clone())));
        self.at = to;
        self.moves += 1;
        self.asked.retain(|(at, _)| *at != to);
    }

    /// What there is of a server's store, in this folder.
    fn files(at: At, dir: &Path) -> [PathBuf; 4] {
        ["", ".blobs", "-wal", "-shm"].map(|end| dir.join(format!("{}{end}", at.db())))
    }

    /// A copy is made of a server's store.
    fn keep_copy(&mut self) {
        let at = *self.dice.one(&SERVERS);
        self.told.push(format!("A COPY is made of {at:?}"));
        let dir = self.scene.dir.file(&format!("copy-{}", at.host()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let of = World::files(at, &self.scene.dir.0);
        for (from, to) in of.iter().zip(World::files(at, &dir)) {
            if from.exists() {
                copy(from, &to);
            }
        }
        let mut seen = self.seen.clone();
        seen.retain(|(of, _), _| *of == at);
        let mut past = self.past.clone();
        past.retain(|(of, _), _| *of == at);
        let mut deleted = self.deleted.clone();
        deleted.retain(|(of, _)| *of == at);
        let copied = Copied {
            dir,
            seen,
            past,
            deleted,
            guest: self.guest.clone(),
            moves: self.moves,
        };
        self.copies.insert(at, copied);
    }

    /// A server's store is put back from the copy of it, and what the docs say is
    /// to be done then is done. Where the account is, that is only done with a
    /// copy from since it came: from before it is a server that it is not at.
    fn put_back(&mut self) {
        let at = *self.dice.one(&SERVERS);
        let Some(copied) = self.copies.get(&at) else {
            return;
        };
        if at == self.at && copied.moves != self.moves {
            return;
        }
        self.told.push(format!("{at:?} IS PUT BACK from the copy"));
        self.old.insert(at);
        let to = World::files(at, &self.scene.dir.0);
        for (from, to) in World::files(at, &copied.dir).iter().zip(&to) {
            _ = std::fs::remove_dir_all(to);
            _ = std::fs::remove_file(to);
            if from.exists() {
                copy(from, to);
            }
        }
        for uri in &self.all {
            let had = self.saw(at, uri);
            let has = copied.seen.get(&(at, uri.clone()));
            let gone = had
                .into_iter()
                .filter(|event| !has.is_some_and(|has| has.contains(event)));
            let forgot = self.forgot.entry((at, uri.clone())).or_default();
            forgot.since = false;
            forgot.seen.extend(gone);
            let past = self.past.get(&(at, uri.clone()));
            forgot.past.extend(past.cloned().unwrap_or_default());
        }
        self.seen.retain(|(of, _), _| *of != at);
        self.faint.retain(|(of, _), _| *of != at);
        self.over.retain(|(of, _), _| *of != at);
        self.chosen.retain(|(of, _), _| *of != at);
        self.seen.extend(copied.seen.clone());
        self.past.retain(|(of, _), _| *of != at);
        self.past.extend(copied.past.clone());
        self.deleted.retain(|(of, _)| *of != at);
        self.deleted.extend(copied.deleted.clone());
        if at == At::Here {
            self.guest = copied.guest.clone();
        }
        let did = self.scene.did.clone();
        if at != self.at && self.is_active(at) == Some(true) {
            self.does(&["deactivate", at.db(), &did]);
        }
        self.does(&["spaces", "renew", at.db(), "--trust-clock"]);
    }

    fn go(&mut self) {
        for _ in 0..3 {
            self.live();
        }
        for _ in 0..8 {
            let others: Vec<At> = SERVERS.into_iter().filter(|at| *at != self.at).collect();
            let to = *self.dice.one(&others);
            match self.dice.below(10) {
                0 | 1 => self.other_tool(to),
                2..=5 => self.leave(to),
                _ => self.come(to),
            }
            for _ in 0..self.dice.below(5) {
                self.live();
            }
            if self.dice.chance(25) {
                self.keep_copy();
            }
            if self.dice.chance(15) {
                self.put_back();
            }
        }
        for at in SERVERS {
            let args = ["spaces", "check", at.db()];
            let ran = Ran::of(&solarpds(&self.scene.dir, &args).output().unwrap());
            // A move that was given up may have left some pictures out.
            if !ran.ok && !ran.said.contains("nothing is damaged") {
                self.wrong(&format!("the store at {at:?} is not whole: {}", ran.said));
            }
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
    let mut asks = [0; 2];
    let mut failed = Vec::new();
    for seed in seed..seed + histories {
        let done = std::panic::catch_unwind(|| {
            let mut world = World::new(seed);
            world.go();
            if std::env::var("REVIEW32_TELL").is_ok() {
                println!("{seed}:\n{}", world.told.join("\n"));
            }
            if std::env::var("REVIEW32_ASKS").is_ok() && world.asks[1] != 0 {
                println!("{seed}:\n{}", world.told.join("\n"));
            }
            world.asks
        });
        match done {
            Ok(some) => {
                for (all, some) in asks.iter_mut().zip(some) {
                    *all += some;
                }
            }
            Err(_) => failed.push(seed),
        }
    }
    println!(
        "{histories} histories; {} questions, and {} that whoever knows all would not have had \
         to ask; failed: {failed:?}",
        asks[0], asks[1]
    );
    assert!(failed.is_empty(), "failed with the seeds {failed:?}");
}
