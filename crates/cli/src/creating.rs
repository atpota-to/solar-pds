//! `solarpds create-account --handle`: an account with a new `did:plc`.
//!
//! The DID's first operation makes it public as soon as the PLC directory has it,
//! and nothing takes it back. So the order is what makes this safe to stop anywhere
//! and to run again. The keys, the signed operation and what was asked for are in the
//! store before the operation is sent ([`Begun`]). The account is made once the
//! directory gives the operation back, in the same transaction that takes the entry
//! away. A run that finds an entry for its handle goes on with that DID: it asks the
//! directory for it, sends the same operation if it is not there, and finishes. There
//! is never a second DID for a handle that has one begun, unless that one was given up
//! while a run was at work on it. If both are kept then, nothing is done until all but
//! one are given up.
//!
//! Only the run that began it forgets it by itself, and only if nothing of the operation
//! got as far as the directory. A refusal is not enough: something in between may have sent
//! it twice, and pass on what came of the second. Whatever is not sure stays, until it is
//! finished or whoever runs the server gives it up with `--forget`. A run that has sent it and
//! ends without the account puts it back if it was given up meanwhile, since the DID may be
//! public and nobody else has its keys.
//!
//! Before any of that, it is found out whom the handle leads to now (`led`): one that
//! is somebody else's would be in the DID's history for good. A directory other than
//! the public one knows nothing of public names, so there nothing is looked up.

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;

use crate::moving::{handle_free, say, typed, writes_open};
use crate::owner::name_first;
use crate::{USAGE, check_hostname, new_kem_key, new_signing_key, now_micros, open};
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{PublicKey, SigningKey};
pub(crate) use solarpds_server::identity::{Internet, Led, Names, led};
use solarpds_server::identity::{document, read_back, unended};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_store::{Begun, Error as StoreError, Store};
use solarpds_syntax::{Did, Handle};
use std::slice;
use std::time::Duration;

/// The DID that a handle leads to, as other servers find it.
pub(super) fn did_of(handle: &str) -> Result<String, String> {
    match led(&Internet, handle, "") {
        Led::To(did, _) if Did::new(&did).is_ok() => Ok(did),
        Led::To(..) => Err(format!("{handle} leads to no one DID: give the DID")),
        Led::Nowhere => Err(format!("{handle} leads to nobody: give the DID")),
        Led::Unknown(why) => Err(format!("whose {handle} is cannot be told: {why}")),
    }
}

/// The command, in both its forms: an account made, or one that was begun given up.
pub(super) fn create(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut handle, mut hostname, mut forget) = (None, None, None);
    let (mut directory, mut recovery, mut any_handle) = (None, Vec::new(), false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--handle" => handle = Some(rest.next().ok_or("--handle needs a handle")?),
            "--hostname" => hostname = Some(rest.next().ok_or("--hostname needs a value")?),
            "--plc" => directory = Some(rest.next().ok_or("--plc needs a URL")?),
            "--recovery-key" => {
                recovery.push(rest.next().ok_or("--recovery-key needs a did:key")?.clone());
            }
            "--any-handle" => any_handle = true,
            "--forget" => forget = Some(rest.next().ok_or("--forget needs a DID")?),
            _ => plain.push(arg.as_str()),
        }
    }
    let [path] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let nothing_else = handle.is_none()
        && hostname.is_none()
        && directory.is_none()
        && recovery.is_empty()
        && !any_handle;
    if let Some(did) = forget {
        return if nothing_else {
            give_up(path, did)
        } else {
            Err(USAGE.into())
        };
    }
    let (Some(handle), Some(hostname)) = (handle, hostname) else {
        return Err(USAGE.into());
    };
    let handle = Handle::new(handle)
        .map_err(|_| format!("{handle:?} is not a handle"))?
        .as_str()
        .to_ascii_lowercase();
    check_hostname(hostname)?;
    for key in &recovery {
        PublicKey::from_did_key(key).map_err(|_| format!("{key:?} is not a did:key"))?;
    }
    let asked = Asked {
        path,
        handle,
        hostname: hostname.clone(),
        directory: directory
            .map_or(plc_directory::DEFAULT, String::as_str)
            .trim_end_matches('/')
            .to_owned(),
        recovery,
        any_handle,
    };
    asked.create(&Internet, &std::thread::sleep)
}

