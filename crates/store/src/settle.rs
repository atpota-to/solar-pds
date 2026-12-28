//! What becomes of an operation that is on its way, by the chain that the PLC directory
//! has for its DID.
//!
//! X is the operation in the row and P the one that it follows. That the directory does
//! not show X says little: it may be late, or whoever has X has not sent it yet. X is dead
//! only once nothing can put it into the chain any more: something else follows P that X
//! cannot undo, since the key that signed that ranks as high or since it is older than 72
//! hours, or P was undone itself. What follows an operation that landed is done in the
//! same transaction in which its row goes, and only if the DID still says what was wanted.
//!
//! That a DID names this server is that it names the signing key that the account has here,
//! or the one that waits for it. The address is not looked at: a server can get another
//! name, and only who has the key can write.

use crate::chain::{self, Chain, Order, Seen};
use crate::door;
use crate::operation::{self, Before, Here, Maker, Operation, Then};
use crate::row::Row;
use crate::write::sign_head;
use crate::{Error, Store, keys, still};
use rusqlite::Transaction;
use solarpds_drisl::Cid;

/// How an operation stands to a chain.
enum Stands {
    /// It is in it, or another that does the same has done it.
    Landed,
    /// It can still follow: P is the last.
    Waits,
    /// It can still land, and would undo this one and all after it.
    Rival(Cid),
    /// It can never land.
    Dead,
}

/// See [`Stands`]. The chain is not older than any that is known. `is_past` says that what
/// follows P is older than an operation may be to be undone.
fn stands(kept: &Operation, chain: &Chain, is_past: bool) -> Stands {
    let state = kept.signed.state();
    // Another operation that names the same key has the account here as well. Not if the DID
    // named it before, as when somebody changed no more than who may sign: then what is
    // wanted is this very one.
    let does_the_same = (kept.maker.then() == Then::Arrive || kept.new_key.is_some())
        && chain.order(&kept.followed) == Order::Newer
        && chain.signing_key() == state.signing_key()
        && kept.followed.signing_key() != state.signing_key();
    if does_the_same || chain.position(kept.signed.cid()).is_some() {
        return Stands::Landed;
    }
    let Some(after) = chain.position(kept.signed.prev()) else {
        return Stands::Dead;
    };
    match chain.links().get(after.saturating_add(1)) {
        None => Stands::Waits,
        Some(next) if is_past || next.place <= kept.signed.place() => Stands::Dead,
        Some(next) => Stands::Rival(next.cid),
    }
}

/// What came of looking at an operation once more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// None was on its way.
    Nothing,
    /// It was not sent yet, or the directory is late. It stays.
    Waits,
    /// Something else follows the one that it follows, and it would undo that for as long
    /// as this one is not 72 hours old. It stays. Whoever finds out that this one is older
    /// says so and asks again.
    InTheWay(Cid),
    /// It landed. It is gone, and what follows was done.
    Landed(Done),
    /// It landed, but its DID says something else again by now. It is gone, and nothing
    /// else was done.
    Overtaken,
    /// It can never land. It is gone.
    Dead {
        /// Whether the account, which was made inactive for it, is active again: that is
        /// so if it was active before, and its DID names its key.
        is_active_again: bool,
    },
}

/// The rotation keys that somebody has said are to be the DID's, now that this is known of an
/// operation: whoever had the account arrive or changed the DID with `plc change`. `spaces on`
/// asks nobody about them.
fn keys_wanted<'a>(kept: &'a Operation, stands: &Stands, chain: &'a Chain) -> Option<&'a [String]> {
    let is_wanted = kept.maker.then() == Then::Arrive || kept.maker == Maker::PlcChange;
    if !matches!(stands, Stands::Landed) || !is_wanted {
        return None;
    }
    Some(match chain.position(kept.signed.cid()) {
        Some(_) => &kept.signed.state().rotation_keys,
        // Another did the same.
        None => chain.rotation_keys(),
    })
}

/// What was done besides once an account came in or left, or its identity changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    /// The handle that the DID gives and that the account has not got here: another
    /// account here has it, or it is not the one that the door was opened for.
    pub handle_left_out: Option<String>,
}

