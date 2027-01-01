//! The account that a board makes by itself, where the settings say `new_account` and the store
//! has never had one: a new DID, with its keys and its password in a file on the card for whoever
//! has the board.
//!
//! The DID's first operation makes it public as soon as the PLC directory has it, and nothing takes
//! it back. So the order is what makes this safe to cut off anywhere. It is that of `solarpds
//! create-account`, in `crates/cli/src/creating.rs`:
//!
//! 1. The public name leads to this very board, the handle leads to nobody, and the directory
//!    answers.
//! 2. The file is on the card, whole and under its name. It has the one key that the store is
//!    never given, the owner's recovery key, which ranks above all others.
//! 3. The store has the other keys and the signed operation ([`Begun`]).
//! 4. The operation is sent. What counts is not the answer, but what the directory has afterwards.
//! 5. The account is made, its owner is named, and it gets the password that the file has.
//!
//! Whoever finds it begun goes on from there, with that DID. Unlike the command, this never gives up
//! one that was begun, so there is no second DID. Each step that fails is tried again later, and
//! nothing here starts the chip again.
//!
//! What the file has must be known to this after the file was moved away. So the password is made of
//! a secret that the store keeps until the password is set, under the name of the DID. By that name
//! it is also known which file on the card is one of this store's own: another is left alone, since
//! it may have the only recovery key of an account that is public.
//!
//! It knows nothing of the chip, so that a computer can go through all of it: `on_a_computer.rs`.

use rusqlite::{Connection, OpenFlags};
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::{Led, Names, document, led, read_back, unended};
use solarpds_server::plc_directory::SubmitError;
use solarpds_store::{Begun, Error, Seen, Store, account_password, random};
use solarpds_syntax::Handle;
use std::cell::Cell;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::slice;
use std::time::Duration;

/// The file with the keys, which is for the owner.
pub const FILE: &str = "account-keys.txt";

/// What the secrets are called that the passwords are made of: this, and the DID.
const MARK: &str = "first-account:";

/// How soon to try again, and how soon if the directory has said no, as it may for ever.
const SOON: Duration = Duration::from_secs(60);
const LATER: Duration = Duration::from_secs(600);

/// How often nobody has to have been able to say whose a handle is, for it to be taken all the same.
const UNKNOWN: u32 = 3;

/// What it is at. Each is said once it begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// It looks where the server's name and the handle lead.
    Names,
    /// It has keys, which it keeps.
    Keys,
    /// The file is on the card.
    Written,
    /// The store has what the operation needs.
    Begun,
    /// It has the directory take the operation.
    Publishing,
    /// The account is there.
    Kept,
}

/// The world around the card: the board's, or a test's.
pub trait Outside {
    /// Whether the server's public name leads to this very program, and what is there if not.
    fn leads_here(&self) -> Result<(), String>;
    /// How it is asked whose a handle is.
    fn names(&self) -> &dyn Names;
    /// What the directory has of a DID.
    fn find(&self, did: &str) -> Result<Option<State>, String>;
    /// Sends an operation to the directory.
    fn submit(&self, did: &str, operation: &Value) -> Result<(), SubmitError>;
    fn pause(&self, time: Duration);
    /// The time of day, in microseconds since 1970.
    fn now(&self) -> u64;
    fn at(&self, step: Step);
    /// For the log. Never with a key or a password in it.
    fn say(&self, line: &str);
}

/// What came of it.
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    /// The account is made, and has its password.
    Made { did: String, handle: String },
    /// There was nothing to do: the store has an account, or has had one.
    Nothing,
}

/// Why it is not done yet.
#[derive(Debug, PartialEq, Eq)]
pub struct Wait {
    /// For the screen, which has room for some 60 letters.
    pub short: String,
    /// For the log.
    pub why: String,
    /// When to try again.
    pub again: Duration,
}

impl Wait {
    fn new(short: impl Into<String>, why: impl Into<String>) -> Wait {
        Wait {
            short: short.into(),
            why: why.into(),
            again: SOON,
        }
    }

    /// Of something that the card or the store did not do.
    fn card<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> Wait {
        move |error| {
            let why = format!("{what}: {error}");
            Wait::new(format!("no account yet: {why}"), why)
        }
    }
}

/// The account that is to be made.
pub struct First<'a> {
    /// The folder of the card.
    pub card: &'a str,
    pub store: &'a Store,
    /// As the settings have it.
    pub handle: &'a str,
    /// The server's public name.
    pub hostname: &'a str,
    /// The PLC directory's address.
    pub directory: &'a str,
    pub outside: &'a dyn Outside,
    /// How often nobody could say whose the handle is.
    pub unknown: Cell<u32>,
}

/// A handle or a server's name as it is written everywhere, or that the setting `what` has none.
/// The DID will say it, so nothing may be in front of it or behind.
pub fn name(what: &str, text: &str) -> Result<String, String> {
    Handle::new(text)
        .map(|name| name.as_str().to_ascii_lowercase())
        .map_err(|_| format!("`{what}` is not a name like alice.example.com: {text:?}"))
}

/// Makes an empty store at `path`, where there is none. It gets its name once all of it is there, so
/// that whoever finds the name finds a store.
pub fn make_store(path: &str) -> Result<(), String> {
    let said = |error: &dyn std::fmt::Display| format!("making a store: {error}");
    let new = format!("{path}.new");
    let log = format!("{new}-wal");
    for left in [&new, &log, &format!("{new}-journal"), &format!("{new}-shm")] {
        match fs::remove_file(left) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(said(&error)),
            _ => {}
        }
    }
    drop(Store::open(new.as_ref()).map_err(|error| said(&error))?);
    // What is in the log goes into the store when it is closed, if all is well.
    if fs::exists(&log).map_err(|error| said(&error))? {
        return Err("making a store: its log was not put into it".into());
    }
    fs::rename(&new, path).map_err(|error| said(&error))
}

