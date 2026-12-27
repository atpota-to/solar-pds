//! The commands that open, change, show and close a door for an account that moves over the
//! network: `let-in` and `let-out`.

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
use mover::{Directory, Pds, Ran, Reply, says, solarpds};
use solarpds_drisl::Value;
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{By, Door, Here, RecordWrite, Seen, Signed, Store};

const HOUR: u64 = 3_600_000_000;

/// One store of a server called `here.test`, another server, and the directory both go by.
struct Scene {
    dir: TempDir,
    directory: Directory,
    other: Pds,
}

/// A rotation key of somebody's own.
fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap()
}

fn did_key(n: u8) -> String {
    key(n).public().to_did_key()
}

fn micros() -> u64 {
    mover::now()
}

impl Scene {
    fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("letting-{name}"));
        let directory = Directory::start();
        let other = Pds::start(&dir, "other", &directory);
        drop(Store::open(&dir.file("here.db")).unwrap());
        Scene {
            dir,
            directory,
            other,
        }
    }

    /// Makes an account in a store, with these rotation keys above the store's.
    fn account(&self, db: &str, handle: &str, host: &str, keys: &[String]) -> String {
        let mut args = vec!["create-account", db, "--handle", handle, "--hostname", host];
        for key in keys {
            args.extend(["--recovery-key", key]);
        }
        let said = self.run(&args, &["--any-handle"]).done();
        let did = said
            .split_whitespace()
            .find(|it| it.starts_with("did:plc:"));
        did.unwrap().trim_end_matches(',').to_owned()
    }

    fn run(&self, args: &[&str], more: &[&str]) -> Ran {
        let mut all = args.to_vec();
        all.extend(more);
        all.extend(["--plc", &self.directory.url]);
        Ran::of(&solarpds(&self.dir, &all).output().unwrap())
    }

    fn here(&self) -> Store {
        Store::open_existing(&self.dir.file("here.db")).unwrap()
    }

    fn door(&self, did: &str) -> Option<Box<Door>> {
        self.here().door(did, micros()).unwrap()
    }

    fn let_in(&self, did: &str, more: &[&str]) -> Ran {
        self.run(&["let-in", "here.db", did, "--hostname", "here.test"], more)
    }

    fn let_out(&self, did: &str, more: &[&str]) -> Ran {
        self.run(&["let-out", "here.db", did, "--to", &self.other.url], more)
    }
}

/// It stopped, and said how the program is used.
#[track_caller]
fn is_no_use(ran: Ran) {
    assert!(!ran.ok && ran.said.contains("usage:"), "{}", ran.said);
}

/// The word after these in what was said.
fn after<'a>(said: &'a str, words: &str) -> &'a str {
    let rest = said
        .split_once(words)
        .unwrap_or_else(|| panic!("no {words:?} in {said}"));
    rest.1.split_whitespace().next().unwrap()
}

const PASS: &str = "Its pass, which is shown this once:";
const CODE: &str = "The code, which is shown this once:";

/// Whether this is the pass of the door of a DID, without anybody going in at one out.
fn opens(scene: &Scene, did: &str, pass: &str) -> bool {
    scene
        .here()
        .enter_door(did, pass, micros())
        .unwrap()
        .is_some()
}

