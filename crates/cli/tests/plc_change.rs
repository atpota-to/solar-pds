//! `plc change`, against a directory that judges as the reference does: who may change a DID,
//! what stays of it, and what is said where nothing was sent.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod machine;

use machine::{Asked, How, Scene, did_key, key, now, says, stolen};
use solarpds_repo::{Commit, SigningKey, plc};
use solarpds_testkit::plc::Answer;
use std::time::Duration;

const HOST: &str = "here.test";
const HOUR: Duration = Duration::from_secs(60 * 60);

/// A scene with one account that has these keys above the store's.
fn one(name: &str, keys: &[u8]) -> (Scene, String) {
    let scene = Scene::new(name);
    let did = scene.account("here.db", "ann.here.test", HOST, keys);
    (scene, did)
}

fn change<'a>(did: &'a str, more: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["plc", "change", "here.db"];
    if !did.is_empty() {
        args.push(did);
    }
    args.extend(more);
    args
}

#[test]
fn a_recovery_key_goes_above_the_servers_and_below_those_that_are_there() {
    let (scene, did) = one("above", &[1]);
    let ours = scene.store_key("here.db").public().to_did_key();
    let run = |more: &[&str]| scene.run(&change(&did, more));
    let said = run(&["--recovery-key", &did_key(2)]).done();
    assert_eq!(scene.keys(&did), [did_key(1), did_key(2), ours.clone()]);
    says(&said, &format!("key 2   {}: new", did_key(2)));
    says(&said, "has landed");
    // The same again is nothing to send, and nor is a key that is gone already.
    let said = run(&["--recovery-key", &did_key(2), "--drop-key", &did_key(9)]).done();
    says(&said, "says all of that already, and nothing was sent");
    says(&said, "has no rotation key");
    assert_eq!(scene.operations(&did), 2);
    // Whoever has a key that ranks above the one that signs can undo that it goes. So this asks.
    let first = did_key(1);
    let drop = ["--drop-key", first.as_str()];
    let said = run(&drop).stopped(&["nothing was sent"]);
    says(
        &said,
        &format!("rank above the key that signs that:\n  {first}"),
    );
    assert_eq!(scene.operations(&did), 2);
    let said = scene.run_saying(&change(&did, &drop), "yes\n").done();
    says(&said, &format!("{first}: it goes"));
    assert_eq!(scene.keys(&did), [did_key(2), ours.clone()]);
    // A script gives its yes beforehand.
    run(&["--recovery-key", &did_key(3)]).done();
    run(&["--drop-key", &did_key(3), "--yes"]).done();

    // The last one that is above goes only for whoever says that they know.
    let drop = ["--drop-key", &did_key(2)];
    run(&drop).stopped(&["if this machine or its disk is lost", "lost for good"]);
    assert_eq!(scene.operations(&did), 5);
    // Nobody can undo what the key itself signs, and nothing is asked.
    let second = scene.key_file(2);
    let args = [
        "--drop-key",
        &did_key(2),
        "--without-recovery-key",
        "--key",
        &second,
    ];
    let said = run(&args).done();
    assert_eq!(scene.keys(&did), std::slice::from_ref(&ours));
    // It is in the place of the three that the server signed since that key came, which it
    // could have undone. The first key could still undo that the second came.
    assert_eq!(scene.operations(&did), 3);
    let left = said.split("can still undo that, for ").nth(1).unwrap();
    says(left, &format!(" hours more:\n  {first}\n"));
    run(&["--drop-key", &ours]).stopped(&["this server's own key"]);
    run(&["--recovery-key", &ours, "--drop-key", &ours]).stopped(&["and to --drop-key"]);

    let keys: Vec<String> = (1..=5).map(did_key).collect();
    let all: Vec<&str> = keys.iter().flat_map(|k| ["--recovery-key", k]).collect();
    run(&all).stopped(&["would have 6 rotation keys", "takes 5"]);
    run(&all[..8]).done();
    assert_eq!(scene.keys(&did).len(), 5);
    assert_eq!(scene.operations(&did), 4);
}

/// A key below the server's comes above it if it is given: nobody could use it otherwise
/// once somebody else has the server's.
#[test]
fn a_key_that_stood_below_the_servers_is_raised() {
    let (scene, did) = one("raised", &[1]);
    let ours = scene.store_key("here.db").public().to_did_key();
    let below = |state: &mut solarpds_repo::plc::State| {
        state.rotation_keys.push(did_key(3));
    };
    scene.change(&did, &key(1), None, below).unwrap();
    let run = |more: &[&str]| scene.run(&change(&did, more));
    run(&["--recovery-key", &did_key(3), "--yes"]).done();
    assert_eq!(scene.keys(&did), [did_key(1), did_key(3), ours]);
}

#[test]
fn a_new_handle_takes_the_place_of_the_old_one_and_all_else_stays() {
    let (scene, did) = one("handle", &[1]);
    scene
        .change(&did, &key(1), None, |state| {
            state.also_known_as = ["https://ann.example", "at://ann.here.test", "at://b.test"]
                .map(str::to_owned)
                .to_vec();
        })
        .unwrap();
    let before = scene.directory.state(&did);
    let said = scene
        .run(&change(&did, &["--handle", "Ann.Example.com", "--yes"]))
        .done();
    says(&said, &format!("_atproto.ann.example.com \"did={did}\""));
    let after = scene.directory.state(&did);
    assert_eq!(
        after.also_known_as,
        ["https://ann.example", "at://ann.example.com", "at://b.test"]
    );
    assert_eq!(after.rotation_keys, before.rotation_keys);
    assert_eq!(after.verification_methods, before.verification_methods);
    assert_eq!(after.services, before.services);
    let (account, is_active) = scene.has("here.db", &did);
    assert_eq!(account.handle.as_deref(), Some("ann.example.com"));
    assert!(is_active);
}

