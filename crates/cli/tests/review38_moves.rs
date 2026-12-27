//! Review of the commands that move public posts and preferences: what one question that
//! fails comes to, and which preferences are where in the end. Each test failed before
//! preferences that cannot be seen were asked about, and those that a move brought were
//! told from those that are set here; but for the last three, of which one is a known limit.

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

use mover::*;
use review31_moving::Scene;
use serde_json::{Value as Json, json};
use solarpds_drisl::{Value, from_json};
use solarpds_store::{RecordWrite, Store};
use std::collections::BTreeMap;

const POSTS: &str = "app.bsky.feed.post";

fn drisl(value: &Json) -> Vec<u8> {
    let mut bytes = Vec::new();
    let value = from_json(value.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    bytes
}

/// Writes a post with an app at one of the servers, or another in its place.
fn post(store: &Store, did: &str, rkey: &str, text: &str) {
    let record = drisl(&json!({
        "$type": POSTS, "text": text, "createdAt": "2026-12-24T01:00:00.000Z",
    }));
    let (collection, record) = (POSTS, &record[..]);
    let one = if texts(store, did).contains_key(rkey) {
        RecordWrite::Update {
            collection,
            rkey,
            record,
        }
    } else {
        RecordWrite::Create {
            collection,
            rkey,
            record,
        }
    };
    store.write(did, &[one], now()).unwrap();
}

/// Deletes one.
fn delete(store: &Store, did: &str, rkey: &str) {
    let one = RecordWrite::Delete {
        collection: POSTS,
        rkey,
    };
    store.write(did, &[one], now()).unwrap();
}

/// What each post says that is in a store.
fn texts(store: &Store, did: &str) -> BTreeMap<String, String> {
    let account = store.account(did).unwrap().unwrap();
    let mut all = BTreeMap::new();
    store
        .list_records(
            &account,
            POSTS,
            None,
            false,
            usize::MAX,
            |rkey, _, bytes| {
                let post = Value::decode(bytes).unwrap();
                let Some(Value::Text(text)) = post.get("text") else {
                    panic!("a post with no text");
                };
                all.insert(rkey.to_owned(), text.clone());
                true
            },
        )
        .unwrap();
    all
}

impl Scene {
    fn there(&self) -> Store {
        self.other.store()
    }

    /// Out, and home again.
    fn there_and_back(&self) {
        self.leave(&[]).done();
        self.come_home();
    }

    fn come_home(&self) {
        self.copy().done();
        self.finish().done();
        assert_eq!(active(&self.here(), &self.did), Some(true));
        assert_eq!(active(&self.there(), &self.did), Some(false));
    }

    fn preferences(&self, store: &Store) -> Json {
        let account = store.account(&self.did).unwrap().unwrap();
        let Some(bytes) = store.preferences(&account).unwrap() else {
            return Json::Null;
        };
        let mut out = Vec::new();
        solarpds_drisl::to_json(&bytes, &mut out).unwrap();
        serde_json::from_slice(&out).unwrap()
    }

    fn prefer(&self, store: &Store, word: &str) -> Json {
        let account = store.account(&self.did).unwrap().unwrap();
        let list = json!([{"$type": "app.bsky.actor.defs#mutedWordsPref", "items": [
            {"value": word, "targets": ["content"]},
        ]}]);
        store.set_preferences(&account, &drisl(&list)).unwrap();
        list
    }
}

/// Two of these servers, one with an account.
fn two_of_these(name: &str) -> (common::TempDir, Directory, Pds, Pds, String) {
    let dir = common::TempDir::new(name);
    let directory = Directory::start();
    let one = Pds::start(&dir, "one", &directory);
    let two = Pds::start(&dir, "two", &directory);
    let did = make_account(&dir, "one.db", "mover.test", "one.test", &directory);
    (dir, directory, one, two, did)
}

/// Goes from the one to the other, by the `move-out` of the server that is left. To the
/// one that takes the account in that is a move with any program: nobody says where the
/// repo comes from.
fn goes(
    (dir, directory, did): (&common::TempDir, &Directory, &str),
    from: &str,
    to: &Pds,
    more: &[&str],
) -> Ran {
    let args = [
        "move-out",
        "--yes",
        from,
        did,
        "--to",
        &to.url,
        "--password",
        "p",
        "--plc",
        &directory.url,
    ];
    let args = [&args[..], more].concat();
    Ran::of(&solarpds(dir, &args).output().unwrap())
}

/// The word that is muted in a store.
fn muted(store: &Store, did: &str) -> String {
    let account = store.account(did).unwrap().unwrap();
    let mut out = Vec::new();
    solarpds_drisl::to_json(&store.preferences(&account).unwrap().unwrap(), &mut out).unwrap();
    let list: Json = serde_json::from_slice(&out).unwrap();
    let word = list[0]["items"][0]["value"].as_str();
    word.unwrap_or_default().to_owned()
}

/// Mutes a word, as an app does.
fn mutes(store: &Store, did: &str, word: &str) {
    let account = store.account(did).unwrap().unwrap();
    let list = json!([{"$type": "app.bsky.actor.defs#mutedWordsPref", "items": [
        {"value": word, "targets": ["content"]},
    ]}]);
    store.set_preferences(&account, &drisl(&list)).unwrap();
}

/// What the other server is asked for the preferences that it has.
const THEIRS: &str = "app.bsky.actor.getPreferences";
/// What it is asked to say which server it is.
const WHO: &str = "com.atproto.identity.getRecommendedDidCredentials";

fn busy() -> Reply {
    Reply::error(503, "ServiceUnavailable", "busy")
}

/// Has a server be busy whenever it is asked this, or the first few times.
fn is_busy(server: &Pds, nsid: &'static str, mut times: usize) {
    server.twist(move |req| {
        let is_busy = req.nsid == nsid && times != 0;
        times = times.saturating_sub(usize::from(is_busy));
        is_busy.then(busy)
    });
}

/// Runs a `move-in` to the first of these servers.
fn comes(
    (dir, directory, did): (&common::TempDir, &Directory, &str),
    from: &str,
    more: &[&str],
) -> Ran {
    let args = [
        "move-in",
        "one.db",
        "--from",
        from,
        "--handle",
        did,
        "--password",
        "p",
        "--hostname",
        "one.test",
        "--plc",
        &directory.url,
    ];
    let args = [&args[..], more].concat();
    Ran::of(&solarpds(dir, &args).output().unwrap())
}

const CODE: [&str; 2] = ["--token", "12345-ABCDE"];

// ── A question that fails ──

/// The account is only made there now, so there is nothing to ask about.
#[test]
fn preferences_go_to_a_new_account_though_it_cannot_be_seen_what_that_has() {
    for times in [1, usize::MAX] {
        let scene = Scene::going(&format!("r38-new-{times}"));
        let mine = scene.prefer(&scene.here(), "mine");
        is_busy(&scene.other, THEIRS, times);
        let ran = scene.leave(&[]).done();
        assert_eq!(scene.preferences(&scene.there()), mine, "{ran}");
        scene.other.straight();
        scene.come_home();
        assert_eq!(scene.preferences(&scene.here()), mine);
    }
}

/// Nor is there if that server gives out some that nobody has set.
#[test]
fn preferences_go_to_a_new_account_whatever_the_server_adds_to_them() {
    let scene = Scene::going("r38-adds");
    scene.prefer(&scene.here(), "mine");
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == THEIRS).then(|| {
            let mut is: Json = serde_json::from_slice(&other.answer(req).body).unwrap();
            let list = is["preferences"].as_array_mut().unwrap();
            list.push(json!({"$type": "app.bsky.actor.defs#adultContentPref", "enabled": false}));
            Reply::json(&is)
        })
    });
    let ran = scene.leave(&[]).done();
    assert_eq!(muted(&scene.there(), &scene.did), "mine", "{ran}");
}

