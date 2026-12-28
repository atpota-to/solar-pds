//! `solarpds accounts`, and what a server says as it starts: how each account stands between
//! this server and another. And what its log has of an app password that an app revoked.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod upkeep;

use solarpds_repo::datetime;
use upkeep::{Scene, app_password, hand_out, now, open, says, says_not, until};

const HOUR: u64 = 3_600_000_000;
const THERE: &str = "https://there.test";

/// What `accounts` says of one DID: its line, and those under it.
fn of(scene: &Scene, did: &str) -> String {
    let said = scene.bare(&["accounts", "s.db"]).done();
    let from = said
        .find(did)
        .unwrap_or_else(|| panic!("no {did} in {said}"));
    let rest = &said[from..];
    let end = rest.find("\ndid:").unwrap_or(rest.len());
    rest[..end].to_owned()
}

#[test]
fn an_account_that_simply_lives_here_has_nothing_said_of_it() {
    let scene = Scene::new("accounts-plain");
    let did = scene.account("ann.example.org");
    let said = of(&scene, &did);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 2, "{said}");
    assert!(lines[0].starts_with(&format!("{did}  ann.example.org  revision ")));
    assert_eq!(lines[1], "  active");
}

#[test]
fn an_open_door_an_operation_on_its_way_and_closed_writes_are_listed() {
    let scene = Scene::new("accounts-door");
    let did = scene.account("ann.example.org");
    let pass = open(&scene, &did, Some(THERE), now());
    let said = of(&scene, &did);
    let end = datetime(scene.store().door(&did, now()).unwrap().unwrap().end);
    says(
        &said,
        &format!("a door out to {THERE} is open until {end}: nobody has signed in at it"),
    );
    says_not(&said, "takes no writes");
    scene
        .store()
        .enter_door(&did, &pass, now())
        .unwrap()
        .unwrap();
    let said = of(&scene, &did);
    says(&said, "somebody signed in at it on ");
    says(&said, &format!("takes no writes until {end}: "));
    hand_out(&scene, &did);
    let said = of(&scene, &did);
    says(&said, "not active here");
    says(&said, "an operation was signed for its code");
    says(
        &said,
        &format!(
            "an operation of `solarpds let-out` is on its way that has the DID leave for {THERE}"
        ),
    );
    says(&said, "whoever has it can send it at any time");
    // The server says the same before anybody asks it for anything.
    let server = scene.serve();
    server.says(&format!("{did}: a door out to {THERE} is open until {end}"));
    server.says(&format!(
        "{did}: an operation of `solarpds let-out` is on its way"
    ));
}

#[test]
fn a_did_that_somebody_is_let_in_as_is_listed_before_its_account_is_here() {
    let scene = Scene::new("accounts-in");
    let here = scene.account("ann.example.org");
    let away = Scene::new("accounts-in-there");
    let did = away.account("bob.example.org");
    for op in away.plc.log(&did) {
        scene.plc.take(&did, &op);
    }
    open(&scene, &did, None, now());
    let said = of(&scene, &did);
    says(&said, "(no account here yet)");
    says(&said, "a door in is open until ");
    says_not(&of(&scene, &here), "door");
}

#[test]
fn a_door_that_is_over_is_closed_as_the_server_starts() {
    let scene = Scene::new("accounts-over");
    let did = scene.accounts_of(1, now() - 3 * HOUR).remove(0);
    open(&scene, &did, Some(THERE), now() - 3 * HOUR);
    says(
        &of(&scene, &did),
        &format!("a door out to {THERE} is over since "),
    );
    let server = scene.serve();
    server.says(&format!("{did}: a door out to {THERE} is over since "));
    server.says(&format!("{did}: its door was over, and is closed"));
    until("the row is gone", || {
        !of(&scene, &did).contains("a door out")
    });
}

/// One that is gone is on no list any more. Whoever runs the server can still see that it was
/// an app that took it away, and which app password that one has.
#[test]
fn the_log_says_which_app_password_revoked_another() {
    let scene = Scene::new("accounts-revoked");
    let did = scene.account("ann.example.org");
    let phone = app_password(&scene.store(), &did);
    let create = ["app-password", "s.db", &did, "create", "tablet"];
    scene.bare(&create).done();
    let server = scene.serve();
    let (token, _) = server.sign_in(&did, &phone);
    // Of one that was not there nothing is said.
    for name in ["laptop", "tablet"] {
        let body = serde_json::json!({ "name": name }).to_string();
        let path = "/xrpc/com.atproto.server.revokeAppPassword";
        assert_eq!(server.ask("POST", path, &token, &body).0, 200);
    }
    server.says(&format!(
        "the app password called \"tablet\" of {did} was revoked by an app that has \"phone\""
    ));
    says_not(&server.log(), "laptop");
}
