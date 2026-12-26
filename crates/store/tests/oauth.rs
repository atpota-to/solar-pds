//! What the store does for OAuth: the account password, the sessions of the
//! apps approved with it, and what is settled in one transaction for each.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod old_versions;

use common::{Repo, TempDir};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{
    Account, Approved, CODE_MICROS, Change, ClientKey, Error, ImportOptions, MAX_OAUTH_SESSIONS,
    NewSession, OauthSession, PasswordShape, PowerState, RecordWrite, SessionId, Store,
    password_shape,
};
use std::path::Path;
use std::sync::Barrier;

const DID: &str = "did:plc:oooooooooooooooooooooooo";
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";
const APP: &str = "https://app.example/client-metadata.json";
const NOW: u64 = 1_800_000_000_000_000;
const MINUTE: u64 = 60 * 1_000_000;
const DAY: u64 = 24 * 60 * MINUTE;

/// A store with one account, made at [`NOW`].
fn store(dir: &TempDir) -> (Store, Account) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let account = add(&store, DID);
    (store, account)
}

fn add(store: &Store, did: &str) -> Account {
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(did, &key, NOW).unwrap();
    store.account(did).unwrap().unwrap()
}

/// Writes something at this time, so that the clock is believed when it says
/// about as much.
fn write_at(store: &Store, at: u64) {
    let record = common::record_bytes("hello");
    let rkey = at.to_string();
    let post = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: &rkey,
        record: &record,
    };
    store.write(DID, &[post], at).unwrap();
}

/// Gives the account a password, and what [`Store::approve`] needs of it.
fn hash(store: &Store, account: &Account) -> [u8; 32] {
    let password = store.set_account_password(account, false, NOW).unwrap();
    store
        .check_account_password(account, &password)
        .unwrap()
        .unwrap()
}

/// What a public app asks for, with this challenge.
fn asks(challenge: &str) -> NewSession<'_> {
    NewSession {
        client_id: APP,
        client_key: None,
        dpop_jkt: Some("thumbprint"),
        asked: "atproto include:app.example.all",
        scope: "atproto repo:app.example.thing",
        redirect_uri: "https://app.example/back",
        challenge,
        refreshes: true,
        expires: NOW + 14 * DAY,
    }
}

fn made(approved: Approved) -> SessionId {
    match approved {
        Approved::Made(id) => id,
        other => panic!("{other:?}"),
    }
}

/// What takes a session on by one, as its code being brought at `at` does, or
/// a refresh.
fn on(session: &OauthSession, at: u64) -> Change {
    Change::Move {
        generation: session.generation + 1,
        brought: 0,
        jkt: "thumbprint".into(),
        refreshed: at,
        expires: session.expires,
        key_checked: session.key_checked,
    }
}

/// A session past its code, made at `at`.
fn signed_in(store: &Store, account: &Account, hash: &[u8; 32], name: &str, at: u64) -> SessionId {
    let id = made(store.approve(account, hash, &asks(name), at).unwrap());
    store.turn(&id, |code| on(code, at)).unwrap().unwrap();
    id
}

fn listed(store: &Store, account: &Account, now: u64) -> Vec<SessionId> {
    let mut ids = Vec::new();
    store
        .list_oauth_sessions(account, now, |session| ids.push(session.id))
        .unwrap();
    ids
}

/// How many rows a table has.
fn count(path: &Path, table: &str) -> i64 {
    rusqlite::Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn an_account_password_is_made_checked_changed_and_removed() {
    let dir = TempDir::new("oauth-password");
    let (store, account) = store(&dir);
    assert_eq!(store.account_password_hash(&account).unwrap(), None);
    let password = store.set_account_password(&account, false, NOW).unwrap();
    // Four groups of five base32 letters: 100 bits.
    let groups: Vec<&str> = password.split('-').collect();
    assert_eq!(groups.len(), 4, "{password}");
    assert!(
        groups.iter().all(|g| g.len() == 5
            && g.bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))),
        "{password}"
    );
    let hash = store
        .check_account_password(&account, &password)
        .unwrap()
        .unwrap();
    assert_eq!(store.account_password_hash(&account).unwrap(), Some(hash));
    // As a person may type or paste it.
    for typed in [
        password.to_uppercase(),
        format!("  {password}\r\n"),
        format!("\t{} ", password.to_uppercase()),
    ] {
        assert_eq!(
            store.check_account_password(&account, &typed).unwrap(),
            Some(hash),
            "{typed:?}"
        );
    }
    let app_password = store
        .create_app_password(&account, "phone", true, NOW)
        .unwrap();
    for wrong in [
        "",
        " ",
        "aaaaa-aaaaa-aaaaa-aaaaa",
        &password.replace('-', ""),
        &password.replace('-', " "),
        &format!("{password}a"),
        &"a".repeat(1 << 20),
        &app_password,
    ] {
        assert_eq!(
            store.check_account_password(&account, wrong).unwrap(),
            None,
            "{:?}",
            wrong.get(..40)
        );
    }
    // It is not an app password, nor another account's.
    assert_eq!(store.check_app_password(&account, &password).unwrap(), None);
    let other = add(&store, OTHER);
    store.set_account_password(&other, false, NOW).unwrap();
    assert_eq!(
        store.check_account_password(&other, &password).unwrap(),
        None
    );

    // A new one takes its place.
    let second = store.set_account_password(&account, true, NOW + 1).unwrap();
    assert_ne!(second, password);
    assert_eq!(
        store.check_account_password(&account, &password).unwrap(),
        None
    );
    assert!(
        store
            .check_account_password(&account, &second)
            .unwrap()
            .is_some_and(|new| new != hash)
    );
    assert!(store.remove_account_password(&account).unwrap());
    assert!(!store.remove_account_password(&account).unwrap());
    assert_eq!(
        store.check_account_password(&account, &second).unwrap(),
        None
    );
    assert_eq!(store.account_password_hash(&account).unwrap(), None);
    // The other account's and the app password are as they were.
    assert!(store.account_password_hash(&other).unwrap().is_some());
    assert!(
        store
            .check_app_password(&account, &app_password)
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_password_is_told_by_its_shape_alone() {
    let account = Some(PasswordShape::Account);
    let app = Some(PasswordShape::App);
    for (text, shape) in [
        ("abcde-fghij-klmno-pqr27", account),
        (" ABCDE-FGHIJ-KLMNO-PQR27\n", account),
        ("abcd-efgh-ijkl-mn27", app),
        ("ABCD-EFGH-IJKL-MN27 ", app),
        ("", None),
        ("hunter2", None),
        // The right length and the wrong letters, dashes or places for them.
        ("abcde-fghij-klmno-pqr18", None),
        ("abcdefghij-klmno-pqr27a", None),
        ("abcde-fghij-klmno-pqr2-", None),
        ("-----------------------", None),
        ("abcd-efgh-ijkl-mn2\u{e9}", None),
        ("abcd-efgh-ijkl-mn\u{e9}", None),
        ("abcde-fghij-klmno-pqr277", None),
    ] {
        assert_eq!(password_shape(text), shape, "{text:?}");
    }
}

#[cfg(unix)]
#[test]
fn an_account_password_is_not_put_in_a_store_others_can_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("oauth-not-private");
    let (store, account) = store(&dir);
    std::fs::set_permissions(dir.file("s.db"), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        store.set_account_password(&account, false, NOW),
        Err(Error::NotPrivate(_))
    ));
    assert_eq!(store.account_password_hash(&account).unwrap(), None);
}

