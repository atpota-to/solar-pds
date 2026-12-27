//! `recover`, against a directory that judges as the reference does: an account whose server
//! has died, and one that somebody else has taken, come here by a key of their owner's.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod machine;

use machine::{Asked, HOUR, How, Scene, did_key, key, says, stolen};
use solarpds_repo::plc::State;
use solarpds_repo::{Commit, SigningKey};
use solarpds_store::Served;
use solarpds_testkit::plc::Answer;

const HOST: &str = "here.test";

/// The command for a DID, with these besides.
fn recover<'a>(did: &'a str, more: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["recover", "here.db", did, "--hostname", HOST];
    args.extend(more);
    args
}

/// Writes a record to an account that is active in a store.
fn write(scene: &Scene, db: &str, did: &str, n: u8) {
    let record = format!("{{\"$type\":\"com.example.note\",\"n\":{n}}}");
    std::fs::write(scene.dir.file("a.json"), record).unwrap();
    let note = ["write", db, did, "create", "com.example.note", "a.json"];
    scene.plain(&note, "").done();
}

/// How many records an account has in a store.
fn records(scene: &Scene, db: &str, did: &str) -> usize {
    let store = scene.store(db);
    let account = store.account(did).unwrap().unwrap();
    let list = store.list_records(&account, "com.example.note", None, false, 100, |_, _, _| {
        true
    });
    list.unwrap()
}

/// Whether the head of an account's repo is signed with the key that its DID names.
fn is_signed_as_named(scene: &Scene, did: &str) -> bool {
    let store = scene.store("here.db");
    let account = store.account(did).unwrap().unwrap();
    let key = store.signing_key_public(&account).unwrap().unwrap();
    let commit = Commit::decode(&store.commit_bytes(&account).unwrap()).unwrap();
    commit.verify(&key).is_ok()
        && scene.directory.state(did).signing_key() == Some(key.to_did_key().as_str())
}

/// An account at a server that has died, with a file of its repo and another with the owner's
/// key.
fn died(name: &str, keys: &[u8]) -> (Scene, String, String) {
    let scene = Scene::new(name);
    let did = scene.account("dead.db", "ann.example.com", "dead.test", keys);
    write(&scene, "dead.db", &did, 1);
    write(&scene, "dead.db", &did, 2);
    scene
        .plain(&["export", "dead.db", &did, "ann.car"], "")
        .done();
    let mine = scene.key_file(1);
    (scene, did, mine)
}

/// An account here, with the owner's key 1 above the server's.
fn here(name: &str) -> (Scene, String, String, SigningKey) {
    let scene = Scene::new(name);
    let did = scene.account("here.db", "ann.example.com", HOST, &[1]);
    write(&scene, "here.db", &did, 1);
    let (mine, ours) = (scene.key_file(1), scene.store_key("here.db"));
    (scene, did, mine, ours)
}

/// Has the directory take what is sent, and say nothing any more from then on.
fn lands_unheard(scene: &Scene) {
    let has_landed = std::sync::atomic::AtomicBool::new(false);
    scene.twist(move |_, asked: &Asked| {
        use std::sync::atomic::Ordering::Relaxed;
        if asked.is_post() {
            has_landed.store(true, Relaxed);
            How::DoesAndSays(Answer::timeout())
        } else if has_landed.load(Relaxed) {
            How::HangsUp
        } else {
            How::Usual
        }
    });
}

#[test]
fn an_account_whose_server_has_died_comes_here_with_its_repo() {
    let (scene, did, mine) = died("died", &[1]);
    // First without what it takes: it says what that is, and nothing is done.
    let said = scene.run(&recover(&did, &["--key", &mine])).stopped(&[
        "there is no repo",
        "--repo",
        "--empty-repo",
        "com.atproto.sync.getRepo",
    ]);
    assert!(!said.contains("https://dead.test/xrpc"), "{said}");
    scene.run(&recover(&did, &["--repo", "ann.car"])).stopped(&[
        "none of this store's keys",
        "--key",
        &did_key(1),
    ]);
    let other = scene.key_file(9);
    scene
        .run(&recover(&did, &["--repo", "ann.car", "--key", &other]))
        .stopped(&["the key in 9.key", &did_key(9), "never was", &did_key(1)]);
    assert!(scene.store("here.db").account(&did).unwrap().is_none());

    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    let said = scene.run(&args).done();
    says(&said, "2 records have come");
    says(&said, "is active here");
    says(&said, "solarpds password here.db");
    assert!(!said.contains("undoes"), "{said}");
    let ours = scene.store_key("here.db").public().to_did_key();
    assert_eq!(scene.keys(&did), [did_key(1), ours.clone()]);
    let state = scene.directory.state(&did);
    assert_eq!(state.pds(), Some("https://here.test"));
    assert_eq!(state.handle(), Some("ann.example.com"));
    let (account, is_active) = scene.has("here.db", &did);
    assert!(is_active && is_signed_as_named(&scene, &did));
    assert_eq!(account.handle.as_deref(), Some("ann.example.com"));
    assert_eq!(records(&scene, "here.db", &did), 2);
    write(&scene, "here.db", &did, 3);

    // The same again has nothing to do.
    let said = scene.run(&args).done();
    says(&said, "nothing to recover");
    assert_eq!(scene.operations(&did), 2);
    assert_eq!(records(&scene, "here.db", &did), 3);
}

/// The new machine has no store yet. It gets one, but not from whoever has no key: nothing
/// could be done in it.
#[test]
fn a_new_machine_gets_its_store_with_the_account() {
    let (scene, did, mine) = died("machine", &[1]);
    std::fs::remove_file(scene.dir.file("here.db")).unwrap();
    let args = recover(&did, &["--repo", "ann.car"]);
    scene.run(&args).stopped(&["there is no store"]);
    assert!(!scene.dir.file("here.db").exists());
    let args = recover(&did, &["--repo", "ann.car", "--key", &mine]);
    says(
        &scene.run(&args).done(),
        "no store at here.db. A new one is made",
    );
    assert_eq!(records(&scene, "here.db", &did), 2);
    assert!(is_signed_as_named(&scene, &did));
    assert!(!scene.run(&args).done().contains("A new one"));
}

/// There is no copy of the repo. The account begins with nothing, and is none the less an
/// account that can be stopped and started.
#[test]
fn an_account_without_a_copy_of_its_repo_begins_with_nothing() {
    let (scene, did, mine) = died("empty", &[1]);
    let args = recover(&did, &["--key", &mine, "--empty-repo"]);
    // It takes a yes, typed or given beforehand.
    scene
        .run_saying(&args, "no\n")
        .stopped(&["BEGINS WITH NOTHING", "nothing was sent"]);
    assert!(scene.store("here.db").account(&did).unwrap().is_none());
    let args = [&args[..], &["--yes"]].concat();
    scene.run(&args).done();
    assert!(is_signed_as_named(&scene, &did));
    scene.plain(&["deactivate", "here.db", &did], "").done();
    scene.run(&["activate", "here.db", &did]).done();
    assert!(scene.has("here.db", &did).1);
    says(&scene.run(&args).done(), "nothing to recover");
}

