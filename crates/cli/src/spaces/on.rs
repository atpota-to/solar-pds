//! `solarpds spaces on`: what has to be so before others can read what an
//! account writes in spaces, seen to.
//!
//! Whoever reads such a repo checks what they are given with the key that the
//! account's DID document names as `#atproto_kem`, of which the other half is
//! kept here. An account that was made before this program knew of spaces has
//! no such key, and its document cannot name it. Nor does that of one that was
//! brought here by other means than `move-in`. Then the key is made, and the
//! account's DID is given it in one more operation, which is signed with the
//! key this store keeps for that.
//!
//! It is safe to stop anywhere, and to run it again. The key is on the disk
//! before anybody hears of it, and the operation goes by
//! [`Settling::carry_out`](solarpds_server::identity::Settling::carry_out): it is
//! kept before it is sent, and none is made if the DID has the key. The
//! document is kept here once the directory shows it; that is also what tells
//! relays and app views to look again.
//!
//! An account is taken for one that lives here if its DID names the key that
//! its repo is signed with here. Nothing is ever changed for another.

use crate::moving::writes_open;
use crate::plc::{ended, present, signed, without_its_handle};
use crate::settling::{halted, settling};
use crate::{USAGE, account_of, new_kem_key, open};
use solarpds_repo::plc::State;
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_server::identity::{Present, SPACES_METHOD as METHOD, key_of_ours, unended};
use solarpds_store::{Account, By, Maker, Store};

/// The public half of an account's key for spaces.
pub(crate) fn public_half(secret: &[u8; 32]) -> Result<PublicKey, String> {
    SigningKey::from_bytes(Curve::P256, secret)
        .map(|key| key.public())
        .map_err(|_| "the key for spaces that the store has is not a key".to_owned())
}

/// The command.
pub(super) fn on(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut directory = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--plc" => directory = Some(rest.next().ok_or("--plc needs a URL")?.as_str()),
            _ => plain.push(arg.as_str()),
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    let account = account_of(&store, did)?;
    // Before anything is made or published: what is published has to be kept.
    writes_open(&store, path)?;
    let signing = store
        .signing_key_public(&account)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            format!(
                "the store has no key to sign the repo of {did} with, so the account does not \
                 live here yet: give it one with `solarpds signing-key` first"
            )
        })?;
    if !did.starts_with("did:plc:") {
        return by_its_owner(&store, path, &account);
    }

    let settling = settling(&store, directory);
    let now = present(&settling, did, |maker| maker == Maker::SpacesOn);
    let now = now.map_err(|e| {
        format!(
            "{}. Nothing was changed: run this again once it answers",
            unended(&e)
        )
    })?;
    lives_here(&now, &signing)?;
    let held = store.kem_key(&account).map_err(|e| e.to_string())?;
    let held = held.and_then(|key| public_half(&key).ok());
    let is_there = |key| now.state.as_ref().is_some_and(|state| names(state, &key));
    if held.is_some_and(is_there) && store.spaces_on(&account).map_err(|e| e.to_string())? {
        println!("the spaces of {did} are on already: nothing was changed");
        return Ok(());
    }
    let (mut handle, mut key_is) = (None, String::new());
    let end = settling.carry_out(did, By::SpacesOn, &mut |now| {
        handle.clone_from(&now.seen.handle);
        lives_here(now, &signing)?;
        let state = now.state.as_ref().ok_or("the DID has been ended")?;
        let key = its_key(&store, &account)?;
        key_is = key.to_did_key();
        // Published by somebody else, or by an earlier run that got no further.
        if names(state, &key) {
            return Ok(None);
        }
        let ours = key_of_ours(&store, &state.rotation_keys).map_err(|e| e.to_string())?;
        let ours = ours.ok_or_else(|| by_a_key_of_its_owner(&store, did, state, &key))?;
        let wanted = state.clone().with_method(METHOD, &key);
        signed(now.log.last(), &wanted, &ours).map(Some)
    });
    ended(path, did, end.map_err(|why| halted(did, why))?)?;
    without_its_handle(&store, path, did, handle.as_deref())?;
    println!("the spaces of {did} are on. Its DID names the key for them, {key_is}");
    Ok(())
}

