//! The `let-out` command: a door through which an account goes to another server.

use super::{Found, MOST_KEYS, Whose, key_given, read, show, shown};
use crate::moving::{server_did, typed};
use crate::{USAGE, now_micros};
use solarpds_server::identity::{has_its_key, same_address};
use solarpds_server::is_local;
use solarpds_store::{Destination, Here, Terms};
use std::net::IpAddr;

/// The command.
pub fn let_out(args: &[String]) -> Result<(), String> {
    let (mut to, mut in_did, mut drop_keys) = (None, None, Vec::new());
    let (mut code, mut forget) = (false, false);
    let told = read(args, &mut |flag, value| {
        match flag {
            "--to" => to = Some(server_given(flag, value()?)?),
            "--address-in-did" => in_did = Some(server_given(flag, value()?)?),
            "--drop-key" => drop_keys.push(key_given(flag, value()?)?),
            "--code" => code = true,
            "--forget" => forget = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    if forget && !told.close {
        return Err("--forget goes with --close".into());
    }
    let more = told.says_more() || in_did.is_some() || !drop_keys.is_empty();
    let address = match to {
        Some(address) if !told.close => address,
        None if told.close && !more && !code => return told.whose()?.close(told.directory, forget),
        // The code alone, for a door that is there.
        None if code && !more && !told.close => return give_code(&told.whose()?),
        _ => return Err(USAGE.into()),
    };
    let whose = told.whose()?;
    let server = server_did(&address)?;
    let terms = |found: &Found<'_>| {
        let mut terms = told.terms(found);
        let before = terms.to.filter(|before| before.address == address);
        terms.to = Some(Destination {
            in_did: in_did
                .clone()
                .or(before.map(|before| before.in_did))
                .unwrap_or_else(|| address.clone()),
            address: address.clone(),
            server: server.clone(),
        });
        if !drop_keys.is_empty() {
            terms.drop_keys.clone_from(&drop_keys);
        }
        may_go(&whose, found, &terms)?;
        Ok(terms)
    };
    whose.open(&told, &terms, &|found, terms| say(&whose, found, terms))?;
    if code { give_code(&whose) } else { Ok(()) }
}

/// The address of a server that was given to a flag, with no slash at its end. Nothing but
/// a host is taken: this goes into a DID, and onto the screen of whoever moves. Without TLS
/// only this machine is, and what is on a home network.
pub(crate) fn server_given(flag: &str, url: &str) -> Result<String, String> {
    let url = url.trim_end_matches('/');
    let (host, with_tls) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(host), _) => (host, true),
        (None, Some(host)) => (host, false),
        (None, None) => ("", false),
    };
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || b".-:[]".contains(&b);
    if host.is_empty() || !host.bytes().all(is_plain) {
        return Err(format!(
            "{flag} is given {url:?}, which is not a server's address: one is https:// and a name"
        ));
    }
    let name = host_of(url);
    if with_tls || name == "localhost" || name.parse::<IpAddr>().is_ok_and(is_local) {
        Ok(url.to_owned())
    } else {
        Err(format!(
            "{flag} is given {url}: whoever is on the way there could read the account and take \
             it. A server elsewhere is asked with https://"
        ))
    }
}

/// The host in a server's address, without a port and without the brackets of an IPv6
/// address.
pub(crate) fn host_of(address: &str) -> &str {
    let host = address.split_once("://").map_or(address, |(_, host)| host);
    let host = host.split_once('/').map_or(host, |(host, _)| host);
    match host.strip_prefix('[').and_then(|v6| v6.split_once(']')) {
        Some((v6, _)) => v6,
        None => host.split_once(':').map_or(host, |(host, _)| host),
    }
}

/// Whether a handle is the name of a server or one below it.
pub(crate) fn is_below(handle: &str, host: &str) -> bool {
    let (handle, host) = (handle.to_ascii_lowercase(), host.to_ascii_lowercase());
    handle
        .strip_suffix(host.as_str())
        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
}

