//! What a move out does about the public posts and the preferences that the server it
//! goes to has of the account, and the `bring-posts` command. Nothing that was written
//! there alone is replaced without a word, nothing that was deleted comes back by
//! itself, and whoever only goes back and forth is asked nothing.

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

    /// The command that a refusal gives.
    #[track_caller]
    fn is_told_to_bring(&self, said: &str, all: bool) {
        let more = if all { " --all" } else { "" };
        let command = format!(
            "`solarpds bring-posts here.db {} --from {} --password -{more}`",
            self.did, self.other.url
        );
        assert!(said.contains(&command), "no {command} in:\n{said}");
    }

    /// Nothing of the account was changed at either, and it is still active here.
    #[track_caller]
    fn is_still_here(&self) {
        assert_eq!(active(&self.here(), &self.did), Some(true));
        assert_eq!(active(&self.there(), &self.did), Some(false));
        assert_eq!(self.directory.endpoint(&self.did), "https://here.test");
    }

    /// The account is at the other server, with these posts.
    #[track_caller]
    fn is_there_with(&self, posts: &[(&str, &str)]) {
        assert_eq!(texts(&self.there(), &self.did), said(posts));
        assert_eq!(active(&self.here(), &self.did), Some(false));
        assert_eq!(active(&self.there(), &self.did), Some(true));
        assert_eq!(self.directory.endpoint(&self.did), self.other.url);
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

/// Whoever writes only where they are is asked nothing, however often they go.
#[test]
fn whoever_only_goes_back_and_forth_is_asked_nothing() {
    let scene = Scene::going("posts-back-and-forth");
    let mut all = Vec::new();
    for turn in 0..3 {
        let key = format!("home{turn}");
        post(&scene.here(), &scene.did, &key, "at home", &[]);
        all.push(key);
        if turn == 1 {
            // Something that went along is changed here, and something is deleted.
            post(&scene.here(), &scene.did, "away0", "changed at home", &[]);
            delete(&scene.here(), &scene.did, "home0");
        }
        scene.prefer(&scene.here(), &format!("home{turn}"));
        scene.leave(&[]).done();
        assert_eq!(
            texts(&scene.there(), &scene.did),
            texts(&scene.here(), &scene.did)
        );
        assert_eq!(
            scene.preferences(&scene.there()),
            scene.preferences(&scene.here())
        );
        let key = format!("away{turn}");
        post(&scene.there(), &scene.did, &key, "away", &[]);
        scene.prefer(&scene.there(), &key);
        if turn == 1 {
            delete(&scene.there(), &scene.did, "home1");
        }
        scene.come_home();
        assert_eq!(
            texts(&scene.there(), &scene.did),
            texts(&scene.here(), &scene.did)
        );
        assert_eq!(
            scene.preferences(&scene.there()),
            scene.preferences(&scene.here())
        );
    }
    assert_eq!(
        texts(&scene.here(), &scene.did),
        said(&[
            ("away0", "changed at home"),
            ("away1", "away"),
            ("away2", "away"),
            ("home2", "at home"),
        ])
    );
}

/// An app that was signed in at the other server has gone on posting there.
#[test]
fn what_was_posted_there_meanwhile_is_not_replaced_and_can_be_fetched() {
    let scene = Scene::going("posts-meanwhile");
    let picture: &[u8] = b"\x89PNG a picture that is only there";
    for key in ["kept", "changed", "deleted"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    post(&scene.here(), &scene.did, "here", "written here since", &[]);
    scene.meanwhile(|there| {
        post(
            there,
            &scene.did,
            "there",
            "written there since",
            &[picture],
        );
        post(there, &scene.did, "changed", "and changed there", &[]);
    });
    let was = texts(&scene.here(), &scene.did);
    let stood = texts(&scene.there(), &scene.did);

    let ran = scene.leave(&[]).stopped(&[
        "1 of ",
        "were written at ",
        "app.bsky.feed.post/there",
        "were changed at ",
        "app.bsky.feed.post/changed",
        "If all is here as it is to be, --replace-posts moves",
        "Nothing was changed",
    ]);
    scene.is_told_to_bring(&ran, false);
    assert!(!ran.contains("app.bsky.feed.post/here"), "{ran}");
    scene.is_still_here();
    assert_eq!(texts(&scene.here(), &scene.did), was);
    assert_eq!(texts(&scene.there(), &scene.did), stood);
    assert_eq!(
        scene.other.asked("com.atproto.repo.importRepo"),
        1,
        "only the first time"
    );

    let ran = scene.bring(&[]).done();
    says(&ran, "2 records were brought here");
    let all = [
        ("changed", "and changed there"),
        ("deleted", "from home"),
        ("here", "written here since"),
        ("kept", "from home"),
        ("there", "written there since"),
    ];
    assert_eq!(texts(&scene.here(), &scene.did), said(&all));
    let account = scene.here().account(&scene.did).unwrap().unwrap();
    assert!(scene.here().missing_blobs(&account).unwrap().is_empty());
    // Once more there is nothing to bring.
    let ran = scene.bring(&[]).done();
    says(&ran, "has nothing of");

    scene.leave(&[]).done();
    scene.is_there_with(&all);
}

/// What was deleted there is still here, and nobody else can say whether it is to go.
#[test]
fn what_was_deleted_there_is_named_and_is_for_its_owner_to_delete() {
    let scene = Scene::going("posts-deleted-there");
    for key in ["kept", "gone"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    scene.meanwhile(|there| delete(there, &scene.did, "gone"));
    let ran = scene.leave(&[]).stopped(&[
        "1 of ",
        "were deleted at ",
        "app.bsky.feed.post/gone",
        "changed or deleted here, in an app",
    ]);
    assert!(
        !ran.contains("bring-posts"),
        "there is nothing to bring: {ran}"
    );
    scene.is_still_here();
    // It is not deleted here for that either.
    scene
        .bring(&[])
        .stopped(&["app.bsky.feed.post/gone", "1 records are not the same"]);
    assert_eq!(texts(&scene.here(), &scene.did).len(), 2);
    delete(&scene.here(), &scene.did, "gone");
    scene.leave(&[]).done();
    scene.is_there_with(&[("kept", "from home")]);
}

/// The same record was changed at both. Which is to stay nobody else can say.
#[test]
fn what_was_changed_at_both_is_named_and_neither_is_taken_for_the_right_one() {
    let scene = Scene::going("posts-both");
    post(&scene.here(), &scene.did, "one", "as it was", &[]);
    scene.there_and_back();
    post(&scene.here(), &scene.did, "one", "changed here", &[]);
    scene.meanwhile(|there| post(there, &scene.did, "one", "changed there", &[]));
    let words = ["and here and do not say the same", "app.bsky.feed.post/one"];
    scene.leave(&[]).stopped(&words);
    scene.is_still_here();
    scene.bring(&["--all"]).stopped(&words);
    assert_eq!(
        texts(&scene.here(), &scene.did),
        said(&[("one", "changed here")])
    );
    // As it is to stay, at both.
    post(&scene.here(), &scene.did, "one", "changed there", &[]);
    scene.leave(&[]).done();
    scene.is_there_with(&[("one", "changed there")]);
}

/// Whoever does not need what is there says so.
#[test]
fn what_is_there_is_replaced_if_that_is_asked_for() {
    let scene = Scene::going("posts-replaced");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    scene.meanwhile(|there| {
        post(there, &scene.did, "there", "written there since", &[]);
        scene.prefer(there, "there");
    });
    // For the preferences that is another question.
    scene.prefer(&scene.here(), "here");
    scene.leave(&["--replace-posts"]).stopped(&[
        "other preferences",
        "--replace-preferences",
        "--leave-preferences",
    ]);
    scene.is_still_here();
    scene
        .leave(&["--replace-posts", "--replace-preferences"])
        .done();
    scene.is_there_with(&[("home", "from home")]);
    assert_eq!(
        scene.preferences(&scene.there()),
        scene.preferences(&scene.here())
    );
}

/// Of a server that nothing is known of it cannot be told whether something was
/// written there or deleted here.
#[test]
fn where_nothing_is_known_whoever_owns_it_says_what_it_is() {
    let scene = Scene::going("posts-unknown");
    for key in ["kept", "gone"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    delete(&scene.here(), &scene.did, "gone");
    scene.never_kept();
    let ran = scene.leave(&[]).stopped(&[
        "it is not known whether they were written there or deleted here",
        "app.bsky.feed.post/gone",
        "with --all also what may have been deleted here",
    ]);
    scene.is_told_to_bring(&ran, true);
    // Without that word it is left, and named.
    scene
        .bring(&[])
        .stopped(&["app.bsky.feed.post/gone", "is brought with --all"]);
    assert_eq!(texts(&scene.here(), &scene.did).len(), 1);
    scene.bring(&["--all"]).done();
    assert_eq!(texts(&scene.here(), &scene.did).len(), 2);
    // Both are the same now, which is known from here on.
    delete(&scene.here(), &scene.did, "gone");
    scene.leave(&[]).done();
    scene.is_there_with(&[("kept", "from home")]);
}

/// A server need not know what `since` is for, or may refuse it. Then what was deleted
/// here is told from what is new there all the same, by what is kept here. But one that
/// refuses may have been put back to a copy, for all that is known.
#[test]
fn a_server_that_does_not_say_what_is_new_brings_nothing_back() {
    for refuses in [false, true] {
        let scene = Scene::going(&format!("posts-no-since-{refuses}"));
        for key in ["kept", "gone"] {
            post(&scene.here(), &scene.did, key, "from home", &[]);
        }
        scene.there_and_back();
        delete(&scene.here(), &scene.did, "gone");
        scene.meanwhile(|there| post(there, &scene.did, "there", "written there", &[]));
        let other = scene.other.clone();
        scene.other.twist(move |req| {
            if req.nsid != "com.atproto.sync.getRepo" || req.asked("since").is_empty() {
                return None;
            }
            if refuses {
                return Some(Reply::error(400, "InvalidRequest", "no such parameter"));
            }
            let mut all = req.clone();
            all.query.remove("since");
            Some(other.answer(&all))
        });
        let ran = scene.leave(&[]).stopped(&["1 of ", "post/there"]);
        assert!(!ran.contains("post/gone"), "{refuses}: {ran}");
        assert_eq!(ran.contains("it is not known whether"), refuses, "{ran}");
        if refuses {
            scene.bring(&[]).stopped(&["--all"]);
        }
        scene.bring(if refuses { &["--all"] } else { &[] }).done();
        assert_eq!(
            texts(&scene.here(), &scene.did),
            said(&[("kept", "from home"), ("there", "written there")])
        );
    }
}

/// The answer to the repo that was sent is lost, or the program is stopped just after:
/// that server has it, and nobody here has heard so.
#[test]
fn what_was_sent_and_not_answered_is_known_to_be_there() {
    let scene = Scene::going("posts-lost-answer");
    for key in ["kept", "gone", "changed"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    let other = scene.other.clone();
    let times = Arc::new(AtomicUsize::new(0));
    let had = times.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.repo.importRepo" && had.fetch_add(1, Ordering::SeqCst) == 0).then(
            || {
                assert_eq!(other.answer(req).status, 200);
                Reply::error(504, "GatewayTimeout", "it took too long")
            },
        )
    });
    let ran = scene.leave(&[]);
    assert!(!ran.ok, "{}", ran.said);
    assert_eq!(times.load(Ordering::SeqCst), 1);
    assert_eq!(texts(&scene.there(), &scene.did).len(), 3, "it has them");
    scene.other.straight();
    // The owner goes on here, and then does it again.
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    delete(&scene.here(), &scene.did, "gone");
    post(&scene.here(), &scene.did, "changed", "changed here", &[]);
    scene.leave(&[]).done();
    scene.is_there_with(&[("changed", "changed here"), ("kept", "from home")]);
}

/// The account was deleted at the other server, and is made there anew: that it has
/// nothing is not that all was deleted there.
#[test]
fn an_account_that_was_made_there_anew_has_nothing_to_say() {
    let scene = Scene::going("posts-made-anew");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    let gone = scene.other.db.clone();
    std::fs::remove_file(&gone).unwrap();
    for more in ["-wal", "-shm"] {
        let mut name = gone.clone().into_os_string();
        name.push(more);
        let _ = std::fs::remove_file(name);
    }
    // It stops just after the account was made.
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.repo.importRepo")
            .then(|| Reply::error(503, "ServiceUnavailable", "down"))
    });
    let ran = scene.leave(&[]);
    assert!(!ran.ok, "{}", ran.said);
    scene.other.straight();
    scene.leave(&[]).done();
    scene.is_there_with(&[("home", "from home")]);
}