/// Gives up an account that was begun, for whoever runs the server says so.
fn give_up(path: &str, did: &str) -> Result<(), String> {
    let store = open(path, false)?;
    writes_open(&store, path)?;
    let begun = store.begun_accounts().map_err(|e| e.to_string())?;
    let is_gone = store.forget_begun_account(did, false);
    if is_gone.map_err(|e| e.to_string())? {
        // What was kept of it may not have read.
        let whose = begun.iter().find(|one| one.did == did).map(|one| {
            format!(
                ", which was begun for {} at https://{},",
                one.handle, one.hostname
            )
        });
        println!(
            "{did}{} is given up: its keys are gone from this store. If the PLC directory has it, \
             that is for good. It says that {did} is at this server then, and nothing here answers \
             for it",
            whose.unwrap_or_default()
        );
        return Ok(());
    }
    if store.account(did).map_err(|e| e.to_string())?.is_some() {
        return Err(format!(
            "{did} has an account here, so there is nothing to give up: nothing was changed"
        ));
    }
    let broken = store.broken_begun_accounts().map_err(|e| e.to_string())?;
    let all: Vec<String> = begun
        .iter()
        .map(|one| format!("{}, for {}", one.did, one.handle))
        .chain(broken)
        .collect();
    Err(format!(
        "{did:?} is no account that was begun here and not finished: {}",
        if all.is_empty() {
            "there is none".to_owned()
        } else {
            format!("there is {}", all.join(", and "))
        }
    ))
}

/// The command that gives up an account that was begun.
fn forget(path: &str, did: &str) -> String {
    let (path, did) = (typed(path), typed(did));
    format!("solarpds create-account {path} --forget {did}")
}

/// What is said of one that was begun and of which what is kept does not read.
fn is_broken(path: &str, did: &str) -> String {
    format!(
        "the store is damaged: what is kept of {did}, which was begun here and is not finished, does \
         not read, so nothing can go on with it. This takes it away:\n  {}",
        forget(path, did)
    )
}

/// What an account is to be made with.
struct Asked<'a> {
    /// Where the store is.
    path: &'a str,
    /// The handle, in lower case.
    handle: String,
    /// The host name of this server.
    hostname: String,
    /// The PLC directory's address, with no slash at its end.
    directory: String,
    /// The owner's own rotation keys, the most powerful first.
    recovery: Vec<String>,
    /// Whether the handle is taken whomever it leads to.
    any_handle: bool,
}

