//! `move-in` of an account that is in spaces: what comes along, what is noticed
//! between the two runs, and what a server that is broken, hostile or from
//! before spaces makes of it.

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
use serde_json::{Value as Json, json};
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, SigningKey, plc};
use solarpds_space::star;
use solarpds_store::Store;
use solarpds_store::space::Owed;
use std::io::Read;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PICTURE: &[u8] = b"\x89PNG what was seen in the room";
const OTHER_PICTURE: &[u8] = b"\x89PNG what was seen far away";

/// An account at another PDS, which is on its way here.
struct Scene {
    dir: TempDir,
    directory: Directory,
    old: Pds,
    did: String,
}

impl Scene {
    /// Its spaces are made by whoever asks for the scene.
    fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("space-in-{name}"));
        let directory = Directory::start();
        let old = Pds::start(&dir, "old", &directory);
        let did = make_account(&dir, "old.db", "mover.test", "old.test", &directory);
        Scene {
            dir,
            directory,
            old,
            did,
        }
    }

    /// The account with a space of its own, whose policy and members are
    /// published in it, and a repo in one elsewhere; a picture in each.
    fn furnished(name: &str) -> Scene {
        let scene = Scene::new(name);
        let store = scene.old.store();
        let (own, far) = (scene.own(), scene.far());
        found(&store, &scene.did, &own, &[FAR], true);
        write(&store, &scene.did, &own, "one", "hello", &[PICTURE]);
        write(
            &store,
            &scene.did,
            &far,
            "two",
            "from afar",
            &[OTHER_PICTURE],
        );
        scene
    }

    fn own(&self) -> String {
        room(&self.did, "own")
    }

    fn far(&self) -> String {
        room(FAR, "far")
    }

    fn command(&self, more: &[&str]) -> std::process::Command {
        let mut args = vec![
            "move-in",
            "here.db",
            "--from",
            &self.old.url,
            "--handle",
            "mover.test",
            "--password",
            "the-password",
            "--hostname",
            "pds.solar.test",
            "--plc",
            &self.directory.url,
        ];
        args.extend(more);
        solarpds(&self.dir, &args)
    }

    fn run(&self, more: &[&str]) -> Ran {
        Ran::of(&self.command(more).output().unwrap())
    }

    /// The first run.
    fn copy(&self) -> Ran {
        self.run(&[])
    }

    /// The second.
    fn finish(&self) -> Ran {
        self.run(&["--token", "12345-ABCDE"])
    }

    fn here(&self) -> Store {
        Store::open_existing(&self.dir.file("here.db")).unwrap()
    }

    /// The first run did not end in a code being asked for, and nothing has
    /// moved.
    fn no_code(&self) {
        let nsid = "com.atproto.identity.requestPlcOperationSignature";
        assert_eq!(self.old.asked(nsid), 0, "a code was asked for");
        self.not_moved();
    }

    /// Nothing has moved: no operation was signed, and the account is where it
    /// was.
    fn not_moved(&self) {
        assert_eq!(self.old.asked("com.atproto.identity.signPlcOperation"), 0);
        assert_eq!(self.directory.log(&self.did).len(), 1);
        assert_eq!(active(&self.old.store(), &self.did), Some(true));
        assert_ne!(active(&self.here(), &self.did), Some(true));
    }

    /// The account is here, and nowhere else.
    fn moved(&self) {
        assert_eq!(self.directory.endpoint(&self.did), "https://pds.solar.test");
        assert_eq!(active(&self.here(), &self.did), Some(true));
        assert_eq!(active(&self.old.store(), &self.did), Some(false));
    }

    /// What the account had in the two spaces of [`Scene::furnished`] is here.
    fn all_here(&self) {
        let (old, here) = (self.old.store(), self.here());
        for space in [self.own(), self.far()] {
            let there = records(&old, &self.did, &space).unwrap();
            assert_eq!(records(&here, &self.did, &space), Some(there), "{space}");
        }
        assert_eq!(members(&here, &self.own()), members(&old, &self.own()));
        assert!(has_blob(&here, &self.did, &self.own(), PICTURE));
        assert!(has_blob(&here, &self.did, &self.far(), OTHER_PICTURE));
    }
}

/// Whether a space's blob is in a store, with the bytes it is to have.
fn has_blob(store: &Store, did: &str, uri: &str, picture: &[u8]) -> bool {
    let who = store.account(did).unwrap().unwrap();
    let head = store.space_head(&who, space(uri)).unwrap().unwrap();
    let blob = store.space_blob(&head, &Cid::of_raw(picture)).unwrap();
    blob.is_some_and(|blob| std::fs::read(blob.path).unwrap() == picture)
}

/// The spaces of which a store owes word to a host elsewhere, or to itself.
fn owed(store: &Store) -> Vec<String> {
    let owed = store.space_owed(1000).unwrap();
    owed.into_iter()
        .map(|owed| match owed {
            Owed::Repo { space, .. } => format!("elsewhere {space}"),
            Owed::Judge { space, .. } => format!("here {space}"),
            other => format!("{other:?}"),
        })
        .collect()
}