#[test]
fn an_approval_makes_a_code_with_all_that_was_asked() {
    let dir = TempDir::new("oauth-approve");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let key = ClientKey {
        id: "key-1".into(),
        x: "x".repeat(43),
        y: "y".repeat(43),
    };
    let new = NewSession {
        client_key: Some(&key),
        dpop_jkt: None,
        ..asks("challenge")
    };
    assert!(!store.oauth_challenge_used(&account, "challenge").unwrap());
    let id = made(store.approve(&account, &hash, &new, NOW + 5).unwrap());
    assert!(store.oauth_challenge_used(&account, "challenge").unwrap());
    assert_eq!(
        store.oauth_session(&id).unwrap().unwrap(),
        OauthSession {
            id,
            account: account.clone(),
            client_id: APP.into(),
            client_key: Some(key),
            key_checked: Some(NOW + 5),
            dpop_jkt: None,
            asked: "atproto include:app.example.all".into(),
            scope: "atproto repo:app.example.thing".into(),
            redirect_uri: Some("https://app.example/back".into()),
            challenge: Some("challenge".into()),
            refreshes: true,
            generation: 0,
            brought: 0,
            created: NOW + 5,
            refreshed: NOW + 5,
            expires: NOW + 14 * DAY,
        }
    );
    // An app without a key has nothing to look at again.
    let public = made(
        store
            .approve(&account, &hash, &asks("another"), NOW + 6)
            .unwrap(),
    );
    assert_ne!(public, id);
    let public = store.oauth_session(&public).unwrap().unwrap();
    assert_eq!((public.client_key, public.key_checked), (None, None));
    assert_eq!(public.dpop_jkt.as_deref(), Some("thumbprint"));
    assert_eq!(store.oauth_session(&[0; 16]).unwrap(), None);
}

#[test]
fn a_session_too_long_to_keep_is_refused_and_uses_nothing_up() {
    let dir = TempDir::new("oauth-too-long");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let long = "a".repeat(64 * 1024);
    let new = NewSession {
        scope: &long,
        ..asks("challenge")
    };
    assert!(matches!(
        store.approve(&account, &hash, &new, NOW),
        Err(Error::TooLong)
    ));
    assert!(!store.oauth_challenge_used(&account, "challenge").unwrap());
    // What the server lets through at the most is kept.
    let scope = "a".repeat(32 * 1024);
    let client_id = "c".repeat(8 * 1024);
    let asked = "b".repeat(12 * 1024);
    let new = NewSession {
        scope: &scope,
        client_id: &client_id,
        asked: &asked,
        ..asks("challenge")
    };
    made(store.approve(&account, &hash, &new, NOW).unwrap());
}

#[test]
fn allow_pressed_twice_gets_the_same_code() {
    let dir = TempDir::new("oauth-twice");
    let (store, account) = store(&dir);
    let other = add(&store, OTHER);
    let hash = hash(&store, &account);
    let id = made(
        store
            .approve(&account, &hash, &asks("challenge"), NOW)
            .unwrap(),
    );
    let press = |new: &NewSession<'_>, at: u64| store.approve(&account, &hash, new, at).unwrap();
    // The end of the session is worked out from the time, so it may differ.
    let again = NewSession {
        expires: NOW + 14 * DAY + 3,
        ..asks("challenge")
    };
    assert_eq!(press(&again, NOW + 3), Approved::Again(id));
    // To the end of the code's five minutes, and by a clock that went back.
    for at in [NOW + CODE_MICROS, NOW - 1, 0] {
        assert_eq!(press(&again, at), Approved::Again(id), "{at}");
    }
    assert_eq!(press(&again, NOW + CODE_MICROS + 1), Approved::Used);
    assert_eq!(
        store.oauth_session(&id).unwrap().unwrap().expires,
        NOW + 14 * DAY
    );

    // Another request with the same challenge is not the same approval.
    let key = ClientKey {
        id: "k".into(),
        x: "x".into(),
        y: "y".into(),
    };
    let same = asks("challenge");
    for (what, new) in [
        (
            "client_id",
            NewSession {
                client_id: "https://b.example/c.json",
                ..same.clone()
            },
        ),
        (
            "client_key",
            NewSession {
                client_key: Some(&key),
                ..same.clone()
            },
        ),
        (
            "dpop_jkt",
            NewSession {
                dpop_jkt: Some("another"),
                ..same.clone()
            },
        ),
        (
            "no dpop_jkt",
            NewSession {
                dpop_jkt: None,
                ..same.clone()
            },
        ),
        (
            "asked",
            NewSession {
                asked: "atproto",
                ..same.clone()
            },
        ),
        (
            "scope",
            NewSession {
                scope: "atproto repo:*",
                ..same.clone()
            },
        ),
        (
            "redirect_uri",
            NewSession {
                redirect_uri: "https://app.example/other",
                ..same.clone()
            },
        ),
        (
            "refreshes",
            NewSession {
                refreshes: false,
                ..same.clone()
            },
        ),
    ] {
        assert_eq!(press(&new, NOW + 1), Approved::Used, "{what}");
    }
    // One by another account is that account's first, with a code of its own.
    let password = store.set_account_password(&other, false, NOW).unwrap();
    let others = store
        .check_account_password(&other, &password)
        .unwrap()
        .unwrap();
    assert_eq!(count(&dir.file("s.db"), "oauth_session"), 1);
    assert!(!store.oauth_challenge_used(&other, "challenge").unwrap());
    let theirs = |at| store.approve(&other, &others, &same, at).unwrap();
    let their_id = made(theirs(NOW + 1));
    assert_ne!(their_id, id);
    assert_eq!(theirs(NOW + 2), Approved::Again(their_id));
    assert_eq!(press(&same, NOW + 2), Approved::Again(id));
    assert_eq!(count(&dir.file("s.db"), "oauth_session"), 2);

    // Once the code is brought there is nothing to give again, nor once the
    // session has ended.
    store.turn(&id, |code| on(code, NOW + 2)).unwrap().unwrap();
    assert_eq!(press(&same, NOW + 2), Approved::Used);
    assert!(store.end_oauth_session(&account, &id).unwrap());
    assert_eq!(press(&same, NOW + 2), Approved::Used);
    assert!(store.oauth_challenge_used(&account, "challenge").unwrap());
}

