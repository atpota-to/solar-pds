//! Signing in: the server's secret, app passwords, refresh tokens and the
//! app's preferences.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Error, PasswordSessions, PowerState, Store};

const DID: &str = "did:plc:ssssssssssssssssssssssss";
const NOW: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 3600 * 1_000_000;

fn store(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    store
}

#[test]
fn the_secret_is_made_once_and_kept() {
    let dir = TempDir::new("session-secret");
    let store = store(&dir);
    let first = store.secret("jwt").unwrap();
    assert_eq!(store.secret("jwt").unwrap(), first);
    assert_ne!(store.secret("other").unwrap(), first);
    drop(store);
    let again = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(again.secret("jwt").unwrap(), first);
}

/// Whoever has a copy of the store has these, and could sign in with them. The store's keys
/// for DIDs are let go of in a way of their own.
#[test]
fn a_server_gets_other_secrets_once_the_ones_before_are_let_go_of() {
    let dir = TempDir::new("session-new-secrets");
    let store = store(&dir);
    let names = ["session", "oauth", "moving"];
    let before = names.map(|name| store.secret(name).unwrap());
    let rotation = store.plc_rotation_key().unwrap();
    store.set_power(PowerState::Asleep, None, NOW).unwrap();
    assert!(matches!(store.new_secrets(), Err(Error::WritesClosed)));
    assert_eq!(names.map(|name| store.secret(name).unwrap()), before);
    store.set_power(PowerState::Awake, None, NOW).unwrap();
    store.new_secrets().unwrap();
    let after = names.map(|name| store.secret(name).unwrap());
    assert!(after.iter().zip(&before).all(|(new, old)| new != old));
    assert_eq!(names.map(|name| store.secret(name).unwrap()), after);
    let same = store.plc_rotation_key().unwrap();
    assert_eq!(same.to_bytes(), rotation.to_bytes());
}

#[test]
fn app_passwords() {
    let dir = TempDir::new("session-app-passwords");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    let password = store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    // Four groups of four base32 letters: 80 bits.
    let groups: Vec<&str> = password.split('-').collect();
    assert_eq!(groups.len(), 4, "{password}");
    assert!(
        groups.iter().all(|g| g.len() == 4
            && g.bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))),
        "{password}"
    );
    let found = store
        .check_app_password(&account, &password)
        .unwrap()
        .unwrap();
    assert_eq!((found.name.as_str(), found.privileged), ("phone", false));
    // Typed in capitals, it is the same password.
    assert!(
        store
            .check_app_password(&account, &password.to_uppercase())
            .unwrap()
            .is_some()
    );
    assert_eq!(
        store
            .check_app_password(&account, "aaaa-bbbb-cccc-dddd")
            .unwrap(),
        None
    );
    // Another account's password is not this one's.
    let other = SigningKey::from_bytes(Curve::K256, &[8; 32]).unwrap();
    store
        .create_account("did:plc:oooooooooooooooooooooooo", &other, NOW)
        .unwrap();
    let other = store
        .account("did:plc:oooooooooooooooooooooooo")
        .unwrap()
        .unwrap();
    assert_eq!(store.check_app_password(&other, &password).unwrap(), None);

    let chat = store
        .create_app_password(&account, "chat", true, NOW + 1)
        .unwrap();
    assert_ne!(chat, password);
    assert!(matches!(
        store.create_app_password(&account, "phone", false, NOW),
        Err(Error::NameTaken(name)) if name == "phone"
    ));
    for bad in ["", "a\nb", &"x".repeat(65)] {
        assert!(
            matches!(
                store.create_app_password(&account, bad, false, NOW),
                Err(Error::BadName)
            ),
            "{bad:?}"
        );
    }
    let all = store.app_passwords(&account).unwrap();
    let listed: Vec<(String, bool)> = all.iter().map(|p| (p.name.clone(), p.privileged)).collect();
    assert_eq!(listed, [("phone".into(), false), ("chat".into(), true)]);
    let (phone_key, chat_key) = (all[0].token_key.clone(), all[1].token_key.clone());
    assert_eq!(phone_key.len(), 32);
    assert_ne!(phone_key, chat_key);
    assert!(
        store
            .has_app_password(&account, "phone", &phone_key)
            .unwrap()
    );
    assert!(
        !store
            .has_app_password(&account, "phone", &chat_key)
            .unwrap()
    );
    assert!(store.revoke_app_password(&account, "phone").unwrap());
    assert!(!store.revoke_app_password(&account, "phone").unwrap());
    assert_eq!(store.check_app_password(&account, &password).unwrap(), None);
    assert!(
        !store
            .has_app_password(&account, "phone", &phone_key)
            .unwrap()
    );
    assert!(store.has_app_password(&account, "chat", &chat_key).unwrap());
    // A new one of the same name is another password, with another key.
    store
        .create_app_password(&account, "phone", false, NOW + 2)
        .unwrap();
    assert!(
        !store
            .has_app_password(&account, "phone", &phone_key)
            .unwrap()
    );
}

