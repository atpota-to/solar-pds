//! A door: that a tool of somebody else may move one account in or out over the network.
//!
//! Nothing of the methods that move an account answers unless the owner has opened a door
//! at the machine, for one account, one way and a time. It is the row `door:<did>`. The
//! pass that a tool signs in with, and the code that an operation is signed for, are only
//! ever seen when they are made: here are their hashes.

use crate::chain::Seen;
use crate::operation::{self, Before, Here, Maker, Operation, Then};
use crate::row::{self, All, Row};
use crate::session::{base32_groups, password_hash, random};
use crate::still;
use crate::{Error, PasswordShape, Store, password_shape};
use rusqlite::{Connection, Transaction};
use solarpds_drisl::Value;

/// The kind of these rows.
pub(crate) const DOOR: &str = "door:";

/// What names a door, or a run of `move-out`: sixteen random bytes.
pub type DoorId = [u8; 16];

const HOUR: u64 = 60 * 60 * 1_000_000;

/// How many hours a door is open unless it is said.
pub const DOOR_HOURS: u32 = 24;

/// The most hours that a door is open: seven days.
pub const MAX_DOOR_HOURS: u32 = 7 * 24;

/// The same in microseconds.
pub(crate) const MOST: u64 = 7 * 24 * HOUR;

/// The most bytes that a door takes in unless it is said: 20 GB.
pub const DOOR_BYTES: u64 = 20_000_000_000;

/// How long after an account that came in through a door has become active its spaces are
/// still read there, in microseconds: an hour.
pub const SPACES_AFTER_MICROS: u64 = HOUR;

/// Where a door out leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// The address that the other server is asked at.
    pub address: String,
    /// The address that the DID is to name.
    pub in_did: String,
    /// The DID of that server.
    pub server: String,
}

/// What the owner says of a door.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    /// Where it leads, for one out. A door without that is one in.
    pub to: Option<Destination>,
    /// The handle that the account is to have.
    pub handle: Option<String>,
    /// The address of the PLC directory that it goes by.
    pub directory: String,
    /// Rotation keys, as `did:key`s, that the owner says are theirs.
    pub recovery_keys: Vec<String>,
    /// Rotation keys that are to go.
    pub drop_keys: Vec<String>,
    /// Whether the account may move without the blobs that are missing.
    pub leave_missing_blobs: bool,
    /// Whether what is only here may be replaced by what comes.
    pub replace_posts: bool,
    /// The most bytes that it takes in.
    pub most: u64,
}

/// A door.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Door {
    /// Its id, which the tokens that are given out at it carry.
    pub id: DoorId,
    /// What the owner said of it.
    pub terms: Terms,
    /// When it is over, in microseconds since 1970, by [`Store::latest_time`].
    pub end: u64,
    /// When somebody first signed in at it.
    pub signed_in: Option<u64>,
    /// Since when its account has been active here, for one in.
    pub active: Option<u64>,
    /// How many bytes it has taken in.
    pub taken: u64,
    /// Whether an operation was signed for the code that was made last. A door without a
    /// code has none that is used either.
    pub code_used: bool,
    pass: [u8; 32],
    code: Option<[u8; 32]>,
}

impl Door {
    /// Whether it leads out.
    pub fn is_out(&self) -> bool {
        self.terms.to.is_some()
    }

    /// Whether it is not over at this time, which is [`Store::latest_time`]'s.
    pub fn is_open(&self, time: u64) -> bool {
        still::lasts(self.end, MOST, time)
    }

    /// Whether a code was made for it. The code itself is not kept.
    pub fn has_code(&self) -> bool {
        self.code.is_some()
    }

    /// The one in a row.
    fn of(row: &Row) -> Option<Box<Door>> {
        let to = match (row.text("to"), row.text("in-did"), row.text("server")) {
            (Some(address), Some(in_did), Some(server)) => Some(Destination {
                address,
                in_did,
                server,
            }),
            (None, None, None) => None,
            // Taking it for a door in would open what was never meant to be.
            _ => return None,
        };
        row.whole(Box::new(Door {
            id: row.exactly("id")?,
            terms: Terms {
                to,
                handle: row.text("handle"),
                directory: row.text("directory")?,
                recovery_keys: row.texts("recovery"),
                drop_keys: row.texts("drop"),
                leave_missing_blobs: row.says("leave-missing"),
                replace_posts: row.says("replace-posts"),
                most: row.number("most")?,
            },
            end: row.number("end")?,
            signed_in: row.number("signed-in"),
            active: row.number("active"),
            taken: row.number("taken").unwrap_or(0),
            code_used: row.says("code-used"),
            pass: row.exactly("pass")?,
            code: row.exactly("code"),
        }))
    }

