//! `move-out` of an account that is in spaces: what is sent and seen to have
//! come before the identity changes, what is let go of here afterwards, and that
//! a move that is given up leaves everything as it was.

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
use rusqlite::Connection;
use serde_json::{Value as Json, json};
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use solarpds_store::space::Owed;
use solarpds_syntax::Tid;
use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PICTURE: &[u8] = b"\x89PNG what was seen in the room";
const OTHER_PICTURE: &[u8] = b"\x89PNG what was seen far away";
const IMPORT: &str = "com.atproto.space.importRepo";
const IMPORT_META: &str = "com.atproto.space.importSpaceMeta";
const LIST: &str = "com.atproto.space.listSpaces";
const EXPORT_META: &str = "com.atproto.space.exportSpaceMeta";

/// Two accounts here, one of which is on its way to another PDS.
struct Scene {
    dir: TempDir,
    directory: Directory,
    new: Pds,
    /// The one that moves.
    did: String,
    /// The one that stays.
    stays: String,
}

impl Scene {
    fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("space-out-{name}"));
        let directory = Directory::start();
        let new = Pds::start(&dir, "new", &directory);
        drop(Store::open(&dir.file("here.db")).unwrap());
        let did = make_account(&dir, "here.db", "mover.test", "here.test", &directory);
        let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
        Scene {
            dir,
            directory,
            new,
            did,
            stays,
        }
    }

    /// The account with a space of its own, whose policy and members are
    /// published in it and in which the other account writes too, and with a
    /// repo in one elsewhere; a picture in each.
    fn furnished(name: &str) -> Scene {
        let scene = Scene::new(name);
        let store = scene.here();
        let (own, far) = (scene.own(), scene.far());
        found(&store, &scene.did, &own, &[&scene.stays], true);
        write(&store, &scene.did, &own, "one", "hello", &[PICTURE]);
        write(
            &store,
            &scene.did,
            &far,
            "two",
            "from afar",
            &[OTHER_PICTURE],
        );
        write(&store, &scene.stays, &own, "three", "hello to you", &[]);
        scene
    }

    fn own(&self) -> String {
        room(&self.did, "own")
    }

    fn far(&self) -> String {
        room(FAR, "far")
    }

    fn here(&self) -> Store {
        Store::open_existing(&self.dir.file("here.db")).unwrap()
    }

    fn command(&self, more: &[&str]) -> std::process::Command {
        let mut args = vec![
            "move-out",
            "here.db",
            &self.did,
            "--to",
            &self.new.url,
            "--password",
            "the-password",
            "--plc",
            &self.directory.url,
        ];
        args.extend(more);
        solarpds(&self.dir, &args)
    }

    fn run(&self, more: &[&str]) -> Ran {
        Ran::of(&self.command(more).output().unwrap())
    }

    fn leave(&self) -> Ran {
        self.run(&[])
    }

    /// Everything the store has of spaces, to see that nothing has changed.
    fn spaces_here(&self) -> Vec<String> {
        Self::rows(&Connection::open(self.dir.file("here.db")).unwrap())
    }

    /// The same without which word others here have still to send the host of a space:
    /// once the account is at another server that has to hear of what they wrote.
    fn spaces_here_but_what_is_owed(&self) -> Vec<String> {
        let mut conn = Connection::open(self.dir.file("here.db")).unwrap();
        // This is not kept.
        let tx = conn.transaction().unwrap();
        tx.execute(
            "UPDATE space_repo SET told = NULL, owed_since = NULL, tries = 0
             WHERE account != (SELECT id FROM account WHERE did = ?1)",
            [&self.did],
        )
        .unwrap();
        Self::rows(&tx)
    }

    /// Every row of these tables.
    fn rows(conn: &Connection) -> Vec<String> {
        let mut out = Vec::new();
        let mut tables = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name LIKE 'space%'")
            .unwrap();
        let tables: Vec<String> = tables
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for table in tables {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let columns = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let values: Vec<String> = (0..columns)
                    .map(|i| format!("{:?}", row.get_ref(i).unwrap()))
                    .collect();
                out.push(format!("{table}: {}", values.join(" ")));
            }
        }
        out
    }

    /// Nothing has moved: the account is active here, and only here, with all it
    /// had in spaces as it was.
    fn as_it_was(&self, before: &[String]) {
        assert_eq!(self.directory.log(&self.did).len(), 1);
        assert_eq!(active(&self.here(), &self.did), Some(true));
        assert_ne!(active(&self.new.store(), &self.did), Some(true));
        assert_eq!(self.spaces_here(), before);
    }

    /// The account is at the new server, and nowhere else.
    fn moved(&self) {
        assert_eq!(self.directory.endpoint(&self.did), self.new.url);
        assert_eq!(active(&self.here(), &self.did), Some(false));
        assert_eq!(active(&self.new.store(), &self.did), Some(true));
    }

    /// What the account had in the two spaces of [`Scene::furnished`] is at the
    /// new server.
    fn all_there(&self, was: &Had) {
        let new = self.new.store();
        assert_eq!(
            Had::of(&new, self),
            *was,
            "what is there is not what was here"
        );
        for (space, picture) in [(self.own(), PICTURE), (self.far(), OTHER_PICTURE)] {
            let who = new.account(&self.did).unwrap().unwrap();
            let head = new.space_head(&who, mover::space(&space)).unwrap().unwrap();
            let blob = new.space_blob(&head, &Cid::of_raw(picture)).unwrap();
            assert_eq!(std::fs::read(blob.unwrap().path).unwrap(), picture);
        }
    }
}