/// Somebody posts there while the move is under way, after it was looked at.
#[test]
fn what_is_posted_there_at_the_last_moment_stops_the_move_as_well() {
    let scene = Scene::going("posts-last-moment");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    let (db, did) = (scene.other.db.clone(), scene.did.clone());
    let mut asked = 0;
    scene.other.twist(move |req| {
        if req.nsid == "com.atproto.sync.getLatestCommit" {
            asked += 1;
            if asked == 2 {
                let store = Store::open(&db).unwrap();
                while_active(&store, &did, || post(&store, &did, "late", "late", &[]));
            }
        }
        None
    });
    scene.leave(&[]).stopped(&["app.bsky.feed.post/late"]);
    scene.is_still_here();
    assert_eq!(texts(&scene.there(), &scene.did).len(), 2);
}

/// A server that cannot be asked what it has is not sent anything over it.
#[test]
fn where_it_cannot_be_seen_what_is_there_nothing_is_sent() {
    let scene = Scene::going("posts-unseen");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    scene.meanwhile(|there| post(there, &scene.did, "there", "written there", &[]));
    for nsid in [
        "com.atproto.sync.getLatestCommit",
        "com.atproto.sync.getRepo",
    ] {
        scene.other.twist(move |req| {
            (req.nsid == nsid).then(|| Reply::error(503, "ServiceUnavailable", "down"))
        });
        scene.leave(&[]).stopped(&[
            "it is not known what",
            "nothing was changed",
            "--replace-posts",
        ]);
        scene.is_still_here();
    }
    // Cut off in the middle.
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.sync.getRepo").then(|| other.answer(req).cut(300))
    });
    scene.leave(&[]).stopped(&["it is not known what"]);
    scene.is_still_here();
    scene.leave(&["--replace-posts"]).done();
    scene.is_there_with(&[("home", "from home")]);
}

