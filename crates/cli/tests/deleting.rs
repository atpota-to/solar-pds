//! `solarpds delete-account`: what it refuses and why, what it says, that it goes on after it
//! was cut off, and what a server that runs on the store has of the account from then on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod upkeep;

use solarpds_store::{RecordWrite, Stand};
use std::process::Stdio;
use upkeep::{
    Scene, app_password, dripping, hand_out, key, nobody, now, open, says, says_not, until,
};

const HOUR: u64 = 3_600_000_000;

/// An account that has moved away and is not active here any more.
fn moved(scene: &Scene, handle: &str) -> String {
    let did = scene.account(handle);
    scene.moves_away(&did);
    scene.store().deactivate(&did, now()).unwrap();
    did
}

#[test]
fn an_account_that_moved_away_is_deleted_and_the_rest_stays() {
    let scene = Scene::new("delete");
    // The first one is the owner of the box.
    let stays = scene.account("bob.example.org");
    let gone = moved(&scene, "ann.example.org");
    let said = scene
        .run(&["delete-account", "s.db", &gone, "--yes"])
        .done();
    says(&said, &format!("{gone} is deleted"));
    says(&said, "Copies of this store have it all still");
    says_not(&said, "old server");
    says_not(&said, "owner of this box");
    let listed = scene.bare(&["accounts", "s.db"]).done();
    says(&listed, &format!("{gone}  (deleted)"));
    says(&listed, &format!("{stays}  bob.example.org"));
    says_not(&listed, "ann.example.org");
    // Again it is known, and nobody is asked.
    scene.asked();
    let said = scene
        .run(&["delete-account", "s.db", &gone, "--yes"])
        .done();
    says(&said, "was deleted here before, and nothing is left");
    assert!(scene.asked().is_empty());
    // It cannot be made active, nor is there one to do anything else with.
    for command in ["activate", "deactivate", "app-password", "password"] {
        scene
            .bare(&[command, "s.db", &gone])
            .stopped(&["no", &gone]);
    }
}

/// What goes is shown first, and nothing goes but by a yes that is typed, or given
/// beforehand.
#[test]
fn nothing_is_deleted_unless_somebody_says_yes_to_what_goes() {
    let scene = Scene::new("delete-asks");
    let did = scene.account("ann.example.org");
    let note = common::record_bytes("a note");
    let write = |rkey| {
        let create = RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey,
            record: &note,
        };
        scene.store().write(&did, &[create], now()).unwrap();
    };
    write("one");
    // Once the other server stood where this one did. That says nothing of what was written
    // since, which a tool may have taken there.
    let there = "https://there.test";
    let store = scene.store();
    let account = store.account(&did).unwrap().unwrap();
    let stand = Stand {
        commit: account.commit,
        rev: account.rev,
    };
    store.stands_elsewhere(&account, there, stand).unwrap();
    write("two");
    scene.moves_away(&did);
    scene.store().deactivate(&did, now()).unwrap();
    let delete = ["delete-account", "s.db", &did];
    for answer in ["", "no\n", "y\n"] {
        let said = scene.run_saying(&delete, answer);
        let said = said.stopped(&["This goes for good:", "nothing was changed"]);
        says(&said, &format!("{did}  ann.example.org"));
        says(&said, "2 records");
        says(&said, "Its DID names https://there.test");
        says(&said, "is not known here");
        assert!(scene.store().account(&did).unwrap().is_some());
    }
    // It is known where this very store has sent it.
    let account = store.account(&did).unwrap().unwrap();
    store.sending_elsewhere(&account, there).unwrap();
    store.arrived_elsewhere(&account, there).unwrap();
    let said = scene.run_saying(&delete, "yes\n").done();
    says(&said, "to which all of its posts were sent from here");
    says(&said, &format!("{did} is deleted"));

    // Where nobody could write to it any more, that is said.
    let did = scene.account("bob.example.org");
    scene.store().deactivate(&did, now()).unwrap();
    let args = ["delete-account", "s.db", &did, "--still-named-here"];
    let said = scene.run(&args).stopped(&["nothing was changed"]);
    says(&said, "nobody can write to it anywhere afterwards");
}

#[test]
fn whose_box_it_was_is_told_that_it_is_nobodys() {
    let scene = Scene::new("delete-owner");
    let gone = moved(&scene, "ann.example.org");
    scene.bare(&["owner", "s.db", &gone]).done();
    let said = scene
        .run(&["delete-account", "s.db", &gone, "--yes"])
        .done();
    says(&said, "it was the owner of this box");
    let said = scene.bare(&["owner", "s.db"]).done();
    says(&said, "nobody is the owner of this box");
    scene
        .bare(&["owner", "s.db", &gone])
        .stopped(&["no account", &gone]);
}