/// What an account has in the two spaces of [`Scene::furnished`].
#[derive(Debug, PartialEq, Eq)]
struct Had {
    own: Option<BTreeMap<String, Vec<u8>>>,
    far: Option<BTreeMap<String, Vec<u8>>>,
    members: Option<Vec<String>>,
}

impl Had {
    fn of(store: &Store, scene: &Scene) -> Had {
        Had {
            own: records(store, &scene.did, &scene.own()),
            far: records(store, &scene.did, &scene.far()),
            members: members(store, &scene.own()),
        }
    }
}

/// What a store owes word of to a host elsewhere: whose repo, and in which
/// space.
fn owed_elsewhere(store: &Store) -> Vec<(String, String)> {
    let owed = store.space_owed(1000).unwrap();
    owed.into_iter()
        .filter_map(|owed| match owed {
            Owed::Repo { space, did, .. } => Some((did, space)),
            _ => None,
        })
        .collect()
}

// ── What goes along ──

#[test]
fn an_account_takes_its_spaces_along() {
    let scene = Scene::furnished("along");
    let was = Had::of(&scene.here(), &scene);
    let (own, far, stays) = (scene.own(), scene.far(), scene.stays.clone());
    // The other's repo here has been taken by its host, this server.
    assert!(!owed_elsewhere(&scene.here()).contains(&(stays.clone(), own.clone())));

    // Where the identity still names this server, everything is there already.
    let order = Arc::new(Mutex::new(Vec::new()));
    let (seen, named) = (order.clone(), own.clone());
    scene.new.twist(move |req| {
        let of_space = req.nsid.starts_with("com.atproto.space.import");
        if !of_space || names(&req.body, &named) {
            seen.lock().unwrap().push(req.nsid.clone());
        }
        None
    });
    let (sent, new, did) = (
        Arc::new(AtomicBool::new(false)),
        scene.new.clone(),
        scene.did.clone(),
    );
    let flag = sent.clone();
    let both = [own.clone(), far.clone()];
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            for space in &both {
                assert!(records(&new.store(), &did, space).is_some());
            }
            assert_ne!(active(&new.store(), &did), Some(true));
            flag.store(true, Ordering::SeqCst);
        }
        None
    });
    let said = scene.leave().done();
    assert!(sent.load(Ordering::SeqCst));
    says(&said, "has in 2 spaces is at");
    says(&said, "with 2 blobs");
    scene.moved();
    scene.all_there(&was);

    // The space before its authority's own repo, and both before the account is
    // active there.
    let order = order.lock().unwrap().clone();
    let at = |nsid: &str| {
        order
            .iter()
            .position(|asked| asked.ends_with(nsid))
            .unwrap()
    };
    assert!(at("importSpaceMeta") < at("space.importRepo"), "{order:?}");
    assert!(at("space.importRepo") < at("activateAccount"), "{order:?}");

    // This server is not the host of the space any more, and the one who stays
    // has their repo in it told to the new host from the start.
    let here = scene.here();
    assert_eq!(members(&here, &own), None);
    assert!(owed_elsewhere(&here).contains(&(stays.clone(), own.clone())));
    assert_eq!(notes(&here, &stays, &own), ["three"]);
    // While nothing is owed for the one who left.
    assert!(
        owed_elsewhere(&here)
            .iter()
            .all(|(did, _)| *did != scene.did)
    );
    // The new host has heard of the writer, with the policy.
    let writers = writers(&scene.new.store(), &own);
    assert!(writers.iter().any(|(did, _)| *did == stays), "{writers:?}");
}

/// Who has written in a space, as its host here knows, and what of theirs it has
/// heard of last.
fn writers(store: &Store, uri: &str) -> Vec<(String, Tid)> {
    let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
    let mut writers = Vec::new();
    store
        .space_writers(&hosted, None, &mut |writer| {
            writers.push((writer.did, writer.repo_rev));
            true
        })
        .unwrap();
    writers
}

#[test]
fn an_account_in_no_space_asks_nothing_of_a_server_from_before_them() {
    let scene = Scene::new("none");
    let unknown = Reply::error(501, "MethodNotImplemented", "Method Not Implemented");
    scene.new.before_spaces(&unknown);
    let said = scene.leave().done();
    assert!(!said.contains("spaces"), "{said}");
    scene.moved();
    for nsid in [LIST, IMPORT, IMPORT_META] {
        assert_eq!(scene.new.asked(nsid), 0, "{nsid}");
    }
}

#[test]
fn more_spaces_than_a_page_holds_all_go() {
    let scene = Scene::new("pages");
    let store = scene.here();
    for i in 0..205 {
        let space = room(FAR, &format!("room-{i:03}"));
        write(&store, &scene.did, &space, "one", &format!("in {i}"), &[]);
    }
    scene.leave().done();
    scene.moved();
    let new = scene.new.store();
    for i in 0..205 {
        let space = room(FAR, &format!("room-{i:03}"));
        assert_eq!(notes(&new, &scene.did, &space), ["one"], "{space}");
    }
}