    /// Keeps it, with whatever else is in its row.
    fn keep(&self, tx: &Transaction<'_>, did: &str) -> Result<(), Error> {
        let mut row = Row::read_or_new(tx, DOOR, did)?;
        let to = self.terms.to.as_ref();
        row.put_text("to", to.map(|to| to.address.as_str()));
        row.put_text("in-did", to.map(|to| to.in_did.as_str()));
        row.put_text("server", to.map(|to| to.server.as_str()));
        row.put_bytes("id", Some(&self.id));
        row.put_text("handle", self.terms.handle.as_deref());
        row.put_text("directory", Some(&self.terms.directory));
        row.put_texts("recovery", &self.terms.recovery_keys);
        row.put_texts("drop", &self.terms.drop_keys);
        row.put("leave-missing", Value::Bool(self.terms.leave_missing_blobs));
        row.put("replace-posts", Value::Bool(self.terms.replace_posts));
        row.put_number("most", Some(self.terms.most));
        row.put_number("end", Some(self.end));
        row.put_number("signed-in", self.signed_in);
        row.put_number("active", self.active);
        row.put_number("taken", Some(self.taken));
        row.put("code-used", Value::Bool(self.code_used));
        row.put_bytes("pass", Some(&self.pass));
        row.put_bytes("code", self.code.as_ref().map(<[u8; 32]>::as_slice));
        row.write(tx, DOOR, did)
    }

    /// Whether this is the code that was made for it last. That it was used is not looked
    /// at.
    pub(crate) fn opens_with(&self, did: &str, code: &str) -> bool {
        password_shape(code) == Some(PasswordShape::MoveCode)
            && self.code == Some(password_hash(did, &code.trim().to_ascii_lowercase()))
    }
}

/// Notes in the row of a door that the code made last is used up.
pub(crate) fn code_used(tx: &Transaction<'_>, did: &str) -> Result<(), Error> {
    Row::set(tx, DOOR, did, &[("code-used", Value::Bool(true))])
}

/// Notes that the account of a door in is active from now on.
pub(crate) fn is_active(tx: &Transaction<'_>, did: &str, now_micros: u64) -> Result<(), Error> {
    let time = still::latest(tx, Some(now_micros))?;
    Row::set(tx, DOOR, did, &[("active", row::number(time))])
}

/// The one of a DID, over or not.
pub(crate) fn read(conn: &Connection, did: &str) -> Result<Option<Box<Door>>, Error> {
    Row::read_as(conn, DOOR, did, Door::of)
}

/// The one of a DID that is open.
pub(crate) fn open(
    conn: &Connection,
    did: &str,
    now_micros: u64,
) -> Result<Option<Box<Door>>, Error> {
    let time = still::latest(conn, Some(now_micros))?;
    Ok(read(conn, did)?.filter(|door| door.is_open(time)))
}

/// Refuses while there is one open for a DID.
pub(crate) fn refuse(conn: &Connection, did: &str, now_micros: u64) -> Result<(), Error> {
    match open(conn, did, now_micros)? {
        Some(_) => Err(Error::DoorOpen),
        None => Ok(()),
    }
}

/// Refuses while there is one open for any DID.
pub(crate) fn refuse_any(conn: &Connection, now_micros: u64) -> Result<(), Error> {
    for (did, _) in Row::all(conn, DOOR)? {
        refuse(conn, &did, now_micros)?;
    }
    Ok(())
}

/// Takes the one of a DID away, and what it held back.
pub(crate) fn remove(tx: &Transaction<'_>, did: &str) -> Result<(), Error> {
    Row::remove(tx, DOOR, did)?;
    still::let_go(tx, did, still::DOOR)
}

/// Takes away all that are over, and gives their DIDs.
fn clear(tx: &Transaction<'_>, now_micros: u64) -> Result<Vec<String>, Error> {
    let time = still::latest(tx, Some(now_micros))?;
    let mut over = Vec::new();
    for (did, row) in Row::all(tx, DOOR)? {
        // One that does not say when it ends is not this program's to judge.
        let end = row.and_then(|row| row.number("end"));
        if end.is_some_and(|end| !still::lasts(end, MOST, time)) {
            remove(tx, &did)?;
            over.push(did);
        }
    }
    Ok(over)
}

/// A new pass or code, and what is kept of it: 120 random bits, in groups of so many
/// letters.
fn made(did: &str, group: usize) -> Result<(String, [u8; 32]), Error> {
    let letters = base32_groups(&random::<15>()?, group);
    let hash = password_hash(did, &letters);
    Ok((letters, hash))
}

