//! The doors that an account moves through over the network, when a tool of others does the
//! work and the server that runs answers it: `let-in` for one that comes here (`in`), and
//! `let-out` for one that goes (`out`).
//!
//! Both do the same with a door, which is a row in the store: this opens it, changes what is
//! said of it, shows it and closes it. Neither command has anything to do with a running
//! server but through the store. What each asks before it opens one, and what it has the owner
//! copy into a tool, is its own.
//!
//! On a door that is open, each changes what it is given and leaves the rest as it was. So a
//! recovery key that was given once is not lost by a later run that says nothing of keys, and
//! taking back what was allowed is closing the door and opening another.

mod r#in;
mod out;

pub use r#in::let_in;
pub use out::let_out;
pub(crate) use out::{goes_along, host_of, server_given};
pub(crate) use solarpds_server::identity::is_below;

use crate::moving::{handle_free, typed, writes_open};
use crate::settling::{halted, settling, taken_back};
use crate::{ToEnd, USAGE, creating, now_micros, open, open_to_end};
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{PDS_KIND, PDS_SERVICE, Service, State};
use solarpds_server::identity::{Halt, Present, SPACES_METHOD, same_address};
use solarpds_store::{DOOR_BYTES, Door, Error, MAX_DOOR_HOURS, Maker, Store, Terms};
use solarpds_syntax::{Did, Handle};

/// Gives what follows a flag.
type Next<'a, 'f> = &'f mut dyn FnMut() -> Result<&'a str, String>;

/// What both commands are told.
#[derive(Default)]
struct Told<'a> {
    /// What is no flag: the path of the store, and whose account it is.
    plain: Vec<&'a str>,
    /// The address of the PLC directory.
    directory: Option<&'a str>,
    /// The handle that the account is to have.
    handle: Option<&'a str>,
    /// For how many hours the door is open, if that is said.
    hours: Option<u32>,
    /// Whether the account may move without the blobs that are missing.
    leave_missing_blobs: bool,
    /// Whether the door gets a new pass.
    new_pass: bool,
    /// Whether it is to be closed.
    close: bool,
}

impl<'a> Told<'a> {
    /// Takes one argument, and with `value` what follows it. Gives it back if it is a flag
    /// of only one of the two.
    fn take(&mut self, arg: &'a str, value: Next<'a, '_>) -> Result<Option<&'a str>, String> {
        match arg {
            "--plc" => self.directory = Some(value()?),
            "--handle" => {
                let handle = value()?;
                Handle::new(handle).map_err(|_| format!("{handle:?} is not a handle"))?;
                self.handle = Some(handle);
            }
            "--hours" => {
                let hours = value()?.parse().ok();
                self.hours = hours.filter(|hours| (1..=MAX_DOOR_HOURS).contains(hours));
                if self.hours.is_none() {
                    return Err(format!(
                        "--hours is given how long the door is open: {MAX_DOOR_HOURS} at most"
                    ));
                }
            }
            "--leave-missing-blobs" => self.leave_missing_blobs = true,
            "--new-pass" => self.new_pass = true,
            "--close" => self.close = true,
            flag if flag.starts_with("--") => return Ok(Some(flag)),
            plain => self.plain.push(plain),
        }
        Ok(None)
    }

    /// Whether anything is said of the door but where the directory is.
    fn says_more(&self) -> bool {
        self.handle.is_some() || self.hours.is_some() || self.leave_missing_blobs || self.new_pass
    }

    /// What was said of the door before, if it is open, with what is said now that both
    /// commands have.
    fn terms(&self, found: &Found<'_>) -> Terms {
        let mut terms = match found.door {
            Some(door) => door.terms.clone(),
            None => Terms {
                to: None,
                handle: None,
                directory: String::new(),
                recovery_keys: Vec::new(),
                drop_keys: Vec::new(),
                leave_missing_blobs: false,
                replace_posts: false,
                most: DOOR_BYTES,
            },
        };
        terms.directory.clone_from(&found.now.directory);
        terms.leave_missing_blobs |= self.leave_missing_blobs;
        if let Some(handle) = self.handle {
            terms.handle = Some(handle.to_owned());
        }
        terms
    }

    /// The store, and the DID that is meant.
    fn whose(&self) -> Result<Whose<'a>, String> {
        let [path, who] = self.plain.as_slice() else {
            return Err(USAGE.into());
        };
        // What came through a door may have filled the disk.
        let store = if self.close {
            open_to_end(path)?
        } else {
            ToEnd(open(path, false)?)
        };
        let did = if Did::new(who).is_ok() {
            (*who).to_owned()
        } else {
            Handle::new(who).map_err(|_| format!("{who:?} is neither a DID nor a handle"))?;
            match store.account_by_handle(who).map_err(|e| e.to_string())? {
                Some(account) => account.did,
                None => creating::did_of(who)?,
            }
        };
        Ok(Whose { path, store, did })
    }
}

