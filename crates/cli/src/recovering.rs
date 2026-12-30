//! The `recover` command: an account whose DID names another server, or keys that nobody has
//! any more, comes to this one by a rotation key of its owner's.
//!
//! It is for the day on which a machine has died, a server has closed, or somebody else has
//! an account. So it asks no other server for anything, takes the repo from wherever there is
//! a copy, and undoes what a thief did where that can still be undone. Which operation to
//! follow for that is in `solarpds_server::identity`, and what is sent goes by
//! [`Settling::carry_out`](solarpds_server::identity::Settling::carry_out). All is found
//! out, shown and if need be asked before anything is changed here or sent.

pub(crate) mod asking;
mod bringing;
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;

use crate::activating::{left_to_do, server_of, take_up};
use crate::creating::{Internet, Names};
use crate::letting::{MOST_KEYS, key_given, other_name};
use crate::moving::{typed, writes_open};
use crate::plc::{KeyFile, ended, may_have, our_keys, present, signed, undoers};
use crate::settling::{halted, settling};
use crate::{USAGE, account_of, check_hostname, now_micros, open};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{PublicKey, SigningKey};
use solarpds_server::identity::{
    Follow, Halt, Part, Present, Settling, at_its_host, canonical, changed_by_others,
    has_other_keys, keys_before, same_address, to_follow,
};
use solarpds_server::plc_directory;
use solarpds_store::{By, Here, Known, Maker, Operation, Store};
use solarpds_syntax::{Did, Handle};
use std::path::Path;
use std::time::Duration;

/// Whom this asks beside the PLC directory, and how it waits. A test has its own.
struct World<'a> {
    /// Where names lead.
    names: &'a dyn Names,
    /// Whether whoever is at the machine says yes.
    agrees: &'a dyn Fn() -> bool,
    /// Reads the document of a `did:web`.
    read: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
    /// Waits.
    pause: &'a dyn Fn(Duration),
}

/// What is asked for.
#[derive(Default)]
struct Wish<'a> {
    path: &'a str,
    did: &'a str,
    hostname: &'a str,
    /// The owner's key. Without one a key of this store signs.
    key: Option<KeyFile<'a>>,
    handle: Option<String>,
    /// A file with the repo.
    repo: Option<&'a str>,
    /// Whether the account may come without a repo.
    is_empty: bool,
    /// A folder with files that its records name.
    blobs: Option<&'a str>,
    /// More keys that are to rank above the store's.
    recovery: Vec<String>,
    directory: Option<&'a str>,
    /// Whether a yes was given beforehand.
    yes: bool,
}

