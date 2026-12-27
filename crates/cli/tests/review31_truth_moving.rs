//! What a move must not delete or leave behind, which no other test holds:
//! each of these passes, and fails if the one line it is about is changed.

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
use solarpds_repo::plc;
use solarpds_store::Store;

/// An account at another server, which is on its way here.
struct Scene {
    /// The folder both servers' stores are in.
    dir: TempDir,
    /// The directory of DIDs.
    directory: Directory,
    /// The other server.
    old: Pds,
    /// The account.
    did: String,
}

impl Scene {
    /// Sets it up, with no spaces.
    fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("truth-in-{name}"));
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

    /// Runs `move-in` with these arguments besides.
    fn run(&self, more: &[&str]) -> Ran {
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
        Ran::of(&solarpds(&self.dir, &args).output().unwrap())
    }

    /// The first run, which copies.
    fn copy(&self) -> Ran {
        self.run(&[])
    }

    /// The second, which moves.
    fn finish(&self) -> Ran {
        self.run(&["--token", "12345-ABCDE"])
    }

    /// The store the account comes to.
    fn here(&self) -> Store {
        Store::open_existing(&self.dir.file("here.db")).unwrap()
    }
}

/// Once the account's identity names this server, the old one no longer says
/// what spaces it has: whatever it has let go of by then, or lists no more, is
/// here and nowhere else.
#[test]
fn a_space_the_old_server_has_let_go_of_is_not_deleted_once_the_account_is_here() {
    let scene = Scene::new("let-go");
    let own = room(&scene.did, "own");
    found(&scene.old.store(), &scene.did, &own, &[FAR], true);
    write(&scene.old.store(), &scene.did, &own, "one", "hello", &[]);
    scene.copy().done();
    let there = members(&scene.here(), &own);
    assert!(there.is_some());
    // The run ends when the directory has taken the move, and says it has not.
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
    let old = scene.old.store();
    let hosted = old.hosted_space(space(&own)).unwrap().unwrap();
    old.space_delete(&hosted, now()).unwrap();
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(members(&scene.here(), &own), there);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
}

/// A space that the account left behind here when it went, and that it has
/// nowhere else, is still here when it comes back.
#[test]
fn a_space_left_here_when_the_account_went_is_not_deleted_when_it_comes_back() {
    let scene = Scene::new("left-here");
    scene.copy().done();
    scene.finish().done();
    let own = room(&scene.did, "own");
    found(&scene.here(), &scene.did, &own, &[FAR], true);
    write(&scene.here(), &scene.did, &own, "one", "hello", &[]);
    let there = members(&scene.here(), &own);
    assert!(there.is_some());
    // As `move-out --without-spaces` leaves it.
    let (here, old) = (scene.here(), scene.old.store());
    here.deactivate(&scene.did, now()).unwrap();
    active_all_the_same(&old, &scene.did);
    let account = old.account(&scene.did).unwrap().unwrap();
    let signing = old.signing_key_public(&account).unwrap().unwrap();
    let state = scene.directory.state(&scene.did);
    let mut state = state.with_method("atproto", &signing);
    state.services[0].1.endpoint = "https://old.test".into();
    state.rotation_keys = vec![old.plc_rotation_key().unwrap().public().to_did_key()];
    let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap()).unwrap();
    let key = here.plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &key).unwrap();
    scene.directory.take(&scene.did, op);

    let said = scene.copy().done();
    says(&said, "it is left as it is");
    assert_eq!(members(&scene.here(), &own), there);
    scene.finish().done();
    assert_eq!(members(&scene.here(), &own), there);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
}

/// What another server gives to go on by is sent back to it as it was,
/// whatever is in it. Sent back as something else it could be refused, or
/// name another place in the list, and what is there would be left behind.
#[test]
fn what_a_list_goes_on_by_is_sent_back_as_it_was() {
    const CURSOR: &str = "a&limit=1#b?c=d+e%20f/g";
    let scene = Scene::new("cursor");
    let far = room(FAR, "far");
    write(&scene.old.store(), &scene.did, &far, "one", "hello", &[]);
    let listed = json!({"space": far});
    scene.old.twist(move |req| {
        (req.nsid == "com.atproto.space.listSpaces").then(|| match req.asked("cursor") {
            "" => Reply::json(&json!({"spaces": [], "cursor": CURSOR})),
            CURSOR if req.asked("limit") == "100" => Reply::json(&json!({"spaces": [listed]})),
            other => Reply::error(400, "InvalidRequest", &format!("not a cursor: {other}")),
        })
    });
    scene.copy().done();
    assert_eq!(notes(&scene.here(), &scene.did, &far), ["one"]);
}

/// A server may say in either of two ways that the account has written nothing
/// in a space it is listed for, and neither keeps it from moving.
#[test]
fn a_space_with_no_repo_in_it_stops_no_move_whatever_its_server_calls_that() {
    let scene = Scene::new("no-repo");
    let own = room(&scene.did, "own");
    found(&scene.old.store(), &scene.did, &own, &[FAR], false);
    let there = members(&scene.old.store(), &own);
    for name in ["RepoNotFound", "SpaceNotFound"] {
        let (listed, not_there) = (json!({"space": own}), Reply::error(400, name, "none"));
        scene.old.twist(move |req| match req.nsid.as_str() {
            "com.atproto.space.listSpaces" => Some(Reply::json(&json!({"spaces": [listed]}))),
            "com.atproto.space.getLatestCommit" => Some(not_there.clone()),
            _ => None,
        });
        scene.copy().done();
        assert_eq!(members(&scene.here(), &own), there);
    }
}

/// An app may write in a space for the first time after `move-out` has seen
/// that the account is in none, and before it is deactivated. That goes along.
#[test]
fn a_first_space_made_just_before_the_account_stops_goes_along() {
    let dir = TempDir::new("truth-out-first");
    let directory = Directory::start();
    let new = Pds::start(&dir, "new", &directory);
    drop(Store::open(&dir.file("here.db")).unwrap());
    let did = make_account(&dir, "here.db", "mover.test", "here.test", &directory);
    let far = room(FAR, "far");
    // The account is deactivated by the time its public repo is sent.
    let (path, who, space) = (dir.file("here.db"), did.clone(), far.clone());
    let mut written = false;
    new.twist(move |req| {
        if !written && req.nsid == "com.atproto.repo.importRepo" {
            written = true;
            let here = Store::open_existing(&path).unwrap();
            while_active(&here, &who, || {
                write(&here, &who, &space, "first", "hello", &[]);
            });
        }
        None
    });
    let args = [
        "move-out",
        "--yes",
        "here.db",
        &did,
        "--to",
        &new.url,
        "--password",
        "the-password",
        "--plc",
        &directory.url,
    ];
    Ran::of(&solarpds(&dir, &args).output().unwrap()).done();
    assert_eq!(active(&new.store(), &did), Some(true));
    assert_eq!(notes(&new.store(), &did, &far), ["first"]);
}