/// It is asked again, and then the owner is, as if it had not failed.
#[test]
fn preferences_that_were_changed_at_both_are_asked_about_though_a_question_failed() {
    let scene = Scene::going("r38-both");
    scene.prefer(&scene.here(), "first");
    scene.there_and_back();
    scene.prefer(&scene.here(), "here");
    scene.prefer(&scene.there(), "there");
    is_busy(&scene.other, THEIRS, 1);
    let ran = scene
        .leave(&[])
        .stopped(&["--replace-preferences", "both have been changed"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{ran}");
}

/// Before anything is changed, and with the ways to go on.
#[test]
fn a_move_out_stops_if_it_cannot_be_seen_which_preferences_are_there() {
    for (flag, stays) in [
        ("--replace-preferences", "here"),
        ("--leave-preferences", "there"),
    ] {
        let scene = Scene::going(&format!("r38-unseen-{stays}"));
        scene.prefer(&scene.here(), "first");
        scene.there_and_back();
        scene.prefer(&scene.here(), "here");
        scene.prefer(&scene.there(), "there");
        is_busy(&scene.other, THEIRS, usize::MAX);
        let ran = scene.leave(&[]).stopped(&[
            "it is not known which preferences",
            "--replace-preferences",
            "--leave-preferences",
            "Nothing was changed",
        ]);
        assert_eq!(active(&scene.here(), &scene.did), Some(true), "{ran}");
        let ran = scene.leave(&[flag]).done();
        assert_eq!(muted(&scene.there(), &scene.did), stays, "{ran}");
    }
}

/// By then it was asked once with an answer. The move is not made, and the next run makes
/// it.
#[test]
fn a_move_out_stops_if_it_can_no_longer_be_seen_before_they_are_sent() {
    let scene = Scene::going("r38-later");
    scene.prefer(&scene.here(), "first");
    scene.there_and_back();
    scene.prefer(&scene.here(), "here");
    let mut was_asked = false;
    scene.other.twist(move |req| {
        let is_asked = req.nsid == THEIRS;
        let is_again = is_asked && was_asked;
        was_asked |= is_asked;
        is_again.then(busy)
    });
    let ran = scene
        .leave(&[])
        .stopped(&["it cannot be seen whether the preferences"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{ran}");
    scene.other.straight();
    scene.leave(&[]).done();
    assert_eq!(muted(&scene.there(), &scene.did), "here");
}

/// What the first run could not copy the second brings: those here are from before the
/// account was at the server that it comes from.
#[test]
fn preferences_that_the_first_run_could_not_copy_come_with_the_second() {
    let (dir, directory, one, two, did) = two_of_these("r38-first-run");
    let three = Pds::start(&dir, "three", &directory);
    let who = (&dir, &directory, did.as_str());
    mutes(&one.store(), &did, "oldest");
    goes(who, "one.db", &two, &[]).done();
    goes(who, "two.db", &three, &[]).done();
    mutes(&three.store(), &did, "newest");
    is_busy(&three, THEIRS, usize::MAX);
    let ran = comes(who, &three.url, &[]).done();
    assert!(ran.contains("the preferences were not copied"), "{ran}");
    assert_eq!(muted(&one.store(), &did), "oldest");
    three.straight();
    let ran = comes(who, &three.url, &CODE).done();
    assert_eq!(muted(&one.store(), &did), "newest", "{ran}");
}

/// The account comes home by an address that many servers go by, and the one question that
/// says which of them it is fails in the second run.
#[test]
fn preferences_that_were_changed_there_come_though_it_is_not_said_which_server_it_is() {
    let scene = Scene::going("r38-door");
    scene.prefer(&scene.here(), "first");
    scene.leave(&[]).done();
    let by = scene.other.url.replace("127.0.0.1", "localhost");
    let mut args = scene.in_args();
    args[3] = &by;
    scene.run(args.clone(), &[]).done();
    scene.prefer(&scene.there(), "second");
    let mut is_signed = false;
    scene.other.twist(move |req| {
        is_signed |= req.nsid == "com.atproto.identity.signPlcOperation";
        (is_signed && req.nsid == WHO).then(busy)
    });
    let ran = scene.run(args, &CODE).done();
    assert_eq!(muted(&scene.here(), &scene.did), "second", "{ran}");
}

/// Whoever finishes a move with the address of a server that the account was at before
/// the last one does not get the preferences from back then.
#[test]
fn preferences_of_an_earlier_server_do_not_take_the_place_of_later_ones() {
    let (dir, directory, one, two, did) = two_of_these("r38-earlier");
    let three = Pds::start(&dir, "three", &directory);
    let who = (&dir, &directory, did.as_str());
    mutes(&one.store(), &did, "oldest");
    goes(who, "one.db", &two, &[]).done();
    goes(who, "two.db", &three, &[]).done();
    mutes(&three.store(), &did, "newest");
    three.twist(|req| (req.nsid == WHO).then(|| Reply::error(501, "MethodNotImplemented", "no")));
    let by = three.url.replace("127.0.0.1", "localhost");
    comes(who, &by, &[]).done();
    assert_eq!(muted(&one.store(), &did), "newest");
    // The directory takes the operation, and gives no answer after that.
    let at = directory.clone();
    let mut gone = false;
    directory.twist(move |req| {
        if req.method == "POST" {
            let did = req.nsid.trim_start_matches('/').to_owned();
            at.take(&did, from_json(&req.body).unwrap());
            gone = true;
        }
        gone.then(|| Reply::error(504, "GatewayTimeout", "it took too long"))
    });
    assert!(!comes(who, &by, &CODE).ok);
    directory.straight();
    let ran = comes(who, &two.url, &CODE);
    assert!(ran.said.contains("for the server that"), "{}", ran.said);
    assert_eq!(muted(&one.store(), &did), "newest", "{}", ran.said);
}

// ── Which are where ──

/// An app that is signed in here may set some before the account is active. The account
/// was in use at the other server until then, and both are the owner's.
#[test]
fn preferences_that_are_set_here_before_the_code_has_come_stay() {
    for there_too in [false, true] {
        let scene = Scene::going(&format!("r38-set-here-{there_too}"));
        scene.prefer(&scene.here(), "first");
        scene.leave(&[]).done();
        scene.copy().done();
        scene.prefer(&scene.here(), "here since");
        if there_too {
            scene.prefer(&scene.there(), "there since");
        }
        let ran = scene.finish().done();
        assert_eq!(muted(&scene.here(), &scene.did), "here since", "{ran}");
        // That the others do not come is said.
        assert_eq!(
            ran.contains("they were changed here as well"),
            there_too,
            "{ran}"
        );
    }
}

/// Whoever sets preferences only where the account is, and goes back and forth with
/// this program between here and two others, is asked nothing and has what was set last.
#[test]
fn preferences_that_are_only_set_where_the_account_is_are_never_asked_about() {
    for seed in 1..=12u64 {
        let mut dice = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut of = |sides: u64| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice >> 11) % sides
        };
        let dir = common::TempDir::new(&format!("r38-history-{seed}"));
        let directory = Directory::start();
        let here = Pds::start(&dir, "here", &directory);
        let others = ["one", "two"].map(|name| Pds::start(&dir, name, &directory));
        let did = make_account(&dir, "here.db", "mover.test", "here.test", &directory);
        let mut told = Vec::new();
        let (mut at, mut last) = (2, None);
        for step in 0..30 {
            let store = if at == 2 {
                here.store()
            } else {
                others[at].store()
            };
            match of(5) {
                0 | 1 => {
                    // Few words, so that what was once comes again.
                    let word = format!("w{}", of(3));
                    mutes(&store, &did, &word);
                    told.push(format!("{step}: at {at} {word}"));
                    last = Some(word);
                }
                2 => {
                    let account = store.account(&did).unwrap().unwrap();
                    store.set_preferences(&account, &drisl(&json!([]))).unwrap();
                    told.push(format!("{step}: at {at} none"));
                    last = None;
                }
                _ if at == 2 => {
                    let to = usize::try_from(of(2)).unwrap();
                    let ran = goes((&dir, &directory, &did), "here.db", &others[to], &[]);
                    told.push(format!("{step}: to {to}\n{}", ran.said));
                    assert!(ran.ok, "seed {seed}\n{}", told.join("\n"));
                    at = to;
                }
                _ => {
                    let args = [
                        "move-in",
                        "here.db",
                        "--from",
                        &others[at].url,
                        "--handle",
                        &did,
                        "--password",
                        "p",
                        "--hostname",
                        "here.test",
                        "--plc",
                        &directory.url,
                    ];
                    let ran = Ran::of(&solarpds(&dir, &args).output().unwrap());
                    assert!(ran.ok, "seed {seed}\n{}\n{}", told.join("\n"), ran.said);
                    if of(2) == 0 {
                        let word = format!("w{}", of(3));
                        mutes(&store, &did, &word);
                        told.push(format!("{step}: between at {at} {word}"));
                        last = Some(word);
                    }
                    let args = [&args[..], &["--token", "12345-ABCDE"]].concat();
                    let ran = Ran::of(&solarpds(&dir, &args).output().unwrap());
                    assert!(ran.ok, "seed {seed}\n{}\n{}", told.join("\n"), ran.said);
                    told.push(format!("{step}: home from {at}"));
                    at = 2;
                }
            }
            let store = if at == 2 {
                here.store()
            } else {
                others[at].store()
            };
            let account = store.account(&did).unwrap().unwrap();
            let is = store.preferences(&account).unwrap();
            let is = is.and_then(|bytes| {
                let mut out = Vec::new();
                solarpds_drisl::to_json(&bytes, &mut out).unwrap();
                let list: Json = serde_json::from_slice(&out).unwrap();
                list[0]["items"][0]["value"].as_str().map(str::to_owned)
            });
            assert_eq!(is, last, "seed {seed}\n{}", told.join("\n"));
        }
    }
}

// ── Posts ──

/// An account that had nothing in it was at the other server, and that is known.
#[test]
fn what_was_only_ever_here_is_named_though_nothing_was_there_when_it_left() {
    let scene = Scene::going("r38-empty");
    scene.leave(&[]).done();
    while_active(&scene.here(), &scene.did, || {
        post(&scene.here(), &scene.did, "alone", "written here");
    });
    post(&scene.there(), &scene.did, "there", "later");
    scene.copy().stopped(&["post/alone", "--replace-posts"]);
    assert!(texts(&scene.here(), &scene.did).contains_key("alone"));
}

/// The first move there fails on the way, and is made again. Nothing was ever there, so
/// nothing can have been deleted there.
#[test]
fn a_first_move_that_is_made_again_names_nothing() {
    let scene = Scene::going("r38-again");
    for key in ["a", "b", "c"] {
        post(&scene.here(), &scene.did, key, "from home");
    }
    is_busy(&scene.other, "com.atproto.repo.importRepo", 1);
    assert!(!scene.leave(&[]).ok);
    let ran = scene.leave(&[]).done();
    assert!(!ran.contains("deleted there"), "{ran}");
}

/// The repo arrives, and the question where it stands there fails. What is changed there
/// later was sent from here all the same, and is nothing to stop for.
#[test]
fn what_was_sent_is_known_to_have_arrived_though_the_next_question_failed() {
    let scene = Scene::going("r38-arrived");
    post(&scene.here(), &scene.did, "bio", "first words");
    let mut has_arrived = false;
    scene.other.twist(move |req| {
        let asks = req.nsid == "com.atproto.sync.getLatestCommit";
        let is_first = has_arrived && asks;
        has_arrived = (has_arrived && !asks) || req.nsid == "com.atproto.repo.importRepo";
        is_first.then(busy)
    });
    scene.leave(&[]).done();
    scene.other.straight();
    post(&scene.there(), &scene.did, "bio", "better words");
    scene.come_home();
    let has = texts(&scene.here(), &scene.did);
    assert_eq!(has.get("bio").map(String::as_str), Some("better words"));
}

/// The store here is put back to a copy from before the account left. What was changed at
/// the other server since is named, and not said to have been only here: it cannot be
/// known here.
#[test]
fn a_store_that_was_put_back_says_no_more_than_it_knows() {
    let scene = Scene::going("r38-put-back");
    post(&scene.here(), &scene.did, "home", "from home");
    scene.there_and_back();
    post(&scene.here(), &scene.did, "bio", "first words");
    let (db, copy) = (scene.dir.file("here.db"), scene.dir.file("copy.db"));
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    scene.leave(&[]).done();
    post(&scene.there(), &scene.did, "bio", "better words");
    for more in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(scene.dir.file(&format!("here.db{more}")));
    }
    // Into the file that is there, which is private as a store has to be.
    std::fs::write(&db, std::fs::read(&copy).unwrap()).unwrap();
    scene
        .run(vec!["deactivate", "here.db", &scene.did], &[])
        .done();
    let ran = scene
        .copy()
        .stopped(&["post/bio", "are not known to have been there"]);
    assert!(!ran.contains("were only ever here,"), "{ran}");
}

/// What is said to be done about it can be done, and is asked about once.
#[test]
fn what_is_said_to_do_about_what_was_only_ever_here_can_be_done() {
    let scene = Scene::going("r38-advice");
    post(&scene.here(), &scene.did, "home", "from home");
    scene.leave(&[]).done();
    while_active(&scene.here(), &scene.did, || {
        post(&scene.here(), &scene.did, "alone", "written here");
    });
    post(&scene.there(), &scene.did, "there", "later");
    assert!(!scene.copy().ok);
    scene
        .run(vec!["export", "here.db", &scene.did, "file.car"], &[])
        .done();
    scene.run(scene.in_args(), &["--replace-posts"]).done();
    // Written there once more: the next first run asks nothing.
    post(&scene.there(), &scene.did, "there", "later still");
    assert!(!scene.finish().ok);
    scene.come_home();
}

/// All that is here arrived at the second server, and the account comes home from a third one,
/// which has less. The second may be gone, and what is here is the last of it then. So it is
/// asked first, also of whoever only deleted something at the third.
#[test]
fn what_a_second_server_had_is_not_given_up_for_what_a_third_has() {
    let (dir, directory, one, two, did) = two_of_these("r38-third");
    let three = Pds::start(&dir, "three", &directory);
    let who = (&dir, &directory, did.as_str());
    for key in ["kept", "last"] {
        post(&one.store(), &did, key, "written at one");
    }
    goes(who, "one.db", &two, &[]).done();
    goes(who, "two.db", &three, &[]).done();
    delete(&three.store(), &did, "last");
    let ran = comes(who, &three.url, &[]).stopped(&["post/last", "are not known to have been"]);
    assert!(!ran.contains("post/kept"), "{ran}");
    assert!(texts(&one.store(), &did).contains_key("last"));
    comes(who, &three.url, &["--replace-posts"]).done();
    comes(who, &three.url, &CODE).done();
    assert!(!texts(&one.store(), &did).contains_key("last"));
}

/// Whoever only went there and comes back is asked nothing, also if the old server is asked at
/// another address than the DID names, as one in the same house. That it is the same one is told
/// by what it would have the DID say. A Solar PDS says no names in that.
#[test]
fn a_server_at_another_address_that_says_no_names_is_known_all_the_same() {
    let (dir, directory, one, two, did) = two_of_these("r38-no-names");
    let who = (&dir, &directory, did.as_str());
    for key in ["kept", "last"] {
        post(&one.store(), &did, key, "written at one");
    }
    goes(who, "one.db", &two, &[]).done();
    delete(&two.store(), &did, "last");
    let as_it_is = two.clone();
    two.twist(move |req| {
        (req.nsid == WHO).then(|| {
            let answer = as_it_is.answer(req);
            let mut is: Json = serde_json::from_slice(&answer.body).unwrap();
            is.as_object_mut().unwrap().remove("alsoKnownAs").unwrap();
            Reply::json(&is)
        })
    });
    let near = two.url.replace("127.0.0.1", "localhost");
    comes(who, &near, &[]).done();
    comes(who, &near, &CODE).done();
    let has = texts(&one.store(), &did);
    assert!(has.contains_key("kept") && !has.contains_key("last"));
}

/// A known limit, which `docs/identity.md` names. The account goes on from there to a third
/// server by another program and comes home from that, with a post that this server never
/// knew to be at the second. That it was deleted at the second since is not told.
#[test]
fn what_was_deleted_at_a_server_after_the_account_went_on_from_there_is_public_there_again() {
    let (dir, directory, one, two, did) = two_of_these("r38-went-on");
    let three = Pds::start(&dir, "three", &directory);
    let who = (&dir, &directory, did.as_str());
    post(&one.store(), &did, "kept", "written at one");
    goes(who, "one.db", &two, &[]).done();
    post(&two.store(), &did, "regret", "written at two");
    goes(who, "two.db", &three, &[]).done();
    comes(who, &three.url, &[]).done();
    comes(who, &three.url, &CODE).done();
    while_active(&two.store(), &did, || delete(&two.store(), &did, "regret"));
    let ran = goes(who, "one.db", &two, &[]).done();
    assert!(!ran.contains("post/regret"), "{ran}");
    assert!(texts(&two.store(), &did).contains_key("regret"));
}
