//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back. She came here twice: at first from one server, long ago, and then
//! home from the one that she had gone to. `docs/power.md` sends her to the first run of
//! the `move-in` that she came by, and she takes the older one of the two. That server has
//! her account as she left it, with the password that she always has, and lets her in.
//!
//! What is printed is run. What she wrote in her space while she was away is at the other
//! one, which the PLC directory's log names as the last before this.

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
use review32_leave::{directory_does, pasted, printed, straight, whereabouts};
use solarpds_store::Store;
use solarpds_syntax::Did;

/// Somebody who was at `earlier`, came here, went to the other server and came home.
struct Twice {
    scene: Scene,
    earlier: Pds,
}

impl Twice {
    /// She is on the way home: what she wrote at the other server is not here yet.
    fn away(name: &str) -> Twice {
        let dir = TempDir::new(&format!("r38-{name}"));
        let directory = Directory::start();
        let other = Pds::start(&dir, "other", &directory);
        let earlier = Pds::start(&dir, "earlier", &directory);
        drop(Store::open(&dir.file("here.db")).unwrap());
        let did = make_account(&dir, "earlier.db", "mover.test", "earlier.test", &directory);
        let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
        let scene = Scene {
            dir,
            directory,
            other,
            did,
            stays,
        };
        let twice = Twice { scene, earlier };
        let scene = &twice.scene;
        let own = scene.own();
        found(
            &twice.earlier.store(),
            &scene.did,
            &own,
            &[&scene.stays, FAR],
            false,
        );
        write(
            &twice.earlier.store(),
            &scene.did,
            &own,
            "one",
            "at first",
            &[],
        );
        twice.at_earlier(&[]).done();
        twice.at_earlier(&["--token", "12345-ABCDE"]).done();
        // Somebody whom she takes out of her space once she is here.
        let here = scene.here();
        let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
        let far = Did::new(FAR).unwrap();
        here.space_members_remove(&hosted, &[far], now()).unwrap();
        drop(here);
        scene.leave(&[]).done();
        twice
    }

    /// The `move-in` that she came by at first.
    fn at_earlier(&self, more: &[&str]) -> Ran {
        let mut args = self.scene.in_args();
        args[3] = &self.earlier.url;
        self.scene.run(args, more)
    }

    /// What is printed is run, and what that prints, if nothing in it says that the address
    /// may be wrong.
    fn does_as_printed(&self) -> String {
        let mut all = self.at_earlier(&[]).said;
        says(&all, &self.scene.did);
        let mut last = all.clone();
        for _ in 0..3 {
            if all.contains("the address") || !last.contains("solarpds move-in") {
                break;
            }
            let line = printed(&last, "solarpds move-in");
            last = pasted(&self.scene.dir, &line).said;
            all.push_str(&last);
        }
        all
    }
}

/// She is home, has written something while she was away, and the copy is put back.
fn put_back(name: &str) -> Twice {
    let twice = Twice::away(name);
    let scene = &twice.scene;
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    write(&there, &scene.did, &scene.own(), "two", "while away", &[]);
    scene.copy().done();
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    twice
}

#[test]
fn whoever_gives_the_server_that_she_came_from_at_first_hears_of_the_last_one() {
    let twice = put_back("first-server");
    let scene = &twice.scene;
    let said = twice.does_as_printed();
    // And then with the right one.
    let mut then = scene.copy().said;
    if then.contains("solarpds move-in") {
        then += &pasted(&scene.dir, &printed(&then, "solarpds move-in")).said;
    }
    assert_eq!(
        notes(&scene.here(), &scene.did, &scene.own()),
        ["one", "two"],
        "with {} for the address of the server, she was told this:\n{said}\nand with {}, which the \
         directory's log names as the last, this:\n{then}",
        twice.earlier.url,
        scene.other.url,
    );
}

/// What that first server has of the space is from before she took somebody out of it.
#[test]
fn nobody_whom_she_took_out_since_is_let_in_again() {
    let twice = put_back("first-server-members");
    let scene = &twice.scene;
    let said = twice.does_as_printed();
    let members = members(&scene.here(), &scene.own()).unwrap_or_default();
    assert!(
        !members.iter().any(|member| member == FAR),
        "{FAR}, whom she had taken out of {}, is a member again: {members:?}\nShe was told this:\n\
         {said}",
        scene.own()
    );
}

/// The same after an answer of the directory that did not come: she is active at the last
/// one still.
#[test]
fn nor_is_she_left_active_at_the_last_one_without_a_word() {
    let twice = Twice::away("first-server-lost");
    let scene = &twice.scene;
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let before = directory.log(&did).len();
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(if directory.log(&did).len() == before {
            reply
        } else {
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        })
    });
    scene.finish().stopped(&["may have taken"]);
    straight(scene);
    let said = twice.does_as_printed();
    let so = whereabouts(scene);
    assert!(
        !(so.here && so.there) || said.contains(&scene.other.url),
        "she is active here and at {}, and was told this:\n{said}",
        scene.other.url
    );
}