#[test]
fn a_door_in_is_opened_changed_shown_and_closed() {
    let scene = Scene::new("in");
    let did = scene.account(
        "other.db",
        "ann.example.org",
        "other.test",
        &[did_key(1), did_key(2)],
    );
    let mine = did_key(1);
    let said = scene.let_in(&did, &["--recovery-key", &mine]).done();
    let pass = after(&said, PASS).to_owned();
    assert!(opens(&scene, &did, &pass));
    let door = scene.door(&did).unwrap();
    assert!(!door.is_out());
    assert_eq!(door.terms.recovery_keys, std::slice::from_ref(&mine));
    assert_eq!(door.terms.directory, scene.directory.url);
    // The handle that was shown is the one that comes, whatever the DID says by then.
    assert_eq!(door.terms.handle.as_deref(), Some("ann.example.org"));
    let end = micros() + 24 * HOUR;
    assert!((end - HOUR / 6..=end).contains(&door.end));
    says(&said, &format!("{:032x}", u128::from_be_bytes(door.id)));
    says(
        &said,
        &format!("is open until {}", solarpds_repo::datetime(door.end)),
    );
    // What the directory has, and what becomes of each key.
    says(&said, "handle  ann.example.org");
    says(&said, "server  https://other.test");
    says(&said, &format!("{mine}: yours, and it stays"));
    says(&said, &format!("{}: it goes", did_key(2)));
    says(&said, "If one of them is yours, give it");
    says(&said, "has to be running");
    // Whole lines to copy, for each tool.
    says(
        &said,
        &format!(
            "move-out '<store at the old server>' {did} --to https://here.test --password {pass}\n"
        ),
    );
    says(&said, "Write nothing at the old server");
    // What it lets in, and what puts an end to it.
    says(&said, "It takes in 20 GB at most");
    says(
        &said,
        "which a tool that signs out does not: solarpds let-in here.db",
    );
    says(
        &said,
        &format!(
            "goat account migrate --pds-host https://here.test --new-handle ann.example.org \
             --new-password {pass}"
        ),
    );
    says(&said, "rotation key stays empty");

    // The same command again changes what is named and keeps the rest.
    let said = scene
        .let_in(
            &did,
            &["--handle", "ann.here.test", "--most", "3", "--hours", "48"],
        )
        .done();
    assert!(!said.contains(PASS), "{said}");
    says(&said, "the one from before");
    says(
        &said,
        "--new-handle ann.here.test --new-password '<the pass",
    );
    says(&said, "It takes in 3 GB at most");
    // What the terms say of the handle, `move-out` has to be told as well.
    says(&said, "from before>' --handle ann.here.test\n");
    assert!(opens(&scene, &did, &pass));
    let changed = scene.door(&did).unwrap();
    assert_eq!(changed.id, door.id);
    assert!(changed.end > door.end + 20 * HOUR);
    assert_eq!(changed.terms.handle.as_deref(), Some("ann.here.test"));
    assert_eq!(changed.terms.most, 3_000_000_000);
    // A key that was given stays, or this run would have taken it out of the DID.
    assert_eq!(changed.terms.recovery_keys, std::slice::from_ref(&mine));
    says(&said, &format!("{mine}: yours, and it stays"));

    // Another pass, for the same door.
    let said = scene.let_in(&did, &["--new-pass"]).done();
    let new = after(&said, PASS).to_owned();
    assert!(opens(&scene, &did, &new) && !opens(&scene, &did, &pass));
    assert_eq!(scene.door(&did).unwrap().id, door.id);

    // It leads one way.
    scene.let_out(&did, &[]).stopped(&["no account"]);
    let close = ["let-in", "here.db", &did, "--close"];
    says(&scene.run(&close, &[]).done(), "is closed");
    assert!(scene.door(&did).is_none());
    says(&scene.run(&close, &[]).done(), "no door open");
}

#[test]
fn a_door_in_is_for_an_account_that_is_not_here_already() {
    let scene = Scene::new("in-here");
    let did = scene.account("here.db", "ann.example.org", "here.test", &[]);
    // Active: for looking, which it says.
    let said = scene.let_in(&did, &[]).done();
    says(&said, "active here already");
    assert!(scene.door(&did).unwrap().active.is_some());
    scene
        .run(&["let-in", "here.db", &did, "--close"], &[])
        .done();

    // Inactive, and named: by `deactivate`, and then there is nothing to bring, or since the
    // store was put back to a copy, and then there is.
    scene.here().deactivate(&did, micros()).unwrap();
    let said = scene.let_in(&did, &[]).done();
    says(&said, "If nothing is to come in");
    says(&said, &format!("`solarpds activate here.db {did}`"));
    assert!(scene.door(&did).unwrap().active.is_none());
    scene
        .run(&["let-in", "here.db", &did, "--close"], &[])
        .done();
    // By the name that it has here, and under another name of the server's it is a move.
    let other = [
        "let-in",
        "here.db",
        "ann.example.org",
        "--hostname",
        "new.test",
    ];
    scene.run(&other, &[]).done();
    assert!(scene.door(&did).is_some());
}

