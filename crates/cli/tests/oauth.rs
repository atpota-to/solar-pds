//! `solarpds password` and `solarpds sessions`, run as a program: the
//! password that approves apps, and the apps approved with it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::token::base64url;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Account, Approved, Change, Codes, NewSession, SessionId, Store};
use std::process::{Command, Output};

const DID: &str = "did:plc:oooooooooooooooooooooooo";
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";
const DAY: u64 = 24 * 3600 * 1_000_000;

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

fn solarpds(dir: &TempDir, args: &[&str]) -> Output {
    program().current_dir(&dir.0).args(args).output().unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// What the program says when it does what it is asked.
fn done(dir: &TempDir, args: &[&str]) -> String {
    let output = solarpds(dir, args);
    assert!(output.status.success(), "{args:?}: {}", text(&output));
    text(&output)
}

/// What it says when it does not.
fn refused(dir: &TempDir, args: &[&str]) -> String {
    let output = solarpds(dir, args);
    assert!(!output.status.success(), "{args:?}: {}", text(&output));
    assert!(output.stdout.is_empty(), "{args:?}: {}", text(&output));
    text(&output)
}

fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    u64::try_from(since.unwrap().as_micros()).unwrap()
}

/// A store with two accounts.
fn store(dir: &TempDir) -> (Store, Account, Account) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    for did in [DID, OTHER] {
        store.create_account(did, &key, now()).unwrap();
    }
    let account = |did: &str| store.account(did).unwrap().unwrap();
    let (first, second) = (account(DID), account(OTHER));
    (store, first, second)
}

/// The password a `solarpds password` printed.
fn printed(said: &str) -> String {
    let line = said.lines().next().unwrap();
    line.rsplit_once(": ").unwrap().1.to_owned()
}

/// Signs an app in to the account, which must have a password.
fn sign_in(store: &Store, account: &Account, client_id: &str, asked: &str) -> SessionId {
    let hash = store.account_password_hash(account).unwrap().unwrap();
    let challenge = format!("{} {client_id}", now());
    let new = NewSession {
        client_id,
        client_key: None,
        dpop_jkt: None,
        asked,
        scope: "atproto",
        redirect_uri: "https://app.example/back",
        challenge: &challenge,
        refreshes: true,
        expires: now() + DAY,
    };
    let approved = store.approve(account, &hash, &new, now()).unwrap();
    let Approved::Made(id) = approved else {
        panic!("{approved:?}");
    };
    store
        .turn(&id, |code| Change::Move {
            generation: 1,
            brought: 0,
            jkt: "t".into(),
            refreshed: now(),
            expires: code.expires,
            key_checked: None,
        })
        .unwrap();
    id
}