impl Asked<'_> {
    /// Makes the account, or goes on with the one that was begun for this handle.
    /// Names are asked of `names`, and `pause` is what waits.
    fn create(&self, names: &dyn Names, pause: &dyn Fn(Duration)) -> Result<(), String> {
        let handle = &self.handle;
        let store = open(self.path, true)?;
        let mut mine = Vec::new();
        for did in store.broken_begun_accounts().map_err(|e| e.to_string())? {
            println!("{}", is_broken(self.path, &did));
        }
        for begun in store.begun_accounts().map_err(|e| e.to_string())? {
            if begun.handle == *handle {
                mine.push(begun);
                continue;
            }
            match Going::new(&store, self.path, begun, true) {
                Ok(other) => println!(
                    "{}, for {}, was begun here before and is not finished, or another run is at \
                     work on it now. If none is, this goes on with it: `{}`. This gives it up: `{}`",
                    other.begun.did,
                    other.begun.handle,
                    other.command(),
                    forget(self.path, &other.begun.did)
                ),
                // That one is broken, and in nobody's way.
                Err(broken) => println!("{broken}"),
            }
        }
        if mine.len() > 1 {
            return Err(self.are_several(&mine));
        }
        let mine = mine.pop();
        if let Some(account) = store.account_by_handle(handle).map_err(|e| e.to_string())? {
            // Where the two are one, another run has finished it since it was read above.
            let other = mine.filter(|begun| begun.did != account.did);
            return Err(self.is_taken(&account.did, other.as_ref()));
        }
        // So that nothing is published while they are closed.
        writes_open(&store, self.path).map_err(|closed| match &mine {
            Some(begun) => format!(
                "{closed}. {}, which was begun for {handle}, is kept until then",
                begun.did
            ),
            None => closed,
        })?;
        let (begun, again) = match mine {
            Some(begun) => (begun, true),
            None => {
                handle_free(&store, Some(handle), "")?;
                self.is_nobodys(names)?;
                self.begin(&store)?
            }
        };
        let going = Going::new(&store, self.path, begun, again)?;
        if again {
            self.is_the_same(&going)?;
        }
        going.go_on(pause)
    }

    /// Says that more than one was begun for the handle, as where one was given up while a
    /// run was at work on it. Which of them is meant is not guessed: each may be public.
    fn are_several(&self, all: &[Begun]) -> String {
        let of = |each: &dyn Fn(&Begun) -> String| all.iter().map(each).collect::<Vec<_>>();
        format!(
            "{} were begun for {}, and only one of them can have it. Nothing was done. Give up all \
             but one, and run this same command again. Which of them the PLC directory has is to be \
             seen at {}: keep one that it has, if it has any. These give them up:\n  {}",
            of(&|begun| begun.did.clone()).join(" and "),
            self.handle,
            of(&|begun| format!("{}/{}", begun.directory, begun.did)).join(" and "),
            of(&|begun| forget(self.path, &begun.did)).join("\n  ")
        )
    }

    /// Says that an account here has the handle, and what that means for one that was begun
    /// for it.
    fn is_taken(&self, did: &str, begun: Option<&Begun>) -> String {
        let here = format!("{did} is here already with the handle {}", self.handle);
        match begun {
            Some(begun) => format!(
                "{here}, and {} was begun for the same. Nothing was done. That one can only be \
                 gone on with once the other has another handle. This gives it up:\n  {}",
                begun.did,
                forget(self.path, &begun.did)
            ),
            None => format!(
                "{here}, from an earlier run of this command or otherwise: nothing was made and \
                 nothing published"
            ),
        }
    }

    /// Refuses a handle that leads to somebody already, as other servers see it. Nothing
    /// is asked for a directory other than the public one: it has another world's names.
    fn is_nobodys(&self, names: &dyn Names) -> Result<(), String> {
        let handle = &self.handle;
        let is_public = self.directory.eq_ignore_ascii_case(plc_directory::DEFAULT);
        if self.any_handle || !is_public {
            return Ok(());
        }
        match led(names, handle, &self.hostname) {
            Led::Nowhere => Ok(()),
            Led::Unknown(why) => {
                println!(
                    "whether {handle} leads to somebody already could not be found out: {why}. \
                     Going on all the same"
                );
                Ok(())
            }
            Led::To(did, says) => Err(format!(
                "{handle} leads to {did} already: {says} says so, and as long as it does nobody \
                 takes a new account for {handle}. Nothing was made and nothing published. If the \
                 handle is mistyped, give the right one. If it is yours, and is to lead to the new \
                 account from now on, run this again with --any-handle, and change what it says \
                 once the account is made"
            )),
        }
    }

    /// Makes the keys and the DID's first operation, and keeps them. What is given is
    /// on the disk, and is another run's if that has begun one for this handle in the
    /// meantime, which the flag says.
    fn begin(&self, store: &Store) -> Result<(Begun, bool), String> {
        loop {
            let rotation = store.plc_rotation_key().map_err(|e| e.to_string())?;
            // It may get a newer key at this very moment, and then goes by that one.
            if let Some(begun) = self.begin_with(store, &rotation)? {
                return Ok(begun);
            }
        }
    }

    /// The same with this for the store's own key among those of the DID: nothing if that is
    /// not the newest any more. Whoever takes a copy of the store afterwards would have it
    /// among the old ones, which are let go of.
    fn begin_with(
        &self,
        store: &Store,
        rotation: &SigningKey,
    ) -> Result<Option<(Begun, bool)>, String> {
        let signing = new_signing_key()?;
        // In the first operation, so that the account's spaces are on from the
        // start and nothing has to be published for them later.
        let (kem, kem_public) = new_kem_key()?;
        // The owner's own recovery keys come first, the more powerful: with one
        // of them the account can be taken back from this server.
        let mut rotation_keys = self.recovery.clone();
        rotation_keys.push(rotation.public().to_did_key());
        let state = State::new(
            rotation_keys,
            &signing.public(),
            &self.handle,
            &format!("https://{}", self.hostname),
        )
        .with_method("atproto_kem", &kem_public);
        let op = plc::sign(&state.operation(None), rotation)
            .ok_or("the operation could not be signed")?;
        let did = plc::did_for_genesis(&op).ok_or("the operation could not be written")?;
        let mut operation = Vec::new();
        if !op.encode(&mut operation) {
            return Err("the operation could not be written".into());
        }
        let begun = Begun {
            did,
            handle: self.handle.clone(),
            hostname: self.hostname.clone(),
            directory: self.directory.clone(),
            operation,
            signing,
            kem,
        };
        let other = match store.begin_account(&begun) {
            Ok(other) => other,
            Err(StoreError::OldStoreKey) => return Ok(None),
            Err(e) => {
                // Another run may have begun one and finished it since this one looked.
                if let Ok(Some(account)) = store.account_by_handle(&self.handle) {
                    return Err(self.is_taken(&account.did, None));
                }
                return Err(format!(
                    "what the new account needs could not be kept, so nothing was published: {e}"
                ));
            }
        };
        Ok(Some(match other {
            Some(other) => (other, true),
            None => (begun, false),
        }))
    }

    /// Refuses to go on with an account that was begun otherwise than is asked now. Which
    /// of the two is meant is not guessed: the one that was begun may be public.
    fn is_the_same(&self, going: &Going<'_>) -> Result<(), String> {
        let begun = &going.begun;
        let same = begun.hostname.eq_ignore_ascii_case(&self.hostname)
            && begun.directory == self.directory
            && going.recovery() == self.recovery;
        if same {
            return Ok(());
        }
        Err(format!(
            "{} was begun for {} before, otherwise than it is asked for now, and may be public by \
             now. Nothing was done. {}",
            begun.did,
            begun.handle,
            going.both_ways()
        ))
    }
}