#[test]
fn a_repo_that_is_another_accounts_or_none_is_refused_before_anything_is_done() {
    let (scene, did, mine) = died("other", &[1]);
    let bob = scene.account("dead.db", "bob.example.com", "dead.test", &[1]);
    scene
        .plain(&["export", "dead.db", &bob, "bob.car"], "")
        .done();
    std::fs::write(scene.dir.file("no.car"), "nothing of the kind").unwrap();
    let run = |file: &str| scene.run(&recover(&did, &["--key", &mine, "--repo", file]));
    run("bob.car").stopped(&["has the repo of", &bob]);
    run("no.car").stopped(&["no.car"]);
    run("gone.car").stopped(&["gone.car"]);
    assert!(scene.store("here.db").account(&did).unwrap().is_none());
    assert_eq!(scene.operations(&did), 1);
}

/// The owner's key is not the first: another recovery key of theirs would go, and so this
/// asks, and says what to give along.
#[test]
fn a_key_above_the_one_that_signs_goes_only_if_its_owner_says_so() {
    let (scene, did, _) = died("above", &[2, 1]);
    let mine = scene.key_file(1);
    let run = |more: &[&str], answer: &str| {
        let args = [&["--key", mine.as_str(), "--repo", "ann.car"], more].concat();
        scene.run_saying(&recover(&did, &args), answer)
    };
    for answer in ["", "no\n", "y\n"] {
        run(&[], answer).stopped(&[
            "These go:",
            &did_key(2),
            "--recovery-key",
            "nothing was sent",
        ]);
    }
    assert!(scene.store("here.db").account(&did).unwrap().is_none());
    let said = run(&["--recovery-key", &did_key(2)], "").done();
    says(&said, "For 72 hours whoever has one of these can undo it");
    let ours = scene.store_key("here.db").public().to_did_key();
    assert_eq!(scene.keys(&did), [did_key(1), did_key(2), ours]);
}

#[test]
fn a_thief_who_had_the_servers_key_is_undone_and_locked_out() {
    let (scene, did, mine, stolen_key) = here("thief");
    let bob = scene.account("here.db", "bob.here.test", HOST, &[1]);
    let before = scene.signs_with("here.db", &did);
    let session = scene.store("here.db").secret("session").unwrap();
    scene.change(&did, &stolen_key, None, stolen).unwrap();
    scene.later(HOUR * 70);
    // The server's own key cannot undo what it signed, and the owner's can.
    scene
        .run(&recover(&did, &[]))
        .stopped(&["none of this store's keys can change", "--key"]);
    let said = scene.run(&recover(&did, &["--key", &mine])).done();
    says(&said, "This undoes what was done with the DID since:");
    says(&said, "operation 2, 70 hours ago");
    says(&said, "https://thief.test");
    says(&said, "SOMEBODY HAS A COPY OF THIS STORE");
    // The one that somebody has a copy of is not shown as what stays.
    says(&said, "key 2   one that this server makes now: new");
    says(&said, "Restart the server");
    let new = scene.store_key("here.db");
    assert_ne!(new.public(), stolen_key.public());
    assert_eq!(scene.keys(&did), [did_key(1), new.public().to_did_key()]);
    assert_eq!(scene.operations(&did), 2);
    assert_ne!(scene.signs_with("here.db", &did), before);
    assert_ne!(scene.store("here.db").secret("session").unwrap(), session);
    assert!(scene.has("here.db", &did).1 && is_signed_as_named(&scene, &did));
    assert_eq!(records(&scene, "here.db", &did), 1);
    // The thief tries all there is.
    for by in [&stolen_key, &key(66)] {
        for after in [None, Some(0)] {
            scene.change(&did, by, after, stolen).unwrap_err();
        }
    }
    // The other account gets new keys by the command that was named, and no other key is made.
    scene
        .run(&["plc", "change", "here.db", "--new-keys", "--no-copy"])
        .done();
    assert_eq!(scene.store_key("here.db").public(), new.public());
    assert_eq!(scene.keys(&bob)[1], new.public().to_did_key());
}

/// A thief who moves the account by the book, and so leaves the owner's key where it is. Nothing
/// has to be undone then, and the thief has the store's key all the same. Nor does it hang on
/// whether the server has looked at the DID before.
#[test]
fn a_thief_who_leaves_the_owners_key_is_locked_out_as_well() {
    let moved = |state: &mut State| {
        stolen(state);
        state.rotation_keys.insert(0, did_key(1));
    };
    let joined = |state: &mut State| state.rotation_keys.push(did_key(66));
    let thefts: [&dyn Fn(&mut State); 3] = [&moved, &moved, &joined];
    for (n, theft) in thefts.into_iter().enumerate() {
        let (scene, did, mine, stolen_key) = here(&format!("mover-{n}"));
        scene.change(&did, &stolen_key, None, theft).unwrap();
        if n != 0 {
            scene.run(&["plc", "look", "here.db", &did]).done();
        }
        let args = recover(&did, &["--key", &mine]);
        let said = scene.run_saying(&args, "yes\n").done();
        says(&said, "SOMEBODY HAS A COPY OF THIS STORE");
        assert!(!said.contains("This undoes"), "{said}");
        let new = scene.store_key("here.db");
        assert_ne!(new.public(), stolen_key.public());
        assert_eq!(scene.keys(&did), [did_key(1), new.public().to_did_key()]);
        assert!(scene.has("here.db", &did).1 && is_signed_as_named(&scene, &did));
        for by in [&stolen_key, &key(66)] {
            scene.change(&did, by, None, stolen).unwrap_err();
        }
    }
}

/// The owner had the account leave by this very store, and has it back before anything was done
/// with it elsewhere. Nobody has a copy, and the store keeps its key.
#[test]
fn whoever_left_and_comes_back_is_not_told_of_a_thief() {
    let (scene, did, mine, ours) = here("no-thief");
    let moved = |state: &mut State| {
        stolen(state);
        state.rotation_keys.insert(0, did_key(1));
    };
    scene.change(&did, &ours, None, moved).unwrap();
    scene.plain(&["deactivate", "here.db", &did], "").done();
    let said = scene.run(&recover(&did, &["--key", &mine])).done();
    assert!(!said.contains("SOMEBODY HAS A COPY"), "{said}");
    assert_eq!(scene.store_key("here.db").public(), ours.public());
}