#[test]
fn who_writes_in_the_space_while_it_moves_is_known_there_or_told_of() {
    // The other account's write arrives here after the writers were sent.
    let scene = Scene::furnished("meanwhile");
    let (db, own, stays) = (scene.dir.file("here.db"), scene.own(), scene.stays.clone());
    let done = Arc::new(AtomicBool::new(false));
    let (flag, new) = (done.clone(), scene.new.clone());
    scene.new.twist(move |req| {
        if req.nsid == IMPORT && !flag.swap(true, Ordering::SeqCst) {
            let reply = new.answer(req);
            let here = Store::open_existing(&db).unwrap();
            write(&here, &stays, &own, "late", "just now", &[]);
            return Some(reply);
        }
        None
    });
    scene.leave().done();
    assert!(done.load(Ordering::SeqCst));
    let here = scene.here();
    let who = here.account(&scene.stays).unwrap().unwrap();
    let head = here.space_head(&who, space(&scene.own())).unwrap().unwrap();
    // She was not active here any more by then, so it was not for this server
    // to judge. Her new one has it from the writers that were sent, or is
    // still to be told of it.
    let heard = writers(&scene.new.store(), &scene.own());
    let known = heard.contains(&(scene.stays.clone(), head.rev));
    let owed = here.space_owed(1000).unwrap();
    let owed = owed.iter().any(|owed| {
        matches!(owed, Owed::Repo { did, space, rev, .. }
            if *did == scene.stays && *space == scene.own() && *rev == head.rev)
    });
    assert!(known || owed, "it hears nothing of it: {heard:?}");
}

// ── A new server that cannot take them ──

#[test]
fn a_server_from_before_spaces_is_refused_before_anything_changes() {
    for (i, answer) in [
        Reply::error(501, "MethodNotImplemented", "Method Not Implemented"),
        Reply::error(404, "NotFound", "Not Found"),
        Reply::error(
            400,
            "InvalidRequest",
            "No service configured for com.atproto.space.listSpaces",
        ),
    ]
    .iter()
    .enumerate()
    {
        let scene = Scene::furnished(&format!("before-{i}"));
        let before = scene.spaces_here();
        scene.new.before_spaces(answer);
        let said =
            scene
                .leave()
                .stopped(&["is from before spaces", "is as it was", "--without-spaces"]);
        // It was not even deactivated for it.
        assert!(!said.contains("is deactivated here"), "{said}");
        scene.as_it_was(&before);
        assert_eq!(scene.new.asked("com.atproto.repo.importRepo"), 0);
        // Nor was an account made there that nobody can take away.
        assert_eq!(scene.new.asked("com.atproto.server.createAccount"), 0);
    }
}

#[test]
fn an_account_that_was_made_there_for_nothing_is_said_to_be_there() {
    // A server from before spaces that says so only to whoever is signed in.
    let scene = Scene::furnished("made-there");
    let before = scene.spaces_here();
    scene.new.twist(|req| {
        let signed_in = !req.who.is_empty();
        (req.nsid == LIST).then(|| match signed_in {
            true => Reply::error(501, "MethodNotImplemented", "Method Not Implemented"),
            false => Reply::error(401, "AuthMissing", "Authentication Required"),
        })
    });
    let stays = format!("An account for {} was made at", scene.did);
    scene
        .leave()
        .stopped(&["is from before spaces", "is as it was", &stays]);
    scene.as_it_was(&before);
    // The next run finds it, and has made none.
    let said = scene.leave().stopped(&["is from before spaces"]);
    assert!(!said.contains(&stays), "{said}");
    scene.run(&["--without-spaces"]).done();
    scene.moved();
}

#[test]
fn without_spaces_moves_and_keeps_them_here() {
    let scene = Scene::furnished("without");
    let before = scene.spaces_here_but_what_is_owed();
    let unknown = Reply::error(501, "MethodNotImplemented", "Method Not Implemented");
    scene.new.before_spaces(&unknown);
    let said = scene.run(&["--without-spaces"]).done();
    says(&said, "is still here, as --without-spaces asks");
    scene.moved();
    assert_eq!(scene.spaces_here_but_what_is_owed(), before);
    for nsid in [LIST, IMPORT, IMPORT_META] {
        assert_eq!(scene.new.asked(nsid), 0, "{nsid}");
    }
    // Finished once more without the words, it does not let go of what the new
    // server does not have.
    let ran = scene.leave();
    assert!(!ran.ok, "{}", ran.said);
    assert_eq!(scene.spaces_here_but_what_is_owed(), before);
}

#[test]
fn a_session_that_may_not_bring_them_in_is_refused_before_anything_changes() {
    let scene = Scene::furnished("app-password");
    let before = scene.spaces_here();
    scene.new.twist(|req| {
        req.nsid
            .starts_with("com.atproto.space.")
            .then(|| Reply::error(403, "InsufficientScope", "Not with an app password"))
    });
    scene.leave().stopped(&[
        "Not with an app password",
        "give the account's own",
        "is as it was",
    ]);
    scene.as_it_was(&before);
    assert_eq!(scene.new.asked("com.atproto.repo.importRepo"), 0);
}