/// What the directory says of the DID.
enum Seen {
    /// That it is as it was begun here.
    Same,
    /// That there is none.
    Missing,
    /// That it is something else, and what.
    Other(String),
    /// Nothing that can be used, and why.
    Unasked(String),
}

/// The same of what [`plc_directory::find`] gave, where `wanted` was sent.
fn seen(found: Result<Option<State>, String>, wanted: &State) -> Seen {
    match found {
        Ok(Some(state)) if state == *wanted => Seen::Same,
        Ok(Some(state)) => {
            // The directory's words, checked for no more than being text.
            let shown = |text: Option<&str>| {
                solarpds_fetch::printable(text.unwrap_or("none").as_bytes(), 200)
            };
            Seen::Other(format!(
                "its server is {}, its handle {} and the key of its repo {}",
                shown(state.pds()),
                shown(state.handle()),
                shown(state.signing_key())
            ))
        }
        Ok(None) => Seen::Missing,
        Err(why) => Seen::Unasked(why),
    }
}

/// The time that an account's first revision has, unless the clock is ahead by what the
/// PLC directory has just said. No relay would take the account then, nor what is written
/// in it, until the time of that revision has come.
fn right_time() -> Result<u64, String> {
    solarpds_fetch::clock::ahead().map_or_else(now_micros, Err)
}