/// Has the keys that wait come into use if the DID names them, with the rest of what it
/// says now of its account's identity. This is so whatever named them and whether or not
/// anything is on its way: whoever has the DID name a key that is only here means this
/// account. The status stays as it is. Gives nothing if there was nothing to do.
pub(crate) fn use_what_waits(
    tx: &Transaction<'_>,
    now: &mut Before,
    seen: &Seen,
    now_micros: u64,
) -> Result<Option<Left>, Error> {
    let named = seen.chain.signing_key();
    let Some(id) = now.id else { return Ok(None) };
    if named.is_none() || now.is_named_by(seen) {
        return Ok(None);
    }
    let Some(keys) = keys::next(tx, &now.did)? else {
        return Ok(None);
    };
    let public = keys.signing.public();
    if named != Some(&public.to_did_key()) {
        return Ok(None);
    }
    let left = identity_from(tx, now, seen, now_micros)?;
    keys::use_keys(tx, id, &now.did, &keys)?;
    now.signing = Some(public);
    // One that is not active has its head signed anew when it is activated.
    if now.account == Here::Active {
        sign_head(tx, id, now_micros)?;
        crate::write::append_sync(tx, id, &now.did, now_micros)?;
    }
    Ok(Some(left))
}

/// The handle that an account could not have here, if so.
type Left = Option<String>;

/// Keeps what a DID says now of its account's identity.
fn identity_from(
    tx: &Transaction<'_>,
    now: &Before,
    seen: &Seen,
    now_micros: u64,
) -> Result<Left, Error> {
    let did = now.did.as_str();
    let mut left_out = None;
    let mut handle = seen.handle.as_deref();
    // Where the DID gives none, an account goes on by the one that it is signed in to with.
    let mut had: Option<String> = None;
    if handle.is_none() && now.account == Here::Active {
        had = tx
            .prepare_cached("SELECT handle FROM account WHERE did = ?1")?
            .query_row([did], |row| row.get(0))?;
    }
    handle = handle.or(had.as_deref());
    // The owner said at the machine which handle comes, and the DID was written by others.
    let expected = now.door.as_ref().filter(|door| !door.is_out());
    if let Some(expected) = expected.and_then(|door| door.terms.handle.as_deref())
        && now.account != Here::Active
        && handle.is_some_and(|handle| !handle.eq_ignore_ascii_case(expected))
    {
        left_out = handle.take().map(str::to_owned);
    }
    match crate::identity_in(tx, did, handle, &seen.document, now_micros) {
        Err(Error::HandleTaken(taken)) => {
            crate::identity_in(tx, did, None, &seen.document, now_micros)?;
            left_out = Some(taken);
        }
        other => other?,
    }
    Ok(left_out)
}

/// What follows once an account has left: it is inactive, nobody is signed in to it any
/// more, and nothing is kept of how it went.
fn leave(tx: &Transaction<'_>, now: &Before, id: i64, now_micros: u64) -> Result<Done, Error> {
    if now.account == Here::Active {
        crate::status::deactivate_in(tx, id, &now.did, now_micros)?;
    }
    door::remove(tx, &now.did)?;
    still::let_go(tx, &now.did, still::RUN)?;
    crate::oauth::end_sign_ins(tx, id)?;
    Ok(Done::default())
}

/// Undoes what an operation did here that can never land: the account is active again if it
/// was, and what it was to leave by is closed. Only if the DID names the account's key, or
/// it would be active at two servers. Says whether it is active again.
fn back(
    tx: &Transaction<'_>,
    now: &Before,
    id: i64,
    kept: &Operation,
    seen: &Seen,
    now_micros: u64,
) -> Result<bool, Error> {
    let then = kept.maker.then();
    if then == Then::Change || !now.is_named_by(seen) {
        return Ok(false);
    }
    if then == Then::Leave {
        door::remove(tx, &now.did)?;
        still::let_go(tx, &now.did, still::RUN)?;
    }
    let is_back = kept.was_active && now.account != Here::Active;
    if is_back {
        crate::status::activate_in(tx, id, &now.did, now_micros)?;
    }
    Ok(is_back)
}

impl Store {
    /// Takes away what is kept of a DID that is on its way and does not read, as when a file
    /// is damaged or a later version of the program wrote it: until then nothing can be done
    /// with its account. What reads stays, and so do keys. An account that is inactive for an
    /// operation stays so, and whoever has that can still send it. Says whether there was any.
    ///
    /// Refused while writes are closed.
    pub fn let_go_of_odd(&self, did: &str) -> Result<bool, Error> {
        let tx = self.changing()?;
        let mut was_any = false;
        for (kind, read) in [
            (operation::OPERATION, Operation::read(&tx, did).map(|_| ())),
            (door::DOOR, door::read(&tx, did).map(|_| ())),
            (still::STILL, still::check(&tx, did)),
            (chain::KNOWN, chain::known(&tx, did).map(|_| ())),
        ] {
            match read {
                Err(Error::Corrupt(_)) => was_any |= Row::remove(&tx, kind, did)?,
                other => other?,
            }
        }
        tx.commit()?;
        self.announce();
        Ok(was_any)
    }

