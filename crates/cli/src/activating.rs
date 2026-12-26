//! The `activate` command: an account that is here and inactive takes writes again.

use crate::{USAGE, account_of, moving, not_made, now_micros, open};
use solarpds_drisl::Value;
use solarpds_repo::atproto_key;

/// The command. It goes by the DID document that the store has, as `--without-asking` says.
/// Without that it is to ask the directory first, and does not yet.
pub fn activate(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--without-asking" => {}
            "--plc" => return Err(not_made("activate --plc")),
            _ => plain.push(arg.as_str()),
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    let account = account_of(&store, did)?;
    // Relays check what the repo is signed with against the DID
    // document; one that names another key would refuse it.
    let signing = store
        .signing_key_public(&account)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the store holds no signing key for {did}"))?;
    let doc = store
        .did_doc(&account)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            format!("the store has no DID document for {did}: give it one with identity first")
        })?;
    let named = Value::decode(&doc).ok().and_then(|doc| atproto_key(&doc));
    if named.as_ref() != Some(&signing) {
        return Err(format!(
            "{did}'s DID document does not name the key the store signs with, \
             did:key:{}; relays would refuse its repo",
            signing.to_multikey()
        ));
    }
    store
        .activate(did, now_micros()?)
        .map_err(|e| e.to_string())?;
    println!("{did} is active");
    // An app may make one of them anew at once, now that it can.
    if let Some(said) = moving::without_their_space(&store, &account, path)? {
        println!("{said}");
    }
    Ok(())
}
