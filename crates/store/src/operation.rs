//! Operations for DIDs that have an account here: kept before they are sent.
//!
//! An operation of a `did:plc` cannot be taken back once the PLC directory has it, and
//! whether it has can stay unknown for a long time: an answer is lost, the power goes, a
//! tool of somebody else has the operation and waits. So it is in the row
//! `operation:<did>` before anybody can send it, with what it takes to go on, and stays
//! there until the directory's own answers show that it landed or never can.
//!
//! What the directory said is acted on only if all is as it was when the directory was
//! asked: the same row or still none, the same door or still none, the same key and
//! status of the account, and an answer that is not older than one before. The state of
//! the store is taken first ([`Store::before`]), then the directory is asked with no lock
//! held, and each transaction holds the two against what there is by then.
//!
//! What becomes of a row is in `settle`.

use crate::chain::{Chain, Seen, Signed};
use crate::door::{self, Door, DoorId, Terms};
use crate::row::{self, All, BROKEN, Row};
use crate::{Error, Known, Store, keys, still};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::PublicKey;
use solarpds_repo::plc::State;

/// The kind of these rows.
pub(crate) const OPERATION: &str = "operation:";

/// What made an operation, by the name of the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Maker {
    /// A tool, at a door in: the old server signed it.
    LetIn,
    /// A tool, at a door out: signed here, and handed out to be sent.
    LetOut,
    /// `move-in`: the old server signed it.
    MoveIn,
    /// `move-out`.
    MoveOut,
    /// `plc change`.
    PlcChange,
    /// `spaces on`.
    SpacesOn,
    /// `recover`.
    Recover,
}

/// What follows once an operation has landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    /// The account becomes active here.
    Arrive,
    /// The account has left.
    Leave,
    /// What is kept of its identity is changed to it.
    Change,
}

impl Maker {
    const ALL: [Maker; 7] = [
        Maker::LetIn,
        Maker::LetOut,
        Maker::MoveIn,
        Maker::MoveOut,
        Maker::PlcChange,
        Maker::SpacesOn,
        Maker::Recover,
    ];

    /// The command's name, as it is typed and as it is kept.
    pub fn name(self) -> &'static str {
        match self {
            Maker::LetIn => "let-in",
            Maker::LetOut => "let-out",
            Maker::MoveIn => "move-in",
            Maker::MoveOut => "move-out",
            Maker::PlcChange => "plc change",
            Maker::SpacesOn => "spaces on",
            Maker::Recover => "recover",
        }
    }

    /// What follows once what it made has landed.
    pub fn then(self) -> Then {
        match self {
            Maker::LetIn | Maker::MoveIn | Maker::Recover => Then::Arrive,
            Maker::LetOut | Maker::MoveOut => Then::Leave,
            Maker::PlcChange | Maker::SpacesOn => Then::Change,
        }
    }

    /// The command that takes back with `--close` what this one made.
    pub fn closed_by(self) -> &'static str {
        match self {
            Maker::LetOut | Maker::MoveOut => self,
            Maker::PlcChange | Maker::SpacesOn => Maker::PlcChange,
            Maker::LetIn | Maker::MoveIn | Maker::Recover => Maker::LetIn,
        }
        .name()
    }
}

/// An operation that is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    /// The operation itself.
    pub signed: Signed,
    /// The address of the PLC directory that it is for.
    pub directory: String,
    /// What made it.
    pub maker: Maker,
    /// The door that it came through or was handed out at.
    pub door: Option<DoorId>,
    /// Whether the account was active before.
    pub was_active: bool,
    /// The chain that it was made for, as it was read then.
    pub followed: Chain,
    /// The signing key that it names, as a `did:key`, if that is one of
    /// [`Store::next_keys`] and not the account's yet.
    pub new_key: Option<String>,
    /// How many runs were about to send it.
    pub(crate) sends: u64,
}

impl Operation {
    /// Whether somebody else has it to send. Then it is never sent from here.
    pub fn is_handed_out(&self) -> bool {
        self.maker == Maker::LetOut
    }

    /// Whether it was made to undo this operation, which was there already then.
    pub fn is_to_undo(&self, cid: &Cid) -> bool {
        self.followed.position(cid) > self.followed.position(self.signed.prev())
    }