#[test]
fn an_account_has_a_hundred_app_passwords_at_most() {
    let dir = TempDir::new("session-hundred");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    let make = |n: u64| store.create_app_password(&account, &format!("p{n}"), false, NOW + n);
    for n in 0..100 {
        make(n).unwrap();
    }
    let refused = make(100).unwrap_err();
    assert!(matches!(refused, Error::TooMany), "{refused:?}");
    assert_eq!(
        refused.to_string(),
        "this account has 100 app passwords, and that is the most: revoke one first"
    );
    // A name that is taken is said to be, though no other would do either.
    assert!(matches!(make(7), Err(Error::NameTaken(name)) if name == "p7"));
    assert_eq!(store.app_passwords(&account).unwrap().len(), 100);

    // Another account has a hundred of its own, and one that is revoked makes room.
    let key = SigningKey::from_bytes(Curve::K256, &[8; 32]).unwrap();
    let other = "did:plc:oooooooooooooooooooooooo";
    store.create_account(other, &key, NOW).unwrap();
    let other = store.account(other).unwrap().unwrap();
    store
        .create_app_password(&other, "phone", false, NOW)
        .unwrap();
    assert!(store.revoke_app_password(&account, "p7").unwrap());
    make(100).unwrap();
    assert!(matches!(make(101), Err(Error::TooMany)));
}

#[test]
fn an_app_password_is_revoked_by_the_time_it_was_made() {
    let dir = TempDir::new("session-made");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    // Nobody can type this one, and it looks like the other.
    let unseen = "phone\u{200b}\u{202e}";
    for (n, name) in ["phone", unseen].into_iter().enumerate() {
        let n = u64::try_from(n).unwrap();
        store
            .create_app_password(&account, name, false, NOW + n)
            .unwrap();
        store
            .keep_refresh_token(&format!("s{n}"), &account, name, NOW + HOUR, NOW)
            .unwrap();
    }
    let made = store.app_passwords(&account).unwrap()[1].created;
    let revoke = |account, created| store.revoke_app_password_made(account, created).unwrap();

    // Not by another account, and nothing for a time that none was made at.
    let key = SigningKey::from_bytes(Curve::K256, &[8; 32]).unwrap();
    let other = "did:plc:oooooooooooooooooooooooo";
    store.create_account(other, &key, NOW).unwrap();
    let other = store.account(other).unwrap().unwrap();
    assert_eq!(revoke(&other, made), None);
    for never in [0, made + 1, u64::MAX] {
        assert_eq!(revoke(&account, never), None);
    }
    assert_eq!(store.app_passwords(&account).unwrap().len(), 2);

    assert_eq!(revoke(&account, made).as_deref(), Some(unseen));
    assert_eq!(revoke(&account, made), None);
    let left = store.app_passwords(&account).unwrap();
    let left: Vec<&str> = left.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(left, ["phone"]);
    // Its session is gone with it, and the other's is not.
    let used = |id| {
        store
            .use_refresh_token(id, "next", NOW, HOUR, NOW + HOUR)
            .unwrap()
            .is_some()
    };
    assert_eq!((used("s0"), used("s1")), (true, false));
}