#[test]
fn a_door_in_is_not_opened_for_what_makes_no_sense() {
    let scene = Scene::new("in-no");
    let did = scene.account("other.db", "ann.example.org", "other.test", &[]);
    scene.account("here.db", "bob.example.org", "here.test", &[]);
    scene.let_in(&did, &["--hours", "0"]).stopped(&["--hours"]);
    scene
        .let_in(&did, &["--hours", "169"])
        .stopped(&["168 at most"]);
    scene.let_in(&did, &["--most", "much"]).stopped(&["--most"]);
    scene.let_in(&did, &["--most", "0"]).stopped(&["--most"]);
    scene
        .let_in(&did, &["--recovery-key", "abc"])
        .stopped(&["is not a did:key"]);
    scene
        .let_in(&did, &["--handle", "no handle"])
        .stopped(&["is not a handle"]);
    scene
        .let_in(&did, &["--handle", "bob.example.org"])
        .stopped(&["has the handle bob.example.org"]);
    is_no_use(scene.let_in(&did, &["--to", "https://x.test"]));
    is_no_use(scene.let_in(&did, &["--close", "--new-pass"]));
    let keys: Vec<String> = (1..6).map(did_key).collect();
    let five: Vec<&str> = keys
        .iter()
        .flat_map(|key| ["--recovery-key", key])
        .collect();
    scene
        .let_in(&did, &five)
        .stopped(&["5 rotation keys at most"]);
    scene
        .let_in("nobody", &[])
        .stopped(&["neither a DID nor a handle"]);
    scene
        .let_in("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", &[])
        .stopped(&["404"]);
    is_no_use(scene.run(&["let-in", "here.db", &did], &[]));
    assert!(scene.here().doors().unwrap().is_empty());
}

/// Whoever comes to a new machine by a tool of others has nothing there before.
#[test]
fn a_door_in_may_be_the_first_thing_at_a_new_machine() {
    let scene = Scene::new("in-first");
    let did = scene.account("other.db", "ann.example.org", "other.test", &[]);
    let path = scene.dir.file("first.db");
    let no = &["no store"];
    scene
        .run(&["let-in", "first.db", &did, "--close"], &[])
        .stopped(no);
    let out = ["let-out", "first.db", &did, "--to", "https://x.test"];
    scene.run(&out, &[]).stopped(no);
    let args = ["let-in", "first.db", "nobody", "--hostname", "here.test"];
    scene.run(&args, &[]).stopped(no);
    assert!(!path.exists());
    let args = ["let-in", "first.db", &did, "--hostname", "here.test"];
    scene.run(&args, &[]).done();
    let doors = Store::open_existing(&path).unwrap().doors().unwrap();
    assert_eq!(doors.len(), 1);
}

/// What somebody else did with the DID goes along with whoever leaves, and is told of nowhere
/// after that.
#[test]
fn a_door_out_is_not_opened_unasked_for_a_did_that_somebody_else_changed() {
    let scene = Scene::new("out-changed");
    let did = scene.account("here.db", "ann.example.org", "here.test", &[did_key(1)]);
    let mut state = scene.directory.state(&did);
    state.also_known_as.push("https://thief.test".to_owned());
    let prev = plc::cid(scene.directory.log(&did).last().unwrap());
    let ours = scene.here().plc_rotation_key().unwrap();
    let theirs = plc::sign(&state.operation(prev.as_ref()), &ours).unwrap();
    scene.directory.take(&did, theirs);
    for _ in 0..2 {
        scene.let_out(&did, &[]).stopped(&[
            "somebody has one of its keys",
            "it goes along with",
            "--yes says it beforehand",
        ]);
        assert!(scene.door(&did).is_none());
    }
    scene.let_out(&did, &["--yes"]).done();
    // That was the answer, and what is said of the door later asks nothing.
    let said = scene.let_out(&did, &["--hours", "2"]).done();
    assert!(!said.contains("goes along"), "{said}");
}