/// Refuses an account that cannot go through a door, or would come to harm by it.
fn may_go(whose: &Whose<'_>, found: &Found<'_>, terms: &Terms) -> Result<(), String> {
    let (did, state) = (&whose.did, found.state);
    let account = whose.store.account(did).map_err(|e| e.to_string())?;
    let account = account.ok_or_else(|| format!("no account {did} in that store"))?;
    if found.now.before.account != Here::Active && found.now.before.operation.is_none() {
        return Err(format!(
            "{did} is not active here, so it does not go from here"
        ));
    }
    let us = state.pds().unwrap_or_default();
    if !has_its_key(&whose.store, &account, state)? {
        return Err(format!(
            "the PLC directory names {} for {did}, and another key than this store has: this \
             server cannot let it go",
            shown(state.pds(), "no server")
        ));
    }
    let our_did = format!("did:web:{}", host_of(us));
    if let Some(to) = &terms.to
        && (same_address(&to.address, us)
            || same_address(&to.in_did, us)
            || to.server.eq_ignore_ascii_case(&our_did))
    {
        return Err(format!("{} is this server", to.address));
    }

    let keys = &state.rotation_keys;
    if let Some(key) = terms.drop_keys.iter().find(|key| !keys.contains(key)) {
        return Err(format!("--drop-key {key}: {did} has no such rotation key"));
    }
    let ours = whose.our_keys()?;
    let place = keys.iter().position(|key| ours.contains(key));
    let place = place.ok_or_else(|| {
        format!("{did} lists no rotation key of this server's, which cannot sign for it then")
    })?;
    let stays = |key: &&String| !terms.drop_keys.contains(key);
    // Without one, whoever has the pass and the code has the account for good.
    if !keys.iter().take(place).any(|key| stays(&key)) {
        return Err(format!(
            "{did} has no rotation key above this server's, and whoever has the pass and the code \
             would have the account for good: nobody could take it back. Make a key of your own \
             with `solarpds plc key <key-file>` and put it there with `solarpds plc change {} {did} \
             --recovery-key <did:key>`. `solarpds move-out` does without one",
            typed(whose.path)
        ));
    }
    let left = keys.iter().filter(stays).count();
    if left > MOST_KEYS {
        return Err(format!(
            "{did} has {left} rotation keys, and the directory takes {MOST_KEYS}: --drop-key takes \
             one out"
        ));
    }

    if terms.handle.is_none()
        && let Some(handle) = state
            .handle()
            .filter(|handle| is_below(handle, host_of(us)))
    {
        return Err(format!(
            "the handle {} belongs to this server and does not go along: give the one that the \
             account is to have with --handle",
            shown(Some(handle), "")
        ));
    }
    let missing = whose.store.missing_blobs(&account);
    let missing = missing.map_err(|e| e.to_string())?.len();
    if missing > 0 && !terms.leave_missing_blobs {
        return Err(format!(
            "{missing} of the blobs that the account's records name are not here, and would be \
             missing there: --leave-missing-blobs lets it go without them"
        ));
    }
    Ok(())
}

/// Says what follows for whoever opened it.
fn say(whose: &Whose<'_>, found: &Found<'_>, terms: &Terms) -> Result<(), String> {
    let ours = whose.our_keys()?;
    let mut above = true;
    show(&whose.did, found.state, &mut |key| {
        if ours.contains(key) {
            above = false;
            "this server's: the new one's takes its place"
        } else if terms.drop_keys.contains(key) {
            "it goes, as you say"
        } else if above {
            "it stays, and can take the account back. Is this yours?"
        } else {
            "it stays, below the new server's"
        }
    });
    if let Some(to) = &terms.to {
        println!(
            "The door leads to {}, which says that it is {}, and to no other server. The handle \
             will be {}.",
            to.address,
            to.server,
            shown(
                terms.handle.as_deref().or(found.state.handle()),
                "the one that the tool gives"
            )
        );
    }
    println!(
        "From the first time that somebody signs in with the pass, nothing can be written to the \
         account here until it has gone or the door is closed. What it has in spaces stays behind: \
         `solarpds move-out` takes that along.\n\
         The pass alone lets a tool read everything of the account and make it at the new server. \
         Choose another password there."
    );
    let again = whose.command("let-out");
    println!("The code for the last step, when the tool asks for it: {again} --code");
    println!("To close it: {again} --close");
    Ok(())
}

/// Makes the code for the signature, and shows it this once.
fn give_code(whose: &Whose<'_>) -> Result<(), String> {
    let code = whose.store.new_door_code(&whose.did, now_micros()?);
    let code = code.map_err(|e| format!("{}: {e}", whose.did))?;
    println!(
        "The code, which is shown this once: {code}\n\
         One that was made before is no good any more.\n\
         Whoever has this and the pass has the account for good, wherever they take it. You have \
         72 hours to take it back with your recovery key: solarpds recover. Send it by another way \
         than the pass."
    );
    Ok(())
}