/// Whether the store has no account and never had one. One that was deleted was this server's too,
/// and whoever did that did not ask for another.
fn is_new(store: &Store) -> Result<bool, Error> {
    Ok(store.accounts_page(None, 1)?.is_empty()
        && store.deleted_accounts()?.is_empty()
        && store.newest_event()? == 0)
}

/// A new secp256k1 or P-256 key. A value that is no key is drawn again.
fn new_key(curve: Curve) -> Result<([u8; 32], SigningKey), Wait> {
    (0..8)
        .find_map(|_| {
            let secret = random::<32>().ok()?;
            Some((secret, SigningKey::from_bytes(curve, &secret).ok()?))
        })
        .ok_or_else(|| {
            Wait::new(
                "no account yet: no keys",
                "the chip gives no random numbers",
            )
        })
}

/// The password that is made of a secret of the store's.
fn password_of(secret: &[u8; 32]) -> String {
    let (bits, _) = secret.split_first_chunk().unwrap_or((&[0; 13], &[]));
    account_password(bits)
}

/// The secrets that passwords are made of, which the store has no names for.
struct Marks(Connection);

impl Marks {
    fn of(store: &Store) -> Result<Marks, rusqlite::Error> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let marks = Connection::open_with_flags(store.path(), flags)?;
        marks.busy_timeout(Duration::from_secs(10))?;
        // As the store's own connections have it.
        marks.pragma_update(None, "synchronous", "FULL")?;
        marks.pragma_update(None, "secure_delete", "FAST")?;
        marks.pragma_update(None, "cache_size", -64)?;
        Ok(Marks(marks))
    }

    /// The DIDs that this store has made keys for, and is not done with.
    fn dids(&self) -> Result<Vec<String>, rusqlite::Error> {
        self.0
            .prepare("SELECT substr(name, 1 + length(?1)) FROM secret WHERE name GLOB ?1 || '*'")?
            .query_map([MARK], |row| row.get(0))?
            .collect()
    }

    fn clear(&self) -> Result<(), rusqlite::Error> {
        self.0
            .execute("DELETE FROM secret WHERE name GLOB ?1 || '*'", [MARK])
            .map(|_| ())
    }
}

/// One that is begun, as it is to be sent.
struct Going {
    begun: Begun,
    operation: Value,
    state: State,
}

impl Going {
    fn of(begun: Begun) -> Result<Going, Wait> {
        let read = Value::decode(&begun.operation)
            .ok()
            .filter(|operation| plc::did_for_genesis(operation).as_ref() == Some(&begun.did))
            .and_then(|operation| Some((plc::state_of(&operation).ok()?, operation)));
        match read {
            Some((state, operation)) => Ok(Going {
                begun,
                operation,
                state,
            }),
            None => Err(is_damaged(&begun.did)),
        }
    }
}

fn is_damaged(did: &str) -> Wait {
    Wait::new(
        "no account: the store is damaged",
        format!("what the store has of {did}, which was begun, does not read"),
    )
}

/// Of something that only another program could have done, and none is there.
fn has_changed(did: &str) -> Wait {
    Wait::new(
        "no account yet: the store has changed",
        format!("the store has changed while {did} was made"),
    )
}

/// Why the directory could not be asked.
fn is_silent(why: &str) -> Wait {
    Wait::new("the directory does not answer", unended(why))
}