// ── A new server that lies or fails ──

/// Whether an archive is of this space, which it names in its head.
fn names(archive: &[u8], space: &str) -> bool {
    let head = &archive[..archive.len().min(1000)];
    String::from_utf8_lossy(head).contains(space)
}

/// Has the new server answer `reply` to `nsid`, sees the move given up with
/// everything here as it was, and says what was said.
fn given_up(scene: &Scene, nsid: &'static str, reply: Reply, saying: &[&str]) -> String {
    let before = scene.spaces_here();
    // Where a repo stands is only answered so once one has been taken in: before
    // that it is asked for whatever may be there.
    let mut taken = nsid != "com.atproto.space.getLatestCommit";
    scene.new.twist(move |req| {
        taken |= req.nsid == IMPORT;
        (taken && req.nsid == nsid).then(|| reply.clone())
    });
    let said = scene.leave().stopped(saying);
    says(&said, "is active here again");
    scene.as_it_was(&before);
    scene.new.straight();
    said
}

#[test]
fn what_the_new_server_does_not_take_ends_the_move() {
    let scene = Scene::furnished("not-taken");
    let was = Had::of(&scene.here(), &scene);
    let full = Reply::error(
        500,
        "InternalServerError",
        "This server has no room left on its disk.",
    );
    given_up(
        &scene,
        IMPORT,
        full.clone(),
        &[
            "no room left on its disk",
            "could not be brought to",
            "in at:space/",
        ],
    );
    given_up(
        &scene,
        IMPORT_META,
        full.clone(),
        &[&scene.own(), "no room left"],
    );
    given_up(
        &scene,
        "com.atproto.repo.uploadBlob",
        full,
        &["no room left"],
    );
    // And once it is well, the same command does it.
    scene.leave().done();
    scene.moved();
    scene.all_there(&was);
}

#[test]
fn a_new_server_that_says_it_took_a_repo_and_did_not_is_found_out() {
    let scene = Scene::furnished("took-nothing");
    let far = scene.far();
    let before = scene.spaces_here();
    for (reply, why) in [
        (Reply::nothing(), "and then that it has none"),
        (Reply::nothing().cut(0), "and then that it has none"),
        (
            Reply::json(&json!({"a": 1})).cut(3),
            "could not be brought to",
        ),
    ] {
        let named = far.clone();
        scene.new.twist(move |req| {
            (req.nsid == IMPORT && names(&req.body, &named)).then(|| reply.clone())
        });
        scene.leave().stopped(&[&far, why, "is active here again"]);
        scene.as_it_was(&before);
    }
}

#[test]
fn a_new_server_that_took_something_else_is_found_out() {
    let latest = "com.atproto.space.getLatestCommit";
    let at = |rev: &str, data: &str| {
        Reply::json(&json!({"commit": {"rev": rev, "data": {"$bytes": data}}}))
    };
    let scene = Scene::furnished("other");
    // The digest of something else, at a time to come.
    let wrong = at("3zzzzzzzzzz22", &"A".repeat(43));
    given_up(&scene, latest, wrong, &["is not what it was sent"]);
    // A revision from before this server's.
    let early = at("3aaaaaaaaaa22", &"A".repeat(43));
    given_up(&scene, latest, early, &["its clock may be slow"]);
    for unreadable in [
        Reply::json(&json!({})),
        at("not a revision", &"A".repeat(43)),
        at("3zzzzzzzzzz22", "AAAA"),
        Reply::error(500, "InternalServerError", "Internal Server Error"),
    ] {
        given_up(&scene, latest, unreadable, &["could not be brought to"]);
    }
    // A blob that it has by another name.
    let blob = Cid::of_raw(b"something else").to_string();
    let other = Reply::json(&json!({"blob": {
        "$type": "blob", "ref": {"$link": blob}, "mimeType": "image/png", "size": 5,
    }}));
    given_up(
        &scene,
        "com.atproto.repo.uploadBlob",
        other,
        &["for another"],
    );
}

#[test]
fn settings_that_the_new_server_writes_itself_are_no_difference() {
    // It publishes the policy again in the authority's repo, with a time of its
    // own or in the reference's own words, so the digest is not ours.
    let scene = Scene::furnished("settings");
    let was = Had::of(&scene.here(), &scene);
    let new = scene.new.clone();
    let (own, did) = (scene.own(), scene.did.clone());
    let changed = Arc::new(AtomicUsize::new(0));
    let count = changed.clone();
    scene.new.twist(move |req| {
        let mine = req.nsid == IMPORT && names(&req.body, &own);
        if !mine {
            return None;
        }
        let reply = new.answer(req);
        let store = new.store();
        let hosted = store.hosted_space(space(&own)).unwrap().unwrap();
        // Its policy is another by now, and what is published of it too.
        let policy = solarpds_space::Policy::Member {
            public_read: true,
            public_write: false,
            apps: solarpds_space::Apps::Any,
            publish_policy: true,
            publish_members: true,
        };
        while_active(&store, &did, || {
            store.space_update(&hosted, &policy, now()).unwrap();
        });
        assert!(records(&store, &did, &own).unwrap().len() > 1);
        count.fetch_add(1, Ordering::SeqCst);
        Some(reply)
    });
    scene.leave().done();
    assert_eq!(changed.load(Ordering::SeqCst), 1);
    scene.moved();
    assert_eq!(Had::of(&scene.new.store(), &scene).far, was.far);
}