/// The page checks the password, fetches what the app asks for with the
/// store free, and then approves. What the owner does in that time counts.
#[test]
fn an_approval_under_way_does_not_survive_the_password_being_changed() {
    let dir = TempDir::new("oauth-changed-between");
    let (server, account) = store(&dir);
    let old = hash(&server, &account);
    // The command line is another process, so another connection.
    let command = Store::open_existing(&dir.file("s.db")).unwrap();
    for keep_sessions in [false, true] {
        command
            .set_account_password(&account, keep_sessions, NOW)
            .unwrap();
        assert_eq!(
            server
                .approve(&account, &old, &asks("challenge"), NOW)
                .unwrap(),
            Approved::WrongPassword
        );
    }
    command.remove_account_password(&account).unwrap();
    assert_eq!(
        server
            .approve(&account, &old, &asks("challenge"), NOW)
            .unwrap(),
        Approved::WrongPassword
    );
    // It wrote nothing, so the same request can still be approved.
    assert!(!server.oauth_challenge_used(&account, "challenge").unwrap());
    let new = hash(&command, &account);
    made(
        server
            .approve(&account, &new, &asks("challenge"), NOW)
            .unwrap(),
    );
    // A password removed is not a session's double press either.
    command.set_account_password(&account, true, NOW).unwrap();
    assert_eq!(
        server
            .approve(&account, &new, &asks("challenge"), NOW)
            .unwrap(),
        Approved::WrongPassword
    );
}

#[test]
fn a_new_password_ends_the_sessions_unless_told_not_to() {
    let dir = TempDir::new("oauth-password-ends");
    let (store, account) = store(&dir);
    let other = add(&store, OTHER);
    let first = hash(&store, &account);
    let others = signed_in(&store, &other, &hash(&store, &other), "other", NOW);
    let app = signed_in(&store, &account, &first, "app", NOW);
    let code = made(store.approve(&account, &first, &asks("code"), NOW).unwrap());

    store.set_account_password(&account, true, NOW).unwrap();
    assert!(store.oauth_session(&app).unwrap().is_some());
    assert!(store.oauth_session(&code).unwrap().is_some());
    store.set_account_password(&account, false, NOW).unwrap();
    assert_eq!(store.oauth_session(&app).unwrap(), None);
    assert_eq!(store.oauth_session(&code).unwrap(), None);

    let second = hash(&store, &account);
    let app = signed_in(&store, &account, &second, "again", NOW);
    store.remove_account_password(&account).unwrap();
    assert_eq!(store.oauth_session(&app).unwrap(), None);
    // Another account's were never touched.
    assert!(store.oauth_session(&others).unwrap().is_some());
}

#[test]
fn a_turn_does_what_was_decided_and_no_more() {
    let dir = TempDir::new("oauth-turn");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let key = ClientKey {
        id: "k".into(),
        x: "x".into(),
        y: "y".into(),
    };
    let new = NewSession {
        client_key: Some(&key),
        dpop_jkt: None,
        ..asks("challenge")
    };
    let id = made(store.approve(&account, &hash, &new, NOW).unwrap());
    let code = store.oauth_session(&id).unwrap().unwrap();
    // What it was shown, and what it became, which is what is then stored.
    let turn = |change: Change| {
        let mut shown = None;
        let after = store
            .turn(&id, |session| {
                shown = Some(session.clone());
                change
            })
            .unwrap()
            .unwrap();
        (shown.unwrap(), after)
    };

    let (shown, after) = turn(Change::Keep);
    assert_eq!((&shown, &after), (&code, &code));

    // The code is brought. An app that may not refresh is done when its first
    // access token is, which is not known before this.
    let (shown, bound) = turn(Change::Move {
        generation: 1,
        brought: 0,
        jkt: "jkt".into(),
        refreshed: NOW + 2,
        expires: NOW + 2 + 25 * MINUTE,
        key_checked: Some(NOW),
    });
    assert_eq!(shown, code);
    assert_eq!(
        bound,
        OauthSession {
            generation: 1,
            dpop_jkt: Some("jkt".into()),
            redirect_uri: None,
            challenge: None,
            refreshed: NOW + 2,
            expires: NOW + 2 + 25 * MINUTE,
            ..code
        }
    );
    assert_eq!(store.oauth_session(&id).unwrap().as_ref(), Some(&bound));

    // A refresh, with the app's key just seen in its document. The store may
    // be a copy from before the app's later refreshes.
    let moved = OauthSession {
        generation: 9,
        brought: 8,
        refreshed: NOW + 4,
        expires: NOW + 90 * DAY,
        key_checked: Some(NOW + 3),
        ..bound.clone()
    };
    let step = |generation: u32, refreshed: u64| Change::Move {
        generation,
        brought: generation - 1,
        jkt: "jkt".into(),
        refreshed,
        expires: moved.expires,
        key_checked: moved.key_checked,
    };
    assert_eq!(turn(step(9, NOW + 4)), (bound, moved.clone()));
    assert_eq!(store.oauth_session(&id).unwrap().as_ref(), Some(&moved));
    // By a clock that has gone back, it is not refreshed before it was.
    let (_, back) = turn(step(10, 5));
    assert_eq!((back.refreshed, back.created), (NOW + 4, NOW));
    assert_eq!(store.oauth_session(&id).unwrap().as_ref(), Some(&back));

    let (shown, ended) = turn(Change::End);
    assert_eq!((&shown, &ended), (&back, &back));
    assert_eq!(store.oauth_session(&id).unwrap(), None);
    // There is nothing left to decide.
    let gone = store
        .turn(&id, |_| panic!("asked about no session"))
        .unwrap();
    assert_eq!(gone, None);
}

