//! People whose account is active nowhere, and who do what `move-in` prints: as it is
//! printed, nothing else, and in every order that the words allow, six steps at the most.
//!
//! She lived here, went to another server, wrote something in her space there and came
//! home. Then one of these happened: the store was put back to a copy from while she was
//! away; the directory took the operation of her second run and gave no answer; that run
//! was killed; it was killed a moment later, once the document was kept; or she was
//! deactivated here by hand. The server that she came from lets her in, has no account of
//! hers any more, sleeps for a while, is gone, or answers with a page of HTML; or she gives
//! the address of one that she was never at. She signs in by the name that the directory
//! has, by an old one, by an e-mail address or by her DID, with the right password or first
//! with a wrong one, and nobody or two others are in the same state.
//!
//! At the end she is active here and nowhere else, with all that could be brought, and
//! nobody else's account has changed. Where that is not so, the words that she followed
//! have to have said it.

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
mod review32_leave;

use common::TempDir;
use mover::*;
use review31_moving::Scene;
use review32_leave::*;
use serde_json::json;
use solarpds_repo::plc;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// How she came to be active nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    PutBack,
    Unanswered,
    Killed,
    KilledLater,
    ByHand,
}

/// What is so of the server that she came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    /// It lets her in, with the right name and password.
    Up,
    /// It has no account of hers any more.
    NoAccount,
    /// It does not answer yet.
    Asleep,
    /// It answers with a page yet.
    AsleepWithAPage,
    /// It will never answer again.
    Gone,
}

impl Is {
    /// What it is once she has waited.
    fn later(self) -> Is {
        match self {
            Is::Asleep | Is::AsleepWithAPage => Is::Up,
            other => other,
        }
    }
}

/// What it can be, one after the other.
const SERVERS: [Is; 5] = [
    Is::Up,
    Is::NoAccount,
    Is::Asleep,
    Is::AsleepWithAPage,
    Is::Gone,
];

/// What makes a run the second.
const SECOND: &str = " --token '<code>'";

/// The names that somebody may sign in by at a server, with whose each is.
type Names = BTreeMap<String, String>;

/// Has a server look at the name and the password, and be as `is` says.
fn door(pds: &Pds, names: Names, is: &Arc<Mutex<Is>>) {
    let is = is.clone();
    pds.twist(move |req| {
        let page = |status| {
            let page = b"<!DOCTYPE html><html><body>Parked.</body></html>";
            Some(Reply::of(status, "text/html", page.to_vec()))
        };
        let is = *is.lock().unwrap();
        match is {
            Is::Asleep | Is::Gone => return Some(Reply::of(502, "text/plain", b"bad".to_vec())),
            Is::AsleepWithAPage => return page(200),
            Is::Up | Is::NoAccount => {}
        }
        if req.nsid != "com.atproto.server.createSession" {
            return None;
        }
        let asked: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
        let did = asked["identifier"].as_str().and_then(|it| names.get(it));
        Some(match did {
            Some(did) if asked["password"] == "the-password" && is == Is::Up => {
                Reply::json(&json!({"did": did, "accessJwt": did, "refreshJwt": "refresh"}))
            }
            _ => Reply::error(
                401,
                "AuthenticationRequired",
                "Invalid identifier or password",
            ),
        })
    });
}

/// What is so of somebody at one server.
type At = (Option<bool>, Option<String>, Option<Vec<u8>>, Vec<String>);

/// All there is, and how to have it again as it was.
struct World {
    scene: Scene,
    way: Way,
    /// A server that she was never at, and that the others came from.
    third: Pds,
    /// The server that she was at first, long ago.
    earlier: Pds,
    /// What is so of the server that she came from.
    is: Arc<Mutex<Is>>,
    /// The others who are active nowhere.
    others: Vec<String>,
}

const NAMES: [&str; 5] = [
    "mover.test",
    "known-before.test",
    "not-known.test",
    "mover@example.com",
    "did",
];

impl World {
    fn new(name: &str, way: Way, others: usize) -> World {
        let dir = TempDir::new(&format!("r38-{name}"));
        let directory = Directory::start();
        let other = Pds::start(&dir, "other", &directory);
        let third = Pds::start(&dir, "third", &directory);
        let earlier = Pds::start(&dir, "earlier", &directory);
        drop(solarpds_store::Store::open(&dir.file("here.db")).unwrap());
        let did = make_account(&dir, "earlier.db", "mover.test", "earlier.test", &directory);
        let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
        let others = (0..others)
            .map(|n| {
                let name = format!("guest{n}.test");
                make_account(&dir, "third.db", &name, "third.test", &directory)
            })
            .collect();
        let scene = Scene {
            dir,
            directory,
            other,
            did,
            stays,
        };
        let world = World {
            scene,
            way,
            third,
            earlier,
            is: Arc::new(Mutex::new(Is::Up)),
            others,
        };
        world.live(way);
        world.save();
        world
    }