#[test]
fn a_password_is_shown_once_and_a_new_one_signs_the_apps_out() {
    let dir = TempDir::new("cli-password");
    let (store, account, other) = store(&dir);
    let said = done(&dir, &["password", "s.db", DID]);
    assert!(said.starts_with(&format!("account password for {DID}: ")));
    // There are none that somebody else could have.
    assert!(!said.contains("app passwords go on"), "{said}");
    let first = printed(&said);
    assert!(
        store
            .check_account_password(&account, &first)
            .unwrap()
            .is_some()
    );
    // It is not the other account's, which has none.
    assert_eq!(store.account_password_hash(&other).unwrap(), None);

    let app = sign_in(&store, &account, "https://app.example/c.json", "atproto");
    let app_password = store
        .create_app_password(&account, "phone", false, now())
        .unwrap();
    let said = done(&dir, &["password", "s.db", DID, "--keep-sessions"]);
    assert!(said.contains("stay signed in"), "{said}");
    let go_on = "app passwords go on: revoke those you do not know, if somebody else had the old \
                 password\n";
    assert!(said.ends_with(go_on), "{said}");
    let second = printed(&said);
    assert_ne!(second, first);
    assert_eq!(
        store.check_account_password(&account, &first).unwrap(),
        None
    );
    assert!(store.oauth_session(&app).unwrap().is_some());

    let said = done(&dir, &["password", "s.db", DID]);
    assert!(said.contains("signed out"), "{said}");
    assert_eq!(store.oauth_session(&app).unwrap(), None);

    let app = sign_in(&store, &account, "https://app.example/c.json", "atproto");
    done(&dir, &["password", "s.db", DID, "remove"]);
    assert_eq!(store.account_password_hash(&account).unwrap(), None);
    assert_eq!(store.oauth_session(&app).unwrap(), None);
    let said = refused(&dir, &["password", "s.db", DID, "remove"]);
    assert!(said.contains("has no account password"), "{said}");

    // Somebody who has lost the phone that shows their codes is helped by a new password.
    assert!(!said.contains("codes"), "{said}");
    let codes = Codes {
        key: [1; 20],
        used: 0,
    };
    store.set_codes(&account, Some(&codes)).unwrap();
    let said = done(&dir, &["password", "s.db", DID, "--keep-sessions"]);
    assert!(said.contains("sign-in codes are switched off"), "{said}");
    assert!(store.codes(&account).unwrap().is_none());
    let said = done(&dir, &["password", "s.db", DID]);
    assert!(!said.contains("codes"), "{said}");
    done(&dir, &["password", "s.db", DID, "remove"]);

    // App passwords have nothing to do with it.
    assert!(
        store
            .check_app_password(&account, &app_password)
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_password_command_written_wrongly_changes_nothing() {
    let dir = TempDir::new("cli-password-wrong");
    let (store, account, _) = store(&dir);
    done(&dir, &["password", "s.db", DID]);
    let hash = store.account_password_hash(&account).unwrap();
    let app = sign_in(&store, &account, "https://app.example/c.json", "atproto");
    for args in [
        &["password"][..],
        &["password", "s.db"],
        &["password", "s.db", DID, "list"],
        &["password", "s.db", DID, "--keep-session"],
        &["password", "s.db", DID, "remove", "--keep-sessions"],
        &["password", "s.db", DID, "remove", "now"],
        &["sessions", "s.db", DID],
        &["sessions", "s.db", DID, "revoke"],
        &["sessions", "s.db", DID, "revoke-all", "now"],
        &["sessions", "s.db", DID, "list", "all"],
    ] {
        let said = refused(&dir, args);
        let (own, other) = match args[0] {
            "password" => ("password", "sessions"),
            _ => ("sessions", "password"),
        };
        let usage = |command: &str| format!("solarpds {command} <store> <did>");
        assert!(said.contains(&usage(own)), "{said}");
        assert!(!said.contains(&usage(other)), "{said}");
    }
    let nobody = "did:plc:qqqqqqqqqqqqqqqqqqqqqqqq";
    for rest in [
        &["password", "s.db", nobody][..],
        &["sessions", "s.db", nobody, "list"],
    ] {
        let said = refused(&dir, rest);
        assert!(said.contains("no account did:plc:qqq"), "{said}");
    }
    for command in [
        &["password", "t.db", DID][..],
        &["sessions", "t.db", DID, "list"],
    ] {
        let said = refused(&dir, command);
        assert!(said.contains("there is no store"), "{said}");
    }
    assert!(!dir.file("t.db").exists());
    assert_eq!(store.account_password_hash(&account).unwrap(), hash);
    assert!(store.oauth_session(&app).unwrap().is_some());
}

#[test]
fn sessions_are_listed_and_signed_out_one_or_all() {
    let dir = TempDir::new("cli-sessions");
    let (store, account, other) = store(&dir);
    done(&dir, &["password", "s.db", DID]);
    done(&dir, &["password", "s.db", OTHER]);
    assert_eq!(done(&dir, &["sessions", "s.db", DID, "list"]), "");
    let one = sign_in(
        &store,
        &account,
        "https://one.example/c.json",
        "atproto transition:generic",
    );
    let two = sign_in(&store, &account, "https://two.example/c.json", "atproto");
    let others = sign_in(&store, &other, "https://three.example/c.json", "atproto");

    let said = done(&dir, &["sessions", "s.db", DID, "list"]);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 7, "{said}");
    let (one, two, others) = (base64url(&one), base64url(&two), base64url(&others));
    assert_eq!(lines[0], format!("{one}  https://one.example/c.json"));
    let signed_in = lines[1].strip_prefix("  signed in 2").unwrap();
    assert!(signed_in.contains("Z, last refreshed 2"), "{said}");
    assert_eq!(lines[2], "  asked for atproto transition:generic");
    assert_eq!(lines[3], "  was given atproto");
    assert_eq!(lines[4], format!("{two}  https://two.example/c.json"));

    // Another account's cannot be ended by this one.
    let said = refused(&dir, &["sessions", "s.db", DID, "revoke", &others]);
    assert!(said.contains("has no session"), "{said}");
    for bad in ["", "x", "\u{1b}[2J", &one[..21], &format!("{one}A")] {
        let said = refused(&dir, &["sessions", "s.db", DID, "revoke", bad]);
        assert!(said.contains("is not a session's id"), "{said}");
        assert!(!said.contains('\u{1b}'), "{said:?}");
    }
    done(&dir, &["sessions", "s.db", DID, "revoke", &one]);
    refused(&dir, &["sessions", "s.db", DID, "revoke", &one]);
    let said = done(&dir, &["sessions", "s.db", DID, "list"]);
    assert!(
        said.starts_with(&two) && said.lines().count() == 3,
        "{said}"
    );
    done(&dir, &["sessions", "s.db", DID, "revoke-all"]);
    assert_eq!(done(&dir, &["sessions", "s.db", DID, "list"]), "");
    let said = done(&dir, &["sessions", "s.db", OTHER, "list"]);
    assert!(said.starts_with(&others), "{said}");
}

/// An app chooses its name and what it asks for. Shown as they came, either
/// could clear the screen, or write a line of its own that looks like
/// another app's.
#[test]
fn what_an_app_wrote_does_not_reach_the_terminal_as_commands() {
    let dir = TempDir::new("cli-sessions-hostile");
    let (store, account, _) = store(&dir);
    done(&dir, &["password", "s.db", DID]);
    sign_in(
        &store,
        &account,
        "https://a.example/\u{1b}[2J\u{9b}1A\r",
        "atproto\n0123456789012345678901  https://bank.example/\u{7}\u{8}",
    );
    let output = solarpds(&dir, &["sessions", "s.db", DID, "list"]);
    let said = String::from_utf8(output.stdout).unwrap();
    assert_eq!(said.lines().count(), 4, "{said:?}");
    assert!(
        said.chars().all(|c| c == '\n' || !c.is_control()),
        "{said:?}"
    );
    assert!(said.contains(r"https://a.example/\u{1b}[2J"), "{said:?}");
}