#[test]
fn the_sessions_of_each_app_password_are_counted() {
    let dir = TempDir::new("session-counted");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    let sessions = |now| store.app_password_sessions(&account, now).unwrap();
    for name in ["phone", "tablet", "unused"] {
        store
            .create_app_password(&account, name, false, NOW)
            .unwrap();
    }
    assert_eq!(sessions(NOW), []);
    let open = |id: &str, name: &str, expires| {
        store
            .keep_refresh_token(id, &account, name, expires, NOW)
            .unwrap();
    };
    open("a", "phone", NOW + 90 * HOUR);
    open("b", "phone", NOW + 95 * HOUR);
    open("c", "tablet", NOW + 10 * HOUR);
    let of = |name: &str, sessions, hours| PasswordSessions {
        name: name.into(),
        sessions,
        expires: NOW + hours * HOUR,
    };
    assert_eq!(sessions(NOW), [of("phone", 2, 95), of("tablet", 1, 10)]);
    // One that is refreshed is one still, though the token that was used is good for a
    // while.
    let later = NOW + 5 * HOUR;
    store
        .use_refresh_token("a", "d", later, 2 * HOUR, later + 95 * HOUR)
        .unwrap()
        .unwrap();
    assert_eq!(sessions(later), [of("phone", 2, 100), of("tablet", 1, 10)]);
    // One that is over is none, cleared away or not.
    assert_eq!(sessions(NOW + 10 * HOUR), [of("phone", 2, 100)]);
    assert_eq!(sessions(NOW + 95 * HOUR), [of("phone", 1, 100)]);
    assert!(store.revoke_app_password(&account, "phone").unwrap());
    assert_eq!(sessions(NOW), [of("tablet", 1, 10)]);
}

#[test]
fn refresh_tokens() {
    let dir = TempDir::new("session-refresh");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    store
        .keep_refresh_token("first", &account, "phone", NOW + 90 * 24 * HOUR, NOW)
        .unwrap();
    // Used: replaced, and the replacement kept, named with its session
    // first.
    let used = store
        .use_refresh_token(
            "first",
            "second",
            NOW + HOUR,
            2 * HOUR,
            NOW + 91 * 24 * HOUR,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            used.account.did.as_str(),
            used.app_password.as_str(),
            used.next_id.as_str()
        ),
        (DID, "phone", "first.second")
    );
    // Used again at once, as by two requests: the same replacement.
    let again = store
        .use_refresh_token(
            "first",
            "third",
            NOW + HOUR + 1,
            2 * HOUR,
            NOW + 91 * 24 * HOUR,
        )
        .unwrap()
        .unwrap();
    assert_eq!(again.next_id, "first.second");
    // Past its grace, the used one is no good; the new one is.
    assert_eq!(
        store
            .use_refresh_token("first", "x", NOW + 4 * HOUR, 2 * HOUR, NOW + 92 * 24 * HOUR)
            .unwrap(),
        None
    );
    let next = store
        .use_refresh_token(
            "first.second",
            "fourth",
            NOW + 4 * HOUR,
            2 * HOUR,
            NOW + 92 * 24 * HOUR,
        )
        .unwrap()
        .unwrap();
    assert_eq!(next.next_id, "first.fourth");
    // Unknown, revoked, or its app password taken away: no good.
    assert_eq!(
        store
            .use_refresh_token("nope", "x", NOW, HOUR, NOW)
            .unwrap(),
        None
    );
    assert!(store.revoke_refresh_token("first.fourth").unwrap());
    assert_eq!(
        store
            .use_refresh_token("first.fourth", "x", NOW + 5 * HOUR, HOUR, NOW)
            .unwrap(),
        None
    );
    store
        .keep_refresh_token("fifth", &account, "phone", NOW + 90 * 24 * HOUR, NOW)
        .unwrap();
    store.revoke_app_password(&account, "phone").unwrap();
    assert_eq!(
        store
            .use_refresh_token("fifth", "x", NOW + 5 * HOUR, HOUR, NOW)
            .unwrap(),
        None
    );
}