#[test]
fn the_authoritys_own_records_must_all_be_there() {
    // Where the settings differ, the rest is looked at all the same.
    let scene = Scene::furnished("own-lost");
    let before = scene.spaces_here();
    let (new, own, did) = (scene.new.clone(), scene.own(), scene.did.clone());
    scene.new.twist(move |req| {
        if req.nsid != IMPORT || !names(&req.body, &own) {
            return None;
        }
        let reply = new.answer(req);
        let store = new.store();
        while_active(&store, &did, || {
            write(&store, &did, &own, "one", "something else", &[]);
        });
        Some(reply)
    });
    scene.leave().stopped(&["is not what it was sent"]);
    scene.as_it_was(&before);
}

#[test]
fn a_directory_that_refuses_leaves_everything_as_it_was() {
    let scene = Scene::furnished("refused");
    let before = scene.spaces_here();
    let was = Had::of(&scene.here(), &scene);
    scene.directory.twist(|req| {
        (req.method == "POST").then(|| Reply::error(400, "InvalidRequest", "Not like this"))
    });
    let said = scene.leave().stopped(&["is active here again"]);
    says(&said, "did not take the operation");
    scene.as_it_was(&before);
    scene.directory.straight();
    scene.leave().done();
    scene.moved();
    scene.all_there(&was);
}

// ── Cut off, and run again ──

fn wait_until(what: &str, mut so: impl FnMut() -> bool) {
    let since = Instant::now();
    while !so() {
        assert!(
            since.elapsed() < Duration::from_secs(60),
            "{what} did not come"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_run_killed_before_the_operation_can_be_run_again() {
    let scene = Scene::furnished("killed");
    let was = Had::of(&scene.here(), &scene);
    let before = scene.spaces_here();
    for nsid in [
        IMPORT_META,
        IMPORT,
        "com.atproto.repo.uploadBlob",
        "com.atproto.repo.listMissingBlobs",
    ] {
        let reached = Arc::new(AtomicBool::new(false));
        let (flag, new) = (reached.clone(), scene.new.clone());
        scene.new.twist(move |req| {
            (req.nsid == nsid).then(|| {
                flag.store(true, Ordering::SeqCst);
                new.answer(req).hanging(0)
            })
        });
        let mut child = scene
            .command(&[])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        wait_until(nsid, || reached.load(Ordering::SeqCst));
        std::thread::sleep(Duration::from_millis(50));
        child.kill().unwrap();
        child.wait().unwrap();
        // It could not make the account active again, being killed; nothing of
        // its spaces is gone.
        assert_eq!(scene.spaces_here(), before, "{nsid}");
        assert_eq!(scene.directory.log(&scene.did).len(), 1);
    }
    scene.new.straight();
    scene.leave().done();
    scene.moved();
    scene.all_there(&was);
}

#[test]
fn a_move_that_stopped_after_the_operation_is_finished_by_running_it_again() {
    // The new server does not make the account active; the next time it does.
    let scene = Scene::furnished("activate");
    let was = Had::of(&scene.here(), &scene);
    let ill = Reply::error(500, "InternalServerError", "Internal Server Error");
    let activate = "com.atproto.server.activateAccount";
    scene
        .new
        .twist(move |req| (req.nsid == activate).then(|| ill.clone()));
    scene
        .leave()
        .stopped(&["is not active yet", "run this same command again"]);
    // It is nowhere active, and still the host here as far as this server knows.
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert!(members(&scene.here(), &scene.own()).is_some());
    scene.new.straight();
    scene.new.asked(IMPORT);
    let said = scene.leave().done();
    says(&said, "already: finishing the move");
    assert_eq!(scene.new.asked(IMPORT), 0, "nothing is sent a second time");
    scene.moved();
    scene.all_there(&was);
    assert_eq!(members(&scene.here(), &scene.own()), None);
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
    // Once more does no harm.
    scene.leave().done();
    scene.moved();
}

#[test]
fn an_answer_the_directory_lost_is_made_up_for() {
    let scene = Scene::furnished("lost");
    let was = Had::of(&scene.here(), &scene);
    let (taken, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            taken.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
        }
        (taken.log(&did).len() > 1).then(|| Reply::error(500, "Error", "ill"))
    });
    let ran = scene.leave();
    assert!(!ran.ok, "{}", ran.said);
    says(&ran.said, "stays deactivated here");
    says(&ran.said, "running this same command again");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    // Not let go of while it is not known.
    assert!(members(&scene.here(), &scene.own()).is_some());
    scene.directory.straight();
    scene.leave().done();
    scene.moved();
    scene.all_there(&was);
    assert_eq!(members(&scene.here(), &scene.own()), None);
}

/// Has the directory refuse the operation, show nothing of it the five times it is read
/// back, so that the refusal is believed, and from then on answer nothing.
/// `meanwhile` is what somebody else does before it refuses.
fn refuses_and_falls_silent(scene: &Scene, mut meanwhile: impl FnMut() + Send + 'static) {
    let mut asked = None;
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            meanwhile();
            asked = Some(0);
            return Some(Reply::error(400, "InvalidRequest", "Not like this"));
        }
        let asked = asked.as_mut()?;
        *asked += 1;
        (*asked > 5).then(|| Reply::error(500, "Error", "ill"))
    });
}

