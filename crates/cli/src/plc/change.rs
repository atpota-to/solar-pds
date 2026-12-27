//! `plc change`: what a `did:plc` says of an account that is here, changed by a key of this
//! store or one of the owner's. The server's name, the handle, who may change it from now on,
//! and new keys for a server whose old ones somebody else may have.
//!
//! Nothing is sent before all that was asked for is found to be possible, for every account
//! that it is for: of several, half would be at another address than the rest. What is sent
//! goes by [`Settling::carry_out`], so that the same command goes on wherever it was cut off.
//!
//! New keys take two runs. The first makes them and sends nothing, so that there can be a
//! copy of the store that has them before they are the only ones that count. The second
//! sends.

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;

use super::keys::KeyFile;
use super::look::{WINDOW, each_undoer, say_undoers, show_change};
use crate::creating::{Internet, Led, Names, led};
use crate::letting::{MOST_KEYS, host_of, is_below, key_given};
use crate::moving::{handle_free, server_did, typed, writes_open};
use crate::recovering::asking::{UNCHANGED, agrees, lines};
use crate::settling::{halted, settling, taken_back};
use crate::{ToEnd, USAGE, account_of, check_hostname, now_micros, open, open_to_end};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{self, PDS_KIND, PDS_SERVICE, Service, State};
use solarpds_server::identity::{
    self, End, Halt, Present, SPACES_METHOD, Settling, canonical, changed_by_others,
    has_other_keys, key_of_ours, names, same_address, unended,
};
use solarpds_server::plc_directory::{self, DEFAULT};
use solarpds_store::{By, Error, Here, Link, Maker, Store, Then};
use solarpds_syntax::Handle;
use std::time::Duration;

/// Whom this asks beside the PLC directory, and how it waits. A test has its own.
pub(super) struct World<'a> {
    /// Where names lead.
    pub(super) names: &'a dyn Names,
    /// Whether the server at this address says that it goes by this name, and has this account.
    pub(super) server: &'a dyn Fn(&str, &str) -> Result<(), String>,
    /// Whether whoever is at the machine says yes.
    pub(super) agrees: &'a dyn Fn() -> bool,
    /// Waits.
    pub(super) pause: &'a dyn Fn(Duration),
}

/// What a run does about new keys.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keys {
    /// Makes them.
    Make,
    /// Sends those that were made.
    Send,
    /// Both, without a copy.
    Both,
}

/// What is asked for.
#[derive(Default)]
pub(super) struct Wish<'a> {
    /// Where the store is, and the DID if it is for one.
    plain: Vec<&'a str>,
    hostname: Option<&'a str>,
    handle: Option<String>,
    /// The keys that are to rank above the store's.
    recovery: Vec<String>,
    drop: Vec<String>,
    keys: Option<Keys>,
    /// Whether an account may be left with no key above the store's.
    is_alone: bool,
    /// Whether a yes was given beforehand.
    yes: bool,
    /// The owner's key, to sign with.
    key: Option<KeyFile<'a>>,
    directory: Option<&'a str>,
}

/// The command.
pub(super) fn change(args: &[String]) -> Result<(), String> {
    let mut wish = Wish::default();
    let (mut new, mut send, mut no_copy) = (false, false, false);
    let (mut close, mut forget) = (false, false);
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg {
            "--hostname" => wish.hostname = Some(value()?),
            "--handle" => {
                let handle = value()?;
                Handle::new(handle).map_err(|_| format!("{handle:?} is not a handle"))?;
                wish.handle = Some(handle.to_ascii_lowercase());
            }
            "--recovery-key" => wish.recovery.push(key_given(arg, value()?)?),
            "--drop-key" => wish.drop.push(key_given(arg, value()?)?),
            "--new-keys" => new = true,
            "--send" => send = true,
            "--no-copy" => no_copy = true,
            "--without-recovery-key" => wish.is_alone = true,
            "--yes" => wish.yes = true,
            "--key" => wish.key = Some(KeyFile::read(value()?)?),
            "--plc" => wish.directory = Some(value()?),
            "--close" => close = true,
            "--forget" => forget = true,
            flag if flag.starts_with("--") => return Err(USAGE.into()),
            plain => wish.plain.push(plain),
        }
    }
    wish.keys = match (new, send, no_copy) {
        (false, false, false) => None,
        (true, false, false) => Some(Keys::Make),
        (true, true, false) => Some(Keys::Send),
        (true, false, true) => Some(Keys::Both),
        _ => return Err(USAGE.into()),
    };
    let is_change = wish.hostname.is_some()
        || wish.handle.is_some()
        || wish.keys.is_some()
        || !wish.recovery.is_empty()
        || !wish.drop.is_empty();
    if is_change == close || forget && !close || wish.is_alone && close {
        return Err(USAGE.into());
    }
    if let Some(hostname) = wish.hostname {
        check_hostname(hostname)?;
    }
    if let Some(key) = wish.recovery.iter().find(|key| wish.drop.contains(key)) {
        return Err(format!(
            "{key} is given to --recovery-key and to --drop-key"
        ));
    }
    if close {
        return wish.take_back(forget);
    }
    wish.run(&World {
        names: &Internet,
        server: &is_this_server,
        agrees: &|| wish.yes || agrees(),
        pause: &std::thread::sleep,
    })
}