    /// The one in a row.
    fn of(row: &Row) -> Option<Box<Operation>> {
        let maker = row.text("maker")?;
        let place = u8::try_from(row.number("place")?).ok()?;
        row.whole(Box::new(Operation {
            signed: Signed::kept(row.bytes("operation")?, place)?,
            directory: row.text("directory")?,
            maker: Maker::ALL.into_iter().find(|known| known.name() == maker)?,
            door: row.exactly("door"),
            was_active: row.says("was-active"),
            followed: Chain::of(row)?,
            new_key: row.text("new-key"),
            sends: row.number("sends")?,
        }))
    }

    /// The one for a DID, if there is one.
    pub(crate) fn read(conn: &Connection, did: &str) -> Result<Option<Box<Operation>>, Error> {
        Row::read_as(conn, OPERATION, did, Operation::of)
    }

    /// Takes the one for a DID away.
    pub(crate) fn remove(tx: &Transaction<'_>, did: &str) -> Result<(), Error> {
        Row::remove(tx, OPERATION, did).map(|_| ())
    }
}

/// Has the one of a DID belong to this door, in the place of the one that it was handed
/// out at.
pub(crate) fn is_of_door(tx: &Transaction<'_>, did: &str, door: &DoorId) -> Result<(), Error> {
    let door = Value::Bytes(door.to_vec());
    Row::set(tx, OPERATION, did, &[("door", door)])
}

/// Refuses while there is one for a DID, for whatever would get in its way.
pub(crate) fn refuse(conn: &Connection, did: &str) -> Result<(), Error> {
    match Operation::read(conn, did)? {
        Some(operation) => Err(Error::OnItsWay(operation.maker)),
        None => Ok(()),
    }
}

/// Whether a DID has an account here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Here {
    /// It has none, or had one that was deleted.
    No,
    /// It has one, which is active.
    Active,
    /// It has one with this status: [`DEACTIVATED`](crate::DEACTIVATED).
    Inactive(String),
}

/// What there was of a DID in the store at the moment before the directory was asked. It is
/// large, and handed about as a pointer so that nobody who gives it on has to copy it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Before {
    /// The DID.
    pub did: String,
    /// The operation that is on its way.
    pub operation: Option<Box<Operation>>,
    /// Its door, over or not: see [`Store::latest_time`].
    pub door: Option<Box<Door>>,
    /// The key that the account's repo is signed with here.
    pub signing: Option<PublicKey>,
    /// Whether there is an account.
    pub account: Here,
    /// The account's number.
    pub(crate) id: Option<i64>,
    /// What is known of a DID that has no operations: of two such answers nobody can say
    /// which is older, so nobody else may have read it meanwhile.
    pub(crate) known: Option<Known>,
}

