//! An account that goes on from one server to a third, or to one whose list of
//! its spaces leaves something out: what is there of a space is asked for by the
//! space's name before anything takes its place, and what is left of one where it
//! has only gone on from is not taken for one that was deleted.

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
use serde_json::{Value as Json, json};
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::{Did, RepoPath};

/// Has the list of a server leave these spaces out.
fn leaves_out(pds: &Pds, out: &[&String]) {
    let (out, at): (Vec<String>, Pds) =
        (out.iter().map(|one| (*one).clone()).collect(), pds.clone());
    pds.twist(move |req| {
        (req.nsid == LIST).then(|| {
            let mut page: Json = serde_json::from_slice(&at.answer(req).body).unwrap();
            if let Some(all) = page["spaces"].as_array_mut() {
                all.retain(|one| !out.iter().any(|out| one["space"] == json!(out)));
            }
            Reply::json(&page)
        })
    });
}

/// Deletes one of someone's records in a space.
fn delete(store: &Store, did: &str, uri: &str, name: &str) {
    let who = store.account(did).unwrap().unwrap();
    let path = format!("{NOTE}/{name}");
    let one = [SpaceWrite::Delete {
        path: RepoPath::new(&path).unwrap(),
        or_nothing: false,
    }];
    let done = store.space_write(&who, space(uri), &one, now());
    done.unwrap().unwrap();
}

/// What a server has of the account's own space, and of what it wrote in it and in
/// somebody else's.
fn has(scene: &Scene, pds: &Pds) -> (Option<Vec<String>>, Vec<String>, Vec<String>) {
    let store = pds.store();
    (
        members(&store, &scene.own()),
        notes(&store, &scene.did, &scene.own()),
        notes(&store, &scene.did, &scene.far()),
    )
}

/// An account that is at the third server, which it was taken to by a tool that
/// knows nothing of spaces, and has something in both spaces at both others.
fn at_the_third(name: &str) -> (Scene, Pds) {
    let scene = Scene::going(name);
    let (own, far) = (scene.own(), scene.far());
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    for uri in [&own, &far] {
        write(&scene.here(), &scene.did, uri, "first", "at the first", &[]);
    }
    scene.leave(&[]).done();
    for uri in [&own, &far] {
        write(
            &scene.other.store(),
            &scene.did,
            uri,
            "second",
            "at the second",
            &[],
        );
    }
    let last = third(&scene, "third");
    moved_by_another_tool(&scene, &scene.other, &last);
    (scene, last)
}

/// Goes from the third server to another, by the program there.
fn goes_to(scene: &Scene, to: &Pds, more: &[&str]) -> Ran {
    let args = scene.out_args().into_iter().map(|word| match word {
        "here.db" => "third.db",
        word if word == scene.other.url => &to.url,
        word => word,
    });
    let args: Vec<&str> = args.chain(more.iter().copied()).collect();
    Ran::of(&solarpds(&scene.dir, &args).output().unwrap())
}

#[test]
fn what_a_list_leaves_out_is_asked_about_before_it_is_replaced() {
    let (scene, last) = at_the_third("left-out");
    let (own, far) = (scene.own(), scene.far());
    found(&last.store(), &scene.did, &own, &[], false);
    for uri in [&own, &far] {
        write(&last.store(), &scene.did, uri, "third", "at the third", &[]);
    }
    let before = has(&scene, &scene.other);
    assert_eq!(before.2, ["first", "second"]);
    for out in [&[&own, &far][..], &[&own], &[&far], &[]] {
        leaves_out(&scene.other, out);
        goes_to(&scene, &scene.other, &[]).stopped(&[
            "2 of ",
            &format!("--replace-space {own} to have "),
            &format!("--replace-space {far} to have "),
            "Nothing was changed at either server",
        ]);
        assert_eq!(has(&scene, &scene.other), before);
    }
    leaves_out(&scene.other, &[&own, &far]);
    let more = ["--replace-space", &own, "--replace-space", &far];
    // It has all of it by then, whatever its list says.
    let said = goes_to(&scene, &scene.other, &more).done();
    assert!(!said.contains("is not let go of"), "{said}");
    let is = (
        Some(vec![]),
        vec!["third".to_owned()],
        vec!["third".to_owned()],
    );
    assert_eq!(has(&scene, &scene.other), is);
    assert_eq!(members(&last.store(), &own), None);
}

