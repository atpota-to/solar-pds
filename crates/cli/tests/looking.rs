//! The look at the identities of the accounts: as the server starts, before a store that wakes
//! takes writes, and beside a request. That it finds what somebody has to see to, and that
//! nobody waits for a directory that does not answer.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod upkeep;

use solarpds_drisl::Value;
use std::time::{Duration, Instant};
use upkeep::{
    Scene, Server, app_password, dripping, hand_out, nobody, now, open, says, says_not, until,
};

const ELSEWHERE: &str = "names another key than the one here, at https://there.test";

/// Has a server note what it goes by, as one that ran once has.
fn noted(scene: &Scene, plc: &str) {
    let server = scene.serve_by(plc);
    until("the server has noted what it goes by", || {
        let served = scene.store().served().unwrap();
        served.is_some_and(|served| served.directory == plc)
    });
    drop(server);
}

/// Answers somebody at once, whatever else the server is at.
#[track_caller]
fn answers_at_once(server: &Server) {
    let asked = Instant::now();
    assert_eq!(server.get("/xrpc/com.atproto.sync.listRepos").0, 200);
    assert!(asked.elapsed() < Duration::from_secs(1));
}

#[test]
fn an_account_whose_did_names_another_server_takes_no_writes_once_that_is_seen() {
    let scene = Scene::new("look-start");
    let did = scene.account("ann.example.org");
    let stays = scene.account("bob.example.org");
    let store = scene.store();
    let passwords = [&did, &stays].map(|did| app_password(&store, did));
    scene.moves_away(&did);
    let server = scene.serve();
    server.says(&format!("{did} {ELSEWHERE}"));
    says_not(&server.log(), &stays);
    let (access, _) = server.sign_in(&did, &passwords[0]);
    let (status, head, said) = server.post(&did, &access);
    assert_eq!(status, 503, "{said}");
    says(&head, "retry-after: ");
    let (other, _) = server.sign_in(&stays, &passwords[1]);
    assert_eq!(server.post(&stays, &other).0, 200);
    let listed = scene.bare(&["accounts", "s.db"]).done();
    says(&listed, "takes no writes: ");
    says(&listed, ELSEWHERE);
    says(&listed, "nothing to see to");
    drop(server);

    // Said again at every start, at once and by what the store has.
    let server = scene.serve_by(&nobody());
    server.says(&format!("{did}: takes no writes: "));
}

#[test]
fn a_directory_that_nobody_is_at_is_said_once_and_keeps_nobody_from_writing() {
    let scene = Scene::new("look-nobody");
    let did = scene.account("ann.example.org");
    let password = app_password(&scene.store(), &did);
    let server = scene.serve_by(&nobody());
    server.says("the identities of 1 of 1 accounts could not be looked at");
    let (access, _) = server.sign_in(&did, &password);
    assert_eq!(server.post(&did, &access).0, 200);
    answers_at_once(&server);
    let log = server.log();
    assert_eq!(log.matches("could not be looked at").count(), 1, "{log}");
    assert_eq!(scene.store().known(&did).unwrap().looked, None);
}

#[test]
fn a_directory_that_drips_is_waited_for_by_nobody_but_wake_and_that_ten_seconds() {
    let scene = Scene::new("look-drip");
    let did = scene.account("ann.example.org");
    scene.accounts(29);
    let password = app_password(&scene.store(), &did);
    let url = dripping();
    let started = Instant::now();
    let server = scene.serve_by(&url);
    assert!(started.elapsed() < Duration::from_secs(5));
    let (access, _) = server.sign_in(&did, &password);
    while started.elapsed() < Duration::from_secs(4) {
        answers_at_once(&server);
        assert_eq!(server.post(&did, &access).0, 200);
        // However fast the machine is, that is not the 1,666 posts an account has for an hour.
        std::thread::sleep(Duration::from_millis(10));
    }
    until("it has noted what it goes by", || {
        scene.store().served().unwrap().is_some()
    });
    drop(server);

    scene.bare(&["wind-down", "s.db"]).done();
    let began = Instant::now();
    let said = scene.bare(&["wake", "s.db"]).done();
    let took = began.elapsed();
    assert!(took >= Duration::from_secs(9), "{took:?}");
    assert!(took < Duration::from_secs(14), "{took:?}");
    says(
        &said,
        "the identities of 30 of 30 accounts could not be looked at in 10 seconds",
    );
    says(&said, "writes are open");
}