    fn sh(&self, line: &str) -> Ran {
        pasted(&self.scene.dir, line)
    }

    fn line(&self, from: &str, name: &str) -> String {
        format!(
            "solarpds move-in here.db --from {} --handle {name} --password <password> --hostname \
             here.test --plc {}",
            from, self.scene.directory.url
        )
    }

    /// All that happened until she is active nowhere.
    fn live(&self, way: Way) {
        let scene = &self.scene;
        let (did, own) = (&scene.did, scene.own());
        straight(scene);
        // From the first server to this one, and on to the other.
        let there = self.earlier.store();
        found(&there, did, &own, &[&scene.stays], false);
        write(&there, did, &own, "one", "at first", &[]);
        self.sh(&self.line(&self.earlier.url, "mover.test")).done();
        let last = self.line(&self.earlier.url, "mover.test") + " --token x";
        self.sh(&last).done();
        scene.leave(&[]).done();
        // The others have begun to come.
        let name = |n: usize| format!("guest{n}.test");
        for (n, guest) in self.others.iter().enumerate() {
            let theirs = room(guest, "theirs");
            found(&self.third.store(), guest, &theirs, &[], false);
            write(&self.third.store(), guest, &theirs, "one", "x", &[]);
            self.sh(&self.line(&self.third.url, &name(n))).done();
        }
        self.sh(&format!("solarpds deactivate here.db {}", scene.stays))
            .done();
        self.sh(
            "solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db",
        )
        .done();
        write(&scene.other.store(), did, &own, "two", "while away", &[]);
        scene.copy().done();
        if way == Way::PutBack || way == Way::ByHand {
            scene.finish().done();
        }
        for (n, guest) in self.others.iter().enumerate() {
            let theirs = room(guest, "theirs");
            write(&self.third.store(), guest, &theirs, "two", "x", &[]);
            self.sh(&self.line(&self.third.url, &name(n))).done();
            if way == Way::PutBack {
                self.sh(&(self.line(&self.third.url, &name(n)) + " --token x"))
                    .done();
            } else {
                self.unanswered(
                    guest,
                    &(self.line(&self.third.url, &name(n)) + " --token x"),
                );
            }
        }
        match way {
            Way::PutBack => {
                self.sh("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db")
                    .done();
            }
            Way::Unanswered => {
                self.unanswered(
                    did,
                    &(self.line(&scene.other.url, "mover.test") + " --token x"),
                );
            }
            Way::Killed | Way::KilledLater => self.killed(),
            Way::ByHand => {
                write(&scene.here(), did, &own, "three", "here again", &[]);
                self.sh(&format!("solarpds deactivate here.db {did}"))
                    .done();
            }
        }
        if way == Way::KilledLater {
            let mut doc = Vec::new();
            assert!(plc::document(did, &scene.directory.state(did)).encode(&mut doc));
            let here = scene.here();
            here.set_identity(did, Some("mover.test"), &doc, now())
                .unwrap();
        }
        // An app goes on writing where she still is.
        if active(&scene.other.store(), did) == Some(true) {
            write(&scene.other.store(), did, &own, "late", "late", &[]);
        }
        for who in self.others.iter().chain([did, &scene.stays]) {
            assert_eq!(scene.directory.endpoint(who), "https://here.test");
            assert_eq!(active(&scene.here(), who), Some(false));
        }
        self.doors();
    }

    /// A second run whose operation the directory takes, and gives no answer.
    fn unanswered(&self, did: &str, line: &str) {
        let (directory, who) = (self.scene.directory.clone(), did.to_owned());
        let before = directory.log(did).len();
        self.scene.directory.twist(move |req| {
            let reply = directory_does(&directory, req);
            Some(if directory.log(&who).len() == before {
                reply
            } else {
                Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
            })
        });
        self.sh(line).stopped(&["may have taken"]);
        straight(&self.scene);
    }

