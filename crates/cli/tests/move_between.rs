//! An account goes from one Solar PDS to another, each of them the program itself: `let-in` at
//! the one that it goes to, which is running, and `move-out` at the one that it leaves, with
//! the pass that `let-in` prints. It has posts, pictures, preferences, a space of its own with
//! members at both and one elsewhere, and repos in spaces of others.
//!
//! The servers have names below `localhost`, which nobody looks up: what they would tell each
//! other or anybody else stays owed.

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
use solarpds_drisl::{Cid, Value, from_json};
use solarpds_store::{RecordWrite, Store};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

const POSTS: &str = "app.bsky.feed.post";
const PICTURE: &[u8] = b"\x89PNG what everybody sees";
const IN_THE_ROOM: &[u8] = b"\x89PNG what was seen in the room";
const PASS: &str = "Its pass, which is shown this once:";

/// One machine: its store, and its server while it runs.
struct Machine {
    /// Its name, before `.localhost`.
    name: &'static str,
    db: String,
    /// Where its server listens.
    url: String,
    child: Child,
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Machine {
    fn start(dir: &TempDir, name: &'static str, directory: &Directory) -> Machine {
        let db = format!("{name}.db");
        drop(Store::open(&dir.file(&db)).unwrap());
        let host = format!("{name}.localhost");
        let mut args = vec!["serve", &db, "--hostname", &host];
        args.extend(["--listen", "127.0.0.1:0", "--plc", &directory.url]);
        let mut child = solarpds(dir, &args).spawn().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let url = format!("http://{}", line.trim().rsplit(' ').next().unwrap());
        // What it says is shown if a test fails.
        let mut log = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            let mut said = String::new();
            let _ = log.read_to_string(&mut said);
            println!("── {name} said:\n{said}");
        });
        Machine {
            name,
            db,
            url,
            child,
        }
    }

    fn host(&self) -> String {
        format!("{}.localhost", self.name)
    }

    /// The address that a DID names it by.
    fn address(&self) -> String {
        format!("https://{}", self.host())
    }
}

/// Some machines, and the directory that all of them go by.
struct Scene {
    dir: TempDir,
    directory: Directory,
    machines: Vec<Machine>,
    /// The one who moves.
    did: String,
    /// One at each of the machines who stays there, in this order.
    others: Vec<String>,
}

/// What an account has, wherever it is.
#[derive(Debug, PartialEq, Eq)]
struct Had {
    posts: BTreeMap<String, Vec<u8>>,
    preferences: Option<Vec<u8>>,
    /// By the space.
    spaces: BTreeMap<String, Option<BTreeMap<String, Vec<u8>>>>,
    members: Option<Vec<String>>,
}