#[test]
fn a_generation_does_not_go_back_and_a_key_does_not_change() {
    let dir = TempDir::new("oauth-only-on");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let id = made(
        store
            .approve(&account, &hash, &asks("challenge"), NOW)
            .unwrap(),
    );
    let step = |generation: u32, jkt: &str| Change::Move {
        generation,
        brought: 0,
        jkt: jkt.into(),
        refreshed: NOW + 9,
        expires: NOW + DAY,
        key_checked: None,
    };
    // A caller that decided wrongly is stopped, and the session is as it was.
    let refused = |change: Change| {
        let before = store.oauth_session(&id).unwrap();
        assert!(store.turn(&id, |_| change).is_err());
        assert_eq!(store.oauth_session(&id).unwrap(), before);
    };
    let own = "thumbprint";
    refused(step(0, own));
    // The request came with a proof, so the code is for that key alone.
    refused(step(1, "another"));
    store.turn(&id, |_| step(1, own)).unwrap();
    refused(step(0, own));
    refused(step(1, "another"));
    refused(step(2, "another"));
    // The same again is no step back: an app that asked twice at once is
    // given the same twice, and that it came is written down.
    store.turn(&id, |_| step(1, own)).unwrap();
    store.turn(&id, |_| step(u32::MAX, own)).unwrap();
    refused(step(u32::MAX - 1, own));
    assert_eq!(
        store.oauth_session(&id).unwrap().unwrap().generation,
        u32::MAX
    );
}

/// A row that has lost part of its app's key must not be read as one for an
/// app that has none, which is asked for less.
#[test]
fn a_session_with_part_of_its_apps_key_is_not_read_as_one_without() {
    let dir = TempDir::new("oauth-half-a-key");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let key = ClientKey {
        id: "k".into(),
        x: "x".into(),
        y: "y".into(),
    };
    let new = NewSession {
        client_key: Some(&key),
        ..asks("challenge")
    };
    let id = made(store.approve(&account, &hash, &new, NOW).unwrap());
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    conn.execute("UPDATE oauth_session SET key_id = NULL", [])
        .unwrap();
    assert!(matches!(
        store.oauth_session(&id),
        Err(Error::Corrupt("part of a client's key is missing"))
    ));
    assert!(store.turn(&id, |_| Change::Keep).is_err());
}

/// A refresh repeated is answered without a write, which on an SD card is
/// the dear part. The write-ahead log is where any write would show.
#[test]
fn nothing_is_written_when_nothing_changes() {
    let dir = TempDir::new("oauth-keep");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let id = signed_in(&store, &account, &hash, "app", NOW);
    let watcher = Store::open_existing(&dir.file("s.db")).unwrap();
    let files = || {
        (
            std::fs::read(dir.file("s.db")).unwrap(),
            std::fs::read(dir.file("s.db-wal")).unwrap(),
        )
    };
    let (before, version) = (files(), watcher.data_version().unwrap());
    store.turn(&id, |_| Change::Keep).unwrap().unwrap();
    store.turn(&[9; 16], |_| Change::End).unwrap();
    // Nor when an approval comes to nothing: a wrong password, or Allow
    // pressed again, even with something old enough to clear.
    let press = |hash: &[u8; 32], at: u64| store.approve(&account, hash, &asks("app"), at).unwrap();
    assert_eq!(press(&[0; 32], NOW + 1), Approved::WrongPassword);
    assert_eq!(press(&hash, NOW + DAY), Approved::Used);
    store.oauth_session(&id).unwrap().unwrap();
    assert!(files() == before, "something was written");
    assert_eq!(watcher.data_version().unwrap(), version);
    // The control: a change does show.
    store.turn(&id, |session| on(session, NOW + 1)).unwrap();
    assert!(files() != before);
    assert_ne!(watcher.data_version().unwrap(), version);
}

