//! What `recover` says: what it is about to undo and who could undo that, what it asks, what
//! it can do nothing about, and what is left to do at its end.

use super::{Plan, Wish};
use crate::activating::server_of;
use crate::letting::{host_of, is_below, shown};
use crate::moving::typed;
use crate::plc::{our_keys, show_change, span};
use solarpds_repo::plc;
use solarpds_server::identity::{Present, same_address};
use solarpds_store::{Error, Here, Store};
use std::io::Write;

/// What is said to whoever does not say yes. The flag `--yes` says it beforehand, with this and
/// every other command that asks.
pub(crate) const UNCHANGED: &str = "nothing was changed, and nothing was sent";

/// Whether whoever is at the machine types yes.
pub(crate) fn agrees() -> bool {
    print!("Type yes to go on, or anything else to leave all as it is: ");
    let mut answer = String::new();
    let _ = std::io::stdout().flush();
    let is_read = std::io::stdin().read_line(&mut answer).is_ok();
    println!();
    is_read && answer.trim().eq_ignore_ascii_case("yes")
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
    pub(super) fn has_to_agree(&self, now: &Present, plan: &Plan, rotation: &[String]) -> bool {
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
        let above = lines(without(&plan.follow.above, rotation));
        if !above.is_empty() {
            println!(
                "These rank above the key that signs, and go:{above}\nIf one of them is yours, stop \
                 here and give it with --recovery-key as well, or sign with it."
            );
        }
        plan.before.is_some() || !above.is_empty()
    }

    /// Why nothing can be done with the key.
    pub(super) fn no_way(&self, now: &Present) -> String {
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
        format!(
            "{}, was a rotation key of {did}, and can do nothing for it any more: it was taken out by \
             a key that ranks above it, or longer ago than 72 hours. Nothing was changed. Whoever \
             has one of these can change the DID:{}",
            file.name(),
            lines(now.seen.chain.rotation_keys())
        )
    }

    /// Says that there is nothing to recover, and what else may be wanted.
    pub(super) fn nothing(&self, now: &Present) {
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
    }

    /// What is left to do for whoever has just got an account back.
    pub(super) fn say_what_now(&self, now: &Present, plan: Option<&Plan>) {
        let (did, path) = (self.did, typed(self.path));
        if let Some(plan) = plan {
            plan.say_who_can_undo();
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
        if plan.is_some_and(|plan| plan.is_copied) {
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