impl Store {
    /// The latest time that is known here: the clock's, or the newest that the store has
    /// written down if that is later. A door is over by this one.
    pub fn latest_time(&self, now_micros: u64) -> Result<u64, Error> {
        still::latest(&self.conn, Some(now_micros))
    }

    /// The door that is open for a DID, if one is.
    pub fn door(&self, did: &str, now_micros: u64) -> Result<Option<Box<Door>>, Error> {
        open(&self.conn, did, now_micros)
    }

    /// All doors, those that are over among them, in order of DID. `None` for one that
    /// does not read.
    pub fn doors(&self) -> Result<All<Door>, Error> {
        Row::all_as(&self.conn, DOOR, Door::of)
    }

    /// Opens a door, for so many hours from now, or for [`DOOR_HOURS`]: at most
    /// [`MAX_DOOR_HOURS`]. Gives it, and its pass if one was made: the only time that it is
    /// ever seen.
    ///
    /// If one is open the same way, and to the same server, that one goes on with these
    /// terms. Its pass, its code and what it has taken in stay, and its end too unless the
    /// hours are said. It gets a new pass only if `new_pass` says so.
    ///
    /// Refused if anything changed since the DID was read ([`Error::Moved`],
    /// [`Error::Behind`]); if one is open another way or to another server
    /// ([`Error::DoorOpen`]); for a DID that is begun here; out, for one that has no
    /// account here; and while an operation is on its way ([`Error::OnItsWay`]), unless
    /// that came through this door, or was signed at one before it to the same server:
    /// then the new door is for that operation. Whether the account may be moved so is for
    /// the caller.
    pub fn open_door(
        &self,
        before: &Before,
        seen: &Seen,
        terms: &Terms,
        hours: Option<u32>,
        new_pass: bool,
        now_micros: u64,
    ) -> Result<(Box<Door>, Option<String>), Error> {
        let did = before.did.as_str();
        // What is left of an account that was deleted here is not to be cleared while
        // somebody waits at the door.
        self.clear_deleted()?;
        let tx = self.changing()?;
        let now = before.stands(&tx, seen, now_micros)?;
        let time = still::latest(&tx, Some(now_micros))?;
        clear(&tx, now_micros)?;
        crate::begun::refuse(&tx, did)?;
        if terms.to.is_some() && now.account == Here::No {
            return Err(Error::NoSuchAccount);
        }
        let there = open(&tx, did, now_micros)?;
        if there.as_ref().is_some_and(|door| door.terms.to != terms.to) {
            return Err(Error::DoorOpen);
        }
        let mut pass = None;
        let mut door = match there {
            Some(door) => door,
            None => {
                let (letters, hash) = made(did, 6)?;
                pass = Some(letters);
                Box::new(Door {
                    id: random()?,
                    terms: terms.clone(),
                    end: time.saturating_add(u64::from(DOOR_HOURS) * HOUR),
                    signed_in: None,
                    active: None,
                    taken: 0,
                    code_used: false,
                    pass: hash,
                    code: None,
                })
            }
        };
        if new_pass && pass.is_none() {
            let (letters, hash) = made(did, 6)?;
            (pass, door.pass) = (Some(letters), hash);
        }
        if let Some(operation) = &now.operation
            && operation.door != Some(door.id)
        {
            let server = operation.signed.state().pds();
            let leads_there = terms.to.as_ref().map(|to| to.in_did.as_str());
            if operation.maker != Maker::LetOut || !is_same_server(server, leads_there) {
                return Err(Error::OnItsWay(operation.maker));
            }
            operation::is_of_door(&tx, did, &door.id)?;
        }
        door.terms = terms.clone();
        if let Some(hours) = hours {
            door.end = time.saturating_add(u64::from(hours.min(MAX_DOOR_HOURS)) * HOUR);
        }
        if door.is_out() {
            if door.signed_in.is_some() {
                still::hold(&tx, did, still::DOOR, &door.id, door.end)?;
            }
        } else if now.account == Here::Active {
            door.active = Some(time);
        }
        door.keep(&tx, did)?;
        self.finish(tx, false, before, &now)?;
        Ok((door, pass))
    }

