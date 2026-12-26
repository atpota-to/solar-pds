//! Review of the commands that move public posts and preferences: what the note of
//! another server says after each order of events. Each test failed before what is
//! kept of another server was a mark of each record.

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
use solarpds_drisl::{Cid, Value, from_json};
use solarpds_repo::CarReader;
use solarpds_store::{RecordWrite, Store};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const POSTS: &str = "app.bsky.feed.post";

fn drisl(value: &Json) -> Vec<u8> {
    let mut bytes = Vec::new();
    let value = from_json(value.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    bytes
}

/// A public post, with these pictures.
fn a_post(text: &str, pictures: &[&[u8]]) -> Vec<u8> {
    let images: Vec<Json> = pictures
        .iter()
        .map(|bytes| {
            json!({"alt": "", "image": {
                "$type": "blob", "ref": {"$link": Cid::of_raw(bytes).to_string()},
                "mimeType": "image/png", "size": bytes.len(),
            }})
        })
        .collect();
    let mut post = json!({
        "$type": POSTS, "text": text, "createdAt": "2026-12-24T01:00:00.000Z",
    });
    if !images.is_empty() {
        post["embed"] = json!({"$type": "app.bsky.embed.images", "images": images});
    }
    drisl(&post)
}

/// Writes a post with an app at one of the servers, or another in its place.
fn post(store: &Store, did: &str, rkey: &str, text: &str, pictures: &[&[u8]]) {
    let account = store.account(did).unwrap().unwrap();
    for picture in pictures {
        store
            .upload_blob(&account, &mut &picture[..], "image/png", now())
            .unwrap();
    }
    let (collection, record) = (POSTS, a_post(text, pictures));
    let one = match texts(store, did).contains_key(rkey) {
        true => RecordWrite::Update {
            collection,
            rkey,
            record: &record,
        },
        false => RecordWrite::Create {
            collection,
            rkey,
            record: &record,
        },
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

fn said(all: &[(&str, &str)]) -> BTreeMap<String, String> {
    let own = |(key, text): &(&str, &str)| ((*key).to_owned(), (*text).to_owned());
    all.iter().map(own).collect()
}

impl Scene {
    fn there(&self) -> Store {
        self.other.store()
    }

    /// Does something at the other server while the account is active there, as it is
    /// until it hears that the account has left.
    fn meanwhile(&self, what: impl FnOnce(&Store)) {
        let store = self.there();
        while_active(&store, &self.did, || what(&store));
    }

    /// It is as after moves by a program from before anything was kept of them.
    fn never_kept(&self) {
        let store = rusqlite::Connection::open(self.dir.file("here.db")).unwrap();
        store.execute_batch("DROP TABLE elsewhere").unwrap();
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

    /// Runs `bring-posts`.
    fn bring(&self, more: &[&str]) -> Ran {
        let args = vec![
            "bring-posts",
            "here.db",
            &self.did,
            "--from",
            &self.other.url,
            "--password",
            "the-password",
        ];
        self.run(args, more)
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

/// Whoever deletes here what `bring-posts` fetched has it posted again by the next one.
#[test]
fn what_was_fetched_and_then_deleted_here_is_not_posted_again() {
    let scene = Scene::going("r-fetched-deleted");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    scene.meanwhile(|there| post(there, &scene.did, "unwanted", "written there", &[]));
    println!("{}", scene.bring(&[]).done());
    delete(&scene.here(), &scene.did, "unwanted");
    scene.meanwhile(|there| post(there, &scene.did, "later", "and later", &[]));
    scene.leave(&[]).stopped(&["app.bsky.feed.post/later"]);
    scene.bring(&[]);
    let has = texts(&scene.here(), &scene.did);
    assert!(
        !has.contains_key("unwanted"),
        "deleted here, and posted again by bring-posts: {has:?}"
    );
}

/// The same with nothing more written there: a move-out that never arrived is enough.
#[test]
fn after_a_move_that_did_not_arrive_nothing_is_asked_that_was_settled() {
    let scene = Scene::going("r-settled");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    scene.meanwhile(|there| post(there, &scene.did, "unwanted", "written there", &[]));
    scene.bring(&[]).done();
    delete(&scene.here(), &scene.did, "unwanted");
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.repo.importRepo")
            .then(|| Reply::error(503, "ServiceUnavailable", "down"))
    });
    scene.other.straight();
    let ran = scene.leave(&[]);
    assert!(ran.ok, "asked for what was settled: {}", ran.said);
}

/// The repo arrives and the answer is lost; the owner goes on here; the next one does
/// not arrive. The third is asked about posts that were written here alone.
#[test]
fn a_lost_answer_and_then_one_that_did_not_arrive() {
    let scene = Scene::going("r-lost-then-not");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    for key in ["gone", "changed"] {
        post(&scene.here(), &scene.did, key, "written here", &[]);
    }
    let other = scene.other.clone();
    let times = Arc::new(AtomicUsize::new(0));
    let had = times.clone();
    scene.other.twist(move |req| {
        if req.nsid != "com.atproto.repo.importRepo" {
            return None;
        }
        match had.fetch_add(1, Ordering::SeqCst) {
            0 => {
                assert_eq!(other.answer(req).status, 200);
                Some(Reply::error(504, "GatewayTimeout", "it took too long"))
            }
            1 => Some(Reply::error(503, "ServiceUnavailable", "down")),
            _ => None,
        }
    });
    assert!(!scene.leave(&[]).ok);
    delete(&scene.here(), &scene.did, "gone");
    post(&scene.here(), &scene.did, "changed", "changed here", &[]);
    let ran = scene.leave(&[]);
    assert!(!ran.ok);
    assert!(
        !ran.said.contains("app.bsky"),
        "the second knows: {}",
        ran.said
    );
    let ran = scene.leave(&[]);
    assert!(ran.ok, "nothing was ever written there: {}", ran.said);
}

/// `--leave-preferences` leaves them.
#[test]
fn leave_preferences_leaves_them() {
    let scene = Scene::going("r-leave-preferences");
    let first = scene.prefer(&scene.here(), "first");
    scene.there_and_back();
    scene.prefer(&scene.here(), "here");
    let ran = scene.leave(&["--leave-preferences"]).done();
    println!("{ran}");
    assert_eq!(
        scene.preferences(&scene.there()),
        first,
        "--leave-preferences was given, and they were replaced:\n{ran}"
    );
}

/// Where nothing is known, `move-out` says of what is only here that it may have been
/// deleted there. Whoever runs `bring-posts` first never hears it.
#[test]
fn bring_posts_says_what_may_have_been_deleted_there() {
    let scene = Scene::going("r-may-be-deleted");
    for key in ["one", "two"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    scene.meanwhile(|there| delete(there, &scene.did, "two"));
    scene.never_kept();
    let brought = scene.bring(&[]).done();
    let left = scene.leave(&[]).done();
    assert!(
        !texts(&scene.there(), &scene.did).contains_key("two") || {
            let word = "not known whether they were written here or deleted there";
            brought.contains(word) || left.contains(word)
        },
        "a post that was deleted there is public there again, and nobody said so"
    );
}

/// Two of these servers, and the owner goes from each with `move-out`, writing only
/// where the account is.
#[test]
fn between_two_of_these_whoever_writes_where_they_are_is_asked_nothing() {
    let dir = common::TempDir::new("r-two-of-these");
    let directory = Directory::start();
    let one = Pds::start(&dir, "one", &directory);
    let two = Pds::start(&dir, "two", &directory);
    let did = make_account(&dir, "one.db", "mover.test", "one.test", &directory);
    let go = |from: &str, to: &Pds| {
        let args = [
            "move-out",
            "--yes",
            from,
            &did,
            "--to",
            &to.url,
            "--password",
            "p",
            "--plc",
            &directory.url,
        ];
        Ran::of(&solarpds(&dir, &args).output().unwrap())
    };
    for key in ["kept", "gone-at-two"] {
        post(&one.store(), &did, key, "written at one", &[]);
    }
    go("one.db", &two).done();
    post(&two.store(), &did, "gone-at-one", "written at two", &[]);
    delete(&two.store(), &did, "gone-at-two");
    let ran = go("two.db", &one);
    let first = ran.ok;
    if !first {
        let args = [
            "move-out",
            "--yes",
            "two.db",
            &did,
            "--to",
            &one.url,
            "--password",
            "p",
            "--plc",
            &directory.url,
            "--replace-posts",
        ];
        Ran::of(&solarpds(&dir, &args).output().unwrap()).done();
    }
    delete(&one.store(), &did, "gone-at-one");
    let ran = go("one.db", &two);
    let second = ran.ok;
    if !second {
        let args = [
            "bring-posts",
            "one.db",
            &did,
            "--from",
            &two.url,
            "--password",
            "p",
        ];
        let _ = Ran::of(&solarpds(&dir, &args).output().unwrap());
        println!("one has: {:?}", texts(&one.store(), &did));
    }
    assert!(
        first && second,
        "asked: first {}, second {}",
        !first,
        !second
    );
}

/// The other server was put back to a copy from before a change, and an app writes there.
#[test]
fn a_server_put_back_to_a_copy_does_not_bring_back_what_was_changed_since() {
    let scene = Scene::going("r-put-back");
    post(&scene.here(), &scene.did, "bio", "first words", &[]);
    scene.leave(&[]).done();
    scene.come_home();
    // Its copy is of this moment.
    let copy = scene.dir.file("copy.db");
    let at = rusqlite::Connection::open(&scene.other.db).unwrap();
    at.execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    drop(at);
    post(&scene.here(), &scene.did, "bio", "better words", &[]);
    scene.there_and_back();
    for more in ["-wal", "-shm"] {
        let mut name = scene.other.db.clone().into_os_string();
        name.push(more);
        let _ = std::fs::remove_file(name);
    }
    std::fs::copy(&copy, &scene.other.db).unwrap();
    std::fs::set_permissions(
        &scene.other.db,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(
        texts(&scene.there(), &scene.did),
        said(&[("bio", "first words")])
    );
    scene.meanwhile(|there| post(there, &scene.did, "there", "written there", &[]));
    scene.bring(&[]);
    assert_eq!(
        texts(&scene.here(), &scene.did)["bio"],
        "better words",
        "older words have taken the place of newer ones"
    );
}

/// One thing is left for the owner to see to, and what was fetched is seen to as well.
#[test]
fn whoever_does_as_bring_posts_says_gets_on() {
    let scene = Scene::going("r-as-told");
    for key in ["home", "gone"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    scene.meanwhile(|there| {
        delete(there, &scene.did, "gone");
        post(there, &scene.did, "there", "written there", &[]);
        post(there, &scene.did, "unwanted", "written there too", &[]);
    });
    println!("{}", scene.bring(&[]).stopped(&["app.bsky.feed.post/gone"]));
    // As it says; and of what came the owner changes one and deletes one.
    delete(&scene.here(), &scene.did, "gone");
    delete(&scene.here(), &scene.did, "unwanted");
    post(&scene.here(), &scene.did, "there", "put better here", &[]);
    let ran = scene.leave(&[]);
    assert!(ran.ok, "{}", ran.said);
}

/// The one request that says what is new there fails, as a server that is busy does.
#[test]
fn a_server_that_is_busy_is_not_one_that_does_not_know() {
    let scene = Scene::going("r-busy");
    for key in ["kept", "gone"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    delete(&scene.here(), &scene.did, "gone");
    scene.meanwhile(|there| post(there, &scene.did, "there", "written there", &[]));
    let mut had = false;
    scene.other.twist(move |req| {
        let first = req.nsid == "com.atproto.sync.getRepo" && !had;
        had |= first;
        first.then(|| Reply::error(503, "ServiceUnavailable", "busy"))
    });
    let ran = scene.leave(&[]);
    assert!(
        !ran.said.contains("post/gone"),
        "nothing is known of it for one 503: {}",
        ran.said
    );
}

/// A server that gives the whole repo for `since`, and all that both had has been
/// deleted or changed here.
#[test]
fn a_server_that_gives_all_is_seen_through_also_if_nothing_is_the_same() {
    let scene = Scene::going("r-gave-all");
    post(&scene.here(), &scene.did, "gone", "from home", &[]);
    scene.there_and_back();
    delete(&scene.here(), &scene.did, "gone");
    scene.meanwhile(|there| post(there, &scene.did, "there", "written there", &[]));
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.sync.getRepo").then(|| {
            let mut all = req.clone();
            all.query.remove("since");
            other.answer(&all)
        })
    });
    scene.bring(&[]);
    let has = texts(&scene.here(), &scene.did);
    assert!(
        !has.contains_key("gone"),
        "deleted here, and back without --all: {has:?}"
    );
}

/// Both had the same preferences when a move was tried that did not go through.
#[test]
fn preferences_that_were_seen_to_be_the_same_are_known_to_be() {
    let scene = Scene::going("r-same-preferences");
    scene.prefer(&scene.here(), "first");
    scene.there_and_back();
    scene.never_kept();
    // It refuses the move, and takes what is sent to have it never come after all.
    let mut first = true;
    scene.directory.twist(move |req| {
        let is_it = req.method == "POST" && std::mem::take(&mut first);
        is_it.then(|| Reply::error(400, "InvalidRequest", "no"))
    });
    assert!(!scene.leave(&[]).ok);
    scene.directory.straight();
    scene.prefer(&scene.here(), "here");
    let ran = scene.leave(&[]);
    assert!(ran.ok, "{}", ran.said);
}

/// All that was written there has been fetched, and seen to here. Then one request of a
/// move out fails, done or not done, the owner goes on here, and moves again. Which
/// requests have the second be asked about what is settled?
#[test]
fn after_trouble_at_any_request_the_next_move_goes() {
    let mut asked = Vec::new();
    for done in [false, true] {
        for at in 0.. {
            let scene = Scene::going(&format!("r-every-{done}-{at}"));
            for key in ["home", "old"] {
                post(&scene.here(), &scene.did, key, "from home", &[]);
            }
            scene.prefer(&scene.here(), "first");
            scene.there_and_back();
            scene.meanwhile(|there| {
                post(there, &scene.did, "there", "written there", &[]);
                post(there, &scene.did, "unwanted", "written there too", &[]);
            });
            scene.bring(&[]).done();
            delete(&scene.here(), &scene.did, "unwanted");
            post(&scene.here(), &scene.did, "there", "put better", &[]);
            scene.prefer(&scene.here(), "second");
            let other = scene.other.clone();
            let failed = Arc::new(std::sync::Mutex::new(None));
            let (which, mut left) = (failed.clone(), at);
            scene.other.twist(move |req| {
                if which.lock().unwrap().is_some() || left != 0 {
                    left = i32::max(left - 1, 0);
                    return None;
                }
                *which.lock().unwrap() = Some(req.nsid.clone());
                if done {
                    other.answer(req);
                }
                Some(Reply::error(504, "GatewayTimeout", "it took too long"))
            });
            let first = scene.leave(&[]);
            scene.other.straight();
            let Some(nsid) = failed.lock().unwrap().clone() else {
                break;
            };
            if first.ok || active(&scene.here(), &scene.did) != Some(true) {
                println!("{at} {done} {nsid}: went, or is on its way");
                continue;
            }
            delete(&scene.here(), &scene.did, "old");
            scene.prefer(&scene.here(), "third");
            let ran = scene.leave(&[]);
            println!(
                "{at} {done} {nsid}: {}",
                if ran.ok { "goes" } else { "ASKS" }
            );
            if !ran.ok {
                println!("{}", ran.said);
                asked.push((at, done, nsid));
            }
        }
    }
    assert!(asked.is_empty(), "{asked:?}");
}

/// An app that is still signed in at the other server likes something there. That is
/// fetched here, and then taken back there with the same app, before the server hears
/// that the account has left. A move there put it up again, and said nothing.
#[test]
fn what_was_fetched_and_then_deleted_there_is_named_as_well() {
    let scene = Scene::going("review36-deleted-there");
    post(&scene.here(), &scene.did, "kept", "from home", &[]);
    scene.there_and_back();
    scene.meanwhile(|there| post(there, &scene.did, "rash", "written there", &[]));
    says(&scene.bring(&[]).done(), "1 records were brought here");
    scene.meanwhile(|there| delete(there, &scene.did, "rash"));
    let ran = scene.leave(&[]);
    assert!(
        !texts(&scene.there(), &scene.did).contains_key("rash"),
        "what its owner deleted there is public there again, and all that was said is:\n{}",
        ran.said
    );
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

/// An account that was at a server before goes there again and comes home by another
/// program. What an app deletes there after that is not public again without a word.
#[test]
fn deleted_there_after_coming_home_with_another_program() {
    let (dir, directory, one, two, did) = two_of_these("r36-tool-home");
    let who = (&dir, &directory, did.as_str());
    post(&one.store(), &did, "kept", "written at one", &[]);
    goes(who, "one.db", &two, &[]).done();
    post(&two.store(), &did, "regret", "written at two", &[]);
    goes(who, "two.db", &one, &[]).done();
    while_active(&two.store(), &did, || {
        delete(&two.store(), &did, "regret");
    });
    let ran = goes(who, "one.db", &two, &[]).done();
    assert!(
        ran.contains("post/regret") && ran.contains("deleted there"),
        "{ran}"
    );
}

/// The same with this program alone, by an address that many servers go by, where the one
/// request that says which of them it is fails once.
#[test]
fn deleted_there_after_it_was_not_said_which_server_it_was() {
    let scene = Scene::going("r36-one-503");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    scene.leave(&[]).done();
    post(&scene.there(), &scene.did, "regret", "written there", &[]);
    let by = scene.other.url.replace("127.0.0.1", "localhost");
    let mut args = scene.in_args();
    args[3] = &by;
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.identity.getRecommendedDidCredentials")
            .then(|| Reply::error(503, "ServiceUnavailable", "busy"))
    });
    scene.run(args.clone(), &[]);
    scene.other.straight();
    scene.run(args, &["--token", "12345-ABCDE"]).done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    scene.meanwhile(|there| delete(there, &scene.did, "regret"));
    let ran = scene.leave(&[]).done();
    assert!(
        ran.contains("post/regret") && ran.contains("deleted there"),
        "{ran}"
    );
}

/// Preferences that were changed only where the account was are nothing to ask about,
/// whichever program took it there; and what was set last is what stays.
#[test]
fn preferences_that_were_changed_only_where_the_account_was() {
    // What is set at home at last: something new, or what it was at first.
    for last in ["third", "first"] {
        let (dir, directory, one, two, did) = two_of_these(&format!("r36-muted-{last}"));
        let who = (&dir, &directory, did.as_str());
        mutes(&one.store(), &did, "first");
        goes(who, "one.db", &two, &[]).done();
        mutes(&two.store(), &did, "second");
        // It is asked here: this server does not know what the other had.
        goes(who, "two.db", &one, &["--replace-preferences"]).done();
        assert_eq!(muted(&one.store(), &did), "second");
        mutes(&one.store(), &did, last);
        let ran = goes(who, "one.db", &two, &[]).done();
        assert_eq!(muted(&two.store(), &did), last, "{ran}");
    }
}

/// The account is in use at the old server until the code has come and is used.
#[test]
fn preferences_that_were_changed_while_the_code_was_on_its_way_come_along() {
    let scene = Scene::going("r36-code");
    scene.prefer(&scene.here(), "first");
    scene.leave(&[]).done();
    scene.copy().done();
    scene.prefer(&scene.there(), "second");
    scene.finish().done();
    assert_eq!(muted(&scene.here(), &scene.did), "second");
    // Both have the same, and that is known.
    scene.prefer(&scene.here(), "third");
    scene.leave(&[]).done();
    assert_eq!(muted(&scene.there(), &scene.did), "third");
}

/// Preferences that were all deleted there were changed there.
#[test]
fn preferences_that_were_emptied_there_are_not_filled_again() {
    let scene = Scene::going("r36-emptied");
    scene.prefer(&scene.here(), "first");
    scene.there_and_back();
    let there = scene.there();
    let account = there.account(&scene.did).unwrap().unwrap();
    there.set_preferences(&account, &drisl(&json!([]))).unwrap();
    let said = scene.leave(&[]).done();
    assert!(said.contains("were changed there since"), "{said}");
    assert_eq!(scene.preferences(&scene.there()), json!([]));
}

/// Something was written here while the directory named the other server, as by an app
/// after the store was put back to a copy. What is there was written later.
#[test]
fn what_was_only_ever_here_is_not_replaced_by_what_is_there() {
    let scene = Scene::going("r36-only-here");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.leave(&[]).done();
    while_active(&scene.here(), &scene.did, || {
        post(&scene.here(), &scene.did, "alone", "written here", &[]);
    });
    post(&scene.there(), &scene.did, "there", "later", &[]);
    let ran = scene.copy();
    assert!(!ran.ok && ran.said.contains("post/alone"), "{}", ran.said);
    assert!(!ran.said.contains("post/home"), "{}", ran.said);
    assert!(texts(&scene.here(), &scene.did).contains_key("alone"));
    // Nor is it if the look at what is there is cut off.
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.sync.getRepo")
            .then(|| Reply::error(502, "BadGateway", "no answer"))
    });
    let ran = scene.copy();
    scene.other.straight();
    assert!(
        !ran.ok && ran.said.contains("--replace-posts goes on"),
        "{}",
        ran.said
    );
    assert!(texts(&scene.here(), &scene.did).contains_key("alone"));
    scene.run(scene.in_args(), &["--replace-posts"]).done();
    let all = said(&[("home", "from home"), ("there", "later")]);
    assert_eq!(texts(&scene.here(), &scene.did), all);
}

/// Nothing is asked where all that is not there any more, or not as it is here, has been
/// there.
#[test]
fn what_was_changed_and_deleted_there_comes_home_unasked() {
    let scene = Scene::going("r36-home-again");
    for key in ["one", "two", "three"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.leave(&[]).done();
    post(&scene.there(), &scene.did, "one", "another", &[]);
    delete(&scene.there(), &scene.did, "two");
    scene.come_home();
    let all = said(&[("one", "another"), ("three", "from home")]);
    assert_eq!(texts(&scene.here(), &scene.did), all);
}

/// A post that is set back there to what it once was here was changed there: what is known
/// of it is what that server had when both had the same.
#[test]
fn what_was_set_back_there_to_something_older_is_told() {
    let scene = Scene::coming("r36-set-back");
    post(&scene.there(), &scene.did, "self", "older", &[]);
    scene.come_home();
    // The repo from there takes the place of the one here once.
    scene.leave(&[]).done();
    post(&scene.there(), &scene.did, "other", "there", &[]);
    scene.come_home();
    post(&scene.here(), &scene.did, "self", "newer", &[]);
    scene.there_and_back();
    scene.meanwhile(|there| post(there, &scene.did, "self", "older", &[]));
    let ran = scene.leave(&[]);
    assert!(!ran.ok && ran.said.contains("post/self"), "{}", ran.said);
    scene.bring(&[]).done();
    assert_eq!(texts(&scene.here(), &scene.did)["self"], "older");
}

/// What is said of records that are only here can be done, whether or not the move goes on.
#[test]
fn what_is_only_here_is_named_with_what_can_be_done() {
    let scene = Scene::going("r36-advice");
    for key in ["one", "two"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    post(&scene.here(), &scene.did, "new", "since", &[]);
    scene.meanwhile(|there| delete(there, &scene.did, "two"));
    scene.never_kept();
    let left = scene.leave(&[]).done();
    for words in ["post/new", "post/two", "after it"] {
        assert!(left.contains(words), "{words}: {left}");
    }
}

/// The other server has lost what one of its records says, and still names it. That is
/// said in words, and what `bring-posts` says of it gets the owner on.
#[test]
fn a_record_that_the_other_server_has_only_the_name_of_is_said_to_be_that() {
    let scene = Scene::going("r36-only-its-name");
    scene.there_and_back();
    scene.meanwhile(|there| {
        post(there, &scene.did, "whole", "all of it", &[]);
        post(there, &scene.did, "hollow", "only its name", &[]);
    });
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.sync.getRepo").then(|| {
            let mut answer = other.answer(req);
            let car = CarReader::new(&answer.body).unwrap();
            let root = car.roots()[0];
            let blocks: Vec<_> = car.map(|one| one.unwrap()).collect();
            let kept = blocks.into_iter().filter(|(_, bytes)| {
                let post = Value::decode(bytes).unwrap();
                post.get("text") != Some(&Value::Text("only its name".into()))
            });
            let kept: Vec<_> = kept.map(|(cid, bytes)| (cid, bytes.to_vec())).collect();
            answer.body = common::car_of(&root, &kept);
            answer
        })
    });
    assert!(!scene.leave(&[]).ok);
    let ran = scene.bring(&["--all"]);
    assert!(!ran.ok);
    says(&ran.said, "post/hollow was not brought");
    says(&ran.said, "has its name and not what it says");
    assert!(texts(&scene.here(), &scene.did).contains_key("whole"));
    scene.leave(&["--replace-posts"]).done();
}