#[test]
fn what_is_old_is_cleared_when_an_app_is_approved_and_not_before() {
    let dir = TempDir::new("oauth-clear");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let press = |name: &str, at: u64| {
        let new = NewSession {
            expires: at + 14 * DAY,
            ..asks(name)
        };
        store.approve(&account, &hash, &new, at).unwrap()
    };
    let there = |id: &SessionId| store.oauth_session(id).unwrap().is_some();

    // A code nobody brought is kept ten minutes, and one brought is not a
    // code.
    let brought = signed_in(&store, &account, &hash, "brought", NOW);
    let code = made(press("code", NOW));
    let second = made(press("second", NOW + 10 * MINUTE));
    assert!(there(&code), "cleared at ten minutes, not after");
    made(press("third", NOW + 10 * MINUTE + 1));
    assert!(!there(&code), "kept past ten minutes");
    assert!(there(&second) && there(&brought));

    // Its challenge stays used for a day.
    assert_eq!(press("code", NOW + DAY), Approved::Used);
    made(press("fourth", NOW + DAY));
    assert!(store.oauth_challenge_used(&account, "code").unwrap());
    made(press("fifth", NOW + DAY + 1));
    assert!(!store.oauth_challenge_used(&account, "code").unwrap());
    // One that was cleared can be approved like any other.
    made(press("code", NOW + DAY + 1));

    // A session is kept thirty days past its end, which is fourteen days on.
    let end = NOW + 14 * DAY;
    write_at(&store, end);
    made(press("sixth", end + 30 * DAY));
    assert!(there(&brought), "cleared at thirty days, not after");
    write_at(&store, end + 1);
    made(press("seventh", end + 30 * DAY + 1));
    assert!(!there(&brought), "kept past thirty days");
    // The codes along the way went with it: what is left is the last two.
    assert_eq!(count(&path, "oauth_session"), 2);
    assert_eq!(count(&path, "oauth_challenge"), 2);
}

#[test]
fn nothing_is_cleared_while_writes_are_closed() {
    let dir = TempDir::new("oauth-clear-closed");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let later = NOW + 50 * DAY;
    write_at(&store, later - DAY);
    signed_in(&store, &account, &hash, "over", NOW);
    made(store.approve(&account, &hash, &asks("code"), NOW).unwrap());
    let states = [
        PowerState::WindingDown,
        PowerState::Asleep,
        PowerState::Waking,
    ];
    for (n, state) in states.into_iter().enumerate() {
        store.set_power(state, None, NOW).unwrap();
        // Signing in is not refused, and nor is anything else here.
        let name = format!("closed {n}");
        let id = signed_in(&store, &account, &hash, &name, later);
        store.turn(&id, |session| on(session, later)).unwrap();
        assert!(store.end_oauth_session(&account, &id).unwrap());
        assert_eq!(count(&path, "oauth_session"), 2, "{state:?}");
        assert_eq!(
            count(&path, "oauth_challenge"),
            i64::try_from(n).unwrap() + 3,
            "{state:?}"
        );
    }
    // Open again, they go.
    store.set_power(PowerState::Thrifty, None, NOW).unwrap();
    signed_in(&store, &account, &hash, "open", later);
    assert_eq!(count(&path, "oauth_session"), 1);
    assert_eq!(count(&path, "oauth_challenge"), 4);
}

#[test]
fn a_clock_ahead_clears_nothing_that_is_not_over() {
    let dir = TempDir::new("oauth-clear-ahead");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let app = signed_in(&store, &account, &hash, "app", NOW);
    let code = made(store.approve(&account, &hash, &asks("code"), NOW).unwrap());
    let newest = store.oauth_now(0).unwrap();
    let there = |id: &SessionId| store.oauth_session(id).unwrap().is_some();
    // Too far past the last thing written to be believed.
    for (n, ahead) in [30 * DAY + 1, 365 * DAY, 40 * 365 * DAY]
        .into_iter()
        .enumerate()
    {
        let challenge = format!("ahead {n}");
        signed_in(&store, &account, &hash, &challenge, newest + ahead);
        assert!(there(&app) && there(&code), "cleared {ahead} ahead");
    }
    // Any nearer it is taken at its word, and an old code goes. If it is
    // wrong, the session is still good by the right time, and stays.
    let near = newest + 30 * DAY;
    made(store.approve(&account, &hash, &asks("near"), near).unwrap());
    assert!(!there(&code));
    assert!(there(&app));
    assert_eq!(listed(&store, &account, NOW).first(), Some(&app));
}

#[test]
fn an_account_has_two_hundred_sessions_at_the_most() {
    let dir = TempDir::new("oauth-most");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let other = add(&store, OTHER);
    let others = signed_in(&store, &other, &hash(&store, &other), "other", NOW);
    let hash = hash(&store, &account);
    let most = usize::try_from(MAX_OAUTH_SESSIONS).unwrap();
    let mut ids: Vec<SessionId> = (0..most)
        .map(|n| {
            signed_in(
                &store,
                &account,
                &hash,
                &format!("c{n}"),
                NOW + u64::try_from(n).unwrap(),
            )
        })
        .collect();
    let there = |id: &SessionId| store.oauth_session(id).unwrap().is_some();
    assert!(ids.iter().all(there));
    // The first is refreshed, so the second is now the longest unused.
    let refresh = |id: &SessionId, at: u64| {
        store.turn(id, |session| on(session, at)).unwrap().unwrap();
    };
    refresh(&ids[0], NOW + MINUTE);
    ids.push(signed_in(&store, &account, &hash, "more", NOW + MINUTE));
    assert!(!there(&ids[1]));
    assert!(there(&ids[0]) && ids[2..].iter().all(there));
    assert_eq!(listed(&store, &account, NOW).len(), most);

    // One made by a clock behind all of the others is not itself the one to
    // go, and writes being closed does not lift the limit.
    store.set_power(PowerState::Waking, None, NOW).unwrap();
    let behind = made(
        store
            .approve(&account, &hash, &asks("behind"), NOW - DAY)
            .unwrap(),
    );
    assert!(there(&behind) && !there(&ids[2]) && there(&ids[3]));
    // One that is over goes before any that is not, however lately it was
    // used.
    let last = ids[most - 1];
    let over = |session: &OauthSession| match on(session, NOW + 2 * MINUTE) {
        Change::Move {
            generation,
            brought: 0,
            jkt,
            refreshed,
            key_checked,
            ..
        } => Change::Move {
            generation,
            brought: 0,
            jkt,
            refreshed,
            expires: NOW + 3 * MINUTE,
            key_checked,
        },
        other => other,
    };
    store.turn(&last, over).unwrap().unwrap();
    made(
        store
            .approve(&account, &hash, &asks("after"), NOW + 4 * MINUTE)
            .unwrap(),
    );
    assert!(!there(&last) && there(&ids[3]));
    // Another account's are not counted, nor cleared to make room.
    assert!(there(&others));
    assert_eq!(
        count(&path, "oauth_session"),
        i64::from(MAX_OAUTH_SESSIONS) + 1
    );
}

