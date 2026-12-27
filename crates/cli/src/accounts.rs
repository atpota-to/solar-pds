//! The `accounts` command: who is here, who was, and what is on its way for each.

use crate::moving::typed;
use crate::{USAGE, now_micros, open};
use solarpds_repo::datetime;
use solarpds_server::identity::standing;
use solarpds_store::{Account, Error, Here, Store};

/// The command. Nobody is asked for anything: what it says of a DID is what the last look at
/// it found, which the server does.
pub fn accounts(args: &[String]) -> Result<(), String> {
    let [path] = args else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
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
        if let Err(why) = say_more(&store, path, &account, now) {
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
fn say_more(store: &Store, path: &str, account: &Account, now: u64) -> Result<(), Error> {
    let did = &account.did;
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
    match (known.looked, known.found) {
        // It has been made active since.
        (Some(_), Some(found)) if is_active && found.ends_with("solarpds activate") => {}
        (Some(at), Some(found)) => println!("  looked at on {}: {found}", datetime(at)),
        (Some(at), None) => println!("  looked at on {}: nothing to see to", datetime(at)),
        _ => {}
    }
    // What is on its way says by itself what goes on with it.
    let Some(chain) = known
        .chain
        .filter(|_| !is_active && before.operation.is_none())
    else {
        return Ok(());
    };
    let server = chain.server().unwrap_or("no server");
    let server = solarpds_fetch::printable(server.as_bytes(), 200);
    if chain.signing_key().is_some() && chain.signing_key() == before.signing_key().as_deref() {
        println!(
            "  its DID names it here. If this store was put back to a copy from before it came here, \
             the same move as then brings what is missing. If not, `solarpds activate` has it active"
        );
    } else if known.import == Some(account.commit) {
        println!(
            "  its DID names {server}. It was copied here, and is not in use here. If it is to come, \
             the same command as before goes on with that. If not: `solarpds delete-account {} {did}`",
            typed(path)
        );
    } else {
        println!(
            "  its DID names {server}. If it is not active there, the same `solarpds move-out` as \
             before finishes that, or `solarpds activate` at that machine if it is a Solar PDS"
        );
    }
    Ok(())
}