/// Each server keeps the preferences of its own time. What only one of them has changed
/// goes on, and of both it is asked.
#[test]
fn preferences_go_with_whoever_changed_them_last_if_that_is_known() {
    // Changed here, there, at both; what is said to it; and whose are there afterwards.
    for (n, (here, there, more, stays)) in [
        (true, false, None, "here"),
        (false, true, None, "there"),
        (true, true, Some("--replace-preferences"), "here"),
        (true, true, Some("--leave-preferences"), "there"),
        (false, true, Some("--replace-preferences"), "first"),
    ]
    .into_iter()
    .enumerate()
    {
        let scene = Scene::going(&format!("posts-preferences-{n}"));
        let first = scene.prefer(&scene.here(), "first");
        scene.there_and_back();
        assert_eq!(scene.preferences(&scene.there()), first);
        let mut last = BTreeMap::from([("first", first)]);
        if here {
            last.insert("here", scene.prefer(&scene.here(), "here"));
        }
        if there {
            last.insert("there", scene.prefer(&scene.there(), "there"));
        }
        if here && there {
            scene.leave(&[]).stopped(&["other preferences"]);
            scene.is_still_here();
        }
        let ran = scene.leave(more.as_slice()).done();
        assert_eq!(scene.preferences(&scene.there()), last[stays], "{n}: {ran}");
        assert_eq!(
            ran.contains("stay as they are"),
            stays == "there",
            "{n}: {ran}"
        );
        // And home again, where nothing is asked.
        scene.come_home();
        assert_eq!(scene.preferences(&scene.here()), last[stays], "{n}");
    }
}