    /// Her second run, killed once the directory has taken the operation.
    fn killed(&self) {
        let scene = &self.scene;
        let mut args = scene.in_args();
        args.extend(["--token", "x"]);
        // Which request that is, by a run that is killed at the end of time.
        for at in 0.. {
            let meddler = Meddler::new(at, How::KillAfter);
            // Killed at each in turn, until the directory has it.
            assert!(!meddled(scene, &args, &meddler, &|| ()).ok);
            if scene.directory.endpoint(&scene.did) == "https://here.test" {
                break;
            }
        }
        straight(scene);
    }

    /// Who is let in where from here on.
    fn doors(&self) {
        let scene = &self.scene;
        let hers = |names: &[&str]| -> Names {
            let mut all: Names = names
                .iter()
                .map(|name| ((*name).to_owned(), scene.did.clone()))
                .collect();
            all.insert(scene.did.clone(), scene.did.clone());
            all
        };
        let up = Arc::new(Mutex::new(Is::Up));
        door(
            &scene.other,
            hers(&NAMES[..2])
                .into_iter()
                .chain(hers(&[NAMES[3]]))
                .collect(),
            &self.is,
        );
        door(&self.earlier, hers(&[NAMES[0], NAMES[3]]), &up);
        let mut guests = Names::new();
        for (n, guest) in self.others.iter().enumerate() {
            guests.insert(guest.clone(), guest.clone());
            guests.insert(format!("guest{n}.test"), guest.clone());
        }
        door(&self.third, guests, &up);
    }

    fn save(&self) {
        let line = "mkdir saved && for f in *.db*; do cp -r $f saved/; done";
        self.sh(line).done();
    }

    /// All as it was when she was first active nowhere.
    fn again(&self) {
        self.sh("rm -rf *.db* && cp -r saved/. .").done();
    }

    /// Holds nothing: gives what is so of somebody, at a store.
    fn at(store: &solarpds_store::Store, did: &str, uri: &str) -> At {
        let account = store.account(did).unwrap();
        let doc = account.as_ref().and_then(|it| store.did_doc(it).unwrap());
        let handle = account.and_then(|it| it.handle);
        (active(store, did), handle, doc, notes_of(store, did, uri))
    }

    /// What is so of everybody else, here and there.
    fn rest(&self) -> Vec<At> {
        let (here, third) = (self.scene.here(), self.third.store());
        let mut all = vec![World::at(
            &here,
            &self.scene.stays,
            &room(&self.scene.stays, "own"),
        )];
        for guest in &self.others {
            for store in [&here, &third] {
                all.push(World::at(store, guest, &room(guest, "theirs")));
            }
        }
        all
    }
}

fn notes_of(store: &solarpds_store::Store, did: &str, uri: &str) -> Vec<String> {
    if store.account(did).unwrap().is_none() {
        return Vec::new();
    }
    notes(store, did, uri)
}

/// Something that she can do next.
#[derive(Debug, Clone)]
struct Next {
    /// What she does, in a word or two.
    does: String,
    line: String,
    right: bool,
    /// Whether she waits until the server answers first.
    waits: bool,
    /// Whether the words said that something would be left behind.
    told: bool,
}

/// Where she is on her way.
#[derive(Clone)]
struct Step {
    line: String,
    /// Whether the password is the right one.
    right: bool,
    is: Is,
    told: bool,
    path: Vec<String>,
}

/// The word after a flag in a line.
fn after<'a>(line: &'a str, flag: &str) -> &'a str {
    let mut words = line.split(' ').skip_while(|word| *word != flag);
    words.nth(1).unwrap_or_default()
}

fn with(line: &str, flag: &str, word: &str) -> String {
    line.replace(
        &format!("{flag} {}", after(line, flag)),
        &format!("{flag} {word}"),
    )
}

/// A person at her keyboard.
struct Her<'a> {
    world: &'a World,
    seen: BTreeSet<String>,
    faults: BTreeMap<String, Vec<String>>,
    runs: usize,
    /// Every sentence that was printed, with nothing in it of this run alone.
    sentences: BTreeSet<String>,
}