    /// Commits, and tells a server that is running that there may be something new, or that
    /// an account has become active. A key that `now` is not in use any more goes off the disk.
    pub(crate) fn finish(
        &self,
        tx: Transaction<'_>,
        is_active: bool,
        before: &Before,
        now: &Before,
    ) -> Result<(), Error> {
        tx.commit()?;
        if is_active {
            self.say(crate::ACTIVE);
        } else {
            self.announce();
        }
        if now.signing != before.signing {
            self.empty_log();
        }
        Ok(())
    }

    /// Looks at the operation that is on its way for a DID by what the directory has now,
    /// and does what follows if it landed or never can: see [`Settled`]. An operation that
    /// takes back another is not kept, and that it landed shows here as the death of the
    /// one that is.
    ///
    /// `is_past` is whether the operation that [`Settled::InTheWay`] names is older than
    /// 72 hours, by the directory's own times. Without word of that it is `false`.
    ///
    /// Refused if anything changed since `before` ([`Error::Moved`]), if the answer is
    /// older than one before ([`Error::Behind`]), and while writes are closed. Then
    /// nothing was done.
    pub fn settle(
        &self,
        before: &Before,
        seen: &Seen,
        is_past: bool,
        now_micros: u64,
    ) -> Result<Settled, Error> {
        let tx = self.changing()?;
        let mut now = before.stands(&tx, seen, now_micros)?;
        let mut is_active = false;
        let settled = match now.operation.take() {
            None => Settled::Nothing,
            Some(kept) => match stands(&kept, &seen.chain, is_past) {
                Stands::Waits => Settled::Waits,
                Stands::Rival(cid) => Settled::InTheWay(cid),
                other => {
                    let id = now.id.ok_or(Error::NoSuchAccount)?;
                    Operation::remove(&tx, &now.did)?;
                    if let Some(keys) = keys_wanted(&kept, &other, &seen.chain) {
                        chain::is_to_have(&tx, &now.did, keys)?;
                    }
                    let left = use_what_waits(&tx, &mut now, seen, now_micros)?;
                    if matches!(other, Stands::Landed) {
                        let settled = landed(&tx, &now, id, &kept, seen, left, now_micros)?;
                        is_active = kept.maker.then() == Then::Arrive
                            && matches!(settled, Settled::Landed(_));
                        settled
                    } else {
                        is_active = back(&tx, &now, id, &kept, seen, now_micros)?;
                        Settled::Dead {
                            is_active_again: is_active,
                        }
                    }
                }
            },
        };
        self.finish(tx, is_active, before, &now)?;
        Ok(settled)
    }

    /// Takes away a change that the directory has just refused in plain words, and says
    /// whether it did. For the run that kept it, after it has sent it for the first time and
    /// read back.
    ///
    /// A plain no is not believed for more than it is worth: whoever says it may have taken
    /// the operation all the same. So nothing is done for one that was sent more than once,
    /// for one that has the account arrive or leave, for one that names a new signing key,
    /// or if anything has followed the operation that it follows since it was made. Of what is
    /// left nothing hangs on whether it lands after all but a handle or a name.
    ///
    /// Refused as [`Store::settle`] is.
    pub fn not_taken(&self, before: &Before, seen: &Seen, now_micros: u64) -> Result<bool, Error> {
        let tx = self.changing()?;
        let now = before.stands(&tx, seen, now_micros)?;
        let is_sure = now.operation.as_ref().is_some_and(|kept| {
            kept.maker.then() == Then::Change
                && kept.new_key.is_none()
                && kept.sends == 1
                && match stands(kept, &seen.chain, false) {
                    Stands::Waits => true,
                    Stands::Rival(cid) => kept.is_to_undo(&cid),
                    _ => false,
                }
        });
        if is_sure {
            Operation::remove(&tx, &now.did)?;
        }
        self.finish(tx, false, before, &now)?;
        Ok(is_sure)
    }

    /// Makes an account active whose DID names the account's signing key, with the handle
    /// and the document that the DID has: all of it at once. For one that is active already
    /// these are kept if the DID says something else than what is kept here, as when another
    /// program changed it.
    ///
    /// Refused as [`Store::settle`] is; while an operation is on its way
    /// ([`Error::OnItsWay`]), which settling goes on with; and if the DID names another key
    /// ([`Error::OtherKey`]). That the DID names this server's address, and that a repo has
    /// come, is for the caller.
    pub fn take_up(&self, before: &Before, seen: &Seen, now_micros: u64) -> Result<Done, Error> {
        self.taking_up(before, seen, false, now_micros)
    }

    /// The same for an account that is active, of which relays are told once more all that
    /// they were told when it became so.
    ///
    /// Refused as [`Store::take_up`] is, for an account that is not active
    /// ([`Error::NoSuchAccount`]), and while it takes no writes ([`Error::NoWrites`]).
    pub fn tell_again(&self, before: &Before, seen: &Seen, now_micros: u64) -> Result<Done, Error> {
        self.taking_up(before, seen, true, now_micros)
    }