#[test]
fn an_account_is_active_again_if_nobody_else_has_moved_it() {
    let scene = Scene::furnished("silent");
    let before = scene.spaces_here();
    refuses_and_falls_silent(&scene, || {});
    scene
        .leave()
        .stopped(&["is active here again", "The directory could not be asked"]);
    scene.directory.straight();
    scene.as_it_was(&before);
}

#[test]
fn an_account_that_another_run_has_moved_is_not_made_active_here() {
    let scene = Scene::furnished("silent-moved");
    let (path, did) = (scene.dir.file("here.db"), scene.did.clone());
    // As the other run leaves the document here once it is done.
    refuses_and_falls_silent(&scene, move || {
        let here = Store::open_existing(&path).unwrap();
        let who = here.account(&did).unwrap().unwrap();
        let doc = here.did_doc(&who).unwrap().unwrap();
        let text = String::from_utf8_lossy(&doc).into_owned();
        assert!(text.contains("here.test"), "{text}");
        let mut doc = doc;
        let at = text.find("here.test").unwrap();
        doc[at..at + 4].copy_from_slice(b"away");
        here.set_identity(&did, Some("mover.test"), &doc, now())
            .unwrap();
    });
    let said = scene.leave().stopped(&["stays deactivated here"]);
    says(&said, "another run has finished a move");
    assert!(!said.contains("solarpds activate here.db") || said.contains("Should this"));
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
}

#[test]
fn whoever_was_deactivated_before_is_told_so_however_the_move_ends() {
    let still = "is still deactivated here, from before this run, and takes no writes";
    let made = "com.atproto.server.createAccount";
    let refuse = |scene: &Scene| {
        scene.new.twist(move |req| {
            (req.nsid == made).then(|| Reply::error(400, "InvalidInviteCode", "Invited only"))
        });
    };
    let scene = Scene::new("off-before");
    scene.here().deactivate(&scene.did, now()).unwrap();
    refuse(&scene);
    let activate = format!("solarpds activate here.db {}", scene.did);
    scene.leave().stopped(&["Invited only", still, &activate]);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    // One that was active is as it was, and there is nothing to say of it.
    let scene = Scene::new("on-before");
    refuse(&scene);
    let said = scene.leave().stopped(&["Invited only"]);
    assert!(!said.contains("deactivated here"), "{said}");
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
}

#[test]
fn a_server_that_the_account_is_not_at_does_not_have_it_finished_there() {
    let scene = Scene::furnished("elsewhere");
    let activate = "com.atproto.server.activateAccount";
    scene
        .new
        .twist(move |req| (req.nsid == activate).then(|| Reply::error(500, "Error", "ill")));
    assert!(!scene.leave().ok);
    scene.new.straight();
    // Another server, which knows the account from some other time.
    let other = Pds::start(&scene.dir, "third", &scene.directory);
    let car = scene.dir.file("copy.car");
    let mut file = std::fs::File::create(&car).unwrap();
    scene.here().export_repo(&scene.did, &mut file).unwrap();
    let options = solarpds_store::ImportOptions {
        deactivated: true,
        ..Default::default()
    };
    let mut file = std::fs::File::open(&car).unwrap();
    other.store().import_repo(&mut file, &options).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x33; 32]).unwrap();
    let there = other.store();
    there.set_signing_key(&scene.did, &key).unwrap();
    let who = there.account(&scene.did).unwrap().unwrap();
    there.set_kem_key(&who, &[0x34; 32]).unwrap();
    drop(there);
    let refused = || {
        let mut args = scene.command(&[]);
        args.args(["--to", &other.url]);
        Ran::of(&args.output().unwrap()).stopped(&[
            &format!("the PLC directory names {} for", scene.new.url),
            &format!("{} is not that server", other.url),
        ]);
    };
    refused();
    // Nor if it says that it is found at the address of the other: it does not
    // have the key.
    let (at, there) = (scene.new.url.clone(), other.clone());
    other.twist(move |req| {
        (req.nsid == "com.atproto.identity.getRecommendedDidCredentials").then(|| {
            let mut reply = there.answer(req);
            let mut says: Json = serde_json::from_slice(&reply.body).unwrap();
            says["services"]["atproto_pds"]["endpoint"] = json!(at);
            reply.body = says.to_string().into_bytes();
            reply
        })
    });
    refused();
    assert_eq!(other.asked(activate), 0);
    assert_eq!(active(&other.store(), &scene.did), Some(false));
    // And of one that is active here, nobody is asked for a session.
    scene.leave().done();
    scene.here().activate(&scene.did, now()).unwrap();
    scene.new.asked("com.atproto.server.createSession");
    scene
        .leave()
        .stopped(&["rotation keys do not include this store's"]);
    assert_eq!(scene.new.asked("com.atproto.server.createSession"), 0);
}

