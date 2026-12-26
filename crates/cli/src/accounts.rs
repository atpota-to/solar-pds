//! The `accounts` command: who is here, who was, and what is on its way for each.

use crate::{USAGE, now_micros, open};
use solarpds_repo::datetime;
use solarpds_server::identity::standing;
use solarpds_store::{Error, Here, Store};

/// The command. Nobody is asked for anything: what it says of a DID is what the last look at
/// it found, which the server does.
pub fn accounts(args: &[String]) -> Result<(), String> {
    let [store] = args else {
        return Err(USAGE.into());
    };
    let store = open(store, false)?;
    let now = now_micros()?;
    let words = |e: Error| e.to_string();
    for did in store.account_dids().map_err(words)? {
        let Some(account) = store.account(&did).map_err(words)? else {
            continue;
        };
        let handle = account.handle.as_deref().unwrap_or("(no handle)");
        println!(
            "{did}  {handle}  revision {}  commit {}",
            account.rev, account.commit
        );
        // What is kept of one that cannot be read is no reason to say nothing of the others.
        if let Err(why) = say_more(&store, &did, now) {
            println!("  {why}");
        }
    }
    for did in not_here(&store).map_err(words)? {
        println!("{did}  (no account here yet)");
        if let Err(why) = say_standing(&store, &did, now) {
            println!("  {why}");
        }
    }
    for (did, is_going) in store.deleted_accounts().map_err(words)? {
        println!("{did}  (deleted)");
        if is_going {
            println!(
                "  not all of it is gone: the same `solarpds delete-account` goes on with that"
            );
        }
        if let Some(found) = store.known(&did).map_err(words)?.found {
            println!("  {found}");
        }
    }
    Ok(())
}

/// DIDs that somebody is let in as, or is to become, whose account is not here.
fn not_here(store: &Store) -> Result<Vec<String>, Error> {
    let doors = store.doors()?.into_iter().map(|(did, _)| did);
    let mut all: Vec<String> = doors
        .chain(store.operations()?.into_iter().map(|(did, _)| did))
        .collect();
    all.sort_unstable();
    all.dedup();
    let mut found = Vec::new();
    for did in all {
        if store.account(&did)?.is_none() {
            found.push(did);
        }
    }
    Ok(found)
}

/// Says how a DID stands between this server and another.
fn say_standing(store: &Store, did: &str, now: u64) -> Result<(), Error> {
    for line in standing(store, did, now)? {
        println!("  {line}");
    }
    Ok(())
}

/// Says of an account what is not in its first line.
fn say_more(store: &Store, did: &str, now: u64) -> Result<(), Error> {
    let before = store.before(did)?;
    let is_active = before.account == Here::Active;
    println!(
        "  {}",
        if is_active {
            "active"
        } else {
            "not active here"
        }
    );
    say_standing(store, did, now)?;
    let known = store.known(did)?;
    let ours = before.signing_key();
    let names_it = known.chain.is_some_and(|chain| {
        chain.signing_key().is_some() && chain.signing_key() == ours.as_deref()
    });
    match (known.looked, known.found) {
        (Some(at), Some(found)) => println!("  looked at on {}: {found}", datetime(at)),
        // It may have become inactive since.
        (Some(at), None) if is_active || !names_it => {
            println!("  looked at on {}: nothing to see to", datetime(at));
        }
        (None, None) if is_active || !names_it => {}
        _ => println!("  its DID names it here: `solarpds activate` has it active"),
    }
    Ok(())
}