/// What is followed may itself be undone by a key that went just before, and then so is this.
#[test]
fn whoever_can_undo_what_came_before_is_named_as_well() {
    let scene = Scene::new("before-that");
    let did = scene.account("here.db", "ann.here.test", "here.test", &[1]);
    let ours = scene.store_key("here.db");
    let args = [
        "plc",
        "change",
        "here.db",
        &did,
        "--handle",
        "a.example.com",
    ];
    scene.run(&args).done();
    // Another program has the new key follow what this server signed.
    let exchanged = |state: &mut State| state.rotation_keys[0] = did_key(2);
    scene.change(&did, &key(1), None, exchanged).unwrap();
    scene.change(&did, &ours, None, stolen).unwrap();
    let mine = scene.key_file(2);
    let said = scene.run(&recover(&did, &["--key", &mine])).done();
    says(&said, "What was done just before that can still be undone");
    says(
        &said,
        &format!("by whoever has one of these:\n  {}", did_key(1)),
    );
}

/// One of these was undone in time, one too late. The first key of a list can undo for three
/// days what a lower one signed, and no longer.
#[test]
fn what_was_done_longer_than_three_days_ago_stays() {
    let (scene, did, mine, ours) = here("late");
    scene.change(&did, &ours, None, stolen).unwrap();
    scene.later(HOUR * 73);
    let run = recover(&did, &["--key", &mine]);
    scene.run(&run).stopped(&[
        "can do nothing for it any more",
        "longer ago than 72 hours",
        &did_key(66),
    ]);
    assert_eq!(scene.operations(&did), 2);
    let (_, is_active) = scene.has("here.db", &did);
    assert!(is_active, "nothing was changed here");
}

/// A thief who left the owner's key in, below their own. In time the owner is first again,
/// and later the thief could undo it for three days, which is said.
#[test]
fn a_thief_above_the_owner_is_undone_in_time_and_outranks_them_later() {
    let above = |state: &mut State| {
        stolen(state);
        state.rotation_keys.push(did_key(1));
    };
    let (scene, did, mine, ours) = here("ranks");
    scene.change(&did, &ours, None, above).unwrap();
    scene.later(HOUR);
    let said = scene.run(&recover(&did, &["--key", &mine])).done();
    assert!(!said.contains("can undo it, and nobody can"), "{said}");
    assert_eq!(scene.operations(&did), 2);
    scene.change(&did, &key(66), Some(0), stolen).unwrap_err();

    let (scene, did, mine, ours) = here("ranks-late");
    scene.change(&did, &ours, None, above).unwrap();
    scene.later(HOUR * 80);
    let words = ["For 72 hours whoever has one of these", "These go:"];
    let args = recover(&did, &["--key", &mine]);
    scene.run(&args).stopped(&words);
    scene.run_saying(&args, "yes\n").done();
    assert_eq!(scene.operations(&did), 3);
    // It is so: the thief undoes it, and then the owner can do nothing more.
    scene.change(&did, &key(66), Some(1), stolen).unwrap();
    scene
        .run(&recover(&did, &["--key", &mine]))
        .stopped(&["can do nothing for it any more"]);
}

#[test]
fn a_did_that_a_thief_has_ended_is_had_back() {
    let (scene, did, mine, ours) = here("ended");
    scene.end(&did, &ours);
    let args = recover(&did, &["--key", &mine]);
    let said = scene.run(&args).done();
    says(&said, "has been ended. This undoes that");
    says(&said, "the end of the DID");
    assert!(scene.has("here.db", &did).1 && is_signed_as_named(&scene, &did));
    assert_eq!(scene.operations(&did), 2);
}

/// A thief who changed no more than the rotation keys, so that all goes on as before until
/// the day that they use them. Whoever runs this may have done that themselves, so it asks.
#[test]
fn rotation_keys_that_somebody_else_changed_are_shown_and_asked_about() {
    for has_looked in [false, true] {
        let (scene, did, mine, ours) = here("quiet");
        scene
            .run(&["plc", "change", "here.db", "--recovery-key", &did_key(1)])
            .done();
        let add = |state: &mut State| state.rotation_keys = vec![did_key(66), did_key(1)];
        scene.change(&did, &ours, None, add).unwrap();
        if has_looked {
            scene.looks(&did);
        }
        let args = recover(&did, &["--key", &mine]);
        let gone = ours.public().to_did_key();
        scene.run(&args).stopped(&[
            "names the key that this server has for the account, at https://here.test, and its \
             rotation keys are not what they were",
            &format!("These came:\n  {}", did_key(66)),
            &format!("These went:\n  {gone}"),
            "nothing was sent",
        ]);
        assert_eq!(scene.operations(&did), 2);
        scene.run(&[&args[..], &["--yes"]].concat()).done();
        let new = scene.store_key("here.db").public().to_did_key();
        assert_ne!(new, gone);
        assert_eq!(scene.keys(&did), [did_key(1), new]);
        assert!(scene.has("here.db", &did).1 && is_signed_as_named(&scene, &did));
        assert_eq!(scene.looks(&did), None);
        says(&scene.run(&args).done(), "nothing to recover");
    }
}

/// The server looks at the DID in between, and finds another thing that hides the keys: that the
/// address is another, or, once the thief has given the DID back, nothing at all. Whoever gives
/// the key that was the highest has it back all the same.
#[test]
fn a_key_that_was_the_highest_is_put_back_whatever_a_look_has_seen_since() {
    let above = |state: &mut State| {
        state.rotation_keys.insert(0, did_key(66));
        state.services[0].1.endpoint = "https://thief.test".to_owned();
    };
    let gives_back = |scene: &Scene, did: &str, was: &State| {
        scene.change(did, &key(66), None, |state| {
            *state = was.clone();
            state.rotation_keys[0] = did_key(66);
        })
    };
    for is_given_back in [false, true] {
        let (scene, did, mine, ours) = here("hidden");
        let was = scene.directory.state(&did);
        if is_given_back {
            scene.change(&did, &ours, None, stolen).unwrap();
            scene.looks(&did);
            gives_back(&scene, &did, &was).unwrap();
        } else {
            scene.change(&did, &ours, None, above).unwrap();
        }
        scene.looks(&did);
        let args = recover(&did, &["--key", &mine]);
        scene.run(&args).stopped(&[
            "rotation keys are not what they were",
            &format!("These came:\n  {}", did_key(66)),
        ]);
        let said = scene.run_saying(&args, "yes\n").done();
        says(&said, "SOMEBODY HAS A COPY OF THIS STORE");
        let new = scene.store_key("here.db").public().to_did_key();
        assert_ne!(new, ours.public().to_did_key());
        assert_eq!(scene.keys(&did), [did_key(1), new]);
        assert_eq!(scene.directory.state(&did).pds(), Some("https://here.test"));
        assert!(scene.has("here.db", &did).1 && is_signed_as_named(&scene, &did));
        says(&scene.run(&args).done(), "nothing to recover");
    }
}

