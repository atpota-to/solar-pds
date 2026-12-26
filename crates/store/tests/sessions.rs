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
use solarpds_store::{Error, PowerState, Store};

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
