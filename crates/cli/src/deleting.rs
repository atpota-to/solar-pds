//! The `delete-account` command: an account that lives elsewhere, or nowhere, and all that is
//! kept of it here goes for good.
//!
//! The first step of it is a short one, after which the account is nobody's. The rest can be
//! cut off, and the same command goes on with it.

use crate::settling::{halted, settling};
use crate::{USAGE, now_micros, open_to_end};
use solarpds_repo::plc;
use solarpds_server::identity::{Halt, Present};
use solarpds_server::plc_directory::DEFAULT;
use solarpds_store::{Door, Error, Here, Store, Then};

/// The command.
pub fn delete_account(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut still_named_here, mut forget, mut directory) = (false, false, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--still-named-here" => still_named_here = true,
            "--forget" => forget = true,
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
            delete(&store, did, &directory, still_named_here, forget)?;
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
) -> Result<(), String> {
    let words = |e: Error| format!("{did}: {e}");
    let mut before = store.before(did).map_err(words)?;
    // What needs nobody's answer is said without one.
    match before.account {
        Here::No => return Err(format!("no account {did} in that store")),
        Here::Active => return Err(words(Error::StillActive)),
        Here::Inactive(_) => {}
    }
    if store.door(did, now_micros()?).map_err(words)?.is_some() {
        return Err(words(Error::DoorOpen));
    }
    let is_used =
        |door: &Door| !door.is_out() && (door.signed_in.is_some() || door.active.is_some());
    let mut came_in = before.door.as_deref().is_some_and(is_used);
    if still_named_here {
        came_in |= store.known(did).map_err(words)?.import.is_some();
    } else {
        let now = not_named_here(store, did, directory, forget)?;
        came_in |= never_named_here(&now);
        before = now.before;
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