#[test]
fn a_door_out_is_opened_and_gives_a_code_and_is_closed() {
    let scene = Scene::new("out");
    let mine = did_key(1);
    let did = scene.account(
        "here.db",
        "ann.example.org",
        "here.test",
        std::slice::from_ref(&mine),
    );
    let said = scene.let_out(&did, &[]).done();
    let pass = after(&said, PASS).to_owned();
    assert!(!said.contains(CODE), "{said}");
    says(
        &said,
        &format!("{mine}: it stays, and can take the account back. Is this yours?"),
    );
    says(&said, "this server's: the new one's takes its place");
    says(&said, "did:web:pds.test");
    says(&said, "nothing can be written");
    says(&said, "`solarpds move-out` takes that along");
    // Whole lines to copy, for each tool, and where the code comes from.
    let there = &scene.other.url;
    says(&said, &format!("  solarpds let-out here.db {did} --code\n"));
    says(&said, &format!("  goat account login -u {did} -p {pass}\n"));
    says(
        &said,
        &format!(
            "  goat account migrate --pds-host {there} --new-handle ann.example.org --new-password \
             '<another password>' --new-email '<your mail>' --plc-token '<the code>'\n"
        ),
    );
    says(
        &said,
        &format!("the password {pass}, the new server {there} and"),
    );
    says(&said, "none comes");
    says(&said, "Each code ends the one before it");
    says(&said, &format!("sign in here with {did}"));
    assert!(!said.contains("earlier door"), "{said}");
    let door = scene.door(&did).unwrap();
    let to = door.terms.to.clone().unwrap();
    assert_eq!(
        (to.address.as_str(), to.in_did.as_str()),
        (&*scene.other.url, &*scene.other.url)
    );
    assert_eq!(to.server, "did:web:pds.test");
    assert!(!door.has_code() && door.signed_in.is_none());

    // The code by itself, and with a change of the door, which keeps the pass.
    let code = ["let-out", "here.db", &did, "--code"];
    let said = scene.run(&code, &[]).done();
    let first = after(&said, CODE).to_owned();
    says(&said, "Send it by another way than the pass");
    assert!(scene.door(&did).unwrap().has_code());
    let said = scene.let_out(&did, &["--hours", "2", "--code"]).done();
    assert_ne!(after(&said, CODE), first);
    says(
        &said,
        &format!("goat account login -u {did} -p '<the pass from before>'\n"),
    );
    let changed = scene.door(&did).unwrap();
    assert_eq!((changed.id, &changed.terms), (door.id, &door.terms));
    assert!(changed.end < door.end);
    assert!(opens(&scene, &did, &pass));

    // Another destination, or the other way, only once it is closed.
    let there = Pds::start(&scene.dir, "third", &scene.directory);
    let to_there = ["let-out", "here.db", &did, "--to", &there.url];
    scene.run(&to_there, &[]).stopped(&[&did, "a door is open"]);
    let in_did = ["--address-in-did", "https://new.example.net/"];
    scene.let_out(&did, &in_did).stopped(&["a door is open"]);
    scene.let_in(&did, &[]).stopped(&["a door is open"]);
    assert!(scene.here().no_writes(&did, micros()).unwrap().is_some());
    let close = ["let-out", "here.db", &did, "--close"];
    says(&scene.run(&close, &[]).done(), "is closed");
    assert!(scene.here().no_writes(&did, micros()).unwrap().is_none());
    scene.run(&code, &[]).stopped(&[&did]);
    scene.run(&to_there, &in_did).done();
    // Named once, where the DID will say that it is stays so.
    scene.run(&to_there, &["--hours", "3"]).done();
    let to = scene.door(&did).unwrap().terms.to.unwrap();
    assert_eq!(
        (to.address, to.in_did.as_str()),
        (there.url, "https://new.example.net")
    );
}