#[test]
fn an_account_that_lives_here_is_not_deleted() {
    let scene = Scene::new("delete-lives");
    let did = scene.account("ann.example.org");
    let delete = ["delete-account", "s.db", &did, "--yes"];
    scene.asked();
    scene.run(&delete).stopped(&[&did, "active"]);
    scene
        .run(&[
            "delete-account",
            "s.db",
            &did,
            "--yes",
            "--still-named-here",
        ])
        .stopped(&[&did, "active"]);
    assert!(scene.asked().is_empty());
    scene
        .run(&["delete-account", "s.db", "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"])
        .stopped(&["no account"]);
    // Inactive, but the DID names it here still.
    scene.store().deactivate(&did, now()).unwrap();
    scene
        .run(&delete)
        .stopped(&["names the account here", "--still-named-here"]);
    assert!(scene.store().account(&did).unwrap().is_some());
    // Nor where nobody can say.
    scene
        .bare(&["delete-account", "s.db", &did, "--plc", &nobody()])
        .stopped(&["asking the PLC directory", "--still-named-here"]);
    assert!(scene.store().account(&did).unwrap().is_some());
    // Unless that is said, and then nobody is asked.
    scene
        .bare(&[
            "delete-account",
            "s.db",
            &did,
            "--yes",
            "--still-named-here",
        ])
        .done();
    assert!(scene.asked().iter().all(|line| line.starts_with("GET")));
    assert!(scene.store().account(&did).unwrap().is_none());
}

#[test]
fn an_account_with_a_door_open_or_an_operation_on_its_way_is_not_deleted() {
    let scene = Scene::new("delete-out");
    let did = scene.account("ann.example.org");
    open(&scene, &did, Some("https://there.test"), now());
    hand_out(&scene, &did);
    let delete = ["delete-account", "s.db", &did, "--yes"];
    scene.run(&delete).stopped(&["a door is open"]);
    // The door is over, and whoever has the operation can still send it.
    let later = |scene: &Scene| scene.store().clear_doors(now() + 2 * HOUR).unwrap();
    assert_eq!(later(&scene), std::slice::from_ref(&did));
    let said = scene.run(&delete).stopped(&["solarpds let-out", "--close"]);
    says(&said, "--forget");
    assert!(scene.store().account(&did).unwrap().is_some());
    // The key of the operation is one that is not here, so once it is let go of the DID as
    // it is counts, and that names the account here.
    let forget = ["delete-account", "s.db", &did, "--yes", "--forget"];
    scene.run(&forget).stopped(&["names the account here"]);
    let said = scene
        .run(&[
            "delete-account",
            "s.db",
            &did,
            "--forget",
            "--still-named-here",
            "--yes",
        ])
        .done();
    says(
        &said,
        "`solarpds let-out` is let go of. Whoever has it can still send it",
    );
    assert!(scene.store().operations().unwrap().is_empty());
}

#[test]
fn what_was_on_its_way_and_has_landed_is_settled_first() {
    let scene = Scene::new("delete-settled");
    let did = scene.account("ann.example.org");
    open(&scene, &did, Some("https://there.test"), now());
    hand_out(&scene, &did);
    let store = scene.store();
    let kept = store.before(&did).unwrap().operation.unwrap();
    let op = solarpds_drisl::Value::decode(kept.signed.bytes()).unwrap();
    store.clear_doors(now() + 2 * HOUR).unwrap();
    scene.plc.take(&did, &op);
    let said = scene.run(&["delete-account", "s.db", &did, "--yes"]).done();
    says(&said, &format!("{did} is deleted"));
    says_not(&said, "let go of");
}

#[test]
fn an_operation_that_has_landed_can_be_let_go_of_as_well() {
    let scene = Scene::new("delete-landed");
    let did = scene.account("ann.example.org");
    open(&scene, &did, Some("https://there.test"), now());
    hand_out(&scene, &did);
    let store = scene.store();
    let kept = store.before(&did).unwrap().operation.unwrap();
    let op = solarpds_drisl::Value::decode(kept.signed.bytes()).unwrap();
    store.clear_doors(now() + 2 * HOUR).unwrap();
    scene.plc.take(&did, &op);
    let forget = ["delete-account", "s.db", &did, "--yes", "--forget"];
    says(&scene.run(&forget).done(), &format!("{did} is deleted"));
}

#[test]
fn whoever_came_in_by_a_door_is_told_what_the_old_server_may_have_signed() {
    let scene = Scene::new("delete-door-in");
    let store = scene.store();
    let words = "its old server may have signed an operation that names this server";
    let then = now() - 3 * HOUR;
    // One came here and was used, was at home elsewhere again, and the door is over. No
    // server has cleared its row.
    let [did, other] = scene.accounts_of(2, then).try_into().unwrap();
    scene.moves_away(&did);
    store.deactivate(&did, then).unwrap();
    let pass = open(&scene, &did, None, then);
    assert!(store.enter_door(&did, &pass, then + 1).unwrap().is_some());
    let said = scene.run(&["delete-account", "s.db", &did, "--yes"]).done();
    says(&said, words);
    says(&said, "solarpds recover");
    // Of another the door is long gone, but its DID never named the key that it has here.
    store.set_signing_key(&other, &key(60)).unwrap();
    store.deactivate(&other, then).unwrap();
    let said = scene
        .run(&["delete-account", "s.db", &other, "--yes"])
        .done();
    says(&said, words);
}

