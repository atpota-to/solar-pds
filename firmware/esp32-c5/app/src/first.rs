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
//! 2. The file is on the card, whole and under its name. It has the one key that the store lets go
//!    of, the owner's recovery key, which ranks above all others.
//! 3. The store has the other keys and the signed operation ([`Begun`]).
//! 4. The operation is sent. What counts is not the answer, but what the directory has afterwards.
//! 5. The account is made, its owner is named, and it gets the password that the file has.
//! 6. The line that asked for it is taken out of the settings. Then the store forgets what it kept
//!    for all this.
//!
//! Whoever finds it begun goes on from there, with that DID. Unlike the command, this never gives up
//! one that was begun. Each step that fails is tried again later, and nothing here starts the chip
//! again.
//!
//! A DID is public for good, so the board makes no second one that nobody has asked for. A store is
//! only made on a card with no trace of an earlier one: see [`make_store`]. The line in the settings
//! goes, so that the same file on a new card asks for nothing either.
//!
//! The file can be lost before the operation is sent, and then a DID would be public with a key that
//! nobody has. So the store keeps what is in the file until the account is made, and the file is
//! written again if it is not there. That gives nothing away: whoever has the store then has the
//! file as well, or had it, and all the other keys. Afterwards the recovery key is only in the file.
//! What is kept has the DID as its name. By that it is also known which file on the card is one of
//! this store's own: another is left alone, since it may have the only recovery key of an account
//! that is public.
//!
//! It knows nothing of the chip, so that a computer can go through all of it: `on_a_computer.rs`.

use crate::rewrite;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::{Led, Names, document, led, read_back, unended};
use solarpds_server::plc_directory::SubmitError;
use solarpds_store::{Account, Begun, Error, Seen, Store, account_password, random};
use solarpds_syntax::Handle;
use std::cell::Cell;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::slice;
use std::time::Duration;

/// The file with the keys, which is for the owner.
pub const FILE: &str = "account-keys.txt";

/// The setting that asks for an account, and the file that it is in.
pub const ASKS: &str = "new_account";
const SETTINGS: &str = "solarpds.txt";

/// What a store is called, which whatever belongs to one begins with.
const STORE: &str = "solar.db";

/// What it is called until all of it is there. It is not `solar.db.new`, which is a store that
/// `card.py put` did not bring to its end.
const HALF: &str = "new-store.db";

/// Where `card.py take` puts the store that it has taken.
const TAKEN: &str = "taken";

/// What the store calls what it keeps of an account until that is made: this, and the DID.
const MARK: &str = "first-account:";

/// And of a handle that was seen to lead to somebody: this, and the handle.
const SOMEBODYS: &str = "first-taken:";

/// How soon to try again, and how soon if the directory has said no, as it may for ever.
const SOON: Duration = Duration::from_secs(60);
const LATER: Duration = Duration::from_secs(600);

/// How often in a row nobody has to have been able to say whose a handle is, for it to be taken all
/// the same.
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
    /// It has its owner and its password.
    Set,
    /// The settings ask for it no more.
    Noted,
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
    /// What the last answer said, if that is that the clock is ahead.
    fn ahead(&self) -> Option<String>;
    /// `handle` is the one that it is done for.
    fn at(&self, step: Step, handle: &str);
    /// For the log. Never with a key or a password in it.
    fn say(&self, line: &str);
}

/// What came of it.
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    /// The account is made, and has its password.
    Made { did: String, handle: String },
    /// There was nothing to do, and this is why: the store has an account, or has had one.
    Nothing(String),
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
    /// Whether the account is there, and only something after it is not done.
    pub is_made: bool,
}

impl Wait {
    pub fn new(short: impl Into<String>, why: impl Into<String>) -> Wait {
        Wait {
            short: short.into(),
            why: why.into(),
            again: SOON,
            is_made: false,
        }
    }

    /// Of something that the card or the store did not do.
    fn card<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> Wait {
        move |error| {
            let why = format!("{what}: {error}");
            Wait::new(format!("no account yet: {why}"), why)
        }
    }