#[test]
fn what_is_left_where_a_space_went_on_from_is_not_replaced_unasked() {
    // The first server has let go of the space, with what had been written until
    // then. The account made another of that name since, at the third.
    let (scene, last) = at_the_third("went-on");
    let own = scene.own();
    let here = scene.here();
    assert_eq!(members(&here, &own), None);
    assert_eq!(notes(&here, &scene.did, &own), ["first"]);
    found(&last.store(), &scene.did, &own, &[], false);
    write(
        &last.store(),
        &scene.did,
        &own,
        "third",
        "at the third",
        &[],
    );
    drop(here);
    let first = Pds::start(&scene.dir, "here", &scene.directory);

    goes_to(&scene, &first, &[]).stopped(&[
        "1 of ",
        &format!("{own}: here there are 1 records in it"),
        "has what was written in it before it went on from there, at revision ",
        &format!("--replace-space {own} to have "),
    ]);
    assert_eq!(notes(&first.store(), &scene.did, &own), ["first"]);
    goes_to(&scene, &first, &["--replace-space", &own]).done();
    let there = first.store();
    assert_eq!(notes(&there, &scene.did, &own), ["third"]);
    assert_eq!(members(&there, &own), Some(vec![]));
}

#[test]
fn what_went_on_to_another_server_from_there_is_not_deleted_here() {
    let scene = Scene::going("not-deleted");
    let (own, far) = (scene.own(), scene.far());
    let second = room(&scene.did, "second");
    for uri in [&own, &second] {
        found(&scene.here(), &scene.did, uri, &[FAR], false);
    }
    for uri in [&own, &second, &far] {
        write(&scene.here(), &scene.did, uri, "first", "at the first", &[]);
    }
    scene.leave(&[]).done();
    // From there its own space goes on to the third server, and one of them is
    // deleted before that.
    let store = scene.other.store();
    let hosted = store.hosted_space(space(&second)).unwrap().unwrap();
    store.space_delete(&hosted, now()).unwrap();
    let last = third(&scene, "third");
    moved_by_another_tool(&scene, &scene.other, &last);
    let who = store.account(&scene.did).unwrap().unwrap();
    store
        .spaces_left_but(&who, &std::collections::BTreeSet::new())
        .unwrap();
    // It comes back without it, and home from there.
    moved_by_another_tool(&scene, &last, &scene.other);
    assert_eq!(
        has(&scene, &scene.other),
        (None, vec!["first".into()], vec!["first".into()])
    );

    let went_on = format!(
        "{own} is not at {} any more, and was not deleted there",
        scene.other.url
    );
    for ran in [scene.copy(), scene.finish()] {
        let said = ran.done();
        says(&said, &went_on);
        assert!(!said.contains(&format!("{own}: ")), "{said}");
        assert_eq!(notes(&scene.here(), &scene.did, &own), ["first"]);
        // It let go of all that when the account left, and does not say any more that
        // the other one was deleted.
        says(&said, &format!("{second} is here, and not at "));
        assert_eq!(notes(&scene.here(), &scene.did, &second), ["first"]);
    }
}