#[test]
fn a_door_out_needs_a_key_of_the_owners_above_this_servers() {
    let scene = Scene::new("out-keys");
    let without = scene.account("here.db", "ann.example.org", "here.test", &[]);
    let refused = scene.let_out(&without, &[]).stopped(&[
        "no rotation key above",
        "`solarpds plc key <key-file>`",
        "--recovery-key",
        "`solarpds move-out` does without one",
    ]);
    says(&refused, &format!("`solarpds plc change here.db {without}"));
    let mine = did_key(1);
    let with = scene.account(
        "here.db",
        "bob.example.org",
        "here.test",
        std::slice::from_ref(&mine),
    );
    scene
        .let_out(&with, &["--drop-key", &mine])
        .stopped(&["no rotation key above"]);
    scene
        .let_out(&with, &["--drop-key", &did_key(9)])
        .stopped(&["no such rotation key"]);

    // One that somebody else put below this server's does not count.
    let ours = scene.here().plc_rotation_key().unwrap();
    let mut state = scene.directory.state(&without);
    state.rotation_keys.push(did_key(3));
    let log = scene.directory.log(&without);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    scene.directory.take(&without, op);
    scene
        .let_out(&without, &[])
        .stopped(&["no rotation key above"]);
    assert!(scene.here().doors().unwrap().is_empty());
}

#[test]
fn a_door_out_is_not_opened_where_the_account_would_come_to_harm() {
    let scene = Scene::new("out-no");
    let mine = [did_key(1)];
    let did = scene.account("here.db", "ann.example.org", "here.test", &mine);
    let below = scene.account("here.db", "bob.here.test", "here.test", &mine);

    // A name that is this server's does not go along.
    scene
        .let_out(&below, &[])
        .stopped(&["bob.here.test belongs to this server", "--handle"]);
    let said = scene
        .let_out(&below, &["--handle", "bob.example.org"])
        .done();
    says(&said, "the handle will be bob.example.org");
    // A tool that asks for both gets both.
    says(&said, "the handle is bob.here.test, the password");
    says(&said, "the new handle bob.example.org");

    // Not to itself, however it is named, nor to what is no server.
    for to in [
        "here.test",
        "ftp://new.test",
        "https://",
        "https://new.test/xrpc",
        "https://me@new.test",
        "https://n\u{e9}w.test",
    ] {
        let args = ["let-out", "here.db", &did, "--to", to];
        scene.run(&args, &[]).stopped(&["not a server's address"]);
    }
    // Nor to anywhere that is not close by, without TLS.
    for to in [
        "http://new.test",
        "http://1.1.1.1",
        "http://[2606:4700::1111]:80",
    ] {
        let args = ["let-out", "here.db", &did, "--to", to];
        scene.run(&args, &[]).stopped(&["is asked with https://"]);
    }
    is_no_use(scene.let_out(&did, &["--close"]));
    is_no_use(scene.run(&["let-out", "here.db", &did], &[]));
    is_no_use(scene.run(&["let-out", "here.db", &did, "--code"], &["--new-pass"]));
    scene
        .let_out(&did, &["--address-in-did", "https://HERE.test/"])
        .stopped(&["is this server"]);
    scene.other.twist(|req| {
        let is_it = req.nsid == "com.atproto.server.describeServer";
        is_it.then(|| mover::Reply::json(&serde_json::json!({"did": "did:web:here.test"})))
    });
    scene.let_out(&did, &[]).stopped(&["is this server"]);
    scene.other.twist(|req| {
        let is_it = req.nsid == "com.atproto.server.describeServer";
        is_it.then(|| mover::Reply::json(&serde_json::json!({"did": "nobody"})))
    });
    scene
        .let_out(&did, &[])
        .stopped(&["does not say which server it is"]);
    scene.other.straight();
    scene
        .let_out(&did, &["--forget"])
        .stopped(&["--forget goes with --close"]);

    // Nor for one that is not active here.
    scene.here().deactivate(&did, micros()).unwrap();
    scene.let_out(&did, &[]).stopped(&["not active here"]);
    assert_eq!(scene.here().doors().unwrap().len(), 1);
}