    /// Closes the door of a DID, if there is one, and has a run of `move-out` hold back no
    /// writes any more. An operation that has the account arrive goes with it: another
    /// server may have it to send or not, and whoever has it can still do so. The account
    /// stays here, inactive, with its keys.
    ///
    /// Refused if anything here changed since `before`, and while another operation is on
    /// its way ([`Error::OnItsWay`]): that is taken back first, by sending one that undoes
    /// it. With `forget` it goes all the same, for one that the directory does not let be
    /// taken back: whoever has it can still send it. An account that is inactive for it
    /// stays so.
    pub fn close_door(&self, before: &Before, forget: bool) -> Result<(), Error> {
        self.check_private()?;
        // What came through a door may have filled the disk.
        self.ending(|tx| {
            crate::power::open_for_writes(tx)?;
            let now = before.is_as_it_was(tx)?;
            if let Some(operation) = now.operation {
                if !forget && operation.maker.then() != Then::Arrive {
                    return Err(Error::OnItsWay(operation.maker));
                }
                Operation::remove(tx, &before.did)?;
            }
            remove(tx, &before.did)?;
            still::let_go(tx, &before.did, still::RUN)
        })
    }

    /// Takes away the doors that are over, and gives their DIDs. The next door that is
    /// opened does so too. An operation that was signed at one stays on its way. Refused
    /// while writes are closed.
    pub fn clear_doors(&self, now_micros: u64) -> Result<Vec<String>, Error> {
        let tx = self.changing()?;
        let over = clear(&tx, now_micros)?;
        tx.commit()?;
        Ok(over)
    }

    /// Signs in at a DID's door with its pass: gives the door, and whether it is the first
    /// time. `None` if no door is open or that is not its pass. From the first time at a
    /// door out until its end no writes to the account are taken here.
    ///
    /// The first time is refused while writes are closed.
    pub fn enter_door(
        &self,
        did: &str,
        pass: &str,
        now_micros: u64,
    ) -> Result<Option<(Box<Door>, bool)>, Error> {
        if password_shape(pass) != Some(PasswordShape::MovePass) {
            return Ok(None);
        }
        let hash = password_hash(did, &pass.trim().to_ascii_lowercase());
        let with_pass = |conn: &Connection| -> Result<Option<Box<Door>>, Error> {
            Ok(open(conn, did, now_micros)?.filter(|door| door.pass == hash))
        };
        // Without a transaction that writes, for every time but the first.
        match with_pass(&self.conn)? {
            None => return Ok(None),
            Some(door) if door.signed_in.is_some() => return Ok(Some((door, false))),
            Some(_) => {}
        }
        let tx = self.changing()?;
        let Some(mut door) = with_pass(&tx)? else {
            return Ok(None);
        };
        let is_first = door.signed_in.is_none();
        if is_first {
            let time = still::latest(&tx, Some(now_micros))?;
            door.signed_in = Some(time);
            Row::set(&tx, DOOR, did, &[("signed-in", row::number(time))])?;
            if door.is_out() {
                still::hold(&tx, did, still::DOOR, &door.id, door.end)?;
            }
        }
        tx.commit()?;
        Ok(Some((door, is_first)))
    }

    /// Makes a code for the door out that is open for a DID, and ends the one before: the
    /// only time that it is ever seen. [`Store::keep`] uses it up.
    ///
    /// Refused if no door out is open ([`Error::NoDoor`]).
    pub fn new_door_code(&self, did: &str, now_micros: u64) -> Result<String, Error> {
        let tx = self.changing()?;
        if !open(&tx, did, now_micros)?.is_some_and(|door| door.is_out()) {
            return Err(Error::NoDoor);
        }
        let (letters, hash) = made(did, 8)?;
        let code = Value::Bytes(hash.to_vec());
        let is_used = Value::Bool(false);
        Row::set(&tx, DOOR, did, &[("code", code), ("code-used", is_used)])?;
        tx.commit()?;
        Ok(letters)
    }

    /// Counts what is about to come in through a door, before any of it is kept.
    ///
    /// Refused if the door is no longer open ([`Error::NoDoor`]), or that would be more
    /// than it takes in ([`Error::DoorFull`]).
    pub fn door_takes(
        &self,
        did: &str,
        id: &DoorId,
        bytes: u64,
        now_micros: u64,
    ) -> Result<(), Error> {
        let tx = self.changing()?;
        let door = open(&tx, did, now_micros)?.filter(|door| door.id == *id);
        let door = door.ok_or(Error::NoDoor)?;
        let taken = door.taken.saturating_add(bytes);
        if taken > door.terms.most {
            return Err(Error::DoorFull);
        }
        Row::set(&tx, DOOR, did, &[("taken", row::number(taken))])?;
        tx.commit()?;
        Ok(())
    }
}

/// Whether two addresses are the same server's, however each is written.
pub(crate) fn is_same_server(one: Option<&str>, other: Option<&str>) -> bool {
    let plain = |address: &str| address.trim_end_matches('/').to_ascii_lowercase();
    one.map(plain) == other.map(plain)
}