/// Another change on top would leave what somebody else did, and end the word of it.
#[test]
fn a_change_after_somebody_elses_takes_a_yes() {
    let (scene, did, mine, ours) = here("on-top");
    let above = |state: &mut State| state.rotation_keys.insert(0, did_key(66));
    scene.change(&did, &ours, None, above).unwrap();
    let args = ["plc", "change", "here.db", "--handle", "b.example.com"];
    scene.run(&args).stopped(&[
        "it has other rotation keys than before",
        "goes on top of that, and nothing here tells of it",
        "nothing was sent",
    ]);
    assert_eq!(scene.operations(&did), 2);
    scene.run_saying(&args, "yes\n").done();
    assert_eq!(scene.looks(&did), None);
    // And whoever said that too soon still has the key.
    scene.run(&recover(&did, &["--key", &mine, "--yes"])).done();
    assert_eq!(scene.keys(&did)[0], did_key(1));
}

/// A thief who first puts a key of their own at the end, with the server's, and then takes the
/// account with that one. The first of the two looks as if all were well after it.
#[test]
fn a_key_that_came_quietly_before_the_theft_tells_of_a_copy() {
    for has_looked in [false, true] {
        let (scene, did, mine, ours) = here("quietly");
        let add = |state: &mut State| state.rotation_keys.push(did_key(66));
        scene.change(&did, &ours, None, add).unwrap();
        if has_looked {
            scene.looks(&did);
        }
        scene.change(&did, &key(66), None, stolen).unwrap();
        if has_looked {
            scene.looks(&did);
        }
        let args = recover(&did, &["--key", &mine]);
        // The quiet one goes, and it may be the owner's.
        scene.run(&args).stopped(&[
            "SOMEBODY HAS A COPY OF THIS STORE",
            &format!("These go:\n  {}", did_key(66)),
        ]);
        scene.run(&[&args[..], &["--yes"]].concat()).done();
        let new = scene.store_key("here.db").public().to_did_key();
        assert_ne!(new, ours.public().to_did_key());
        assert_eq!(scene.keys(&did), [did_key(1), new]);
    }
}

/// The same where the owner has two keys, and gives the one that is at hand. What a look has
/// seen of it does not make the other one a stranger's.
#[test]
fn a_key_that_came_quietly_tells_of_a_copy_whoevers_the_others_are() {
    let at_the_end = |state: &mut State| state.rotation_keys.push(did_key(66));
    let with_an_address = |state: &mut State| {
        state.rotation_keys.push(did_key(66));
        state.services[0].1.endpoint = "https://thief.test".to_owned();
    };
    let in_the_middle = |state: &mut State| state.rotation_keys.insert(2, did_key(66));
    let ways: [&dyn Fn(&mut State); 3] = [&at_the_end, &with_an_address, &in_the_middle];
    for (way, is_taken, has_looked) in [
        (0, false, false),
        (0, false, true),
        (1, false, true),
        (0, true, true),
        (2, true, true),
    ] {
        let scene = Scene::new("two-of-the-owners");
        let did = scene.account("here.db", "ann.example.com", HOST, &[1, 2]);
        let (mine, second, ours) = (scene.key_file(1), did_key(2), scene.store_key("here.db"));
        scene.change(&did, &ours, None, ways[way]).unwrap();
        if has_looked {
            scene.looks(&did);
        }
        if is_taken {
            scene.change(&did, &key(66), None, stolen).unwrap();
            scene.looks(&did);
        }
        let args = recover(&did, &["--key", &mine]);
        // The other one is about to go, and the answer to that is to give it as well.
        scene.run(&args).stopped(&[
            "SOMEBODY HAS A COPY OF THIS STORE",
            &format!("These go:\n  {second}"),
            "--yes says it beforehand",
        ]);
        let more = ["--recovery-key", &second, "--yes"];
        scene.run(&[&args[..], &more].concat()).done();
        let new = scene.store_key("here.db").public().to_did_key();
        assert_ne!(new, ours.public().to_did_key());
        assert_eq!(scene.keys(&did), [did_key(1), second, new]);
    }
}

/// Nor does the thief need a key of their own for a start: with the server's they can take one of
/// the owner's out, or put the server's higher up, and wait.
#[test]
fn a_key_of_the_owners_that_went_or_was_moved_tells_of_a_copy_as_well() {
    for (n, has_looked, is_given) in [
        (0, false, false),
        (0, true, true),
        (1, true, false),
        (1, false, true),
        (2, true, true),
    ] {
        let scene = Scene::new("taken-out");
        let did = scene.account("here.db", "ann.example.com", HOST, &[1, 2]);
        let (mine, second, ours) = (scene.key_file(1), did_key(2), scene.store_key("here.db"));
        let own = ours.public().to_did_key();
        let quiet = |state: &mut State| {
            state.rotation_keys = match n {
                0 => vec![did_key(1), own.clone()],
                1 => vec![did_key(1), own.clone(), did_key(2)],
                _ => vec![own.clone(), did_key(1), did_key(2)],
            };
            if has_looked {
                state.services[0].1.endpoint = "https://thief.test".to_owned();
            }
        };
        scene.change(&did, &ours, None, quiet).unwrap();
        if has_looked {
            says(&scene.looks(&did).unwrap(), "other rotation keys");
        }
        if n == 2 {
            // Below the server's, the owner's key can do nothing about it before that.
            scene.later(HOUR * 80);
        }
        let mut args = recover(&did, &["--key", &mine, "--yes"]);
        if is_given {
            args.extend(["--recovery-key", &second]);
        }
        says(
            &scene.run(&args).done(),
            "SOMEBODY HAS A COPY OF THIS STORE",
        );
        let new = scene.store_key("here.db").public().to_did_key();
        assert_ne!(new, own);
        assert!(!scene.keys(&did).contains(&own));
    }
}

/// The owner has put a second key there with another tool. That the run asks for it, and then
/// has it, is no reason to say nothing of what was signed with the server's on top of that.
#[test]
fn to_give_the_second_key_as_told_does_not_end_the_word_of_a_copy() {
    let (scene, did, mine, ours) = here("as-told");
    let second = |state: &mut State| state.rotation_keys.insert(1, did_key(2));
    scene.change(&did, &key(1), None, second).unwrap();
    let away = |state: &mut State| {
        state.services[0].1.endpoint = "https://thief.test".to_owned();
    };
    scene.change(&did, &ours, None, away).unwrap();
    let mut args = recover(&did, &["--key", &mine]);
    scene.run(&args).stopped(&[
        "SOMEBODY HAS A COPY OF THIS STORE",
        "give it with --recovery-key as well",
    ]);
    let second = did_key(2);
    args.extend(["--recovery-key", &second, "--yes"]);
    says(
        &scene.run(&args).done(),
        "SOMEBODY HAS A COPY OF THIS STORE",
    );
    assert!(!scene.keys(&did).contains(&ours.public().to_did_key()));
}