/// Reads all arguments. `other` takes those that only one of the two commands has, and says
/// whether it knew it.
fn read<'a>(
    args: &'a [String],
    other: &mut dyn FnMut(&'a str, Next<'a, '_>) -> Result<bool, String>,
) -> Result<Told<'a>, String> {
    let mut told = Told::default();
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().ok_or_else(|| format!("{arg} needs a value"));
        if let Some(flag) = told.take(arg, &mut value)?
            && !other(flag, &mut value)?
        {
            return Err(USAGE.into());
        }
    }
    Ok(told)
}

/// A rotation key that was given to a flag.
pub(crate) fn key_given(flag: &str, key: &str) -> Result<String, String> {
    PublicKey::from_did_key(key).map_err(|_| format!("{flag}: {key:?} is not a did:key"))?;
    Ok(key.to_owned())
}

/// Whose door it is, and where.
struct Whose<'a> {
    /// The path of the store.
    path: &'a str,
    /// The store.
    store: ToEnd,
    /// The DID.
    did: String,
}

/// What there is of a DID, here and at the directory.
struct Found<'a> {
    /// All of it.
    now: &'a Present,
    /// The door that is open, if one is.
    door: Option<&'a Door>,
    /// What the last operation makes of the DID, or its document.
    state: &'a State,
    /// The pass, once a door is open that has a new one.
    pass: Option<String>,
}

/// What the document of a `did:web` says, put as operations put it.
fn by_document(now: &Present) -> State {
    let (chain, handle) = (&now.seen.chain, now.seen.handle.as_ref());
    let key = chain
        .signing_key()
        .map(|key| ("atproto".into(), key.into()));
    let server = chain.server().map(|server| Service {
        kind: PDS_KIND.into(),
        endpoint: server.into(),
    });
    State {
        rotation_keys: Vec::new(),
        verification_methods: key.into_iter().collect(),
        also_known_as: handle
            .iter()
            .map(|handle| format!("at://{handle}"))
            .collect(),
        services: server
            .map(|it| (PDS_SERVICE.into(), it))
            .into_iter()
            .collect(),
    }
}

impl<'a> Found<'a> {
    /// That of a DID that has not been ended. `document` is what [`by_document`] makes of it.
    fn of(now: &'a Present, document: &'a State, store: &Store) -> Result<Found<'a>, String> {
        let time = store.latest_time(now_micros()?);
        let time = time.map_err(|e| e.to_string())?;
        let is_web = now.state.is_none() && !now.is_ended();
        let state = now.state.as_ref().or(is_web.then_some(document));
        Ok(Found {
            now,
            door: now.before.door.as_deref().filter(|door| door.is_open(time)),
            state: state.ok_or_else(|| format!("{} has been tombstoned", now.before.did))?,
            pass: None,
        })
    }
}

/// The most rotation keys that a DID has.
pub(crate) const MOST_KEYS: usize = 5;

