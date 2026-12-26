//! The `let-in` command: a door through which an account comes here.

use super::{Found, MOST_KEYS, Whose, key_given, read, show, shown};
use crate::{USAGE, check_hostname};
use solarpds_server::identity::{has_its_key, names};
use solarpds_store::{Here, Terms};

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
        Ok(terms)
    };
    whose.open(&told, &terms, &|found, terms| {
        say(&whose, found, terms, &us)
    })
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
        Here::Inactive(_) if is_here => Err(format!(
            "{} is here already, and the PLC directory names this server and the account's key for \
             it, so nothing has to come in. It is only not active: `{}`",
            whose.did,
            whose.command("activate")
        )),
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
        let ours = whose.our_keys()?;
        show(&whose.did, found.state, &mut |key| {
            if terms.recovery_keys.contains(key) {
                "yours, and it stays above this server's"
            } else if ours.contains(key) {
                "this server's"
            } else {
                "it goes, if a tool of others does the move"
            }
        });
        println!(
            "A tool of others takes every key out that was not given here with --recovery-key; \
             `move-out`, and a Solar PDS as the old server, keep those above their own. If one of \
             them is yours, give it: whoever has it can take the account back for 72 hours."
        );
        println!(
            "The pass is the new password for the tool that does the move, at {us}, and this server \
             has to be running. The handle will be {}.",
            shown(
                terms.handle.as_deref().or(found.state.handle()),
                "the one that the tool gives"
            )
        );
    }
    println!("To close it: {} --close", whose.command("let-in"));
    Ok(())
}