impl First<'_> {
    /// Does all that can be done now.
    pub fn turn(&self) -> Result<Done, Wait> {
        let (store, unread) = (self.store, Wait::card("the store"));
        if let Some(did) = store.broken_begun_accounts().map_err(&unread)?.first() {
            return Err(is_damaged(did));
        }
        let mut begun = store.begun_accounts().map_err(&unread)?;
        if begun.len() > 1 {
            // Not from here. Each may be public, and which is meant only a person knows.
            return Err(Wait::new(
                "no account: several were begun",
                "the store has several accounts that were begun. With the card in a computer, \
                 `solarpds create-account` says how to give up all but one",
            ));
        }
        if let Some(begun) = begun.pop() {
            return self.go_on(&Going::of(begun)?, true);
        }
        if !is_new(store).map_err(&unread)? {
            return self.finish();
        }
        let begun = self.begin()?;
        self.go_on(&begun, false)
    }

    fn file(&self) -> String {
        format!("{}/{FILE}", self.card)
    }

    /// Whether the file may be written. One that this store has not written is somebody's keys.
    fn has_place(&self, marks: &Marks) -> Result<bool, Wait> {
        let text = match fs::read(self.file()) {
            Ok(text) => String::from_utf8_lossy(&text).into_owned(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(Wait::card(FILE)(error)),
        };
        let did = text.lines().find_map(|line| line.strip_prefix("DID: "));
        let did = did.unwrap_or_default().trim();
        let ours = marks.dids().map_err(Wait::card("the store"))?;
        if !ours.iter().any(|one| one == did) {
            return Ok(false);
        }
        // It was cut off before the DID was begun, so nobody has that, unless a person had the
        // store forget that it was.
        let there = self.outside.find(did).map_err(|why| is_silent(&why))?;
        Ok(there.is_none())
    }

    fn leads_here(&self) -> Result<(), Wait> {
        self.outside.leads_here().map_err(|why| {
            let short = format!("{} does not lead here yet", self.hostname);
            Wait::new(short, unended(&why))
        })
    }

    /// Sees that the handle leads to nobody, as other servers find out. If nobody can say so, it is
    /// taken after a while, as `solarpds create-account` does at once: some hosts never answer
    /// programs.
    fn is_nobodys(&self, handle: &str) -> Result<(), Wait> {
        match led(self.outside.names(), handle, self.hostname) {
            Led::Nowhere => Ok(()),
            Led::To(did, says) => Err(Wait::new(
                format!("{handle} is somebody's already"),
                format!("{handle} leads to {did}: {says} says so"),
            )),
            Led::Unknown(why) => {
                self.unknown.set(self.unknown.get().saturating_add(1));
                let why = format!("whether {handle} is somebody's cannot be found out: {why}");
                if self.unknown.get() < UNKNOWN {
                    return Err(Wait::new(format!("whose is {handle}? nobody says"), why));
                }
                self.outside
                    .say(&format!("{why}. It is taken all the same"));
                Ok(())
            }
        }
    }

    /// Makes the keys, and keeps them on the card and in the store.
    fn begin(&self) -> Result<Going, Wait> {
        let bad =
            |what: &'static str| move |why: String| Wait::new(format!("{what} is no name"), why);
        let handle = name("new_account", self.handle).map_err(bad("new_account"))?;
        let hostname = name("hostname", self.hostname).map_err(bad("hostname"))?;
        let marks = Marks::of(self.store).map_err(Wait::card("the store"))?;
        if !self.has_place(&marks)? {
            return Err(Wait::new(
                format!("move {FILE} off the card"),
                format!("{FILE} on the card has the keys of another account, and is left as it is"),
            ));
        }
        self.outside.at(Step::Names);
        self.leads_here()?;
        self.is_nobodys(&handle)?;
        loop {
            if let Some(begun) = self.begin_with(&handle, &hostname)? {
                return Ok(begun);
            }
        }
    }

    /// The same with the store's key for DIDs as it is now: nothing if there is a newer one.
    fn begin_with(&self, handle: &str, hostname: &str) -> Result<Option<Going>, Wait> {
        let (store, unkept) = (self.store, Wait::card::<Error>("the store"));
        let (_, recovery) = new_key(Curve::K256)?;
        let (_, signing) = new_key(Curve::K256)?;
        let (kem, kem_key) = new_key(Curve::P256)?;
        let rotation = store.plc_rotation_key().map_err(&unkept)?;
        let (own, servers) = (recovery.public(), rotation.public());
        let state = State::new(
            vec![own.to_did_key(), servers.to_did_key()],
            &signing.public(),
            handle,
            &format!("https://{hostname}"),
        )
        .with_method("atproto_kem", &kem_key.public());
        let unsigned = || {
            Wait::new(
                "no account yet: no keys",
                "the operation could not be signed",
            )
        };
        let first = plc::sign(&state.operation(None), &rotation).ok_or_else(unsigned)?;
        let did = plc::did_for_genesis(&first).ok_or_else(unsigned)?;
        let mut operation = Vec::new();
        if !first.encode(&mut operation) {
            return Err(unsigned());
        }
        // Nothing is begun while the directory is away, so that little can be left half done.
        match self.outside.find(&did) {
            Ok(None) => {}
            Ok(Some(_)) => {
                return Err(is_silent(
                    "the PLC directory says that it has a DID made just now",
                ));
            }
            Err(why) => return Err(is_silent(&why)),
        }
        self.outside.at(Step::Keys);
        let secret = store.secret(&format!("{MARK}{did}")).map_err(&unkept)?;
        let text = words(&Keys {
            handle,
            did: &did,
            hostname,
            directory: self.directory,
            password: &password_of(&secret),
            recovery: &recovery.to_multibase(),
        });
        self.write(&text).map_err(Wait::card(FILE))?;
        self.outside.at(Step::Written);
        let begun = Begun {
            did,
            handle: handle.to_owned(),
            hostname: hostname.to_owned(),
            directory: self.directory.to_owned(),
            operation,
            signing,
            kem,
        };
        match store.begin_account(&begun) {
            Ok(None) => {}
            Ok(Some(_)) => return Err(has_changed(&begun.did)),
            Err(Error::OldStoreKey) => return Ok(None),
            Err(error) => return Err(unkept(error)),
        }
        self.outside.at(Step::Begun);
        Ok(Some(Going::of(begun)?))
    }

    /// Writes the file, which is on the card under its name and read back when this returns. A file
    /// that is made is in its folder at once, and a name is changed at once: see `main/files.c`.
    fn write(&self, text: &str) -> std::io::Result<()> {
        let (path, new) = (self.file(), format!("{}.new", self.file()));
        let mut file = File::create(&new)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&new, &path)?;
        if fs::read(&path)? != text.as_bytes() {
            return Err(std::io::Error::other("the card gives back something else"));
        }
        Ok(())
    }

    /// Has the directory take the DID, if it does not have it, and makes the account. `again` is
    /// whether it may have it.
    fn go_on(&self, going: &Going, again: bool) -> Result<Done, Wait> {
        let (begun, outside) = (&going.begun, self.outside);
        let did = &begun.did;
        let unkept = Wait::card("the store");
        if again {
            if !begun.hostname.eq_ignore_ascii_case(self.hostname)
                || begun.directory != self.directory
            {
                return Err(Wait::new(
                    format!("no account: it was begun for {}", begun.hostname),
                    format!(
                        "{did} was begun for {} at https://{} and with the directory {}, and may be \
                         public. The settings say https://{} and {} now. Put back what they said, or \
                         see what `solarpds create-account` says with the card in a computer",
                        begun.handle,
                        begun.hostname,
                        begun.directory,
                        self.hostname,
                        self.directory
                    ),
                ));
            }
            if self.store.account(did).map_err(&unkept)?.is_some() {
                return Err(has_changed(did));
            }
            outside.say(&format!(
                "going on with {did}, which was begun for {} before",
                begun.handle
            ));
            match outside.find(did) {
                Ok(Some(there)) if there == going.state => return self.keep(going),
                Ok(Some(_)) => return Err(is_another(did)),
                Ok(None) => {}
                Err(why) => return Err(is_silent(&why)),
            }
            self.leads_here()?;
            if !self.store.send_begun_again(did).map_err(&unkept)? {
                return Err(has_changed(did));
            }
        }
        outside.at(Step::Publishing);
        let sent = outside.submit(did, &going.operation);
        if let Err(SubmitError::NotSent(why)) = &sent {
            return Err(is_silent(why));
        }
        // It may have taken the operation and its answer been lost, or have refused it since it has
        // it already. So what it answered is for the log.
        let ask = || outside.find(did);
        let (say, pause) = (|line: &str| outside.say(line), |time| outside.pause(time));
        match (read_back(&ask, did, &going.state, &say, &pause), sent) {
            (Ok(Some(there)), _) if there == going.state => self.keep(going),
            (Ok(Some(_)), _) => Err(is_another(did)),
            (_, Err(SubmitError::Refused(why))) => Err(Wait {
                again: LATER,
                ..Wait::new("the directory refuses the account", unended(&why))
            }),
            (_, Err(why)) => Err(is_silent(&why.to_string())),
            (Err(why), Ok(())) => Err(is_silent(&why)),
            (Ok(None), Ok(())) => Err(is_silent(&format!(
                "the PLC directory took the first operation of {did} and does not give it back yet"
            ))),
        }
    }

    /// Makes the account, now that the directory has the DID.
    fn keep(&self, going: &Going) -> Result<Done, Wait> {
        let begun = &going.begun;
        // Else no relay would take it until the time of its first revision has come.
        if let Some(why) = solarpds_fetch::clock::ahead() {
            return Err(Wait::new("no account yet: the clock is ahead", why));
        }
        let document = document(&begun.did, &going.state).map_err(Wait::card("the store"))?;
        self.store
            .keep_published_account(
                &begun.did,
                &begun.signing,
                Some(&begun.kem),
                Some(&begun.handle),
                &document,
                self.outside.now(),
            )
            .map_err(Wait::card("the store"))?;
        self.outside.at(Step::Kept);
        // Whatever comes after this and not from here is somebody else's. If the power goes before
        // it is noted, the next start reads it at the directory.
        let first = Seen::checked(&begun.did, slice::from_ref(&going.operation));
        let heard = first.map_err(|error| error.to_string()).and_then(|first| {
            let heard = self.store.heard(&begun.did, &first.0);
            heard.map_err(|error| error.to_string())
        });
        if let Err(why) = heard {
            self.outside
                .say(&format!("the first operation could not be noted: {why}"));
        }
        self.finish()
    }

    /// Names the owner and sets the password of an account that was made here, if that is not
    /// done. What was done of it is not done again.
    fn finish(&self) -> Result<Done, Wait> {
        let (store, unkept) = (self.store, Wait::card::<Error>("the store"));
        let marks = Marks::of(store).map_err(Wait::card("the store"))?;
        let mut made = None;
        for did in marks.dids().map_err(Wait::card("the store"))? {
            made = made.or(store.account(&did).map_err(&unkept)?);
        }
        let Some(account) = &made else {
            return Ok(Done::Nothing);
        };
        let is_alone = store.accounts_page(None, 2).map_err(&unkept)?.len() == 1;
        if is_alone && store.owner().map_err(&unkept)?.is_none() {
            store.set_owner(Some(account)).map_err(&unkept)?;
        }
        if store
            .account_password_hash(account)
            .map_err(&unkept)?
            .is_none()
        {
            let secret = store
                .secret(&format!("{MARK}{}", account.did))
                .map_err(&unkept)?;
            store
                .set_account_password_to(account, &password_of(&secret), false, self.outside.now())
                .map_err(&unkept)?;
        }
        marks.clear().map_err(Wait::card("the store"))?;
        let handle = account.handle.clone().unwrap_or_default();
        if !handle.eq_ignore_ascii_case(self.hostname) {
            self.outside.say(&format!(
                "{handle} needs a DNS record of the type TXT, with the name _atproto.{handle} and \
                 the value did={}",
                account.did
            ));
        }
        Ok(Done::Made {
            did: account.did.clone(),
            handle,
        })
    }
}