impl Before {
    /// What there is at this moment.
    pub(crate) fn read(conn: &Connection, did: &str) -> Result<Box<Before>, Error> {
        type Found = (i64, Option<Vec<u8>>, Option<String>);
        let found: Option<Found> = conn
            .prepare_cached(
                "SELECT id, signing_key, status FROM account
                 WHERE did = ?1 AND status IS NOT 'deleted'",
            )?
            .query_row([did], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        let (id, key, account) = match found {
            None => (None, None, Here::No),
            Some((id, key, None)) => (Some(id), key, Here::Active),
            Some((id, key, Some(status))) => (Some(id), key, Here::Inactive(status)),
        };
        let key = key.as_deref().map(crate::write::key_from_bytes);
        let known = crate::chain::known(conn, did)?;
        let is_a_document = |chain: &Chain| chain.links().is_empty();
        Ok(Box::new(Before {
            did: did.to_owned(),
            operation: Operation::read(conn, did)?,
            door: door::read(conn, did)?,
            signing: key.transpose()?.map(|key| key.public()),
            account,
            id,
            known: Some(known).filter(|known| known.chain.as_ref().is_some_and(is_a_document)),
        }))
    }

    /// The signing key as a `did:key`.
    pub fn signing_key(&self) -> Option<String> {
        self.signing.as_ref().map(PublicKey::to_did_key)
    }

    /// Whether what was read names the account's signing key.
    pub fn is_named_by(&self, seen: &Seen) -> bool {
        let key = self.signing_key();
        key.is_some() && key.as_deref() == seen.chain.signing_key()
    }

    /// Refuses unless all that matters is as it was, and what was read since is not older
    /// than what was read before. Every transaction on what the directory said begins with
    /// this. Notes what was read, and has the keys that wait come into use if the DID names
    /// them, but while an operation is on its way: one that can still land may name the key
    /// that would be gone then. Gives what there is after that, with the door only if it has a
    /// say: that is the one that the operation on its way came by, over or not, and with
    /// none on its way the one that is open.
    pub(crate) fn stands(
        &self,
        tx: &Transaction<'_>,
        seen: &Seen,
        now_micros: u64,
    ) -> Result<Box<Before>, Error> {
        let mut now = self.is_as_it_was(tx)?;
        crate::chain::heard(tx, &self.did, &seen.chain)?;
        now.door = match (&now.operation, now.door) {
            (Some(kept), door) => door.filter(|door| kept.door == Some(door.id)),
            (None, _) => door::open(tx, &self.did, now_micros)?,
        };
        if now.operation.is_none() && crate::power::open_for_writes(tx).is_ok() {
            crate::settle::use_what_waits(tx, &mut now, seen, now_micros)?;
        }
        Ok(now)
    }

    /// Which door there is, and what was said of it, which is a part of what is acted on.
    fn said_of_door(&self) -> Option<(DoorId, &Terms)> {
        self.door.as_ref().map(|door| (door.id, &door.terms))
    }

    /// Refuses unless all that matters is as it was, and gives what there is.
    pub(crate) fn is_as_it_was(&self, tx: &Transaction<'_>) -> Result<Box<Before>, Error> {
        let now = Before::read(tx, &self.did)?;
        let operation = |of: &Before| of.operation.as_ref().map(|kept| *kept.signed.cid());
        if operation(&now) != operation(self)
            || now.said_of_door() != self.said_of_door()
            || now.signing != self.signing
            || now.account != self.account
            || now.id != self.id
            || now.known != self.known
        {
            return Err(Error::Moved);
        }
        Ok(now)
    }
}

/// What a run of `move-out` has copied last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Copied {
    /// The run, as [`Store::hold_writes`] was told.
    pub run: DoorId,
    /// The commit that the repo stood at.
    pub commit: Cid,
    /// The preferences, by [`preferences_digest`](crate::preferences_digest).
    pub preferences: Option<Cid>,
}

/// Who is about to send an operation, with what has to be shown for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By<'a> {
    /// A tool brought it to the door in.
    LetIn,
    /// A tool asked for it at the door out, with this code.
    LetOut(&'a str),
    /// `move-in`.
    MoveIn,
    /// `move-out`, after it has copied this.
    MoveOut(&'a Copied),
    /// `plc change`.
    PlcChange,
    /// `spaces on`.
    SpacesOn,
    /// `recover`.
    Recover,
}

impl By<'_> {
    /// What the row says of it.
    pub fn maker(&self) -> Maker {
        match self {
            By::LetIn => Maker::LetIn,
            By::LetOut(_) => Maker::LetOut,
            By::MoveIn => Maker::MoveIn,
            By::MoveOut(_) => Maker::MoveOut,
            By::PlcChange => Maker::PlcChange,
            By::SpacesOn => Maker::SpacesOn,
            By::Recover => Maker::Recover,
        }
    }
}

/// The key that a state names by this name.
fn method<'a>(state: &'a State, name: &str) -> Option<&'a String> {
    let mut methods = state.verification_methods.iter();
    methods
        .find(|(method, _)| method == name)
        .map(|(_, key)| key)
}

/// Whether a new operation may take the place of one that is on its way.
fn may_replace(there: &Operation, new: &Signed, maker: Maker, chain: &Chain) -> bool {
    let (old, wanted) = (there.signed.state(), new.state());
    if there.maker.then() == Then::Arrive
        && maker.then() == Then::Arrive
        && ["atproto", "atproto_kem"]
            .into_iter()
            .all(|name| method(old, name) == method(wanted, name))
    {
        return true;
    }
    // The one that is there may have been sent, and come to the directory after the new one.
    // Which of them stands then goes by what each follows, and beside one another by who
    // signed: a higher key undoes what is there, and of two by the same the first stays.
    let after = |signed: &Signed| chain.position(signed.prev());
    let (Some(new_after), Some(there_after)) = (after(new), after(&there.signed)) else {
        return false;
    };
    let order = (new_after, new.place()).cmp(&(there_after, there.signed.place()));
    // Another wish of the same command, or `recover` after a change that the owner's own key
    // signed. The keys that were named are named again, or the first operation, if it is the
    // one that lands, would leave a key that nobody has in use.
    let is_another_wish = order.is_le()
        && (there.new_key.is_none() || there.new_key.as_deref() == wanted.signing_key());
    match (there.maker, maker) {
        (Maker::PlcChange, Maker::PlcChange) | (Maker::Recover, Maker::Recover) => is_another_wish,
        (Maker::PlcChange, Maker::Recover) => is_another_wish || order.is_lt(),
        (_, Maker::Recover) => order.is_lt(),
        _ => false,
    }
}