/// What a server that was put back to a copy from before a space came there does
/// not have was not deleted there.
#[test]
fn what_a_server_lost_with_its_store_is_not_deleted_here() {
    let scene = Scene::coming("lost");
    let (own, second) = (scene.own(), room(&scene.did, "second"));
    let (there, did) = (scene.other.store(), &scene.did);
    for uri in [&own, &second] {
        found(&there, did, uri, &[FAR], false);
        write(&there, did, uri, "first", "years", &[]);
    }
    scene.copy().done();
    scene.finish().done();
    // By the name that it had before.
    let mut again = scene.other.clone();
    again.url = "https://other.test".into();
    moved_by_another_tool(&scene, &home(&scene), &again);
    let hosted = there.hosted_space(space(&second)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    // All that there was of the one, as in a copy from before it was there.
    let db = rusqlite::Connection::open(&scene.other.db).unwrap();
    db.pragma_update(None, "foreign_keys", false).unwrap();
    for (table, column) in [("space_repo", "space"), ("space", "id")] {
        db.execute(
            &format!("DELETE FROM {table} WHERE {column} = (SELECT id FROM space WHERE uri = ?1)"),
            [&own],
        )
        .unwrap();
    }
    drop((db, there));

    let said = scene.copy().done();
    says(&said, &format!("{own} is here, and not at "));
    says(&said, &format!("{second} has been deleted at "));
    scene.finish().done();
    let here = scene.here();
    assert_eq!(members(&here, &own), Some(vec![FAR.to_owned()]));
    assert_eq!(notes(&here, did, &own), ["first"]);
    assert_eq!(members(&here, &second), None);
    assert_eq!(notes(&here, did, &second), [""; 0]);
}

/// Two servers of one's own, each of which fetches the account with `move-in`: the
/// one that it is fetched from is not told what went along.
#[test]
fn what_was_deleted_at_the_server_that_fetched_it_does_not_come_back() {
    let scene = Scene::coming("fetched");
    let (own, far, did) = (scene.own(), scene.far(), scene.did.as_str());
    let there = scene.other.store();
    found(&there, did, &own, &[FAR], false);
    write(&there, did, &far, "letters", "years", &[]);
    scene.copy().done();
    scene.finish().done();
    write(&scene.here(), did, &far, "secret", "not for long", &[]);
    enrol(&scene.here(), &own, &[&scene.stays]);

    let first = Pds::start(&scene.dir, "here", &scene.directory);
    let args = scene.in_args().into_iter().map(|word| match word {
        "here.db" => "other.db",
        "here.test" => "other.test",
        word if word == scene.other.url => &first.url,
        word => word,
    });
    let args: Vec<&str> = args.collect();
    // That one was never told that both came here from there, and asks.
    let more = ["--replace-space", &own, "--replace-space", &far];
    scene.run(args.clone(), &more).done();
    scene.run(args, &TOKEN).done();
    delete(&there, did, &far, "secret");
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    let put_out = [Did::new(&scene.stays).unwrap()];
    there
        .space_members_remove(&hosted, &put_out, now())
        .unwrap();

    // Both are there as they were when they first came here.
    scene.copy().stopped(&[
        &format!("{own} was not copied: {did} has something in it here"),
        &format!("{far} was not copied: {did} has something in it here"),
    ]);
    scene.run(scene.in_args(), &more).done();
    scene.finish().done();
    assert_eq!(notes(&scene.here(), did, &far), ["letters"]);
    assert_eq!(members(&scene.here(), &own), Some(vec![FAR.to_owned()]));
}

/// A server may say of a repo with nothing in it that there is none.
#[test]
fn a_repo_with_nothing_in_it_goes_to_a_server_that_has_none_then() {
    let scene = Scene::going("hides");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "letters", "years", &[]);
    wipe(&scene.here(), &scene.did, &far);
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.space.getLatestCommit").then(|| {
            assert_eq!(notes(&other.store(), &req.who, req.asked("space")), [""; 0]);
            Reply::error(400, "RepoNotFound", "Could not find repo for space")
        })
    });
    scene.leave(&[]).done();
}