/// Refuses a DID that does not say that the account lives here. `signing` is the public half
/// of the key that its repo is signed with here.
fn lives_here(now: &Present, signing: &PublicKey) -> Result<(), String> {
    let did = &now.before.did;
    if now.is_ended() {
        return Err(format!(
            "{did} has been ended by its owner, for good: nothing can be added to it"
        ));
    }
    let ours = signing.to_did_key();
    match now.seen.chain.signing_key() {
        Some(named) if named == ours => Ok(()),
        named => Err(format!(
            "nothing was changed: {did} names {} as the key its repo is signed with, and here \
             it is signed with {ours}. The account has moved to another server, or has not \
             finished moving to this one. The server it lives on is where its spaces are \
             switched on",
            named.map_or("no key".to_owned(), |named| {
                solarpds_fetch::printable(named.as_bytes(), 200)
            })
        )),
    }
}

/// Whether a DID names this key as the one its repos in spaces are read with.
fn names(state: &State, key: &PublicKey) -> bool {
    let key = key.to_did_key();
    state
        .verification_methods
        .iter()
        .any(|(name, named)| name == METHOD && *named == key)
}

/// The account's key for spaces, which is made and on the disk by the time it
/// is given.
fn its_key(store: &Store, account: &Account) -> Result<PublicKey, String> {
    let (new, _) = new_kem_key()?;
    let key = store.kem_key_or(account, &new).map_err(|e| {
        format!("the key for spaces could not be kept, so nothing was published: {e}")
    })?;
    public_half(&key)
}

/// For a DID that only its owner can change, such as a `did:web`: what the
/// document has to say.
fn by_its_owner(store: &Store, path: &str, account: &Account) -> Result<(), String> {
    let did = &account.did;
    if store.spaces_on(account).map_err(|e| e.to_string())? {
        println!("the spaces of {did} are on already: nothing was changed");
        return Ok(());
    }
    let key = its_key(store, account)?.to_multikey();
    println!(
        "The DID document of {did} is its owner's to change. For its spaces to be on, it has to \
         have this in its \"verificationMethod\", beside the keys that are there, or in the place \
         of one with the same id:"
    );
    println!();
    println!("    {{");
    println!("      \"id\": \"{did}#{METHOD}\",");
    println!("      \"type\": \"Multikey\",");
    println!("      \"controller\": \"{did}\",");
    println!("      \"publicKeyMultibase\": \"{key}\"");
    println!("    }}");
    println!();
    let place = match did.strip_prefix("did:web:") {
        Some(host) if !host.contains([':', '%']) => {
            format!("https://{host}/.well-known/did.json")
        }
        _ => "it".to_owned(),
    };
    println!("Once it is published, save {place} to a file and give the store the new document:");
    println!();
    println!("    solarpds identity {path} <the file>");
    println!();
    Err(format!(
        "the spaces of {did} are not on yet: its DID document has to name the key above first"
    ))
}

/// Prints what to publish, for a DID that this store's keys cannot sign for, and says that
/// it has to be.
fn by_a_key_of_its_owner(store: &Store, did: &str, state: &State, key: &PublicKey) -> String {
    let ours = store.plc_rotation_key();
    let ours = ours.map_or_else(|e| e.to_string(), |key| key.public().to_did_key());
    println!(
        "This server cannot change {did}: the key it signs such changes with, {ours}, is not \
         among the DID's rotation keys. Whoever holds one of these has to do it:"
    );
    println!();
    for key in &state.rotation_keys {
        // The directory's words, checked for no more than being text.
        println!("    {}", solarpds_fetch::printable(key.as_bytes(), 200));
    }
    println!();
    println!(
        "with one more operation, the same as the last but for this in its \
         \"verificationMethods\", beside the keys that are there, or in the place of one with \
         the same name:"
    );
    println!();
    println!("    \"{METHOD}\": \"{}\"", key.to_did_key());
    println!();
    println!("Then run this again: it finds the key in the PLC directory, and does the rest.");
    println!();
    format!("the spaces of {did} are not on yet: its DID has to name the key above first")
}
