//! The `let-in` command: a door through which an account comes here.

use super::{Found, MOST_KEYS, Told, Whose, key_given, other_name, read, show, shown};
use crate::moving::handle_free;
use crate::plc::our_keys;
use crate::{USAGE, check_hostname, open};
use solarpds_drisl::Value;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::{Part, has_its_key, names};
use solarpds_store::{Here, Terms};
use solarpds_syntax::{Did, Handle};

/// How many bytes a gigabyte has.
const GB: u64 = 1_000_000_000;

/// The command.
pub fn let_in(args: &[String]) -> Result<(), String> {
    let (mut hostname, mut recovery) = (None, Vec::new());
    let (mut most, mut replace_posts) = (None, false);
    let told = read(args, &mut |flag, value| {
        match flag {
            "--hostname" => hostname = Some(value()?),
            "--recovery-key" => recovery.push(key_given(flag, value()?)?),
            "--most" => {
                let gigabytes: Option<u64> = value()?.parse().ok().filter(|most| *most > 0);
                most = gigabytes.and_then(|gigabytes| gigabytes.checked_mul(GB));
                if most.is_none() {
                    return Err("--most is given how many gigabytes the door takes in".into());
                }
            }
            "--replace-posts" => replace_posts = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    if told.close {
        let more = told.says_more() || most.is_some() || replace_posts || !recovery.is_empty();
        return if more {
            Err(USAGE.into())
        } else {
            told.whose()?.close(told.directory, false)
        };
    }
    let hostname = hostname.ok_or(USAGE)?;
    check_hostname(hostname)?;
    if recovery.len() >= MOST_KEYS {
        return Err(format!(
            "a DID has {MOST_KEYS} rotation keys at most, and one of them is this server's"
        ));
    }
    make_store(&told)?;
    let whose = told.whose()?;
    let us = format!("https://{hostname}");
    let terms = |found: &Found<'_>| {
        may_come(&whose, found, &us)?;
        let mut terms = told.terms(found);
        terms.to = None;
        terms.most = most.unwrap_or(terms.most);
        terms.replace_posts |= replace_posts;
        if !recovery.is_empty() {
            terms.recovery_keys.clone_from(&recovery);
        }
        // The one that is shown now is the one that comes, whatever the DID says by then.
        if terms.handle.is_none() {
            let handle = found.state.handle().filter(|it| Handle::new(it).is_ok());
            terms.handle = handle.map(str::to_owned);
        }
        handle_free(&whose.store, terms.handle.as_deref(), &whose.did)?;
        Ok(terms)
    };
    if let Some(other) = other_name(&whose.store, &us) {
        println!("{other}");
    }
    whose.open(&told, &terms, &|found, terms| {
        say(&whose, found, terms, &us)
    })
}

/// Makes the store if there is none, as this may come first at a new machine, and nothing if
/// what is given is no account at all.
fn make_store(told: &Told<'_>) -> Result<(), String> {
    if let [path, who] = told.plain.as_slice()
        && (Did::new(who).is_ok() || Handle::new(who).is_ok())
    {
        open(path, true)?;
    }
    Ok(())
}

/// Refuses an account that has not to come here by a door.
fn may_come(whose: &Whose<'_>, found: &Found<'_>, us: &str) -> Result<(), String> {
    let account = whose.store.account(&whose.did).map_err(|e| e.to_string())?;
    let Some(account) = account else {
        return Ok(());
    };
    let is_here = names(found.state, us) && has_its_key(&whose.store, &account, found.state)?;
    match found.now.before.account {
        Here::Active if !is_here => Err(format!(
            "{did} is active here, and the PLC directory names {} for it, or another key than this \
             store has. If it is to come back from there, `{}` first",
            shown(found.state.pds(), "no server"),
            whose.command("deactivate"),
            did = whose.did,
        )),
        Here::Inactive(_) if is_here => {
            println!(
                "{} is here already, and the PLC directory names this server and the account's key \
                 for it. If nothing is to come in, as after `deactivate`, this is all it takes: \
                 `{}`",
                whose.did,
                whose.command("activate")
            );
            Ok(())
        }
        Here::Active | Here::Inactive(_) | Here::No => Ok(()),
    }
}

/// Says what follows for whoever opened it.
fn say(whose: &Whose<'_>, found: &Found<'_>, terms: &Terms, us: &str) -> Result<(), String> {
    if found.now.before.account == Here::Active {
        println!(
            "The account is active here already. So a tool may look at how things stand, bring blobs \
             that are missing and, for an hour, read what the account has in spaces, for a \
             `move-out` that was cut short to end. That is all."
        );
    } else {
        say_how(whose, found, terms, us)?;
    }
    println!(
        "It takes in {} GB at most: --most sets another bound. This closes it before its time, and \
         ends who has signed in with the pass, which a tool that signs out does not: {} --close",
        terms.most / GB,
        whose.command("let-in")
    );
    Ok(())
}

/// Says what there is of the account elsewhere and what becomes of that, and gives whole lines
/// to copy for each of the tools that can bring it.
fn say_how(whose: &Whose<'_>, found: &Found<'_>, terms: &Terms, us: &str) -> Result<(), String> {
    let did = &whose.did;
    let is_web = found.now.state.is_none();
    let ours = our_keys(&whose.store)?;
    show(did, found.state, &mut |key| {
        if terms.recovery_keys.contains(key) {
            "yours, and it stays above this server's"
        } else if ours.contains(key) {
            "this server's"
        } else {
            "it goes, if a tool of others does the move"
        }
    });
    if !is_web {
        println!(
            "A tool of others takes every key out that was not given here with --recovery-key; \
             `move-out`, and a Solar PDS as the old server, keep those above their own. If one of \
             them is yours, give it: whoever has it can take the account back for 72 hours."
        );
    }
    let account = whose.store.account(did).map_err(|e| e.to_string())?;
    if let Some(account) = &account {
        let passwords = whose.store.app_passwords(account);
        println!(
            "The account was here before. Its {} app passwords, its password and the apps that are \
             signed in to it go when it comes.",
            passwords.map_err(|e| e.to_string())?.len()
        );
    }
    let handle = terms.handle.as_deref().unwrap_or("<handle>");
    let pass = found.pass.as_deref().unwrap_or("'<the pass from before>'");
    let has_other = found.state.handle() != Some(handle);
    let with = if has_other { " --handle " } else { "" };
    let another = if has_other { handle } else { "" };
    println!(
        "\nIt comes with the handle {handle}. A name that is the old server's stops working once \
         the account has left: give another with --handle. The new password for whatever tool \
         brings it is the pass. `solarpds serve` has to be running, and to be reached at {us}. \
         Write nothing at the old server from the first line of a tool until its last has ended: \
         it would stay there.\n\n\
         From a Solar PDS, at the machine that it runs on:\n  \
         solarpds move-out '<store at the old server>' {did} --to {us} --password {pass}{with}{another}\n\
         From any server, with goat:\n  \
         goat account login -u {did} -p '<password at the old server>'\n  \
         goat account plc request-token\n  \
         goat account migrate --pds-host {us} --new-handle {handle} --new-password {pass} \
         --new-email any@example.com --plc-token '<code from the old server>'\n\
         From any server, with PDS MOOver: the new server is {us}, and the new password \
         {pass}, never left empty. Mail and invite code can be anything. Its field for a rotation \
         key stays empty: give yours here, with --recovery-key.\n"
    );
    if !is_web {
        return Ok(());
    }
    let (at, document) = to_publish(whose, found, handle, us)?;
    println!(
        "The old server signs nothing for a did:web, so a tool of others stops there, once all is \
         copied, whatever code it is given. That is as it has to be. Publish this then, and not \
         before, at {at}:\n\n\
         {document}\n\n\
         And then, here and at the old server:\n  \
         goat account login -u {did} -p {pass} --pds-host {us}\n  \
         goat account activate\n  \
         goat account login -u {did} -p '<password at the old server>' --pds-host '<the old server>'\n  \
         goat account deactivate\n"
    );
    Ok(())
}

/// What the owner of a `did:web` has to publish once all is copied, and where. The keys in it
/// are those that the account has here, or that wait for it.
fn to_publish(
    whose: &Whose<'_>,
    found: &Found<'_>,
    handle: &str,
    us: &str,
) -> Result<(String, String), String> {
    let (store, did) = (&whose.store, &whose.did);
    let fault = |e: solarpds_store::Error| e.to_string();
    let next = || store.next_keys_or_new(did).map_err(fault);
    let account = store.account(did).map_err(fault)?;
    let (signing, kem) = match &account {
        Some(account) => (
            store.signing_key_public(account).map_err(fault)?,
            store.kem_key(account).map_err(fault)?,
        ),
        None => (None, None),
    };
    let signing = signing.map_or_else(|| next().map(|keys| keys.signing.public()), Ok)?;
    let kem = kem.map_or_else(|| next().map(|keys| keys.kem), Ok)?;
    let kem = SigningKey::from_bytes(Curve::P256, &kem).map_err(|e| e.to_string())?;
    let part = Part {
        address: us,
        signing: &signing,
        spaces: Some(&kem.public()),
        rotation: &[],
        handle: Some(handle).filter(|it| Handle::new(it).is_ok()),
    };
    let present = Value::decode(&found.now.seen.document).map_err(|e| e.to_string())?;
    let document = part.document(did, Some(&present));
    document.ok_or_else(|| format!("no document can be written for {did}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
#[path = "in_tests.rs"]
mod tests;