#[test]
fn a_new_server_that_lost_a_space_does_not_have_it_let_go_of_here() {
    let scene = Scene::furnished("lost-there");
    let before = scene.spaces_here_but_what_is_owed();
    let moved = Arc::new(AtomicBool::new(false));
    let flag = moved.clone();
    let far = scene.far();
    scene.new.twist(move |req| {
        if req.nsid == "com.atproto.server.activateAccount" {
            flag.store(true, Ordering::SeqCst);
        }
        // From then on it says nothing of the space, nor if it is asked for it.
        match req.nsid.as_str() {
            _ if !flag.load(Ordering::SeqCst) => None,
            LIST => Some(Reply::json(&json!({"spaces": [{"space": far}]}))),
            EXPORT_META => Some(Reply::error(400, "SpaceNotFound", "Space not found")),
            _ => None,
        }
    });
    scene.leave().stopped(&[
        "does not have",
        &scene.own(),
        "have not been let go of here",
    ]);
    assert!(moved.load(Ordering::SeqCst));
    scene.moved();
    assert_eq!(scene.spaces_here_but_what_is_owed(), before);
    scene.new.straight();
    scene.leave().done();
    assert_eq!(members(&scene.here(), &scene.own()), None);
}

// ── Spaces deleted here ──

#[test]
fn a_space_deleted_here_is_deleted_there_too() {
    // The new server has it from a time the account was there before.
    let scene = Scene::furnished("deleted");
    let own = scene.own();
    // A move that is given up leaves what it had sent at the other server.
    given_up(
        &scene,
        "com.atproto.repo.listMissingBlobs",
        Reply::error(500, "InternalServerError", "Internal Server Error"),
        &[],
    );
    let ill = Reply::error(400, "InvalidRequest", "Not like this");
    scene
        .directory
        .twist(move |req| (req.method == "POST").then(|| ill.clone()));
    assert!(!scene.leave().ok);
    scene.directory.straight();
    assert!(members(&scene.new.store(), &own).is_some());
    // And one that was only ever there, of which nothing is known here.
    let theirs = room(&scene.did, "only-there");
    let new = scene.new.store();
    while_active(&new, &scene.did, || {
        found(&new, &scene.did, &theirs, &[], false);
    });
    let here = scene.here();
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    drop(here);

    let said = scene.leave().done();
    says(
        &said,
        &format!("{own} was deleted here, and is deleted there too"),
    );
    scene.moved();
    assert_eq!(members(&scene.new.store(), &own), None);
    let stays = format!("in {theirs} that is not here: it stays there as it is");
    says(&said, &stays);
    assert!(members(&scene.new.store(), &theirs).is_some());
}

#[test]
fn what_is_deleted_here_is_asked_after_before_anything_is_final() {
    // It has no other space. Whether the new server has that one is asked while
    // the account can still not be used there.
    let scene = Scene::new("deleted-only");
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[], false);
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    drop(here);
    let before = scene.spaces_here();
    scene.new.twist(|req| {
        (req.nsid == LIST).then(|| Reply::error(500, "InternalServerError", "not today"))
    });
    scene
        .leave()
        .stopped(&["not today", "is active here again"]);
    scene.as_it_was(&before);
    // Unless none of it is to go along.
    scene.new.asked(LIST);
    scene.run(&["--without-spaces"]).done();
    assert_eq!(scene.new.asked(LIST), 0);
    scene.moved();
}

// ── What stays here ──

/// In which spaces it is known here that what the account has there went along.
fn went_along(scene: &Scene) -> Vec<String> {
    let here = scene.here();
    let who = here.account(&scene.did).unwrap().unwrap();
    let mut all = Vec::new();
    here.spaces_here(&who, &mut |space| all.push(space.to_owned()))
        .unwrap();
    all.retain(|uri| {
        let known = here.space_same(&who, space(uri)).unwrap();
        known.is_some_and(|known| known.went && known.server == scene.new.url)
    });
    all
}

#[test]
fn whoever_leaves_is_told_what_stays_here() {
    let scene = Scene::furnished("told");
    let said = scene.leave().done();
    let last = said.lines().rev().take(2).collect::<Vec<_>>().join("\n");
    for words in [
        &format!(
            "a copy of what {} had in 2 spaces stays in here.db",
            scene.did
        ),
        "no command removes it",
        &format!("if {} comes home with move-in, what", scene.did),
    ] {
        says(&last, words);
    }
    assert_eq!(went_along(&scene).len(), 2);
    // An account that was in none is told nothing of them.
    let scene = Scene::new("told-nothing");
    let said = scene.leave().done();
    assert!(!said.contains("a copy of what"), "{said}");
}