impl Scene {
    /// So many machines. Everybody is a member of the space of the one who moves, who is at the
    /// first and writes in spaces of all the others and in one of nobody here.
    fn new(name: &str, names: &[&'static str]) -> Scene {
        let dir = TempDir::new(&format!("between-{name}"));
        let directory = Directory::start();
        let start = |name: &&'static str| Machine::start(&dir, name, &directory);
        let machines: Vec<Machine> = names.iter().map(start).collect();
        let account = |machine: &Machine, handle: &str| {
            make_account(&dir, &machine.db, handle, &machine.host(), &directory)
        };
        let did = account(&machines[0], "mover.test");
        let others = machines.iter().zip(1..);
        let others = others
            .map(|(machine, n)| account(machine, &format!("stays{n}.test")))
            .collect();
        let scene = Scene {
            dir,
            directory,
            machines,
            did,
            others,
        };
        scene.furnish();
        scene
    }

    fn furnish(&self) {
        let first = self.store(0);
        let mut members: Vec<&str> = self.others.iter().map(String::as_str).collect();
        members.push(FAR);
        found(&first, &self.did, &self.own(), &members, true);
        write(
            &first,
            &self.did,
            &self.own(),
            "hello",
            "hello",
            &[IN_THE_ROOM],
        );
        write(
            &first,
            &self.did,
            &room(FAR, "far"),
            "far",
            "from afar",
            &[],
        );
        for (n, other) in self.others.iter().enumerate() {
            let theirs = room(other, "theirs");
            found(&self.store(n), other, &theirs, &[&self.did], true);
            write(&first, &self.did, &theirs, "guest", "good evening", &[]);
            let store = self.store(n);
            write(&store, other, &self.own(), "reply", "hello to you", &[]);
        }
        post(&first, &self.did, "first", "good morning", &[PICTURE]);
        self.prefer(0, "one");
    }

    fn store(&self, at: usize) -> Store {
        Store::open_existing(&self.dir.file(&self.machines[at].db)).unwrap()
    }

    fn own(&self) -> String {
        room(&self.did, "own")
    }

    /// Has the one who moves prefer something else, with an app. A birth date is among it, and
    /// a door shows that to nobody.
    fn prefer(&self, at: usize, what: &str) {
        let store = self.store(at);
        let who = store.account(&self.did).unwrap().unwrap();
        let all = json!([{"$type": "app.bsky.actor.defs#savedFeedsPrefV2", "items": [
            {"id": what, "type": "timeline", "value": "following", "pinned": true}
        ]}, {"$type": "app.bsky.actor.defs#personalDetailsPref",
             "birthDate": "1990-01-31T00:00:00.000Z"}]);
        let mut bytes = Vec::new();
        assert!(
            from_json(all.to_string().as_bytes())
                .unwrap()
                .encode(&mut bytes)
        );
        store.set_preferences(&who, &bytes).unwrap();
    }

    fn had(&self, at: usize) -> Had {
        let store = self.store(at);
        let who = store.account(&self.did).unwrap().unwrap();
        let mut posts = BTreeMap::new();
        let mut take = |rkey: &str, _: &Cid, bytes: &[u8]| {
            posts.insert(rkey.to_owned(), bytes.to_vec());
            true
        };
        store
            .list_records(&who, POSTS, None, false, usize::MAX, |a, b, c| {
                take(a, b, c)
            })
            .unwrap();
        let mut spaces: Vec<String> = self.others.iter().map(|did| room(did, "theirs")).collect();
        spaces.extend([self.own(), room(FAR, "far")]);
        let of = |space: String| {
            let had = records(&store, &self.did, &space);
            (space, had)
        };
        Had {
            posts,
            preferences: store.preferences(&who).unwrap(),
            spaces: spaces.into_iter().map(of).collect(),
            members: members(&store, &self.own()),
        }
    }

    /// Opens a door at a machine, and gives the pass.
    fn let_in(&self, to: usize, more: &[&str]) -> String {
        let to = &self.machines[to];
        let host = to.host();
        let mut args = vec!["let-in", &to.db, &self.did, "--hostname", &host];
        args.extend(["--plc", &self.directory.url]);
        args.extend(more);
        let said = Ran::of(&solarpds(&self.dir, &args).output().unwrap()).done();
        let pass = said.split_once(PASS).unwrap().1;
        pass.split_whitespace().next().unwrap().to_owned()
    }

    fn move_out(&self, from: usize, to: usize, pass: &str, more: &[String]) -> Ran {
        let (from, to) = (&self.machines[from], &self.machines[to]);
        let address = to.address();
        let mut args = vec!["move-out", "--yes", &from.db, &self.did, "--to", &to.url];
        args.extend(["--address-in-did", &address, "--password", pass]);
        args.extend(["--plc", &self.directory.url]);
        args.extend(more.iter().map(String::as_str));
        Ran::of(&solarpds(&self.dir, &args).output().unwrap())
    }

    /// The flags that a run asked for, for what is here to take the place of what is there.
    fn replaces(&self, was: &Had, said: &str) -> Vec<String> {
        let asked = |space: &&String| said.contains(&format!("Give --replace-space {space}"));
        let asked = was.spaces.keys().filter(asked);
        asked
            .flat_map(|space| ["--replace-space".to_owned(), space.clone()])
            .collect()
    }

    /// The account goes from one machine to another with all that it has, and is there and
    /// nowhere else. `asks` is whether it was at that one before and came here by another, so
    /// that nobody knows which of the two copies is the later.
    fn goes(&self, from: usize, to: usize, asks: bool) {
        let was = self.had(from);
        let pass = self.let_in(to, &[]);
        let mut flags = Vec::new();
        if asks {
            let said = self.move_out(from, to, &pass, &[]);
            let said = said.stopped(&["Nothing was changed", "--replace-preferences"]);
            self.is_at(from);
            flags.push("--replace-preferences".to_owned());
            flags.extend(self.replaces(&was, &said));
        }
        let said = self.move_out(from, to, &pass, &flags).done();
        println!("── move-out said:\n{said}");
        assert_eq!(self.had(to), was, "what is there is not what was here");
        self.is_at(to);
        // Its pictures as well.
        let store = self.store(to);
        let who = store.account(&self.did).unwrap().unwrap();
        assert!(store.missing_blobs(&who).unwrap().is_empty());
        let head = store.space_head(&who, space(&self.own())).unwrap().unwrap();
        let blob = store.space_blob(&head, &Cid::of_raw(IN_THE_ROOM)).unwrap();
        assert_eq!(std::fs::read(blob.unwrap().path).unwrap(), IN_THE_ROOM);
        // And who else has written in its space is known there. The others' repos in it are
        // where they are.
        let hosted = store.hosted_space(space(&self.own())).unwrap().unwrap();
        let mut writers = Vec::new();
        store
            .space_writers(&hosted, None, &mut |writer| {
                writers.push(writer.did);
                true
            })
            .unwrap();
        assert!(writers.contains(&self.did), "{writers:?}");
        for (n, other) in self.others.iter().enumerate() {
            assert_eq!(notes(&self.store(n), other, &self.own()), ["reply"]);
        }
        // Run once more, it says so and changes nothing.
        let again = self.move_out(from, to, &pass, &[]).done();
        says(&again, "already: finishing the move");
        self.is_at(to);
        // The door stays open for an hour after that, and nobody goes on from there before.
        let on = self.move_out(to, from, &pass, &[]);
        assert!(on.stopped(&["a door is open"]).len() < 400);
        let there = &self.machines[to];
        let args = [
            "let-in",
            &there.db,
            &self.did,
            "--close",
            "--plc",
            &self.directory.url,
        ];
        Ran::of(&solarpds(&self.dir, &args).output().unwrap()).done();
    }

    /// The account is active at this one and at no other, and the DID names its keys there.
    fn is_at(&self, at: usize) {
        assert_eq!(
            self.directory.endpoint(&self.did),
            self.machines[at].address()
        );
        for n in 0..self.machines.len() {
            let store = self.store(n);
            let is_active = active(&store, &self.did) == Some(true);
            assert_eq!(is_active, n == at, "at {}", self.machines[n].name);
            let hosts = members(&store, &self.own()).is_some();
            assert_eq!(hosts, n == at, "at {}", self.machines[n].name);
        }
        let store = self.store(at);
        let who = store.account(&self.did).unwrap().unwrap();
        let signing = store.signing_key_public(&who).unwrap().unwrap();
        let signing = signing.to_did_key();
        assert_eq!(self.directory.key(&self.did, "atproto"), Some(signing));
        // Only that one can change the identity from now on.
        let ours = store.plc_rotation_key().unwrap().public().to_did_key();
        assert_eq!(self.directory.state(&self.did).rotation_keys, [ours]);
        // And there is nothing that somebody has to see to.
        assert_eq!(store.known(&self.did).unwrap().found, None);
    }

    /// A post is deleted at a machine.
    fn deletes(&self, at: usize, rkey: &str) {
        let one = RecordWrite::Delete {
            collection: POSTS,
            rkey,
        };
        self.store(at).write(&self.did, &[one], now()).unwrap();
    }

    /// A post is changed at a machine.
    fn changes(&self, at: usize, rkey: &str, text: &str) {
        let mut record = Vec::new();
        let value = from_json(json!({"$type": POSTS, "text": text}).to_string().as_bytes());
        assert!(value.unwrap().encode(&mut record));
        let one = RecordWrite::Update {
            collection: POSTS,
            rkey,
            record: &record,
        };
        self.store(at).write(&self.did, &[one], now()).unwrap();
    }

    /// Something is changed at a machine, public and not.
    fn lives_on(&self, at: usize, word: &str) {
        let store = self.store(at);
        post(&store, &self.did, word, word, &[]);
        write(&store, &self.did, &self.own(), word, word, &[]);
        write(&store, &self.did, &self.theirs(), word, word, &[]);
        self.prefer(at, word);
    }
}

/// Writes a post, with these pictures.
fn post(store: &Store, did: &str, rkey: &str, text: &str, pictures: &[&[u8]]) {
    let who = store.account(did).unwrap().unwrap();
    let mut images = Vec::new();
    for picture in pictures {
        store
            .upload_blob(&who, &mut &picture[..], "image/png", now())
            .unwrap();
        images.push(json!({"alt": "", "image": {
            "$type": "blob", "ref": {"$link": Cid::of_raw(picture).to_string()},
            "mimeType": "image/png", "size": picture.len(),
        }}));
    }
    let mut record = json!({
        "$type": POSTS, "text": text, "createdAt": "2026-12-26T01:00:00.000Z",
    });
    if !images.is_empty() {
        record["embed"] = json!({"$type": "app.bsky.embed.images", "images": images});
    }
    let record: Value = from_json(record.to_string().as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(record.encode(&mut bytes));
    let one = RecordWrite::Create {
        collection: POSTS,
        rkey,
        record: &bytes,
    };
    store.write(did, &[one], now()).unwrap();
}

#[test]
fn an_account_goes_to_another_solar_with_all_that_it_has() {
    let scene = Scene::new("one-way", &["one", "two"]);
    scene.is_at(0);
    scene.goes(0, 1, false);
    // What it left is all there, and whoever is about to delete it here is told so.
    let delete = [&scene.did, "--plc", &scene.directory.url];
    scene.run(0, "delete-account", &delete).stopped(&[
        "names https://two.localhost, to which all of its posts were sent from here",
        "nothing was changed",
    ]);
}

#[test]
fn it_goes_back_to_the_first_with_what_was_written_at_the_second() {
    let scene = Scene::new("back", &["one", "two"]);
    scene.goes(0, 1, false);
    scene.lives_on(1, "second");
    scene.deletes(1, "first");
    scene.goes(1, 0, false);
    scene.lives_on(0, "third");
    scene.deletes(0, "second");
    scene.goes(0, 1, false);
}

/// Where it comes home by another way than it left, what is there from before is not known to
/// be the older, and is replaced only by whoever says so.
#[test]
fn it_goes_round_three_of_them_and_is_home_again() {
    let scene = Scene::new("ring", &["one", "two", "three"]);
    for (from, to, asks, word) in [
        (0, 1, false, "second"),
        (1, 2, false, "third"),
        (2, 0, true, "fourth"),
        (0, 1, true, "fifth"),
    ] {
        scene.goes(from, to, asks);
        scene.lives_on(to, word);
    }
}

impl Scene {
    /// A copy of the first store, from while the account was away, is put back after it came
    /// home by a `move-out` of the second: the copy has it as it left, and what it wrote,
    /// changed and deleted since is so at the second alone. Gives what it had until then.
    fn put_back(name: &str) -> (Scene, Had) {
        let mut scene = Scene::new(name, &["one", "two"]);
        for word in ["changed", "deleted"] {
            post(&scene.store(0), &scene.did, word, word, &[]);
        }
        scene.goes(0, 1, false);
        let copy = scene.copy(0);
        scene.lives_on(1, "second");
        scene.changes(1, "changed", "not as it was");
        scene.deletes(1, "deleted");
        scene.goes(1, 0, false);
        let was = scene.had(0);
        scene.puts_back(0, &copy);
        (scene, was)
    }

    /// Makes a copy of the store of a machine, and gives where it is.
    fn copy(&self, at: usize) -> PathBuf {
        let copy = self.dir.file("copy.db");
        let _ = std::fs::remove_file(&copy);
        let into = format!("VACUUM INTO '{}'", copy.display());
        let db = rusqlite::Connection::open(self.dir.file(&self.machines[at].db)).unwrap();
        db.execute_batch(&into).unwrap();
        copy
    }

    /// Puts a copy, in which the account is not active, in the place of a machine's store.
    fn puts_back(&mut self, at: usize, copy: &Path) {
        let machine = &mut self.machines[at];
        machine.child.kill().unwrap();
        machine.child.wait().unwrap();
        for beside in ["wal", "shm"] {
            let _ = std::fs::remove_file(self.dir.file(&format!("{}-{beside}", machine.db)));
        }
        let only_ours = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(copy, only_ours).unwrap();
        std::fs::copy(copy, self.dir.file(&machine.db)).unwrap();
        self.machines[at] = Machine::start(&self.dir, machine.name, &self.directory);
        assert_eq!(active(&self.store(at), &self.did), Some(false));
    }

    /// Runs a command at a machine, for the one who moves.
    fn run(&self, at: usize, command: &str, more: &[&str]) -> Ran {
        let mut args = vec![command, &self.machines[at].db];
        args.extend(more);
        Ran::of(&solarpds(&self.dir, &args).output().unwrap())
    }
}

/// The way that `docs/power.md` names brings all of it.
#[test]
fn a_copy_from_while_it_was_away_gets_the_rest_from_where_it_was() {
    let (scene, mut was) = Scene::put_back("put-back");
    let pass = scene.let_in(0, &[]);
    // Which of two repos in a space is the later nobody can tell it but their owner.
    let before = scene.had(0);
    let said = scene.move_out(1, 0, &pass, &[]);
    let said = said.stopped(&["Nothing was changed", "Give --replace-space"]);
    assert_eq!(scene.had(0), before);
    let flags = scene.replaces(&was, &said);
    let said = scene.move_out(1, 0, &pass, &flags).done();
    says(&said, "it is sent once more");
    let mut has = scene.had(0);
    // Its own space was let go of at both by then. What it wrote there is at the second, and
    // the way to it is said.
    let own = scene.own();
    says(&said, &format!("{own} was let go of here"));
    says(&said, "`solarpds spaces export` puts it into a file");
    assert_eq!(records(&scene.store(1), &scene.did, &own), was.spaces[&own]);
    (was.members, has.members) = (None, None);
    assert_ne!(has.spaces.remove(&own), was.spaces.remove(&own));
    assert_eq!(has, was);
    assert_eq!(active(&scene.store(0), &scene.did), Some(true));
    assert_eq!(active(&scene.store(1), &scene.did), Some(false));
}

/// The same where the first run that would send it is cut off. The next one knows no less of
/// what is missing there.
#[test]
fn a_copy_gets_the_rest_also_if_the_first_run_for_it_was_cut_off() {
    let (scene, was) = Scene::put_back("put-back-cut");
    let pass = scene.let_in(0, &[]);
    let said = scene.move_out(1, 0, &pass, &[]);
    let flags = scene.replaces(&was, &said.stopped(&["Give --replace-space"]));
    // The first machine takes nothing in at this moment.
    scene.run(0, "wind-down", &[]).done();
    let ran = scene.move_out(1, 0, &pass, &flags);
    ran.stopped(&["is not active yet at"]);
    scene.run(0, "wake", &[]).done();
    assert_eq!(active(&scene.store(0), &scene.did), Some(false));
    scene.move_out(1, 0, &pass, &flags).done();
    let has = scene.had(0);
    assert_eq!((has.posts, has.preferences), (was.posts, was.preferences));
    assert_eq!(active(&scene.store(0), &scene.did), Some(true));
}

/// All that the last server has otherwise is that a post was deleted, so nothing is missing at
/// the one that was put back, and it has one too many. That is not public again for it. If it
/// was deleted at the last one, that is known there. One that the last server never had it
/// cannot tell from one that was written at the other, and it asks.
#[test]
fn what_was_deleted_meanwhile_is_not_public_again_with_a_copy() {
    for deleted_at in [2, 1] {
        let name = format!("put-back-deleted-{deleted_at}");
        let mut scene = Scene::new(&name, &["one", "two", "three"]);
        post(&scene.store(0), &scene.did, "regretted", "oh no", &[]);
        scene.goes(0, 1, false);
        let copy = scene.copy(0);
        let replaces = ["--replace-posts".to_owned()];
        if deleted_at == 1 {
            scene.deletes(1, "regretted");
        }
        scene.goes(1, 2, false);
        if deleted_at == 2 {
            scene.deletes(2, "regretted");
        }
        // The first has never heard of the third.
        let pass = scene.let_in(0, &["--replace-posts"]);
        scene.move_out(2, 0, &pass, &replaces).done();
        let was = scene.had(0);
        scene.puts_back(0, &copy);
        assert_ne!(scene.had(0).posts, was.posts);
        let pass = scene.let_in(0, &[]);
        let mut said = scene.move_out(2, 0, &pass, &[]);
        if deleted_at == 1 {
            let asked = said.stopped(&["are at", "and not here", "--replace-posts"]);
            says(&asked, "app.bsky.feed.post/regretted");
            says(&asked, "Nothing was changed");
            // What it says can be done. Nothing can be brought to where it has left.
            assert!(!asked.contains("bring-posts"), "{asked}");
            says(&asked, "`solarpds activate` at that machine");
            assert_eq!(active(&scene.store(0), &scene.did), Some(false));
            said = scene.move_out(2, 0, &pass, &replaces);
        }
        says(&said.done(), "it is sent once more");
        assert_eq!(scene.had(0).posts, was.posts);
        assert_eq!(active(&scene.store(0), &scene.did), Some(true));
    }
}

/// The same where somebody has made the account active before, as it is in the copy. What is
/// missing there is said, with the way to it.
#[test]
fn what_an_active_copy_lacks_is_said_and_can_be_fetched() {
    let (scene, was) = Scene::put_back("put-back-active");
    let (did, url) = (scene.did.as_str(), scene.directory.url.as_str());
    let look = ["plc", "look", "one.db", "--plc", url];
    Ran::of(&solarpds(&scene.dir, &look).output().unwrap());
    // This goes by what the server has seen, which has only just begun to look by itself.
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let listed = scene.run(0, "accounts", &[]).done();
        if listed.contains("the same move as then brings what is missing") {
            break;
        }
        assert!(Instant::now() < end, "{listed}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let said = scene.run(0, "activate", &[did, "--plc", url]).done();
    says(&said, "It was at https://two.localhost in the meantime");
    says(&said, "`solarpds bring-posts one.db");
    post(&scene.store(0), &scene.did, "since", "good evening", &[]);
    let pass = scene.let_in(0, &[]);
    let said = scene.move_out(1, 0, &pass, &scene.replaces(&was, "")).said;
    says(&said, "app.bsky.feed.post/second");
    // The one that is there as it was before is named as well.
    says(&said, "app.bsky.feed.post/changed");
    says(&said, "`solarpds bring-posts <store>");
    // Nor does the machine that has the rest let go of it without a word.
    scene
        .run(1, "delete-account", &[did, "--plc", url])
        .stopped(&["was put back to a copy since, look at it there first"]);
    scene
        .run(0, "let-in", &[did, "--close", "--plc", url])
        .done();
    let make = "`solarpds app-password two.db ";
    says(&said, make);
    let word = scene
        .run(1, "app-password", &[did, "create", "bring"])
        .done();
    let word = word.split_once(": ").unwrap().1;
    let word = word.split_whitespace().next().unwrap();
    let from = scene.machines[1].url.clone();
    let args = [did, "--from", &from, "--password", word, "--all"];
    let said = scene.run(0, "bring-posts", &args);
    said.stopped(&["app.bsky.feed.post/changed", "were left as they are here"]);
    let mut has = scene.had(0).posts;
    assert!(has.remove("since").is_some());
    // What was changed or deleted there is as it was in the copy, and is said.
    assert!(has.remove("deleted").is_some());
    let mut was = was.posts;
    assert_ne!(has.remove("changed"), was.remove("changed"));
    assert_eq!(has, was);
}

const SINCE: &[u8] = b"\x89PNG what was seen there since";
const AT_THEIRS: &[u8] = b"\x89PNG what was seen at theirs since";

impl Scene {
    /// The machine that it goes to is put back, once it is there, to a copy from the middle of
    /// that move. Since that copy it wrote in its own space and in another's, with a picture in
    /// each. Gives the pass, and what it had.
    fn put_back_amid(name: &str) -> (Scene, String, Had) {
        let mut scene = Scene::new(name, &["one", "two"]);
        let pass = scene.let_in(1, &[]);
        let refused = |req: &Req| (req.method == "POST").then(|| Reply::error(503, "No", "later"));
        scene.directory.twist(refused);
        let said = scene.move_out(0, 1, &pass, &[]);
        said.stopped(&["takes it back"]);
        scene.directory.straight();
        let copy = scene.copy(1);
        let close = [&scene.did, "--close", "--plc", &scene.directory.url];
        scene.run(0, "move-out", &close);
        scene.lives_on(0, "since");
        for (space, seen) in [(scene.own(), SINCE), (scene.theirs(), AT_THEIRS)] {
            let store = scene.store(0);
            write(&store, &scene.did, &space, "look", "look", &[seen]);
        }
        let was = scene.had(0);
        scene.move_out(0, 1, &pass, &[]).done();
        assert_eq!(scene.had(1), was);
        scene.puts_back(1, &copy);
        assert_ne!(scene.had(1), was);
        (scene, pass, was)
    }

    /// The space of the last of the others.
    fn theirs(&self) -> String {
        room(self.others.last().unwrap(), "theirs")
    }

    /// Where a machine has a picture of a space, if it does.
    fn picture(&self, at: usize, name: &str, picture: &[u8]) -> Option<PathBuf> {
        let store = self.store(at);
        let who = store.account(&self.did).unwrap().unwrap();
        let head = store.space_head(&who, space(name)).unwrap().unwrap();
        let blob = store.space_blob(&head, &Cid::of_raw(picture)).unwrap();
        blob.map(|blob| blob.path)
    }

    /// A run that stops at this picture, which cannot be read at that moment.
    fn stops_at(&self, name: &str, picture: &[u8], pass: &str, flags: &[String]) {
        let path = self.picture(0, name, picture).unwrap();
        let away = path.with_extension("away");
        std::fs::rename(&path, &away).unwrap();
        let ran = self.move_out(0, 1, pass, flags);
        ran.stopped(&["is not active yet at", name]);
        std::fs::rename(&away, &path).unwrap();
        assert_eq!(self.picture(1, name, picture), None);
    }
}

/// What it wrote in its own space is here alone by then, and that was let go of here. So it is
/// sent as well, also if the first run for it stops halfway.
#[test]
fn a_copy_from_the_middle_of_a_move_gets_what_is_new_in_its_own_space_too() {
    let (scene, pass, was) = Scene::put_back_amid("put-back-amid");
    let own = scene.own();
    // Which is the later is asked of this one as of any other.
    let said = scene.move_out(0, 1, &pass, &[]);
    let said = said.stopped(&[
        "Nothing was changed",
        &format!("Give --replace-space {own}"),
    ]);
    scene.stops_at(&own, SINCE, &pass, &scene.replaces(&was, &said));
    let said = scene.move_out(0, 1, &pass, &[]).done();
    assert_eq!(scene.had(1), was, "{said}");
    assert!(scene.picture(1, &own, SINCE).is_some(), "{said}");
    assert_eq!(active(&scene.store(1), &scene.did), Some(true));
}

/// The pictures come after what names them. The next run does not take those for sent that an
/// earlier one had begun with, nor those that a server had before it was put back.
#[test]
fn a_copy_gets_the_pictures_of_a_space_also_if_it_has_all_that_names_them() {
    let (mut scene, pass, was) = Scene::put_back_amid("put-back-pictures");
    let (own, theirs) = (scene.own(), scene.theirs());
    let mut flags: Vec<String> = ["--leave-space", &own, "--replace-space", &theirs]
        .map(str::to_owned)
        .into();
    scene.stops_at(&theirs, AT_THEIRS, &pass, &flags);
    flags.truncate(2);
    let copy = scene.copy(1);
    for _ in 0..2 {
        let said = scene.move_out(0, 1, &pass, &flags).done();
        assert!(
            scene.picture(1, &theirs, AT_THEIRS).is_some(),
            "it is not there: {said}"
        );
        let mut has = scene.had(1);
        assert_ne!(has.spaces.remove(&own), was.spaces.get(&own).cloned());
        scene.puts_back(1, &copy);
    }
}

/// What was changed here after a move that came to nothing goes along with the next one. The
/// other machine shows no birth date, and that is no change that somebody made there.
#[test]
fn a_birth_date_that_is_not_shown_is_not_taken_for_a_change() {
    let scene = Scene::new("birth-date", &["one", "two"]);
    let pass = scene.let_in(1, &[]);
    let refused = |req: &Req| (req.method == "POST").then(|| Reply::error(503, "No", "later"));
    scene.directory.twist(refused);
    scene.move_out(0, 1, &pass, &[]).stopped(&["takes it back"]);
    scene.directory.straight();
    let (did, url) = (scene.did.as_str(), scene.directory.url.as_str());
    let close = scene.run(0, "move-out", &[did, "--close", "--plc", url]);
    println!("{}", close.said);
    assert_eq!(active(&scene.store(0), did), Some(true));
    scene.prefer(0, "changed here since");
    let was = scene.had(0).preferences;
    let said = scene.move_out(0, 1, &pass, &[]).done();
    assert!(!said.contains("were changed there"), "{said}");
    assert_eq!(scene.had(1).preferences, was);
}
