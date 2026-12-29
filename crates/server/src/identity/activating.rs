//! An account made active because its DID says that it is here, and what its owner has to
//! hear once it is.
//!
//! For a tool that asks for it over the network and for the command at the machine: both
//! ask the DID itself, afresh, and both believe nothing else.

use super::{Halt, Present, Settling, handle, key_of_ours, same_address};
use crate::moving;
use solarpds_drisl::Value;
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{self, State};
use solarpds_store::{Done, Error, Here, Store};

/// How many of the keys that signed an account's repo before may have signed what comes.
pub const KEYS_BEFORE: usize = 16;

/// The keys that a DID's operations have named for its account's repo, the newest first, and
/// `most` of them. A server that takes a repo in need not sign it anew, so until its owner
/// writes something it is as the server before signed it.
pub fn keys_before(log: &[Value], most: usize) -> Vec<PublicKey> {
    let mut keys = Vec::new();
    for state in log.iter().rev().filter_map(|op| plc::state_of(op).ok()) {
        if let Some(Ok(key)) = state.signing_key().map(PublicKey::from_did_key)
            && !keys.contains(&key)
            && keys.len() < most
        {
            keys.push(key);
        }
    }
    keys
}

/// This store's own rotation keys, as `did:key`s, the newest first.
pub fn our_keys(store: &Store) -> Result<Vec<String>, Error> {
    let keys = store.plc_rotation_keys()?;
    Ok(keys.iter().map(|key| key.public().to_did_key()).collect())
}

/// Whether a DID says that its account is at the server with this address and this store: it
/// names both, the store by the key that signs the account's repo, and if it has rotation
/// keys, one of them is the store's. If not, why not.
pub fn is_at(store: &Store, now: &Present, address: &str) -> Result<Result<(), String>, Error> {
    let did = &now.before.did;
    let server = now.seen.chain.server();
    if !server.is_some_and(|server| same_address(server, address)) {
        let server = solarpds_fetch::printable(server.unwrap_or("no server").as_bytes(), 200);
        return Ok(Err(format!(
            "{did} names {server}, and this server is {address}"
        )));
    }
    if !now.before.is_named_by(&now.seen) {
        return Ok(Err(format!(
            "{did} names another signing key than the one that this server has for the account"
        )));
    }
    if let Some(state) = &now.state
        && key_of_ours(store, &state.rotation_keys)?.is_none()
    {
        return Ok(Err(format!(
            "{did} has none of this server's rotation keys, so nothing about it could be changed \
             from here. The newest is {}",
            store.plc_rotation_key()?.public().to_did_key()
        )));
    }
    Ok(Ok(()))
}

impl Settling<'_> {
    /// Has an account active that `may` be so by what its DID says now, with the handle and the
    /// document that the DID has. For one that is active those are taken over. What is on its
    /// way is not settled first: [`Settling::ready`] does that.
    pub fn take_up(
        &self,
        did: &str,
        may: &dyn Fn(&Store, &Present) -> Result<(), Halt>,
    ) -> Result<(Box<Present>, Done), Halt> {
        let mut done = Done::default();
        let now = self.acting(did, &mut |now| {
            let time = (self.now)();
            done = self.place.write(&mut |store| {
                may(store, now)?;
                Ok(store.take_up(&now.before, &now.seen, time)?)
            })?;
            Ok(())
        })?;
        Ok((now, done))
    }

    /// Has an account active here whose DID says that it is ([`is_at`]). The DID is asked
    /// itself, whatever was heard of it a moment ago. What is on its way is settled before,
    /// and if it stays so this is refused. That its repo has come is for the caller.
    pub fn activate(&self, did: &str, address: &str) -> Result<Box<Present>, Halt> {
        self.ask_anew();
        self.ready(did)?;
        let may = |store: &Store, now: &Present| is_at(store, now, address)?.map_err(Halt::Unfit);
        Ok(self.take_up(did, &may)?.0)
    }
}