    /// The same once the account is there.
    fn made<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> Wait {
        move |error| {
            let why = format!("{what}: {error}");
            Wait {
                is_made: true,
                ..Wait::new(format!("account made, but {why}"), why)
            }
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
    /// How often in a row nobody could say whose the handle is.
    pub unknown: Cell<u32>,
}

/// A handle or a server's name as it is written everywhere, or that the setting `what` has none.
/// The DID will say it, so nothing may be in front of it or behind.
pub fn name(what: &str, text: &str) -> Result<String, String> {
    Handle::new(text)
        .map(|name| name.as_str().to_ascii_lowercase())
        .map_err(|_| format!("`{what}` is not a name like alice.example.com: {text:?}"))
}

/// What says that the card has a store or had one before, if anything does: the store, what `card.py
/// take` or a `put` that was cut short has left, what was beside a store that somebody deleted, or the
/// keys of an account. Somebody may still have that store or that account.
fn trace(card: &str) -> std::io::Result<Option<String>> {
    for one in fs::read_dir(card)? {
        let one = one?;
        let name = one.file_name().to_string_lossy().into_owned();
        // FAT does not tell `a` from `A`.
        let low = name.to_ascii_lowercase();
        let has_something = || Ok::<_, std::io::Error>(one.metadata()?.len() > 0);
        if low == TAKEN
            || low.starts_with(STORE) && low != STORE
            // Whoever has not written anything there yet has no store and no keys in it.
            || (low == STORE || low == FILE) && has_something()?
        {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

/// Makes an empty store on a card that has none, or an empty file in its place. It gets its name once
/// all of it is there, so that whoever finds the name finds a store. If something is there that says
/// that the card had one before, none is made, and this returns what that is: an old log would be
/// played into the new store, and a store that was only taken away is not to get a second DID.
pub fn make_store(card: &str) -> Result<Option<String>, String> {
    let said = |error: &dyn std::fmt::Display| format!("making a store: {error}");
    if let Some(found) = trace(card).map_err(|error| said(&error))? {
        return Ok(Some(found));
    }
    let new = format!("{card}/{HALF}");
    let log = format!("{new}-wal");
    for left in [&new, &log, &format!("{new}-journal"), &format!("{new}-shm")] {
        remove(left).map_err(|error| said(&error))?;
    }
    drop(Store::open(new.as_ref()).map_err(|error| said(&error))?);
    // What is in the log goes into the store when it is closed, if all is well.
    if fs::exists(&log).map_err(|error| said(&error))? {
        return Err("making a store: its log was not put into it".into());
    }
    fs::rename(&new, format!("{card}/{STORE}")).map_err(|error| said(&error))?;
    Ok(None)
}

/// Deletes a file, if there is one.
fn remove(path: &str) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Whether the store still keeps something for an account that the board makes, or has not finished.
/// Of a store that cannot be asked nothing is said.
pub fn is_under_way(path: &str) -> bool {
    Marks::at(path.as_ref())
        .and_then(|marks| marks.dids())
        .is_ok_and(|dids| !dids.is_empty())
}

/// If there are keys in the file on the card, whether they are of an account that the store has.
pub fn has_file(card: &str) -> Option<bool> {
    let text = fs::read(format!("{card}/{FILE}")).ok()?;
    if text.is_empty() {
        return None;
    }
    let account = Store::open_existing(format!("{card}/{STORE}").as_ref())
        .and_then(|store| store.account(did_in(&String::from_utf8_lossy(&text))));
    Some(account.is_ok_and(|account| account.is_some()))
}

/// The DID that such a file is about, or nothing.
fn did_in(text: &str) -> &str {
    let did = text.lines().find_map(|line| line.strip_prefix("DID: "));
    did.unwrap_or_default().trim()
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
        .ok_or_else(no_chance)
}

fn no_chance() -> Wait {
    Wait::new(
        "no account yet: no keys",
        "the chip gives no random numbers",
    )
}

/// What the store keeps of an account until that is made, for the file.
struct Kept {
    /// What the password is made of.
    password: [u8; 32],
    /// The recovery key.
    recovery: [u8; 32],
}

impl Kept {
    fn password(&self) -> String {
        let (bits, _) = self.password.split_first_chunk().unwrap_or((&[0; 13], &[]));
        account_password(bits)
    }

    /// The file about the account, as it has to be on the card.
    fn file(
        &self,
        handle: &str,
        did: &str,
        hostname: &str,
        directory: &str,
    ) -> Result<String, Wait> {
        let recovery = SigningKey::from_bytes(Curve::K256, &self.recovery);
        Ok(words(&Keys {
            handle,
            did,
            hostname,
            directory,
            password: &self.password(),
            recovery: &recovery.map_err(|_| is_damaged(did))?.to_multibase(),
        }))
    }
}

/// What the store keeps for this, in rows of its table for secrets.
struct Marks(Connection);

impl Marks {
    fn of(store: &Store) -> Result<Marks, rusqlite::Error> {
        Marks::at(store.path())
    }

    fn at(path: &Path) -> Result<Marks, rusqlite::Error> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let marks = Connection::open_with_flags(path, flags)?;
        marks.busy_timeout(Duration::from_secs(10))?;
        // As the store's own connections have it. But what is deleted here is written over.
        marks.pragma_update(None, "synchronous", "FULL")?;
        marks.pragma_update(None, "secure_delete", "ON")?;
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

    /// What is kept of this one.
    fn kept(&self, did: &str) -> Result<Option<Kept>, rusqlite::Error> {
        let value: Option<Vec<u8>> = self
            .0
            .query_row(
                "SELECT value FROM secret WHERE name = ?1 || ?2",
                [MARK, did],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.and_then(|value| {
            let (password, recovery) = value.split_first_chunk()?;
            Some(Kept {
                password: *password,
                recovery: recovery.try_into().ok()?,
            })
        }))
    }

    fn keep(&self, did: &str, kept: &Kept) -> Result<(), rusqlite::Error> {
        self.0
            .execute(
                "INSERT INTO secret (name, value) VALUES (?1 || ?2, ?3)",
                (MARK, did, [kept.password, kept.recovery].concat()),
            )
            .map(|_| ())
    }

    /// Whether this handle led to somebody, as far as was ever found out.
    fn was_somebodys(&self, handle: &str) -> Result<bool, rusqlite::Error> {
        self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM secret WHERE name = ?1 || ?2)",
            [SOMEBODYS, handle],
            |row| row.get(0),
        )
    }

    fn is_somebodys(&self, handle: &str, so: bool) -> Result<(), rusqlite::Error> {
        let change = match so {
            true => "INSERT OR IGNORE INTO secret (name, value) VALUES (?1 || ?2, x'')",
            false => "DELETE FROM secret WHERE name = ?1 || ?2",
        };
        self.0.execute(change, [SOMEBODYS, handle]).map(|_| ())
    }

    /// Lets go of all of it. The log has what was deleted until it is emptied. If somebody is just
    /// reading the store, the next start does that.
    fn clear(&self) -> Result<(), rusqlite::Error> {
        let gone = self.0.execute(
            "DELETE FROM secret WHERE name GLOB ?1 || '*' OR name GLOB ?2 || '*'",
            [MARK, SOMEBODYS],
        )?;
        if gone == 0 {
            return Ok(());
        }
        self.0.busy_timeout(Duration::from_secs(1))?;
        let empty = "PRAGMA wal_checkpoint(TRUNCATE)";
        self.0.query_row(empty, (), |_| Ok(())).ok();
        Ok(())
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

/// Of a file with keys that this store has not written.
fn is_in_the_way() -> Wait {
    Wait::new(
        "no account yet: take the old keys off the card",
        format!(
            "{FILE} on the card has the keys of another account, and is left as it is. Keep it \
             somewhere safe, and delete it from the card. The new account has a file of its own"
        ),
    )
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
            return self.go_on_with(&Going::of(begun)?);
        }
        if !is_new(store).map_err(&unread)? {
            return self.finish();
        }
        self.publish(&self.begin()?)
    }

    /// What there is to do where the settings ask for no account. The power may have gone just
    /// after the line was taken out. Nothing is published.
    pub fn rest(&self) -> Result<Done, Wait> {
        let begun = self.store.begun_accounts();
        let begun = begun.map_err(Wait::card("the store"))?;
        Ok(Done::Nothing(
            if let Some(Begun { handle, .. }) = begun.first() {
                format!(
                    "the account {handle} was begun, and is not made. `{ASKS} = {handle}` in {SETTINGS} \
                 has the board go on with it"
                )
            } else if is_new(self.store).map_err(Wait::card("the store"))? {
                String::new()
            } else {
                return self.finish();
            },
        ))
    }

    fn file(&self) -> String {
        format!("{}/{FILE}", self.card)
    }

    /// Not to be held while the network is asked: it takes memory on the chip, which that needs.
    fn marks(&self) -> Result<Marks, Wait> {
        Marks::of(self.store).map_err(Wait::card("the store"))
    }

    /// The DIDs that what is on the card may be about, and be this store's own.
    fn ours(&self) -> Result<Vec<String>, Wait> {
        self.marks()?.dids().map_err(Wait::card("the store"))
    }

    /// The text of the file, or nothing if there is none or it is empty.
    fn has_file(&self) -> Result<String, Wait> {
        match fs::read(self.file()) {
            Ok(text) => Ok(String::from_utf8_lossy(&text).into_owned()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(Wait::card(FILE)(error)),
        }
    }

    /// Whether the file may be written. One that this store has not written is somebody's keys.
    fn has_place(&self) -> Result<bool, Wait> {
        let text = self.has_file()?;
        if text.is_empty() {
            return Ok(true);
        }
        let did = did_in(&text);
        if !self.ours()?.iter().any(|one| one == did) {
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

    /// Sees that the handle leads to nobody, as other servers find out, or to `own`, if the owner
    /// has read the file already and made the record. If nobody can say so, it is taken after a
    /// while, as `solarpds create-account` does at once: some hosts never answer programs. But one
    /// that led to somebody stays theirs until it is clear that it leads to nobody, over every start.
    fn is_nobodys(&self, handle: &str, own: Option<&str>) -> Result<(), Wait> {
        let unkept = Wait::card::<rusqlite::Error>("the store");
        let was = self.marks()?.was_somebodys(handle).map_err(&unkept)?;
        let taken = |why| Wait::new(format!("{handle} is somebody's already"), why);
        let times = self.unknown.replace(0);
        match led(self.outside.names(), handle, self.hostname) {
            Led::Nowhere => {
                if was {
                    self.marks()?.is_somebodys(handle, false).map_err(&unkept)?;
                }
                Ok(())
            }
            Led::To(did, _) if Some(&*did) == own => Ok(()),
            Led::To(did, says) => {
                if !was {
                    self.marks()?.is_somebodys(handle, true).map_err(&unkept)?;
                }
                Err(taken(format!(
                    "{handle} leads to {did}: {says} says so. Write another one in {SETTINGS}, or \
                     see that this one leads to nobody"
                )))
            }
            Led::Unknown(why) if was => Err(taken(format!(
                "{handle} led to somebody when that could last be found out, and now it cannot: {why}"
            ))),
            Led::Unknown(why) => {
                self.unknown.set(times.saturating_add(1));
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

    /// Sees that the clock is right, by the last answer that had a date. Nothing is published by a
    /// clock that is ahead: no relay would take the account until the time of its first revision has
    /// come, and its server could not have it until then.
    fn is_in_time(&self) -> Result<(), Wait> {
        match self.outside.ahead() {
            Some(why) => Err(Wait::new("no account yet: the clock is ahead", why)),
            None => Ok(()),
        }
    }

    /// Makes the keys, and keeps them on the card and in the store.
    fn begin(&self) -> Result<Going, Wait> {
        let bad =
            |what: &'static str| move |why: String| Wait::new(format!("{what} is no name"), why);
        let handle = name(ASKS, self.handle).map_err(bad(ASKS))?;
        let hostname = name("hostname", self.hostname).map_err(bad("hostname"))?;
        if !self.has_place()? {
            return Err(is_in_the_way());
        }
        self.outside.at(Step::Names, &handle);
        self.leads_here()?;
        self.is_nobodys(&handle, None)?;
        loop {
            if let Some(begun) = self.begin_with(&handle, &hostname)? {
                return Ok(begun);
            }
        }
    }

    /// The same with the store's key for DIDs as it is now: nothing if there is a newer one.
    fn begin_with(&self, handle: &str, hostname: &str) -> Result<Option<Going>, Wait> {
        let (store, unkept) = (self.store, Wait::card::<Error>("the store"));
        let (secret, recovery) = new_key(Curve::K256)?;
        let (_, signing) = new_key(Curve::K256)?;
        let (kem, kem_key) = new_key(Curve::P256)?;
        let kept = Kept {
            password: random().map_err(|_| no_chance())?,
            recovery: secret,
        };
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
        // That answer had a date.
        self.is_in_time()?;
        self.outside.at(Step::Keys, handle);
        let begun = Begun {
            did,
            handle: handle.to_owned(),
            hostname: hostname.to_owned(),
            directory: self.directory.to_owned(),
            operation,
            signing,
            kem,
        };
        self.marks()?
            .keep(&begun.did, &kept)
            .map_err(Wait::card("the store"))?;
        self.write(&kept.file(&begun.handle, &begun.did, hostname, self.directory)?)?;
        self.outside.at(Step::Written, handle);
        match store.begin_account(&begun) {
            Ok(None) => {}
            Ok(Some(_)) => return Err(has_changed(&begun.did)),
            Err(Error::OldStoreKey) => return Ok(None),
            Err(error) => return Err(unkept(error)),
        }
        self.outside.at(Step::Begun, handle);
        Ok(Some(Going::of(begun)?))
    }

    /// Writes the file, which is on the card under its name and read back when this returns.
    fn write(&self, text: &str) -> Result<(), Wait> {
        let path = self.file();
        rewrite::put(&path, text)
            .and_then(|()| reads_as(&path, text))
            .map_err(Wait::card(FILE))
    }

    /// Sees that the file is on the card as it should be, and writes it again if it is not. Whoever
    /// took it away may not have kept it, and after this only that has the recovery key.
    fn has_its_file(&self, text: &str) -> Result<(), Wait> {
        let there = self.has_file()?;
        if there == text {
            return Ok(());
        }
        if !there.is_empty() && !self.ours()?.iter().any(|one| one == did_in(&there)) {
            return Err(is_in_the_way());
        }
        self.outside.say(&format!(
            "{FILE} is not on the card as it was, and is written again"
        ));
        self.write(text)
    }

    /// Goes on with one that was begun before, which may be public.
    fn go_on_with(&self, going: &Going) -> Result<Done, Wait> {
        let (begun, outside) = (&going.begun, self.outside);
        let did = &begun.did;
        let unkept = Wait::card("the store");
        let kept = self.marks()?.kept(did);
        let Some(kept) = kept.map_err(Wait::card("the store"))? else {
            // Its recovery key and its password are with whoever began it.
            return Err(Wait::new(
                "no account: one was begun on a computer",
                format!(
                    "{did} was begun for {} by `solarpds create-account`, which has to finish it, with \
                     the card in a computer",
                    begun.handle
                ),
            ));
        };
        if !begun.hostname.eq_ignore_ascii_case(self.hostname) || begun.directory != self.directory
        {
            return Err(Wait::new(
                format!("no account: it was begun for {}", begun.hostname),
                format!(
                    "{did} was begun for {} at https://{} and with the directory {}, and may be \
                     public. The settings say https://{} and {} now. Put back what they said, or \
                     see what `solarpds create-account` says with the card in a computer",
                    begun.handle, begun.hostname, begun.directory, self.hostname, self.directory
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
        // It is not public, so all that has to be so before it is has to be so now.
        if !begun.handle.eq_ignore_ascii_case(self.handle) {
            return Err(Wait::new(
                format!("no account: it was begun for {}", begun.handle),
                format!(
                    "{did} was begun for {0}, and {SETTINGS} says {1} now. The directory does not have \
                     it. `{ASKS} = {0}` goes on with it, and the handle can be changed afterwards, at \
                     https://{2}/account/settings. To begin anew with {1}, delete all that begins with \
                     {STORE} from the card, and {FILE}",
                    begun.handle, self.handle, begun.hostname
                ),
            ));
        }
        outside.at(Step::Names, &begun.handle);
        self.leads_here()?;
        self.is_nobodys(&begun.handle, Some(did))?;
        let text = kept.file(&begun.handle, did, &begun.hostname, &begun.directory)?;
        self.has_its_file(&text)?;
        outside.at(Step::Written, &begun.handle);
        if !self.store.send_begun_again(did).map_err(&unkept)? {
            return Err(has_changed(did));
        }
        self.publish(going)
    }

    /// Has the directory take the DID, and makes the account.
    fn publish(&self, going: &Going) -> Result<Done, Wait> {
        let (did, outside) = (&going.begun.did, self.outside);
        self.is_in_time()?;
        outside.at(Step::Publishing, &going.begun.handle);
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
        self.is_in_time()?;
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
        self.outside.at(Step::Kept, &begun.handle);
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

    /// Names the owner and sets the password of an account that was made here, and has the settings
    /// ask for it no more, if that is not done. What was done of it is not done again.
    fn finish(&self) -> Result<Done, Wait> {
        let (store, unkept) = (self.store, Wait::made::<Error>("the store"));
        let marks = Marks::of(store).map_err(Wait::made("the store"))?;
        let (mut made, mut kept) = (None, None);
        for did in marks.dids().map_err(Wait::made("the store"))? {
            if let Some(account) = store.account(&did).map_err(&unkept)? {
                kept = marks.kept(&did).map_err(Wait::made("the store"))?;
                made = Some(account);
            }
        }
        let (Some(account), Some(kept)) = (made, kept) else {
            // Keys may be left that were made for nobody in the end.
            marks.clear().map_err(Wait::made("the store"))?;
            return self.nothing().map(Done::Nothing).map_err(unkept);
        };
        let handle = account.handle.clone().unwrap_or_default();
        let is_alone = store.accounts_page(None, 2).map_err(&unkept)?.len() == 1;
        if is_alone && store.owner().map_err(&unkept)?.is_none() {
            store.set_owner(Some(&account)).map_err(&unkept)?;
        }
        if store
            .account_password_hash(&account)
            .map_err(&unkept)?
            .is_none()
        {
            store
                .set_account_password_to(&account, &kept.password(), false, self.outside.now())
                .map_err(&unkept)?;
        }
        // The last time that there is another copy of what is in it.
        let text = kept.file(&handle, &account.did, self.hostname, self.directory);
        text.and_then(|text| self.has_its_file(&text))
            .map_err(|wait| Wait {
                short: wait.short.replace("no account yet: ", "account made: "),
                is_made: true,
                ..wait
            })?;
        self.outside.at(Step::Set, &handle);
        // Before the marks go, by which the next start knows that this is still to do.
        self.note_in_settings(&handle, &account)
            .map_err(Wait::made(SETTINGS))?;
        for name in [FILE, SETTINGS] {
            rewrite::tidy(&format!("{}/{name}", self.card)).map_err(Wait::made(name))?;
        }
        self.outside.at(Step::Noted, &handle);
        marks.clear().map_err(Wait::made("the store"))?;
        if !handle.eq_ignore_ascii_case(self.hostname) {
            self.outside.say(&format!(
                "{handle} needs a DNS record of the type TXT, with the name _atproto.{handle} and \
                 the value did={}",
                account.did
            ));
        }
        Ok(Done::Made {
            did: account.did,
            handle,
        })
    }

    /// Why there is nothing to make.
    fn nothing(&self) -> Result<String, Error> {
        Ok(match &self.store.accounts_page(None, 2)?[..] {
            [] => "the store had an account before, which was deleted".to_owned(),
            [one] => {
                let name = one.handle.as_ref().unwrap_or(&one.did);
                format!("the store has an account already, {name}")
            }
            _ => "the store has accounts already".to_owned(),
        })
    }

    /// Puts a note into the settings in the place of the line that asked for the account, so that the
    /// same file asks for none on another card, or on this one without its store.
    fn note_in_settings(&self, handle: &str, account: &Account) -> Result<(), String> {
        let path = format!("{}/{SETTINGS}", self.card);
        let said = |error: std::io::Error| error.to_string();
        let text = match fs::read_to_string(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            read => read.map_err(said)?,
        };
        let note = format!(
            "The board has made the account {handle}, {}, and took out the line that asked for it.",
            account.did
        );
        let new = rewrite::with_note(&text, ASKS, &note)?;
        if new == text {
            return Ok(());
        }
        rewrite::put(&path, &new)
            .and_then(|()| reads_as(&path, &new))
            .map_err(said)
    }
}

/// Sees that a file on the card reads as this.
fn reads_as(path: &str, text: &str) -> std::io::Result<()> {
    if fs::read(path)? == text.as_bytes() {
        return Ok(());
    }
    Err(std::io::Error::other("the card gives back something else"))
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

/// The file. It is written before anything is public, so all of it has to be true then and
/// afterwards. `solarpds recover --key` takes it as it is, which it does with a text that has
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

1. First be sure that the screen has said: account made. If it has not, put
   the card back in the board and wait for that. If the screen is dark, press
   the button. Without a screen, open this address in a browser. It answers
   with your handle once the account is public:
   {directory}/{did}
2. COPY this file to your computer, to a place that only you can open. Keep a
   second copy somewhere else, on a stick or on paper.
3. DELETE this file from the card, and EMPTY THE TRASH while the card is still
   in the computer. Until then the file is still on the card.
4. Put the card back, and plug the board in. It does not need this file.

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
broken or stolen. If somebody else has changed the account with the keys on
the card, this key can undo it for 72 hours. How both are done:
https://github.com/atpota-to/solar-pds/blob/main/docs/moving.md#my-board-died

Nobody else has a copy of the recovery key. If you lose it while the board
still works, another can be put in its place. Do that before you need it:
https://github.com/atpota-to/solar-pds/blob/main/docs/moving.md#another-recovery-key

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
        /// What becomes of the record that says whose the handle is, at each time that the board sees
        /// whether the name leads there, which comes before.
        turns: RefCell<Vec<Option<Result<String, String>>>>,
        /// What the directory's answers say of the clock.
        ahead: RefCell<Option<String>>,
        /// Whether the file was on the card, with the DID in it, each time that one was sent.
        card: RefCell<String>,
        without_file: Cell<u32>,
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
                turns: RefCell::default(),
                ahead: RefCell::default(),
                card: RefCell::default(),
                without_file: Cell::new(0),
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
            if !self.turns.borrow().is_empty() {
                let text = self.turns.borrow_mut().remove(0);
                self.texts.borrow_mut().clear();
                let text = text.map(|text| (format!("_atproto.{ALICE}"), text));
                self.texts.borrow_mut().extend(text);
            }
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
            let file = fs::read_to_string(format!("{}/{FILE}", self.card.borrow()));
            let is_there =
                file.is_ok_and(|text| did_in(&text) == did && text.contains("\nrecovery key: z"));
            self.without_file
                .set(self.without_file.get() + u32::from(!is_there));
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
        fn ahead(&self) -> Option<String> {
            self.ahead.borrow().clone()
        }
        fn at(&self, step: Step, handle: &str) {
            assert!(name("", handle).is_ok(), "{step:?} for {handle:?}");
            self.counts();
            self.told.borrow_mut().push(format!("{step:?}"));
        }
        fn say(&self, line: &str) {
            self.told.borrow_mut().push(line.to_owned());
        }
    }

    /// A card with settings, and with a store once it was started.
    struct Card {
        folder: String,
        world: World,
    }

    /// The settings around the line that asks for an account.
    const BEFORE: &str = "# my board\r\nssid = Home\r\npassword = a = b # c\r\n";
    const AFTER: &str = "# who reads it\r\nrelays = relay.example.com";

    impl Card {
        /// One without a store.
        fn empty(name: &str) -> Card {
            let id = std::process::id();
            let folder = std::env::temp_dir().join(format!("solarpds-first-{id}-{name}"));
            fs::remove_dir_all(&folder).ok();
            fs::create_dir(&folder).unwrap();
            let folder = folder.to_str().unwrap().to_owned();
            let world = World::new();
            world.card.replace(folder.clone());
            let card = Card { folder, world };
            card.asks_for(ALICE);
            card
        }

        fn new(name: &str) -> Card {
            let card = Card::empty(name);
            assert_eq!(make_store(&card.folder), Ok(None));
            card
        }

        fn path(&self, name: &str) -> String {
            format!("{}/{name}", self.folder)
        }

        fn store(&self) -> Store {
            Store::open_existing(Path::new(&self.path("solar.db"))).unwrap()
        }

        fn asks_for(&self, handle: &str) {
            let text = format!("{BEFORE}new_account = {handle}\r\n{AFTER}");
            fs::write(self.path(SETTINGS), text).unwrap();
        }

        /// What `serve.rs` does at a start that tries so many times. Returns what came of it last, or
        /// nothing if the power went.
        fn start_at(&self, hostname: &str, turns: u32) -> Option<Result<Done, Wait>> {
            let run = || {
                let settings = crate::settings::Settings::read(&self.path(SETTINGS)).unwrap();
                let asked = settings.get(ASKS);
                if let Some(Wait { why, .. }) = (asked.is_some() && self.has_no_store())
                    .then(|| make_store(&self.folder).unwrap())
                    .flatten()
                    .map(|found| Wait::new("", found))
                {
                    return Ok(Done::Nothing(format!("no store, but {why}")));
                }
                let store = self.store();
                let first = First {
                    card: &self.folder,
                    store: &store,
                    handle: asked.unwrap_or_default(),
                    hostname,
                    directory: DIRECTORY,
                    outside: &self.world,
                    unknown: Cell::new(0),
                };
                let turn = || match asked {
                    Some(_) => first.turn(),
                    None if is_under_way(&self.path("solar.db")) => first.rest(),
                    None => Ok(Done::Nothing("nobody asks".into())),
                };
                let mut last = turn();
                for _ in 1..turns {
                    if last.is_ok() {
                        break;
                    }
                    last = turn();
                }
                last
            };
            match catch_unwind(AssertUnwindSafe(run)) {
                Ok(last) => Some(last),
                Err(what) if what.is::<Cut>() => None,
                Err(what) => resume_unwind(what),
            }
        }

        fn has_no_store(&self) -> bool {
            fs::metadata(self.path("solar.db")).map_or(true, |about| about.len() == 0)
        }

        /// The same with this handle in the settings.
        fn start_as(&self, handle: &str, hostname: &str, turns: u32) -> Option<Result<Done, Wait>> {
            self.asks_for(handle);
            self.start_at(hostname, turns)
        }

        fn start(&self) -> Result<Done, Wait> {
            self.start_at(HOSTNAME, 1).unwrap()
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
            assert_eq!(
                self.world.without_file.get(),
                0,
                "{what}: sent without the file"
            );
            // The settings ask for no account any more, say which one there is, and are else as
            // they were.
            let text = fs::read_to_string(self.path(SETTINGS)).unwrap();
            let note = text
                .strip_prefix(BEFORE)
                .and_then(|rest| rest.strip_suffix(AFTER))
                .unwrap_or_else(|| panic!("{what}: {text}"));
            assert!(
                note.starts_with("# ") && note.ends_with(".\r\n"),
                "{what}: {note}"
            );
            let handle = account.handle.as_deref().unwrap();
            assert!(
                note.contains(handle) && note.contains(&account.did),
                "{what}: {note}"
            );
            // The recovery key is in the file and nowhere else.
            for name in ["solar.db", "solar.db-wal"] {
                let has = fs::read(self.path(name)).unwrap_or_default();
                let found = has.windows(32).any(|some| some == own.to_bytes());
                assert!(!found, "{what}: the recovery key is in {name}");
            }
            for name in [FILE, SETTINGS] {
                assert!(
                    !Path::new(&self.path(&format!("{name}.new"))).exists(),
                    "{what}"
                );
            }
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

    /// That nothing was to do, and why.
    fn nothing(what: Result<Done, Wait>) -> String {
        match what.unwrap() {
            Done::Nothing(why) => why,
            made => panic!("{made:?}"),
        }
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
            [
                "Names",
                "Keys",
                "Written",
                "Begun",
                "Publishing",
                "Kept",
                "Set",
                "Noted"
            ]
        );
        // Nothing asks for another, and if a person writes the line again, nothing comes of it.
        let asked = card.world.asked.get();
        assert_eq!(nothing(card.start()), "nobody asks");
        for handle in [ALICE, "bob.example.com", "no handle"] {
            let last = card.start_as(handle, "other.example.com", 1).unwrap();
            assert_eq!(
                nothing(last),
                "the store has an account already, alice.example.com"
            );
        }
        assert_eq!(card.world.asked.get(), asked);
        assert_eq!(card.world.has.borrow().len(), 1);
    }

    /// A DID is for good. Whatever of an earlier store is on a card, and whichever old settings are
    /// put on it, no second one comes of it unless a person deletes all of that.
    #[test]
    fn no_second_did_comes_of_what_is_left_of_a_store() {
        let card = Card::new("traces");
        card.start().unwrap();
        // What `card.py take` leaves, but with the settings as they were at first.
        fs::create_dir(card.path("taken")).unwrap();
        let whole = card.path("taken/solar.db");
        fs::rename(card.path("solar.db"), &whole).unwrap();
        for left in ["solar.db-wal", "solar.db-shm", "solar.db.spare"] {
            fs::remove_file(card.path(left)).ok();
        }
        let refuses = |found: &str| {
            let why = nothing(card.start_as(ALICE, HOSTNAME, 2).unwrap());
            assert_eq!(why, format!("no store, but {found}"));
            assert!(!Path::new(&card.path("solar.db")).exists(), "{found}");
            assert_eq!(card.world.has.borrow().len(), 1, "{found}");
        };
        let keys = card.file().unwrap();
        fs::remove_file(card.path(FILE)).unwrap();
        refuses("taken");
        fs::remove_dir_all(card.path("taken")).unwrap();
        fs::write(card.path(FILE), &keys).unwrap();
        refuses(FILE);
        // As FAT may give the name back.
        fs::rename(card.path(FILE), card.path("ACCOUNT-KEYS.TXT")).unwrap();
        refuses("ACCOUNT-KEYS.TXT");
        fs::remove_file(card.path("ACCOUNT-KEYS.TXT")).unwrap();
        // A log that would be played into a new store, a store that `put` was copying, pictures, and
        // what a person called an old one.
        for left in [
            "solar.db-wal",
            "solar.db-journal",
            "solar.db-shm",
            "solar.db.new",
            "solar.db.spare",
            "SOLAR.DB.OLD",
        ] {
            fs::write(card.path(left), "").unwrap();
            refuses(left);
            fs::remove_file(card.path(left)).unwrap();
        }
        fs::create_dir(card.path("solar.db.blobs")).unwrap();
        refuses("solar.db.blobs");
        fs::remove_dir(card.path("solar.db.blobs")).unwrap();
        // With all of it gone and the line there, a person has asked for another. What the board writes
        // without a store, or an editor beside the settings, says nothing of one.
        fs::write(card.path(FILE), "").unwrap();
        for other in ["wifi.last", "solarpds.txt.new", "solarpds.txt~"] {
            fs::write(card.path(other), "x").unwrap();
        }
        card.start_as(ALICE, HOSTNAME, 1).unwrap().unwrap();
        assert_eq!(card.world.has.borrow().len(), 2);
    }

    #[test]
    fn nothing_is_made_where_an_account_was() {
        let card = Card::new("was");
        let key = SigningKey::from_bytes(Curve::K256, &[0x17; 32]).unwrap();
        let store = card.store();
        store.create_account(SOMEBODY, &key, DATE).unwrap();
        let why = format!("the store has an account already, {SOMEBODY}");
        assert_eq!(nothing(card.start()), why);
        let account = store.account(SOMEBODY).unwrap().unwrap();
        assert_eq!(store.account_password_hash(&account).unwrap(), None);
        store.deactivate(SOMEBODY, DATE + 1).unwrap();
        let before = store.before(SOMEBODY).unwrap();
        store.delete_account(&before, false, DATE + 2).unwrap();
        store.clear_deleted().unwrap();
        assert!(store.account_dids().unwrap().is_empty());
        let why = "the store had an account before, which was deleted";
        assert_eq!(nothing(card.start()), why);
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

    /// Nobody knows only counts in a row, and a handle that was seen to be somebody's is theirs until
    /// it is clear that it is nobody's.
    #[test]
    fn a_handle_that_was_somebodys_is_not_taken_while_nobody_can_say() {
        let card = Card::new("taken");
        let record = format!("_atproto.{ALICE}");
        let is = |text: Option<Result<String, String>>| {
            let mut texts = card.world.texts.borrow_mut();
            texts.clear();
            texts.extend(text.map(|text| (record.clone(), text)));
        };
        let (theirs, unknown) = (
            || Some(Ok(format!("did={SOMEBODY}"))),
            || Some(Err("no answer".to_owned())),
        );
        let marks = || Marks::of(&card.store()).unwrap();
        // Twice nobody knows, then it is somebody's, then again nobody knows, over many starts.
        is(unknown());
        card.start_as(ALICE, HOSTNAME, 2).unwrap().unwrap_err();
        is(theirs());
        let taken = "alice.example.com is somebody's already";
        assert_eq!(short(card.start()), taken);
        is(unknown());
        for turns in [1, 9, 9] {
            let wait = card.start_as(ALICE, HOSTNAME, turns).unwrap();
            assert_eq!(short(wait), taken);
        }
        assert!(card.file().is_none());
        assert!(marks().was_somebodys(ALICE).unwrap());
        // Another handle is not held up by that.
        let other = card.start_as("bob.example.com", HOSTNAME, 1).unwrap();
        other.unwrap();
        assert!(!marks().was_somebodys(ALICE).unwrap());

        // Within one start as well, and what is clear in between has it count from the beginning. The
        // directory is down, so that a handle that is taken stops there.
        let down = "the directory does not answer";
        let unsure = "whose is alice.example.com? nobody says";
        for (turns, last) in [
            (vec![unknown(), unknown(), unknown()], down),
            (vec![unknown(), unknown(), None], down),
            (vec![unknown(), unknown(), None, unknown()], unsure),
            (
                vec![unknown(), unknown(), None, unknown(), unknown()],
                unsure,
            ),
            (
                vec![unknown(), theirs(), unknown(), unknown(), unknown()],
                taken,
            ),
            (vec![theirs(), None, unknown()], unsure),
        ] {
            let card = Card::new("turns");
            card.world.directory.set(Directory::Down);
            let count = u32::try_from(turns.len()).unwrap();
            card.world.turns.replace(turns);
            assert_eq!(short(card.start_at(HOSTNAME, count).unwrap()), last);
        }

        // Once it is clear that it is nobody's, it is.
        let card = Card::new("free");
        let is = |text: Option<Result<String, String>>| {
            let mut texts = card.world.texts.borrow_mut();
            texts.clear();
            texts.extend(text.map(|text| (record.clone(), text)));
        };
        is(theirs());
        card.start().unwrap_err();
        is(None);
        card.start().unwrap();
        card.is_right("free by then");
    }

    /// Between what was begun and the operation being sent the world may have changed.
    #[test]
    fn nothing_is_sent_for_a_handle_that_became_somebodys() {
        let card = Card::new("became");
        card.world.directory.set(Directory::LosesTheQuestion);
        card.start().unwrap_err();
        let sent = card.world.sent.get();
        card.world.directory.set(Directory::Takes);
        let record = format!("_atproto.{ALICE}");
        let says = |did: &str| {
            let text = Ok(format!("did={did}"));
            card.world.texts.borrow_mut().insert(record.clone(), text);
        };
        says(SOMEBODY);
        assert_eq!(
            short(card.start()),
            "alice.example.com is somebody's already"
        );
        assert_eq!(card.world.sent.get(), sent);
        // The owner may have read the file already, and made the record that it asks for.
        says(&card.says("DID"));
        card.start().unwrap();
        card.is_right("with its own record");
    }

    #[test]
    fn nothing_is_sent_while_the_clock_is_ahead() {
        let card = Card::new("clock");
        card.world.ahead.replace(Some("9 minutes".into()));
        let ahead = "no account yet: the clock is ahead";
        assert_eq!(short(card.start()), ahead);
        assert!(card.file().is_none());
        // It is found out after it was begun.
        card.world.ahead.replace(None);
        card.world.directory.set(Directory::LosesTheQuestion);
        card.start().unwrap_err();
        let sent = card.world.sent.get();
        card.world.ahead.replace(Some("9 minutes".into()));
        card.world.directory.set(Directory::Takes);
        assert_eq!(short(card.start()), ahead);
        assert_eq!(card.world.sent.get(), sent);
        assert!(card.world.has.borrow().is_empty());
        card.world.ahead.replace(None);
        card.start().unwrap();
        card.is_right("with the clock right");
    }

    #[test]
    fn what_was_begun_by_the_command_is_left_to_it() {
        let card = Card::new("command");
        card.world.directory.set(Directory::LosesTheQuestion);
        card.start().unwrap_err();
        let sent = card.world.sent.get();
        card.world.directory.set(Directory::Takes);
        // As the command begins one: without what this keeps.
        Marks::of(&card.store()).unwrap().clear().unwrap();
        let wait = card.start().unwrap_err();
        assert_eq!(wait.short, "no account: one was begun on a computer");
        assert!(wait.why.contains("solarpds create-account"), "{}", wait.why);
        assert_eq!(card.world.sent.get(), sent);
    }

    #[test]
    fn a_file_with_the_keys_of_another_is_left_alone() {
        let card = Card::new("file");
        let blocked = "no account yet: take the old keys off the card";
        for text in ["mine", &format!("DID: {SOMEBODY}\nrecovery key: z3v")] {
            fs::write(card.path(FILE), text).unwrap();
            assert_eq!(short(card.start()), blocked);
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
        assert_eq!(short(card.start()), blocked);
        assert_eq!(card.file(), text);
        card.world.has.borrow_mut().clear();
        // One that is empty is nobody's, and what is left of a file that was being written neither.
        fs::write(card.path(FILE), "").unwrap();
        fs::write(card.path(&format!("{FILE}.new")), "DID: half of").unwrap();
        card.start().unwrap();
        card.is_right("with the file away");
    }

    /// The file is the only place that the recovery key stays in. Whoever deletes it before the
    /// account is made has it written again, however far that was.
    #[test]
    fn the_file_is_written_again_until_the_account_is_made() {
        let card = Card::new("moved");
        card.world.directory.set(Directory::LosesTheQuestion);
        assert_eq!(short(card.start()), "the directory does not answer");
        let text = card.file().unwrap();
        fs::remove_file(card.path(FILE)).unwrap();
        // While nothing can be sent it is not there. It is before anything is.
        card.world.directory.set(Directory::Down);
        card.start().unwrap_err();
        assert!(card.file().is_none());
        card.world.directory.set(Directory::Takes);
        // The keys of another are still left alone, and then nothing is sent either.
        fs::write(card.path(FILE), "mine").unwrap();
        let (sent, wait) = (card.world.sent.get(), card.start().unwrap_err());
        assert_eq!(wait.short, "no account yet: take the old keys off the card");
        assert_eq!((card.world.sent.get(), wait.is_made), (sent, false));
        fs::write(card.path(FILE), "").unwrap();
        card.start().unwrap();
        assert_eq!(card.file().unwrap(), text);
        card.is_right("with the file written again");

        // The DID is public by the time that it is deleted.
        let card = Card::new("moved-later");
        card.world.directory.set(Directory::LosesItsAnswer);
        card.world.cut.set(Some(12));
        for cut in 1..99 {
            card.world.cut.set(Some(card.world.asked.get() + cut));
            assert_eq!(card.start_at(HOSTNAME, 1), None);
            if !card.world.has.borrow().is_empty() {
                break;
            }
        }
        card.world.cut.set(None);
        let text = card.file().unwrap();
        fs::write(card.path(FILE), "mine").unwrap();
        let wait = card.start().unwrap_err();
        assert_eq!(wait.short, "account made: take the old keys off the card");
        assert!(wait.is_made);
        fs::remove_file(card.path(FILE)).unwrap();
        card.start().unwrap();
        assert_eq!(card.file().unwrap(), text);
        card.is_right("with the file written again at the end");
    }

    #[test]
    fn what_is_wrong_after_the_account_is_made_is_not_said_to_hold_it_up() {
        let card = Card::new("after");
        // The settings cannot be written: there is a folder where the new ones would be.
        let new = card.path(&format!("{SETTINGS}.new"));
        fs::create_dir(&new).unwrap();
        let wait = card.start().unwrap_err();
        assert!(wait.is_made, "{wait:?}");
        assert!(
            wait.short.starts_with("account made, but solarpds.txt: "),
            "{wait:?}"
        );
        assert!(is_under_way(&card.path("solar.db")));
        fs::remove_dir(&new).unwrap();
        card.start().unwrap();
        card.is_right("with the settings written");
        assert!(!is_under_way(&card.path("solar.db")));
        // The line is gone already, and the store does not know it yet: the power went just then.
        let card = (1..99)
            .map(|cut| {
                let card = Card::new("between");
                card.world.cut.set(Some(cut));
                assert_eq!(card.start_at(HOSTNAME, 1), None);
                card
            })
            .find(|card| card.world.told.borrow().iter().any(|step| step == "Set"))
            .unwrap();
        let text = fs::read_to_string(card.path(SETTINGS)).unwrap();
        assert!(!text.contains(ASKS), "{text}");
        assert!(is_under_way(&card.path("solar.db")));
        // The new file had its name already, and the old name of it was not gone yet.
        fs::write(card.path(&format!("{SETTINGS}.new")), "").unwrap();
        card.world.cut.set(None);
        card.start().unwrap();
        card.is_right("finished without the line");
    }

    /// The server has the store open meanwhile, so its log stays. What was in there has to be gone too.
    #[test]
    fn the_store_forgets_the_recovery_key() {
        let card = Card::new("forgets");
        let server = card.store();
        let has = |name: &str, key: &[u8]| {
            let all = fs::read(card.path(name)).unwrap();
            all.windows(key.len()).any(|some| some == key)
        };
        card.world.directory.set(Directory::LosesTheQuestion);
        card.start().unwrap_err();
        let key = SigningKey::from_multibase(&card.says("recovery key")).unwrap();
        assert!(has("solar.db-wal", &key.to_bytes()));
        card.world.directory.set(Directory::Takes);
        card.start().unwrap();
        for name in ["solar.db", "solar.db-wal"] {
            assert!(!has(name, &key.to_bytes()), "{name}");
        }
        assert!(server.owner().unwrap().is_some());
    }

    #[test]
    fn a_file_that_is_still_on_the_card_is_known_for_what_it_is() {
        let card = Card::new("still");
        let has = || has_file(&card.folder);
        assert_eq!(has(), None);
        card.start().unwrap();
        assert_eq!(has(), Some(true));
        fs::write(card.path(FILE), format!("DID: {SOMEBODY}\r\n")).unwrap();
        assert_eq!(has(), Some(false));
        fs::write(card.path(FILE), "").unwrap();
        assert_eq!(has(), None);
    }

    #[test]
    fn what_was_begun_waits_for_the_line_if_a_person_took_it_out() {
        let card = Card::new("unasked");
        card.world.directory.set(Directory::LosesTheQuestion);
        card.start().unwrap_err();
        card.world.directory.set(Directory::Takes);
        let (sent, text) = (card.world.sent.get(), card.file());
        fs::write(card.path(SETTINGS), format!("{BEFORE}{AFTER}")).unwrap();
        let why = nothing(card.start());
        assert!(why.contains("`new_account = alice.example.com`"), "{why}");
        assert_eq!((card.world.sent.get(), card.file()), (sent, text.clone()));
        // What a cut can leave beside the file on a card without a journal has the same keys, and goes.
        fs::write(card.path(&format!("{FILE}.new")), text.unwrap()).unwrap();
        card.start_as(ALICE, HOSTNAME, 1).unwrap().unwrap();
        card.is_right("with the line again");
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
            for first in 1..99 {
                let card = Card::new("cut");
                card.world.directory.set(directory);
                card.world.cut.set(Some(first));
                if card.start_at(HOSTNAME, 1).is_some() {
                    break;
                }
                let second = card.world.asked.get() + 1 + first % 7;
                card.world.cut.set(Some(second));
                card.world.hidden.set(0);
                // By then it may be there to be seen, or not yet.
                cuts += 1 + u32::from(card.start_at(HOSTNAME, 1).is_none());
                card.world.cut.set(None);
                // It is the same that was begun, if one was.
                let begun = card.store().begun_accounts().unwrap().pop();
                taken += u32::from(!card.world.has.borrow().is_empty());
                card.world.directory.set(Directory::Takes);
                card.start_at(HOSTNAME, 2).unwrap().unwrap();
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
        // Nor for another handle than the settings ask for now, and the log says how to go on.
        let wait = card.start_as("bob.example.com", HOSTNAME, 2).unwrap();
        let wait = wait.unwrap_err();
        assert_eq!(wait.short, "no account: it was begun for alice.example.com");
        assert!(
            wait.why.contains("`new_account = alice.example.com`"),
            "{}",
            wait.why
        );
        assert!(wait.why.contains("begins with solar.db"), "{}", wait.why);
        card.asks_for(ALICE);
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
        for later in 1..99 {
            let asked = card.world.asked.get();
            card.world.cut.set(Some(asked + later));
            card.start_at(HOSTNAME, 1);
            if !card.world.has.borrow().is_empty() {
                break;
            }
        }
        (card.world.cut.set(None), card.world.hidden.set(0));
        assert_eq!(card.store().begun_accounts().unwrap().len(), 1);
        *card.world.here.borrow_mut() = Err("nobody is there".into());
        let sent = card.world.sent.get();
        // And whatever handle the settings ask for by now.
        card.asks_for("bob.example.com");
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
    fn no_store_is_made_over_one_that_is_there() {
        let card = Card::new("there");
        card.start().unwrap();
        for left in [FILE, "solar.db-wal", "solar.db-shm", "solar.db.spare"] {
            fs::remove_file(card.path(left)).ok();
        }
        assert_eq!(make_store(&card.folder), Ok(Some("solar.db".to_owned())));
        assert_eq!(card.store().accounts_page(None, 2).unwrap().len(), 1);
    }

    #[test]
    fn a_store_that_was_half_made_is_made_again() {
        let card = Card::empty("store");
        for left in ["", "-wal", "-shm", "-journal"] {
            fs::write(card.path(&format!("{HALF}{left}")), "noise").unwrap();
        }
        // So is one of which there is only the name, as a cut can leave it on a card that has no
        // journal.
        fs::write(card.path("solar.db"), "").unwrap();
        assert_eq!(make_store(&card.folder), Ok(None));
        assert!(is_new(&card.store()).unwrap());
        let mut names: Vec<_> = fs::read_dir(&card.folder)
            .unwrap()
            .map(|one| one.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["solar.db", "solarpds.txt"]);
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