/// An account that is begun, and on the disk.
struct Going<'a> {
    store: &'a Store,
    /// Where the store is.
    path: &'a str,
    /// What is kept of it.
    begun: Begun,
    /// Its first operation, signed.
    op: Value,
    /// What that makes of the DID.
    state: State,
    /// Whether it was begun by another run than this one, so that the directory may have
    /// it already.
    again: bool,
}

impl<'a> Going<'a> {
    /// Reads what is kept of it.
    fn new(
        store: &'a Store,
        path: &'a str,
        begun: Begun,
        again: bool,
    ) -> Result<Going<'a>, String> {
        let read = Value::decode(&begun.operation)
            .ok()
            .filter(|op| plc::did_for_genesis(op).as_ref() == Some(&begun.did))
            .and_then(|op| plc::state_of(&op).ok().map(|state| (op, state)));
        let Some((op, state)) = read else {
            return Err(is_broken(path, &begun.did));
        };
        Ok(Going {
            store,
            path,
            begun,
            op,
            state,
            again,
        })
    }

    /// The owner's own rotation keys: all but the last, which is the store's.
    fn recovery(&self) -> &[String] {
        let keys = &self.state.rotation_keys;
        keys.split_last().map_or(&[], |(_, before)| before)
    }

    /// The command that goes on with it.
    fn command(&self) -> String {
        let begun = &self.begun;
        let mut words = format!(
            "solarpds create-account {} --handle {} --hostname {}",
            typed(self.path),
            begun.handle,
            begun.hostname
        );
        if begun.directory != plc_directory::DEFAULT {
            words.push_str(" --plc ");
            words.push_str(&typed(&begun.directory));
        }
        for key in self.recovery() {
            words.push_str(" --recovery-key ");
            words.push_str(key);
        }
        words
    }

    /// Both ways on from where the command cannot just be given again.
    fn both_ways(&self) -> String {
        format!(
            "To go on with it as it was begun:\n  {}\nTo give it up, so that a command that is \
             put right begins another:\n  {}",
            self.command(),
            forget(self.path, &self.begun.did)
        )
    }

    /// Has the directory take the DID, if it does not have it, and makes the account.
    fn go_on(&self, pause: &dyn Fn(Duration)) -> Result<(), String> {
        let Begun { did, handle, .. } = &self.begun;
        if self.again {
            // Another run may have finished it since. An account that was made of the DID in
            // another way stops this before anything becomes public.
            if self.is_here()? {
                self.say_made();
                return Ok(());
            }
            println!(
                "going on with {did}, which was begun for {handle} before. This can take a minute \
                 and a half"
            );
            match seen(plc_directory::find(&self.begun.directory, did), &self.state) {
                Seen::Same => return self.keep(),
                Seen::Missing => {}
                Seen::Other(what) => return Err(self.is_another(&what)),
                Seen::Unasked(why) => {
                    return self.sent_nothing(&why, "once the PLC directory answers");
                }
            }
            match self.store.send_begun_again(did) {
                Ok(true) => {}
                Ok(false) => return self.no_longer_begun(),
                Err(e) => return self.sent_nothing(&e.to_string(), "once that is put right"),
            }
        } else {
            println!(
                "{did} is begun for {handle}, and its keys are kept here. Its first operation goes \
                 to the PLC directory now, which can take a minute and a half"
            );
        }
        let sent = plc_directory::submit(&self.begun.directory, did, &self.op);
        // Nothing got as far as the directory. If another run went on with it meanwhile, it
        // stays, which the store sees to: what that one sent may have been taken.
        if let Err(e @ SubmitError::NotSent(_)) = &sent
            && !self.again
        {
            let why = e.to_string();
            if let Ok(true) = self.store.forget_begun_account(did, true) {
                return Err(format!(
                    "{}. Nothing was published, and nothing is kept of it: run this again once \
                     that is put right",
                    unended(&why)
                ));
            }
            return self.sent_nothing(&why, "once that is put right");
        }
        // What the directory answered is not what counts. It may have taken the operation
        // and its answer been lost, or have refused it because it has it already.
        let ask = || plc_directory::find(&self.begun.directory, did);
        let back = match seen(read_back(&ask, did, &self.state, &say, pause), &self.state) {
            Seen::Same => return self.keep(),
            Seen::Other(what) => return Err(self.is_another(&what)),
            Seen::Missing => "does not give it back".to_owned(),
            Seen::Unasked(why) => format!("could not be asked for it since: {}", unended(&why)),
        };
        match &sent {
            Ok(()) => self.stopped(
                &format!(
                    "the PLC directory took the first operation of {did}, which is public for good \
                     by that, and {back}"
                ),
                &self.once_more("in a few minutes"),
            ),
            Err(e) => self.stopped(
                &format!(
                    "{}. Whether {did} is public all the same is not known: the PLC directory {back}",
                    unended(&e.to_string())
                ),
                // Refused, it may be refused again however often it is sent.
                &match e {
                    SubmitError::Refused(_) => self.both_ways(),
                    _ => self.once_more("in a few minutes"),
                },
            ),
        }
    }

    /// Ends a run that sent nothing: with why, that nothing is lost, and what to do. If it is
    /// no longer kept, this leaves it at that.
    fn sent_nothing(&self, why: &str, when: &str) -> Result<(), String> {
        if !self.is_begun()? {
            return self.no_longer_begun();
        }
        let once_more = self.once_more(when);
        Err(format!("{}. {}", unended(why), self.is_kept(&once_more)))
    }

    /// Ends a run that did not come to make the account, though its operation was sent or is
    /// there: with why, that nothing is lost, and what to do. Another run may have made the
    /// account meanwhile, which is as good. Or it was given up meanwhile: then this run is
    /// the last to have its keys, and keeps them again if nobody else can read the store.
    fn stopped(&self, why: &str, what_to_do: &str) -> Result<(), String> {
        let (did, why) = (&self.begun.did, unended(why));
        match self.is_here() {
            Ok(true) => {
                self.say_made();
                return Ok(());
            }
            Ok(false) => {}
            Err(e) => return Err(format!("{why}. {e}")),
        }
        let back = match self.store.begin_account_again(&self.begun) {
            Ok(false) => String::new(),
            Ok(true) => format!(
                "{did} was given up with --forget while this ran, and is kept again, since it may \
                 be public. If another was begun for {} meanwhile, one of the two has to be given up \
                 first. ",
                self.begun.handle
            ),
            Err(e @ (StoreError::NotPrivate(_) | StoreError::OpenFolder(_))) => {
                return Err(format!(
                    "{why}. {did} was given up with --forget while this ran, and its keys are gone: \
                     this run had the last of them and could not put them back, since {e}. If {did} \
                     is public, nothing can answer for it any more. Once the files are put right, \
                     this same command begins another"
                ));
            }
            Err(e) => {
                return Err(format!(
                    "{why}. Whether the keys of {did} are still in this store could not be seen, or \
                     they were given up with --forget while this ran and could not be kept again: \
                     {}. Run this same command again once that is put right: if they are there, it \
                     says that it goes on with {did}",
                    unended(&e.to_string())
                ));
            }
        };
        Err(format!("{why}. {back}{}", self.is_kept(what_to_do)))
    }

    /// Says that nothing is lost, and what to do.
    fn is_kept(&self, what_to_do: &str) -> String {
        format!(
            "Nothing is lost: this store has the keys of {} and its first operation. {what_to_do}",
            self.begun.did
        )
    }

    /// Has the same command run again.
    fn once_more(&self, when: &str) -> String {
        let did = &self.begun.did;
        let mut words = format!(
            "Run this same command again {when}, and it goes on with {did} and makes no other"
        );
        // Not at first: the next run finishes it as a rule.
        if self.again {
            words.push_str(&format!(
                ". If it never does, this gives {did} up:\n  {}",
                forget(self.path, did)
            ));
        }
        words
    }

    /// Says that the directory has something else for the DID.
    fn is_another(&self, what: &str) -> String {
        let did = &self.begun.did;
        format!(
            "the PLC directory gives back something else for {did} than was begun here: {what}. \
             Somebody with one of its rotation keys has changed it, or the directory is not to be \
             trusted. No account was made for it. This gives it up here, and its keys with \
             it:\n  {}",
            forget(self.path, did)
        )
    }

    /// Whether it is still kept as begun.
    fn is_begun(&self) -> Result<bool, String> {
        let begun = self.store.begun_accounts().map_err(|e| e.to_string())?;
        Ok(begun.iter().any(|one| one.did == self.begun.did))
    }

    /// Whether the account is here, as where another run has finished it at the same time as
    /// this one. It is an error if it has another key than was made for it: it was made in
    /// another way then, and the two cannot be brought together.
    fn is_here(&self) -> Result<bool, String> {
        let did = &self.begun.did;
        let Some(account) = self.store.account(did).map_err(|e| e.to_string())? else {
            return Ok(false);
        };
        let key = self
            .store
            .signing_key_public(&account)
            .map_err(|e| e.to_string())?;
        if key == Some(self.begun.signing.public()) {
            return Ok(true);
        }
        let key = if self.is_begun()? {
            format!(
                "This gives up what was begun, and that key with it:\n  {}",
                forget(self.path, did)
            )
        } else {
            "What was begun was given up with --forget since, and that key is gone with it".into()
        };
        Err(format!(
            "{did} has an account here already, and that has another signing key than the one that \
             was made for {did} when it was begun for {}. The one that was begun cannot be finished \
             beside it, and nothing more was sent. If the PLC directory has {did}, it names the key \
             that was made for it, and nobody takes what the account here writes. {key}",
            self.begun.handle
        ))
    }

    /// What there is to say where it is no longer kept as begun: another run has finished
    /// it, or it was forgotten.
    fn no_longer_begun(&self) -> Result<(), String> {
        if self.is_here()? {
            self.say_made();
            return Ok(());
        }
        Err(format!(
            "{} is no longer kept here: another run found that nothing of it was sent, or it was \
             given up with --forget. This run sent nothing: run this again to begin another",
            self.begun.did
        ))
    }

    /// Makes the account, now that the directory has the DID.
    fn keep(&self) -> Result<(), String> {
        let begun = &self.begun;
        // Whatever the power state: the DID is public, and nothing answers for it until
        // this is done.
        let kept = document(&begun.did, &self.state)
            .and_then(|document| Ok((document, right_time()?)))
            .and_then(|(document, now)| {
                let kept = self.store.keep_published_account(
                    &begun.did,
                    &begun.signing,
                    Some(&begun.kem),
                    Some(&begun.handle),
                    &document,
                    now,
                );
                kept.map_err(|e| e.to_string())
            });
        if let Err(why) = kept {
            // Also where another run has made it a moment before.
            return self.stopped(
                &format!(
                    "the PLC directory has {}, and its account could not be made here: {why}",
                    begun.did
                ),
                &self.once_more("once that is put right"),
            );
        }
        self.say_made();
        // What is known of the DID from now on: whatever comes after it and not from here is
        // somebody else's. Without this the first look would take it all for good.
        let first = solarpds_store::Seen::checked(&begun.did, slice::from_ref(&self.op));
        let first = first.map_err(|e| e.to_string())?;
        let heard = self.store.heard(&begun.did, &first.0);
        heard.map_err(|e| e.to_string())?;
        name_first(self.store, &begun.did);
        Ok(())
    }

    /// Says that the account is made, and what is still to be done for its handle.
    fn say_made(&self) {
        let Begun {
            did,
            handle,
            hostname,
            signing,
            ..
        } = &self.begun;
        println!("created {did}, hosted at https://{hostname}, with the handle {handle}");
        println!("signing key {}", signing.public().to_did_key());
        if let Some(rotation) = self.state.rotation_keys.last() {
            println!("rotation key {rotation}");
        }
        if !handle.eq_ignore_ascii_case(hostname) {
            println!(
                "for the handle to resolve, its domain needs a DNS TXT record: \
                 _atproto.{handle} \"did={did}\""
            );
        }
    }
}