#[test]
fn preferences() {
    let dir = TempDir::new("session-preferences");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.preferences(&account).unwrap(), None);
    store.set_preferences(&account, b"\x80").unwrap();
    store.set_preferences(&account, b"\x81\x01").unwrap();
    assert_eq!(
        store.preferences(&account).unwrap().as_deref(),
        Some(&b"\x81\x01"[..])
    );
}

#[test]
fn the_plc_rotation_key_is_made_once_and_kept() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("session-rotation-key");
    let first = store(&dir).plc_rotation_key().unwrap();
    // The same after the store is opened again, and not the account's key
    // nor the session secret.
    let again = store_again(&dir).plc_rotation_key().unwrap();
    assert_eq!(first.public(), again.public());
    let account_key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    assert_ne!(first.public(), account_key.public());
    // Another store has another.
    let other_dir = TempDir::new("session-rotation-key-other");
    let other = store(&other_dir).plc_rotation_key().unwrap();
    assert_ne!(first.public(), other.public());
    // Not given out of a store others can read.
    std::fs::write(dir.file("open.db"), b"").unwrap();
    std::fs::set_permissions(dir.file("open.db"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let open = Store::open(&dir.file("open.db")).unwrap();
    assert!(matches!(open.plc_rotation_key(), Err(Error::NotPrivate(_))));
}

fn store_again(dir: &TempDir) -> Store {
    Store::open(&dir.file("s.db")).unwrap()
}

#[test]
fn preferences_are_changed_with_nobody_in_between() {
    let dir = TempDir::new("session-preferences-change");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    let change = |next: &[u8]| {
        store.change_preferences::<Error>(&account, |kept| {
            Ok([kept.unwrap_or(b"nothing"), next].concat())
        })
    };
    change(b", one").unwrap();
    change(b", two").unwrap();
    let kept = || store.preferences(&account).unwrap().unwrap();
    assert_eq!(kept(), b"nothing, one, two");
    // Another process cannot write what the change would then undo.
    let other = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    other.busy_timeout(std::time::Duration::ZERO).unwrap();
    let write = "UPDATE preference SET bytes = x'00'";
    store
        .change_preferences::<Error>(&account, |kept| {
            assert!(other.execute(write, []).is_err());
            Ok(kept.unwrap().to_vec())
        })
        .unwrap();
    assert_eq!(kept(), b"nothing, one, two");
    // A change that is given up leaves them as they were, and the store free.
    let given_up = store.change_preferences(&account, |_| Err(Error::WritesClosed));
    assert!(matches!(given_up, Err(Error::WritesClosed)), "{given_up:?}");
    assert_eq!(kept(), b"nothing, one, two");
    assert_eq!(other.execute(write, []).unwrap(), 1);
}

#[test]
fn preferences_are_not_changed_while_writes_are_closed() {
    let dir = TempDir::new("session-preferences-closed");
    let store = store(&dir);
    let account = store.account(DID).unwrap().unwrap();
    store.set_power(PowerState::Asleep, None, NOW).unwrap();
    let refused = store.change_preferences::<Error>(&account, |_| panic!("it was asked"));
    assert!(matches!(refused, Err(Error::WritesClosed)), "{refused:?}");
    assert_eq!(store.preferences(&account).unwrap(), None);
}
