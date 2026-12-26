//! What was changed here and then changed back is not what it was when it was last
//! the same elsewhere, though it has the same digest. If the change had got to
//! another server meanwhile, that has it still: what was deleted here is there,
//! and whoever was taken out is in.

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
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::{Did, RepoPath};
use std::path::Path;

/// Who is let in, and taken out again.
const BRIEFLY: &str = "did:plc:brieflybrieflybrieflybri";

/// Deletes one note of the account's.
fn unwrite(store: &Store, did: &str, uri: &str, key: &str) {
    let who = store.account(did).unwrap().unwrap();
    let path = format!("{NOTE}/{key}");
    let delete = SpaceWrite::Delete {
        path: RepoPath::new(&path).unwrap(),
        or_nothing: false,
    };
    store
        .space_write(&who, space(uri), &[delete], now())
        .unwrap()
        .unwrap();
}

/// Somebody who went to the other server with something in a space, and came home.
fn home_again(name: &str, uri: impl Fn(&Scene) -> String) -> (Scene, String) {
    let scene = Scene::going(name);
    let uri = uri(&scene);
    if uri == scene.own() {
        found(&scene.here(), &scene.did, &uri, &[FAR], false);
    }
    write(&scene.here(), &scene.did, &uri, "first", "x", &[]);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    (scene, uri)
}