/// An hour.
const HOUR: Duration = Duration::from_secs(60 * 60);

/// Asks the server at an address whether it goes by that name and has an account.
fn is_this_server(address: &str, did: &str) -> Result<(), String> {
    let (its, ours) = (
        server_did(address)?,
        format!("did:web:{}", host_of(address)),
    );
    if !its.eq_ignore_ascii_case(&ours) {
        return Err(format!("it says that it is {its}, and not {ours}"));
    }
    let limits = solarpds_fetch::Limits {
        paced: true,
        ..solarpds_fetch::Limits::default()
    };
    let url = format!("{address}/xrpc/com.atproto.sync.getRepoStatus?did={did}");
    let answer = solarpds_fetch::request("GET", &url, &[], &[], &limits);
    match answer.map_err(|e| e.to_string())?.status {
        200 => Ok(()),
        _ => Err(format!("it does not have the account {did}")),
    }
}

/// Whether the DID of a present state lists the newest of these keys, and whether an older one
/// of them. The newest is the first.
fn lists(now: &Present, ours: &[String]) -> (bool, bool) {
    let mut listed = ours
        .iter()
        .map(|key| now.seen.chain.rotation_keys().contains(key));
    let newest = listed.next().unwrap_or(false);
    (newest, listed.any(|is_listed| is_listed))
}

/// This store's own rotation keys as `did:key`s, the newest first.
pub(crate) fn our_keys(store: &Store) -> Result<Vec<String>, String> {
    identity::our_keys(store).map_err(|e| e.to_string())
}

impl<'a> Wish<'a> {
    /// The path of the store, and the DID if one was given.
    fn whose(&self) -> Result<(&'a str, Option<&'a str>), String> {
        match self.plain.as_slice() {
            [path] => Ok((path, None)),
            [path, did] => Ok((path, Some(did))),
            _ => Err(USAGE.into()),
        }
    }

    /// The command for one account, with this after it.
    fn command(&self, did: &str, more: &str) -> String {
        let path = self.plain.first().copied().unwrap_or_default();
        format!("solarpds plc change {} {did} {more}", typed(path))
    }

    /// Does all of it.
    pub(super) fn run(&self, world: &World<'_>) -> Result<(), String> {
        let (path, _) = self.whose()?;
        let store = open(path, false)?;
        writes_open(&store, path)?;
        let settling = Settling {
            pause: world.pause,
            ..settling(&store, self.directory)
        };
        let all = self.accounts(&store, &settling)?;
        self.can_be(&store, world, &all)?;
        if self.keys != Some(Keys::Make) {
            self.may_send(&store, world, &all)?;
        }
        if matches!(self.keys, Some(Keys::Make | Keys::Both)) {
            self.make_keys(&store, &all)?;
        }
        if self.keys == Some(Keys::Make) {
            self.say_copy();
            return Ok(());
        }

        if self.keys.is_some() && self.is_to_send(&store, &all)? {
            // Before anything is sent: a run that is cut off is not to leave the old ones.
            store.new_secrets().map_err(|e| e.to_string())?;
        }
        let (mut failed, mut has_landed) = (Vec::new(), false);
        let mut can_act = false;
        for now in &all {
            match self.at_one(&store, path, &settling, now) {
                Ok(Some(undoers)) => {
                    has_landed = true;
                    let ours = our_keys(&store)?;
                    can_act |= undoers.iter().any(|key| ours.contains(key));
                }
                Ok(None) => {}
                Err(why) => failed.push(why),
            }
        }
        // Also where the server or a `wake` has seen them land, which say none of this.
        if self.keys.is_some() && (has_landed || failed.is_empty()) {
            self.say_new_keys(can_act);
        }
        if !failed.is_empty() {
            return Err(failed.join("\n"));
        }
        if let Some(hostname) = self.hostname {
            println!(
                "What is left to do: keep the old name in the DNS and in the Caddyfile for a day \
                 at least, beside the new one, since others look only now and then where an \
                 account is. Apps have to be signed in anew, at https://{hostname}."
            );
        }
        Ok(())
    }