#[test]
fn a_door_out_counts_the_blobs_that_are_not_here() {
    let scene = Scene::new("out-blobs");
    let did = scene.account("here.db", "ann.example.org", "here.test", &[did_key(1)]);
    // A record that names a picture which never came, as an import leaves it.
    let store = scene.here();
    let account = store.account(&did).unwrap().unwrap();
    let blob = solarpds_drisl::Cid::of_raw(b"a picture");
    let db = rusqlite::Connection::open(scene.dir.file("here.db")).unwrap();
    db.execute(
        "INSERT INTO record_blob (account, cid, collection, rkey, mime) \
         VALUES (?1, ?2, 'a.b.c', 'x', 'image/png')",
        (account.id, blob.as_bytes().as_slice()),
    )
    .unwrap();
    scene
        .let_out(&did, &[])
        .stopped(&["1 of the blobs", "--leave-missing-blobs"]);
    scene.let_out(&did, &["--leave-missing-blobs"]).done();
    assert!(scene.door(&did).unwrap().terms.leave_missing_blobs);
}

#[test]
fn whoever_goes_on_after_an_earlier_door_hears_that_something_was_written_since() {
    let scene = Scene::new("out-since");
    let did = scene.account("here.db", "ann.example.org", "here.test", &[did_key(1)]);
    let said = scene.let_out(&did, &["--hours", "1"]).done();
    assert!(opens(&scene, &did, after(&said, PASS)));
    let end = scene.door(&did).unwrap().end;
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "since",
        record: b"\xa1e$typerapp.bsky.feed.post",
    };
    scene.here().write(&did, &[write], end + 1).unwrap();
    let said = scene.let_out(&did, &[]).done();
    says(&said, "Whatever was copied then is not all");
}

/// What a tool gets for the code: an operation that has the account at the other server, which
/// it can send whenever it likes.
fn handed_out(scene: &Scene, did: &str) -> Value {
    let store = scene.here();
    let code = store.new_door_code(did, micros()).unwrap();
    let log = scene.directory.log(did);
    let before = store.before(did).unwrap();
    let (seen, state) = Seen::checked(did, &log).unwrap();
    let mut state = state.unwrap();
    state.services[0].1.endpoint.clone_from(&scene.other.url);
    for (_, key) in &mut state.verification_methods {
        *key = did_key(9);
    }
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let ours = store.plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    let signed = Signed::checked(&log, &op).unwrap();
    let directory = &scene.directory.url;
    let by = By::LetOut(&code);
    store
        .keep(&before, &seen, &signed, by, directory, micros())
        .unwrap();
    assert!(!is_active(scene, did));
    op
}

fn is_active(scene: &Scene, did: &str) -> bool {
    scene.here().before(did).unwrap().account == Here::Active
}

