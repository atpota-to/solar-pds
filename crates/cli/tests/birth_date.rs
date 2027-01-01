//! `solarpds birth-date`, run as a program: what it keeps, what it says that
//! apps are told, and what it refuses.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use serde_json::{Value, json};
use solarpds_repo::{Curve, SigningKey, datetime};
use solarpds_store::{PowerState, Store};
use std::process::{Command, Output};

const DID: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";

/// The command to run the program with. When the tests are built for another
/// processor, `SOLARPDS_TEST_RUNNER` names the emulator to run it under.
fn program() -> Command {
    match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// What `birth-date` does with these after the account's name.
fn birth_date(dir: &TempDir, args: &[&str]) -> Output {
    program()
        .current_dir(&dir.0)
        .args(["birth-date", "s.db", DID])
        .args(args)
        .output()
        .unwrap()
}

/// What it says when it does what it is asked.
fn done(dir: &TempDir, args: &[&str]) -> String {
    let output = birth_date(dir, args);
    assert!(output.status.success(), "{args:?}: {}", text(&output));
    text(&output)
}

/// What it says when it does not.
fn refused(dir: &TempDir, args: &[&str]) -> String {
    let output = birth_date(dir, args);
    assert!(!output.status.success(), "{args:?}: {}", text(&output));
    assert!(output.stdout.is_empty(), "{args:?}: {}", text(&output));
    text(&output)
}

fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    u64::try_from(since.unwrap().as_micros()).unwrap()
}

/// A store with one account, which keeps `list` as its preferences.
fn store(dir: &TempDir, list: &Value) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, now()).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(list.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    store.set_preferences(&account, &bytes).unwrap();
    store
}

/// What the account keeps.
fn kept(store: &Store) -> Value {
    let account = store.account(DID).unwrap().unwrap();
    let mut out = Vec::new();
    let bytes = store.preferences(&account).unwrap().unwrap();
    solarpds_drisl::to_json(&bytes, &mut out).unwrap();
    serde_json::from_slice(&out).unwrap()
}