/// Has the other server fail one method, each time or only the first, before it does what
/// it is asked or after.
fn failing(scene: &Scene, name: &'static str, once: bool, does: bool) {
    let (other, mut times) = (scene.other.clone(), 0);
    scene.other.twist(move |req| {
        (req.nsid == name && (!once || times == 0)).then(|| {
            times += 1;
            if does {
                assert_eq!(other.answer(req).status, 200);
            }
            Reply::error(500, "InternalServerError", "Internal Server Error")
        })
    });
}

/// Settings that could not be sent are nowhere but here, and this server is about to be left
/// for good. So the account stays, unless its owner goes without them.
#[test]
fn preferences_that_cannot_be_sent_stop_the_move() {
    let put = "app.bsky.actor.putPreferences";
    let scene = Scene::going("posts-preferences-fail");
    let list = scene.prefer(&scene.here(), "mine");
    failing(&scene, put, false, false);
    let said = scene.leave(&[]).stopped(&[
        "the preferences were not sent",
        "--leave-preferences",
        "is active here",
    ]);
    assert_eq!(scene.preferences(&scene.there()), Json::Null, "{said}");
    scene.is_still_here();
    // Of one that fails once nothing is seen.
    failing(&scene, put, true, false);
    scene.leave(&[]).done();
    assert_eq!(scene.preferences(&scene.there()), list);

    let scene = Scene::going("posts-preferences-without");
    scene.prefer(&scene.here(), "mine");
    failing(&scene, put, false, false);
    assert!(!scene.leave(&[]).ok);
    let said = scene.leave(&["--leave-preferences"]).done();
    assert!(said.contains("stay as they are"), "{said}");
    assert_eq!(scene.preferences(&scene.there()), Json::Null);
    // And a server that has no such method is no reason to stay.
    let scene = Scene::going("posts-preferences-none");
    scene.prefer(&scene.here(), "mine");
    scene.other.twist(|req| {
        let is_one = req.nsid.starts_with("app.bsky.actor.");
        is_one.then(|| Reply::error(501, "MethodNotImplemented", "Method Not Implemented"))
    });
    let said = scene.leave(&[]).done();
    assert!(said.contains("the preferences were not sent"), "{said}");
}

