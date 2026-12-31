//! How old somebody is, as an app is told it: worked out from the birth date
//! kept with the preferences each time they are asked for. No app sees that
//! date or changes it, whatever it saves. The days and the ages themselves are
//! tested where they are worked out, in `src/age.rs`, with days given to it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Reply, Server, now, request, start};
use serde_json::{Value, json};
use solarpds_repo::datetime;
use solarpds_store::PowerState;

/// The header of a body that is JSON.
const JSON: &str = "Content-Type: application/json\r\n";
/// Reading the preferences.
const GET: &str = "app.bsky.actor.getPreferences";
/// Saving them.
const PUT: &str = "app.bsky.actor.putPreferences";

/// What an app is told of an age.
fn told(over: [bool; 3]) -> Value {
    json!({
        "$type": "app.bsky.actor.defs#declaredAgePref",
        "isOverAge13": over[0],
        "isOverAge16": over[1],
        "isOverAge18": over[2],
    })
}

/// A birth date, as the Bluesky app keeps it.
fn born(on: &str) -> Value {
    json!({
        "$type": "app.bsky.actor.defs#personalDetailsPref",
        "birthDate": format!("{on}T00:00:00.000Z"),
    })
}

/// Something else an app keeps.
fn setting(enabled: bool) -> Value {
    json!({"$type": "app.bsky.actor.defs#adultContentPref", "enabled": enabled})
}

/// Keeps these for the account, as moving here does.
fn keep(server: &Server, list: &Value) {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(list.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    store.set_preferences(&account, &bytes).unwrap();
}

/// What is kept for it, the date with it.
fn kept(server: &Server) -> Value {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let mut out = Vec::new();
    let bytes = store.preferences(&account).unwrap().unwrap();
    solarpds_drisl::to_json(&bytes, &mut out).unwrap();
    serde_json::from_slice(&out).unwrap()
}

/// An app that somebody is signed in to, whichever way.
type App<'s> = Box<dyn Fn(&str, &str, &str) -> Reply + 's>;

/// One that was given an app password, and one that was approved on the page.
fn apps(server: &Server) -> [(&'static str, App<'_>); 2] {
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        JSON,
        &json!({"identifier": HANDLE, "password": server.app_password}).to_string(),
    );
    let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    let client = Client::public(9);
    let access = client.sign_in(server, "atproto transition:generic").access;
    [
        (
            "an app password",
            Box::new(move |method, name, body| {
                let headers = format!("Authorization: Bearer {token}\r\n{JSON}");
                request(server, method, &format!("/xrpc/{name}"), &headers, body)
            }),
        ),
        (
            "OAuth",
            Box::new(move |method, name, body| {
                client.call(server, &access, method, name, JSON, body)
            }),
        ),
    ]
}

/// The preferences an app is given.
fn read(app: &App<'_>) -> Value {
    let reply = app("GET", GET, "");
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()["preferences"].clone()
}

/// What it is told when it saves some.
fn save(app: &App<'_>, list: &Value) -> Reply {
    app("POST", PUT, &json!({"preferences": list}).to_string())
}

#[test]
fn an_app_is_told_an_age_and_no_date_before_and_after_it_saves_something() {
    // Fourteen, and fifteen if the year ends while this runs.
    let year: u64 = datetime(now() * 1_000_000)[..4].parse().unwrap();
    let fourteen = format!("{}-01-01", year - 14);
    let server = start("age-worked-out");
    for (who, app) in &apps(&server) {
        for (on, over) in [("1990-05-17", [true; 3]), (&fourteen, [true, false, false])] {
            // The copy says the opposite, as one that has grown old does.
            let copy = told(over.map(|is| !is));
            keep(&server, &json!([copy, born(on), setting(true)]));
            let shown = json!([setting(true), told(over)]);
            assert_eq!(read(app), shown, "{who}, {on}");
            // An app gives back what it was given, with its own change in it.
            let reply = save(app, &json!([told(over), setting(false)]));
            assert_eq!(reply.status, 200, "{who}: {}", reply.text());
            assert_eq!(read(app), json!([setting(false), told(over)]), "{who}");
            // It cannot make somebody older or younger, nor set the date.
            for ages in [[true; 3], [false; 3]] {
                assert_eq!(save(app, &json!([told(ages)])).status, 200, "{who}");
                assert_eq!(read(app), json!([told(over)]), "{who}");
            }
            let refused = save(app, &json!([born("1980-01-01")]));
            assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{who}");
            assert_eq!(read(app), json!([told(over)]), "{who}");
            assert_eq!(kept(&server)[1], born(on), "{who}");
        }
    }
}

#[test]
fn what_another_server_said_of_an_age_is_kept_where_there_is_no_date() {
    let server = start("age-came-along");
    let young = told([true, false, false]);
    for (who, app) in &apps(&server) {
        keep(&server, &json!([setting(true), young]));
        assert_eq!(read(app), json!([setting(true), young]), "{who}");
        // Saving a setting changes nobody's age, whatever is said with it.
        for ages in [[true, false, false], [true; 3]] {
            let reply = save(app, &json!([setting(false), told(ages)]));
            assert_eq!(reply.status, 200, "{who}: {}", reply.text());
            assert_eq!(read(app), json!([setting(false), young]), "{who}");
        }
        assert_eq!(kept(&server), json!([young, setting(false)]), "{who}");
        // With nothing known, nothing is said, and an app cannot say it.
        keep(&server, &json!([]));
        assert_eq!(save(app, &json!([told([true; 3])])).status, 200, "{who}");
        assert_eq!(read(app), json!([]), "{who}");
    }
}

#[test]
fn an_app_is_told_an_age_while_writes_are_closed_and_saves_nothing() {
    let server = start("age-writes-closed");
    keep(&server, &json!([born("1990-05-17"), setting(true)]));
    let apps = apps(&server);
    let store = server.store();
    store
        .set_power(PowerState::Asleep, None, now() * 1_000_000)
        .unwrap();
    for (who, app) in &apps {
        assert_eq!(read(app), json!([setting(true), told([true; 3])]), "{who}");
        assert_eq!(save(app, &json!([])).status, 503, "{who}");
    }
    assert_eq!(kept(&server), json!([born("1990-05-17"), setting(true)]));
}