impl Store {
    /// Begins a transaction that writes, waiting its turn.
    pub(crate) fn beginning(&self) -> Result<Transaction<'_>, Error> {
        Ok(Transaction::new_unchecked(
            &self.conn,
            TransactionBehavior::Immediate,
        )?)
    }

    /// The same for a change to an identity. Refused if the store's files can be read by
    /// other users, and while writes are closed. The store does not know if the clock is
    /// ahead: that is for whoever asks the directory, and hears it there.
    pub(crate) fn changing(&self) -> Result<Transaction<'_>, Error> {
        self.check_private()?;
        let tx = self.beginning()?;
        crate::power::open_for_writes(&tx)?;
        Ok(tx)
    }

    /// What there is of a DID here at this moment, account or not. Taken before the
    /// directory is asked, and given to whatever is done on its answer.
    pub fn before(&self, did: &str) -> Result<Box<Before>, Error> {
        let tx = self.conn.unchecked_transaction()?;
        let before = Before::read(&tx, did)?;
        tx.commit()?;
        Ok(before)
    }

    /// Whether an operation that names another server is on its way for a DID. It can be
    /// asked within a [`Store::snapshot`], as [`Store::before`] cannot.
    pub fn is_leaving(&self, did: &str) -> Result<bool, Error> {
        let operation = Operation::read(&self.conn, did)?;
        Ok(operation.is_some_and(|operation| operation.maker.then() == Then::Leave))
    }

    /// All operations that are on their way, in order of DID. `None` for one that does not
    /// read.
    pub fn operations(&self) -> Result<All<Operation>, Error> {
        Row::all_as(&self.conn, OPERATION, Operation::of)
    }

    /// Keeps an operation that is about to be sent, or handed out. It is on the disk when
    /// this returns, and only then may anybody have it. This counts as the first time that
    /// it is sent. For one that has the account arrive or leave, the account is inactive
    /// from then on, and relays are told. What was kept is given.
    ///
    /// What `new` says beyond the signing key, and whom the owner asked, is for the caller.
    /// If the very same operation is kept already, that
    /// one is given, and nothing is changed but that the code counts as used.
    ///
    /// Beside what is refused of every such change ([`Error::WritesClosed`],
    /// [`Error::NotPrivate`], [`Error::Moved`], [`Error::Behind`]) it refuses:
    ///
    /// - one for a DID that has no account here ([`Error::NoSuchAccount`]);
    /// - one that does not follow the last operation of the chain, but for `recover` and
    ///   `plc change`, which may follow any ([`Error::BadOperation`]);
    /// - one while another is on its way ([`Error::OnItsWay`]). An arrival takes the place
    ///   of another arrival that names the same keys; `plc change` and `recover` that of
    ///   their own that could not undo it, naming the new signing key that it named; and
    ///   `recover` that of any that it undoes;
    /// - an arrival or a change with a signing key that is neither the account's nor the
    ///   one of [`Store::next_keys`] ([`Error::OtherKey`]), and one to leave by that names
    ///   the account's key ([`Error::StillNamed`]);
    /// - at a door that is not open ([`Error::NoDoor`]), or without the code that was made
    ///   for it last, not used for another operation ([`Error::WrongCode`]);
    /// - `move-out`, and a change to a new signing key, while a door is open
    ///   ([`Error::DoorOpen`]);
    /// - `move-out` if its run does not hold the writes back any more, or the repo or the
    ///   preferences are not as they were copied ([`Error::Changed`]).
    ///
    /// `recover` closes the door that is open and ends every sign-in of the account.
    pub fn keep(
        &self,
        before: &Before,
        seen: &Seen,
        new: &Signed,
        by: By<'_>,
        directory: &str,
        now_micros: u64,
    ) -> Result<Box<Operation>, Error> {
        let did = before.did.as_str();
        let maker = by.maker();
        let tx = self.changing()?;
        let now = before.stands(&tx, seen, now_micros)?;
        let id = now.id.ok_or(Error::NoSuchAccount)?;
        let after = seen.chain.position(new.prev());
        let last = seen.chain.links().len().checked_sub(1);
        let may_undo = matches!(maker, Maker::Recover | Maker::PlcChange);
        if after.is_none() || !may_undo && after != last {
            return Err(Error::BadOperation);
        }
        let there = now.operation.as_ref();
        let is_same = there.is_some_and(|there| there.signed.cid() == new.cid());
        let at = door::open(&tx, did, now_micros)?;
        if let By::LetOut(code) = by {
            let door = at.as_ref().filter(|door| door.is_out());
            let door = door.ok_or(Error::NoDoor)?;
            if !door.opens_with(did, code) || door.code_used && !is_same {
                return Err(Error::WrongCode);
            }
            door::code_used(&tx, did)?;
        }
        if !is_same {
            if let Some(there) = there
                && !may_replace(there, new, maker, &seen.chain)
            {
                return Err(Error::OnItsWay(there.maker));
            }
            let mut new_key = None;
            let named = new.state().signing_key();
            let is_ours = now.signing_key().as_deref() == named;
            if maker.then() == Then::Leave {
                if is_ours {
                    return Err(Error::StillNamed);
                }
            } else if !is_ours || named.is_none() {
                if named.is_none() || named != keys::next_named(&tx, did)?.as_deref() {
                    return Err(Error::OtherKey);
                }
                new_key = named;
            }
            match by {
                By::LetIn if at.as_ref().is_none_or(|door| door.is_out()) => {
                    return Err(Error::NoDoor);
                }
                By::MoveOut(copied) => {
                    if at.is_some() {
                        return Err(Error::DoorOpen);
                    }
                    let head: Vec<u8> = tx
                        .prepare_cached("SELECT commit_cid FROM account WHERE id = ?1")?
                        .query_row([id], |row| row.get(0))?;
                    if !still::is_held_by(&tx, did, &copied.run, now_micros)?
                        || head != copied.commit.as_bytes()
                        || crate::elsewhere::preferences_now(&tx, id)? != copied.preferences
                    {
                        return Err(Error::Changed);
                    }
                    still::let_go(&tx, did, still::RUN)?;
                }
                By::Recover => {
                    door::remove(&tx, did)?;
                    crate::oauth::end_sign_ins(&tx, id)?;
                }
                _ if new_key.is_some() && at.is_some() => return Err(Error::DoorOpen),
                _ => {}
            }
            let is_active = now.account == Here::Active;
            if is_active && maker.then() != Then::Change {
                crate::status::deactivate_in(&tx, id, did, now_micros)?;
            }
            // A new row: whatever else was in the one before was of the operation before.
            let mut row = Row::default();
            row.put_bytes("operation", Some(new.bytes()));
            row.put_number("place", Some(new.place().into()));
            row.put_text("directory", Some(directory));
            row.put_text("maker", Some(maker.name()));
            if let (By::LetIn | By::LetOut(_), Some(door)) = (by, &at) {
                row.put_bytes("door", Some(&door.id));
            }
            let was_active = is_active || there.is_some_and(|there| there.was_active);
            row.put("was-active", Value::Bool(was_active));
            seen.chain.put(&mut row);
            row.put_text("new-key", new_key);
            row.put_number("sends", Some(1));
            row.write(&tx, OPERATION, did)?;
        }
        // As it reads, so that nothing is sent that could not be gone on with.
        let kept = Operation::read(&tx, did)?.ok_or(BROKEN)?;
        self.finish(tx, false, before, &now)?;
        Ok(kept)
    }

    /// Notes that the operation that is kept is about to be sent once more, by the command
    /// that made it. It must not be if this says no: then it is another by now, or it is
    /// gone, or somebody else has it to send.
    pub fn send_again(&self, before: &Before) -> Result<bool, Error> {
        let tx = self.changing()?;
        let there = Operation::read(&tx, &before.did)?;
        let (Some(operation), Some(kept)) = (there, &before.operation) else {
            return Ok(false);
        };
        if operation.signed.cid() != kept.signed.cid() || operation.is_handed_out() {
            return Ok(false);
        }
        let sends = row::number(operation.sends.saturating_add(1));
        Row::set(&tx, OPERATION, &before.did, &[("sends", sends)])?;
        tx.commit()?;
        Ok(true)
    }
}