#[test]
fn an_accounts_sessions_are_listed_and_ended_by_it_alone() {
    let dir = TempDir::new("oauth-list");
    let (store, account) = store(&dir);
    let other = add(&store, OTHER);
    let hash_ = hash(&store, &account);
    let others = signed_in(&store, &other, &hash(&store, &other), "other", NOW);
    assert_eq!(listed(&store, &account, NOW), Vec::<SessionId>::new());
    let late = signed_in(&store, &account, &hash_, "late", NOW + 2);
    let early = signed_in(&store, &account, &hash_, "early", NOW + 1);
    // A code nobody has brought is not an app signed in.
    let code = made(store.approve(&account, &hash_, &asks("code"), NOW).unwrap());
    assert_eq!(listed(&store, &account, NOW + 3), [early, late]);
    // Nor is one that is over: at its end, and not a moment before.
    let end = NOW + 14 * DAY;
    assert_eq!(listed(&store, &account, end - 1), [early, late]);
    assert_eq!(listed(&store, &account, end), Vec::<SessionId>::new());

    // By another account's owner, or by an id nothing has, nothing ends.
    assert!(!store.end_oauth_session(&account, &others).unwrap());
    assert!(!store.end_oauth_session(&other, &early).unwrap());
    assert!(!store.end_oauth_session(&account, &[0; 16]).unwrap());
    assert!(store.end_oauth_session(&account, &early).unwrap());
    assert!(!store.end_oauth_session(&account, &early).unwrap());
    assert_eq!(listed(&store, &account, NOW), [late]);
    // All of them, codes too, by name so that what is kept by it can go.
    let mut ended = store.end_oauth_sessions(&account).unwrap();
    ended.sort_unstable();
    let mut both = [late, code];
    both.sort_unstable();
    assert_eq!(ended, both);
    assert_eq!(
        store.end_oauth_sessions(&account).unwrap(),
        Vec::<SessionId>::new()
    );
    assert_eq!(listed(&store, &other, NOW), [others]);
}

/// An app with a key may have two years, but not if it goes ninety days
/// without coming for tokens: its session is refused from then, so it is over
/// here too, though `expires` is far off.
#[test]
fn a_session_of_an_app_with_a_key_is_over_once_it_is_long_unused() {
    let dir = TempDir::new("oauth-unused");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let key = ClientKey {
        id: "k".into(),
        x: "x".into(),
        y: "y".into(),
    };
    let app = "https://keyed.example/c.json";
    let new = NewSession {
        client_id: app,
        client_key: Some(&key),
        expires: NOW + 730 * DAY,
        ..asks("keyed")
    };
    let id = made(store.approve(&account, &hash, &new, NOW).unwrap());
    store.turn(&id, |code| on(code, NOW)).unwrap();
    // One without a key goes by its end alone.
    let new = NewSession {
        expires: NOW + 730 * DAY,
        ..asks("public")
    };
    let public = made(store.approve(&account, &hash, &new, NOW).unwrap());
    store.turn(&public, |code| on(code, NOW)).unwrap();
    // Refreshing begins the ninety days again.
    let used = NOW + 50 * DAY;
    store.turn(&id, |session| on(session, used)).unwrap();

    let over = used + 90 * DAY;
    let mut both = [id, public];
    both.sort_unstable();
    assert_eq!(listed(&store, &account, over - 1), both);
    assert_eq!(listed(&store, &account, over), [public]);

    // Like any that is over it is kept thirty days more, and then goes. The
    // store is written to, so that the clock is believed.
    let approved_at = |name: &str, at: u64| {
        store.set_identity(DID, None, b"\xa0", at).unwrap();
        made(store.approve(&account, &hash, &asks(name), at).unwrap());
        store.oauth_session(&id).unwrap().is_some()
    };
    assert!(approved_at("thirty days", over + 30 * DAY));
    assert!(!approved_at("and more", over + 30 * DAY + 1));
    assert!(store.oauth_session(&public).unwrap().is_some());
}

#[test]
fn time_does_not_run_behind_what_is_written_down() {
    let dir = TempDir::new("oauth-now");
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert_eq!(store.oauth_now(5).unwrap(), 5);
    add(&store, DID);
    let newest = store.newest_revision_micros().unwrap().unwrap();
    // A board that wakes in 1970, and one whose clock is right.
    assert_eq!(store.oauth_now(5).unwrap(), newest);
    assert_eq!(store.oauth_now(newest + 1).unwrap(), newest + 1);
    // An event with no commit counts too.
    store
        .set_identity(DID, Some("a.test"), b"\xa0", NOW + DAY)
        .unwrap();
    assert_eq!(store.oauth_now(5).unwrap(), NOW + DAY);
    // A clock that was ahead when an event was written, and is put right,
    // is followed back at the next event.
    store
        .set_identity(DID, Some("a.test"), b"\xa0", NOW + 400 * DAY)
        .unwrap();
    assert_eq!(store.oauth_now(5).unwrap(), NOW + 400 * DAY);
    store
        .set_identity(DID, Some("a.test"), b"\xa0", NOW + 2 * DAY)
        .unwrap();
    assert_eq!(store.oauth_now(5).unwrap(), NOW + 2 * DAY);
    // Waking goes by the same.
    let newest = store.newest_revision_micros().unwrap();
    assert_eq!(newest, Some(NOW + 2 * DAY));
}