    /// Both of these.
    fn taking_up(
        &self,
        before: &Before,
        seen: &Seen,
        is_told_again: bool,
        now_micros: u64,
    ) -> Result<Done, Error> {
        let tx = self.changing()?;
        let now = before.stands(&tx, seen, now_micros)?;
        let id = now.id.ok_or(Error::NoSuchAccount)?;
        crate::operation::refuse(&tx, &now.did)?;
        if !now.is_named_by(seen) {
            return Err(Error::OtherKey);
        }
        let is_new = now.account != Here::Active;
        if is_new && is_told_again {
            return Err(Error::NoSuchAccount);
        }
        let mut done = Done::default();
        let kept: Option<Vec<u8>> = tx
            .prepare_cached("SELECT did_doc FROM account WHERE id = ?1")?
            .query_row([id], |row| row.get(0))?;
        if is_new || kept.as_ref() != Some(&seen.document) {
            done.handle_left_out = identity_from(&tx, &now, seen, now_micros)?;
        }
        if is_new {
            crate::status::activate_in(&tx, id, &now.did, now_micros)?;
            chain::is_to_have(&tx, &now.did, seen.chain.rotation_keys())?;
        } else if is_told_again {
            // This may sign a commit, and what a move copies meanwhile would be of the one before.
            crate::still::takes_writes(&tx, &now.did, Some(now_micros))?;
            crate::status::tell_in(&tx, id, &now.did, now_micros)?;
        }
        self.finish(tx, is_new, before, &now)?;
        Ok(done)
    }

    /// Does what follows once an account has left, for one whose DID names another server
    /// by now without an operation from here: a `did:web`, or one that was settled while
    /// nobody knew. It is inactive, nobody is signed in to it, and its door is closed.
    ///
    /// Refused as [`Store::settle`] is, while an operation is on its way, and if the DID
    /// still names the account's key ([`Error::StillNamed`]).
    pub fn left(&self, before: &Before, seen: &Seen, now_micros: u64) -> Result<Done, Error> {
        let tx = self.changing()?;
        let now = before.stands(&tx, seen, now_micros)?;
        let id = now.id.ok_or(Error::NoSuchAccount)?;
        crate::operation::refuse(&tx, &now.did)?;
        if now.is_named_by(seen) {
            return Err(Error::StillNamed);
        }
        let done = leave(&tx, &now, id, now_micros)?;
        self.finish(tx, false, before, &now)?;
        Ok(done)
    }

    /// Notes what a look at a DID found: when, and in one line what somebody has to see to.
    /// An account that is active here takes no writes while the newest that is known of its
    /// DID names another signing key, or that it was ended
    /// ([`Why::Elsewhere`](crate::Why::Elsewhere)). An operation that is on its way changes
    /// nothing about that, and is settled first.
    ///
    /// Of a DID that has no account here, as after it was deleted, nothing is kept but what
    /// somebody has to see to.
    ///
    /// Refused if anything changed since `before`, or the answer is older than one before.
    /// Not refused while writes are closed: a store that wakes looks before it opens them.
    pub fn looked(
        &self,
        before: &Before,
        seen: &Seen,
        found: Option<&str>,
        now_micros: u64,
    ) -> Result<(), Error> {
        let tx = self.beginning()?;
        let now = before.stands(&tx, seen, now_micros)?;
        if now.id.is_none() && found.is_none() {
            Row::remove(&tx, crate::chain::KNOWN, &now.did)?;
        } else {
            crate::chain::looked(&tx, &now.did, found, now_micros)?;
        }
        self.finish(tx, false, before, &now)
    }
}

/// Does what follows for an operation that landed, if its DID still says what it was for:
/// that the account is not here, or that it is. `left` is given if what the DID says of it
/// is kept already.
fn landed(
    tx: &Transaction<'_>,
    now: &Before,
    id: i64,
    kept: &Operation,
    seen: &Seen,
    left: Option<Left>,
    now_micros: u64,
) -> Result<Settled, Error> {
    let then = kept.maker.then();
    let is_wanted = match then {
        Then::Leave => !now.is_named_by(seen),
        _ => now.is_named_by(seen) && kept.signed.state().signing_key() == seen.chain.signing_key(),
    };
    if !is_wanted {
        return Ok(Settled::Overtaken);
    }
    if then == Then::Leave {
        return leave(tx, now, id, now_micros).map(Settled::Landed);
    }
    let handle_left_out = match left {
        Some(left) => left,
        None => identity_from(tx, now, seen, now_micros)?,
    };
    if then == Then::Arrive {
        crate::status::activate_in(tx, id, &now.did, now_micros)?;
    }
    Ok(Settled::Landed(Done { handle_left_out }))
}
