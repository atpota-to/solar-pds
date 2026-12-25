//! `solarpds create-account --handle`: an account with a new `did:plc`.
//!
//! The DID's first operation makes it public as soon as the PLC directory has it,
//! and nothing takes it back. So the order is what makes this safe to stop anywhere
//! and to run again. The keys, the signed operation and what was asked for are in the
//! store before the operation is sent ([`Begun`]). The account is made once the
//! directory gives the operation back, in the same transaction that takes the entry
//! away. A run that finds an entry for its handle goes on with that DID: it asks the
//! directory for it, sends the same operation if it is not there, and finishes. There
//! is never a second DID for a handle that has one begun.
//!
//! Only the run that began it forgets it by itself, if it is sure that the directory
//! does not have it, so that a command that is put right can start afresh. Whatever is
//! not sure stays, until it is finished or whoever runs the server gives it up with
//! `--forget`.
//!
//! Before any of that, it is found out whom the handle leads to now (`led`): one that
//! is somebody else's would be in the DID's history for good. A directory other than
//! the public one knows nothing of public names, so there nothing is looked up.

mod led;
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;

use crate::moving::{document, typed, unended, writes_open};
use crate::{USAGE, check_hostname, new_kem_key, new_signing_key, now_micros, open};
use led::{Internet, Led, Names, led};
use solarpds_drisl::Value;
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{self, State};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_store::{Begun, Store, WriteError};
use solarpds_syntax::Handle;
use std::time::Duration;

/// How long is waited before the directory is asked for the DID once more, each time
/// that it does not give it back.
const PAUSES: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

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
    let Some(one) = begun.iter().find(|one| one.did == did) else {
        let all: Vec<String> = begun
            .iter()
            .map(|one| format!("{}, for {}", one.did, one.handle))
            .collect();
        return Err(format!(
            "{did:?} is no account that was begun here and not finished: {}",
            if all.is_empty() {
                "there is none".to_owned()
            } else {
                format!("there is {}", all.join(", and "))
            }
        ));
    };
    store
        .forget_begun_account(did, false)
        .map_err(|e| e.to_string())?;
    println!(
        "{did}, which was begun for {}, is given up: its keys are gone from this store. If the PLC \
         directory has it, that is for good. It says that {did} is at https://{} then, and nothing \
         there answers for it",
        one.handle, one.hostname
    );
    Ok(())
}