#[test]
fn a_run_that_was_cut_off_is_gone_on_with() {
    let scene = Scene::new("delete-cut");
    let did = moved(&scene, "ann.example.org");
    // Enough that it takes some time.
    let store = scene.store();
    store.activate(&did, now()).unwrap();
    for n in 0..60 {
        let mut all = Vec::new();
        for m in 0..200 {
            let text = format!("{n} {m} {}", "x".repeat(300));
            all.push((format!("r{n:03}x{m:03}"), common::record_bytes(&text)));
        }
        let writes: Vec<_> = all
            .iter()
            .map(|(rkey, record)| RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey,
                record,
            })
            .collect();
        store.write(&did, &writes, now()).unwrap();
    }
    store.deactivate(&did, now()).unwrap();
    drop(store);
    let mut command = scene.command(&[
        "delete-account",
        "s.db",
        &did,
        "--yes",
        "--still-named-here",
    ]);
    let mut child = command.stdout(Stdio::null()).spawn().unwrap();
    let store = scene.store();
    until("it is deleted", || {
        !store.deleted_accounts().unwrap().is_empty()
    });
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(store.deleted_accounts().unwrap(), [(did.clone(), true)]);
    let listed = scene.bare(&["accounts", "s.db"]).done();
    says(&listed, "not all of it is gone");
    let said = scene
        .bare(&["delete-account", "s.db", &did, "--yes"])
        .done();
    says(&said, "That goes on now");
    assert_eq!(store.deleted_accounts().unwrap(), [(did.clone(), false)]);
    let listed = scene.bare(&["accounts", "s.db"]).done();
    says_not(&listed, "not all of it is gone");
}

#[test]
fn the_directory_that_the_server_goes_by_is_asked_if_none_is_named() {
    let scene = Scene::new("delete-served");
    let did = moved(&scene, "ann.example.org");
    let server = scene.serve();
    until("the server has noted what it goes by", || {
        scene.store().served().unwrap().is_some()
    });
    drop(server);
    scene.asked();
    scene
        .bare(&["delete-account", "s.db", &did, "--yes"])
        .done();
    assert_eq!(scene.asked(), [format!("GET /{did}/log")]);
}

#[test]
fn a_server_that_runs_has_nobody_there_from_then_on() {
    let scene = Scene::new("delete-running");
    let did = scene.account("ann.example.org");
    let stays = scene.account("bob.example.org");
    let store = scene.store();
    let password = app_password(&store, &did);
    let others = app_password(&store, &stays);
    let server = scene.serve();
    let (access, refresh) = server.sign_in(&did, &password);
    let (other, _) = server.sign_in(&stays, &others);
    assert_eq!(server.post(&did, &access).0, 200);
    let session = "/xrpc/com.atproto.server.getSession";
    assert_eq!(server.ask("GET", session, &access, "").0, 200);
    scene.moves_away(&did);
    store.deactivate(&did, now()).unwrap();
    scene.run(&["delete-account", "s.db", &did, "--yes"]).done();

    // Nobody can go on with what they had, or sign in.
    let (status, _, said) = server.ask("GET", session, &access, "");
    assert_eq!(
        (status, said["error"].as_str()),
        (400, Some("InvalidToken")),
        "{said}"
    );
    let refreshing = "/xrpc/com.atproto.server.refreshSession";
    let (status, _, said) = server.ask("POST", refreshing, &refresh, "");
    assert!((400..=401).contains(&status), "{status} {said}");
    let body = serde_json::json!({"identifier": did, "password": password}).to_string();
    let sign_in = "/xrpc/com.atproto.server.createSession";
    assert_eq!(server.ask("POST", sign_in, "", &body).0, 401);
    assert!((400..=401).contains(&server.post(&did, &access).0));
    // Nor read it.
    let repo = format!("/xrpc/com.atproto.sync.getRepo?did={did}");
    let (status, said) = server.get(&repo);
    assert_eq!(
        (status, said["error"].as_str()),
        (400, Some("RepoNotFound"))
    );
    let (_, said) = server.get("/xrpc/com.atproto.sync.listRepos");
    let repos = said["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 1, "{said}");
    // The others go on.
    assert_eq!(server.ask("GET", session, &other, "").0, 200);
    assert_eq!(server.post(&stays, &other).0, 200);
}

#[test]
fn a_directory_that_drips_is_not_waited_for_when_nobody_asks_it() {
    let scene = Scene::new("delete-drip");
    let did = moved(&scene, "ann.example.org");
    let args = [
        "delete-account",
        "s.db",
        &did,
        "--yes",
        "--still-named-here",
    ];
    let began = std::time::Instant::now();
    let mut all = args.to_vec();
    let url = dripping();
    all.extend(["--plc", &url]);
    scene.bare(&all).done();
    assert!(began.elapsed() < std::time::Duration::from_secs(5));
}