/// What came to the other server from here is known there although no answer came, and what
/// was changed here since is no question.
#[test]
fn what_was_sent_and_not_answered_is_no_question_when_it_was_changed_since() {
    let scene = Scene::going("posts-not-answered");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    for uri in [&own, &far] {
        write(&here, &scene.did, uri, "one", "before", &[]);
    }
    scene.prefer(&here, "first");
    let fails = [
        "app.bsky.actor.putPreferences",
        "com.atproto.space.importRepo",
    ];
    for (n, name) in fails.iter().cycle().take(4).enumerate() {
        failing(&scene, name, false, true);
        assert!(!scene.leave(&[]).ok, "{n}");
        scene.is_still_here();
        let word = format!("after {n}");
        scene.prefer(&here, &word);
        for uri in [&own, &far] {
            write(&here, &scene.did, uri, &format!("k{n}"), &word, &[]);
        }
    }
    let last = scene.prefer(&here, "last");
    scene.other.straight();
    scene.leave(&[]).done();
    let there = scene.there();
    assert_eq!(scene.preferences(&there), last);
    for uri in [&own, &far] {
        let all = notes(&there, &scene.did, uri);
        assert_eq!(all, ["k0", "k1", "k2", "k3", "one"]);
    }
}

/// The new server was put back to a copy from before all had come, and the account is not
/// active there yet. The same command sees that and sends it once more: what is here may be
/// all that there is.
#[test]
fn a_new_server_that_was_put_back_gets_what_it_lacks_before_the_account_is_active_there() {
    let scene = Scene::going("posts-put-back-there");
    let (here, own) = (scene.here(), scene.own());
    post(&here, &scene.did, "one", "early", &[]);
    scene.prefer(&here, "early");
    // The first run gets as far as to have all of it there.
    let there = scene.other.url.clone();
    scene.directory.twist(move |req| {
        let names = String::from_utf8_lossy(&req.body).contains(&there);
        (req.method == "POST" && names).then(|| Reply::error(400, "InvalidRequest", "not that"))
    });
    assert!(!scene.leave(&[]).ok);
    let db = scene.other.db.clone();
    std::fs::copy(&db, scene.dir.file("copy.db")).unwrap();
    post(&here, &scene.did, "two", "late", &[]);
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "one", "late", &[]);
    let last = scene.prefer(&here, "late");
    // The second has the DID name it, and ends there.
    scene.directory.straight();
    failing(&scene, "com.atproto.server.activateAccount", false, false);
    assert!(!scene.leave(&[]).ok);
    assert_eq!(scene.directory.endpoint(&scene.did), scene.other.url);
    for beside in ["other.db-wal", "other.db-shm"] {
        let _ = std::fs::remove_file(scene.dir.file(beside));
    }
    std::fs::copy(scene.dir.file("copy.db"), &db).unwrap();
    // Where that cannot be sent the account does not become active without it.
    failing(&scene, "com.atproto.repo.importRepo", false, false);
    scene.leave(&[]).stopped(&["is not active yet at"]);
    assert_eq!(active(&scene.there(), &scene.did), Some(false));
    scene.other.straight();
    scene.other.asked("com.atproto.repo.importRepo");

    let said = scene.leave(&[]).done();
    assert!(said.contains("does not have what was sent there"), "{said}");
    assert_eq!(scene.other.asked("com.atproto.repo.importRepo"), 1);
    scene.is_there_with(&[("one", "early"), ("two", "late")]);
    assert_eq!(scene.preferences(&scene.there()), last);
    assert_eq!(notes(&scene.there(), &scene.did, &own), ["one"]);
}

/// The copy that it was put back to is from an earlier stay there, and has a post as it was
/// before it was changed here. That it was so here once does not make it what is here.
#[test]
fn a_new_server_that_was_put_back_gets_a_post_that_was_changed_here_since() {
    let scene = Scene::going("posts-put-back-changed");
    post(&scene.here(), &scene.did, "one", "early", &[]);
    failing(&scene, "com.atproto.server.activateAccount", false, false);
    assert!(!scene.leave(&[]).ok);
    let db = scene.other.db.clone();
    std::fs::copy(&db, scene.dir.file("copy.db")).unwrap();
    scene.other.straight();
    scene.leave(&[]).done();
    scene.come_home();
    post(&scene.here(), &scene.did, "one", "late", &[]);
    scene.leave(&[]).done();
    for beside in ["other.db-wal", "other.db-shm"] {
        let _ = std::fs::remove_file(scene.dir.file(beside));
    }
    std::fs::copy(scene.dir.file("copy.db"), &db).unwrap();
    assert_eq!(texts(&scene.there(), &scene.did)["one"], "early");
    scene.leave(&[]).done();
    scene.is_there_with(&[("one", "late")]);
}

