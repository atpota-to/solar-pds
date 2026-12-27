//! The `delete-account` command: an account that lives elsewhere, or nowhere, and all that is
//! kept of it here goes for good. What that is is shown first, and it takes a yes.
//!
//! The first step of it is a short one, after which the account is nobody's. The rest can be
//! cut off, and the same command goes on with it.

use crate::letting::shown;
use crate::recovering::asking::{UNCHANGED, agrees};
use crate::settling::{halted, settling};
use crate::{USAGE, no_account, now_micros, open_to_end};
use solarpds_drisl::Cid;
use solarpds_repo::plc;
use solarpds_server::identity::{Halt, Present, address};
use solarpds_server::plc_directory::DEFAULT;
use solarpds_store::{Door, Error, Here, Store, Then};

/// The command.
pub fn delete_account(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut still_named_here, mut forget, mut yes) = (false, false, false);
    let mut directory = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--still-named-here" => still_named_here = true,
            "--forget" => forget = true,
            "--yes" => yes = true,
            "--plc" => directory = Some(rest.next().ok_or("--plc needs a URL")?.clone()),
            _ => plain.push(arg.as_str()),
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open_to_end(path)?;
    let words = |e: Error| format!("{did}: {e}");
    let deleted = store.deleted_accounts().map_err(words)?;
    match deleted.iter().find(|(one, _)| one == did) {
        Some((_, false)) => {
            println!("{did} was deleted here before, and nothing is left of it");
            return Ok(());
        }
        Some((_, true)) => {
            println!("{did} is deleted, but not all of it is gone. That goes on now")
        }
        None => {
            // If none is named, it is the one that the server on this store goes by.
            let directory = match directory {
                Some(given) => given,
                None => match store.served().map_err(words)? {
                    Some(served) => served.directory,
                    None => DEFAULT.to_owned(),
                },
            };
            let agrees = &|| yes || agrees();
            delete(&store, did, &directory, still_named_here, forget, agrees)?;
        }
    }
    store.clear_deleted().map_err(|e| {
        format!(
            "{did}: {e}. It is deleted, but not all of it is gone: the same command again goes on \
             with that"
        )
    })?;
    println!("nothing of it is left here. Copies of this store have it all still");
    Ok(())
}

/// The first step: the account is nobody's after it.
fn delete(
    store: &Store,
    did: &str,
    directory: &str,
    still_named_here: bool,
    forget: bool,
    agrees: &dyn Fn() -> bool,
) -> Result<(), String> {
    let words = |e: Error| format!("{did}: {e}");
    let mut before = store.before(did).map_err(words)?;
    // What needs nobody's answer is said without one.
    match before.account {
        Here::No => return Err(no_account(did)),
        Here::Active => return Err(words(Error::StillActive)),
        Here::Inactive(_) => {}
    }
    if store.door(did, now_micros()?).map_err(words)?.is_some() {
        return Err(words(Error::DoorOpen));
    }
    let is_used =
        |door: &Door| !door.is_out() && (door.signed_in.is_some() || door.active.is_some());
    let mut came_in = before.door.as_deref().is_some_and(is_used);
    let mut server = None;
    if still_named_here {
        came_in |= store.known(did).map_err(words)?.import.is_some();
    } else {
        let now = not_named_here(store, did, directory, forget)?;
        came_in |= never_named_here(&now);
        server = now.seen.chain.server().map(str::to_owned);
        before = now.before;
    }
    show(store, did, server.as_deref()).map_err(words)?;
    if !agrees() {
        return Err(UNCHANGED.into());
    }
    let kept = before.operation.as_ref().map(|kept| kept.maker);
    let owner = store.owner().map_err(words)?;
    store
        .delete_account(&before, forget, now_micros()?)
        .map_err(|e| refused(did, e))?;
    println!("{did} is deleted: nobody can read it here or sign in to it, and relays are told");
    if let Some(maker) = kept {
        println!(
            "the operation of `solarpds {}` is let go of. Whoever has it can still send it",
            maker.name()
        );
    }
    if owner.is_some_and(|owner| owner.did == did) {
        println!(
            "it was the owner of this box, so Power and The box are shown to nobody until \
             `solarpds owner` names another"
        );
    }
    if came_in {
        println!(
            "its old server may have signed an operation that names this server. If that is sent \
             after this, the DID points here, and `solarpds recover` is the way out"
        );
    }
    Ok(())
}

