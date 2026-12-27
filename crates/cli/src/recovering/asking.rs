//! What `recover` says: what it is about to undo and who could undo that, what it asks, what
//! it can do nothing about, and what is left to do at its end.

use super::{Plan, Wish, bringing::commit_in};
use crate::account_of;
use crate::activating::server_of;
use crate::letting::{host_of, is_below, shown};
use crate::moving::{plc_flag, typed};
use crate::plc::{our_keys, say_undoers, show_change, span};
use solarpds_drisl::Cid;
use solarpds_repo::{datetime, plc};
use solarpds_server::identity::{Present, changed_by_others, same_address};
use solarpds_server::plc_directory::DEFAULT;
use solarpds_store::{Error, Here, Known, Link, Operation, Store};
use std::io::Write;
use std::time::Duration;

/// What is said to whoever does not say yes. The flag `--yes` says it beforehand, with this and
/// every other command that asks.
pub(crate) const UNCHANGED: &str = "nothing was changed, and nothing was sent";

/// Whether whoever is at the machine types yes.
pub(crate) fn agrees() -> bool {
    print!("Type yes to go on, or anything else to leave all as it is: ");
    let mut answer = String::new();
    let _ = std::io::stdout().flush();
    let read = std::io::stdin().read_line(&mut answer).unwrap_or(0);
    println!();
    if read == 0 {
        println!(
            "There was nobody to answer. From a script, or where a password came by a pipe, --yes \
             says it beforehand."
        );
    }
    answer.trim().eq_ignore_ascii_case("yes")
}

/// Keys, each on a line of its own.
pub(crate) fn lines<'k>(keys: impl IntoIterator<Item = &'k String>) -> String {
    let each = keys.into_iter().map(|key| shown(Some(key), ""));
    each.fold(String::new(), |all, key| all + "\n  " + &key)
}

/// Those of some keys that are not among others.
fn without<'k>(keys: &'k [String], others: &'k [String]) -> impl Iterator<Item = &'k String> {
    keys.iter().filter(move |key| !others.contains(key))
}