/// It was put back to a copy that has the posts already, and not the pictures and the settings.
#[test]
fn a_new_server_that_has_only_the_posts_gets_the_pictures_and_the_settings() {
    let scene = Scene::going("posts-and-no-more-there");
    let here = scene.here();
    post(&here, &scene.did, "one", "a picture", &[b"\x89PNG one"]);
    let last = scene.prefer(&here, "last");
    failing(&scene, "com.atproto.server.activateAccount", false, false);
    assert!(!scene.leave(&[]).ok);
    let there = rusqlite::Connection::open(&scene.other.db).unwrap();
    let nothing_else = "DELETE FROM blob; DELETE FROM preference";
    there.execute_batch(nothing_else).unwrap();
    drop(there);
    scene.other.straight();
    scene.leave(&[]).done();
    scene.is_there_with(&[("one", "a picture")]);
    let there = scene.there();
    let account = there.account(&scene.did).unwrap().unwrap();
    assert!(there.missing_blobs(&account).unwrap().is_empty());
    assert_eq!(scene.preferences(&there), last);
}

/// If the settings are others there, the owner says which are to stay, and that is done.
#[test]
fn which_settings_are_to_stay_is_asked_before_the_account_is_active_there() {
    for (n, flag) in ["--leave-preferences", "--replace-preferences"]
        .into_iter()
        .enumerate()
    {
        let scene = Scene::going(&format!("posts-settings-{n}"));
        post(&scene.here(), &scene.did, "one", "here", &[]);
        let ours = scene.prefer(&scene.here(), "here");
        failing(&scene, "com.atproto.server.activateAccount", false, false);
        assert!(!scene.leave(&[]).ok);
        scene.other.straight();
        let theirs = scene.prefer(&scene.there(), "there");
        for _ in 0..2 {
            scene.leave(&[]).stopped(&[
                "it is not known which of them are the later",
                "Nothing was changed",
                "is not active yet at",
            ]);
            assert_eq!(active(&scene.there(), &scene.did), Some(false));
        }
        scene.leave(&[flag]).done();
        scene.is_there_with(&[("one", "here")]);
        assert_eq!(scene.preferences(&scene.there()), [theirs, ours][n]);
    }
}

/// A move that was only cut off sends nothing twice. Nor does it if nothing is known of that
/// server and the same is there by another commit, as from one that signs what it takes in.
#[test]
fn a_move_that_is_finished_later_sends_nothing_that_is_there() {
    for by_another_commit in [false, true] {
        finishes_later(by_another_commit);
    }
}

fn finishes_later(by_another_commit: bool) {
    let scene = Scene::going(&format!("posts-finished-later-{by_another_commit}"));
    let far = scene.far();
    post(&scene.here(), &scene.did, "one", "here", &[]);
    write(&scene.here(), &scene.did, &far, "one", "here", &[]);
    failing(&scene, "com.atproto.server.activateAccount", false, false);
    assert!(!scene.leave(&[]).ok);
    let sends = [
        "com.atproto.repo.importRepo",
        "com.atproto.space.importRepo",
    ];
    for nsid in sends {
        assert_eq!(scene.other.asked(nsid), 1, "{nsid}");
    }
    scene.other.straight();
    if by_another_commit {
        scene.meanwhile(|there| {
            post(there, &scene.did, "two", "gone again", &[]);
            delete(there, &scene.did, "two");
        });
        scene.never_kept();
    }
    scene.leave(&[]).done();
    for nsid in sends {
        assert_eq!(scene.other.asked(nsid), 0, "{nsid}");
    }
    scene.is_there_with(&[("one", "here")]);
}

/// A great many are brought in several commits, and a picture that cannot be had leaves
/// out the post that has it.
#[test]
fn many_are_brought_and_one_whose_picture_is_nowhere_is_left() {
    let scene = Scene::going("posts-many");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    let (lost, kept): (&[u8], &[u8]) = (b"\x89PNG lost", b"\x89PNG kept");
    scene.meanwhile(|there| {
        for n in 0..230 {
            let key = format!("p{n:03}");
            post(there, &scene.did, &key, &format!("{n} there"), &[]);
        }
        post(there, &scene.did, "with-kept", "a picture", &[kept]);
        post(there, &scene.did, "with-lost", "another", &[lost]);
    });
    let cid = Cid::of_raw(lost).to_string();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.sync.getBlob" && req.asked("cid") == cid)
            .then(|| Reply::error(400, "BlobNotFound", "Blob not found"))
    });
    let head = |scene: &Scene| scene.here().account(&scene.did).unwrap().unwrap().commit;
    let was = head(&scene);
    scene.bring(&[]).stopped(&[
        "app.bsky.feed.post/with-lost was not brought",
        "231 records were brought",
        "1 records are not the same",
    ]);
    assert_ne!(head(&scene), was);
    let posts = texts(&scene.here(), &scene.did);
    assert_eq!(posts.len(), 232);
    assert!(!posts.contains_key("with-lost"));
    // It is still said to be there alone.
    scene
        .leave(&[])
        .stopped(&["1 of ", "app.bsky.feed.post/with-lost"]);
    // It can be had again.
    scene.other.straight();
    scene.bring(&[]).done();
    assert_eq!(texts(&scene.here(), &scene.did).len(), 233);
    scene.leave(&[]).done();
    assert_eq!(texts(&scene.there(), &scene.did).len(), 233);
}