impl Whose<'_> {
    /// One of the two commands with the store and the DID, as it is typed.
    fn command(&self, name: &str) -> String {
        format!("solarpds {name} {} {}", typed(self.path), self.did)
    }

    /// Opens the door, or changes what is said of the one that is open, and says until when
    /// it is there and what its pass is. `terms` looks at what there is, and says what the
    /// door is for or why there is to be none. `more` says what follows.
    fn open(
        &self,
        told: &Told<'_>,
        terms: &dyn Fn(&Found<'_>) -> Result<Terms, String>,
        more: &dyn Fn(&Found<'_>, &Terms) -> Result<(), String>,
    ) -> Result<(), String> {
        writes_open(&self.store, self.path)?;
        handle_free(&self.store, told.handle, &self.did)?;
        let settling = settling(&self.store, told.directory);
        let halted = |why| halted(&self.did, why);
        // What was on its way may have landed since. If not, the store says for which one a
        // door can be opened.
        let before = self.store.before(&self.did).map_err(|e| e.to_string())?;
        if before.operation.is_some() {
            match settling.ready(&self.did) {
                Ok(_) | Err(Halt::Store(Error::OnItsWay(Maker::LetOut))) => {}
                Err(why) => return Err(halted(why)),
            }
        }
        let mut opened = None;
        let now = settling.acting(&self.did, &mut |now| {
            let document = by_document(now);
            let found = Found::of(now, &document, &self.store).map_err(Halt::Unfit)?;
            let asked = &now.directory;
            let is_other = |it| now.state.is_some() && !same_address(it, asked);
            if told.directory.is_some_and(is_other) {
                return Err(Halt::Unfit(format!(
                    "the door of {} goes by the PLC directory at {asked}: close it first",
                    self.did
                )));
            }
            opened = Some(self.store.open_door(
                &now.before,
                &now.seen,
                &terms(&found).map_err(Halt::Unfit)?,
                told.hours,
                told.new_pass,
                now_micros().map_err(Halt::Unfit)?,
            )?);
            Ok(())
        });
        let now = now.map_err(halted)?;
        let document = by_document(&now);
        let mut found = Found::of(&now, &document, &self.store)?;
        let Some((door, pass)) = opened else {
            return Ok(());
        };
        println!(
            "The door {} {} for {} is open until {}.",
            name(&door),
            if door.is_out() { "out" } else { "in" },
            self.did,
            solarpds_repo::datetime(door.end)
        );
        match &pass {
            Some(pass) => {
                println!("Its pass, which is shown this once: {pass}");
                if found.door.is_some() {
                    println!(
                        "Nobody signs in with the one from before any more. Who has done so already \
                         is signed in until the door is closed."
                    );
                }
            }
            None => println!(
                "Its pass is the one from before, which is kept nowhere: --new-pass makes another."
            ),
        }
        found.pass = pass;
        more(&found, &door.terms)
    }

    /// Closes the door, if there is one, and takes back what was signed or sent at it.
    fn close(&self, directory: Option<&str>, forget: bool) -> Result<(), String> {
        // What does not read is told of by what comes next.
        let before = self.store.before(&self.did).ok();
        let settling = settling(&self.store, directory);
        let end = settling.take_back(&self.did, false, None, forget);
        taken_back(
            self.path,
            &self.did,
            end.map_err(|why| halted(&self.did, why))?,
        )?;
        match before.and_then(|before| before.door) {
            Some(door) => println!(
                "The door {} of {} is closed, and whoever came through it is signed out.",
                name(&door),
                self.did
            ),
            None => println!("There is no door open for {}.", self.did),
        }
        Ok(())
    }
}

/// The name of a door, as the server's log has it.
fn name(door: &Door) -> String {
    format!("{:032x}", u128::from_be_bytes(door.id))
}

/// What to say if the server on a store has gone by another address than this one so far. A
/// slip there has the DID name a server that is not there, and all looks well here.
pub(crate) fn other_name(store: &Store, address: &str) -> Option<String> {
    let served = store.served().ok()??.address;
    (!same_address(&served, address)).then(|| {
        format!(
            "THE SERVER HERE HAS GONE BY {served} SO FAR, AND NOT BY {address}. If that is a slip, \
             begin again with the right --hostname: nobody would find the account at the other"
        )
    })
}

/// Says what the directory has of a DID: its handle, its server, and its rotation keys, the
/// most powerful first, each with what `becomes` of it. And whatever else it names: who has such
/// a service or a key can act for the account, and servers and tools put it there unasked.
pub(crate) fn show(did: &str, state: &State, becomes: &mut dyn FnMut(&String) -> &'static str) {
    let shown = |text| shown(text, "nothing");
    let who = match did.starts_with("did:web:") {
        true => "Its own document",
        false => "The PLC directory",
    };
    println!("{who} has this of {did}:");
    println!("  handle  {}", shown(state.handle()));
    println!("  server  {}", shown(state.pds()));
    for (key, n) in state.rotation_keys.iter().zip(1..) {
        println!("  key {n}   {}: {}", shown(Some(key)), becomes(key));
    }
    show_else(state);
}

/// Says whatever a DID names beside its handle, its server and their keys.
pub(crate) fn show_else(state: &State) {
    let names = state.also_known_as.iter();
    let handle = names.clone().position(|name| name.starts_with("at://"));
    for (_, name) in names.enumerate().filter(|(n, _)| Some(*n) != handle) {
        println!("  another name   {}", shown(Some(name), ""));
    }
    let services = state.services.iter();
    let services = services.map(|(name, service)| (name, &service.endpoint));
    let methods = state.verification_methods.iter();
    for (name, what) in services.chain(methods.map(|(name, key)| (name, key))) {
        if ![PDS_SERVICE, "atproto", SPACES_METHOD].contains(&name.as_str()) {
            println!(
                "  also   {}: {}",
                shown(Some(name), ""),
                shown(Some(what), "")
            );
        }
    }
}

/// What a DID says, or another word where it says nothing. Whoever made its operations chose
/// what it says, and that is not to drive the terminal.
pub(crate) fn shown(text: Option<&str>, or: &str) -> String {
    let text = text.unwrap_or(or);
    solarpds_fetch::printable(text.as_bytes(), text.len())
}