impl Wish<'_> {
    /// Shows what the DID is, what is to become of it, and what of its operations is undone.
    /// `rotation` is what its rotation keys are to be.
    pub(super) fn show(
        &self,
        store: &Store,
        now: &Present,
        plan: &Plan,
        rotation: &[String],
    ) -> Result<(), String> {
        // Neither the account's keys nor another one for the store are made before the yes.
        let mut wanted = self.wanted(plan, rotation, &plan.key.public(), None);
        if plan.is_copied
            && let Some(own) = wanted.rotation_keys.last_mut()
        {
            *own = "one that this server makes now".to_owned();
        }
        if now.is_ended() {
            println!("{} has been ended. This undoes that. It was:", self.did);
        }
        let was = now.state.as_ref().unwrap_or(&plan.base);
        show_change(self.did, was, &wanted, &our_keys(store)?);
        if plan.follow.undone > 0 {
            println!("This undoes what was done with the DID since:");
        }
        for (n, link) in now.seen.chain.links().iter().enumerate() {
            let Some(before) = n
                .checked_sub(1)
                .filter(|before| *before >= plan.follow.after)
            else {
                continue;
            };
            let age = plan.ages.iter().find(|(cid, _)| *cid == link.cid);
            let age = age.map_or_else(String::new, |(_, age)| format!(", {} ago", span(*age)));
            let keys = now.log.get(before).map(plc::rotation_keys);
            let signer = keys.unwrap_or_default();
            let signer = signer.get(usize::from(link.place)).map(String::as_str);
            let state = now.log.get(n).and_then(|op| plc::state_of(op).ok());
            let made = state.map_or_else(
                || "the end of the DID".to_owned(),
                |state| {
                    let server = shown(state.pds(), "none");
                    format!(
                        "the server {server} and the handle {}",
                        shown(state.handle(), "none")
                    )
                },
            );
            println!(
                "  operation {}{age}, signed with {}: {made}",
                n + 1,
                shown(signer, "a key that is not known")
            );
        }
        if plan.is_copied {
            println!(
                "SOMEBODY HAS A COPY OF THIS STORE, unless you did that yourself: some of what \
                 was done with the DID was signed with this server's own key. The server gets \
                 another key, and so does the account."
            );
        }
        plan.say_who_can_undo();
        Ok(())
    }

    /// Whether whoever is at the machine has to say yes, and why: keys that this throws out may
    /// be the owner's, and with one that is lost the DID may be as well.
    pub(super) fn has_to_agree(
        &self,
        now: &Present,
        plan: &Plan,
        rotation: &[String],
        ours: &[String],
    ) -> bool {
        if let Some(before) = &plan.before {
            println!(
                "{} still names the key that this server has for the account, at {}, and its \
                 rotation keys are not what they were when this server last saw it.",
                self.did,
                server_of(now)
            );
            let listed = now.seen.chain.rotation_keys();
            let (came, went) = (
                lines(without(listed, before)),
                lines(without(before, listed)),
            );
            if !came.is_empty() {
                println!("These came:{came}");
            }
            if !went.is_empty() {
                println!("These went:{went}");
            }
            println!(
                "If you did that yourself, leave it: nothing is wrong. If not, go on, and the keys \
                 are as shown above."
            );
        }
        // The last is a server's as a rule. If that is not this one, it goes with that server.
        let mut keys = plan.base.rotation_keys.as_slice();
        if !keys.iter().any(|key| ours.contains(key)) {
            keys = keys.split_last().map_or(keys, |(_, others)| others);
        }
        let goes = lines(without(keys, rotation).filter(|key| !ours.contains(key)));
        if !goes.is_empty() {
            println!(
                "These go:{goes}\nIf one of them is yours, stop here and give it with \
                 --recovery-key as well, or sign with it."
            );
        }
        plan.before.is_some() || !goes.is_empty()
    }

    /// Why nothing can be done with the key.
    pub(super) fn no_way(&self, now: &Present, ages: &[(Cid, Duration)]) -> String {
        let did = self.did;
        let mut listed: Vec<String> = Vec::new();
        for key in now.log.iter().rev().flat_map(plc::rotation_keys) {
            if !listed.contains(&key) {
                listed.push(key);
            }
        }
        let Some(file) = &self.key else {
            return format!(
                "none of this store's keys can change {did}. Give the file of one of yours with \
                 --key. These are its keys, or were:{}",
                lines(&listed)
            );
        };
        if file.within(&listed).is_none() {
            return format!(
                "{}, is no rotation key of {did}, and never was. Nothing was changed. See whether the \
                 file is the right one. These are the DID's keys, or were:{}",
                file.name(),
                lines(&listed)
            );
        }
        let links = now.seen.chain.links();
        let is_known = |link: &Link| ages.iter().any(|(cid, _)| *cid == link.cid);
        if !links.iter().skip(1).all(is_known) {
            return format!(
                "the PLC directory does not say when each of the operations of {did} came, and \
                 without that it is not known whether they can still be undone with {}. It may be \
                 in time: nothing was changed. Run this again",
                file.name()
            );
        }
        format!(
            "{}, was a rotation key of {did}, and can do nothing for it any more: it was taken out by \
             a key that ranks above it, or longer ago than 72 hours. Nothing was changed. Whoever \
             has one of these can change the DID:{}",
            file.name(),
            lines(now.seen.chain.rotation_keys())
        )
    }

    /// Says that there is nothing to recover, and what else may be wanted.
    pub(super) fn nothing(
        &self,
        store: &Store,
        now: &Present,
        known: &Known,
        sent: Option<&Operation>,
    ) -> Result<(), String> {
        let (did, path) = (self.did, typed(self.path));
        let is_plc = !now.log.is_empty();
        let keys = if is_plc {
            ", and nobody else has changed its rotation keys as far as this server knows"
        } else {
            ""
        };
        println!(
            "There is nothing to recover: {did} names this server's key for the account, at \
             {}{keys}. Nothing was changed.",
            server_of(now)
        );
        let server = now.seen.chain.server();
        if server.is_none_or(|server| !same_address(server, &self.address())) {
            println!(
                "That is not {}. If that is where this server is now, have the DID name it: \
                 `solarpds plc change {path} --hostname {}`. If this server was never at the address \
                 that the DID names, somebody else has a key that can change the DID, and more than \
                 the address has to be changed: `solarpds plc change {path} --new-keys`.",
                self.address(),
                self.hostname
            );
        }
        let keys = now.log.iter().rev().nth(1).map(plc::rotation_keys);
        let place = now.seen.chain.links().last();
        let place = place.map_or(0, |link| usize::from(link.place));
        let signer = keys.as_ref().and_then(|keys| keys.get(place));
        let ours = our_keys(store)?;
        if changed_by_others(now, known, now.before.operation.as_deref().or(sent)).is_some()
            && signer.is_some_and(|key| ours.contains(key))
        {
            println!(
                "What was done with the DID last was signed with this server's own key. If it was \
                 not sent from here, SOMEBODY HAS A COPY OF THIS STORE, and all accounts here need \
                 new keys: `solarpds plc change {path} --new-keys`."
            );
        }
        if let Some(file) = self.repo {
            self.not_used(store, known, file)?;
        }
        if let Some(kept) = &now.before.operation {
            println!("{did}: {}.", Error::OnItsWay(kept.maker));
        } else if matches!(now.before.account, Here::Inactive(_)) {
            println!("The account is not active here: `solarpds activate {path} {did}`.");
        }
        if is_plc {
            println!(
                "`solarpds plc look {path} {did}` shows more. `solarpds plc change` is for its \
                 server's name, its handle and its keys."
            );
        }
        Ok(())
    }

    /// Says of a file with a repo why nothing was done with it. Its lines cost whatever is only
    /// here, so there are none for a file that a run before this one has brought.
    fn not_used(&self, store: &Store, known: &Known, file: &str) -> Result<(), String> {
        let (did, path) = (self.did, typed(self.path));
        let (root, there) = commit_in(file)?;
        let (file, plc) = (typed(file), plc_flag(self.directory.unwrap_or(DEFAULT)));
        if known.import == Some(root) {
            println!("{file} has been brought here before, and is not needed any more.");
            return Ok(());
        }
        let account = account_of(store, did)?;
        let key = self.key.as_ref().map_or_else(
            || " --recovery-key <your key>".to_owned(),
            |key| format!(" --key {}", typed(key.file)),
        );
        println!(
            "{file} was not used, since the account has a repo here. The one in the file was last \
             written to on {}, and the one with the {} records here on {}. If what is in the file is \
             not here, these put it in the place of that, and whatever is only here is gone then:\n  \
             solarpds deactivate {path} {did}\n  \
             solarpds delete-account {path} {did} --still-named-here{plc}\n  \
             solarpds recover {path} {did} --hostname {}{key} --repo {file}{plc}",
            datetime(there.rev.timestamp_micros()),
            store.counts_of(&account).map_err(|e| e.to_string())?.1,
            datetime(account.rev.timestamp_micros()),
            self.hostname
        );
        Ok(())
    }

    /// What is left to do for whoever has just got an account back.
    pub(super) fn say_what_now(
        &self,
        store: &Store,
        now: &Present,
        plan: Option<&Plan>,
        is_copied: bool,
    ) -> Result<(), String> {
        let (did, path) = (self.did, typed(self.path));
        match plan {
            Some(plan) => plan.say_who_can_undo(),
            None if !now.log.is_empty() => {
                say_undoers(now, self.path);
            }
            None => {}
        }
        if let Some(first) = now.seen.chain.rotation_keys().first()
            && our_keys(store)?.contains(first)
        {
            println!(
                "No key ranks above this server's. If this machine or its disk is lost, so is the \
                 account, for good: `solarpds plc key <key-file>` makes a key, and `solarpds plc \
                 change {path} {did} --recovery-key <did:key>` puts it there."
            );
        }
        let handle = now.seen.handle.as_deref().unwrap_or_default();
        let old = plan.and_then(|plan| plan.base.pds()).map(host_of);
        let is_theirs = |host: &str| is_below(handle, host) && !is_below(handle, self.hostname);
        if is_theirs("bsky.social") || old.is_some_and(is_theirs) {
            println!(
                "THE HANDLE IS ANOTHER SERVER'S: {} leads nowhere once that lets go of it. This \
                 gives the account another: `solarpds plc change {path} {did} --handle <handle>`.",
                shown(Some(handle), "none")
            );
        }
        println!(
            "Do now:\n  Give the account a password, since it has none any more: `solarpds password \
             {path} {did}`. Every app has to be signed in anew."
        );
        if is_copied {
            println!(
                "  Restart the server: it has new secrets for its sessions. If there are other \
                 accounts here, give them new keys as well: `solarpds plc change {path} --new-keys`. \
                 And find out how somebody came by the store."
            );
        }
        println!("  Make a copy of the store: no older one has the keys that count now.");
        if let Some(file) = &self.key {
            println!(
                "  Take {} off this machine: whoever has the key in it can take the account.",
                file.file
            );
        }
        Ok(())
    }
}

impl Plan {
    /// Says who can undo what is about to be done, or was done.
    fn say_who_can_undo(&self) {
        if !self.follow.above.is_empty() {
            println!(
                "The key that signs this is not the highest. For 72 hours whoever has one of these \
                 can undo it, and nobody can afterwards:{}",
                lines(&self.follow.above)
            );
        }
        let (keys, left) = &self.earlier;
        if !keys.is_empty() {
            println!(
                "What was done just before that can still be undone, and this with it, for {} \
                 more, by whoever has one of these:{}",
                span(*left),
                lines(keys)
            );
        }
    }
}
