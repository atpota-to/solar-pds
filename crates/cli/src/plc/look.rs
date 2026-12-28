//! `plc look`: what the PLC directory has of the accounts here, and what of that is not as
//! it should be. And how the other commands show a DID that they are about to change.
//!
//! It is for whoever is afraid that an account is being taken. So it says of every key whose
//! it is, as far as that is known here, and of what was done in the last three days until when
//! it can be undone. Nothing is written down of what it finds: that is for the look that the
//! server has, which would else take it for seen.

use crate::letting::{show, show_else, shown};
use crate::moving::typed;
use crate::recovering::asking::lines;
use crate::settling::settling;
use crate::{USAGE, open};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::{self, State};
use solarpds_server::identity::{Present, finding};
use solarpds_server::plc_directory;
use solarpds_store::{Error, Link, Store};
use std::time::Duration;

/// For how long an operation can be undone by a higher key.
pub(super) const WINDOW: Duration = Duration::from_secs(72 * 60 * 60);

/// The keys whose holders can still undo the operation of a DID that stands at this place in
/// its log, each with how long it can. Not only those that rank above its signer: whoever can
/// undo one before it undoes it as well. One without an age may have come just now.
pub(super) fn each_undoer(
    log: &[Value],
    links: &[Link],
    ages: &[(Cid, Duration)],
    place: usize,
) -> Vec<(String, Duration)> {
    let mut all: Vec<(String, Duration)> = Vec::new();
    for (before, link) in log.iter().zip(links.iter().skip(1)).take(place) {
        let age = ages.iter().find(|(cid, _)| *cid == link.cid);
        let more = WINDOW.saturating_sub(age.map_or(Duration::ZERO, |(_, age)| *age));
        if more.is_zero() {
            continue;
        }
        let above = plc::rotation_keys(before);
        for key in above.into_iter().take(usize::from(link.place)) {
            match all.iter_mut().find(|(known, _)| *known == key) {
                Some((_, left)) => *left = more.max(*left),
                None => all.push((key, more)),
            }
        }
    }
    all
}

/// The same keys, and for how long the last of them can.
pub(crate) fn undoers(
    log: &[Value],
    links: &[Link],
    ages: &[(Cid, Duration)],
    place: usize,
) -> (Vec<String>, Duration) {
    let all = each_undoer(log, links, ages, place);
    let left = all.iter().map(|(_, left)| *left).max();
    let keys = all.into_iter().map(|(key, _)| key).collect();
    (keys, left.unwrap_or_default())
}