/// An owner who did that with another tool, or from here with an answer that was lost, has no
/// copy anywhere, and is not told of one.
#[test]
fn a_key_that_the_owner_took_out_tells_of_no_copy() {
    for is_from_here in [false, true] {
        let scene = Scene::new("owner-took-out");
        let did = scene.account("here.db", "ann.example.com", HOST, &[1, 2]);
        let (mine, second) = (scene.key_file(1), did_key(2));
        let ours = scene.store_key("here.db").public();
        if is_from_here {
            lands_unheard(&scene);
            let change = ["plc", "change", "here.db", "--yes", "--drop-key", &second];
            let words = ["The same command goes on with it"];
            scene.run(&change).stopped(&words);
            scene.straight();
        }
        let other = |state: &mut State| state.rotation_keys[1] = did_key(3);
        scene.change(&did, &key(1), None, other).unwrap();
        let args = recover(&did, &["--key", &mine, "--yes"]);
        let said = scene.run(&args).done();
        says(&said, "keys are not what they were");
        assert!(!said.contains("SOMEBODY HAS A COPY"), "{said}");
        assert_eq!(scene.store_key("here.db").public(), ours);
    }
}

/// Of a DID that the store never read it cannot say which of its keys are whose. That the
/// server's own key signed is said then.
#[test]
fn a_change_by_the_servers_key_counts_where_the_did_was_never_read() {
    let scene = Scene::new("never-read");
    let did = scene.account("here.db", "ann.example.com", HOST, &[1, 2]);
    let (mine, ours) = (scene.key_file(1), scene.store_key("here.db"));
    let add = |state: &mut State| state.rotation_keys.push(did_key(66));
    scene.change(&did, &ours, None, add).unwrap();
    scene.change(&did, &key(66), None, stolen).unwrap();
    let store = rusqlite::Connection::open(scene.dir.file("here.db")).unwrap();
    let known = "DELETE FROM secret WHERE name LIKE 'known:%'";
    store.execute(known, []).unwrap();
    drop(store);
    let args = recover(&did, &["--key", &mine, "--yes"]);
    says(&scene.run(&args).done(), "SOMEBODY HAS A COPY");
}

/// A change by the owner's own key that was cut off is no reason not to have an account back
/// that was stolen since: both follow the same operation, and only one of them can land.
#[test]
fn a_change_that_was_cut_off_does_not_keep_the_owner_from_recovering() {
    for is_handle in [true, false] {
        let (scene, did, mine, ours) = here("cut-and-stolen");
        scene.twist(|_, asked: &Asked| match asked.is_post() {
            true => How::HangsUp,
            false => How::Usual,
        });
        let more = match is_handle {
            true => vec!["--handle", "eve.example.com"],
            false => vec!["--new-keys", "--no-copy"],
        };
        let change = ["plc", "change", "here.db", &did, "--key", &mine];
        scene
            .run(&[&change[..], &more].concat())
            .stopped(&["The same command goes on with it"]);
        scene.straight();
        scene.change(&did, &ours, None, stolen).unwrap();
        let args = recover(&did, &["--key", &mine, "--yes"]);
        says(&scene.run(&args).done(), "is active here");
        let state = scene.directory.state(&did);
        assert_eq!(state.pds(), Some("https://here.test"));
        assert_eq!(state.handle(), Some("ann.example.com"));
        assert_ne!(state.rotation_keys[1], ours.public().to_did_key());
        assert!(is_signed_as_named(&scene, &did));
    }
}

/// Keys that were made for `--new-keys` and not sent yet are in every copy of the store since.
/// Where somebody has such a copy they are worth nothing, to no account that is here.
#[test]
fn keys_that_waited_in_a_store_that_was_copied_are_not_used() {
    let (scene, did, mine, ours) = here("waited");
    let bob = scene.account("here.db", "bob.example.com", HOST, &[1]);
    let new_keys = ["plc", "change", "here.db", "--new-keys"];
    scene.run(&new_keys).done();
    scene.copy("here.db", "thief.db");
    scene.change(&did, &ours, None, stolen).unwrap();
    let said = scene.run(&recover(&did, &["--key", &mine, "--yes"])).done();
    assert!(!said.contains("made by an earlier run"), "{said}");
    // As it says there, for the others.
    says(&said, "`solarpds plc change here.db --new-keys`");
    scene.run(&[&new_keys[..], &["--no-copy"]].concat()).done();
    let theirs = scene.store("thief.db");
    for did in [&did, &bob] {
        let waited = theirs.next_keys(did).unwrap().unwrap().signing.public();
        assert_ne!(scene.signs_with("here.db", did), waited.to_did_key());
        let keys = scene.keys(did);
        for key in theirs.plc_rotation_keys().unwrap() {
            assert!(!keys.contains(&key.public().to_did_key()), "{keys:?}");
        }
    }
}