#[test]
fn a_deactivated_account_keeps_its_sessions_and_so_does_one_moved_back() {
    let dir = TempDir::new("oauth-deactivated");
    let store_path = dir.file("s.db");
    let mut store = Store::open(&store_path).unwrap();
    let repo = Repo::build(DID, 5, 1);
    let options = ImportOptions::default();
    store.import_repo(&mut &repo.car()[..], &options).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let kept = hash(&store, &account);
    let id = signed_in(&store, &account, &kept, "app", NOW);
    store.deactivate(DID, NOW).unwrap();
    assert!(store.oauth_session(&id).unwrap().is_some());
    // It may still approve an app.
    made(
        store
            .approve(&account, &kept, &asks("while off"), NOW)
            .unwrap(),
    );
    // Moved back in, its repo is replaced and what is kept beside it is not.
    store.replace_repo(&mut &repo.car()[..], &options).unwrap();
    store.activate(DID, NOW).unwrap();
    assert_eq!(listed(&store, &account, NOW), [id]);
    assert_eq!(store.account_password_hash(&account).unwrap(), Some(kept));
}

/// Two requests at once are two connections here, though the server has one:
/// the command line is the other. Each waits its turn, and the second is
/// shown what the first left.
#[test]
fn allow_pressed_twice_at_once_makes_one_session() {
    let dir = TempDir::new("oauth-race-approve");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    for round in 0..20 {
        let challenge = format!("round {round}");
        let start = Barrier::new(4);
        let answers: Vec<Approved> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        let own = Store::open_existing(&path).unwrap();
                        start.wait();
                        own.approve(&account, &hash, &asks(&challenge), NOW)
                            .unwrap()
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let ids: Vec<SessionId> = answers
            .iter()
            .map(|answer| match answer {
                Approved::Made(id) | Approved::Again(id) => *id,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(ids.iter().all(|id| *id == ids[0]), "{answers:?}");
        let new = answers
            .iter()
            .filter(|answer| matches!(answer, Approved::Made(_)))
            .count();
        assert_eq!(new, 1, "{answers:?}");
        assert_eq!(count(&path, "oauth_session"), round + 1);
    }
}

#[test]
fn a_code_brought_twice_at_once_is_taken_once_and_every_refresh_counts() {
    let dir = TempDir::new("oauth-race-turn");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let hash = hash(&store, &account);
    let new = NewSession {
        dpop_jkt: None,
        ..asks("race")
    };
    let id = made(store.approve(&account, &hash, &new, NOW).unwrap());
    let start = Barrier::new(4);
    let each = 25u32;
    let took: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|n| {
                let (path, start, id) = (&path, &start, &id);
                scope.spawn(move || {
                    let own = Store::open_existing(path).unwrap();
                    start.wait();
                    // Whoever finds the code takes it; the others see that
                    // somebody has, and leave it.
                    let mut took = false;
                    let after = own
                        .turn(id, |session| {
                            took = session.generation == 0;
                            if took {
                                Change::Move {
                                    generation: 1,
                                    brought: 0,
                                    jkt: format!("key {n}"),
                                    refreshed: NOW,
                                    expires: session.expires,
                                    key_checked: None,
                                }
                            } else {
                                Change::Keep
                            }
                        })
                        .unwrap()
                        .unwrap();
                    assert!(after.generation >= 1);
                    assert!(!took || after.dpop_jkt == Some(format!("key {n}")));
                    // Then all refresh at once: none is lost and none is
                    // decided on what another has already changed.
                    for _ in 0..each {
                        let mut at = 0;
                        let moved = own
                            .turn(id, |session| {
                                at = session.generation;
                                Change::Move {
                                    generation: at + 1,
                                    brought: 0,
                                    jkt: session.dpop_jkt.clone().unwrap(),
                                    refreshed: NOW,
                                    expires: session.expires,
                                    key_checked: None,
                                }
                            })
                            .unwrap()
                            .unwrap();
                        assert_eq!(moved.generation, at + 1);
                    }
                    took
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| usize::from(t.join().unwrap()))
            .sum()
    });
    assert_eq!(took, 1);
    let last = store.oauth_session(&id).unwrap().unwrap();
    assert_eq!(last.generation, 1 + 4 * each);
}

/// However a new password falls among approvals made with the old one, no
/// session made with the old one is left after it.
#[test]
fn a_new_password_racing_approvals_leaves_none_of_them() {
    let dir = TempDir::new("oauth-race-password");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    for round in 0..10u64 {
        let old = hash(&store, &account);
        let start = Barrier::new(2);
        let answers = std::thread::scope(|scope| {
            let approving = scope.spawn(|| {
                let own = Store::open_existing(&path).unwrap();
                start.wait();
                let mut answers = Vec::new();
                for n in 0..60 {
                    let challenge = format!("{round} {n}");
                    answers.push(own.approve(&account, &old, &asks(&challenge), NOW).unwrap());
                    // SQLite does not queue those who wait for its lock, so
                    // one who takes it again at once keeps the others out.
                    std::thread::sleep(std::time::Duration::from_micros(500));
                }
                answers
            });
            start.wait();
            std::thread::sleep(std::time::Duration::from_millis(round * 5));
            store.set_account_password(&account, false, NOW).unwrap();
            approving.join().unwrap()
        });
        // Made up to some point, and refused from then on.
        let made = |answer: &Approved| matches!(answer, Approved::Made(_));
        let first_refused = answers.iter().position(|answer| !made(answer));
        let refused = &answers[first_refused.unwrap_or(answers.len())..];
        assert!(
            refused
                .iter()
                .all(|answer| *answer == Approved::WrongPassword),
            "{answers:?}"
        );
        assert_eq!(count(&path, "oauth_session"), 0, "{answers:?}");
    }
}

/// The power going at any moment of a commit leaves all of it or none of it.
/// The commit is still in the write-ahead log; every length the log can have
/// been written to is tried in its place.
#[test]
fn the_power_going_leaves_all_of_an_approval_or_none() {
    let dir = TempDir::new("oauth-power-cut");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let old = hash(&store, &account);
    let app = signed_in(&store, &account, &old, "app", NOW);

    // The store as it is when what was just committed is only in its log, and
    // the log is cut at `cut` of its bytes.
    let try_every_cut = |check: &dyn Fn(&Store) -> bool| {
        let log = std::fs::read(dir.file("s.db-wal")).unwrap();
        // A log header is 32 bytes, and a frame a page and 24.
        let frames = (log.len() - 32) / (4096 + 24);
        assert!(frames >= 2, "{frames} frames");
        let mut seen = [false; 2];
        for frame in 0..=frames {
            for part in [0, 12, 2000] {
                let cut = (32 + frame * (4096 + 24) + part).min(log.len());
                let place = TempDir::new("oauth-power-cut-copy");
                std::fs::copy(&path, place.file("s.db")).unwrap();
                std::fs::write(place.file("s.db-wal"), &log[..cut]).unwrap();
                let after = Store::open_existing(&place.file("s.db")).unwrap();
                assert_eq!(after.quick_check().unwrap(), None);
                seen[usize::from(check(&after))] = true;
            }
        }
        assert_eq!(seen, [true, true], "both outcomes, over all the cuts");
    };

    store.checkpoint().unwrap();
    let id = made(
        store
            .approve(&account, &old, &asks("challenge"), NOW)
            .unwrap(),
    );
    try_every_cut(&|after| {
        let made = after.oauth_session(&id).unwrap().is_some();
        assert_eq!(
            after.oauth_challenge_used(&account, "challenge").unwrap(),
            made
        );
        made
    });

    store.checkpoint().unwrap();
    store.set_account_password(&account, false, NOW).unwrap();
    try_every_cut(&|after| {
        let changed = after.account_password_hash(&account).unwrap() != Some(old);
        for id in [&app, &id] {
            assert_eq!(after.oauth_session(id).unwrap().is_none(), changed);
        }
        changed
    });
}

/// The card died and last month's copy is put back.
#[test]
fn an_older_copy_put_back_has_the_password_and_the_sessions_from_then() {
    let dir = TempDir::new("oauth-restored");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let then = hash(&store, &account);
    let phone = signed_in(&store, &account, &then, "phone", NOW);
    let stolen = signed_in(&store, &account, &then, "stolen", NOW);
    store.checkpoint().unwrap();
    std::fs::copy(&path, dir.file("copy.db")).unwrap();

    // Since then the phone has refreshed, a laptop was stolen and signed
    // out, and an app was approved.
    let on = |store: &Store, to: u32| {
        store
            .turn(&phone, |session| Change::Move {
                generation: to,
                brought: 0,
                jkt: "thumbprint".into(),
                refreshed: NOW + DAY,
                expires: session.expires,
                key_checked: None,
            })
            .unwrap()
            .unwrap()
    };
    for generation in 2..8 {
        on(&store, generation);
    }
    store.end_oauth_session(&account, &stolen).unwrap();
    let since = signed_in(&store, &account, &then, "since", NOW + DAY);
    drop(store);

    let store = Store::open_existing(&dir.file("copy.db")).unwrap();
    // The phone's token is at 7, ahead of the row: it goes on from there.
    let at = store.oauth_session(&phone).unwrap().unwrap();
    assert_eq!(at.generation, 1);
    assert_eq!(on(&store, 8).generation, 8);
    assert_eq!(store.oauth_session(&since).unwrap(), None);
    // The stolen one is back, which is why a new password is to be made.
    assert!(store.oauth_session(&stolen).unwrap().is_some());
    assert_eq!(store.account_password_hash(&account).unwrap(), Some(then));
    store
        .set_account_password(&account, false, NOW + 2 * DAY)
        .unwrap();
    assert_eq!(count(&dir.file("copy.db"), "oauth_session"), 0);
    assert_eq!(
        store
            .approve(&account, &then, &asks("thief"), NOW + 2 * DAY)
            .unwrap(),
        Approved::WrongPassword
    );
}

#[test]
fn a_store_from_version_10_is_upgraded_with_its_data_intact() {
    let dir = TempDir::new("oauth-upgrade");
    let path = dir.file("s.db");
    let (store, account) = store(&dir);
    let record = common::record_bytes("hello");
    let post = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "one",
        record: &record,
    };
    store.write(DID, &[post], NOW + 1).unwrap();
    store
        .set_identity(DID, Some("a.test"), b"\xa0", NOW + 2)
        .unwrap();
    store
        .create_app_password(&account, "phone", true, NOW)
        .unwrap();
    store
        .keep_refresh_token("token", &account, "phone", NOW + DAY, NOW)
        .unwrap();
    store.set_preferences(&account, b"\xa0").unwrap();
    let secret = store.secret("session").unwrap();
    store.set_power(PowerState::Thrifty, Some(60), NOW).unwrap();
    drop(store);

    // Every row of every table, as version 10 had them.
    let conn = rusqlite::Connection::open(&path).unwrap();
    old_versions::back_to(&conn, 10);
    let tables: Vec<(String, String)> = conn
        .prepare(
            "SELECT name, (SELECT group_concat(name) FROM pragma_table_info(t.name))
             FROM sqlite_schema t WHERE type = 'table' ORDER BY name",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(tables.len(), 12, "{tables:?}");
    let rows = |conn: &rusqlite::Connection| -> Vec<String> {
        let mut all = Vec::new();
        // In the columns that it had: a later version has more in some.
        for (table, columns) in &tables {
            let select = format!("SELECT {columns} FROM {table}");
            let mut stmt = conn.prepare(&select).unwrap();
            let columns = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let values: Vec<rusqlite::types::Value> =
                    (0..columns).map(|i| row.get(i).unwrap()).collect();
                let row = format!("{table} {values:?}");
                // The three numbers that later versions note about the events.
                let notes = ["event_trimmed", "event_kept", "event_bytes"];
                if !notes.iter().any(|name| row.contains(name)) {
                    all.push(row);
                }
            }
        }
        all
    };
    let before = rows(&conn);
    assert!(before.len() >= 12, "{before:?}");
    drop(conn);

    let store = Store::open_existing(&path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(rows(&conn), before);
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 15);
    drop(conn);
    assert_eq!(store.secret("session").unwrap(), secret);
    // What is new is there, empty, and works.
    assert_eq!(count(&path, "oauth_session"), 0);
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.account_password_hash(&account).unwrap(), None);
    let hash = hash(&store, &account);
    let id = signed_in(&store, &account, &hash, "app", NOW);
    assert_eq!(listed(&store, &account, NOW), [id]);
}