#[test]
fn a_handle_that_another_account_here_has_is_not_taken_from_it() {
    let (scene, ann) = one("two", &[1]);
    let bob = scene.account("here.db", "bob.here.test", HOST, &[1]);
    let run = |more: &[&str]| scene.run(&change(&ann, more));
    run(&["--handle", "bob.here.test"]).stopped(&["another account here", &bob]);
    assert_eq!(scene.operations(&ann), 1);
    scene
        .run(&change("", &["--handle", "c.here.test"]))
        .stopped(&["--handle is for one account, and there are 2 here"]);

    // Whoever changed the DID elsewhere can have given it the other's all the same. Then it
    // is said by whatever is done next, sent or not.
    scene
        .change(&ann, &key(1), None, |state| {
            state.also_known_as = vec!["at://bob.here.test".to_owned()];
        })
        .unwrap();
    for _ in 0..2 {
        let said = run(&["--recovery-key", &did_key(1)]).done();
        says(&said, "nothing was sent");
        says(&said, "has no handle here");
        says(&said, &bob);
        assert_eq!(scene.has("here.db", &ann).0.handle, None);
    }
    let said = run(&["--recovery-key", &did_key(2), "--yes"]).done();
    says(&said, "has no handle here");
    let said = run(&["--handle", "ann.here.test"]).done();
    assert!(!said.contains("SEE TO THIS"), "{said}");
    let (account, _) = scene.has("here.db", &ann);
    assert_eq!(account.handle.as_deref(), Some("ann.here.test"));
}

#[test]
fn the_owners_key_signs_only_where_nobody_below_it_could_undo_that() {
    let (scene, did) = one("signs", &[1]);
    let (first, second, third) = (scene.key_file(1), scene.key_file(2), scene.key_file(3));
    scene
        .change(&did, &key(1), None, |state| {
            state.rotation_keys.push(did_key(3));
        })
        .unwrap();
    let run = |more: &[&str]| scene.run(&change(&did, more));
    let handle = ["--handle", "ann.example.com", "--key"];
    run(&[&handle[..], &[&second]].concat()).stopped(&[
        "the key in 2.key",
        &did_key(2),
        "is not among the rotation keys",
        &did_key(1),
    ]);
    run(&[&handle[..], &[&third]].concat()).stopped(&["ranks below this server's", "--key out"]);
    assert_eq!(scene.operations(&did), 2);
    run(&[&handle[..], &[&first, "--yes"]].concat()).done();
    // The first key signed, so the server's, which the thief may have, cannot undo it.
    let ours = scene.store_key("here.db");
    let refused = scene.change(&did, &ours, Some(1), stolen).unwrap_err();
    says(&refused, "Invalid signature");
    scene
        .run(&change(&did, &["--handle", "b.test", "--key", "no.key"]))
        .stopped(&["no.key: "]);
}

/// Where a DID lists none of this server's keys, one of its owner's signs, and this server
/// gets its own back.
#[test]
fn a_did_that_lists_no_key_of_the_servers_gets_one_by_a_key_of_its_owners() {
    let (scene, did) = one("none", &[1]);
    scene
        .change(&did, &key(1), None, |state| {
            state.rotation_keys = vec![did_key(1)];
        })
        .unwrap();
    let handle = ["--handle", "ann.example.com"];
    scene.run(&change(&did, &handle)).stopped(&[
        "lists no rotation key of this server's",
        "--key",
        &did_key(1),
    ]);
    let mine = scene.key_file(1);
    let said = scene
        .run(&change(
            &did,
            &[&handle[..], &["--key", &mine, "--yes"]].concat(),
        ))
        .done();
    let ours = scene.store_key("here.db").public().to_did_key();
    says(&said, &format!("key 2   {ours}: this server's, new"));
    assert_eq!(scene.keys(&did), [did_key(1), ours]);
}

#[test]
fn a_did_that_names_another_key_or_is_ended_is_for_recover() {
    let (scene, did) = one("elsewhere", &[1]);
    let bob = scene.account("here.db", "bob.here.test", HOST, &[1]);
    scene.change(&did, &key(1), None, stolen).unwrap();
    let handle = ["--handle", "ann.example.com"];
    scene.run(&change(&did, &handle)).stopped(&[
        "names another signing key than the account has here, at https://thief.test",
        "solarpds recover",
    ]);
    // For all, it is left as it is, and that is said.
    let said = scene
        .run(&change("", &["--recovery-key", &did_key(2)]))
        .done();
    says(&said, "It is left as it is");
    assert!(scene.keys(&bob).contains(&did_key(2)));
    scene.end(&bob, &key(1));
    scene
        .run(&change(&bob, &handle))
        .stopped(&["has been ended", "solarpds recover"]);
    scene
        .run(&change("", &["--recovery-key", &did_key(3)]))
        .stopped(&["can change the DID of no account here"]);
}

/// The directory takes the operation and its answer is lost: what is said is what the
/// directory's operations say, and the same command again sends nothing.
#[test]
fn an_answer_that_is_lost_is_read_back() {
    let (scene, did) = one("lost", &[1]);
    let lost = Answer::json(502, "{}");
    scene.twist(move |_, asked: &Asked| {
        if asked.is_post() {
            How::DoesAndSays(lost.clone())
        } else {
            How::Usual
        }
    });
    let args = ["--handle", "ann.example.com"];
    says(&scene.run(&change(&did, &args)).done(), "has landed");
    let said = scene.run(&change(&did, &args)).done();
    says(&said, "nothing was sent");
    assert_eq!(scene.operations(&did), 2);
}