fn page(spaces: &[Json], cursor: Option<&str>) -> Reply {
    let mut page = json!({"spaces": spaces});
    if let Some(cursor) = cursor {
        page["cursor"] = json!(cursor);
    }
    Reply::json(&page)
}

const LIST: &str = "com.atproto.space.listSpaces";

// ── What comes along ──

#[test]
fn an_account_brings_its_spaces_along() {
    let scene = Scene::furnished("along");
    let said = scene.copy().done();
    says(
        &said,
        &format!("has 2 spaces at {}, and 2 of them are here", scene.old.url),
    );
    says(&said, "2 blobs copied this time");
    scene.all_here();
    scene.no_code_yet_moved();
    // Nobody is told yet of a repo whose writer's identity names another
    // server, which would take it for a stranger's.
    assert_eq!(owed(&scene.here()), Vec::<String>::new());

    let key = scene
        .here()
        .kem_key(&scene.here().account(&scene.did).unwrap().unwrap())
        .unwrap();
    let was = scene.directory.key(&scene.did, "atproto_kem").unwrap();
    let said = scene.finish().done();
    scene.moved();
    scene.all_here();
    assert!(!said.contains("spaces on"), "{said}");
    // The key that others' credentials are sealed to is this store's own now.
    let here = scene.here();
    let who = here.account(&scene.did).unwrap().unwrap();
    let kept = here.kem_key(&who).unwrap().unwrap();
    assert!(key.is_none() || key == Some(kept));
    let public = SigningKey::from_bytes(Curve::P256, &kept).unwrap().public();
    let named = scene.directory.key(&scene.did, "atproto_kem").unwrap();
    assert_eq!(named, public.to_did_key());
    assert_ne!(named, was);
    // And from now on the host elsewhere is owed word of the repo there, from
    // the server that the writer's identity names.
    let owed = owed(&here);
    assert!(
        owed.contains(&format!("elsewhere {}", scene.far())),
        "{owed:?}"
    );
}

impl Scene {
    /// A code was asked for once, and nothing else has happened.
    fn no_code_yet_moved(&self) {
        let nsid = "com.atproto.identity.requestPlcOperationSignature";
        assert_eq!(self.old.asked(nsid), 1);
        self.not_moved();
    }
}

#[test]
fn a_space_with_no_repo_of_its_authority_comes_too() {
    let scene = Scene::new("no-repo");
    found(&scene.old.store(), &scene.did, &scene.own(), &[FAR], false);
    scene.copy().done();
    scene.finish().done();
    scene.moved();
    let mut both = [FAR.to_owned(), scene.did.clone()];
    both.sort();
    let here = members(&scene.here(), &scene.own()).unwrap();
    assert_eq!(
        Some(here.clone()),
        members(&scene.old.store(), &scene.own())
    );
}

#[test]
fn more_spaces_than_a_page_holds_all_come() {
    let scene = Scene::new("pages");
    let store = scene.old.store();
    for i in 0..230 {
        let space = room(FAR, &format!("room-{i:03}"));
        write(&store, &scene.did, &space, "one", &format!("in {i}"), &[]);
    }
    let said = scene.copy().done();
    says(&said, "has 230 spaces at");
    let here = scene.here();
    for i in [0, 99, 100, 101, 199, 200, 229] {
        let space = room(FAR, &format!("room-{i:03}"));
        assert_eq!(notes(&here, &scene.did, &space), ["one"], "{space}");
    }
    scene.finish().done();
    scene.moved();
}

#[test]
fn the_space_comes_before_its_authoritys_repo_in_it() {
    let scene = Scene::furnished("meta-first");
    let order = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = order.clone();
    let own = scene.own();
    scene.old.twist(move |req| {
        if req.asked("space") == own {
            seen.lock().unwrap().push(req.nsid.clone());
        }
        None
    });
    scene.copy().done();
    let order = order.lock().unwrap().clone();
    let at = |nsid: &str| {
        order
            .iter()
            .position(|asked| asked.ends_with(nsid))
            .unwrap()
    };
    assert!(at("exportSpaceMeta") < at("getRepo"), "{order:?}");
}

#[test]
fn without_spaces_leaves_them_and_says_so() {
    let scene = Scene::furnished("without");
    let left = "is left at";
    let said = scene.run(&["--without-spaces"]).done();
    says(&said, left);
    says(&said, "nobody can read it there");
    // The command it says to finish with leaves them too.
    says(&said, "--token '<code>' --without-spaces");
    let said = scene.run(&["--token", "x", "--without-spaces"]).done();
    says(&said, left);
    scene.moved();
    for nsid in [
        "listSpaces",
        "getRepo",
        "exportSpaceMeta",
        "getLatestCommit",
    ] {
        assert_eq!(scene.old.asked(&format!("com.atproto.space.{nsid}")), 0);
    }
    let here = scene.here();
    assert_eq!(records(&here, &scene.did, &scene.own()), None);
    assert_eq!(members(&here, &scene.own()), None);
}