/// Shows what is about to go, and what is known of where else that is. `server` is the one
/// that the DID names, if it was asked.
fn show(store: &Store, did: &str, server: Option<&str>) -> Result<(), Error> {
    let Some(account) = store.account(did)? else {
        return Ok(());
    };
    println!(
        "This goes for good:\n  {did}  {}\n  {} records, and the {} pictures and other files that \
         they name\n  what it wrote in spaces, its settings, its keys and its passwords here",
        account.handle.as_deref().unwrap_or("(no handle)"),
        store.counts_of(&account)?.1,
        store.referenced_blob_count(&account)?
    );
    let Some(server) = server else {
        println!("If its DID names it here, nobody can write to it anywhere afterwards.");
        return Ok(());
    };
    let known = store.elsewhere(&account, &address(server))?;
    // What was sent there stands there, once that server was seen to have it. A tool may have
    // taken there what was written since.
    let at = |commit: Option<Cid>| commit == Some(account.commit);
    let is_there = if at(known.sent) || at(known.there.map(|there| there.commit)) {
        "to which all of its posts were sent from here. If that server was put back to a copy since, \
         look at it there first"
    } else if known.sent.is_some() {
        "and what was posted here since it was sent there last may be in this store alone"
    } else {
        "and whether that server has all of it is not known here: look at it there first"
    };
    println!("Its DID names {}, {is_there}.", shown(Some(server), ""));
    Ok(())
}

/// Why the store does not delete it.
fn refused(did: &str, why: Error) -> String {
    match why {
        Error::OnItsWay(maker) => format!(
            "{did}: {why}. With --forget the account is deleted all the same, and whoever has the \
             operation of `solarpds {}` can still send it",
            maker.name()
        ),
        why => format!("{did}: {why}"),
    }
}

/// What there is of an account whose DID does not name it here. Whatever is on its way is
/// settled first, unless it is to be let go of. Refused if the DID names it here, or nobody
/// can say.
fn not_named_here(
    store: &Store,
    did: &str,
    directory: &str,
    forget: bool,
) -> Result<Box<Present>, String> {
    let settling = settling(store, Some(directory));
    let now = match forget {
        true => settling.seen(did),
        false => settling.ready(did),
    };
    let now = now.map_err(|why| match why {
        Halt::Store(why) => refused(did, why),
        why => format!(
            "{}. If the account is to go whatever its DID names: --still-named-here",
            halted(did, why)
        ),
    })?;
    // One that is let go of may have landed: then the DID names a key of this store that the
    // account does not have yet, unless the operation has it leave.
    let named = now.seen.chain.signing_key();
    let kept = now.before.operation.as_ref();
    let is_of_kept = kept.is_some_and(|kept| {
        kept.maker.then() != Then::Leave && kept.signed.state().signing_key() == named
    });
    if named.is_some() && (is_of_kept || now.before.is_named_by(&now.seen)) {
        return Err(format!(
            "{did} names the account here, and nobody could write to it anywhere once it is gone: \
             move it to another server first. If it is to go all the same: --still-named-here"
        ));
    }
    Ok(now)
}

/// Whether none of the DID's operations ever named the account here: it was brought here, and
/// its move did not come to an end.
fn never_named_here(now: &Present) -> bool {
    let ours = now.before.signing_key();
    let names_it = |op| plc::state_of(op).is_ok_and(|state| state.signing_key() == ours.as_deref());
    ours.is_some() && !now.log.is_empty() && !now.log.iter().any(names_it)
}