impl Her<'_> {
    fn is_wrong_address(&self, line: &str) -> bool {
        after(line, "--from") != self.world.scene.other.url
    }

    /// Whether the server that she came from would know the name in this line.
    fn is_wrong_name(line: &str) -> bool {
        after(line, "--handle") == "not-known.test"
    }

    /// The same command with all put right that is wrong in it, if anything is.
    fn put_right(&self, step: &Step) -> Option<(String, bool)> {
        let mut line = step.line.clone();
        if !line.starts_with("solarpds move-in") {
            return None;
        }
        let wrong = !step.right || self.is_wrong_address(&line) || Self::is_wrong_name(&line);
        if self.is_wrong_address(&line) {
            line = with(&line, "--from", &self.world.scene.other.url);
        }
        if Self::is_wrong_name(&line) {
            line = with(&line, "--handle", "mover.test");
        }
        wrong.then_some((line, true))
    }

    /// What she can do by what was said.
    fn nexts(&self, step: &Step, said: &str) -> Vec<Next> {
        let did = &self.world.scene.did;
        let sleeps = step.is.later() != step.is;
        let gone = step.is == Is::Gone;
        let mut all: Vec<Next> = Vec::new();
        let mut add = |does: &str, line: String, right: bool, waits: bool, told: bool| {
            let does = does.to_owned();
            all.push(Next {
                does,
                line,
                right,
                waits,
                told,
            });
        };
        let command = |begins: &str| said.contains(begins).then(|| printed(said, begins));
        let move_in = command("solarpds move-in");
        let activate = command("solarpds activate");
        let fixed = self.put_right(step);
        let known = [
            "If the name or the password was not right",
            "is only asleep, run this same command again when it answers",
            "This finishes the move, with any word for the code:",
            "makes it active here as well, without what it has in spaces",
            "If that is the account that moves, run this same command again with --handle",
            "If one of them is the account that moves, run this same command again with its DID",
            "Run this same command again with the name and the password",
            "Run this same command again then",
            "is already here, and active",
            "it is deactivated at",
        ];
        // It is made by then, and the server that the log has may not know.
        if said.contains("run this same command once more then") {
            let other = &self.world.scene.other.url;
            assert!(said.contains(&format!("--from {other},")), "{said}");
            let line = with(&step.line, "--from", other);
            add("to that one", line, step.right, sleeps, step.told);
        }
        // The first run, with the address that the directory's log has.
        if said.contains("and this goes on with it:") {
            let first = move_in.clone().unwrap();
            assert!(!first.contains("--token"), "{first}");
            add("goes on with that one", first, step.right, false, false);
            let is_silent = said.contains("run this same command again when it answers");
            if is_silent && sleeps {
                add(
                    "waits, again",
                    step.line.clone(),
                    step.right,
                    true,
                    step.told,
                );
            }
            return all;
        }
        if said.contains(known[0]) {
            if let Some((line, right)) = &fixed {
                add("puts right", line.clone(), *right, false, false);
            }
            // It says what to do, and does no harm if she is mistaken.
            add(
                "runs printed",
                move_in.clone().unwrap(),
                step.right,
                false,
                false,
            );
        }
        if said.contains(known[1]) {
            let away = self.is_wrong_address(&step.line);
            if sleeps || away {
                let (line, right) = fixed.clone().unwrap_or((step.line.clone(), step.right));
                add("waits, again", line, right, true, false);
            }
            if sleeps && !away {
                // She has it from before, and runs it when that server answers.
                add(
                    "waits, printed",
                    move_in.clone().unwrap(),
                    step.right,
                    true,
                    false,
                );
            }
            if gone && !away {
                add(
                    "runs printed",
                    move_in.clone().unwrap(),
                    step.right,
                    false,
                    true,
                );
            }
        }
        if said.contains(known[2]) {
            add("runs printed", move_in.unwrap(), step.right, false, false);
        }
        if said.contains(known[3]) {
            add("activates", activate.clone().unwrap(), true, false, true);
        }
        let hers = |more: &str| said.contains(did.as_str()) && said.contains(more);
        for one in [known[4], known[5]] {
            if hers(one) {
                let line = with(&step.line, "--handle", did);
                let to_wait = said.contains("wait until it does, if it is only asleep");
                add(
                    "gives DID",
                    line,
                    step.right,
                    to_wait && sleeps,
                    to_wait && gone,
                );
            }
        }
        if said.contains(known[6]) {
            if let Some((line, right)) = &fixed {
                add("puts right", line.clone(), *right, false, false);
            }
            if step.is == Is::NoAccount {
                add("activates", activate.unwrap(), true, false, true);
            }
        }
        if said.contains(known[7]) && sleeps {
            add(
                "waits, again",
                step.line.clone(),
                step.right,
                true,
                step.told,
            );
        }
        if said.contains("solarpds spaces on") {
            add(
                "turns on",
                printed(said, "solarpds spaces on"),
                true,
                false,
                step.told,
            );
        }
        // Nothing but what the other server said, or nothing that is known here.
        if all.is_empty() && !known[7..].iter().any(|it| said.contains(it)) {
            let mut next = Next {
                does: "sees her mistake".to_owned(),
                line: step.line.clone(),
                right: true,
                waits: sleeps,
                told: false,
            };
            if let Some((line, _)) = fixed {
                next.line = line;
                all.push(next);
            } else if sleeps {
                next.does = "tries later".to_owned();
                all.push(next);
            }
        }
        all
    }

    /// Whether the document that is kept says already that she is here, and she signs in by
    /// something that the directory does not have. Then she is not named, on purpose: whoever
    /// is like that lives here, and was deactivated since she came.
    fn is_known_to_live_here(&self, step: &Step, said: &str) -> bool {
        let known = matches!(self.world.way, Way::ByHand | Way::KilledLater);
        let name = after(&step.line, "--handle");
        known && [NAMES[1], NAMES[3]].contains(&name) && !said.contains(&self.world.scene.did)
    }

    fn fault(&mut self, what: &str, step: &Step, said: &str) {
        let scene = &self.world.scene;
        let shown = |text: &str| {
            text.replace(&scene.did, "<HER>")
                .replace(&scene.other.url, "<OTHER>")
                .replace(&self.world.third.url, "<THIRD>")
                .replace(&self.world.earlier.url, "<EARLIER>")
                .replace(&scene.directory.url, "<PLC>")
        };
        let path = format!("{}\n--- last said:\n{}", step.path.join("\n"), said);
        let path = shown(&path);
        self.faults.entry(what.to_owned()).or_default().push(path);
    }

    fn hear(&mut self, said: &str) {
        let scene = &self.world.scene;
        for line in said.lines() {
            let mut line = line.to_owned();
            for (word, by) in [
                (&scene.did, "HER"),
                (&scene.other.url, "OTHER"),
                (&self.world.third.url, "THIRD"),
                (&self.world.earlier.url, "EARLIER"),
                (&scene.directory.url, "PLC"),
            ] {
                line = line.replace(word.as_str(), by);
            }
            for (n, guest) in self.world.others.iter().enumerate() {
                line = line.replace(guest.as_str(), &format!("GUEST{n}"));
            }
            self.sentences.insert(line);
        }
    }

    /// Goes from one step to all that can come after it. `before` is a folder with all as
    /// it is before the step.
    fn goes(&mut self, step: Step, depth: usize, rest: &[At]) {
        let world = self.world;
        let scene = &world.scene;
        *world.is.lock().unwrap() = step.is;
        let line = step.line.replace("--password - ", "--password <password> ");
        let line = line.replace(
            "<password>",
            if step.right { "the-password" } else { "wrong" },
        );
        let ran = world.sh(&line.replace("<code>", "x"));
        self.runs += 1;
        self.hear(&ran.said);
        let said = ran.said;
        let here = World::at(&scene.here(), &scene.did, &scene.own());
        let there = active(&scene.other.store(), &scene.did);
        let nexts = self.nexts(&step, &said);
        if world.rest() != rest {
            self.fault("somebody else's account changed", &step, &said);
        }
        let has = |key: &str| here.3.iter().any(|note| note == key);
        let late = notes(&scene.other.store(), &scene.did, &scene.own())
            .iter()
            .any(|note| note == "late");
        if here.0 == Some(true) {
            let answers = step.is == Is::Up;
            if there == Some(true) && answers && nexts.is_empty() {
                self.fault("active at two, and nothing says so", &step, &said);
            }
            let all = has("one")
                && has("two")
                && (!late || has("late"))
                && (world.way != Way::ByHand || has("three"));
            // From a server that is gone, or has no such account, nothing could come.
            let could = !matches!(step.is, Is::Gone | Is::NoAccount);
            // Or it said which server has the rest.
            let told = step.told || said.contains("wrote there does not come with this");
            if !all && !told && could {
                self.fault(
                    "something was left behind, and nothing said so",
                    &step,
                    &said,
                );
            }
        } else if nexts.is_empty() && !self.is_known_to_live_here(&step, &said) {
            self.fault("active nowhere, and nothing more to do", &step, &said);
        }
        if depth == 0 {
            if here.0 != Some(true) {
                self.fault("active nowhere after six steps", &step, &said);
            }
            return;
        }
        // What comes after it depends on this alone.
        let known = format!("{:?}|{}|{here:?}|{there:?}|{nexts:?}", step.is, step.told);
        if !self.seen.insert(known) || nexts.is_empty() {
            return;
        }
        let kept = scene.dir.file(&format!("kept{depth}"));
        let kept = kept.display();
        world
            .sh(&format!(
                "rm -rf {kept} && mkdir {kept} && for f in *.db*; do cp -r $f {kept}/; done"
            ))
            .done();
        for (n, next) in nexts.into_iter().enumerate() {
            if n != 0 {
                world
                    .sh(&format!("rm -rf *.db* && cp -r {kept}/. ."))
                    .done();
            }
            let mut path = step.path.clone();
            path.push(format!("[{}] {}", next.does, next.line));
            let is = if next.waits { step.is.later() } else { step.is };
            let told = step.told || next.told;
            let step = Step {
                line: next.line,
                right: next.right,
                is,
                told,
                path,
            };
            self.goes(step, depth - 1, rest);
        }
    }
}