// ── Servers from before spaces, and servers that are ill ──

#[test]
fn a_server_from_before_spaces_has_none() {
    let unknown = "Method Not Implemented";
    let answers = [
        Reply::error(501, "MethodNotImplemented", unknown),
        Reply::error(404, "MethodNotImplemented", unknown),
        Reply::error(404, "NotFound", "Not Found"),
        Reply::of(404, "text/html", b"<h1>nothing here</h1>".to_vec()),
        Reply::error(400, "MethodNotImplemented", unknown),
        Reply::error(
            400,
            "InvalidRequest",
            "No service configured for com.atproto.space.listSpaces",
        ),
    ];
    for (i, answer) in answers.iter().enumerate() {
        let scene = Scene::new(&format!("before-{i}"));
        scene.old.before_spaces(answer);
        let said = scene.copy().done();
        says(&said, "is from before spaces, and has none");
        scene.finish().done();
        scene.moved();
        // The key for spaces is there all the same, for those to come.
        assert!(scene.directory.key(&scene.did, "atproto_kem").is_some());
    }
}

#[test]
fn a_password_that_may_not_ask_for_spaces_is_told_from_a_server_without_any() {
    let answers = [
        Reply::error(400, "InvalidToken", "Bad token scope"),
        Reply::error(403, "Forbidden", "This session is for moving the account"),
    ];
    for (i, answer) in answers.iter().enumerate() {
        let scene = Scene::furnished(&format!("may-not-{i}"));
        scene.old.before_spaces(answer);
        let said = scene.copy().stopped(&["main password alone"]);
        says(&said, "`solarpds move-out`, run at that machine");
        says(&said, "--without-spaces leaves it there");
        scene.run(&["--without-spaces"]).done();
    }
}

#[test]
fn a_server_that_fails_is_not_one_without_spaces() {
    let answers = [
        Reply::error(500, "InternalServerError", "Internal Server Error"),
        Reply::error(502, "UpstreamFailure", "Upstream Failure"),
        Reply::error(503, "NotEnoughResources", "Busy"),
        Reply::error(429, "RateLimitExceeded", "Rate Limit Exceeded"),
        Reply::error(401, "AuthMissing", "Authentication Required"),
        Reply::error(400, "InvalidRequest", "Something else"),
        Reply::error(404, "AccountNotFound", "No such account"),
        // Answers that are no list.
        Reply::json(&json!({})),
        Reply::json(&json!({"spaces": {}})),
        Reply::json(&json!([])),
        Reply::of(200, "application/json", b"{\"spaces\": [".to_vec()),
        Reply::nothing(),
        // And one that never comes whole.
        Reply::json(&json!({"spaces": []})).cut(5),
    ];
    let scene = Scene::furnished("ill");
    for answer in answers {
        let what = format!(
            "{} {:?}",
            answer.status,
            String::from_utf8_lossy(&answer.body)
        );
        scene.old.before_spaces(&answer);
        let ran = scene.copy();
        assert!(
            !ran.ok,
            "{what} was taken for a server without spaces: {}",
            ran.said
        );
        assert!(!ran.said.contains("before spaces"), "{what}: {}", ran.said);
        scene.no_code();
    }
    // Once it is well, the same command goes on.
    scene.old.straight();
    scene.copy().done();
    scene.all_here();
    // Ill again at the second run: nothing is signed.
    let ill = Reply::error(500, "InternalServerError", "Internal Server Error");
    scene.old.before_spaces(&ill);
    scene.finish().stopped(&["500"]);
    scene.not_moved();
}

#[test]
fn a_server_that_forgets_that_it_has_spaces_is_not_believed() {
    let scene = Scene::furnished("forgets");
    scene.copy().done();
    let unknown = Reply::error(501, "MethodNotImplemented", "Method Not Implemented");
    scene.old.before_spaces(&unknown);
    scene
        .finish()
        .stopped(&["says that it has no spaces", "was copied from there"]);
    scene.not_moved();
}

// ── What happens between the two runs ──

#[test]
fn what_an_app_writes_in_between_is_noticed() {
    let scene = Scene::furnished("between");
    scene.copy().done();
    let far = scene.far();
    write(
        &scene.old.store(),
        &scene.did,
        &far,
        "late",
        "just now",
        &[],
    );
    let again = "run move-in again without --token";
    scene
        .finish()
        .stopped(&["has been written to in", &far, again]);
    scene.not_moved();
    // As it says.
    let said = scene.copy().done();
    says(&said, &format!("in {far}"));
    scene.finish().done();
    scene.moved();
    assert_eq!(notes(&scene.here(), &scene.did, &far), ["late", "two"]);
    scene.all_here();
}