/// The command.
pub(super) fn look(args: &[String]) -> Result<(), String> {
    let (mut plain, mut directory) = (Vec::new(), None);
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        match arg {
            "--plc" => directory = Some(rest.next().ok_or("--plc needs a URL")?),
            flag if flag.starts_with("--") => return Err(USAGE.into()),
            _ => plain.push(arg),
        }
    }
    let (path, dids) = match plain.as_slice() {
        [path] => (*path, None),
        [path, did] => (*path, Some(vec![(*did).to_owned()])),
        _ => return Err(USAGE.into()),
    };
    let store = open(path, false)?;
    let dids = match dids {
        Some(dids) => dids,
        None => store.account_dids().map_err(|e| e.to_string())?,
    };
    let mut failed = Vec::new();
    for did in &dids {
        if let Err(why) = at_one(&store, path, did, directory) {
            failed.push(why);
        }
        println!();
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

/// That an account goes by another handle here than its DID names, and what gives both the same.
fn another_handle(path: &str, did: &str, here: Option<&str>, named: Option<&str>) -> String {
    let how = if !did.starts_with("did:web:") {
        format!("`solarpds plc change {path} {did} --handle <handle>` gives both the same")
    } else if named.is_some() {
        format!("`solarpds announce {path} {did}` takes over the one in its document")
    } else {
        "its document names none, and its owner can publish another".into()
    };
    format!("here its handle is {}: {how}", here.unwrap_or("none"))
}

/// Looks at one DID.
fn at_one(store: &Store, path: &str, did: &str, directory: Option<&str>) -> Result<(), String> {
    let known = store.known(did).map_err(|e| e.to_string())?;
    let now = settling(store, directory).seen(did)?;
    let ours = store.plc_rotation_keys().map_err(|e| e.to_string())?;
    let ours: Vec<String> = ours.iter().map(|key| key.public().to_did_key()).collect();
    let (typed, keys) = (typed(path), now.seen.chain.rotation_keys());
    let place = keys.iter().position(|key| ours.contains(key));
    match &now.state {
        Some(state) => {
            let mut at = 0..;
            show(did, state, &mut |key| match (at.next(), place) {
                (Some(at), Some(place)) if at < place => {
                    "above this server's, and can take the account back. Is it yours?"
                }
                _ if ours.first() == Some(key) => "this server's",
                _ if ours.contains(key) => "this server's, one from before",
                (_, Some(_)) => "below this server's. Is it yours?",
                _ => "it can change all of this. Is it yours?",
            });
        }
        None if now.is_ended() => println!("The PLC directory says that {did} has been ended."),
        None => {
            println!(
                "The document of {did} is its owner's to change, and names the server {} and the \
                 handle {}.",
                shown(now.seen.chain.server(), "none"),
                shown(now.seen.handle.as_deref(), "none")
            );
        }
    }
    if !now.log.is_empty() {
        lately(&now, &ours);
    }

    let mut to_see_to = Vec::new();
    let is_out = now.before.operation.as_deref();
    to_see_to.extend(is_out.map(|kept| Error::OnItsWay(kept.maker).to_string()));
    // By which address the server goes is not in the store.
    let address = now.seen.chain.server().unwrap_or_default();
    to_see_to.extend(finding(&now, &known, is_out, address));
    let account = store.account(did).map_err(|e| e.to_string())?;
    match &account {
        None => to_see_to.push(format!("{did} has no account in this store")),
        Some(account) if now.before.is_named_by(&now.seen) => {
            if account.handle != now.seen.handle {
                let (here, named) = (account.handle.as_deref(), now.seen.handle.as_deref());
                to_see_to.push(another_handle(&typed, did, here, named));
            }
            match place {
                _ if now.state.is_none() => {}
                None => to_see_to.push(format!(
                    "this server has none of the rotation keys, so it can change nothing: \
                     `solarpds plc change {typed} {did} --key <key-file>` puts one of its own there"
                )),
                Some(0) => to_see_to.push(format!(
                    "no key ranks above this server's. If this machine or its disk is lost, so is \
                     the account, for good: `solarpds plc key <key-file>` makes a key, and `solarpds \
                     plc change {typed} {did} --recovery-key <did:key>` puts it there"
                )),
                Some(_) => {}
            }
        }
        Some(_) => {}
    }
    if to_see_to.is_empty() {
        println!("That is as it is here.");
    }
    for one in to_see_to {
        println!("To see to: {one}.");
    }
    Ok(())
}

/// Says which operations came so lately that they can still be undone, by whom, and until
/// when.
fn lately(now: &Present, ours: &[String]) {
    let ages = match plc_directory::ages(&now.directory, &now.before.did, None) {
        Ok(ages) => ages,
        Err(why) => return println!("When its operations came is not known: {why}."),
    };
    let links = now.seen.chain.links();
    for (n, link) in links.iter().enumerate().skip(1) {
        let Some((_, age)) = ages
            .iter()
            .find(|(cid, age)| *cid == link.cid && *age < WINDOW)
        else {
            continue;
        };
        let before = n.checked_sub(1).and_then(|before| now.log.get(before));
        let keys = before.map(plc::rotation_keys).unwrap_or_default();
        let place = usize::from(link.place);
        let signer = keys.get(place);
        let whose = if signer.is_some_and(|key| ours.contains(key)) {
            ", this server's own: if it was not sent from here, somebody has a copy of this store"
        } else {
            ""
        };
        print!(
            "Its operation {} came {} ago, signed with key {} of those before it, {}{whose}. ",
            n + 1,
            span(*age),
            place + 1,
            shown(signer.map(String::as_str), "none")
        );
        let (keys, left) = undoers(&now.log, links, &ages, n);
        if keys.is_empty() {
            println!("Nobody can undo that.");
        } else {
            println!(
                "Whoever has one of these can undo it for {} more, with `solarpds recover`:{}",
                span(left),
                lines(&keys)
            );
        }
    }
}

/// Says who can still undo what was done with a DID last, if there is anybody, and gives their
/// keys.
pub(crate) fn say_undoers(now: &Present, path: &str) -> Vec<String> {
    let did = &now.before.did;
    let ages = match plc_directory::ages(&now.directory, did, None) {
        Ok(ages) => ages,
        Err(why) => {
            println!("Whether somebody can still undo that is not known: {why}.");
            return Vec::new();
        }
    };
    let last = now.log.len().saturating_sub(1);
    let (keys, left) = undoers(&now.log, now.seen.chain.links(), &ages, last);
    if !keys.is_empty() {
        println!(
            "Whoever has one of these can still undo that, for {} more:{}\nUntil then look now and \
             then: `solarpds plc look {} {did}`.",
            span(left),
            lines(&keys),
            typed(path)
        );
    }
    keys
}

/// How long something is, as one says it.
pub(crate) fn span(time: Duration) -> String {
    let minutes = time.as_secs() / 60;
    let (n, what) = match minutes {
        0..120 => (minutes, "minutes"),
        120..7200 => (minutes / 60, "hours"),
        _ => (minutes / (24 * 60), "days"),
    };
    format!("{n} {what}")
}

/// Shows what a DID is now and what is to become of it, for the owner to see before anything
/// is sent. `ours` are this store's own keys.
pub(crate) fn show_change(did: &str, was: &State, wanted: &State, ours: &[String]) {
    let place = |keys: &[String]| keys.iter().position(|key| ours.contains(key));
    let will_be = place(&wanted.rotation_keys);
    show(did, was, &mut |key| {
        let at = wanted.rotation_keys.iter().position(|one| one == key);
        match (at, ours.contains(key)) {
            (None, true) => "this server's from before, and goes",
            (None, false) => "it goes",
            (Some(_), true) => "this server's, and stays",
            (Some(at), false) if will_be.is_some_and(|ours| at > ours) => {
                "it stays, below this server's. Is it yours?"
            }
            (Some(_), false) => "it stays, and can take the account back. Is it yours?",
        }
    });
    println!("It is to have this:");
    println!("  handle  {}", shown(wanted.handle(), "nothing"));
    println!("  server  {}", shown(wanted.pds(), "nothing"));
    for (key, n) in wanted.rotation_keys.iter().zip(1..) {
        let whose = match (ours.contains(key), was.rotation_keys.contains(key)) {
            (true, true) => ": this server's",
            (true, false) => ": this server's, new",
            (false, true) => "",
            (false, false) => ": new",
        };
        println!("  key {n}   {}{whose}", shown(Some(key), ""));
    }
    show_else(wanted);
}

#[cfg(test)]
#[path = "look/tests.rs"]
mod tests;