/// Everything that can happen to her who came to be active nowhere in this way.
fn everything(way: Way, others: usize) {
    let world = World::new(&format!("{way:?}-{others}").to_lowercase(), way, others);
    let rest = world.rest();
    let logs = |world: &World| -> usize {
        let all = world
            .others
            .iter()
            .chain([&world.scene.did, &world.scene.stays]);
        all.map(|did| world.scene.directory.log(did).len()).sum()
    };
    let before = logs(&world);
    let mut her = Her {
        world: &world,
        seen: BTreeSet::new(),
        faults: BTreeMap::new(),
        runs: 0,
        sentences: BTreeSet::new(),
    };
    let scene = &world.scene;
    // Where nothing answers, and nothing ever has.
    let nowhere = "http://127.0.0.1:9".to_owned();
    let asked: [(&String, &[&str]); 4] = [
        (&scene.other.url, &NAMES),
        (&world.third.url, &[NAMES[0], NAMES[3]]),
        (&nowhere, &[NAMES[0], NAMES[3]]),
        (&world.earlier.url, &[NAMES[0]]),
    ];
    for is in SERVERS {
        for (from, names) in asked {
            for name in names {
                let name = if *name == "did" { &scene.did } else { *name };
                for (right, token) in [(true, ""), (false, ""), (true, SECOND), (false, SECOND)] {
                    // docs/identity.md says of a second run that it finishes the move
                    // without a server that does not answer.
                    let silent = is.later() != is || *from == nowhere;
                    if token == SECOND && *from == nowhere {
                        continue;
                    }
                    world.again();
                    her.seen.clear();
                    let line = world.line(from, name) + token;
                    let step = Step {
                        path: vec![format!(
                            "{way:?}, {others} others, {is:?}, right {right}: {line}"
                        )],
                        line,
                        right,
                        is,
                        told: token == SECOND && silent && *from == scene.other.url,
                    };
                    her.goes(step, 5, &rest);
                }
            }
        }
    }
    assert_eq!(logs(&world), before, "an identity was changed");
    if let Ok(to) = std::env::var("R38_OUT") {
        let mut out = format!("runs: {}\n", her.runs);
        for (what, paths) in &her.faults {
            out.push_str(&format!("\n######## {what}: {}\n", paths.len()));
            for path in paths {
                out.push_str(&format!("=====\n{path}\n"));
            }
        }
        std::fs::write(format!("{to}/{way:?}-{others}.faults"), out).unwrap();
        let said: Vec<_> = her.sentences.iter().cloned().collect();
        std::fs::write(format!("{to}/{way:?}-{others}.said"), said.join("\n")).unwrap();
    }
    let mut out = String::new();
    for (what, paths) in &her.faults {
        out.push_str(&format!(
            "{}: {what}, as here:\n{}\n\n",
            paths.len(),
            paths[0]
        ));
    }
    assert!(her.faults.is_empty(), "{} runs\n{out}", her.runs);
}

#[test]
fn a_copy_was_put_back() {
    everything(Way::PutBack, 0);
}

#[test]
fn a_copy_was_put_back_and_two_others_wait_as_well() {
    everything(Way::PutBack, 2);
}

#[test]
fn the_directory_gave_no_answer_to_her_nor_to_another() {
    everything(Way::Unanswered, 1);
}

#[test]
fn the_second_run_was_killed() {
    everything(Way::Killed, 0);
}

#[test]
fn the_second_run_was_killed_a_moment_later() {
    everything(Way::KilledLater, 1);
}

#[test]
fn she_was_deactivated_by_hand() {
    everything(Way::ByHand, 2);
}
