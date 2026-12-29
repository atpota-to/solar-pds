//! The `owner` command: names the account whose pages show how the box is, or says
//! which one that is.
//!
//! Nobody is until this has been run. How full the battery is, everybody is told. The other
//! figures say more: see [`solarpds_store::readings`].

use crate::{USAGE, open};
use solarpds_store::Account;

/// The `owner` command.
pub fn owner(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (store, change) = match args.as_slice() {
        [store] => (store, None),
        [store, "--nobody"] => (store, Some(None)),
        [store, name] if !name.starts_with('-') => (store, Some(Some(*name))),
        _ => return Err(USAGE.into()),
    };
    let store = open(store, false)?;
    let failed = |e: solarpds_store::Error| e.to_string();
    if let Some(name) = change {
        let account = match name {
            None => None,
            Some(name) if name.starts_with("did:") => store.account(name).map_err(failed)?,
            Some(name) => store.account_by_handle(name).map_err(failed)?,
        };
        if let (None, Some(name)) = (&account, name) {
            return Err(format!("no account {name} in that store"));
        }
        store.set_owner(account.as_ref()).map_err(failed)?;
    }
    let Some(owner) = store.owner().map_err(failed)? else {
        println!("nobody is the owner of this box, so Power and The box are shown to nobody");
        return Ok(());
    };
    println!("{} is the owner of this box", named(&owner));
    if change.is_some() {
        println!(
            "whoever signs in to its account page is shown Power and The box as well: hour by \
             hour what is drawn and what comes in, how the machine is, and who has an account here"
        );
    }
    Ok(())
}

/// An account by its handle and its DID.
fn named(account: &Account) -> String {
    match &account.handle {
        Some(handle) => format!("{handle} ({})", account.did),
        None => account.did.clone(),
    }
}