/// What a record there says of a picture is in the reason why it is not brought, and whoever
/// wrote that has no say over the terminal.
#[test]
fn what_a_record_says_of_its_picture_does_not_drive_the_terminal() {
    let scene = Scene::going("posts-type");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    let picture: &[u8] = b"\x89PNG at both";
    let says = "image/\u{1b}[2J\u{202e}gnp";
    scene.meanwhile(|there| {
        let who = there.account(&scene.did).unwrap().unwrap();
        there
            .upload_blob(&who, &mut &picture[..], says, now())
            .unwrap();
        let mut one: Json = json!({
            "$type": POSTS, "text": "a picture", "createdAt": "2026-12-24T01:00:00.000Z",
        });
        one["embed"] = json!({"$type": "app.bsky.embed.images", "images": [{"alt": "", "image": {
            "$type": "blob", "ref": {"$link": Cid::of_raw(picture).to_string()},
            "mimeType": says, "size": picture.len(),
        }}]});
        let (collection, rkey, record) = (POSTS, "odd", &drisl(&one)[..]);
        let one = RecordWrite::Create {
            collection,
            rkey,
            record,
        };
        there.write(&scene.did, &[one], now()).unwrap();
    });
    post(&scene.here(), &scene.did, "mine", "the same", &[picture]);
    let said = scene.bring(&[]).stopped(&[
        "app.bsky.feed.post/odd was not brought",
        "taken in as image/png",
    ]);
    assert!(said.contains(r"image/\u{1b}[2J\u{202e}gnp"), "{said:?}");
    assert!(
        !said.contains('\u{1b}') && !said.contains('\u{202e}'),
        "{said:?}"
    );
}

/// Active at both, after a move home whose last step failed: posts can be fetched while
/// it is, and the move goes on once it is deactivated there.
#[test]
fn what_was_written_at_a_server_that_never_heard_is_fetched_first() {
    let scene = Scene::going("posts-never-heard");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.server.deactivateAccount")
            .then(|| Reply::error(503, "ServiceUnavailable", "down"))
    });
    scene.finish().stopped(&["has moved here all the same"]);
    scene.other.straight();
    post(&scene.there(), &scene.did, "there", "written there", &[]);
    let ran = scene
        .leave(&[])
        .stopped(&["is active at", "nothing was changed"]);
    scene.is_told_to_bring(&ran, false);
    scene.bring(&[]).done();
    let both = [("home", "from home"), ("there", "written there")];
    assert_eq!(texts(&scene.here(), &scene.did), said(&both));
    scene.there().deactivate(&scene.did, now()).unwrap();
    scene.leave(&[]).done();
    scene.is_there_with(&both);
}

/// The first account in a store is named as the owner of the box when it comes. Whoever has
/// named nobody since is not gone against by the same command, run again for its last step.
#[test]
fn a_move_that_is_run_again_for_its_last_step_names_no_owner_again() {
    let scene = Scene::going("posts-owner");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.leave(&[]).done();
    // It comes back to a new store, where it is the only one.
    for more in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(scene.dir.file(&format!("here.db{more}")));
    }
    scene.copy().done();
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.server.deactivateAccount")
            .then(|| Reply::error(503, "ServiceUnavailable", "down"))
    });
    let first = "it is the first here, so it is the owner of this box";
    scene
        .finish()
        .stopped(&["has moved here all the same", first]);
    let owner = || scene.here().owner().unwrap().map(|owner| owner.did);
    assert_eq!(owner().as_ref(), Some(&scene.did));
    scene.run(vec!["owner", "here.db", "--nobody"], &[]).done();
    scene.other.straight();
    let ran = scene.finish().done();
    assert!(!ran.contains(first), "{ran}");
    assert!(ran.contains("nobody is the owner of this box"), "{ran}");
    assert_eq!(owner(), None);
}

/// Nothing is brought to an account that cannot be written to, nor from one that is not
/// this one's.
#[test]
fn bring_posts_says_what_is_in_its_way() {
    let scene = Scene::going("posts-in-the-way");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    // It never was there.
    let ran = scene.bring(&[]);
    assert!(!ran.ok, "{}", ran.said);
    scene.leave(&[]).done();
    scene
        .bring(&[])
        .stopped(&["is deactivated here", "solarpds activate here.db"]);
    let args = ["bring-posts", "here.db", &scene.did];
    let ran = scene.run(args.to_vec(), &[]);
    assert!(!ran.ok && ran.said.contains("usage"), "{}", ran.said);
    let args = [
        "bring-posts",
        "here.db",
        "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
        "--from",
        &scene.other.url,
        "--password",
        "p",
    ];
    scene.run(args.to_vec(), &[]).stopped(&["no account"]);
}