/// Something an app keeps that is not about anybody's age.
fn setting() -> Value {
    json!({"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true})
}

/// A birth date as the Bluesky app writes it, through the reference's client.
fn born(on: &str) -> Value {
    json!({
        "$type": "app.bsky.actor.defs#personalDetailsPref",
        "birthDate": format!("{on}T00:00:00.000Z"),
    })
}

/// What another server worked out of a birth date it did not send.
fn worked_out() -> Value {
    json!({
        "$type": "app.bsky.actor.defs#declaredAgePref",
        "isOverAge13": true, "isOverAge16": false, "isOverAge18": false,
    })
}

#[test]
fn a_birth_date_is_kept_shown_changed_and_taken_out() {
    let dir = TempDir::new("birth-date");
    let store = store(&dir, &json!([setting()]));
    let none = format!("no birth date is kept for {DID}\napps are told nothing of an age\n");
    assert_eq!(done(&dir, &[]), none);
    assert_eq!(kept(&store), json!([setting()]));

    let said = format!(
        "birth date of {DID}: 1990-05-17\n\
         apps are told: 13 or older, yes; 16 or older, yes; 18 or older, yes\n\
         that is worked out each time one asks, and none is shown the date itself\n"
    );
    assert_eq!(done(&dir, &["1990-05-17"]), said);
    assert_eq!(kept(&store), json!([setting(), born("1990-05-17")]));
    assert_eq!(done(&dir, &[]), said);

    // Sixteen, or seventeen if the year ends while this runs.
    let year: u64 = datetime(now())[..4].parse().unwrap();
    let young = format!("{}-01-01", year - 16);
    let said = done(&dir, &[&young]);
    assert!(
        said.contains("13 or older, yes; 16 or older, yes; 18 or older, no\n"),
        "{said}"
    );
    assert_eq!(kept(&store), json!([setting(), born(&young)]));

    assert_eq!(done(&dir, &["remove"]), none);
    assert_eq!(kept(&store), json!([setting()]));
    assert_eq!(
        refused(&dir, &["remove"]),
        format!("solarpds: {DID} has no birth date\n")
    );
    // Also of an account that has never kept anything.
    let account = store.account(DID).unwrap().unwrap();
    store.set_preferences(&account, &[0x80]).unwrap();
    done(&dir, &["1990-05-17"]);
    assert_eq!(kept(&store), json!([born("1990-05-17")]));
}

#[test]
fn what_is_no_birth_date_changes_nothing() {
    let dir = TempDir::new("birth-date-nonsense");
    let before = json!([born("1990-05-17"), setting()]);
    let store = store(&dir, &before);
    for (typed, why) in [
        ("1990-02-30", "is not a day"),
        ("2023-02-29", "is not a day"),
        ("17.05.1990", "is not a day"),
        ("1990-5-17", "is not a day"),
        ("1990-05-17T00:00:00Z", "is not a day"),
        ("", "is not a day"),
        ("Remove", "is not a day"),
        (
            "9999-12-31",
            "has not come yet: by this machine's clock it is 2",
        ),
        ("0990-05-17", "years ago"),
    ] {
        let said = refused(&dir, &[typed]);
        assert!(said.contains(why), "{typed:?}: {said}");
        assert_eq!(kept(&store), before, "{typed:?}");
    }
    let said = refused(&dir, &["1990-05-17", "remove"]);
    assert!(said.contains("solarpds birth-date <store> <did> [<yyyy-mm-dd>|remove]"));
    let nobody = program()
        .current_dir(&dir.0)
        .args(["birth-date", "s.db", "did:plc:nobody", "1990-05-17"])
        .output()
        .unwrap();
    assert!(!nobody.status.success());
    assert_eq!(
        text(&nobody),
        "solarpds: no account did:plc:nobody in that store\n"
    );
    assert_eq!(kept(&store), before);
}

#[test]
fn a_birth_date_puts_an_end_to_what_another_server_said() {
    let dir = TempDir::new("birth-date-copy");
    let store = store(&dir, &json!([worked_out(), setting()]));
    let account = store.account(DID).unwrap().unwrap();
    let copied = store.preferences(&account).unwrap().unwrap();
    assert_eq!(
        done(&dir, &[]),
        format!(
            "no birth date is kept for {DID}\n\
             apps are told: 13 or older, yes; 16 or older, no; 18 or older, no\n\
             that came from another server, and stays as it is until a birth date is given here\n"
        )
    );
    done(&dir, &["1990-05-17"]);
    assert_eq!(kept(&store), json!([setting(), born("1990-05-17")]));
    // It can be taken out by itself too, and does not come back into view.
    store.set_preferences(&account, &copied).unwrap();
    let said = done(&dir, &["remove"]);
    assert!(said.contains("apps are told nothing of an age"), "{said}");
    assert_eq!(kept(&store), json!([setting()]));
}

/// The reference takes 30 February, and reads the second of March in it.
#[test]
fn a_birth_date_that_cannot_be_read_is_said_to_be_kept() {
    let dir = TempDir::new("birth-date-unread");
    let before = json!([born("1990-02-30"), setting()]);
    let store = store(&dir, &before);
    assert_eq!(
        done(&dir, &[]),
        format!(
            "a birth date is kept for {DID} that cannot be read, and goes along with a move as it \
             is: give the right one as yyyy-mm-dd, or remove to take it out\n\
             apps are told nothing of an age\n"
        )
    );
    assert_eq!(kept(&store), before);
    assert!(done(&dir, &["1990-03-02"]).contains(": 1990-03-02\n"));
    assert_eq!(kept(&store), json!([setting(), born("1990-03-02")]));
    // One without a date in it is none.
    let account = store.account(DID).unwrap().unwrap();
    let mut empty = Vec::new();
    let list = json!([{"$type": "app.bsky.actor.defs#personalDetailsPref"}]);
    let list = solarpds_drisl::from_json(list.to_string().as_bytes()).unwrap();
    assert!(list.encode(&mut empty));
    store.set_preferences(&account, &empty).unwrap();
    assert!(done(&dir, &[]).starts_with("no birth date is kept"));
}

#[test]
fn a_birth_date_is_not_changed_while_writes_are_closed() {
    let dir = TempDir::new("birth-date-closed");
    let before = json!([born("1990-05-17")]);
    let store = store(&dir, &before);
    for state in [PowerState::WindingDown, PowerState::Asleep] {
        store.set_power(state, None, now()).unwrap();
        for change in ["1980-01-01", "remove"] {
            let said = refused(&dir, &[change]);
            assert!(said.contains("writes are closed"), "{change}: {said}");
            assert_eq!(kept(&store), before, "{change}");
        }
        // It can still be looked at.
        assert!(done(&dir, &[]).contains(": 1990-05-17\n"));
    }
}