#[test]
fn a_change_that_the_directory_refuses_leaves_nothing_behind() {
    let (scene, did) = one("refused", &[1]);
    let no = Answer::json(400, r#"{"message":"not today"}"#);
    scene.twist(move |_, asked: &Asked| {
        if asked.is_post() {
            How::Says(no.clone())
        } else {
            How::Usual
        }
    });
    let args = ["--handle", "ann.example.com"];
    scene
        .run(&change(&did, &args))
        .stopped(&["not today", "Nothing was changed, and nothing is kept"]);
    assert!(scene.store("here.db").operations().unwrap().is_empty());
    let (account, is_active) = scene.has("here.db", &did);
    assert_eq!(account.handle.as_deref(), Some("ann.here.test"));
    assert!(is_active);
    scene.straight();
    scene.run(&change(&did, &args)).done();
}

/// Whoever cannot reach the directory after the operation was kept goes on with it, changes
/// their mind, or takes it back.
#[test]
fn a_change_that_is_on_its_way_goes_on_is_changed_or_taken_back() {
    let (scene, did) = one("way", &[1]);
    let on_its_way = |scene: &Scene, handle: &str| {
        // It takes what comes, says nothing, and shows nothing of it.
        scene.twist(|_, asked: &Asked| {
            if asked.is_post() {
                How::HangsUp
            } else {
                How::Usual
            }
        });
        let ran = scene.run(&change(&did, &["--handle", handle]));
        let said = ran.stopped(&["The same command goes on with it", "`solarpds plc change`"]);
        scene.straight();
        assert_eq!(scene.store("here.db").operations().unwrap().len(), 1);
        said
    };
    on_its_way(&scene, "a.example.com");
    let look = scene.run(&["plc", "look", "here.db", &did]).done();
    says(&look, "an operation of `solarpds plc change` is on its way");
    scene
        .run(&change(&did, &["--handle", "a.example.com"]))
        .done();
    assert_eq!(scene.directory.state(&did).handle(), Some("a.example.com"));

    on_its_way(&scene, "b.example.com");
    scene
        .run(&change(&did, &["--handle", "c.example.com"]))
        .done();
    assert_eq!(scene.directory.state(&did).handle(), Some("c.example.com"));

    on_its_way(&scene, "d.example.com");
    let said = scene.run(&change("", &["--close"])).done();
    says(&said, "can never land");
    assert_eq!(scene.directory.state(&did).handle(), Some("c.example.com"));
    assert!(scene.store("here.db").operations().unwrap().is_empty());
    let said = scene.run(&change(&did, &["--close"])).done();
    says(&said, "No change of");
    says(&scene.run(&change("", &["--close"])).done(), "No change");
}

/// Somebody who tries a key after each operation of a DID. Gives after which ones the
/// directory would take it.
fn can_follow(scene: &Scene, did: &str, by: &SigningKey) -> Vec<usize> {
    let ledger = scene.directory.ledger().clone();
    let log = ledger.log(did);
    let can = |after: &usize| {
        let mut state = plc::state_of(&log[*after]).unwrap();
        stolen(&mut state);
        let prev = plc::cid(&log[*after]).unwrap();
        let op = plc::sign(&state.operation(Some(&prev)), by).unwrap();
        ledger.clone().take(did, &op).is_ok()
    };
    (0..log.len()).filter(can).collect()
}

/// The highest key can undo what a lower one signed within three days, and all that came
/// after that, so also that it was itself taken out. The change that takes it out is put in
/// the place of the first of those.
#[test]
fn a_recovery_key_that_goes_cannot_come_back_by_what_the_server_signed_before() {
    let (scene, did) = one("exchanged", &[1]);
    let run = |more: &[&str]| scene.run(&change(&did, more));
    run(&["--handle", "a.example.com"]).done();
    scene.later(HOUR);
    run(&["--handle", "b.example.com"]).done();
    assert_eq!(can_follow(&scene, &did, &key(1)), [0, 1, 2]);
    let file = scene.key_file(1);
    let (old, new) = (did_key(1), did_key(2));
    let args = ["--drop-key", &old, "--recovery-key", &new, "--key", &file];

    // The first run hears nothing. What is taken back then is the exchange and no more.
    scene.twist(|_, asked: &Asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    run(&args).stopped(&["The same command goes on with it"]);
    scene.straight();
    says(&run(&["--close", "--key", &file]).done(), "can never land");
    let state = scene.directory.state(&did);
    assert_eq!(state.handle(), Some("b.example.com"));
    assert_eq!(state.rotation_keys[0], old);

    run(&["--handle", "c.example.com"]).done();
    let said = run(&args).done();
    assert!(!said.contains("can still undo"), "{said}");
    let state = scene.directory.state(&did);
    assert_eq!(state.handle(), Some("c.example.com"));
    let ours = scene.store_key("here.db").public().to_did_key();
    assert_eq!(state.rotation_keys, [did_key(2), ours]);
    assert_eq!(can_follow(&scene, &did, &key(1)), [0usize; 0]);
    assert_eq!(scene.looks(&did), None);
    assert!(scene.has("here.db", &did).1);
    let said = scene.run(&["plc", "look", "here.db", &did]).done();
    says(&said, "Nobody can undo that.");
    says(&run(&args).done(), "nothing was sent");
}

/// Where the first of those is almost three days old the directory may not take one in its
/// place any more. Then the rest of the three days is said, and so it is by a look.
#[test]
fn a_key_that_can_undo_that_it_went_is_named_with_the_time_that_is_left() {
    let (scene, did) = one("left", &[1]);
    let run = |more: &[&str]| scene.run(&change(&did, more));
    run(&["--handle", "a.example.com"]).done();
    scene.later(HOUR * 71 + HOUR / 2);
    let file = scene.key_file(1);
    let (old, new) = (did_key(1), did_key(2));
    let said = run(&["--drop-key", &old, "--recovery-key", &new, "--key", &file]).done();
    let left = said.split("can still undo that, for ").nth(1).unwrap();
    let left = left.split(" minutes more").next().unwrap();
    assert!((28..=30).contains(&left.parse().unwrap()), "{said}");
    says(&said, &old);
    assert_eq!(can_follow(&scene, &did, &key(1)), [0]);
    let look = scene.run(&["plc", "look", "here.db", &did]).done();
    assert!(!look.contains("Nobody can undo that."), "{look}");
    says(&look, "can undo it for");
    scene.later(HOUR);
    let look = scene.run(&["plc", "look", "here.db", &did]).done();
    says(&look, "Nobody can undo that.");
}

/// Whether an operation that somebody would undo can still be undone hangs on when it came. As
/// long as the directory does not say that, a key that is to go stays: it signs its own end
/// once, and what is sent after the wrong operation cannot be sent again.
#[test]
fn a_key_does_not_go_while_it_is_not_known_what_it_can_undo() {
    for (status, body) in [(404, "{}"), (200, "[]")] {
        let (scene, did) = one("no-ages", &[1]);
        let run = |more: &[&str]| scene.run(&change(&did, more));
        scene.twist(
            move |_, asked: &Asked| match asked.path.ends_with("/audit") {
                true => How::Says(Answer::json(status, body)),
                false => How::Usual,
            },
        );
        // Without anything that it could undo nothing has to be asked.
        run(&["--recovery-key", &did_key(3)]).done();
        run(&["--drop-key", &did_key(3), "--key", &scene.key_file(3)]).done();
        run(&["--handle", "a.example.com"]).done();
        let file = scene.key_file(1);
        let (old, new) = (did_key(1), did_key(2));
        let args = ["--drop-key", &old, "--recovery-key", &new, "--key", &file];
        run(&args).stopped(&["when each of its operations came", "Nothing was sent"]);
        assert_eq!(scene.operations(&did), 4);
        assert!(scene.store("here.db").operations().unwrap().is_empty());
        scene.straight();
        run(&args).done();
        assert_eq!(can_follow(&scene, &did, &key(1)), [0usize; 0]);
    }
}

/// Once a key is out it gets no more time by a change that has nothing to do with it.
#[test]
fn a_key_that_went_before_is_not_given_more_time() {
    let (scene, did) = one("more-time", &[1, 2]);
    let run = |more: &[&str]| scene.run(&change(&did, more));
    run(&["--handle", "a.example.com"]).done();
    run(&["--drop-key", &did_key(1), "--yes"]).done();
    let second = scene.key_file(2);
    run(&["--recovery-key", &did_key(3), "--key", &second]).done();
    scene.later(HOUR * 40);
    assert_eq!(can_follow(&scene, &did, &key(1)), [0, 1]);
    run(&["--drop-key", &did_key(3), "--key", &second]).done();
    scene.later(HOUR * 33);
    assert_eq!(can_follow(&scene, &did, &key(1)), [0usize; 0]);
    // One that goes now and can act is worth that all the same.
    run(&["--recovery-key", &did_key(3)]).done();
    run(&["--handle", "b.example.com"]).done();
    run(&["--drop-key", &did_key(3), "--key", &second]).done();
    assert_eq!(can_follow(&scene, &did, &key(3)), [0usize; 0]);
}

/// A change whose answer was lost, and then somebody with a lower key did something else. The
/// same command goes on all the same, and what was done meanwhile stays.
#[test]
fn a_change_that_was_cut_off_goes_on_after_what_a_lower_key_did() {
    let (scene, did) = one("lower", &[1, 2]);
    let first = scene.key_file(1);
    let labels = |state: &mut plc::State| {
        let service = plc::Service {
            kind: "AtprotoLabeler".to_owned(),
            endpoint: "https://labels.test".to_owned(),
        };
        state.services.push(("atproto_labeler".to_owned(), service));
    };
    let cut_off = |handle: &str| {
        scene.twist(|_, asked: &Asked| match asked.is_post() {
            true => How::HangsUp,
            false => How::Usual,
        });
        scene
            .run(&change(&did, &["--handle", handle, "--key", &first]))
            .stopped(&["The same command goes on with it"]);
        scene.straight();
    };
    cut_off("b.example.com");
    scene.change(&did, &key(2), None, labels).unwrap();
    let args = ["--handle", "b.example.com", "--key", &first];
    let ran = scene.run(&change(&did, &args));
    ran.stopped(&["nothing here tells of it afterwards"]);
    scene.run_saying(&change(&did, &args), "yes\n").done();
    let state = scene.directory.state(&did);
    assert_eq!(state.handle(), Some("b.example.com"));
    assert_eq!(state.services.len(), 2);
    assert_eq!(scene.operations(&did), 2);

    // To take it back takes back no more than that, and says what stays.
    cut_off("c.example.com");
    let handle = |state: &mut plc::State| {
        state.also_known_as = vec!["at://d.example.com".to_owned()];
        let theirs = ("atproto_label".to_owned(), did_key(66));
        state.verification_methods.push(theirs);
    };
    scene.change(&did, &key(2), None, handle).unwrap();
    let said = scene
        .run(&change(&did, &["--close", "--key", &first]))
        .done();
    assert!(!said.contains("undoes"), "{said}");
    let theirs = did_key(66);
    says(
        &said,
        &format!("leaves it so: at://d.example.com, atproto_label {theirs}. If that was not you"),
    );
    assert_eq!(said.matches("--new-keys").count(), 1, "{said}");
    let state = scene.directory.state(&did);
    assert_eq!(state.handle(), Some("d.example.com"));
    assert_eq!(state.services.len(), 2);

    // But if the keys are others, that goes with it, and is said.
    cut_off("e.example.com");
    let ours = scene.store_key("here.db");
    scene.change(&did, &ours, None, stolen).unwrap();
    let said = scene
        .run(&change(&did, &["--close", "--key", &first]))
        .done();
    says(&said, "undoes what was done with");
    says(
        &said,
        "a copy of this store: solarpds plc change --new-keys",
    );
    assert_eq!(scene.directory.state(&did).handle(), Some("d.example.com"));
}

/// Somebody with a copy of the store used its key after a change whose answer was lost, so that
/// this can never land. Whoever calls it off hears of that, and it is not over with that word.
#[test]
fn to_call_a_change_off_tells_what_somebody_else_did_since() {
    let (scene, did) = one("called-off", &[1]);
    scene.twist(|_, asked: &Asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    scene
        .run(&change(&did, &["--handle", "b.example.com"]))
        .stopped(&["The same command goes on with it"]);
    scene.straight();
    let ours = scene.store_key("here.db");
    let further = |state: &mut plc::State| state.also_known_as.push("https://thief.test".into());
    scene.change(&did, &ours, None, further).unwrap();
    let said = scene.run(&change(&did, &["--close"])).done();
    says(&said, "can never land");
    let word = "somebody has one of its keys";
    assert_eq!(said.matches(word).count(), 1, "{said}");
    says(&scene.looks(&did).unwrap(), word);
}

/// The owner did with another tool what a change was to do whose answer was lost. To run that
/// once more is no help then, and nor is the key that signed it if its file is gone.
#[test]
fn a_change_that_is_not_needed_any_more_is_let_go_of_with_the_words_that_are_said() {
    let (scene, did) = one("done-already", &[1, 2]);
    let first = scene.key_file(1);
    let args = change(&did, &["--handle", "b.example.com", "--key", &first]);
    scene.twist(|_, asked: &Asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    scene
        .run(&args)
        .stopped(&["The same command goes on with it"]);
    scene.straight();
    let handle = |state: &mut plc::State| {
        state.also_known_as = vec!["at://b.example.com".to_owned()];
    };
    scene.change(&did, &key(2), None, handle).unwrap();
    let said = scene.run(&args).stopped(&[
        "says all of that already",
        "`solarpds plc change` with `--close` takes that back",
    ]);
    assert!(!said.contains("goes on with it"), "{said}");
    scene
        .run(&change(&did, &["--close"]))
        .stopped(&["if its file is gone", "`--close --forget`"]);
    scene.run(&change(&did, &["--close", "--forget"])).done();
    let state = scene.directory.state(&did);
    assert_eq!(state.handle(), Some("b.example.com"));
}

/// The first of what is undone gets older while the answer is waited for.
#[test]
fn a_change_that_was_cut_off_goes_on_when_the_time_to_spare_is_over() {
    let (scene, did) = one("to-spare", &[1]);
    let run = |more: &[&str]| scene.run(&change(&did, more));
    run(&["--handle", "a.example.com"]).done();
    scene.later(HOUR * 70 + HOUR / 2);
    let file = scene.key_file(1);
    let (old, new) = (did_key(1), did_key(2));
    let args = ["--drop-key", &old, "--recovery-key", &new, "--key", &file];
    scene.twist(|_, asked: &Asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    run(&args).stopped(&["The same command goes on with it"]);
    scene.straight();
    scene.later(HOUR);
    run(&args).done();
    assert_eq!(can_follow(&scene, &did, &key(1)), [0usize; 0]);
}

/// Somebody with a copy of the store had the DID name a service of theirs. An exchange of the
/// owner's key takes the place of that operation, and would sign what it says for good.
#[test]
fn what_the_servers_key_did_unseen_is_asked_about_before_it_is_signed_anew() {
    let (scene, did) = one("unseen", &[1]);
    let ours = scene.store_key("here.db");
    let labels = |state: &mut plc::State| {
        let service = plc::Service {
            kind: "AtprotoLabeler".to_owned(),
            endpoint: "https://labels.test".to_owned(),
        };
        state.services.push(("atproto_labeler".to_owned(), service));
        let theirs = ("atproto_label".to_owned(), did_key(66));
        state.verification_methods.push(theirs);
        state.also_known_as.push("https://thief.test".to_owned());
    };
    scene.change(&did, &ours, None, labels).unwrap();
    let file = scene.key_file(1);
    let (old, new) = (did_key(1), did_key(2));
    let args = ["--drop-key", &old, "--recovery-key", &new, "--key", &file];
    let shown = [
        "atproto_labeler: https://labels.test",
        &format!("atproto_label: {}", did_key(66)),
        "https://thief.test",
    ];
    let look = scene.run(&["plc", "look", "here.db", &did]).done();
    for one in shown {
        says(&look, one);
    }
    for has_looked in [false, true] {
        if has_looked {
            assert!(scene.looks(&did).is_some());
        }
        scene
            .run(&change(&did, &args))
            .stopped(&["nothing here tells of it afterwards", "nothing was sent"]);
    }
    // As it is, and as it is to be.
    let said = scene.run_saying(&change(&did, &args), "yes\n").done();
    for one in shown {
        assert_eq!(said.matches(one).count(), 2, "{said}");
    }
}

/// The same where it is this server's address that they changed. A look has two things to say
/// then, and says both.
#[test]
fn an_address_that_somebody_else_gave_is_asked_about_after_a_look_too() {
    for has_looked in [false, true] {
        let (scene, did) = one("their-address", &[1]);
        let ours = scene.store_key("here.db");
        let away = |state: &mut plc::State| {
            state.services[0].1.endpoint = "https://thief.test".to_owned();
        };
        scene.change(&did, &ours, None, away).unwrap();
        if has_looked {
            let found = scene.looks(&did).unwrap();
            says(&found, "somebody has one of its keys");
            says(&found, "names this server as https://thief.test");
            assert_eq!(scene.looks(&did).unwrap(), found);
        }
        let args = change(&did, &["--handle", "b.example.com"]);
        let words = ["nothing here tells of it afterwards", "nothing was sent"];
        scene.run(&args).stopped(&words);
        assert_eq!(scene.operations(&did), 2);
        // Whoever says yes is told no more of what they said it to, and of the address still.
        scene.run_saying(&args, "yes\n").done();
        let found = scene.looks(&did).unwrap();
        says(&found, "names this server as https://thief.test");
        assert!(!found.contains("somebody has"), "{found}");
    }
}

/// And the same if they do that after the question, or where there was none to ask yet. It is
/// not signed anew unseen, whichever answer of the directory is the first to have it.
#[test]
fn what_somebody_else_does_after_the_question_is_asked_about_as_well() {
    for (is_cut_off, readings) in [(false, 0..4), (true, 2..3)] {
        let mut stopped = 0;
        for n in readings {
            let (scene, did) = one("meanwhile", &[1]);
            let (ours, file) = (scene.store_key("here.db"), scene.key_file(1));
            let args = change(&did, &["--handle", "b.example.com", "--key", &file]);
            if is_cut_off {
                scene.twist(|_, asked: &Asked| match asked.is_post() {
                    true => How::HangsUp,
                    false => How::Usual,
                });
                scene
                    .run(&args)
                    .stopped(&["The same command goes on with it"]);
            }
            let mut state = scene.directory.state(&did);
            state.services[0].1.endpoint = "https://thief.test".to_owned();
            let prev = plc::cid(scene.directory.log(&did).last().unwrap());
            let theirs = plc::sign(&state.operation(prev.as_ref()), &ours).unwrap();
            let (asked_before, whose) = (std::sync::atomic::AtomicUsize::new(0), did.clone());
            scene.twist(move |there, asked: &Asked| {
                use std::sync::atomic::Ordering::Relaxed;
                if !asked.is_post() && asked_before.fetch_add(1, Relaxed) == n {
                    // Refused once the owner's has landed.
                    there.ledger().take(&whose, &theirs).ok();
                }
                How::Usual
            });
            let ran = scene.run(&args);
            scene.straight();
            if ran.ok {
                assert_eq!(scene.directory.state(&did).pds(), Some("https://here.test"));
                continue;
            }
            stopped += usize::from(ran.said.contains("by somebody else at this moment"));
            assert_eq!(scene.operations(&did), 2, "{}", ran.said);
            let words = ["nothing here tells of it afterwards", "nothing was sent"];
            scene.run(&args).stopped(&words);
            scene.run_saying(&args, "yes\n").done();
            assert_eq!(scene.directory.state(&did).handle(), Some("b.example.com"));
        }
        assert_eq!(stopped, 1);
    }
}

/// And if they do that before the owner's operation gets there, which then is refused. The next
/// run would sign it anew.
#[test]
fn what_somebody_else_does_before_a_change_gets_there_is_asked_about_as_well() {
    let (scene, did) = one("before-it", &[1]);
    let mut state = scene.directory.state(&did);
    state.also_known_as.push("https://thief.test".into());
    let prev = plc::cid(scene.directory.log(&did).last().unwrap());
    let ours = scene.store_key("here.db");
    let theirs = plc::sign(&state.operation(prev.as_ref()), &ours).unwrap();
    let whose = did.clone();
    scene.twist(move |there, asked: &Asked| {
        if asked.is_post() {
            there.ledger().take(&whose, &theirs).unwrap();
        }
        How::Usual
    });
    let args = change(&did, &["--handle", "b.example.com"]);
    scene.run(&args).stopped(&["can never land"]);
    scene.straight();
    let words = ["somebody has one of its keys", "nothing was sent"];
    scene.run(&args).stopped(&words);
}

/// Keys that were put in with another tool are told of until whoever did that says so, and
/// others that come later are told of by their names.
#[test]
fn keys_that_the_owner_put_in_with_another_tool_can_be_said_to_be_right() {
    let (scene, did) = one("own-tool", &[1]);
    let add = |n: u8| move |state: &mut plc::State| state.rotation_keys.insert(1, did_key(n));
    scene.change(&did, &key(1), None, add(2)).unwrap();
    let second = did_key(2);
    let args = ["--recovery-key", &second];
    says(&scene.looks(&did).unwrap(), &format!("came: {second}"));
    scene
        .run(&change(&did, &args))
        .stopped(&["nothing here tells of it", &format!("came: {second}")]);
    assert!(scene.looks(&did).is_some());
    let said = scene.run_saying(&change(&did, &args), "yes\n").done();
    says(&said, "nothing was sent");
    assert_eq!(scene.looks(&did), None);
    assert_eq!(scene.operations(&did), 2);
    let accounts = scene.plain(&["accounts", "here.db"], "").done();
    says(&accounts, "nothing to see to");

    scene.change(&did, &key(1), None, add(66)).unwrap();
    let found = scene.looks(&did).unwrap();
    says(&found, &format!("came: {}", did_key(66)));
    assert!(!found.contains(&second), "{found}");
    let gone = |state: &mut plc::State| state.rotation_keys.retain(|key| *key != did_key(2));
    scene.change(&did, &key(1), None, gone).unwrap();
    says(&scene.looks(&did).unwrap(), &format!("went: {second}"));
}

/// The commit that an account's repo stands at.
fn head(scene: &Scene, did: &str) -> Commit {
    let store = scene.store("here.db");
    let account = store.account(did).unwrap().unwrap();
    Commit::decode(&store.commit_bytes(&account).unwrap()).unwrap()
}

/// The line for the second run is there to be pasted, and has all that the first one had.
#[test]
fn the_line_that_sends_new_keys_has_whatever_else_was_given() {
    let (scene, did) = one("given", &[1]);
    let (more, handle) = (did_key(2), "b.example.com");
    let args = change(
        &did,
        &["--new-keys", "--handle", handle, "--recovery-key", &more],
    );
    let said = scene.run(&args).done();
    let line = said.lines().find(|line| line.contains("--send")).unwrap();
    let line: Vec<&str> = line.split_whitespace().skip(1).collect();
    scene.plain(&line, "").done();
    assert_eq!(scene.directory.state(&did).handle(), Some(handle));
    let new = scene.store_key("here.db").public().to_did_key();
    assert_eq!(scene.keys(&did), [did_key(1), more, new]);
}

#[test]
fn new_keys_are_made_in_one_run_and_sent_in_another() {
    let (scene, ann) = one("new", &[1]);
    let bob = scene.account("here.db", "bob.here.test", HOST, &[1]);
    let old = scene.store_key("here.db");
    let (ann_signed, bob_signed) = (
        scene.signs_with("here.db", &ann),
        scene.signs_with("here.db", &bob),
    );
    let session = scene.store("here.db").secret("session").unwrap();

    scene
        .run(&change("", &["--new-keys", "--send"]))
        .stopped(&["no new keys are made for", "--new-keys` makes them"]);
    let said = scene.run(&change("", &["--new-keys"])).done();
    says(
        &said,
        "Nothing was sent, and the server goes on with the old keys",
    );
    says(&said, "solarpds plc change here.db --new-keys --send");
    assert!(!said.contains("earlier run"), "{said}");
    let new = scene.store_key("here.db");
    assert_ne!(new.public(), old.public());
    // The account is written to as before, and once more makes no other keys.
    assert_eq!(scene.signs_with("here.db", &ann), ann_signed);
    std::fs::write(scene.dir.file("a.json"), "{\"$type\":\"com.example.note\"}").unwrap();
    let note = [
        "write",
        "here.db",
        &ann,
        "create",
        "com.example.note",
        "a.json",
    ];
    scene.plain(&note, "").done();
    // It does say that these are in whatever copy was made since, and how to come by others.
    let said = scene.run(&change("", &["--new-keys"])).done();
    says(&said, "an earlier run made some");
    says(&said, "do the same once more: that makes others");
    assert_eq!(scene.store_key("here.db").public(), new.public());
    let next = scene.store("here.db").next_keys(&ann).unwrap().unwrap();
    let next = next.signing.public();
    assert_eq!((scene.operations(&ann), scene.operations(&bob)), (1, 1));
    // A thing of another kind goes by the key that is in the DID, of which there is a copy.
    scene
        .run(&change(&bob, &["--handle", "b.example.com"]))
        .done();
    assert_eq!(scene.keys(&bob)[1], old.public().to_did_key());
    scene.copy("here.db", "copy.db");

    let said = scene.run(&change("", &["--new-keys", "--send"])).done();
    says(&said, "1. Restart the server");
    says(&said, "delete them");
    for (did, before) in [(&ann, &ann_signed), (&bob, &bob_signed)] {
        assert_eq!(scene.keys(did), [did_key(1), new.public().to_did_key()]);
        let signs = scene.signs_with("here.db", did);
        assert_ne!(signs, **before);
        assert_eq!(
            scene.directory.state(did).signing_key(),
            Some(signs.as_str())
        );
        let store = scene.store("here.db");
        let account = store.account(did).unwrap().unwrap();
        assert!(store.spaces_on(&account).unwrap());
        let key = store.signing_key_public(&account).unwrap().unwrap();
        head(&scene, did).verify(&key).unwrap();
        assert!(store.next_keys(did).unwrap().is_none());
    }
    assert_eq!(scene.signs_with("here.db", &ann), next.to_did_key());
    assert_ne!(scene.store("here.db").secret("session").unwrap(), session);
    // Whoever has the old key can do nothing any more, not even undo what it signed.
    for after in [None, Some(0)] {
        let refused = scene.change(&ann, &old, after, stolen).unwrap_err();
        says(&refused, "Invalid signature");
    }
    let said = scene.run(&change("", &["--new-keys", "--send"])).done();
    says(&said, "nothing was sent");
    scene.plain(&note, "").done();

    // The machine dies. The copy from between the two runs has all that counts now.
    let args = ["plc", "change", "copy.db", "--new-keys", "--send"];
    scene.run(&args).done();
    assert_eq!(scene.signs_with("copy.db", &ann), next.to_did_key());
    assert_eq!((scene.operations(&ann), scene.operations(&bob)), (2, 3));
}

/// New keys in one run, which is cut off between two accounts, and then goes on with the
/// other and makes no further ones.
#[test]
fn new_keys_that_reached_one_account_reach_the_other_by_the_same_command() {
    let (scene, first) = one("halfway", &[1]);
    let second = scene.account("here.db", "bob.here.test", HOST, &[1]);
    let mut both = [first, second];
    both.sort();
    let [first, second] = both;
    let shut = second.clone();
    scene.twist(move |_, asked: &Asked| {
        if asked.is_post() && asked.did() == shut {
            How::HangsUp
        } else {
            How::Usual
        }
    });
    let args = change("", &["--new-keys", "--no-copy"]);
    scene.run(&args).stopped(&[&second, "goes on with it"]);
    let new = scene.store_key("here.db").public();
    let signs = scene.signs_with("here.db", &first);
    assert_eq!(scene.keys(&first)[1], new.to_did_key());
    // Nothing is written to the other until it is known what became of it.
    std::fs::write(scene.dir.file("a.json"), "{\"$type\":\"com.example.note\"}").unwrap();
    let note = [
        "write",
        "here.db",
        &second,
        "create",
        "com.example.note",
        "a.json",
    ];
    scene
        .plain(&note, "")
        .stopped(&["being given new keys, and nothing can be written"]);
    scene.straight();
    let said = scene.run(&args).done();
    says(&said, "has the newest key of this server already");
    assert_eq!(scene.keys(&second)[1], new.to_did_key());
    assert_eq!(scene.store_key("here.db").public(), new);
    assert_eq!(scene.signs_with("here.db", &first), signs);
    assert_eq!(
        (scene.operations(&first), scene.operations(&second)),
        (2, 2)
    );
    scene.plain(&note, "").done();
}

#[test]
fn new_keys_are_refused_for_a_did_that_only_this_machine_could_change() {
    let (scene, did) = one("alone", &[]);
    let words = [
        "if this machine or its disk is lost",
        "--without-recovery-key",
    ];
    scene.run(&change(&did, &["--new-keys"])).stopped(&words);
    let both = ["--new-keys", "--no-copy"];
    scene.run(&change(&did, &both)).stopped(&words);
    let old = scene.store_key("here.db").public();
    assert!(scene.store("here.db").next_keys(&did).unwrap().is_none());
    assert_eq!(scene.store("here.db").plc_rotation_keys().unwrap().len(), 1);
    // With a key of the owner's in the same go it is as good.
    let with = ["--new-keys", "--no-copy", "--recovery-key", &did_key(1)];
    scene.run(&change(&did, &with)).done();
    let new = scene.store_key("here.db").public();
    assert_ne!(new, old);
    assert_eq!(scene.keys(&did), [did_key(1), new.to_did_key()]);
}

/// A thief who had the store's key was faster. Then it is no change any more but a recovery,
/// and nothing of the new keys is sent.
#[test]
fn new_keys_that_come_too_late_say_that_recover_is_the_way() {
    let (scene, did) = one("late", &[1]);
    let old = scene.store_key("here.db");
    scene.run(&change(&did, &["--new-keys"])).done();
    scene.change(&did, &old, None, stolen).unwrap();
    scene
        .run(&change(&did, &["--new-keys", "--send"]))
        .stopped(&["names another signing key", "solarpds recover"]);
    assert_eq!(scene.operations(&did), 2);
}

/// In one run as in two: new keys that are put on top of what a thief changed leave the thief
/// in, so that is asked about.
#[test]
fn new_keys_without_a_copy_do_not_go_on_top_of_somebody_elses_unasked() {
    let (scene, did) = one("no-copy-on-top", &[1]);
    let ours = scene.store_key("here.db");
    let theirs = |state: &mut plc::State| {
        state.rotation_keys.push(did_key(66));
        state.services[0].1.endpoint = "https://thief.test".to_owned();
    };
    scene.change(&did, &ours, None, theirs).unwrap();
    let file = scene.key_file(1);
    let args = ["--new-keys", "--no-copy", "--key", &file];
    for has_looked in [false, true] {
        if has_looked {
            scene.looks(&did);
        }
        scene
            .run(&change(&did, &args))
            .stopped(&["goes on top of that", "nothing was sent"]);
        assert_eq!(scene.operations(&did), 2);
        assert_eq!(scene.store("here.db").plc_rotation_keys().unwrap().len(), 1);
    }
    scene.run_saying(&change(&did, &args), "yes\n").done();
}

/// Somebody with a key below the server's signed something almost three days ago, too long to
/// have it undone and not long enough for the old key to be of no use.
#[test]
fn old_keys_that_can_still_act_are_not_said_to_be_of_no_use() {
    let (scene, did) = one("still-acts", &[1]);
    let below = |state: &mut plc::State| state.rotation_keys.push(did_key(5));
    scene.change(&did, &key(1), None, below).unwrap();
    let handle = |state: &mut plc::State| {
        state.also_known_as = vec!["at://d.example.com".to_owned()];
    };
    scene.change(&did, &key(5), None, handle).unwrap();
    scene.later(HOUR * 71 + HOUR / 2);
    let file = scene.key_file(1);
    let args = ["--new-keys", "--no-copy", "--yes", "--key", &file];
    let old = scene.store_key("here.db");
    let said = scene.run(&change(&did, &args)).done();
    assert_eq!(can_follow(&scene, &did, &old), [1]);
    assert!(!said.contains("can do nothing any more"), "{said}");
    says(&said, "until nobody named above can undo that");
    says(&said, "1. Restart the server");
}

/// While an account is begun or a door is open, the store's old key may be about to go into
/// a DID.
#[test]
fn no_new_key_for_the_store_while_the_old_one_is_being_given_out() {
    let (scene, did) = one("door", &[1]);
    let other = scene.account("other.db", "eve.example.org", "other.test", &[1]);
    let let_in = ["let-in", "here.db", &other, "--hostname", HOST];
    scene.run(&let_in).done();
    scene
        .run(&change(&did, &["--new-keys"]))
        .stopped(&["a door is open", "--close"]);
    assert_eq!(scene.store("here.db").plc_rotation_keys().unwrap().len(), 1);
    scene.run(&["let-in", "here.db", &other, "--close"]).done();
    scene.run(&change(&did, &["--new-keys"])).done();
}

#[test]
fn what_makes_no_sense_is_refused_before_anything_is_done() {
    let (scene, did) = one("sense", &[1]);
    for more in [
        &[][..],
        &["--send"],
        &["--new-keys", "--send", "--no-copy"],
        &["--close", "--handle", "a.test"],
        &["--forget"],
        &["--without-recovery-key"],
        &["--surprise"],
        &["another", "--close"],
    ] {
        scene.run(&change(&did, more)).stopped(&["usage:"]);
    }
    scene
        .run(&change(&did, &["--handle", "nothing"]))
        .stopped(&["is not a handle"]);
    scene
        .run(&change(&did, &["--drop-key", "nothing"]))
        .stopped(&["is not a did:key"]);
    scene
        .run(&change("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", &["--new-keys"]))
        .stopped(&["no account did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"]);
    let store = scene.store("here.db");
    store
        .create_account("did:web:ann.example", &key(4), now())
        .unwrap();
    drop(store);
    scene
        .run(&change("did:web:ann.example", &["--handle", "a.test"]))
        .stopped(&["has no operations", "publishing another document"]);
    let said = scene
        .run(&change("", &["--recovery-key", &did_key(1)]))
        .done();
    says(&said, "did:web:ann.example has no operations");
    let said = scene
        .run(&[
            "plc",
            "change",
            "here.db",
            "--new-keys",
            "--without-recovery-key",
        ])
        .done();
    says(&said, "docs/moving.md says how it gets others");
}

/// Whether it was this command that saw the new keys land, or the server, which says less:
/// what is to be done then is said to whoever runs it again.
#[test]
fn what_is_to_be_done_after_new_keys_is_said_wherever_they_were_seen_to_land() {
    let (scene, did) = one("told-later", &[1]);
    scene.run(&change("", &["--new-keys"])).done();
    scene.twist(|there, asked: &Asked| match asked.is_post() {
        true => How::DoesAndSays(Answer::json(502, "{}")),
        false if there.ledger().all().len() > 1 => How::Says(Answer::json(502, "{}")),
        false => How::Usual,
    });
    assert!(!scene.run(&change("", &["--new-keys", "--send"])).ok);
    scene.straight();
    scene.looks(&did);
    assert_eq!(scene.operations(&did), 2);
    let said = scene.run(&change("", &["--new-keys", "--send"])).done();
    says(&said, "nothing was sent");
    says(&said, "1. Restart the server");
    says(&said, "delete them");
}