#[test]
fn what_the_authority_writes_in_its_own_space_in_between_is_noticed() {
    let scene = Scene::furnished("between-own");
    scene.copy().done();
    let own = scene.own();
    write(
        &scene.old.store(),
        &scene.did,
        &own,
        "late",
        "just now",
        &[],
    );
    scene.finish().stopped(&["has been written to in", &own]);
    scene.not_moved();
    scene.copy().done();
    scene.finish().done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["late", "one"]);
}

#[test]
fn a_space_that_is_new_in_between_is_noticed() {
    // One elsewhere, and one of its own that has nothing in it yet.
    for own in [false, true] {
        let scene = Scene::furnished(&format!("new-{own}"));
        scene.copy().done();
        let new = room(if own { &scene.did } else { FAR }, "new");
        if own {
            found(&scene.old.store(), &scene.did, &new, &[], false);
        } else {
            write(&scene.old.store(), &scene.did, &new, "one", "hello", &[]);
        }
        let again = "has not been copied here: run move-in again without --token";
        scene.finish().stopped(&[&new, again]);
        scene.not_moved();
        scene.copy().done();
        scene.finish().done();
        scene.moved();
        if own {
            assert!(members(&scene.here(), &new).is_some());
        } else {
            assert_eq!(notes(&scene.here(), &scene.did, &new), ["one"]);
        }
    }
}

#[test]
fn a_space_deleted_in_between_does_not_come_back() {
    let scene = Scene::furnished("deleted");
    scene.copy().done();
    let old = scene.old.store();
    let hosted = old.hosted_space(space(&scene.own())).unwrap().unwrap();
    old.space_delete(&hosted, now()).unwrap();
    let own = scene.own();
    scene
        .finish()
        .stopped(&[&own, "has been deleted at", "to delete it here too"]);
    scene.not_moved();
    let said = scene.copy().done();
    says(&said, "is deleted here too");
    scene.finish().done();
    scene.moved();
    assert_eq!(members(&scene.here(), &own), None);
    assert_eq!(notes(&scene.here(), &scene.did, &own), Vec::<String>::new());
}

#[test]
fn who_joins_a_space_in_between_is_in_it_afterwards() {
    let scene = Scene::furnished("joins");
    scene.copy().done();
    let old = scene.old.store();
    let late = "did:plc:latelatelatelatelatelate";
    // The published list of members is a write of the authority's, so this one
    // has to be copied again; an unpublished list comes with the second run.
    let quiet = room(&scene.did, "quiet");
    found(&old, &scene.did, &quiet, &[FAR], false);
    scene.copy().done();
    enrol(&old, &quiet, &[late]);
    scene.finish().done();
    scene.moved();
    let members = members(&scene.here(), &quiet).unwrap();
    assert!(members.contains(&late.to_owned()), "{members:?}");
}

#[test]
fn a_copy_that_is_there_is_not_made_again() {
    let scene = Scene::furnished("again");
    scene.copy().done();
    assert_eq!(scene.old.asked("com.atproto.space.getRepo"), 2);
    assert_eq!(scene.old.asked("com.atproto.space.getBlob"), 2);
    let said = scene.copy().done();
    assert_eq!(scene.old.asked("com.atproto.space.getRepo"), 0, "{said}");
    assert_eq!(scene.old.asked("com.atproto.space.getBlob"), 0, "{said}");
    scene.finish().done();
    assert_eq!(scene.old.asked("com.atproto.space.getRepo"), 0);
    scene.all_here();
}

// ── What fails ──

