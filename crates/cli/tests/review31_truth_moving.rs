//! What `move-in` must not delete, which no other test holds: each of these
//! passes, and fails if the one line it is about is taken out.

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
    old.activate(&scene.did, now()).unwrap();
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
