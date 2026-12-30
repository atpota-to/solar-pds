//! The `owner` command: names the account whose pages show how the box is, or says
//! which one that is.
//!
//! The first account that is made in an empty store, or moved to one, is named without it.
//! How full the battery is, everybody is told. The other figures say more: see
//! [`solarpds_store::readings`].

use crate::moving::typed;
use crate::{USAGE, open};
use solarpds_store::{Account, Store};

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

/// Names an account that has just come as the owner, if it is the only one there is and
/// nobody is named. Whoever has the machine has just brought it, and has it to themselves.
///
/// The account is there whatever comes of this, so it is said and no more.
pub fn name_first(store: &Store, did: &str) {
    let name = || {
        let mut accounts = store.accounts_page(None, 2)?;
        let only = accounts.pop().filter(|_| accounts.is_empty());
        match only.filter(|only| only.did == did) {
            Some(only) if store.owner()?.is_none() => store.set_owner(Some(&only)).map(|()| true),
            _ => Ok(false),
        }
    };
    match name() {
        Ok(true) => println!(
            "it is the first here, so it is the owner of this box, and is shown Power and The box \
             beside its own pages; `solarpds owner` names another, or nobody"
        ),
        Ok(false) => {}
        Err(why) => println!("nobody could be named as the owner of this box: {why}"),
    }
}

/// Says of an account that is the only one here that nobody is the owner, if so. For a command
/// that is run again: an earlier run, or the server, had it active without naming it, or whoever
/// has the machine has named nobody since.
pub fn say_if_nobody(store: &Store, path: &str, did: &str) {
    let is_only = || {
        let accounts = store.accounts_page(None, 2)?;
        let is_it = matches!(accounts.as_slice(), [only] if only.did == did);
        Ok::<_, solarpds_store::Error>(is_it && store.owner()?.is_none())
    };
    if is_only().unwrap_or(false) {
        println!(
            "nobody is the owner of this box, so Power and The box are shown to nobody. This names \
             this account: solarpds owner {} {did}",
            typed(path)
        );
    }
}

/// An account by its handle and its DID.
fn named(account: &Account) -> String {
    match &account.handle {
        Some(handle) => format!("{handle} ({})", account.did),
        None => account.did.clone(),
    }
}