    /// Whether one of these is not on the newest keys yet.
    fn is_to_send(&self, store: &Store, all: &[Present]) -> Result<bool, String> {
        let ours = our_keys(store)?;
        Ok(all.iter().any(|now| !lists(now, &ours).0))
    }

    /// The accounts that this is for, each as it is now: the one that was given, or all that
    /// this server can change.
    fn accounts(&self, store: &Store, settling: &Settling<'_>) -> Result<Vec<Present>, String> {
        let (_, given) = self.whose()?;
        let dids = match given {
            Some(did) => vec![account_of(store, did)?.did],
            None => store.account_dids().map_err(|e| e.to_string())?,
        };
        let mut all = Vec::new();
        for did in dids {
            let now = if did.starts_with("did:plc:") {
                present(settling, &did, |maker| maker == Maker::PlcChange)?
            } else {
                let keys = match self.keys {
                    Some(_) => {
                        ". It keeps its key: for another one it has to move to another server, be \
                         deleted here with `solarpds delete-account`, and come back"
                    }
                    None => "",
                };
                let why = format!(
                    "{did} has no operations: its owner changes it by publishing another \
                     document{keys}"
                );
                match given {
                    Some(_) => return Err(why),
                    None => println!("{why}. It is left as it is."),
                }
                continue;
            };
            match self.is_ours(store, &now) {
                Ok(()) => all.push(*now),
                Err(why) if given.is_some() => return Err(why),
                // One that has left is as it should be.
                Err(_) if matches!(now.before.account, Here::Inactive(_)) => {}
                Err(why) => println!("{why}. It is left as it is."),
            }
        }
        match all.as_slice() {
            [] => Err("this server can change the DID of no account here".into()),
            [_, _, ..] if self.handle.is_some() => Err(format!(
                "--handle is for one account, and there are {} here: give its DID as well",
                all.len()
            )),
            _ => Ok(all),
        }
    }

    /// Refuses a DID that this server has no say in.
    fn is_ours(&self, store: &Store, now: &Present) -> Result<(), String> {
        let did = &now.before.did;
        let recover = "If it is to be here: solarpds recover";
        if now.is_ended() {
            return Err(format!("{did} has been ended. {recover}"));
        }
        if !now.before.is_named_by(&now.seen) {
            let server = now.seen.chain.server().unwrap_or("no server");
            return Err(format!(
                "{did} names another signing key than the account has here, at {}. {recover}",
                solarpds_fetch::printable(server.as_bytes(), 200)
            ));
        }
        // Where all is as it is wanted there is nothing to sign, and a key that went is not
        // asked for once more.
        if self.keys.is_none() && matches!(self.wished(store, now), Ok(None)) {
            return Ok(());
        }
        self.signer(store, now.seen.chain.rotation_keys(), did)
            .map(|_| ())
    }

    /// The key that signs: the owner's if one was given, and else the highest of the store's.
    /// Never one that ranks below another of the two, whose holder could undo it.
    fn signer(&self, store: &Store, listed: &[String], did: &str) -> Result<SigningKey, String> {
        let ours = key_of_ours(store, listed).map_err(|e| e.to_string())?;
        let Some(file) = &self.key else {
            return ours.ok_or_else(|| {
                format!(
                    "{did} lists no rotation key of this server's. Give the file of one that it \
                     lists with --key: {}. If those are none of yours: solarpds recover",
                    listed.join(", ")
                )
            });
        };
        let (place, key) = file.within(listed).ok_or_else(|| {
            format!(
                "{}, is not among the rotation keys of {did}: {}",
                file.name(),
                listed.join(", ")
            )
        })?;
        let ours = ours.map(|key| key.public().to_did_key());
        if listed
            .iter()
            .take(place)
            .any(|key| Some(key) == ours.as_ref())
        {
            return Err(format!(
                "{}, ranks below this server's among the rotation keys of {did}, so whoever has \
                 this server's could undo what it signs. Leave --key out: this server signs",
                file.name()
            ));
        }
        Ok(key.clone())
    }