/// Of a repo here that is newer than the one there, `move-in` says how to go on.
#[test]
fn a_move_in_replaces_a_newer_repo_here_only_if_that_is_asked_for() {
    let scene = Scene::going("posts-in-over-newer");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.leave(&[]).done();
    let here = scene.here();
    while_active(&here, &scene.did, || {
        post(&here, &scene.did, "late", "written here since", &[]);
    });
    drop(here);
    let ran = scene
        .copy()
        .stopped(&["is newer than", "--replace-posts", "keeps a copy"]);
    says(
        &ran,
        &format!("`solarpds export here.db {} <file.car>`", scene.did),
    );
    assert_eq!(texts(&scene.here(), &scene.did).len(), 2);
    let args = scene.in_args();
    scene.run(args, &["--replace-posts"]).done();
    scene.finish().done();
    assert_eq!(
        texts(&scene.here(), &scene.did),
        said(&[("home", "from home")])
    );
}

/// What is known of a server is not lost over a stay at another one.
#[test]
fn what_was_deleted_there_is_seen_after_a_stay_at_a_third_server() {
    let scene = Scene::going("posts-third");
    let third = Pds::start(&scene.dir, "third", &scene.directory);
    for key in ["changed", "gone", "kept", "removed"] {
        post(&scene.here(), &scene.did, key, key, &[]);
    }
    scene.there_and_back();
    scene.meanwhile(|there| delete(there, &scene.did, "gone"));

    let to = vec![
        "move-out", "--yes", "here.db", &scene.did, "--to", &third.url,
    ];
    let and = ["--password", "p", "--plc", &scene.directory.url];
    scene.run(to, &and).done();
    post(&third.store(), &scene.did, "third", "from the third", &[]);
    post(&third.store(), &scene.did, "changed", "at the third", &[]);
    delete(&third.store(), &scene.did, "removed");
    for more in [&[][..], &["--token", "12345-ABCDE"]] {
        let from = vec![
            "move-in",
            "here.db",
            "--from",
            &third.url,
            "--handle",
            &scene.did,
            "--hostname",
            "here.test",
        ];
        scene.run(from, &[&and[..], more].concat()).done();
    }

    let ran = scene
        .leave(&[])
        .stopped(&["1 of ", "were deleted at ", "app.bsky.feed.post/gone"]);
    for is_no_matter in ["post/third", "post/changed", "post/removed", "not known"] {
        assert!(!ran.contains(is_no_matter), "{is_no_matter}: {ran}");
    }
    scene.is_still_here();
    delete(&scene.here(), &scene.did, "gone");
    scene.leave(&[]).done();
    scene.is_there_with(&[
        ("changed", "at the third"),
        ("kept", "kept"),
        ("third", "from the third"),
    ]);
}

/// Once what was there has been fetched, what was written here is still not there, and
/// is not taken for something that was deleted there.
#[test]
fn what_was_written_here_is_not_said_to_have_been_deleted_there() {
    let scene = Scene::going("posts-not-deleted");
    post(&scene.here(), &scene.did, "home", "from home", &[]);
    scene.there_and_back();
    post(&scene.here(), &scene.did, "here", "written here since", &[]);
    scene.meanwhile(|there| post(there, &scene.did, "there", "written there", &[]));
    scene.bring(&[]).done();
    scene.meanwhile(|there| post(there, &scene.did, "later", "and later", &[]));
    let ran = scene.leave(&[]).stopped(&["app.bsky.feed.post/later"]);
    assert!(!ran.contains("deleted"), "{ran}");
    scene.bring(&[]).done();
    scene.leave(&[]).done();
    assert_eq!(texts(&scene.there(), &scene.did).len(), 4);
}

/// Where nothing is known of a server, what is only here may have been deleted there.
/// That is said, and nobody is kept by it.
#[test]
fn what_may_have_been_deleted_at_a_server_of_which_nothing_is_known_is_said() {
    let scene = Scene::going("posts-may-be-deleted");
    for key in ["one", "two"] {
        post(&scene.here(), &scene.did, key, "from home", &[]);
    }
    scene.there_and_back();
    scene.meanwhile(|there| delete(there, &scene.did, "two"));
    scene.never_kept();
    let ran = scene.leave(&[]).done();
    says(&ran, "1 of ");
    says(
        &ran,
        "it is not known whether they were written here or deleted there",
    );
    scene.is_there_with(&[("one", "from home"), ("two", "from home")]);
}