/// What was sent is known to have been the same there, whatever the new server
/// says of it later. But a space that it does not list is not let go of, and what
/// others write in it here stays its host's to hear.
#[test]
fn nothing_is_taken_for_gone_along_while_a_space_is_kept_back() {
    let scene = Scene::furnished("kept-back");
    let own = scene.own();
    let far = scene.far();
    let (new, moved) = (scene.new.clone(), AtomicBool::new(false));
    let list = json!({"spaces": [{"space": far}]});
    scene.new.twist(move |req| match req.nsid.as_str() {
        "com.atproto.server.activateAccount" => {
            moved.store(true, Ordering::SeqCst);
            Some(new.answer(req))
        }
        LIST if moved.load(Ordering::SeqCst) => Some(Reply::json(&list)),
        EXPORT_META if moved.load(Ordering::SeqCst) => {
            Some(Reply::error(400, "SpaceNotFound", "Space not found"))
        }
        _ => None,
    });
    scene
        .leave()
        .stopped(&["is not let go of here", "have not been let go of here"]);
    assert!(members(&scene.here(), &own).is_some());
    let kept = went_along(&scene);
    assert_eq!(kept.len(), 2);
    let said = scene.run(&["--let-go", &own]).done();
    assert_eq!(went_along(&scene), kept, "{said}");
    assert_eq!(members(&scene.here(), &own), None);
    // Named once more it does no harm.
    scene.run(&["--let-go", &own]).done();
}

#[test]
fn only_a_space_of_its_own_can_be_let_go_of() {
    let scene = Scene::furnished("not-its-own");
    let before = scene.spaces_here();
    for (space, why) in [
        (scene.far(), "that is not a space of"),
        (room(&scene.stays, "own"), "that is not a space of"),
        ("own".into(), "which is not the name of a space"),
    ] {
        scene.run(&["--let-go", &space]).stopped(&[why]);
    }
    scene.as_it_was(&before);
}

// ── Two accounts of one server ──

#[test]
fn who_stays_goes_on_in_the_space_of_who_leaves() {
    // The one who stays has a space too, in which the one who leaves writes.
    let scene = Scene::furnished("two");
    let theirs = room(&scene.stays, "theirs");
    let store = scene.here();
    found(&store, &scene.stays, &theirs, &[&scene.did], false);
    write(&store, &scene.did, &theirs, "guest", "hello", &[]);
    write(&store, &scene.stays, &theirs, "host", "welcome", &[]);
    drop(store);
    scene.leave().done();
    scene.moved();
    let here = scene.here();
    // Their space stays as it was, and theirs.
    let members = members(&here, &theirs).unwrap();
    assert!(members.contains(&scene.did), "{members:?}");
    assert_eq!(notes(&here, &scene.stays, &theirs), ["host"]);
    assert_eq!(active(&here, &scene.stays), Some(true));
    // The guest's repo is at the guest's server now.
    assert_eq!(notes(&scene.new.store(), &scene.did, &theirs), ["guest"]);
    // The one who stays writes on in the space of the one who left, and that is
    // owed to its new host.
    write(
        &here,
        &scene.stays,
        &scene.own(),
        "four",
        "are you there?",
        &[],
    );
    let owed = owed_elsewhere(&here);
    assert!(
        owed.contains(&(scene.stays.clone(), scene.own())),
        "{owed:?}"
    );
    assert!(!owed.contains(&(scene.stays.clone(), theirs)), "{owed:?}");
}

#[test]
fn an_account_that_comes_home_has_what_it_wrote_away() {
    // Out with its spaces, written to there, and back in by `move-in`.
    let scene = Scene::furnished("home");
    scene.leave().done();
    let (own, far) = (scene.own(), scene.far());
    let new = scene.new.store();
    write(&new, &scene.did, &own, "away", "from the other side", &[]);
    write(&new, &scene.did, &far, "away", "from the other side", &[]);
    let late = "did:plc:latelatelatelatelatelate";
    enrol(&new, &own, &[late]);
    let url = scene.new.url.clone();
    let back = |more: &[&str]| {
        let mut args = vec![
            "move-in",
            "here.db",
            "--from",
            &url,
            "--handle",
            "mover.test",
            "--password",
            "the-password",
            "--hostname",
            "here.test",
            "--plc",
            &scene.directory.url,
        ];
        args.extend(more);
        Ran::of(&solarpds(&scene.dir, &args).output().unwrap())
    };
    back(&[]).done();
    back(&["--token", "x"]).done();
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert_eq!(notes(&here, &scene.did, &own), ["away", "one"]);
    assert_eq!(notes(&here, &scene.did, &far), ["away", "two"]);
    let members = members(&here, &own).unwrap();
    assert!(members.contains(&late.to_owned()), "{members:?}");
    // This server is the host again of the one who stayed, and judges for it.
    write(&here, &scene.stays, &own, "five", "welcome back", &[]);
    let owed = owed_elsewhere(&here);
    assert!(!owed.contains(&(scene.stays.clone(), own)), "{owed:?}");
}

#[test]
fn the_identity_names_the_new_servers_key_for_spaces() {
    let scene = Scene::furnished("key");
    scene.leave().done();
    let new = scene.new.store();
    let who = new.account(&scene.did).unwrap().unwrap();
    let kept = new.kem_key(&who).unwrap().unwrap();
    let public = SigningKey::from_bytes(Curve::P256, &kept).unwrap().public();
    assert_eq!(
        scene.directory.key(&scene.did, "atproto_kem"),
        Some(public.to_did_key())
    );
}