/// The command.
pub fn recover(args: &[String]) -> Result<(), String> {
    let (mut wish, mut plain) = (Wish::default(), Vec::new());
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg {
            "--hostname" => wish.hostname = value()?,
            "--key" => wish.key = Some(KeyFile::read(value()?)?),
            "--handle" => {
                let handle = value()?;
                Handle::new(handle).map_err(|_| format!("{handle:?} is not a handle"))?;
                wish.handle = Some(handle.to_ascii_lowercase());
            }
            "--repo" => wish.repo = Some(value()?),
            "--empty-repo" => wish.is_empty = true,
            "--blobs" => wish.blobs = Some(value()?),
            "--recovery-key" => wish.recovery.push(key_given(arg, value()?)?),
            "--plc" => wish.directory = Some(value()?),
            "--yes" => wish.yes = true,
            flag if flag.starts_with("--") => return Err(USAGE.into()),
            plain_one => plain.push(plain_one),
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    if wish.hostname.is_empty() || wish.repo.is_some() && wish.is_empty {
        return Err(USAGE.into());
    }
    check_hostname(wish.hostname)?;
    Did::new(did).map_err(|_| format!("{did:?} is not a DID"))?;
    (wish.path, wish.did) = (path, did);
    wish.run(&World {
        names: &Internet,
        agrees: &|| wish.yes || asking::agrees(),
        read: &at_its_host,
        pause: &std::thread::sleep,
    })
}

/// A key as a DID names it.
fn name_of(key: &SigningKey) -> String {
    key.public().to_did_key()
}

/// The commands that close the doors that are open here, each on a line of its own.
fn closing(store: &Store, path: &str) -> Result<String, String> {
    let (now, mut lines) = (now_micros()?, String::new());
    for (did, _) in store.doors().map_err(|e| e.to_string())? {
        if let Ok(Some(door)) = store.door(&did, now) {
            let which = if door.is_out() { "let-out" } else { "let-in" };
            lines += &format!("\n  solarpds {which} {} {did} --close", typed(path));
        }
    }
    Ok(lines)
}

/// How the DID is to be had back.
struct Plan {
    /// Signs the operation.
    key: SigningKey,
    /// What that follows.
    follow: Follow,
    /// How long ago each of the DID's operations came.
    ages: Vec<(Cid, Duration)>,
    /// The keys whose holders can undo the one that is followed, and for how long.
    earlier: (Vec<String>, Duration),
    /// What the DID was after the one that is followed.
    base: State,
    /// The rotation keys that the DID had when all was well, if they were changed and little
    /// else was.
    before: Option<Vec<String>>,
    /// Whether somebody has a copy of this store: something that is to be undone, or that was
    /// not done here, was signed with a key of its own.
    is_copied: bool,
}

impl<'a> Wish<'a> {
    fn address(&self) -> String {
        format!("https://{}", self.hostname.to_ascii_lowercase())
    }

    fn settling<'b>(&'b self, store: &'b Store, world: &'b World<'_>) -> Settling<'b> {
        Settling {
            pause: world.pause,
            read: world.read,
            ..settling(store, self.directory)
        }
    }

    /// Does all of it.
    fn run(&self, world: &World<'_>) -> Result<(), String> {
        let (path, did) = (self.path, self.did);
        // Where the machine is gone, so is the store. Without the owner's key a new one could do
        // nothing for the account.
        let is_new = !Path::new(path).exists();
        if is_new && self.key.is_none() {
            return Err(format!(
                "there is no store at {path}. A new machine needs the file of your own key, with \
                 --key: a store that is made now has none that could change {did}"
            ));
        }
        let mut store = open(path, self.key.is_some())?;
        if is_new {
            println!("There was no store at {path}. A new one is made.");
        }
        writes_open(&store, path)?;
        // As it was known before anything is read of the DID now, and what was on its way.
        let known = store.known(did).map_err(|e| e.to_string())?;
        let sent = store.before(did).map_err(|e| e.to_string())?.operation;
        let sent = sent.as_deref();
        let begun = sent.filter(|sent| sent.maker == Maker::Recover);
        let now = present(&self.settling(&store, world), did, |_| true)?;
        let is_plc = !now.log.is_empty();
        let is_here = now.before.is_named_by(&now.seen) && !now.is_ended();
        let has_repo =
            solarpds_server::identity::has_repo(&store, &now).map_err(|e| e.to_string())?;
        // Once an operation is on its way the repo is the one that it goes with.
        let brings = !has_repo || !is_here && now.before.operation.is_none();
        if brings {
            self.check_repo(&store, has_repo)?;
        }
        // An account that was only waited for here has no rotation keys from before that could
        // be put back: whoever had its DID name the key that waits here is its owner.
        let plan = if is_plc && (has_repo || !is_here) {
            self.plan(&store, &now, &known, sent)?
        } else {
            None
        };
        // Of a `did:web` that waited for its owner to publish it, only the account is left.
        let is_done = is_plc || now.before.account == Here::Active;
        if is_here && has_repo && plan.is_none() && is_done && self.is_at_address(&now) {
            if let Some(begun) = begun.filter(|_| now.before.account == Here::Active) {
                // A run before this one did it, and could not say so.
                let is_copied = begun.new_key.is_some() && our_keys(&store)?.len() > 1;
                return self.say_done(&store, &now, None, is_copied, is_copied);
            }
            // Whether the file could be used is known before anything is said of it.
            if self.repo.is_some() {
                self.check_repo(&store, false)?;
            }
            self.nothing(&store, &now, &known, sent)?;
            return match self.blobs {
                Some(folder) => self.bring_blobs(&store, folder),
                None => Ok(()),
            };
        }

        if let Some(handle) = &self.handle {
            may_have(&store, world.names, &now, handle, self.hostname)?;
        }
        let mut asks = !has_repo && self.repo.is_none();
        if asks {
            println!(
                "{did} BEGINS WITH NOTHING here: its posts, follows and likes are gone. If there \
                 is a copy of its repo anywhere, stop here and give that with --repo."
            );
        }
        if let Some(plan) = &plan {
            let rotation = self.rotation(&store, plan)?;
            self.show(&store, &now, plan, &rotation)?;
            asks |= self.has_to_agree(&now, plan, &rotation, &our_keys(&store)?);
        }
        if let Some(other) = other_name(&store, &self.address()) {
            println!("{other}");
            asks = true;
        }
        if asks && !(world.agrees)() {
            return Err(asking::UNCHANGED.into());
        }
        let is_copied = plan.as_ref().is_some_and(|plan| plan.is_copied);
        // What is on its way may land, and then only these keys will do.
        let kept = now.before.operation.as_deref();
        let are_older = kept.is_some_and(|kept| kept.new_key.is_some());
        if is_copied {
            self.new_store_key(&store, &now)?;
        }
        self.arrive(&store, &self.settling(&store, world), &now)?;
        if !has_repo || brings && self.repo.is_some() {
            self.bring_repo(&mut store, &now)?;
        }

        let settling = self.settling(&store, world);
        let there = match &plan {
            Some(plan) => {
                let end = settling.carry_out(did, By::Recover, &mut |now| {
                    self.operation(&store, now, &known, sent, plan)
                });
                ended(path, did, end.map_err(|why| halted(did, why))?)?
            }
            None if !is_plc => {
                self.published(&store, &settling)?;
                None
            }
            None => {
                if self.handle.is_some() || !self.recovery.is_empty() {
                    println!(
                        "{did} names this server already, so nothing of it is changed: another \
                         handle and more recovery keys are for `solarpds plc change`."
                    );
                }
                None
            }
        };
        let there = match there {
            Some(now) => now,
            None => take_up(path, &settling, did).map_err(|why| halted(did, why))?,
        };
        self.say_done(&store, &there, plan.as_ref(), is_copied, are_older)
    }

    /// Brings the pictures of an account that is here now, and says what is left to do. If
    /// somebody has a copy of this store, it counts whether the account's keys `are_older` than
    /// this run.
    fn say_done(
        &self,
        store: &Store,
        now: &Present,
        plan: Option<&Plan>,
        is_copied: bool,
        are_older: bool,
    ) -> Result<(), String> {
        println!(
            "{} is active here, and its DID names {}.",
            self.did,
            server_of(now)
        );
        if let Some(folder) = self.blobs {
            // What is missing is said next, and the account is here all the same.
            if let Err(why) = self.bring_blobs(store, folder) {
                println!("{why}.");
            }
        }
        let mut given = self.recovery.clone();
        let own = self.key.as_ref().map_or(&[][..], KeyFile::each);
        given.extend(own.iter().map(|key| key.public().to_did_key()));
        left_to_do(store, self.path, now, &given)?;
        self.say_what_now(store, now, plan, is_copied)?;
        if is_copied && are_older {
            println!(
                "The keys that the account has now were made by an earlier run, and whoever has a \
                 copy of the store from since then has them too. If somebody may: once the other \
                 accounts have new ones, `solarpds plc change {} --new-keys` once more gives it \
                 others as well.",
                typed(self.path)
            );
        }
        Ok(())
    }

    /// Whether the DID names the address that this server is to have.
    fn is_at_address(&self, now: &Present) -> bool {
        let server = now.seen.chain.server();
        // Another address with the same keys is for `plc change --hostname`. A `did:web` has
        // no such command.
        !now.log.is_empty() || server.is_some_and(|server| same_address(server, &self.address()))
    }

    /// Finds out how the DID is to be had back: nothing if it names the account's key here
    /// and its rotation keys are as they were. What was `sent` from here before this may have
    /// landed since the DID was last `known`, and is nothing that somebody else did.
    fn plan(
        &self,
        store: &Store,
        now: &Present,
        known: &Known,
        sent: Option<&Operation>,
    ) -> Result<Option<Plan>, String> {
        let is_here = now.before.is_named_by(&now.seen) && !now.is_ended();
        let listed = now.seen.chain.rotation_keys();
        let kept = now.before.operation.as_deref();
        let ours = our_keys(store)?;
        let mut before = None;
        if is_here {
            let found = changed_by_others(now, known, kept.or(sent));
            // Of a DID that was never read here before nobody can say who changed it.
            let is_shut_out = known.chain.is_none() && ours.iter().all(|key| !listed.contains(key));
            let mut lists = now.log.iter().rev().map(plc::rotation_keys);
            // A key that was the highest, and is not any more, is not given for nothing. What this
            // store knew does not count there: a look may have seen it all since.
            let is_highest = |keys: &[String]| {
                let place = self.key.as_ref().and_then(|file| file.within(keys));
                place.is_some_and(|(place, _)| place == 0)
            };
            before = lists
                .clone()
                .find(|keys| is_highest(keys))
                .filter(|_| !is_highest(listed));
            if before.is_none() {
                if !found.is_some_and(|found| has_other_keys(&found)) && !is_shut_out {
                    return Ok(None);
                }
                let known = known
                    .chain
                    .as_ref()
                    .filter(|chain| **chain != now.seen.chain);
                // If a look has seen it since, what it was before is in its operations.
                before = match known {
                    Some(chain) => Some(chain.rotation_keys().to_vec()),
                    None => lists.find(|keys| keys != listed),
                };
            }
        }

        let did = self.did;
        let ages = plc_directory::ages(&now.directory, did, None).map_err(|why| {
            format!("what can still be undone of {did} could not be found out: {why}")
        })?;
        let links = now.seen.chain.links();
        let not_after = kept.map(|kept| kept.signed.prev());
        let own = store.plc_rotation_keys().map_err(|e| e.to_string())?;
        let keys = self.key.as_ref().map_or(own.as_slice(), KeyFile::each);
        let ways = keys.iter().filter_map(|key| {
            let follow = to_follow(&now.log, links, &ages, &name_of(key), not_after)?;
            Some((key, follow))
        });
        let best = ways.max_by_key(|(_, follow)| (follow.above.is_empty(), follow.after));
        let Some((key, follow)) = best else {
            return Err(self.no_way(now, &ages));
        };
        let until = now.log.get(..=follow.after).unwrap_or_default();
        let base = plc::check_log(did, until).map_err(|e| format!("{did}: {e}"))?;
        let base = base.ok_or("the operation to follow cannot be read")?;
        // An account that is active here has not left by anything that was signed in this store,
        // and what this store knows nothing of was not signed in it either. So whatever came
        // after the DID was last as it is here counts, also if it stays.
        let signing = now.before.signing.as_ref().map(PublicKey::to_did_key);
        let counts = now.before.account == Here::Active || before.is_some();
        let names_ours = |op: &Value| {
            let state = plc::state_of(op).ok();
            counts && state.is_some_and(|state| state.signing_key() == signing.as_deref())
        };
        // Where it is known which rotation keys the DID is to have, all was well only while it had
        // those, all of them and no others, in that order: whoever has the store's own key can
        // take one out, move one, or act on top of one that somebody has put there since. A look
        // changes nothing about which are known. Of a DID that was never read before, a key of
        // nobody knows whom is what tells.
        let mut trusted = [&ours[..], &self.recovery].concat();
        trusted.push(name_of(key));
        let is_well = |op: &Value| {
            let keys = plc::rotation_keys(op);
            let are_well = match known.keys.as_slice() {
                [] => keys.iter().all(|key| trusted.contains(key)),
                wanted => keys == wanted,
            };
            names_ours(op) && are_well
        };
        let well = now.log.iter().rposition(is_well);
        // Where that is so of none, whatever was done with the server's own key counts.
        let well = well.or_else(|| now.log.iter().position(names_ours));
        let since = well.map_or(follow.after, |well| well.min(follow.after));
        let theirs = links.iter().skip(since.saturating_add(1));
        let mut signers = theirs.zip(now.log.iter().skip(since));
        let is_copied = signers.any(|(link, op)| {
            let keys = plc::rotation_keys(op);
            keys.get(usize::from(link.place))
                .is_some_and(|key| ours.contains(key))
                && sent.is_none_or(|sent| *sent.signed.cid() != link.cid)
        });
        Ok(Some(Plan {
            key: key.clone(),
            earlier: undoers(&now.log, links, &ages, follow.after),
            follow,
            ages: ages.clone(),
            base,
            before,
            is_copied,
        }))
    }

    /// The rotation keys that the DID is to have: the owner's, and then the store's newest.
    fn rotation(&self, store: &Store, plan: &Plan) -> Result<Vec<String>, String> {
        let ours = our_keys(store)?;
        let signer = plan.key.public().to_did_key();
        let owners = Some(signer).filter(|key| !ours.contains(key));
        let mut keys = Vec::new();
        for key in owners.iter().chain(&self.recovery).chain(ours.first()) {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
        if keys.len() > MOST_KEYS {
            return Err(format!(
                "the PLC directory takes {MOST_KEYS} rotation keys, and these are {}",
                keys.len()
            ));
        }
        Ok(keys)
    }

    /// What the DID is to say, with these rotation keys and these for the account.
    fn wanted(
        &self,
        plan: &Plan,
        rotation: &[String],
        signing: &PublicKey,
        spaces: Option<&PublicKey>,
    ) -> State {
        let part = Part {
            address: &self.address(),
            signing,
            spaces,
            rotation,
            handle: self.handle.as_deref(),
        };
        part.put_in(&plan.base)
    }

    /// Makes the operation, by the DID as it is by now. What was agreed to is not gone beyond.
    fn operation(
        &self,
        store: &Store,
        now: &Present,
        known: &Known,
        sent: Option<&Operation>,
        agreed: &Plan,
    ) -> Result<Option<Value>, String> {
        let did = self.did;
        let signing = now.before.signing.as_ref();
        let signing = signing.ok_or("the account has no signing key here")?;
        // Never named by the DID, and so nobody's but this account's here.
        let is_unused = !keys_before(&now.log, usize::MAX).contains(signing);
        let is_named = now.before.is_named_by(&now.seen);
        let (signing, spaces) = if is_unused || is_named && !agreed.is_copied {
            let account = account_of(store, did)?;
            let kem = store.kem_key(&account).map_err(|e| e.to_string())?;
            let kem = kem.ok_or("the account has no key for spaces here")?;
            (signing.clone(), crate::spaces::public_half(&kem)?)
        } else {
            let next = store.next_keys_or_new(did).map_err(|e| e.to_string())?;
            let spaces = next.kem_public().ok_or("the key for spaces is not a key")?;
            (next.signing.public(), spaces)
        };
        let wanted = self.wanted(
            agreed,
            &self.rotation(store, agreed)?,
            &signing,
            Some(&spaces),
        );
        if now.state.as_ref().map(canonical).as_ref() == Some(&wanted) {
            return Ok(None);
        }
        let plan = self.plan(store, now, known, sent)?;
        if plan.is_none_or(|plan| plan.follow != agreed.follow) {
            return Err(format!(
                "{did} was changed by somebody else at this moment. Nothing more was sent: run \
                 this again"
            ));
        }
        signed(now.log.get(agreed.follow.after), &wanted, &agreed.key).map(Some)
    }

    /// Gives the store another key, in the place of one that somebody else has. Keys that
    /// waited there for `plc change --new-keys`, for whatever account, may be in the same hands,
    /// and nothing has named them yet.
    fn new_store_key(&self, store: &Store, now: &Present) -> Result<(), String> {
        let newest = store
            .plc_rotation_key()
            .map_err(|e| e.to_string())?
            .public();
        let name = newest.to_did_key();
        let is_out = now
            .log
            .iter()
            .any(|op| plc::rotation_keys(op).contains(&name));
        // One that a run before this has made goes on with what that one sent.
        let kept = now.before.operation.as_deref();
        let is_made = kept.is_some_and(|kept| kept.maker == Maker::Recover) && !is_out;
        if !is_made && let Err(why) = store.new_plc_rotation_key(&newest, now_micros()?) {
            return Err(format!(
                "this server's own key for the DID is in other hands, and could not be changed: \
                 {why}. Nothing was sent{}",
                closing(store, self.path)?
            ));
        }
        if !is_made {
            store.forget_next_keys().map_err(|e| e.to_string())?;
        }
        store.new_secrets().map_err(|e| e.to_string())
    }

    /// Takes on an account that is not here, or has no key here.
    fn arrive(&self, store: &Store, settling: &Settling<'_>, now: &Present) -> Result<(), String> {
        if now.before.account != Here::No && now.before.signing.is_some() {
            return Ok(());
        }
        let did = self.did;
        if now.before.account == Here::Active {
            // One that was imported by hand. Nothing could be written to it without a key.
            let done = store.deactivate(did, now_micros()?);
            done.map_err(|e| e.to_string())?;
        }
        let arrived = settling.acting(did, &mut |now| {
            let time = (settling.now)();
            let arrived = store.account_arrives(&now.before, &now.seen, time);
            arrived.map(|_| ()).map_err(|e| match e {
                solarpds_store::WriteError::Store(why) => Halt::Store(why),
                why => Halt::Unfit(why.to_string()),
            })
        });
        arrived.map(|_| ()).map_err(|why| halted(did, why))
    }

    /// Goes on with a `did:web` once its document says what it has to, and prints that
    /// until then.
    fn published(&self, store: &Store, settling: &Settling<'_>) -> Result<(), String> {
        let now = settling
            .seen(self.did)
            .map_err(|why| halted(self.did, why))?;
        if now.before.is_named_by(&now.seen) && self.is_at_address(&now) {
            return Ok(());
        }
        let account = account_of(store, self.did)?;
        let kem = store.kem_key(&account).map_err(|e| e.to_string())?;
        let kem = kem
            .map(|kem| crate::spaces::public_half(&kem))
            .transpose()?;
        let signing = now.before.signing.as_ref();
        let part = Part {
            address: &self.address(),
            signing: signing.ok_or("the account has no signing key here")?,
            spaces: kem.as_ref(),
            rotation: &[],
            handle: self.handle.as_deref(),
        };
        let there = Value::decode(&now.seen.document).ok();
        let (at, document) = part
            .document(self.did, there.as_ref())
            .ok_or("the DID's document cannot be written")?;
        println!("Publish this at {at}:\n\n{document}\n");
        Err(format!(
            "{} is not here yet: only its owner can change its document. Once that is published, \
             run this again",
            self.did
        ))
    }
}