fn is_another(did: &str) -> Wait {
    Wait::new(
        "no account: the directory has another",
        format!("the PLC directory has something else for {did} than was made here"),
    )
}

/// What the file is about.
struct Keys<'a> {
    handle: &'a str,
    did: &'a str,
    hostname: &'a str,
    directory: &'a str,
    password: &'a str,
    recovery: &'a str,
}

/// The file. It is written before anything is public, and not again, so all of it has to be true
/// then and afterwards. `solarpds recover --key` takes it as it is, which it does with a text that has
/// one key in it.
fn words(keys: &Keys<'_>) -> String {
    let Keys {
        handle,
        did,
        hostname,
        directory,
        password,
        recovery,
    } = keys;
    let mut text = format!(
        "THE KEYS OF YOUR ACCOUNT

Your board wrote this file. Whoever has it can use your account, and can
take it away from you.

1. Leave the card in the board until the screen says \"account made\". If
   there is no screen, open this address. It has your account once it is made:
   {directory}/{did}
2. Unplug the board and put the card in a computer. MOVE this file off the
   card, to a place that only you can open. Keep a second copy somewhere
   else, on a stick or on paper.
3. Put the card back, and plug the board in. It does not need this file.

handle: {handle}
DID: {did}
server: https://{hostname}
password: {password}
recovery key: {recovery}

The handle is your account's name. It can be changed, at
https://{hostname}/account/settings

The DID is its number, which stays the same. Anybody may know it.

The password signs you in at https://{hostname}/account
and wherever an app sends you to that server. If an app asks for a password
itself, do not give it this one: make an app password at that address. If you
change the password, the one in this file is no longer good.

The recovery key takes the account back if the board or the card is lost,
broken or stolen. Nobody can give you another. If somebody else has changed
the account with the keys on the card, this key can undo it for 72 hours.
How that is done:
https://github.com/atpota-to/solar-pds/blob/main/docs/moving.md#my-board-died

Whoever has the card has keys of your account too, even without this file.
The board signs your posts with them, so they stay on the card.
"
    );
    if !handle.eq_ignore_ascii_case(hostname) {
        text.push_str(&format!(
            "
STILL TO DO: others cannot find your account by its handle until the domain
says that it is yours. Add this record to the domain's DNS:

type: TXT
name: _atproto.{handle}
value: did={did}
"
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::path::Path;

    /// 1 January 2027, in microseconds.
    const DATE: u64 = 1_798_761_600_000_000;
    const ALICE: &str = "alice.example.com";
    const HOSTNAME: &str = "pds.example.com";
    const DIRECTORY: &str = "https://plc.example.com";
    const SOMEBODY: &str = "did:plc:somebodysomebodysomebody";

    /// What the directory does with an operation.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Directory {
        Takes,
        /// Nobody answers there.
        Down,
        /// It takes it, and its answer does not come.
        LosesItsAnswer,
        /// It is asked three times before it shows what it took.
        IsLate,
        /// The connection breaks before the operation is there.
        LosesTheQuestion,
        Refuses,
    }

    /// Thrown where the power goes.
    struct Cut;

    /// The world, whose power goes as it is asked for the `cut`th time.
    struct World {
        here: RefCell<Result<(), String>>,
        texts: RefCell<BTreeMap<String, Result<String, String>>>,
        directory: Cell<Directory>,
        has: RefCell<BTreeMap<String, State>>,
        hidden: Cell<u32>,
        sent: Cell<u32>,
        asked: Cell<u32>,
        cut: Cell<Option<u32>>,
        told: RefCell<Vec<String>>,
    }

    impl World {
        fn new() -> World {
            World {
                here: RefCell::new(Ok(())),
                texts: RefCell::default(),
                directory: Cell::new(Directory::Takes),
                has: RefCell::default(),
                hidden: Cell::new(0),
                sent: Cell::new(0),
                asked: Cell::new(0),
                cut: Cell::new(None),
                told: RefCell::default(),
            }
        }

        fn counts(&self) {
            self.asked.set(self.asked.get() + 1);
            if self.cut.get() == Some(self.asked.get()) {
                resume_unwind(Box::new(Cut)); // as a panic, but says nothing
            }
        }
    }

    impl Names for World {
        fn texts(&self, name: &str) -> Result<Vec<String>, String> {
            self.counts();
            match self.texts.borrow().get(name) {
                None => Ok(Vec::new()),
                Some(Ok(text)) => Ok(vec![text.clone()]),
                Some(Err(why)) => Err(why.clone()),
            }
        }
        fn page(&self, _: &str) -> Result<Option<(u16, Vec<u8>)>, String> {
            Ok(None)
        }
    }

    impl Outside for World {
        fn leads_here(&self) -> Result<(), String> {
            self.counts();
            self.here.borrow().clone()
        }
        fn names(&self) -> &dyn Names {
            self
        }
        fn find(&self, did: &str) -> Result<Option<State>, String> {
            self.counts();
            if self.directory.get() == Directory::Down {
                return Err("nobody is there".into());
            }
            if self.hidden.get() > 0 {
                self.hidden.set(self.hidden.get() - 1);
                return Ok(None);
            }
            Ok(self.has.borrow().get(did).cloned())
        }
        fn submit(&self, did: &str, operation: &Value) -> Result<(), SubmitError> {
            self.counts();
            self.sent.set(self.sent.get() + 1);
            let how = self.directory.get();
            match how {
                Directory::Down => return Err(SubmitError::NotSent("nobody is there".into())),
                Directory::LosesTheQuestion => return Err(SubmitError::Unknown("cut".into())),
                Directory::Refuses => return Err(SubmitError::Refused("400 no".into())),
                _ => {}
            }
            let there = self.has.borrow().contains_key(did);
            if there {
                return Err(SubmitError::Refused("400 it is there".into()));
            }
            assert_eq!(plc::did_for_genesis(operation).as_deref(), Some(did));
            let state = plc::state_of(operation).unwrap();
            self.has.borrow_mut().insert(did.to_owned(), state);
            self.counts();
            match how {
                Directory::LosesItsAnswer => Err(SubmitError::Unknown("no answer".into())),
                Directory::IsLate => {
                    self.hidden.set(3);
                    Ok(())
                }
                _ => Ok(()),
            }
        }
        fn pause(&self, _: Duration) {
            self.counts();
        }
        fn now(&self) -> u64 {
            DATE
        }
        fn at(&self, step: Step) {
            self.counts();
            self.told.borrow_mut().push(format!("{step:?}"));
        }
        fn say(&self, line: &str) {
            self.told.borrow_mut().push(line.to_owned());
        }
    }

    /// A card with a store that has nobody.
    struct Card {
        folder: String,
        world: World,
    }

    impl Card {
        fn new(name: &str) -> Card {
            let id = std::process::id();
            let folder = std::env::temp_dir().join(format!("solarpds-first-{id}-{name}"));
            fs::remove_dir_all(&folder).ok();
            fs::create_dir(&folder).unwrap();
            let folder = folder.to_str().unwrap().to_owned();
            let card = Card {
                folder,
                world: World::new(),
            };
            make_store(&card.path("solar.db")).unwrap();
            card
        }

        fn path(&self, name: &str) -> String {
            format!("{}/{name}", self.folder)
        }

        fn store(&self) -> Store {
            Store::open_existing(Path::new(&self.path("solar.db"))).unwrap()
        }

        /// A start, which tries so many times. Returns what came of it last, or nothing if the
        /// power went.
        fn start_as(&self, handle: &str, hostname: &str, turns: u32) -> Option<Result<Done, Wait>> {
            let run = || {
                let store = self.store();
                let first = First {
                    card: &self.folder,
                    store: &store,
                    handle,
                    hostname,
                    directory: DIRECTORY,
                    outside: &self.world,
                    unknown: Cell::new(0),
                };
                let mut last = first.turn();
                for _ in 1..turns {
                    if last.is_ok() {
                        break;
                    }
                    last = first.turn();
                }
                last
            };
            match catch_unwind(AssertUnwindSafe(run)) {
                Ok(last) => Some(last),
                Err(what) if what.is::<Cut>() => None,
                Err(what) => resume_unwind(what),
            }
        }

        fn start(&self) -> Result<Done, Wait> {
            self.start_as(ALICE, HOSTNAME, 1).unwrap()
        }

        fn file(&self) -> Option<String> {
            fs::read_to_string(self.path(FILE)).ok()
        }

        /// What the file has under this name.
        fn says(&self, name: &str) -> String {
            let text = self.file().unwrap();
            let line = text.lines().find_map(|line| line.strip_prefix(name));
            line.unwrap().trim_start_matches(": ").to_owned()
        }

        /// Sees that the one account is there, and that the file is right about it.
        fn is_right(&self, what: &str) {
            let store = self.store();
            let [account] = &store.accounts_page(None, 9).unwrap()[..] else {
                panic!("{what}: not one account");
            };
            let has = self.world.has.borrow();
            assert_eq!(has.len(), 1, "{what}: how many DIDs are public");
            let state = &has[&account.did];
            assert_eq!(self.says("DID"), account.did, "{what}");
            let own = SigningKey::from_multibase(&self.says("recovery key")).unwrap();
            assert_eq!(
                state.rotation_keys,
                [
                    own.public().to_did_key(),
                    store.plc_rotation_key().unwrap().public().to_did_key()
                ],
                "{what}"
            );
            let signing = store.signing_key_public(account).unwrap().unwrap();
            assert_eq!(state.signing_key(), Some(&*signing.to_did_key()), "{what}");
            assert_eq!(state.pds(), Some("https://pds.example.com"), "{what}");
            assert_eq!(account.handle.as_deref(), state.handle(), "{what}");
            assert_eq!(store.account_status(account).unwrap(), None, "{what}");
            let password = self.says("password");
            let fits = store.check_account_password(account, &password).unwrap();
            assert!(fits.is_some(), "{what}: the password in the file");
            let owner = store.owner().unwrap().map(|owner| owner.did);
            assert_eq!(owner.as_deref(), Some(&*account.did), "{what}");
            assert!(store.begun_accounts().unwrap().is_empty(), "{what}");
            let marks = Marks::of(&store).unwrap().dids().unwrap();
            assert!(marks.is_empty(), "{what}: {marks:?}");
            // Nothing that is secret comes into the log.
            let told = self.world.told.borrow().join("\n");
            assert!(!told.contains(&password), "{what}");
            assert!(!told.contains(&self.says("recovery key")), "{what}");
        }
    }

    impl Drop for Card {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.folder).ok();
        }
    }

    fn short(what: Result<Done, Wait>) -> String {
        what.unwrap_err().short
    }

    #[test]
    fn an_account_is_made_once() {
        let card = Card::new("once");
        let made = card.start_as("Alice.Example.com", "PDS.example.com", 1);
        let made = made.unwrap().unwrap();
        let did = card.says("DID");
        let handle = ALICE.to_owned();
        assert_eq!(made, Done::Made { did, handle });
        card.is_right("made");
        let steps = card.world.told.borrow().clone();
        let steps: Vec<_> = steps.iter().filter(|line| !line.contains(' ')).collect();
        assert_eq!(
            steps,
            ["Names", "Keys", "Written", "Begun", "Publishing", "Kept"]
        );
        // Nothing comes of the line in the settings after that, whatever it says by then.
        let asked = card.world.asked.get();
        assert_eq!(card.start(), Ok(Done::Nothing));
        for handle in ["bob.example.com", "no handle"] {
            let last = card.start_as(handle, "other.example.com", 1);
            assert_eq!(last, Some(Ok(Done::Nothing)));
        }
        assert_eq!(card.world.asked.get(), asked);
        card.is_right("later");
    }

    #[test]
    fn nothing_is_made_where_an_account_was() {
        let card = Card::new("was");
        let key = SigningKey::from_bytes(Curve::K256, &[0x17; 32]).unwrap();
        let store = card.store();
        store.create_account(SOMEBODY, &key, DATE).unwrap();
        assert_eq!(card.start(), Ok(Done::Nothing));
        let account = store.account(SOMEBODY).unwrap().unwrap();
        assert_eq!(store.account_password_hash(&account).unwrap(), None);
        store.deactivate(SOMEBODY, DATE + 1).unwrap();
        let before = store.before(SOMEBODY).unwrap();
        store.delete_account(&before, false, DATE + 2).unwrap();
        store.clear_deleted().unwrap();
        assert!(store.account_dids().unwrap().is_empty());
        assert_eq!(card.start(), Ok(Done::Nothing));
        assert_eq!(card.world.asked.get(), 0);
        assert!(card.file().is_none());
    }

    #[test]
    fn nothing_is_begun_before_the_names_and_the_directory_are_right() {
        let card = Card::new("names");
        let nothing = |what: &str| {
            assert!(card.file().is_none(), "{what}");
            assert!(card.store().begun_accounts().unwrap().is_empty(), "{what}");
            assert_eq!(card.world.sent.get(), 0, "{what}");
        };
        let bad = card.start_as("alice", HOSTNAME, 1).unwrap();
        assert_eq!(short(bad), "new_account is no name");
        for hostname in [
            "https://pds.example.com",
            "pds.example.com/",
            "pds.example.com:443",
        ] {
            let bad = card.start_as(ALICE, hostname, 1).unwrap();
            assert_eq!(short(bad), "hostname is no name");
        }
        *card.world.here.borrow_mut() = Err("another server answers there".into());
        let wait = card.start().unwrap_err();
        assert_eq!(wait.short, "pds.example.com does not lead here yet");
        assert_eq!(
            (wait.why.as_str(), wait.again),
            ("another server answers there", SOON)
        );
        nothing("the name");
        *card.world.here.borrow_mut() = Ok(());
        let record = format!("_atproto.{ALICE}");
        let says = |text: Result<String, String>| {
            card.world.texts.borrow_mut().insert(record.clone(), text);
        };
        says(Ok(format!("did={SOMEBODY}")));
        let wait = card.start_as(ALICE, HOSTNAME, 9).unwrap().unwrap_err();
        assert_eq!(wait.short, "alice.example.com is somebody's already");
        assert!(wait.why.contains(SOMEBODY), "{}", wait.why);
        nothing("the handle");
        card.world.texts.borrow_mut().clear();
        card.world.directory.set(Directory::Down);
        assert_eq!(short(card.start()), "the directory does not answer");
        nothing("the directory");
        // A handle of which nobody can say whose it is, is taken at the third time.
        card.world.directory.set(Directory::Takes);
        says(Err("no answer".into()));
        let twice = card.start_as(ALICE, HOSTNAME, 2).unwrap();
        assert_eq!(short(twice), "whose is alice.example.com? nobody says");
        nothing("nobody knows");
        card.start_as(ALICE, HOSTNAME, 3).unwrap().unwrap();
        card.is_right("all is well");
    }

    #[test]
    fn a_file_with_the_keys_of_another_is_left_alone() {
        let card = Card::new("file");
        for text in ["", "mine", &format!("DID: {SOMEBODY}\nrecovery key: z3v")] {
            fs::write(card.path(FILE), text).unwrap();
            assert_eq!(short(card.start()), "move account-keys.txt off the card");
            assert_eq!(card.file().as_deref(), Some(text));
        }
        // Nor is one of this store's own written over once its DID is public, though the store was
        // told to forget that it had begun it.
        fs::remove_file(card.path(FILE)).unwrap();
        card.world.directory.set(Directory::LosesTheQuestion);
        card.start().unwrap_err();
        let (text, begun) = (
            card.file(),
            card.store().begun_accounts().unwrap().remove(0),
        );
        card.store()
            .forget_begun_account(&begun.did, false)
            .unwrap();
        card.world.directory.set(Directory::Takes);
        let state = Going::of(begun).unwrap().state;
        card.world.has.borrow_mut().insert(card.says("DID"), state);
        assert_eq!(short(card.start()), "move account-keys.txt off the card");
        assert_eq!(card.file(), text);
        card.world.has.borrow_mut().clear();
        assert!(card.world.has.borrow().is_empty());
        fs::remove_file(card.path(FILE)).unwrap();
        card.start().unwrap();
        card.is_right("with the file away");
    }

    /// The power goes at each moment that something outside is asked or told, and at two of them
    /// one after the other, with each kind of directory.
    #[test]
    fn wherever_the_power_goes_there_is_one_did_and_its_keys_are_there() {
        let (mut cuts, mut taken) = (0, 0);
        for directory in [
            Directory::Takes,
            Directory::LosesItsAnswer,
            Directory::IsLate,
            Directory::LosesTheQuestion,
            Directory::Refuses,
        ] {
            for first in 1.. {
                let card = Card::new("cut");
                card.world.directory.set(directory);
                card.world.cut.set(Some(first));
                if card.start_as(ALICE, HOSTNAME, 1).is_some() {
                    break;
                }
                let second = card.world.asked.get() + 1 + first % 7;
                card.world.cut.set(Some(second));
                card.world.hidden.set(0);
                // By then it may be there to be seen, or not yet.
                cuts += 1 + u32::from(card.start_as(ALICE, HOSTNAME, 1).is_none());
                card.world.cut.set(None);
                // It is the same that was begun, if one was, whatever the settings say now.
                let begun = card.store().begun_accounts().unwrap().pop();
                taken += u32::from(!card.world.has.borrow().is_empty());
                card.world.directory.set(Directory::Takes);
                let handle = if begun.is_some() {
                    "bob.example.com"
                } else {
                    ALICE
                };
                card.start_as(handle, HOSTNAME, 2).unwrap().unwrap();
                let what = format!("{directory:?}, cut at {first} and {second}");
                card.is_right(&what);
                if let Some(begun) = begun {
                    assert_eq!(card.says("DID"), begun.did, "{what}");
                    assert_eq!(card.says("handle"), ALICE, "{what}");
                }
            }
        }
        assert!(cuts > 50, "{cuts} cuts");
        assert!(taken > 10, "{taken} were public by then");
        println!("{cuts} cuts, {taken} of them after the DID was public");
    }

    #[test]
    fn what_was_begun_goes_on_without_the_file_and_has_the_password_of_it() {
        let card = Card::new("moved");
        card.world.directory.set(Directory::LosesTheQuestion);
        assert_eq!(short(card.start()), "the directory does not answer");
        let text = card.file().unwrap();
        fs::remove_file(card.path(FILE)).unwrap();
        card.world.directory.set(Directory::Takes);
        card.start().unwrap();
        assert!(card.file().is_none());
        fs::write(card.path(FILE), text).unwrap();
        card.is_right("with the file back");
    }

    #[test]
    fn nothing_is_sent_for_another_name_than_it_was_begun_for() {
        let card = Card::new("renamed");
        card.world.directory.set(Directory::Refuses);
        let wait = card.start().unwrap_err();
        assert_eq!(wait.short, "the directory refuses the account");
        assert_eq!(wait.again, LATER);
        let sent = card.world.sent.get();
        card.world.directory.set(Directory::Takes);
        let wait = card.start_as(ALICE, "new.example.com", 2).unwrap();
        assert_eq!(short(wait), "no account: it was begun for pds.example.com");
        // Nor while the name leads elsewhere.
        *card.world.here.borrow_mut() = Err("nobody is there".into());
        assert_eq!(
            short(card.start()),
            "pds.example.com does not lead here yet"
        );
        assert_eq!(card.world.sent.get(), sent);
        *card.world.here.borrow_mut() = Ok(());
        card.start().unwrap();
        card.is_right("with the old name");
    }

    #[test]
    fn what_is_public_is_finished_wherever_the_name_leads() {
        let card = Card::new("public");
        card.world.directory.set(Directory::IsLate);
        // The power goes while it waits for the directory to show what it took.
        for later in 1.. {
            let asked = card.world.asked.get();
            card.world.cut.set(Some(asked + later));
            card.start_as(ALICE, HOSTNAME, 1);
            if !card.world.has.borrow().is_empty() {
                break;
            }
        }
        (card.world.cut.set(None), card.world.hidden.set(0));
        assert_eq!(card.store().begun_accounts().unwrap().len(), 1);
        *card.world.here.borrow_mut() = Err("nobody is there".into());
        let sent = card.world.sent.get();
        card.start().unwrap();
        assert_eq!(card.world.sent.get(), sent);
        card.is_right("with the name gone");
    }

    #[test]
    fn a_did_that_somebody_has_changed_gets_no_account() {
        let card = Card::new("another");
        card.world.directory.set(Directory::LosesTheQuestion);
        card.start().unwrap_err();
        let begun = card.store().begun_accounts().unwrap().remove(0);
        let mut state = Going::of(begun).unwrap().state;
        state.rotation_keys.truncate(1);
        let did = card.says("DID");
        card.world.has.borrow_mut().insert(did, state);
        assert_eq!(short(card.start()), "no account: the directory has another");
        assert!(card.store().accounts_page(None, 1).unwrap().is_empty());
    }

    #[test]
    fn a_store_that_was_half_made_is_made_again() {
        let card = Card::new("store");
        let path = card.path("other.db");
        for left in ["other.db.new", "other.db.new-wal", "other.db.new-journal"] {
            fs::write(card.path(left), "noise").unwrap();
        }
        make_store(&path).unwrap();
        let store = Store::open_existing(Path::new(&path)).unwrap();
        assert!(is_new(&store).unwrap());
        drop(store);
        let mut names: Vec<_> = fs::read_dir(&card.folder)
            .unwrap()
            .map(|one| one.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["other.db", "solar.db"]);
    }

    #[test]
    fn the_file_is_plain_and_says_what_is_still_to_do() {
        let of = |handle| {
            words(&Keys {
                handle,
                did: "did:plc:madeupmadeupmadeupmadeup",
                hostname: HOSTNAME,
                directory: "https://plc.directory",
                password: "abcde-fghij-klmno-pqrst",
                recovery: "z3vLmadeup",
            })
        };
        let (own, other) = (of(HOSTNAME), of(ALICE));
        for text in [&own, &other] {
            assert!(text.is_ascii());
            let long = text
                .lines()
                .find(|line| line.len() > 78 && !line.starts_with("http"));
            assert_eq!(long, None);
        }
        assert!(!own.contains("STILL TO DO"));
        assert!(other.contains(
            "type: TXT\nname: _atproto.alice.example.com\nvalue: did=did:plc:madeupmadeup"
        ));
    }
}