    /// What the DID is to say, and the key that signs that. Nothing if it says so already.
    fn wanted(&self, store: &Store, now: &Present) -> Result<Option<(State, SigningKey)>, String> {
        self.is_ours(store, now)?;
        let Some(wanted) = self.wished(store, now)? else {
            return Ok(None);
        };
        let listed = now.seen.chain.rotation_keys();
        let key = self.signer(store, listed, &now.before.did)?;
        Ok(Some((wanted, key)))
    }

    /// What the DID is to say. Nothing if it says so already.
    fn wished(&self, store: &Store, now: &Present) -> Result<Option<State>, String> {
        let did = now.before.did.as_str();
        let state = now.state.as_ref();
        let state = state.ok_or_else(|| format!("{did} has been ended"))?;
        let mut wanted = state.clone();

        let is_new = matches!(self.keys, Some(Keys::Send | Keys::Both));
        let next = store.next_keys(did).map_err(|e| e.to_string())?;
        let ours = our_keys(store)?;
        if let Some(next) = next.filter(|_| is_new) {
            wanted = wanted.with_method("atproto", &next.signing.public());
            let spaces = next.kem_public().ok_or("the key for spaces is not a key")?;
            wanted = wanted.with_method(SPACES_METHOD, &spaces);
        } else if self.keys == Some(Keys::Send) && (!lists(now, &ours).0 || ours.len() == 1) {
            return Err(format!(
                "no new keys are made for {did} yet: `{}` makes them, and sends nothing",
                self.command(did, "--new-keys")
            ));
        }
        wanted.rotation_keys = self.rotation(state, &ours, is_new, did)?;
        if let Some(hostname) = self.hostname {
            let service = Service {
                kind: PDS_KIND.to_owned(),
                endpoint: format!("https://{}", hostname.to_ascii_lowercase()),
            };
            wanted.services.retain(|(name, _)| name != PDS_SERVICE);
            wanted.services.push((PDS_SERVICE.to_owned(), service));
        }
        if let Some(handle) = &self.handle {
            let names = &mut wanted.also_known_as;
            let handle = format!("at://{handle}");
            match names.iter_mut().find(|name| name.starts_with("at://")) {
                Some(name) => *name = handle,
                None => names.insert(0, handle),
            }
        }
        Ok((canonical(&wanted) != canonical(state)).then_some(wanted))
    }

    /// Which of the DID's operations a change is to follow, by its place in the log. That is the
    /// last one, or the one that this command's operation follows which is on its way already:
    /// of the two only one can land then.
    ///
    /// But where a key goes that could still undo one before it, and with that the change as
    /// well, it is the one after which that key can act for the shortest time, and next those
    /// that went earlier. What comes after that is undone, and the change says all that it had
    /// said. Refused while it is not known when the operations came: the key that goes signs
    /// its own end once.
    fn follows(now: &Present, wanted: &State, key: &SigningKey) -> Result<usize, String> {
        let (log, links) = (now.log.as_slice(), now.seen.chain.links());
        let last = log.len().saturating_sub(1);
        let key = key.public().to_did_key();
        let above = |at: usize| {
            let listed = log.get(at).map(plc::rotation_keys).unwrap_or_default();
            let place = listed.iter().position(|one| *one == key)?;
            Some(listed.into_iter().take(place).collect::<Vec<_>>())
        };
        let next = |at: usize| links.get(at.saturating_add(1));
        let ranks = |at: &usize| {
            above(*at).is_some_and(|above| {
                next(*at).is_none_or(|next| above.len() < usize::from(next.place))
            })
        };
        let kept = now.before.operation.as_deref();
        let kept = kept.and_then(|kept| {
            let is_it = |link: &Link| link.cid == *kept.signed.prev();
            links.iter().position(is_it)
        });
        let first = kept.filter(ranks).unwrap_or(last);

        let listed = now.seen.chain.rotation_keys();
        let is_out = |key: &String| !wanted.rotation_keys.contains(key);
        let time = |ages: &[(Cid, Duration)], at: usize, goes: bool| {
            let ranked = above(at).unwrap_or_default().into_iter();
            let all = each_undoer(log, links, ages, at).into_iter();
            all.chain(ranked.map(|key| (key, WINDOW)))
                .filter(|(key, _)| is_out(key) && listed.contains(key) == goes)
                .map(|(_, left)| left)
                .max()
        };
        if time(&[], first, true).is_none() {
            return Ok(first);
        }
        let did = &now.before.did;
        let ages = plc_directory::ages(&now.directory, did, None).and_then(|ages| {
            let is_told = |link: &Link| ages.iter().any(|(cid, _)| *cid == link.cid);
            match links.iter().skip(1).all(is_told) {
                true => Ok(ages),
                false => Err("the PLC directory does not say it of all of them".into()),
            }
        });
        let ages = ages.map_err(|why| {
            format!(
                "{did}: a key that goes could undo this for a while, and what shuts it out is not \
                 known without when each of its operations came: {why}. Nothing was sent: run this \
                 again"
            )
        })?;
        // With an hour to spare: it may be a while on its way.
        let is_young = |at: &usize| {
            let is_it = |(cid, age): &&(Cid, Duration)| {
                next(*at).is_some_and(|next| next.cid == *cid) && *age + HOUR < WINDOW
            };
            ages.iter().any(|one| is_it(&one))
        };
        let earlier = (0..first).filter(ranks).filter(is_young);
        let all = std::iter::once(first).chain(earlier);
        let best = all.min_by_key(|at| (time(&ages, *at, true), time(&ages, *at, false)));
        Ok(best.unwrap_or(first))
    }