#[test]
fn a_copy_that_was_put_back_takes_no_writes_for_an_account_that_has_moved_since() {
    let scene = Scene::new("look-copy");
    let did = scene.account("ann.example.org");
    let stays = scene.account("bob.example.org");
    noted(&scene, &scene.plc.url);
    scene.bare(&["wind-down", "s.db"]).done();
    std::fs::copy(scene.dir.file("s.db"), scene.dir.file("copy.db")).unwrap();
    let said = scene.bare(&["wake", "s.db"]).done();
    says(&said, "the identities of the accounts here were looked at");
    // Ann moves, and the store is lost and put back as it was.
    scene.moves_away(&did);
    for name in ["s.db", "s.db-wal", "s.db-shm"] {
        let _ = std::fs::remove_file(scene.dir.file(name));
    }
    std::fs::rename(scene.dir.file("copy.db"), scene.dir.file("s.db")).unwrap();
    let said = scene.bare(&["wake", "s.db"]).done();
    says(&said, &format!("{did} {ELSEWHERE}"));
    let (found, open) = (said.find(ELSEWHERE), said.find("writes are open"));
    assert!(found.unwrap() < open.unwrap(), "{said}");
    let store = scene.store();
    assert!(store.no_writes(&did, now()).unwrap().is_some());
    assert!(store.no_writes(&stays, now()).unwrap().is_none());
}

#[test]
fn thirty_accounts_at_a_slow_directory_are_all_looked_at_before_writes_open() {
    let scene = Scene::new("look-thirty");
    let all = scene.accounts(30);
    noted(&scene, &scene.plc.url);
    scene.bare(&["wind-down", "s.db"]).done();
    scene.moves_away(&all[29]);
    // One after the other they would take twelve seconds.
    scene.slow(Duration::from_millis(400));
    scene.asked();
    let began = Instant::now();
    let said = scene.bare(&["wake", "s.db"]).done();
    assert!(began.elapsed() < Duration::from_secs(9));
    says(&said, "the identities of the accounts here were looked at");
    says(&said, &format!("{} {ELSEWHERE}", all[29]));
    assert_eq!(scene.asked().len(), 30);

    // A server that starts looks at them one after the other, with nobody waiting.
    let started = Instant::now();
    let server = scene.serve();
    let mut looked = 0;
    until("some were looked at", || {
        answers_at_once(&server);
        looked += scene.asked().len();
        looked >= 5
    });
    server.says(&format!("{} {ELSEWHERE}", all[29]));
    assert!(started.elapsed() < Duration::from_secs(40));
}

#[test]
fn a_deleted_account_whose_did_comes_to_name_this_server_is_told_of() {
    let scene = Scene::new("look-deleted");
    let did = scene.account("ann.example.org");
    scene.moves_away(&did);
    scene.store().deactivate(&did, now()).unwrap();
    scene.run(&["delete-account", "s.db", &did, "--yes"]).done();
    let server = scene.serve();
    until("the DID was looked at", || !scene.asked().is_empty());
    drop(server);
    says_not(&scene.bare(&["accounts", "s.db"]).done(), "recover");
    scene.owner_does(&did, |state| {
        state.services[0].1.endpoint = "https://here.test".into();
    });
    let words =
        format!("{did} names this server, and its account was deleted here: solarpds recover");
    scene.serve().says(&words);
    until("it is kept for whoever lists the accounts", || {
        let listed = scene.bare(&["accounts", "s.db"]).done();
        listed.contains(&words)
    });
}