#[test]
fn closing_a_door_takes_back_what_was_handed_out_at_it() {
    let scene = Scene::new("close");
    let mine = [did_key(1)];
    let did = scene.account("here.db", "ann.example.org", "here.test", &mine);
    let close = ["let-out", "here.db", &did, "--close"];
    scene.let_out(&did, &[]).done();
    let op = handed_out(&scene, &did);

    // The owner can have a new pass and a new code for the same operation, but no other
    // command has a say while it is on its way.
    let said = scene.let_out(&did, &["--new-pass"]).done();
    says(&said, PASS);
    says(&scene.run(&close[..3], &["--code"]).done(), CODE);

    // Without the directory it cannot be known that it is over.
    scene
        .directory
        .twist(|_| Some(Reply::error(500, "Busy", "not today")));
    scene.run(&close, &[]).stopped(&["500"]);
    assert!(scene.door(&did).is_some());
    scene.directory.straight();
    let said = scene.run(&close, &[]).done();
    says(
        &said,
        "can never land, and the account is active here again",
    );
    says(&said, "is closed");
    assert!(is_active(&scene, &did) && scene.door(&did).is_none());
    assert_eq!(scene.directory.log(&did).len(), 2);
    let late = scene.directory.ledger().take(&did, &op);
    assert!(late.is_err(), "it was taken all the same");

    // The next one is not to be had back, as the directory refuses that. The owner may let go
    // of it.
    scene.let_out(&did, &[]).done();
    let op = handed_out(&scene, &did);
    scene.directory.twist(|req| {
        let is_post = req.method == "POST";
        is_post.then(|| Reply::error(400, "No", "not this one"))
    });
    let said = scene.run(&close, &[]).stopped(&["nothing is closed"]);
    says(&said, "--forget");
    assert!(scene.door(&did).is_some());
    let said = scene.run(&close, &["--forget"]).done();
    says(&said, "is let go of. Whoever has it can still send it");
    says(&said, &format!("`solarpds activate here.db {did}`"));
    assert!(!is_active(&scene, &did) && scene.door(&did).is_none());
    scene.directory.straight();
    scene.directory.take(&did, op);
}

/// What was handed out can never land once somebody with a copy of the store has used its key,
/// and to close the door is told so.
#[test]
fn closing_a_door_tells_what_somebody_else_did_since() {
    let scene = Scene::new("close-since");
    let did = scene.account("here.db", "ann.example.org", "here.test", &[did_key(1)]);
    scene.let_out(&did, &[]).done();
    handed_out(&scene, &did);
    let mut state = scene.directory.state(&did);
    state.also_known_as.push("https://thief.test".to_owned());
    let prev = plc::cid(scene.directory.log(&did).last().unwrap());
    let ours = scene.here().plc_rotation_key().unwrap();
    let theirs = plc::sign(&state.operation(prev.as_ref()), &ours).unwrap();
    scene.directory.take(&did, theirs);
    let close = ["let-out", "here.db", &did, "--close"];
    let said = scene.run(&close, &[]).done();
    says(&said, "somebody has one of its keys");
    says(&said, "is closed");
    assert!(is_active(&scene, &did));
    scene.let_out(&did, &[]).stopped(&["it goes along with"]);
}

#[test]
fn a_door_stays_with_the_directory_that_it_was_opened_with() {
    let scene = Scene::new("directory");
    let did = scene.account("other.db", "ann.example.org", "other.test", &[]);
    scene.let_in(&did, &[]).done();
    let elsewhere = Directory::start();
    let open = ["let-in", "here.db", &did, "--hostname", "here.test"];
    let args = [&open[..], &["--plc", &elsewhere.url]].concat();
    let ran = Ran::of(&solarpds(&scene.dir, &args).output().unwrap());
    ran.stopped(&["goes by the PLC directory", &scene.directory.url]);
    // Nobody has to name it again.
    Ran::of(&solarpds(&scene.dir, &open).output().unwrap()).done();
    let door = scene.door(&did).unwrap();
    assert_eq!(door.terms.directory, scene.directory.url);
}

#[test]
fn what_is_kept_of_a_door_and_does_not_read_can_be_let_go_of() {
    let scene = Scene::new("odd");
    let did = scene.account("here.db", "ann.example.org", "here.test", &[]);
    let db = rusqlite::Connection::open(scene.dir.file("here.db")).unwrap();
    db.execute(
        "INSERT INTO secret (name, value) VALUES ('door:' || ?1, x'a1616101')",
        [&did],
    )
    .unwrap();
    let close = ["let-out", "here.db", &did, "--close"];
    scene.run(&close, &[]).stopped(&["--close --forget"]);
    let said = scene.run(&close, &["--forget"]).done();
    says(&said, "could not be read, and is gone");
    scene.let_in(&did, &[]).done();
}
