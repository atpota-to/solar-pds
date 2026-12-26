//! An account made active because its DID says that it is here, and what its owner has to
//! hear once it is.
//!
//! For a tool that asks for it over the network and for the command at the machine: both
//! ask the DID itself, afresh, and both believe nothing else.

use super::{Halt, Present, Settling, handle, key_of_ours, same_address};
use solarpds_drisl::Value;
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{self, State};
use solarpds_store::{Error, Store};

/// How many of the keys that signed an account's repo before may have signed what comes.
const KEYS_BEFORE: usize = 16;

/// The keys that a DID's operations have named for its account's repo, the newest first. A
/// server that takes a repo in need not sign it anew, so until its owner writes something
/// it is as the server before signed it.
pub fn keys_before(log: &[Value]) -> Vec<PublicKey> {
    let mut keys = Vec::new();
    for state in log.iter().rev().filter_map(|op| plc::state_of(op).ok()) {
        if let Some(Ok(key)) = state.signing_key().map(PublicKey::from_did_key)
            && !keys.contains(&key)
            && keys.len() < KEYS_BEFORE
        {
            keys.push(key);
        }
    }
    keys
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
    /// Has an account active here whose DID says that it is ([`is_at`]), with the handle and
    /// the document that the DID has. The DID is asked itself, whatever was heard of it a
    /// moment ago. What is on its way is settled before, and if it stays so this is refused.
    ///
    /// For one that is active already the handle and the document are taken over. That its
    /// repo has come is for the caller.
    pub fn activate(&self, did: &str, address: &str) -> Result<Present, Halt> {
        self.ask_anew();
        self.ready(did)?;
        self.acting(did, &mut |now| {
            let time = (self.now)();
            let store = self.place.store();
            is_at(&store, now, address)?.map_err(Halt::Unfit)?;
            store.take_up(&now.before, &now.seen, time)?;
            Ok(())
        })
    }
}

/// What the owner of an account that is active here has to hear, each in a sentence or two
/// without the last full stop: that it did not get the handle its DID has, that its DID has not
/// the key for its spaces, and which rotation keys its DID has that are neither this store's
/// nor among those that the owner has `given`. `state` is what its operations make of the DID,
/// if it is known.
pub fn left_to_do(
    store: &Store,
    did: &str,
    state: Option<&State>,
    given: &[String],
) -> Result<Vec<String>, Error> {
    let account = store.account(did)?.ok_or(Error::NoSuchAccount)?;
    let mut told = Vec::new();
    let document = store.did_doc(&account)?;
    let document = document.and_then(|document| Value::decode(&document).ok());
    if let Some(named) = document.as_ref().and_then(handle)
        && !account
            .handle
            .as_ref()
            .is_some_and(|here| here.eq_ignore_ascii_case(named))
    {
        let why = match store.account_by_handle(named)? {
            Some(_) => "another account here has it",
            None => "it is not the one that this account was to come with",
        };
        let named = solarpds_fetch::printable(named.as_bytes(), 253);
        told.push(format!(
            "it has no handle here: its DID says {named}, and {why}. To give it one: \
             solarpds plc change <store> {did} --handle <handle>"
        ));
    }
    if !store.spaces_on(&account)? {
        told.push(format!(
            "its DID does not name the key that this server has for its spaces, so nobody can check \
             what it writes in them: solarpds spaces on <store> {did}"
        ));
    }
    let ours = store.plc_rotation_keys()?;
    for key in state.map_or(&[][..], |state| &state.rotation_keys) {
        let is_ours = ours.iter().any(|ours| ours.public().to_did_key() == *key);
        if !is_ours && !given.contains(key) {
            let key = solarpds_fetch::printable(key.as_bytes(), 200);
            told.push(format!(
                "whoever has {key} can take this account. If it is yours, nothing is to be done; \
                 if not: solarpds plc change <store> {did} --drop-key {key}"
            ));
        }
    }
    Ok(told)
}