/// A move that stops once the repo is there, and before a picture is. She deletes
/// what she had written, and moves: it is not to be there again.
#[test]
fn what_was_deleted_after_a_move_that_stopped_does_not_come_back() {
    let (scene, far) = home_again("taken-back-record", Scene::far);
    write(
        &scene.here(),
        &scene.did,
        &far,
        "secret",
        "x",
        &[b"a picture"],
    );
    let mut sent = false;
    scene.other.twist(move |req| {
        sent |= req.nsid == "com.atproto.space.importRepo";
        (sent && req.nsid == "com.atproto.repo.uploadBlob")
            .then(|| Reply::error(503, "NotNow", "not now"))
    });
    let first = scene
        .leave(&[])
        .stopped(&["Run move-out again to try again"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    scene.other.straight();
    unwrite(&scene.here(), &scene.did, &far, "secret");
    assert_eq!(notes(&scene.here(), &scene.did, &far), ["first"]);
    let ran = scene.leave(&[]);
    if !ran.ok {
        // It was asked about, which is right.
        return;
    }
    let there = notes(&scene.other.store(), &scene.did, &far);
    assert!(
        !there.contains(&"secret".to_owned()),
        "she deleted \"secret\" here, and has {there:?} where she is now:\n{first}\n── and \
         then:\n{}",
        ran.said
    );
}

/// The same of who is let in: the policy and the members had gone, and the repo not.
#[test]
fn who_was_taken_out_after_a_move_that_stopped_is_not_in_again() {
    let (scene, own) = home_again("taken-back-member", Scene::own);
    enrol(&scene.here(), &own, &[BRIEFLY]);
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.importRepo").then(|| Reply::error(503, "NotNow", "no"))
    });
    let first = scene
        .leave(&[])
        .stopped(&["Run move-out again to try again"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    scene.other.straight();
    let here = scene.here();
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_members_remove(&hosted, &[Did::new(BRIEFLY).unwrap()], now())
        .unwrap();
    assert_eq!(members(&here, &own), Some(vec![FAR.to_owned()]));
    drop(here);
    let ran = scene.leave(&[]);
    if !ran.ok {
        return;
    }
    let there = members(&scene.other.store(), &own).unwrap();
    assert!(
        !there.contains(&BRIEFLY.to_owned()),
        "she took {BRIEFLY} out here, and where she is now {there:?} are in:\n{first}\n── and \
         then:\n{}",
        ran.said
    );
}

/// Copies a store with its blobs.
fn copy(from: &Path, to: &Path) {
    for end in ["", "-wal", "-shm"] {
        let name = |path: &Path| std::path::PathBuf::from(format!("{}{end}", path.display()));
        _ = std::fs::remove_file(name(to));
        if name(from).exists() {
            std::fs::copy(name(from), name(to)).unwrap();
        }
    }
}

/// This store is put back to a copy from before something was deleted here, and she
/// has gone on to a third server since. When she comes home from there it is not
/// this one that is the newer, and what she deleted is not to be back unsaid.
#[test]
fn what_was_deleted_before_going_to_a_third_server_does_not_come_back() {
    let (scene, far) = home_again("taken-back-third", Scene::far);
    write(&scene.here(), &scene.did, &far, "secret", "x", &[]);
    let (db, kept) = (scene.dir.file("here.db"), scene.dir.file("kept.db"));
    copy(&db, &kept);
    unwrite(&scene.here(), &scene.did, &far, "secret");
    let third = third(&scene, "third");
    let out: Vec<&str> = scene
        .out_args()
        .into_iter()
        .map(|word| {
            if word == scene.other.url {
                third.url.as_str()
            } else {
                word
            }
        })
        .collect();
    scene.run(out, &[]).done();
    assert_eq!(notes(&third.store(), &scene.did, &far), ["first"]);
    // What `docs/spaces.md` says is to be done with a copy that is put back.
    copy(&kept, &db);
    for args in [
        &["deactivate", "here.db", &scene.did][..],
        &["spaces", "renew", "here.db", "--trust-clock"],
    ] {
        Ran::of(&solarpds(&scene.dir, args).output().unwrap()).done();
    }
    assert_eq!(notes(&scene.here(), &scene.did, &far), ["first", "secret"]);
    let ran = scene.run(in_from(&scene, &third), &[]);
    if !ran.ok {
        return;
    }
    let here = notes(&scene.here(), &scene.did, &far);
    assert!(
        !here.contains(&"secret".to_owned()),
        "she deleted \"secret\" before she went to {}, which has it at a later revision without, \
         and here there is {here:?} again:\n{}",
        third.url,
        ran.said
    );
}

/// What a server says of what somebody who comes to it should name in their
/// identity, with the name the server is reached by and not its port here.
fn is_reached_at(pds: &Pds, address: &'static str) {
    let same = pds.clone();
    pds.twist(move |req| {
        (req.nsid == "com.atproto.identity.getRecommendedDidCredentials").then(|| {
            let mut said: serde_json::Value =
                serde_json::from_slice(&same.answer(req).body).unwrap();
            said["services"]["atproto_pds"]["endpoint"] = address.into();
            Reply::json(&said)
        })
    });
}

/// The third server fetches everything from here with this same program. This store
/// is not told, and knows only what was the same at the one before. She deletes
/// something at the third, and comes home.
#[test]
fn what_was_deleted_at_a_third_server_that_fetched_it_does_not_come_back() {
    let (scene, far) = home_again("taken-back-fetched", Scene::far);
    write(&scene.here(), &scene.did, &far, "secret", "x", &[]);
    let from = Pds::start(&scene.dir, "here", &scene.directory);
    is_reached_at(&from, "https://here.test");
    let third = third(&scene, "third");
    let fetch = [
        "move-in",
        "third.db",
        "--from",
        &from.url,
        "--handle",
        "mover.test",
        "--password",
        "the-password",
        "--hostname",
        "third.test",
        "--plc",
        &scene.directory.url,
    ];
    scene.run(fetch.to_vec(), &[]).done();
    scene.run(fetch.to_vec(), &TOKEN).done();
    assert_eq!(notes(&third.store(), &scene.did, &far), ["first", "secret"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    unwrite(&third.store(), &scene.did, &far, "secret");
    assert_eq!(notes(&third.store(), &scene.did, &far), ["first"]);
    let ran = scene.run(in_from(&scene, &third), &[]);
    if !ran.ok {
        // It was asked about, which is right.
        return;
    }
    let here = notes(&scene.here(), &scene.did, &far);
    assert!(
        !here.contains(&"secret".to_owned()),
        "she deleted \"secret\" at {}, and here there is {here:?}:\n{}",
        third.url,
        ran.said
    );
}

/// Deleted here, and made again here with nothing in it. What the other server has
/// is the old one, which went there from here and has not been touched there.
#[test]
fn what_is_there_of_a_space_that_was_made_again_here_is_not_said_to_be_from_elsewhere() {
    let (scene, own) = home_again("made-again-here", Scene::own);
    let here = scene.here();
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "new", "x", &[]);
    drop(here);
    let ran = scene.leave(&[]);
    assert!(
        !ran.said.contains("that did not come from here"),
        "what is there went there from here:\n{}",
        ran.said
    );
}