/// But where an operation that names them is on its way, nothing else would do if it landed.
/// So it is said what gives the account others after that.
#[test]
fn keys_that_have_to_be_used_from_a_store_that_was_copied_are_told_of() {
    let (scene, did, mine, ours) = here("waited-and-sent");
    let bob = scene.account("here.db", "bob.example.com", HOST, &[1]);
    let new_keys = ["plc", "change", "here.db", "--new-keys"];
    scene.run(&new_keys).done();
    scene.twist(|_, asked: &Asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    let send = ["--new-keys", "--send", "--key", &mine];
    scene
        .run(&[&["plc", "change", "here.db", &did], &send[..]].concat())
        .stopped(&["The same command goes on with it"]);
    scene.straight();
    let waited = scene.store("here.db").next_keys(&did).unwrap().unwrap();
    let waited = waited.signing.public().to_did_key();
    scene.change(&did, &ours, None, stolen).unwrap();
    let said = scene.run(&recover(&did, &["--key", &mine, "--yes"])).done();
    says(&said, "were made by an earlier run");
    says(&said, "`solarpds plc change here.db --new-keys` once more");
    assert_eq!(scene.signs_with("here.db", &did), waited);
    // Once for the others, and once more.
    for is_first in [true, false] {
        let said = scene.run(&[&new_keys[..], &["--no-copy"]].concat()).done();
        assert_eq!(said.contains("is left as it is until"), is_first, "{said}");
    }
    assert_ne!(scene.signs_with("here.db", &did), waited);
    assert_eq!(scene.keys(&did), scene.keys(&bob));
}

/// Another key of the owner's goes only with a yes, wherever it stood. Whoever has none left
/// but the server's is told so.
#[test]
fn a_second_key_of_the_owners_does_not_go_unasked() {
    let scene = Scene::new("second");
    let did = scene.account("here.db", "ann.example.com", HOST, &[1, 2]);
    let ours = scene.store_key("here.db");
    scene.change(&did, &ours, None, stolen).unwrap();
    let (mine, second) = (scene.key_file(1), did_key(2));
    let args = recover(&did, &["--key", &mine]);
    scene
        .run(&args)
        .stopped(&[&format!("These go:\n  {second}"), "--recovery-key"]);
    assert_eq!(scene.operations(&did), 2);
    let args = [&args[..], &["--recovery-key", &second]].concat();
    let said = scene.run(&args).done();
    assert!(!said.contains("No key ranks above"), "{said}");
    assert_eq!(scene.keys(&did)[..2], [did_key(1), second]);

    let bob = scene.account("here.db", "bob.example.com", HOST, &[]);
    let ours = scene.store_key("here.db");
    let elsewhere = |state: &mut State| {
        stolen(state);
        state.rotation_keys = vec![ours.public().to_did_key()];
    };
    scene.change(&bob, &ours, None, elsewhere).unwrap();
    let said = scene.run(&recover(&bob, &[])).done();
    says(&said, "No key ranks above this server's");
}

/// Somebody who has the server's key may have changed no more than the handle. Then there is
/// nothing to recover, and the key has to go.
#[test]
fn a_quiet_change_by_the_servers_key_is_said_where_nothing_is_to_recover() {
    let (scene, did, mine, ours) = here("handle-only");
    let renamed = |state: &mut State| state.also_known_as = vec!["at://b.example.com".to_owned()];
    scene.change(&did, &ours, None, renamed).unwrap();
    for _ in 0..2 {
        let said = scene.run(&recover(&did, &["--key", &mine])).done();
        says(&said, "nothing to recover");
        says(&said, "signed with this server's own key");
        says(&said, "`solarpds plc change here.db --new-keys`");
        scene.looks(&did);
    }
}

/// Where the directory does not say when something came, it may still be in time.
#[test]
fn an_age_that_is_not_known_is_not_taken_for_too_old() {
    let (scene, did, mine, ours) = here("no-age");
    scene.change(&did, &ours, None, stolen).unwrap();
    scene.twist(|_, asked: &Asked| match asked.path.ends_with("/audit") {
        true => How::Says(Answer::json(200, "[]")),
        false => How::Usual,
    });
    let args = recover(&did, &["--key", &mine]);
    let said = scene
        .run(&args)
        .stopped(&["does not say when", "Run this again"]);
    assert!(!said.contains("can do nothing for it any more"), "{said}");
    scene.straight();
    scene.run(&args).done();
}

/// The server's key cannot be changed while a door is open for somebody.
#[test]
fn a_door_that_keeps_the_servers_key_is_named() {
    let (scene, did, mine, ours) = here("door-of-bob");
    let bob = scene.account("dead.db", "bob.example.com", "dead.test", &[1]);
    let comes = ["let-in", "here.db", &bob, "--hostname", HOST];
    scene
        .run(&[&comes[..], &["--recovery-key", &did_key(1)]].concat())
        .done();
    scene.change(&did, &ours, None, stolen).unwrap();
    let close = format!("solarpds let-in here.db {bob} --close");
    scene
        .run(&recover(&did, &["--key", &mine]))
        .stopped(&[&close, "Nothing was sent"]);
    scene
        .plain(&close.split(' ').skip(1).collect::<Vec<_>>(), "")
        .done();
    scene.run(&recover(&did, &["--key", &mine])).done();
}

/// The operation lands, and the run that sent it is gone. The next one finds that, and says all
/// that the first would have said.
#[test]
fn a_second_run_that_finds_it_done_says_what_is_left() {
    let (scene, did, mine) = died("cut-off", &[1]);
    lands_unheard(&scene);
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    scene
        .run(&args)
        .stopped(&["The same command goes on with it"]);
    scene.straight();
    let said = scene.run(&args).done();
    says(&said, "has landed");
    says(&said, "Do now:");
    says(&said, "Give the account a password");
    says(&said, "Take 1.key off this machine");
    assert!(!said.contains("nothing to recover"), "{said}");
    assert!(scene.has("here.db", &did).1);
}

/// The same of a change that `plc change` sent: whoever then asks `recover` is not told that
/// somebody else had the DID's keys changed.
#[test]
fn a_change_of_ones_own_that_was_cut_off_is_nobody_elses() {
    let scene = Scene::new("own-cut-off");
    let did = scene.account("here.db", "ann.example.com", HOST, &[1, 2]);
    let mine = scene.key_file(1);
    lands_unheard(&scene);
    let gone = did_key(2);
    let change = [
        "plc",
        "change",
        "here.db",
        "--drop-key",
        &gone,
        "--key",
        &mine,
    ];
    scene
        .run(&change)
        .stopped(&["The same command goes on with it"]);
    scene.straight();
    assert_eq!(scene.keys(&did).len(), 2);
    let said = scene.run(&recover(&did, &["--key", &mine])).done();
    says(&said, "nothing to recover");
    assert!(!said.contains("SOMEBODY"), "{said}");
}

/// A file that turns up after the account has begun without one is not passed over in silence.
#[test]
fn a_repo_that_is_not_used_is_said_with_the_way_to_have_it() {
    let (scene, did, mine) = died("found-later", &[1]);
    let args = recover(&did, &["--key", &mine, "--empty-repo", "--yes"]);
    scene.run(&args).done();
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    let said = scene.run(&args).done();
    says(&said, "ann.car was not used");
    // Each of the lines that it prints, as it is.
    for line in said.lines().filter(|l| l.starts_with("  solarpds ")) {
        let words: Vec<&str> = line.split_whitespace().skip(1).collect();
        scene.plain(&words, "yes\n").done();
    }
    assert_eq!(records(&scene, "here.db", &did), 2);
    assert!(scene.has("here.db", &did).1);
}

/// The same command once more: the file has been brought, and lines that delete the account to
/// bring it again would cost whatever came since.
#[test]
fn a_repo_that_was_brought_before_is_not_offered_once_more() {
    let (scene, did, mine) = died("again", &[1]);
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    scene.run(&args).done();
    write(&scene, "here.db", &did, 3);
    let said = scene.run(&args).done();
    says(&said, "ann.car has been brought here before");
    assert!(!said.contains("delete-account"), "{said}");

    // An older file is another, and it is said how the two stand.
    write(&scene, "dead.db", &did, 4);
    scene
        .plain(&["export", "dead.db", &did, "late.car"], "")
        .done();
    let args = recover(&did, &["--key", &mine, "--repo", "late.car"]);
    let said = scene.run(&args).done();
    says(&said, "late.car was not used");
    says(&said, "the 3 records here");
    says(&said, "delete-account");
    // And one that nobody can read is no reason to delete anything.
    for (file, why) in [("none.car", "No such file"), ("1.key", "1.key")] {
        let args = recover(&did, &["--key", &mine, "--repo", file]);
        let said = scene.run(&args).stopped(&[why]);
        assert!(!said.contains("delete-account"), "{said}");
    }
}

/// A thief may leave the key that the account is signed with, and only have the DID name
/// another server and keys of their own. The store has never read the DID but as it made it.
#[test]
fn a_did_that_names_the_key_here_and_another_server_is_recovered_or_put_right() {
    let (scene, did, mine, ours) = here("half");
    let half = |state: &mut State| {
        state.rotation_keys = vec![did_key(66)];
        state.services[0].1.endpoint = "https://thief.test".to_owned();
    };
    scene.change(&did, &ours, None, half).unwrap();
    let args = recover(&did, &["--key", &mine]);
    scene.run(&args).stopped(&[
        "at https://thief.test, and its rotation keys",
        "nothing was sent",
    ]);
    let said = scene.run_saying(&args, "yes\n").done();
    says(&said, "SOMEBODY HAS A COPY OF THIS STORE");
    assert_eq!(scene.directory.state(&did).pds(), Some("https://here.test"));

    // Only the address: either this server had that name, or somebody has a key.
    let (scene, did, mine, ours) = here("address");
    scene
        .change(&did, &ours, None, |state| {
            state.services[0].1.endpoint = "https://old.test".to_owned();
        })
        .unwrap();
    let said = scene.run(&recover(&did, &["--key", &mine])).done();
    says(&said, "at https://old.test");
    says(&said, "`solarpds plc change here.db --hostname here.test`");
    says(&said, "somebody else has a key that can change the DID");
    assert_eq!(scene.operations(&did), 2);
}

/// What the owner changed with this program, or what is not about the rotation keys, is
/// nothing to recover.
#[test]
fn a_did_that_is_as_it_was_has_nothing_to_recover() {
    let (scene, did, mine, _) = here("nothing");
    let args = recover(&did, &["--key", &mine]);
    let change = ["plc", "change", "here.db", "--recovery-key", &did_key(2)];
    scene.run(&change).done();
    says(&scene.run(&args).done(), "nothing to recover");
    scene
        .change(&did, &key(1), None, |state| {
            state.also_known_as = vec!["at://b.example.com".to_owned()];
        })
        .unwrap();
    says(&scene.run(&args).done(), "nothing to recover");
    scene.plain(&["deactivate", "here.db", &did], "").done();
    let said = scene.run(&args).done();
    says(&said, "not active here: `solarpds activate here.db");
    assert_eq!(scene.operations(&did), 3);
}

/// Back at a server that it left long ago, with the repo that has grown since. An older one
/// than the one here is not taken.
#[test]
fn an_account_that_was_here_before_gets_the_newer_repo() {
    let (scene, did, mine, _) = here("before");
    scene
        .plain(&["export", "here.db", &did, "old.car"], "")
        .done();
    scene.copy("here.db", "there.db");
    write(&scene, "there.db", &did, 2);
    scene
        .plain(&["export", "there.db", &did, "new.car"], "")
        .done();
    write(&scene, "here.db", &did, 3);
    let elsewhere = |state: &mut State| {
        stolen(state);
        state.rotation_keys.insert(0, did_key(1));
    };
    scene.change(&did, &key(1), None, elsewhere).unwrap();
    let run = |more: &[&str]| {
        let args = [&["--key", mine.as_str()], more].concat();
        scene.run(&recover(&did, &args))
    };
    run(&["--repo", "old.car"]).stopped(&["is newer than the one in old.car"]);
    run(&["--empty-repo"]).stopped(&["has a repo here, and keeps it"]);
    write(&scene, "there.db", &did, 4);
    write(&scene, "there.db", &did, 5);
    scene
        .plain(&["export", "there.db", &did, "new.car"], "")
        .done();
    let said = run(&["--repo", "new.car"]).done();
    says(&said, "4 records have come");
    assert!(is_signed_as_named(&scene, &did));
    assert_eq!(records(&scene, "here.db", &did), 4);
}

/// The directory cannot be reached at the moment that counts, or says no. The account is
/// inactive here until it is known what became of it, and the same command goes on.
#[test]
fn a_recovery_that_is_cut_off_goes_on() {
    let (scene, did, mine) = died("cut", &[1]);
    scene.twist(|_, asked: &Asked| {
        if asked.is_post() {
            How::HangsUp
        } else {
            How::Usual
        }
    });
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    let said = scene
        .run(&args)
        .stopped(&["`solarpds recover`", "The same command goes on with it"]);
    says(&said, "`solarpds let-in` with `--close`");
    assert!(!scene.has("here.db", &did).1);
    let signs = scene.store("here.db").operations().unwrap();
    assert_eq!(signs.len(), 1);
    scene.straight();
    scene.run(&args).done();
    assert!(scene.has("here.db", &did).1 && is_signed_as_named(&scene, &did));
    assert_eq!(scene.operations(&did), 2);

    let (scene, did, mine) = died("refused", &[1]);
    let no = Answer::json(400, r#"{"message":"not today"}"#);
    scene.twist(move |_, asked: &Asked| {
        if asked.is_post() {
            How::Says(no.clone())
        } else {
            How::Usual
        }
    });
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    scene.run(&args).stopped(&["not today"]);
    scene.straight();
    scene.run(&args).done();
    assert!(scene.has("here.db", &did).1);
}

/// The answer is lost, and the operation has landed: it is read back.
#[test]
fn a_recovery_whose_answer_is_lost_is_read_back() {
    let (scene, did, mine) = died("unsaid", &[1]);
    scene.twist(|_, asked: &Asked| {
        if asked.is_post() {
            How::DoesAndSays(Answer::timeout())
        } else {
            How::Usual
        }
    });
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    says(&scene.run(&args).done(), "has landed");
    assert!(scene.has("here.db", &did).1);
}

/// Another account here has the handle: the account comes without one, and that is said.
#[test]
fn a_handle_that_another_account_here_has_stays_there() {
    let (scene, did, mine) = died("handle", &[1]);
    let bob = scene.account("here.db", "ann.example.com", HOST, &[1]);
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    let said = scene.run(&args).done();
    says(&said, "has no handle here");
    says(&said, &bob);
    assert_eq!(scene.has("here.db", &did).0.handle, None);
    let with = [&args[..], &["--handle", "ann.example.com"]].concat();
    scene.run(&with).done();
    let (scene, did, mine) = died("handle-given", &[1]);
    scene.account("here.db", "bob.example.com", HOST, &[1]);
    let run = |handle: &str| {
        let more = ["--key", &mine, "--repo", "ann.car", "--handle", handle];
        scene.run(&recover(&did, &more))
    };
    run("bob.example.com").stopped(&["another account here"]);
    assert!(scene.store("here.db").account(&did).unwrap().is_none());
    run("new.here.test").done();
    assert_eq!(scene.directory.state(&did).handle(), Some("new.here.test"));
    let handle = scene.has("here.db", &did).0.handle;
    assert_eq!(handle.as_deref(), Some("new.here.test"));
}

/// A recovery is stronger than whatever is on its way or open here.
#[test]
fn a_door_that_is_open_is_closed_and_old_sign_ins_go() {
    let (scene, did, mine, ours) = here("door");
    let password = ["app-password", "here.db", &did, "create", "app"];
    scene.plain(&password, "").done();
    let out = ["let-out", "here.db", &did, "--to", "http://127.0.0.1:1"];
    let is_open = scene.run(&out).ok;
    scene.change(&did, &ours, None, stolen).unwrap();
    scene.run(&recover(&did, &["--key", &mine])).done();
    let store = scene.store("here.db");
    assert!(
        store.door(&did, machine::now()).unwrap().is_none(),
        "{is_open}"
    );
    let account = store.account(&did).unwrap().unwrap();
    assert!(store.app_passwords(&account).unwrap().is_empty());
}

#[test]
fn pictures_come_from_a_folder_and_what_is_missing_is_named() {
    let scene = Scene::new("blobs");
    let did = scene.account("dead.db", "ann.example.com", "dead.test", &[1]);
    std::fs::create_dir(scene.dir.file("pictures")).unwrap();
    let mut names = Vec::new();
    for (n, text) in ["one", "two", "none"].iter().enumerate() {
        let file = format!("pictures/{n}.png");
        std::fs::write(scene.dir.file(&file), text).unwrap();
        let said = scene.plain(&["blobs", "dead.db", &did, &file], "").done();
        let cid = said
            .split_whitespace()
            .find(|word| word.starts_with("bafk"));
        names.push(cid.unwrap().to_owned());
    }
    for (cid, size) in [(&names[0], 3), (&names[1], 3)] {
        let record = format!(
            "{{\"$type\":\"com.example.note\",\"picture\":{{\"$type\":\"blob\",\"ref\":\
             {{\"$link\":\"{cid}\"}},\"mimeType\":\"image/png\",\"size\":{size}}}}}"
        );
        std::fs::write(scene.dir.file("a.json"), record).unwrap();
        let note = [
            "write",
            "dead.db",
            &did,
            "create",
            "com.example.note",
            "a.json",
        ];
        scene.plain(&note, "").done();
    }
    scene
        .plain(&["export", "dead.db", &did, "ann.car"], "")
        .done();
    let mine = scene.key_file(1);
    std::fs::rename(scene.dir.file("pictures/1.png"), scene.dir.file("two.png")).unwrap();
    let args = ["--key", &mine, "--repo", "ann.car", "--blobs", "pictures"];
    let said = scene.run(&recover(&did, &args)).done();
    says(&said, "1 have come that records name");
    says(&said, "1 are named by none");
    says(&said, "1 files that its records name are not here");
    says(&said, &names[1]);
    // The other is found later, and nothing else is to be done.
    std::fs::rename(scene.dir.file("two.png"), scene.dir.file("pictures/1.png")).unwrap();
    let said = scene.run(&recover(&did, &args)).done();
    says(&said, "nothing to recover");
    says(&said, "1 have come that records name");
    let store = scene.store("here.db");
    let account = store.account(&did).unwrap().unwrap();
    assert!(store.missing_blobs(&account).unwrap().is_empty());
    // A copy of the folder beside the store that died has them one folder further down, with
    // what spaces had.
    let theirs = scene.dir.file(&format!("dead.db.blobs/{did}/{}", names[2]));
    std::fs::write(theirs, "of a space").unwrap();
    std::fs::remove_file(scene.dir.file("here.db")).unwrap();
    std::fs::remove_dir_all(scene.dir.file("here.db.blobs")).unwrap();
    let args = ["--key", &mine, "--repo", "ann.car", "--blobs"];
    let mut args = recover(&did, &args);
    args.push("dead.db.blobs");
    let said = scene.run(&args).done();
    says(&said, "2 have come that records name");
    says(&said, "1 are named by none");
}

/// A repo that somebody took in by hand, with no key: nothing could be written to it.
#[test]
fn an_account_that_was_imported_without_a_key_gets_one() {
    let (scene, did, mine) = died("imported", &[1]);
    scene.plain(&["import", "here.db", "ann.car"], "").done();
    scene.run(&recover(&did, &["--key", &mine])).done();
    assert!(scene.has("here.db", &did).1 && is_signed_as_named(&scene, &did));
    assert_eq!(records(&scene, "here.db", &did), 2);
}

#[test]
fn what_makes_no_sense_is_refused_before_anything_is_asked() {
    let scene = Scene::new("sense");
    let did = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    for args in [
        &["recover", "here.db", did][..],
        &["recover", "here.db", "--hostname", HOST],
        &recover(did, &["--repo", "a.car", "--empty-repo"]),
        &recover(did, &["--without-asking"]),
    ] {
        scene.plain(args, "").stopped(&["usage:"]);
    }
    scene
        .plain(&["recover", "here.db", "ann.test", "--hostname", HOST], "")
        .stopped(&["is not a DID"]);
    scene
        .plain(&recover(did, &["--key", "gone.key"]), "")
        .stopped(&["gone.key"]);
    scene.run(&recover(did, &["--empty-repo"])).stopped(&[did]);
}

/// A slip in the name of this server has the DID name one that is not there. It is asked
/// about if the server here has gone by another so far.
#[test]
fn a_name_that_the_server_never_had_is_asked_about() {
    let (scene, did, mine) = died("other-name", &[1]);
    let served = Served {
        address: "https://hare.test".to_owned(),
        directory: scene.directory.url.clone(),
    };
    scene.store("here.db").serve_as(&served).unwrap();
    let args = recover(&did, &["--key", &mine, "--repo", "ann.car"]);
    scene.run(&args).stopped(&[
        "HAS GONE BY https://hare.test SO FAR",
        "nothing was changed",
    ]);
    assert_eq!(scene.operations(&did), 1);
    scene.run_saying(&args, "yes\n").done();
    assert_eq!(scene.operations(&did), 2);
}