/// The command that gives up an account that was begun.
fn forget(path: &str, did: &str) -> String {
    format!("solarpds create-account {} --forget {did}", typed(path))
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
        let mut mine = None;
        for begun in store.begun_accounts().map_err(|e| e.to_string())? {
            if begun.handle == *handle {
                mine = Some(begun);
                continue;
            }
            let other = Going::new(&store, self.path, begun, true)?;
            println!(
                "{}, for {}, was begun here before and is not finished. To go on with it: `{}`. To \
                 give it up: `{}`",
                other.begun.did,
                other.begun.handle,
                other.command(),
                forget(self.path, &other.begun.did)
            );
        }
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
        let ours = handle.eq_ignore_ascii_case(&self.hostname);
        match led(names, handle, ours) {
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
        let rotation = store.plc_rotation_key().map_err(|e| e.to_string())?;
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
        let op = plc::sign(&state.operation(None), &rotation)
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
        Ok(match other {
            Some(other) => (other, true),
            None => (begun, false),
        })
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
             now. Nothing was done. To go on with it as it was begun:\n  {}\nTo give it up, so \
             that this command begins another:\n  {}",
            begun.did,
            begun.handle,
            going.command(),
            forget(self.path, &begun.did)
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
            return Err(format!(
                "the store is damaged: what is kept of {}, which was begun for {}, does not read",
                begun.did, begun.handle
            ));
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

    /// Has the directory take the DID, if it does not have it, and makes the account.
    fn go_on(&self, pause: &dyn Fn(Duration)) -> Result<(), String> {
        let did = &self.begun.did;
        if self.again {
            println!(
                "going on with {did}, which was begun for {} before",
                self.begun.handle
            );
            match self.look() {
                Seen::Same => return self.keep(),
                Seen::Missing => {}
                Seen::Other(what) => return Err(self.is_another(&what)),
                Seen::Unasked(why) => {
                    return Err(format!(
                        "{}. {}",
                        unended(&why),
                        self.waits("once the PLC directory answers")
                    ));
                }
            }
            let to_send = self
                .store
                .send_begun_again(did)
                .map_err(|e| format!("{e}. {}", self.waits("once that is put right")))?;
            if !to_send {
                return self.no_longer_begun();
            }
        }
        let sent = plc_directory::submit(&self.begun.directory, did, &self.op);
        let unpublished = |e: &SubmitError| {
            format!(
                "{}. Nothing was published, and nothing is kept of it: run this again once that is \
                 put right",
                unended(&e.to_string())
            )
        };
        if let Err(e @ SubmitError::NotSent(_)) = &sent
            && self.forgotten()
        {
            return Err(unpublished(e));
        }
        // What the directory answered is not what counts. It may have taken the operation
        // and its answer been lost, or have refused it because it has it already.
        let mut seen = self.look();
        for wait in PAUSES {
            if matches!(seen, Seen::Same | Seen::Other(_)) {
                break;
            }
            pause(wait);
            seen = self.look();
        }
        let back = match seen {
            Seen::Same => return self.keep(),
            Seen::Other(what) => return Err(self.is_another(&what)),
            Seen::Missing => {
                // Refused, and not there after all this time either: it is not public.
                if let Err(e @ SubmitError::Refused(_)) = &sent
                    && self.forgotten()
                {
                    return Err(unpublished(e));
                }
                "does not give it back".to_owned()
            }
            Seen::Unasked(why) => format!("could not be asked for it since: {}", unended(&why)),
        };
        let waits = self.waits("in a few minutes");
        Err(match sent {
            Ok(()) => format!(
                "the PLC directory took the first operation of {did}, which is public for good by \
                 that, and {back}. {waits}"
            ),
            Err(e) => format!(
                "{}. Whether {did} is public all the same is not known: the PLC directory {back}. \
                 {waits}",
                unended(&e.to_string())
            ),
        })
    }

    /// Forgets it, for a run that knows that what it sent was not taken, and says whether it
    /// did. That is only for the run that began it, and only if no other went on with it
    /// meanwhile, which the store sees to: what those sent may have been.
    fn forgotten(&self) -> bool {
        let did = &self.begun.did;
        !self.again && self.store.forget_begun_account(did, true).unwrap_or(false)
    }

    /// Asks the directory for the DID.
    fn look(&self) -> Seen {
        match plc_directory::find(&self.begun.directory, &self.begun.did) {
            Ok(Some(state)) if state == self.state => Seen::Same,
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

    /// Says that nothing is lost, and what to do.
    fn waits(&self, when: &str) -> String {
        let did = &self.begun.did;
        let mut words = format!(
            "Nothing is lost: this store has the keys of {did} and its first operation. Run this \
             same command again {when}, and it goes on with {did} and makes no other"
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

    /// Whether the account is here, with the key that was made for it: then another run has
    /// finished it at the same time as this one.
    fn is_here(&self) -> Result<bool, String> {
        let Some(account) = self
            .store
            .account(&self.begun.did)
            .map_err(|e| e.to_string())?
        else {
            return Ok(false);
        };
        let key = self
            .store
            .signing_key_public(&account)
            .map_err(|e| e.to_string())?;
        Ok(key == Some(self.begun.signing.public()))
    }

    /// What there is to say where it is no longer kept as begun: another run has finished
    /// it, or it was given up.
    fn no_longer_begun(&self) -> Result<(), String> {
        if self.is_here()? {
            self.say_made();
            return Ok(());
        }
        Err(format!(
            "{} was given up with --forget while this ran, and nothing was sent: run this again to \
             begin another",
            self.begun.did
        ))
    }

    /// Makes the account, now that the directory has the DID.
    fn keep(&self) -> Result<(), String> {
        let begun = &self.begun;
        // Whatever the power state: the DID is public, and nothing answers for it until
        // this is done.
        let kept = document(&begun.did, &self.state)
            .and_then(|document| Ok((document, now_micros()?)))
            .and_then(|(document, now)| {
                match self.store.keep_published_account(
                    &begun.did,
                    &begun.signing,
                    Some(&begun.kem),
                    Some(&begun.handle),
                    &document,
                    now,
                ) {
                    Ok(()) => Ok(()),
                    Err(WriteError::AccountExists) if self.is_here()? => Ok(()),
                    Err(e) => Err(e.to_string()),
                }
            });
        if let Err(why) = kept {
            return Err(format!(
                "the PLC directory has {}, and its account could not be made here: {}. {}",
                begun.did,
                unended(&why),
                self.waits("once that is put right")
            ));
        }
        self.say_made();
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