/// What the new server has from before is the account's again once the move is
/// made, whether or not anything of it is here.
#[test]
fn what_only_the_new_server_has_is_named_before_it_is_there_again() {
    let (scene, last) = at_the_third("only-there");
    let (own, far, did) = (scene.own(), scene.far(), &scene.did);
    let before = has(&scene, &scene.other);
    let said = goes_to(&scene, &scene.other, &[]).done();
    let words = format!("{did} has something from before at {} in ", scene.other.url);
    let line = said.lines().find(|line| line.starts_with(&words)).unwrap();
    says(line, "that is not here: it stays there as it is, and is ");
    says(line, &own);
    says(line, &far);
    assert_eq!(has(&scene, &scene.other), before);

    // What went on from there is not, and what is the same at both is not said.
    moved_by_another_tool(&scene, &scene.other, &last);
    let first = Pds::start(&scene.dir, "here", &scene.directory);
    write(&last.store(), did, &far, "third", "at the third", &[]);
    let said = goes_to(&scene, &first, &["--replace-space", &far]).done();
    assert!(!said.contains("from before at"), "{said}");
    assert_eq!(members(&first.store(), &own), None);
    assert_eq!(notes(&first.store(), did, &far), ["third"]);
}

/// Whoever has nothing in spaces is not kept from moving by a server that is ill.
#[test]
fn who_has_no_spaces_moves_to_a_server_that_does_not_say_what_it_has() {
    let scene = Scene::going("no-spaces");
    let other = third(&scene, "third");
    moved_by_another_tool(&scene, &home(&scene), &other);
    let mut back = scene.other.clone();
    back.db = scene.dir.file("third.db");
    moved_by_another_tool(&scene, &back, &home(&scene));
    other.twist(|req| {
        (req.nsid == LIST).then(|| Reply::error(500, "InternalServerError", "Not now"))
    });
    let mut args = scene.out_args();
    args[4] = &other.url;
    scene.run(args, &[]).done();
}

/// This server as another one, for a tool that is not this program.
fn home(scene: &Scene) -> Pds {
    let mut here = scene.other.clone();
    here.url = "https://here.test".into();
    here.db = scene.dir.file("here.db");
    here
}

/// A server that was put back from a copy has what was deleted since, and says so
/// by its revisions also once `spaces renew` was run there.
#[test]
fn what_a_copy_put_back_brought_again_is_not_taken_for_the_newer() {
    let scene = Scene::going("renewed");
    let (far, did) = (scene.far(), &scene.did);
    write(&scene.here(), did, &far, "letters", "years", &[]);
    write(&scene.here(), did, &far, "secret", "not for long", &[]);
    scene.leave(&[]).done();
    let files = |folder: &str| {
        ["other.db", "other.db-wal", "other.db-shm"].map(|name| scene.dir.0.join(folder).join(name))
    };
    std::fs::create_dir(scene.dir.file("copy")).unwrap();
    for (from, to) in files("").iter().zip(files("copy")) {
        _ = std::fs::copy(from, to);
    }

    let there = scene.other.store();
    delete(&there, did, &far, "secret");
    scene.copy().done();
    scene.finish().done();
    drop(there);
    for (from, to) in files("copy").iter().zip(files("")) {
        _ = std::fs::remove_file(&to);
        _ = std::fs::copy(from, to);
    }
    scene.run(vec!["deactivate", "other.db", did], &[]).done();
    let renew = vec!["spaces", "renew", "other.db", "--trust-clock"];
    let said = scene.run(renew, &[]).done();
    says(
        &said,
        "of accounts that are not active here stay at the revision",
    );
    assert_eq!(
        notes(&scene.other.store(), did, &far),
        ["letters", "secret"]
    );

    // The account goes there without them, and is back at what the copy has.
    scene.leave(&["--without-spaces"]).done();
    scene.copy().stopped(&[&format!("{far} was not copied")]);
    assert_eq!(notes(&scene.here(), did, &far), ["letters"]);
}