/// Whether an account has a repo here: one that was brought, or that something was written
/// to, or an empty one of an account that began here or was never anywhere else. Relays would
/// take an empty one for all that there is.
pub fn has_repo(store: &Store, now: &Present) -> Result<bool, Error> {
    let before = &now.before;
    let Some(account) = store.account(&before.did)? else {
        return Ok(false);
    };
    let is_waited_for = before.door.as_ref().is_some_and(|door| !door.is_out());
    if before.account == Here::Active || moving::has_repo(store, &account)? {
        return Ok(true);
    }
    let Some(first) = now.log.first() else {
        // Of a `did:web` nothing says where it was before.
        return Ok(!is_waited_for);
    };
    let first = plc::state_of(first).ok();
    let made_with = first.as_ref().and_then(|state| state.signing_key());
    let signing = before.signing_key();
    let ours = our_keys(store)?;
    let mut all = now.log.iter().map(plc::rotation_keys);
    Ok(
        signing.as_deref() == made_with
            || all.all(|keys| keys.iter().any(|key| ours.contains(key))),
    )
}

/// The server that an account was at last between two times that its DID named the key it has
/// here, as it may be shown.
pub fn was_at(now: &Present) -> Option<String> {
    let ours = now.before.signing_key()?;
    let is_ours = |state: &State| state.signing_key() == Some(ours.as_str());
    let mut states = now.log.iter().filter_map(|op| plc::state_of(op).ok()).rev();
    let away = states.find(|state| !is_ours(state))?;
    let server = away.pds()?;
    states
        .any(|state| is_ours(&state))
        .then(|| solarpds_fetch::printable(server.as_bytes(), 200))
}

/// How somebody changes `what` of a DID, as options of `solarpds plc change`. A `did:web` has no
/// operations, and what its owner publishes is all that it says.
pub fn to_change(path: &str, did: &str, what: &str) -> String {
    changing(did, &format!("{path} {did} {what}"))
}

/// The same for whoever knows the path, and what else that command takes.
pub(super) fn changing(did: &str, with: &str) -> String {
    if did.starts_with("did:web:") {
        "its owner publishes another document".into()
    } else {
        format!("solarpds plc change {with}")
    }
}

/// That an account has not the handle here that its DID `names`, if so, in the words that
/// [`left_to_do`] has for it.
pub fn without_handle(
    store: &Store,
    path: &str,
    did: &str,
    names: Option<&str>,
) -> Result<Option<String>, Error> {
    let (Some(account), Some(named)) = (store.account(did)?, names) else {
        return Ok(None);
    };
    let here = account.handle.as_deref();
    if here.is_some_and(|here| here.eq_ignore_ascii_case(named)) {
        return Ok(None);
    }
    let why = match store.account_by_handle(named)? {
        Some(other) => format!("another account here has it, {}", other.did),
        None => "it is not the one that this account was to come with".into(),
    };
    Ok(Some(format!(
        "{did} has {} here: its DID says {}, and {why}. Nobody finds it by that at this server. To \
         give it another: {}",
        here.unwrap_or("no handle"),
        solarpds_fetch::printable(named.as_bytes(), 253),
        to_change(path, did, "--handle <handle>")
    )))
}

/// What the owner of an account that is active here has to hear, each in a sentence or two
/// without the last full stop: that it did not get the handle its DID has, that its DID has not
/// the key for its spaces, and which rotation keys its DID has that are neither this store's
/// nor among those that the owner has `given`. `path` is what the store is called in what is
/// to be typed, and `state` what its operations make of the DID, if it is known.
pub fn left_to_do(
    store: &Store,
    path: &str,
    did: &str,
    state: Option<&State>,
    given: &[String],
) -> Result<Vec<String>, Error> {
    let account = store.account(did)?.ok_or(Error::NoSuchAccount)?;
    let document = store.did_doc(&account)?;
    let document = document.and_then(|document| Value::decode(&document).ok());
    let named = document.as_ref().and_then(handle);
    let mut told = Vec::from_iter(without_handle(store, path, did, named)?);
    if !store.spaces_on(&account)? {
        told.push(format!(
            "the DID does not name the key that this server has for its spaces, so nobody can check \
             what {did} writes in them: solarpds spaces on {path} {did}"
        ));
    }
    let ours = our_keys(store)?;
    for key in state.map_or(&[][..], |state| &state.rotation_keys) {
        if !ours.contains(key) && !given.contains(key) {
            told.push(format!(
                "whoever has {key} can take this account. If it is yours, nothing is to be done; \
                 if not: solarpds plc change {path} {did} --drop-key {key}"
            ));
        }
    }
    Ok(told)
}