#[test]
fn a_server_whose_name_is_for_tests_asks_nobody_but_a_directory_that_it_was_given() {
    let scene = Scene::new("look-asks");
    scene.account("ann.example.org");
    let server = Server::of(&scene, &[]);
    until("the server has noted what it goes by", || {
        scene.store().served().unwrap().is_some()
    });
    std::thread::sleep(Duration::from_millis(500));
    says_not(&server.log(), "could not be looked at");
    drop(server);
    scene.bare(&["wind-down", "s.db"]).done();
    let said = scene.bare(&["wake", "s.db"]).done();
    says_not(&said, "identities");
}

#[test]
fn an_account_that_is_not_active_where_its_did_names_it_is_told_of() {
    let scene = Scene::new("look-inactive");
    let did = scene.account("ann.example.org");
    scene.store().deactivate(&did, now()).unwrap();
    let words = "names this server, where its account is not active. If this store was put back to \
                 a copy from before it came here, the same move as then brings what is missing. If \
                 not: solarpds activate";
    scene.serve().says(&format!("{did} {words}"));
    let listed = scene.bare(&["accounts", "s.db"]).done();
    says(&listed, "not active here");
    says(&listed, words);
}

#[test]
fn an_operation_that_landed_meanwhile_is_settled_and_whoever_was_signed_in_is_not_any_more() {
    let scene = Scene::new("look-landed");
    let did = scene.account("ann.example.org");
    let stays = scene.account("bob.example.org");
    let store = scene.store();
    let passwords = [&did, &stays].map(|did| app_password(&store, did));
    let session = "/xrpc/com.atproto.server.getSession";
    let server = scene.serve();
    let (access, refresh) = server.sign_in(&did, &passwords[0]);
    let (other, _) = server.sign_in(&stays, &passwords[1]);
    assert_eq!(server.ask("GET", session, &access, "").0, 200);
    drop(server);
    open(&scene, &did, Some("https://there.test"), now());
    hand_out(&scene, &did);
    let kept = store.before(&did).unwrap().operation.unwrap();
    scene
        .plc
        .take(&did, &Value::decode(kept.signed.bytes()).unwrap());

    let server = scene.serve();
    server.says(&format!(
        "the operation of `solarpds let-out` for {did} has landed. The DID names https://there.test"
    ));
    assert!(store.operations().unwrap().is_empty());
    let (status, _, said) = server.ask("GET", session, &access, "");
    assert_eq!(
        (status, said["error"].as_str()),
        (400, Some("InvalidToken"))
    );
    let refreshing = "/xrpc/com.atproto.server.refreshSession";
    let status = server.ask("POST", refreshing, &refresh, "").0;
    assert!((400..=401).contains(&status), "{status}");
    let body = serde_json::json!({"identifier": did, "password": passwords[0]}).to_string();
    let sign_in = "/xrpc/com.atproto.server.createSession";
    assert_eq!(server.ask("POST", sign_in, "", &body).0, 401);
    assert_eq!(server.ask("GET", session, &other, "").0, 200);
}

#[test]
fn what_is_on_its_way_is_settled_by_wake_once_writes_are_open() {
    let scene = Scene::new("look-wake-settles");
    let did = scene.account("ann.example.org");
    noted(&scene, &scene.plc.url);
    open(&scene, &did, Some("https://there.test"), now());
    hand_out(&scene, &did);
    let store = scene.store();
    let kept = store.before(&did).unwrap().operation.unwrap();
    scene.bare(&["wind-down", "s.db"]).done();
    scene
        .plc
        .take(&did, &Value::decode(kept.signed.bytes()).unwrap());
    let said = scene.bare(&["wake", "s.db"]).done();
    let landed = said.find("has landed").unwrap();
    assert!(said.find("writes are open").unwrap() < landed, "{said}");
    assert!(store.operations().unwrap().is_empty());
}