#[test]
fn a_repo_that_fails_names_itself_and_stops_the_move() {
    let scene = Scene::furnished("one-fails");
    let own = scene.own();
    let failing = own.clone();
    scene.old.twist(move |req| {
        let it = req.nsid == "com.atproto.space.getRepo" && req.asked("space") == failing;
        it.then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    let said = scene.copy().stopped(&[
        &format!("{own} was not copied"),
        &format!("1 of {}'s spaces could not be copied: {own}", scene.did),
        "No code has been asked for",
        "--without-spaces",
    ]);
    // The other one is here all the same.
    says(
        &said,
        &format!("copied what {} has in {}", scene.did, scene.far()),
    );
    assert_eq!(notes(&scene.here(), &scene.did, &scene.far()), ["two"]);
    scene.no_code();
    // The second run does not go on without it either.
    scene.finish().stopped(&[&own, "has not been copied here"]);
    scene.not_moved();
    // But does if it is told to.
    scene.run(&["--without-spaces"]).done();
    scene.run(&["--without-spaces", "--token", "x"]).done();
    scene.moved();
}

#[test]
fn what_a_lying_server_sends_for_a_repo_is_not_taken() {
    let scene = Scene::furnished("lies");
    let far = scene.far();
    let old = scene.old.store();
    let who = old.account(&scene.did).unwrap().unwrap();
    let whole = |uri: &str| {
        let mut star = Vec::new();
        old.space_export_repo(&who, space(uri), &mut star)
            .unwrap()
            .unwrap();
        Reply::of(200, "application/vnd.dasl.star", star)
    };
    let mut bent = whole(&far);
    let middle = bent.body.len() - 20;
    bent.body[middle] ^= 1;
    let answers = [
        ("another space's", whole(&scene.own())),
        ("one byte changed", bent),
        (
            "no archive",
            Reply::of(200, "text/html", b"<html>".to_vec()),
        ),
        (
            "an empty one",
            Reply::of(200, "application/vnd.dasl.star", Vec::new()),
        ),
        ("cut short", whole(&far).cut(60)),
        ("cut short and closed", {
            let mut short = whole(&far);
            short.body.truncate(80);
            short
        }),
    ];
    for (what, answer) in answers {
        let (target, answer) = (far.clone(), answer);
        scene.old.twist(move |req| {
            let it = req.nsid == "com.atproto.space.getRepo" && req.asked("space") == target;
            it.then(|| answer.clone())
        });
        let ran = scene.copy();
        assert!(!ran.ok, "{what} was taken: {}", ran.said);
        says(&ran.said, &format!("{far} was not copied"));
        assert_eq!(records(&scene.here(), &scene.did, &far), None, "{what}");
        scene.no_code();
    }
    scene.old.straight();
    scene.copy().done();
    scene.all_here();
}

#[test]
fn what_a_lying_server_sends_for_a_policy_is_not_taken() {
    let scene = Scene::furnished("lies-meta");
    let own = scene.own();
    let endless = vec![0xA2; 6 << 20];
    let other = {
        let old = scene.old.store();
        let quiet = room(&scene.did, "quiet");
        found(&old, &scene.did, &quiet, &[], false);
        let hosted = old.hosted_space(space(&quiet)).unwrap().unwrap();
        let mut star = Vec::new();
        old.space_meta_export(&hosted, &mut star).unwrap();
        star
    };
    let star = "application/vnd.dasl.star";
    let answers = [
        ("too much", Reply::of(200, star, endless), "more than 4 MiB"),
        (
            "another space's",
            Reply::of(200, star, other.clone()),
            "was not copied",
        ),
        ("none", Reply::of(200, star, Vec::new()), "was not copied"),
        (
            "half",
            Reply::of(200, star, other).cut(40),
            "did not come whole",
        ),
        (
            "a refusal",
            Reply::error(403, "InsufficientScope", "Not from this session"),
            "was not copied",
        ),
    ];
    for (what, answer, why) in answers {
        let target = own.clone();
        scene.old.twist(move |req| {
            let it =
                req.nsid == "com.atproto.space.exportSpaceMeta" && req.asked("space") == target;
            it.then(|| answer.clone())
        });
        let said = scene.copy().stopped(&[&own, why]);
        assert_eq!(members(&scene.here(), &own), None, "{what}: {said}");
        // Its authority's repo is not asked for without it.
        assert_eq!(records(&scene.here(), &scene.did, &own), None, "{what}");
        scene.no_code();
    }
}

#[test]
fn a_list_that_is_wrong_or_never_ends_is_refused() {
    let scene = Scene::furnished("lists");
    let far = scene.far();
    let named = move |i: usize| json!({"space": room(FAR, &format!("endless-{i}"))});
    type Lister = Box<dyn FnMut(usize) -> Reply + Send>;
    let lists: Vec<(&str, Lister)> = vec![
        (
            "is not the name of a space",
            Box::new(|_| page(&[json!({"space": "../../etc"})], None)),
        ),
        (
            "is not the name of a space",
            Box::new(|_| page(&[json!(7)], None)),
        ),
        (
            "without naming another",
            Box::new(|i| page(&[], Some(&format!("{i}")))),
        ),
        (
            "without naming another",
            Box::new(move |_| page(&[json!({"space": far})], Some("same"))),
        ),
        (
            "cursor longer than",
            Box::new(move |i| page(&[named(i)], Some(&"c".repeat(2000)))),
        ),
    ];
    for (why, mut list) in lists {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        scene.old.twist(move |req| {
            (req.nsid == LIST).then(|| list(count.fetch_add(1, Ordering::SeqCst)))
        });
        scene.copy().stopped(&[why]);
        let asked = asked.load(Ordering::SeqCst);
        assert!(asked < 30, "{asked} pages were asked for: {why}");
        scene.no_code();
    }
}

#[test]
fn a_list_that_says_nothing_of_the_repo_is_asked_about_it() {
    // Neither field has to be there. What is not said is asked for, and an
    // answer that cannot be read is not that there is no repo.
    let scene = Scene::furnished("silent");
    let (own, far) = (scene.own(), scene.far());
    let bare = page(&[json!({"space": own}), json!({"space": far})], None);
    scene
        .old
        .twist(move |req| (req.nsid == LIST).then(|| bare.clone()));
    scene.copy().done();
    scene.all_here();
    assert_eq!(scene.old.asked("com.atproto.space.getLatestCommit"), 2);

    let (own, far) = (scene.own(), scene.far());
    let bare = page(&[json!({"space": own}), json!({"space": far})], None);
    scene.old.twist(move |req| {
        if req.nsid == LIST {
            return Some(bare.clone());
        }
        (req.nsid == "com.atproto.space.getLatestCommit").then(|| Reply::json(&json!({})))
    });
    scene.finish().stopped(&["does not say where"]);
    scene.not_moved();
}

#[test]
fn a_digest_that_is_not_the_copys_is_noticed_though_the_revision_is() {
    let scene = Scene::furnished("digest");
    scene.copy().done();
    let far = scene.far();
    let head = {
        let old = scene.old.store();
        let who = old.account(&scene.did).unwrap().unwrap();
        old.space_head(&who, space(&far)).unwrap().unwrap().rev
    };
    let (own, named) = (scene.own(), far.clone());
    scene.old.twist(move |req| {
        (req.nsid == LIST).then(|| {
            let other = json!({"space": named, "repoRev": head.to_string(),
                "data": {"$bytes": "A".repeat(43)}});
            page(&[json!({"space": own}), other], None)
        })
    });
    scene.finish().stopped(&["has been written to in", &far]);
    scene.not_moved();
}

#[test]
fn blobs_that_are_nowhere_have_to_be_left_by_name() {
    let scene = Scene::furnished("blobs");
    let wanted = Cid::of_raw(PICTURE).to_string();
    let lost = wanted.clone();
    scene.old.twist(move |req| {
        let it = req.nsid == "com.atproto.space.getBlob" && req.asked("cid") == lost;
        it.then(|| Reply::error(400, "BlobNotFound", "Blob not found"))
    });
    let said = scene.copy().done();
    says(&said, "1 the records in them refer to not here");
    scene.finish().stopped(&[
        &wanted,
        "in spaces refer to are not here",
        "--leave-missing-blobs",
    ]);
    scene.not_moved();
    // Back at the old server, it is tried for again.
    scene.old.straight();
    scene.copy().done();
    scene.all_here();
    scene.finish().done();
}

#[test]
fn a_blob_that_is_not_what_it_is_said_to_be_is_not_kept() {
    let scene = Scene::furnished("wrong-blob");
    let wanted = Cid::of_raw(PICTURE).to_string();
    scene.old.twist(move |req| {
        let it = req.nsid == "com.atproto.space.getBlob" && req.asked("cid") == wanted;
        it.then(|| Reply::of(200, "image/png", b"something else".to_vec()))
    });
    scene.copy();
    assert!(!has_blob(&scene.here(), &scene.did, &scene.own(), PICTURE));
    scene.finish().stopped(&["refer to are not here"]);
    scene.not_moved();
}

#[test]
fn a_missing_blob_can_be_left() {
    let scene = Scene::furnished("leave-blob");
    scene.old.twist(|req| {
        (req.nsid == "com.atproto.space.getBlob")
            .then(|| Reply::error(400, "BlobNotFound", "Blob not found"))
    });
    scene.copy().done();
    scene.run(&["--token", "x", "--leave-missing-blobs"]).done();
    scene.moved();
}

// ── Cut off, and run again ──

/// Waits until something is so, for as long as it can take on a machine that is
/// busy with others.
fn wait_until(what: &str, mut so: impl FnMut() -> bool) {
    let since = Instant::now();
    while !so() {
        assert!(
            since.elapsed() < Duration::from_secs(60),
            "{what} did not come"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// An archive with the same records, but for what each has in it.
fn with_records_of(archive: &[u8], value: &[u8]) -> Vec<u8> {
    let mut reader = star::Reader::new(star::LIMITS);
    reader.feed(archive);
    let mut out = Vec::new();
    loop {
        match reader.next().unwrap().unwrap() {
            star::Item::Meta(meta) => star::head(meta, &mut out),
            star::Item::Pair { key, .. } => star::pair(key, value, &mut out),
            star::Item::End => break,
        }
    }
    star::end(&mut out);
    out
}

#[test]
fn a_record_nested_too_deeply_does_not_keep_the_other_spaces_there() {
    // The reference takes one 40 deep, so that it can be in a good repo.
    let scene = Scene::furnished("deep");
    let far = scene.far();
    let nested = [b"\xa1\x64text", &[0x81; 40][..], b"\x80"].concat();
    let (old, target) = (scene.old.clone(), far.clone());
    scene.old.twist(move |req| {
        let it = req.nsid == "com.atproto.space.getRepo" && req.asked("space") == target;
        it.then(|| {
            let mut whole = old.answer(req);
            whole.body = with_records_of(&whole.body, &nested);
            whole
        })
    });
    let leave = format!("--leave-space {far}");
    scene.copy().stopped(&[
        &format!("The archive's record {NOTE}/two is nested more than 32 deep"),
        &format!("Take that record out at {}, or give {leave}", scene.old.url),
    ]);
    scene.no_code();
    scene.run(&["--leave-space", &far]).done();
    scene
        .run(&["--leave-space", &far, "--token", "12345-ABCDE"])
        .done();
    scene.moved();
    assert_eq!(notes(&scene.here(), &scene.did, &scene.own()), ["one"]);
    assert_eq!(records(&scene.here(), &scene.did, &far), None);
}

#[test]
fn a_run_killed_anywhere_can_be_run_again() {
    let stops = [
        (LIST, 0),
        ("com.atproto.space.exportSpaceMeta", 0),
        ("com.atproto.space.exportSpaceMeta", 40),
        ("com.atproto.space.getRepo", 0),
        ("com.atproto.space.getRepo", 200),
        ("com.atproto.space.getBlob", 10),
        ("com.atproto.identity.requestPlcOperationSignature", 0),
    ];
    let scene = Scene::furnished("killed");
    for (nsid, after) in stops {
        let reached = Arc::new(AtomicBool::new(false));
        let (flag, old) = (reached.clone(), scene.old.clone());
        scene.old.twist(move |req| {
            (req.nsid == nsid).then(|| {
                flag.store(true, Ordering::SeqCst);
                old.answer(req).hanging(after)
            })
        });
        let mut child = scene
            .command(&[])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // A step that was done before the last kill is not come to again.
        wait_until(nsid, || {
            reached.load(Ordering::SeqCst) || child.try_wait().unwrap().is_some()
        });
        std::thread::sleep(Duration::from_millis(100));
        let _ = child.kill();
        child.wait().unwrap();
        // It was not finished, and says so if somebody tries.
        if nsid != "com.atproto.identity.requestPlcOperationSignature" {
            scene.old.straight();
            let ran = scene.finish();
            assert!(
                !ran.ok,
                "a copy cut off at {nsid} was finished: {}",
                ran.said
            );
        }
        scene.not_moved();
    }
    scene.old.straight();
    scene.copy().done();
    scene.all_here();
    scene.finish().done();
    scene.moved();
}

#[test]
fn an_answer_the_directory_lost_is_made_up_for() {
    // It took the operation and its answer did not come. The key that the
    // operation names is this store's, so running again finds it so.
    let scene = Scene::furnished("lost");
    scene.copy().done();
    let taken = scene.directory.clone();
    let did = scene.did.clone();
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            taken.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
        }
        // From then on it does not answer at all, until somebody sees to it.
        (taken.log(&did).len() > 1)
            .then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    let ran = scene.finish();
    assert!(!ran.ok, "{}", ran.said);
    says(&ran.said, "run this same command again");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    scene.directory.straight();
    let named = scene.directory.key(&scene.did, "atproto_kem");
    // What was written at the old server meanwhile is still to be had.
    let far = scene.far();
    write(
        &scene.old.store(),
        &scene.did,
        &far,
        "late",
        "just now",
        &[],
    );
    let said = scene.finish().done();
    says(&said, "already: finishing the move");
    assert!(!said.contains("spaces on"), "{said}");
    scene.moved();
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
    assert_eq!(scene.directory.key(&scene.did, "atproto_kem"), named);
    assert_eq!(notes(&scene.here(), &scene.did, &far), ["late", "two"]);
}

#[test]
fn a_move_that_cannot_look_back_is_finished_all_the_same() {
    let scene = Scene::furnished("blind");
    scene.copy().done();
    scene.directory.twist({
        let (taken, did) = (scene.directory.clone(), scene.did.clone());
        move |req| {
            if req.method == "POST" {
                taken.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
            }
            (taken.log(&did).len() > 1).then(|| Reply::error(500, "Error", "ill"))
        }
    });
    assert!(!scene.finish().ok);
    scene.directory.straight();
    let ill = Reply::error(500, "InternalServerError", "Internal Server Error");
    scene.old.before_spaces(&ill);
    let said = scene.finish().done();
    says(&said, "may not all be here");
    scene.moved();
    scene.all_here();
}

// ── Moves made by the program of before ──

/// The operation that the program made before there were spaces: this store's
/// keys, and the old server's own for spaces where there was one.
fn earlier_operation(scene: &Scene) {
    let here = scene.here();
    let who = here.account(&scene.did).unwrap().unwrap();
    let mut state = scene.directory.state(&scene.did);
    state.rotation_keys = vec![here.plc_rotation_key().unwrap().public().to_did_key()];
    state.services[0].1.endpoint = "https://pds.solar.test".into();
    let signing = here.signing_key_public(&who).unwrap().unwrap();
    let state = state.with_method("atproto", &signing);
    let log = scene.directory.log(&scene.did);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let old = scene.old.store().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &old).unwrap();
    scene.directory.take(&scene.did, op);
}

#[test]
fn a_move_that_an_earlier_program_sent_is_finished() {
    let scene = Scene::furnished("earlier");
    scene.copy().done();
    let was = scene.directory.key(&scene.did, "atproto_kem");
    earlier_operation(&scene);
    let said = scene.finish().done();
    says(&said, "already: finishing the move");
    says(&said, "from before spaces");
    says(
        &said,
        &format!(
            "`solarpds spaces on here.db {} --plc {}`",
            scene.did, scene.directory.url
        ),
    );
    scene.moved();
    scene.all_here();
    // It is finished, not made a second time.
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
    assert_eq!(scene.directory.key(&scene.did, "atproto_kem"), was);
    assert_eq!(scene.old.asked("com.atproto.identity.signPlcOperation"), 0);
}

#[test]
fn a_document_that_differs_by_more_is_not_taken_for_a_move_that_was_made() {
    // Everything as the earlier program would have it, but another's key.
    let scene = Scene::furnished("not-earlier");
    scene.copy().done();
    earlier_operation(&scene);
    let stranger = SigningKey::from_bytes(Curve::K256, &[0x77; 32]).unwrap();
    let state = scene
        .directory
        .state(&scene.did)
        .with_method("atproto", &stranger.public());
    let log = scene.directory.log(&scene.did);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let ours = scene.here().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    scene.directory.take(&scene.did, op);
    let ran = scene.finish();
    assert!(!ran.said.contains("finishing the move"), "{}", ran.said);
    assert_ne!(active(&scene.here(), &scene.did), Some(true));
}

// ── Coming home ──

#[test]
fn what_was_written_here_before_it_left_is_not_overwritten() {
    // The account was here, wrote, left without its spaces, and comes back from
    // a server that has an older repo in one of them.
    let scene = Scene::new("home");
    let far = scene.far();
    write(&scene.old.store(), &scene.did, &far, "older", "there", &[]);
    scene.copy().done();
    scene.finish().done();
    write(&scene.here(), &scene.did, &far, "newer", "here", &[]);
    // As `move-out --without-spaces` leaves it.
    let (here, old) = (scene.here(), scene.old.store());
    here.deactivate(&scene.did, now()).unwrap();
    active_all_the_same(&old, &scene.did);
    let state = scene.directory.state(&scene.did);
    let mut state = state.with_method(
        "atproto",
        &old.signing_key_public(&old.account(&scene.did).unwrap().unwrap())
            .unwrap()
            .unwrap(),
    );
    state.services[0].1.endpoint = "https://old.test".into();
    state.rotation_keys = vec![old.plc_rotation_key().unwrap().public().to_did_key()];
    let log = scene.directory.log(&scene.did);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(
        &state.operation(Some(&prev)),
        &here.plc_rotation_key().unwrap(),
    )
    .unwrap();
    scene.directory.take(&scene.did, op);

    let said = scene.copy().done();
    says(&said, "is newer here than at");
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(notes(&scene.here(), &scene.did, &far), ["newer", "older"]);
}

#[test]
fn a_server_that_stops_in_the_middle_does_not_hold_the_store() {
    // While the policy or a repo is on its way, and does not come, others of
    // this store are served.
    let scene = Scene::furnished("slow");
    for nsid in [
        "com.atproto.space.exportSpaceMeta",
        "com.atproto.space.getRepo",
    ] {
        let reached = Arc::new(AtomicBool::new(false));
        let (flag, old) = (reached.clone(), scene.old.clone());
        scene.old.twist(move |req| {
            (req.nsid == nsid).then(|| {
                flag.store(true, Ordering::SeqCst);
                old.answer(req).hanging(50)
            })
        });
        let mut child = scene.command(&[]).spawn().unwrap();
        wait_until(nsid, || reached.load(Ordering::SeqCst));
        std::thread::sleep(Duration::from_millis(200));
        let other = format!("did:plc:{}", "b".repeat(24));
        let store = scene.here();
        let key = SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap();
        let since = Instant::now();
        let kem = SigningKey::from_bytes(Curve::P256, &[0x62; 32]).unwrap();
        let state = plc::State::new(vec![], &key.public(), "b.test", "https://pds.solar.test")
            .with_method("atproto_kem", &kem.public());
        let mut doc = Vec::new();
        assert!(plc::document(&other, &state).encode(&mut doc));
        if store.account(&other).unwrap().is_none() {
            store
                .keep_published_account(&other, &key, Some(&[0x62; 32]), None, &doc, now())
                .unwrap();
        }
        write(&store, &other, &scene.far(), "mine", "meanwhile", &[]);
        let took = since.elapsed();
        assert!(
            took < Duration::from_secs(4),
            "{nsid}: a write waited {took:?}"
        );
        let _ = child.kill();
        let mut out = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        child.wait().unwrap();
    }
}