    /// The rotation keys that a DID is to have. Those above the store's stay as they are,
    /// and a new one goes below them: nobody's key is to be worth less than it was because
    /// another came.
    fn rotation(
        &self,
        state: &State,
        ours: &[String],
        is_new: bool,
        did: &str,
    ) -> Result<Vec<String>, String> {
        let listed = &state.rotation_keys;
        let place = listed.iter().position(|key| ours.contains(key));
        // One from before is not changed for the newest unasked: there may be no copy of that.
        let own = place.and_then(|place| listed.get(place));
        let own = own.filter(|_| !is_new).or(ours.first());
        let own = own.ok_or("the store has no rotation key")?;
        if self.drop.contains(own) {
            return Err(format!(
                "--drop-key {own}: that is this server's own key, without which nothing could be \
                 changed from here any more. `--new-keys` puts another in its place"
            ));
        }
        let is_old = |key: &String| is_new && ours.contains(key);
        let stays = |key: &&String| !is_old(key) && *key != own && !self.drop.contains(key);
        let above = listed.iter().take(place.unwrap_or(listed.len()));
        let mut keys: Vec<String> = above.filter(stays).cloned().collect();
        for key in &self.recovery {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
        let is_alone = keys.is_empty();
        let had_one = place != Some(0);
        if is_alone && (is_new || had_one) && !self.is_alone {
            return Err(format!(
                "{did} would have no key above this server's: if this machine or its disk is lost \
                 before you have a new copy of the store, this identity is lost for good. Make a \
                 key with `solarpds plc key <key-file>` and give its public half with \
                 --recovery-key. Or take that risk: --without-recovery-key"
            ));
        }
        keys.push(own.clone());
        for key in listed.iter().filter(stays) {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
        if keys.len() > MOST_KEYS {
            return Err(format!(
                "{did} would have {} rotation keys, and the PLC directory takes {MOST_KEYS}: \
                 --drop-key takes one out. It has these: {}",
                keys.len(),
                listed.join(", ")
            ));
        }
        Ok(keys)
    }

    /// Refuses what cannot be, for all accounts before anything is sent for one.
    fn can_be(&self, store: &Store, world: &World<'_>, all: &[Present]) -> Result<(), String> {
        if self.keys == Some(Keys::Make) {
            // As it will be asked of the second run.
            let ours = our_keys(store)?;
            for now in all {
                if let Some(state) = &now.state {
                    self.rotation(state, &ours, true, &now.before.did)?;
                }
            }
            return Ok(());
        }
        let mut homeless = Vec::new();
        for now in all {
            let did = now.before.did.as_str();
            let listed = now.seen.chain.rotation_keys();
            for key in self.drop.iter().filter(|key| !listed.contains(key)) {
                println!("{did} has no rotation key {key}.");
            }
            if self.keys != Some(Keys::Both) {
                self.wanted(store, now)?;
            } else if let Some(state) = &now.state {
                self.rotation(state, &our_keys(store)?, true, did)?;
            }
            let old = now.seen.chain.server().unwrap_or_default();
            let old = host_of(old);
            if let (Some(hostname), None, Some(handle)) =
                (self.hostname, &self.handle, &now.seen.handle)
                && is_below(handle, old)
                && !hostname.eq_ignore_ascii_case(old)
            {
                let label = handle.len().checked_sub(old.len());
                let label = label.and_then(|end| handle.get(..end)).unwrap_or_default();
                let more = format!("--hostname {hostname} --handle {label}{hostname}");
                homeless.push(format!("  {}", self.command(did, &more)));
            }
        }
        if !homeless.is_empty() {
            return Err(format!(
                "a handle that is the old name, or below it, leads nowhere once that is gone, so \
                 each of these needs another along. Nothing was sent. With a handle of your choice:\
                 \n{}",
                homeless.join("\n")
            ));
        }
        if let Some(hostname) = self.hostname {
            self.is_there(world, all, hostname)?;
        }
        if let (Some(handle), [now]) = (&self.handle, all) {
            let server = now.seen.chain.server().unwrap_or_default();
            let host = self.hostname.unwrap_or(host_of(server));
            may_have(store, world.names, now, handle, host)?;
        }
        Ok(())
    }

    /// Asks before a key goes that ranks above the one that signs, since whoever has it can undo
    /// that. Afterwards it is too late to sign with it. And before a DID is changed that somebody
    /// else has changed, or is said to have the right rotation keys: nobody would hear of that
    /// any more.
    fn may_send(&self, store: &Store, world: &World<'_>, all: &[Present]) -> Result<(), String> {
        let (mut above, mut asks) = (Vec::new(), false);
        let mut are_right = Vec::new();
        let ours = our_keys(store)?;
        let others = |keys: &[String]| {
            let others = keys.iter().filter(|key| !ours.contains(key));
            others.cloned().collect::<Vec<_>>()
        };
        for now in all {
            let wanted = self.wanted(store, now)?;
            let did = now.before.did.as_str();
            let known = store.known(did).map_err(|e| e.to_string())?;
            let listed = now.seen.chain.rotation_keys();
            let found = changed_by_others(now, &known, now.before.operation.as_deref());
            let are_others = found.as_deref().is_some_and(has_other_keys);
            // This store may be a copy from before other keys of its own came into use.
            let are_ours = known.keys != listed && others(&known.keys) == others(listed);
            // Where the rotation keys are what they were, new keys are the answer to it.
            let goes_on_top = wanted.is_some() && self.keys.is_none();
            if let Some(found) = found.filter(|_| goes_on_top || are_others && !are_ours) {
                if known.found.as_ref() != Some(&found) {
                    println!("{found}.");
                }
                println!(
                    "To go on takes that to be right: what is sent for {did} now goes on top of \
                     that, and nothing here tells of it afterwards."
                );
                asks = true;
            }
            let Some((_, signer)) = wanted else {
                if are_others {
                    are_right.push((did, listed));
                }
                continue;
            };
            let signer = signer.public().to_did_key();
            for key in listed.iter().take_while(|key| **key != signer) {
                if self.drop.contains(key) && !above.contains(&key) {
                    above.push(key);
                }
            }
        }
        if !above.is_empty() {
            println!(
                "These go, and rank above the key that signs that:{}\nFor 72 hours whoever has one \
                 of them can undo it, and take the account. If you have its file, stop here and give \
                 that with --key.",
                lines(above)
            );
            asks = true;
        }
        if asks && !(world.agrees)() {
            return Err(UNCHANGED.into());
        }
        for (did, keys) in are_right {
            let done = store.keys_are_right(did, keys);
            done.map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Refuses a name at which this server is not to be found yet: the accounts would be
    /// nowhere.
    fn is_there(&self, world: &World<'_>, all: &[Present], hostname: &str) -> Result<(), String> {
        let address = format!("https://{hostname}");
        for now in all {
            if now
                .state
                .as_ref()
                .is_some_and(|state| names(state, &address))
            {
                continue;
            }
            (world.server)(&address, &now.before.did).map_err(|why| {
                format!(
                    "this server is not to be found at {address} yet: {}. Nothing was sent. First:\n  \
                     1. have {hostname} lead to this machine in the DNS\n  \
                     2. put it in the Caddyfile, beside the old name\n  \
                     3. put it after --hostname in the service file, and restart the server\n  \
                     Then run this again. If others reach it there and only this machine does not, as \
                     behind many a home router, a line `127.0.0.1 {hostname}` in /etc/hosts helps",
                    unended(&why)
                )
            })?;
        }
        Ok(())
    }

    /// Makes new keys: one for the store, unless the newest is not in every DID yet that has
    /// one of ours, and two for each account that the newest is not in. Those that wait from an
    /// earlier run stay, since an operation may name them, and that is said.
    fn make_keys(&self, store: &Store, all: &[Present]) -> Result<(), String> {
        let ours = our_keys(store)?;
        let mut are_older = all.iter().any(|now| lists(now, &ours) == (false, true));
        if !are_older {
            let newest = store.plc_rotation_key().map_err(|e| e.to_string())?;
            let made = store.new_plc_rotation_key(&newest.public(), now_micros()?);
            made.map_err(|e| e.to_string())?;
        }
        let ours = our_keys(store)?;
        for now in all {
            let did = &now.before.did;
            if lists(now, &ours).0 {
                println!(
                    "{did} has the newest key of this server already, and is left as it is until \
                     the others have it."
                );
                continue;
            }
            let of_it = |e| format!("{did}: {e}");
            are_older |= store.next_keys(did).map_err(of_it)?.is_some();
            store.next_keys_or_new(did).map_err(of_it)?;
            println!("New keys for {did} are in the store.");
        }
        if are_older {
            println!(
                "Not all of these were made just now: an earlier run made some, and whoever has a \
                 copy of the store from since then has those too. If somebody else may, have these \
                 sent, and then do the same once more: that makes others."
            );
        }
        Ok(())
    }

    /// What is said between the two runs.
    fn say_copy(&self) {
        let path = self.plain.first().copied().unwrap_or_default();
        let did = self.plain.get(1).copied();
        let did = did.map(|did| format!(" {did}")).unwrap_or_default();
        println!(
            "Nothing was sent, and the server goes on with the old keys. Make a copy of the store \
             now: once the new keys count, no older copy can bring an account back. Then run \
             this:\n  \
             solarpds plc change {}{did} --new-keys --send{}\n\
             Until that has landed it is a race with whoever else has the old keys. Afterwards the \
             old ones can do nothing.",
            typed(path),
            self.given()
        );
    }

    /// What else was given beside the new keys, as it is typed. The second run needs it too.
    fn given(&self) -> String {
        let mut words = String::new();
        let mut put = |flag: &str, value: &str| {
            for word in [flag, value] {
                words.push(' ');
                words.push_str(&typed(word));
            }
        };
        for (flag, value) in [
            ("--hostname", self.hostname),
            ("--handle", self.handle.as_deref()),
            ("--key", self.key.as_ref().map(|key| key.file)),
            ("--plc", self.directory),
        ] {
            if let Some(value) = value {
                put(flag, value);
            }
        }
        for (flag, keys) in [
            ("--recovery-key", &self.recovery),
            ("--drop-key", &self.drop),
        ] {
            for key in keys {
                put(flag, key);
            }
        }
        if self.is_alone {
            words.push_str(" --without-recovery-key");
        }
        if self.yes {
            words.push_str(" --yes");
        }
        words
    }

    /// What is said once new keys are in use, and whether an old one `can_act` still.
    fn say_new_keys(&self, can_act: bool) {
        let path = typed(self.plain.first().copied().unwrap_or_default());
        let old = match can_act {
            true => {
                "This server's old key can act until nobody named above can undo that. Look again \
                 then, and before"
            }
            false => "The old keys can do nothing any more",
        };
        println!(
            "{old}.\n\
             Do now what is not done yet:\n  \
             1. Restart the server. It has new secrets for its sessions, and goes by the old ones \
             until then. Every app has to be signed in anew.\n  \
             2. Make a copy of the store. The copies you have from before can no longer bring this \
             account back: delete them.\n  \
             3. App passwords and passwords are what they were. If somebody else may know one, or \
             have made one: `solarpds app-password {path} <did> list`, and `solarpds password {path} \
             <did>`."
        );
    }

    /// Changes one account's DID, if there is anything to change, and gives the keys that can
    /// undo that. Not if somebody else has changed it since it was `agreed` to as it was, unless
    /// new keys are the answer to that as well.
    fn at_one(
        &self,
        store: &Store,
        path: &str,
        settling: &Settling<'_>,
        agreed: &Present,
    ) -> Result<Option<Vec<String>>, String> {
        let (did, before) = (agreed.before.did.as_str(), &agreed.seen.chain);
        let (mut shown, mut handle) = (None, None);
        let end = settling.carry_out(did, By::PlcChange, &mut |now| {
            if self.keys.is_none() || now.seen.chain.rotation_keys() != before.rotation_keys() {
                settling.is_as_agreed(agreed, now)?;
            }
            handle.clone_from(&now.seen.handle);
            let Some((wanted, key)) = self.wanted(store, now)? else {
                return Ok(None);
            };
            if let Some(new) = &self.handle {
                handle = Some(new.clone());
            }
            let after = Self::follows(now, &wanted, &key)?;
            let operation = signed(now.log.get(after), &wanted, &key)?;
            if shown.as_ref() != Some(&operation) {
                if let Some(was) = &now.state {
                    show_change(did, was, &wanted, &our_keys(store)?);
                }
                shown = Some(operation.clone());
            }
            Ok(Some(operation))
        });
        let end = end.map_err(|why| halted(did, why))?;
        let is_nothing = matches!(end, End::Nothing);
        if is_nothing && self.keys.is_some() {
            println!(
                "{did} has the newest keys of this server already, and nothing was sent. \
                 `--new-keys` without --send makes others."
            );
        } else if is_nothing {
            println!("{did} says all of that already, and nothing was sent.");
        }
        let mut undoers = Vec::new();
        if let Some(now) = super::ended(path, did, end)?
            && !(self.drop.is_empty() && self.keys.is_none())
        {
            undoers = say_undoers(&now, path);
        }
        super::without_its_handle(store, path, did, handle.as_deref())?;
        Ok((!is_nothing).then_some(undoers))
    }

    /// Takes back what is on its way.
    fn take_back(&self, forget: bool) -> Result<(), String> {
        let (path, given) = self.whose()?;
        let store: ToEnd = open_to_end(path)?;
        let settling = settling(&store, self.directory);
        let dids = match given {
            Some(did) => vec![did.to_owned()],
            None => {
                let all = store.operations().map_err(|e| e.to_string())?;
                let is_change =
                    |kept: &solarpds_store::Operation| kept.maker.then() == Then::Change;
                let ours = all
                    .into_iter()
                    .filter(|(_, kept)| kept.as_deref().is_none_or(is_change));
                ours.map(|(did, _)| did).collect()
            }
        };
        if dids.is_empty() {
            println!("No change of a DID is on its way here.");
        }
        for did in dids {
            // It may be on either curve. The one that signed is known by the operation.
            let kept = store.before(&did).ok().and_then(|before| before.operation);
            let followed = kept.map(|kept| kept.followed.rotation_keys().to_vec());
            let key = self.key.as_ref().zip(followed.as_ref());
            let key = key.and_then(|(file, listed)| file.within(listed));
            let end = settling.take_back(&did, true, key.map(|(_, key)| key), forget);
            let end = end.map_err(|why| halted(&did, why))?;
            if matches!(end, End::Nothing) {
                println!("No change of {did} is on its way here.");
            }
            taken_back(path, &did, end)?;
        }
        Ok(())
    }
}

/// Refuses a handle for a DID that is somebody else's, and says what has to be done for one
/// that leads nowhere yet. `host` is the name of the server that the account is at. The
/// names of another directory than the public one are of another world, and are not looked
/// up.
pub(crate) fn may_have(
    store: &Store,
    names: &dyn Names,
    now: &Present,
    handle: &str,
    host: &str,
) -> Result<(), String> {
    let did = now.before.did.as_str();
    handle_free(store, Some(handle), did)?;
    let unknown = if same_address(&now.directory, DEFAULT) {
        match led(names, handle, host) {
            Led::To(whom, _) if whom == did => return Ok(()),
            Led::To(whom, says) => {
                return Err(format!(
                    "{handle} leads to {whom}: {says} says so. Nothing was sent. If the handle is \
                     yours, have it lead to {did} first"
                ));
            }
            Led::Nowhere => String::new(),
            Led::Unknown(why) => format!("Where {handle} leads now is not known: {why}.\n"),
        }
    } else {
        String::new()
    };
    if handle.eq_ignore_ascii_case(host) {
        println!("{handle} is this server's own name, and it says itself whose it is.");
    } else {
        println!(
            "{unknown}For {handle} to be shown as valid its domain needs a DNS TXT record:\n  \
             _atproto.{handle} \"did={did}\""
        );
    }
    Ok(())
}

/// A DID as it is now, with everything settled but what a command goes on with, or takes the
/// place of.
pub(crate) fn present(
    settling: &Settling<'_>,
    did: &str,
    goes_on: fn(Maker) -> bool,
) -> Result<Box<Present>, String> {
    let now = match settling.ready(did) {
        Err(Halt::Store(Error::OnItsWay(maker))) if goes_on(maker) => settling.seen(did),
        now => now,
    };
    now.map_err(|why| halted(did, why))
}

/// The operation that makes a DID this, after another of its operations.
pub(crate) fn signed(
    after: Option<&Value>,
    wanted: &State,
    key: &SigningKey,
) -> Result<Value, String> {
    let prev = after.and_then(plc::cid);
    let prev = prev.ok_or("the DID's last operation could not be read")?;
    plc::sign(&wanted.operation(Some(&prev)), key)
        .ok_or_else(|| "the operation could not be signed".into())
}
