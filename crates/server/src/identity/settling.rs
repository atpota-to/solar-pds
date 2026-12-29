//! An operation for a DID from before it is sent until it is known what became of it: read,
//! kept, sent, sent again, settled and taken back. For the server and for the commands.
//!
//! What the store makes of an answer is in `solarpds_store`, and so is the rule that
//! nothing is done on an answer if anything here has changed since the question. Here is
//! the order in which it is all asked for. What there is here is read first, then the
//! directory is asked with nothing held, and then the store is given both. If it says that
//! something changed, all of that is done anew.
//!
//! No answer to the sending of an operation is taken for what became of it. The
//! directory's own operations say that, read back as patiently as in [`super::PAUSES`].

use super::{Answers, PAUSES, changed_by_others, own_host};
use crate::busy;
use crate::oauth::hold;
use crate::plc_directory::{self, SubmitError};
use crate::respond::App;
use solarpds_drisl::{Cid, Value};
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{self, State};
use solarpds_store::{
    Before, By, Done, Error, Here, Known, Maker, Operation, Seen, Settled, Signed, Store, Then,
};
use std::fmt;
use std::ops::Deref;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often it is all asked anew if something changed here meanwhile.
const TRIES: u8 = 3;

/// For how long an operation can be undone.
pub(super) const WINDOW: Duration = Duration::from_secs(72 * 60 * 60);

/// How much older one has to be before it is taken for one that cannot be undone any more.
const TO_SPARE: Duration = Duration::from_secs(60 * 60);

/// Where the store is.
#[derive(Clone, Copy)]
pub enum Place<'a> {
    /// A command has it open for itself.
    Store(&'a Store),
    /// In a server it is behind the lock that every answer waits for. It is held for one
    /// transaction at a time, and never while the directory is asked, nor while another
    /// program is writing to the store: that is waited for as long as a request does.
    Server(&'a Mutex<App>),
}

/// The store for a moment, to read in it.
pub(super) enum Held<'a> {
    Store(&'a Store),
    Server(MutexGuard<'a, App>),
}

impl Deref for Held<'_> {
    type Target = Store;

    fn deref(&self) -> &Store {
        match self {
            Held::Store(store) => store,
            Held::Server(app) => app.store(),
        }
    }
}

impl<'a> Place<'a> {
    /// Takes the store to read in it. What this gives has to be gone before anybody else is
    /// asked.
    pub(super) fn store(self) -> Held<'a> {
        match self {
            Place::Store(store) => Held::Store(store),
            Place::Server(app) => Held::Server(hold(app)),
        }
    }

    /// Has `act` write to the store. It is one transaction, with what is read for it, and is
    /// done anew if another program was writing.
    pub(super) fn write<T>(
        self,
        act: &mut dyn FnMut(&Store) -> Result<T, Halt>,
    ) -> Result<T, Halt> {
        match self {
            Place::Store(store) => act(store),
            Place::Server(app) => busy::write(app, busy::REQUEST, &mut |store| match act(store) {
                Err(Halt::Store(why)) => Err(why),
                done => Ok(done),
            })?,
        }
    }
}

/// What it takes to go on with the identity of an account.
#[derive(Clone, Copy)]
pub struct Settling<'a> {
    /// The store.
    pub place: Place<'a>,
    /// The PLC directory that is asked where neither an operation on its way nor an open
    /// door says another: those go by the one that they were made with.
    pub directory: &'a str,
    /// Reads what is at an address, for the document of a `did:web`:
    /// [`at_its_host`](super::at_its_host), or whatever a server has for strangers' hosts.
    pub read: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
    /// The time, in microseconds since 1970.
    pub now: &'a dyn Fn() -> u64,
    /// Is given a line, without its end, if there is something to wait for.
    pub say: &'a dyn Fn(&str),
    /// Waits.
    pub pause: &'a dyn Fn(Duration),
    /// When all that is asked of the directory or sent to it has to be over, if there is such
    /// a time.
    pub until: Option<Instant>,
    /// What the directory said last, if that is good enough for a while.
    pub answers: Option<&'a Answers>,
}

/// A DID as it is now: what there was of it here, and what was read of it after that. It is
/// handed about as a pointer, as [`Before`] is.
#[derive(Debug, Clone)]
pub struct Present {
    /// What there was here.
    pub before: Box<Before>,
    /// What was read.
    pub seen: Seen,
    /// Its operations, checked. None for a `did:web`.
    pub log: Vec<Value>,
    /// What the last of them makes of it: nothing if it has been ended, and for a `did:web`.
    pub state: Option<State>,
    /// The address of the PLC directory that said so.
    pub directory: String,
}

impl Present {
    /// The operation that is on its way, if this command made it: for one that cannot make
    /// it again, as another server signed it.
    pub fn kept_by(&self, maker: Maker) -> Option<Value> {
        let kept = self.before.operation.as_ref()?;
        (kept.maker == maker).then(|| Value::decode(kept.signed.bytes()).ok())?
    }

    /// Whether the DID has been ended.
    pub fn is_ended(&self) -> bool {
        self.state.is_none() && !self.log.is_empty()
    }
}

/// Why an identity could not be gone on with. Whatever is on its way still is.
#[derive(Debug)]
pub enum Halt {
    /// The DID could not be read, or what was read cannot be believed, or this machine's clock
    /// cannot.
    Unread(String),
    /// The store refuses it. [`Error::OnItsWay`] names the command that goes on.
    Store(Error),
    /// What was asked for cannot be done.
    Unfit(String),
}

impl fmt::Display for Halt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Halt::Unread(why) | Halt::Unfit(why) => f.write_str(why),
            Halt::Store(why) => why.fmt(f),
        }
    }
}

impl From<Error> for Halt {
    fn from(why: Error) -> Halt {
        Halt::Store(why)
    }
}

impl From<Halt> for String {
    fn from(why: Halt) -> String {
        why.to_string()
    }
}

/// How it ended for whoever carried something out.
#[derive(Debug)]
pub enum End {
    /// There was nothing to do.
    Nothing,
    /// The operation landed or never can.
    Settled(Box<Ending>),
    /// The directory said no, in these words, and all is as it was before.
    Refused(String),
    /// It is still on its way, and why. The command that made it goes on with it.
    Stays(String),
    /// Nothing is kept of it here any more, and whoever has it can still send it.
    LetGo(Maker),
}

/// The end of an operation that was on its way.
#[derive(Debug)]
pub struct Ending {
    /// The operation.
    pub operation: Box<Operation>,
    /// What became of it: it landed, was overtaken, or is dead. [`Settled::Nothing`] if
    /// somebody else has settled it or let go of it meanwhile, and it is not among the DID's
    /// operations.
    pub settled: Settled,
    /// The DID as it was read last, for that or since. The operation is not in there.
    pub now: Box<Present>,
}

/// Whether an operation is still on its way after it was settled.
pub(super) fn stays(settled: &Settled) -> bool {
    matches!(settled, Settled::Waits | Settled::InTheWay(_))
}

/// What a DID says that it did not say before, but for its rotation keys, after a colon.
fn new_in(was: &State, is: &State) -> String {
    let all = |state: &State| {
        let mut all = state.also_known_as.clone();
        let methods = state.verification_methods.iter();
        all.extend(methods.map(|(name, key)| [name, " ", key].concat()));
        let services = state.services.iter();
        all.extend(services.map(|(name, service)| [name, " ", &service.endpoint].concat()));
        all
    };
    let (mut told, before) = (String::new(), all(was));
    for one in all(is).iter().filter(|one| !before.contains(one)) {
        told.push_str(if told.is_empty() { ": " } else { ", " });
        told.push_str(&solarpds_fetch::printable(one.as_bytes(), 300));
    }
    told
}

/// What became of an operation, in a sentence or two without the last full stop.
pub fn told(did: &str, kept: &Operation, settled: &Settled, seen: &Seen) -> String {
    let what = match settled {
        Settled::Nothing => "is not on its way any more",
        Settled::Waits if kept.is_handed_out() => {
            "is on its way: whoever it was given to has not sent it yet"
        }
        Settled::InTheWay(cid) if !kept.is_to_undo(cid) => {
            "is on its way: something else was done with the DID since, which it would undo"
        }
        Settled::Waits | Settled::InTheWay(_) => {
            "is on its way: the PLC directory does not show it yet"
        }
        Settled::Landed(_) => "has landed",
        Settled::Overtaken => "has landed, and something else was done with the DID since",
        Settled::Dead {
            is_active_again: true,
        } => "can never land, and the account is active here again",
        // Another did the same before it.
        Settled::Dead { .. }
            if kept.maker.then() == Then::Arrive
                && kept.signed.state().signing_key() == seen.chain.signing_key() =>
        {
            "can never land and need not: the DID names the account's key here already, and \
             `solarpds activate` does the rest"
        }
        // Whoever did that may have taken the account, and there is little time to undo it.
        Settled::Dead { .. }
            if kept.maker.then() == Then::Leave
                && kept.followed.signing_key() != seen.chain.signing_key() =>
        {
            "can never land, and the DID names another key for the account than it had here. If \
             that was not you, `solarpds recover` has the account back, within 72 hours of it"
        }
        Settled::Dead { .. } => "can never land",
    };
    let maker = kept.maker.name();
    if stays(settled) {
        return format!(
            "the operation of `solarpds {maker}` for {did} {what}. The same command goes on with it, \
             and `solarpds {}` with `--close` takes it back",
            kept.maker.closed_by()
        );
    }
    let server = seen.chain.server().unwrap_or("no server");
    let server = solarpds_fetch::printable(server.as_bytes(), 200);
    format!("the operation of `solarpds {maker}` for {did} {what}. The DID names {server} now")
}

/// What is given for an operation that was settled so.
fn ended_so(did: &str, operation: Box<Operation>, settled: Settled, mut now: Box<Present>) -> End {
    if stays(&settled) {
        return End::Stays(told(did, &operation, &settled, &now.seen));
    }
    now.before.operation = None;
    End::Settled(Box::new(Ending {
        operation,
        settled,
        now,
    }))
}

/// The key among those of this store that ranks highest in a list of rotation keys, if one
/// is in it.
pub fn key_of_ours(store: &Store, rotation_keys: &[String]) -> Result<Option<SigningKey>, Error> {
    let ours = store.plc_rotation_keys()?;
    Ok(rotation_keys.iter().find_map(|named| {
        ours.iter()
            .find(|key| key.public().to_did_key() == *named)
            .cloned()
    }))
}

impl Settling<'_> {
    /// Reads what there is of a DID here, and then the DID, which is checked. The store is not
    /// held while that is asked.
    pub fn seen(&self, did: &str) -> Result<Box<Present>, Halt> {
        let now = (self.now)();
        let (before, time) = {
            let store = self.place.store();
            (store.before(did)?, store.latest_time(now)?)
        };
        if did.starts_with("did:web:") {
            return Ok(Box::new(Present {
                seen: own_host(did, self.read).map_err(Halt::Unread)?,
                before,
                log: Vec::new(),
                state: None,
                directory: String::new(),
            }));
        }
        let directory = match (&before.operation, &before.door) {
            (Some(kept), _) => &kept.directory,
            (None, Some(door)) if door.is_open(time) => &door.terms.directory,
            _ => self.directory,
        };
        let directory = directory.to_owned();
        let log = match self.answers {
            Some(answers) => answers.log(&directory, did, self.until, now),
            None => plc_directory::log_by(&directory, did, self.until),
        };
        let log = log.map_err(Halt::Unread)?;
        let (seen, state) =
            Seen::checked(did, &log).map_err(|e| Halt::Unread(format!("{did}: {e}")))?;
        Ok(Box::new(Present {
            before,
            seen,
            log,
            state,
            directory,
        }))
    }

    /// Has the directory itself asked next, for whoever has sent something to it or heard
    /// that somebody did.
    pub fn ask_anew(&self) {
        if let Some(answers) = self.answers {
            answers.forget();
        }
    }

    /// Counts something that goes to the directory past its last answer, where others can have
    /// it asked.
    fn may_ask(&self, did: &str) -> Result<(), String> {
        let count = |answers: &Answers| answers.count(did, (self.now)());
        self.answers.map_or(Ok(()), count)
    }

    /// Reads a DID and has `act` do something on that. If the store tells it that something
    /// changed here meanwhile, or that the answer is older than one before, it is all done
    /// anew, three times at most. Gives what was acted on.
    ///
    /// Nothing is done while the clock is known to be ahead, as the directory's answer may
    /// just have shown: a commit that is signed then, when an account becomes active or gets
    /// other keys, is one that no relay takes, nor any after it, until that time has come.
    pub fn acting(
        &self,
        did: &str,
        act: &mut dyn FnMut(&Present) -> Result<(), Halt>,
    ) -> Result<Box<Present>, Halt> {
        let mut tries = 0;
        loop {
            let now = self.seen(did)?;
            if let Some(why) = solarpds_fetch::clock::ahead() {
                return Err(Halt::Unread(why));
            }
            let why = match act(&now) {
                Ok(()) => return Ok(now),
                Err(Halt::Store(why @ (Error::Moved | Error::Behind))) => why,
                Err(why) => return Err(why),
            };
            tries += 1;
            if tries > TRIES {
                if matches!(why, Error::Moved) {
                    let heard = &mut |store: &Store| Ok(store.heard(did, &now.seen)?);
                    self.place.write(heard)?;
                }
                return Err(Halt::Store(why));
            }
            self.ask_anew();
        }
    }

    /// Has the store settle what is on its way by this answer. How old an operation is that is
    /// in the way is asked only where all hangs on that.
    ///
    /// With what was known of the DID until then: the answer is known from this on.
    fn settle_by(&self, now: &Present) -> Result<(Settled, Known), Halt> {
        let settle = |is_past| {
            let time = (self.now)();
            self.place.write(&mut |store| {
                let known = store.known(&now.before.did)?;
                let settled = store.settle(&now.before, &now.seen, is_past, time)?;
                Ok((settled, known))
            })
        };
        let (settled, known) = settle(false)?;
        let Settled::InTheWay(cid) = &settled else {
            return Ok((settled, known));
        };
        // Without an answer it stays as it is: that says no more than that nobody knows.
        let did = &now.before.did;
        let ages = self.may_ask(did);
        let ages = ages.and_then(|()| plc_directory::ages(&now.directory, did, self.until));
        let is_past = |(one, age): &(Cid, Duration)| one == cid && *age > WINDOW + TO_SPARE;
        if ages.is_ok_and(|ages| ages.iter().any(is_past)) {
            return Ok((settle(true)?.0, known));
        }
        Ok((settled, known))
    }

    /// Looks at what is on its way for a DID, and does what follows if it landed or never can.
    /// With what was read for that: the operation that was settled is in its `before`.
    ///
    /// Refused while writes are closed.
    pub fn settle(&self, did: &str) -> Result<(Settled, Box<Present>), Halt> {
        self.settle_knowing(did)
            .map(|(settled, now, _)| (settled, now))
    }

    /// The same, with what was known of the DID right before.
    pub(super) fn settle_knowing(&self, did: &str) -> Result<(Settled, Box<Present>, Known), Halt> {
        let mut settled = (Settled::Nothing, Known::default());
        let now = self.acting(did, &mut |now| {
            settled = self.settle_by(now)?;
            Ok(())
        })?;
        Ok((settled.0, now, settled.1))
    }

    /// The same for whoever is about to do something else with the account, and wants nothing
    /// to be on its way: gives the DID as it is after that. What was settled is said, and so
    /// is that somebody else changed the DID: the look would find that no more, since what is
    /// read here is known from then on.
    ///
    /// Refused if something is on its way still ([`Error::OnItsWay`]).
    pub fn ready(&self, did: &str) -> Result<Box<Present>, Halt> {
        // Each answer is held against what was known right before it. What was known at the
        // beginning would not do: another command, or the same button pressed twice, may have
        // had something land since, which is not somebody else's.
        let by_others = |now: Box<Present>, known: &Known| {
            let kept = now.before.operation.as_deref();
            if let Some(found) = changed_by_others(&now, known, kept) {
                let time = (self.now)();
                self.place.write(&mut |store| {
                    Ok(store.looked(&now.before, &now.seen, Some(&found), time)?)
                })?;
                (self.say)(&found);
            }
            Ok(now)
        };
        for _ in 0..=TRIES {
            let (settled, now, known) = self.settle_knowing(did)?;
            match &now.before.operation {
                Some(kept) if stays(&settled) => {
                    let maker = kept.maker;
                    by_others(now, &known)?;
                    return Err(Halt::Store(Error::OnItsWay(maker)));
                }
                Some(kept) => {
                    (self.say)(&told(did, kept, &settled, &now.seen));
                    // The next answer finds that written down, and it is said then.
                    self.others_since(kept, &now)?;
                }
                // Keys that had waited may be in use since.
                None => {
                    let before = self.place.store().before(did)?;
                    if before == now.before {
                        return by_others(now, &known);
                    }
                    // What was read is known by now, so the next answer would not be held
                    // against what was known before it.
                    let now = Present { before, ..*now };
                    if let Some(was) = &known.chain {
                        self.note_others(&now, was, now.before.operation.as_deref())?;
                    }
                }
            }
        }
        Err(Halt::Store(Error::Moved))
    }

    /// Checks an operation against the DID as it was read, and keeps it for `by`. What
    /// [`Signed::checked`] and [`Store::keep`] refuse is refused.
    ///
    /// For one that is not sent from here this is all. What is sent goes by
    /// [`Settling::carry_out`].
    pub fn keep(
        &self,
        now: &Present,
        operation: &Value,
        by: By<'_>,
    ) -> Result<Box<Operation>, Halt> {
        let signed = Signed::checked(&now.log, operation)
            .map_err(|e| Halt::Unfit(format!("the operation for {}: {e}", now.before.did)))?;
        let time = (self.now)();
        self.place.write(&mut |store| {
            Ok(store.keep(&now.before, &now.seen, &signed, by, &now.directory, time)?)
        })
    }

    /// Makes an operation, keeps it, sends it and reads back what became of it. What is on its
    /// way already is settled before.
    ///
    /// `make` is given the DID as it is, once for each time that this has to begin anew. It
    /// gives the signed operation, or nothing if the DID is as it should be. An operation that
    /// the same command kept before is in there ([`Present::kept_by`]). If it makes the very
    /// same again, that one is sent again. If it makes another, that one takes its place
    /// where [`Store::keep`] lets it.
    ///
    /// An arrival or a leave that has landed meanwhile is the end, and nothing is made. If
    /// nothing is made for a change, the store has the handle and the document of an active
    /// account as the DID has them, whoever changed it.
    pub fn carry_out(
        &self,
        did: &str,
        by: By<'_>,
        make: &mut dyn FnMut(&Present) -> Result<Option<Value>, String>,
    ) -> Result<End, Halt> {
        let maker = by.maker();
        let mut ended = None;
        let mut kept = None;
        let now = self.acting(did, &mut |now| {
            if let Some(there) = &now.before.operation {
                let (settled, _) = self.settle_by(now)?;
                if !stays(&settled) {
                    (self.say)(&told(did, there, &settled, &now.seen));
                    self.others_since(there, now)?;
                    let is_over =
                        maker.then() != Then::Change && matches!(settled, Settled::Landed(_));
                    let is_own = there.maker == maker;
                    ended = is_own.then(|| (there.clone(), settled));
                    if is_own && is_over {
                        return Ok(());
                    }
                    // It is another DID by now.
                    return Err(Halt::Store(Error::Moved));
                }
            }
            let there = now.before.operation.as_ref();
            let Some(operation) = make(now).map_err(Halt::Unfit)? else {
                // All is as it should be, and would not stay so. The same once more is no help.
                if let Some(there) = there {
                    return Err(Halt::Unfit(format!(
                        "{did} says all of that already, and an operation of `solarpds {}` that \
                         is on its way may still undo it: `solarpds {}` with `--close` takes that \
                         back",
                        there.maker.name(),
                        there.maker.closed_by()
                    )));
                }
                // But for what the store has of it, if another program changed it.
                let is_here = now.before.account == Here::Active;
                if maker.then() == Then::Change && is_here && now.before.is_named_by(&now.seen) {
                    let time = (self.now)();
                    self.place
                        .write(&mut |store| Ok(store.take_up(&now.before, &now.seen, time)?))?;
                }
                return Ok(());
            };
            let new = self.keep(now, &operation, by)?;
            let is_first = there.is_none_or(|there| there.signed.cid() != new.signed.cid());
            kept = Some((new, is_first));
            Ok(())
        })?;
        Ok(match (kept, ended) {
            (Some((kept, is_first)), _) => self.send(did, kept, is_first)?,
            (None, Some((kept, settled))) => ended_so(did, kept, settled, now),
            (None, None) => End::Nothing,
        })
    }

    /// Goes on with what is on its way, whatever made it: settles it, or sends the same bytes
    /// again and reads back. One that somebody else has to send is not sent. If somebody else
    /// changed the DID before it was over, [`Settling::ready`] says so afterwards.
    pub fn go_on(&self, did: &str) -> Result<End, Halt> {
        self.go_on_if(did, &|_, _| Ok(()))
    }

    /// The same where nobody is there to be asked. An operation outranks what somebody did since
    /// with a lower key, a move to another server among it, and would undo that if it were sent
    /// again. That is refused, unless it was made for that.
    pub(crate) fn go_on_unasked(&self, did: &str) -> Result<End, Halt> {
        self.go_on_if(did, &|kept, settled| match settled {
            Settled::InTheWay(cid) if !kept.is_to_undo(cid) => Err(Halt::Unfit(format!(
                "somebody has changed {did} since the last change that was asked for here, which is \
                 still on its way and would undo theirs if it were sent again. Whoever runs this \
                 server looks at it with `solarpds plc look`, and takes the old one back with \
                 `solarpds {}` and `--close`",
                kept.maker.closed_by()
            ))),
            _ => Ok(()),
        })
    }

    /// The same, if `may` lets it send what is on its way still.
    fn go_on_if(
        &self,
        did: &str,
        may: &dyn Fn(&Operation, &Settled) -> Result<(), Halt>,
    ) -> Result<End, Halt> {
        let (settled, mut now) = self.settle(did)?;
        match now.before.operation.take() {
            None => Ok(End::Nothing),
            Some(kept) if !stays(&settled) => {
                self.others_since(&kept, &now)?;
                Ok(ended_so(did, kept, settled, now))
            }
            Some(kept) if kept.is_handed_out() => Ok(ended_so(did, kept, settled, now)),
            Some(kept) => {
                may(&kept, &settled)?;
                self.send(did, kept, false)
            }
        }
    }

    /// Writes down that somebody else changed the DID since an operation was made that is over
    /// now, and gives that. Not if it was to have the account arrive and is not what did: what is
    /// done with a DID whose account is elsewhere is nothing that this store was to know. The DID
    /// named another key by then than the account has here.
    fn others_since(&self, kept: &Operation, now: &Present) -> Result<Option<String>, Halt> {
        let mut links = now.seen.chain.links().iter();
        let was_elsewhere = kept.followed.signing_key() != now.before.signing_key().as_deref();
        if kept.maker.then() == Then::Arrive
            && was_elsewhere
            && links.all(|link| link.cid != *kept.signed.cid())
        {
            return Ok(None);
        }
        // The account is active or has other keys since, by what was settled.
        let mut now = now.clone();
        now.before = self.place.store().before(&now.before.did)?;
        self.note_others(&now, &kept.followed, Some(kept))
    }

    /// Sends what is kept, and reads back.
    fn send(&self, did: &str, kept: Box<Operation>, is_first: bool) -> Result<End, Halt> {
        let is_kept = is_first
            || self.place.write(&mut |store| {
                let before = store.before(did)?;
                let is_it = |there: &Operation| there.signed.cid() == kept.signed.cid();
                Ok(before.operation.as_deref().is_some_and(is_it) && store.send_again(&before)?)
            })?;
        // What is not kept any more is not sent. What became of it is read all the same.
        let refused = match is_kept.then(|| self.submit(did, &kept, kept.signed.bytes())) {
            None | Some(Ok(()) | Err(SubmitError::Unknown(_))) => None,
            Some(Err(SubmitError::Refused(why))) => Some(why),
            Some(Err(SubmitError::NotSent(why))) => return Ok(End::Stays(why)),
        };
        let (settled, now) = match self.read_back(did, &kept) {
            Ok(found) => found,
            Err(why) => return Ok(End::Stays(refused.unwrap_or_else(|| why.to_string()))),
        };
        let Some(why) = refused.filter(|_| stays(&settled)) else {
            // If it was settled by another command, what follows it may be that one's own.
            if !stays(&settled) && now.before.operation.is_some() {
                self.others_since(&kept, &now)?;
            }
            return Ok(ended_so(did, kept, settled, now));
        };
        let is_as_it_was = match &settled {
            Settled::InTheWay(cid) => kept.is_to_undo(cid),
            settled => *settled == Settled::Waits,
        };
        if !is_first || !is_as_it_was {
            return Ok(End::Stays(why));
        }
        let time = (self.now)();
        let is_gone = self
            .place
            .write(&mut |store| Ok(store.not_taken(&now.before, &now.seen, time)?))?;
        if is_gone {
            return Ok(End::Refused(why));
        }
        if kept.maker.then() != Then::Leave {
            return Ok(End::Stays(why));
        }
        // That the account is active again hangs on it, so the no is made one that holds: by
        // an operation in the place where this one would be.
        Ok(match self.take_back(did, false, None, false) {
            Ok(End::Settled(ending)) => match ending.settled {
                Settled::Dead { is_active_again } if is_active_again == kept.was_active => {
                    End::Refused(why)
                }
                _ => End::Settled(ending),
            },
            Ok(End::Stays(_)) | Err(_) => End::Stays(why),
            Ok(other) => other,
        })
    }

    /// Sends an operation to the directory that another is for.
    fn submit(&self, did: &str, kept: &Operation, bytes: &[u8]) -> Result<(), SubmitError> {
        let operation = Value::decode(bytes).map_err(|e| SubmitError::NotSent(e.to_string()))?;
        self.may_ask(did).map_err(SubmitError::NotSent)?;
        plc_directory::submit_by(&kept.directory, did, &operation, self.until)
    }

    /// Settles until it is known what became of an operation that is kept, or was a moment
    /// ago, or the last of the pauses is over.
    fn read_back(&self, did: &str, kept: &Operation) -> Result<(Settled, Box<Present>), Halt> {
        let cid = kept.signed.cid();
        self.ask_anew();
        let mut found = self.settle(did);
        for (n, wait) in PAUSES.into_iter().enumerate() {
            let is_known = match &found {
                Ok((settled, _)) => !stays(settled),
                Err(Halt::Unread(_) | Halt::Store(Error::Moved | Error::Behind)) => false,
                Err(_) => true,
            };
            if is_known {
                break;
            }
            if n == 0 {
                (self.say)(&format!(
                    "waiting for the PLC directory to show what was sent for {did}"
                ));
            }
            (self.pause)(wait);
            self.ask_anew();
            found = self.settle(did);
        }
        let (settled, now) = found?;
        match &now.before.operation {
            Some(there) if there.signed.cid() == cid => Ok((settled, now)),
            Some(there) => Err(Halt::Store(Error::OnItsWay(there.maker))),
            // Somebody else has settled it, and has done what follows. If it landed it may be
            // something else again by now.
            None => {
                let is_active = now.before.account == Here::Active;
                let is_named = now.before.is_named_by(&now.seen);
                let is_so = match kept.maker.then() {
                    Then::Arrive => is_active && is_named,
                    Then::Leave => !is_active && !is_named,
                    Then::Change => is_named,
                };
                let mut links = now.seen.chain.links().iter();
                let settled = match links.any(|link| link.cid == *cid) {
                    true if is_so => Settled::Landed(Done::default()),
                    true => Settled::Overtaken,
                    false => Settled::Nothing,
                };
                Ok((settled, now))
            }
        }
    }

    /// Gives up what is on its way, for `--close`: of `plc change` if `is_change`, and else of
    /// what moves an account, whose door is closed with it. Whatever landed meanwhile is done
    /// with, and [`End::Settled`] says so.
    ///
    /// An operation that has the account arrive is let go of. For any other the directory is
    /// sent one that says what was so before, by the same key, so that the one that is on its
    /// way can never land. `key` is the one that signed it, if that is none of this store's.
    /// Only once the directory shows it is all as it was. `forget` lets go of the operation if
    /// that cannot be had, and of whatever is kept that does not read.
    ///
    /// The directory need not answer where nothing or an arrival is on its way.
    ///
    /// Refused if another command's operation is on its way ([`Error::OnItsWay`]).
    pub fn take_back(
        &self,
        did: &str,
        is_change: bool,
        key: Option<&SigningKey>,
        forget: bool,
    ) -> Result<End, Halt> {
        let let_go = &mut |store: &Store| Ok(store.let_go_of_odd(did)?);
        if forget && self.place.write(let_go)? {
            (self.say)(&format!(
                "what was kept of {did} and its way could not be read, and is gone"
            ));
        }
        if self.place.store().before(did)?.operation.is_none() {
            return self.let_go(did, is_change, false);
        }
        let (settled, mut now) = match self.settle(did) {
            Err(why @ (Halt::Unread(_) | Halt::Store(Error::Behind))) => {
                let is_it = |maker: Maker| (maker.then() == Then::Change) == is_change;
                return match self.let_go(did, is_change, forget) {
                    // This one cannot be done without.
                    Err(Halt::Store(Error::OnItsWay(maker))) if is_it(maker) => Err(why),
                    done => done,
                };
            }
            found => found?,
        };
        let Some(kept) = now.before.operation.take() else {
            return self.let_go(did, is_change, false);
        };
        if !stays(&settled) {
            if let Some(found) = self.others_since(&kept, &now)? {
                (self.say)(&found);
            }
            self.let_go(did, is_change, false)?;
            return Ok(ended_so(did, kept, settled, now));
        }
        if (kept.maker.then() == Then::Change) != is_change {
            return Err(Halt::Store(Error::OnItsWay(kept.maker)));
        }
        if kept.maker.then() == Then::Arrive {
            return self.let_go(did, is_change, false);
        }
        let undoing = self.undoing(&now, &kept, key);
        let undoing = match undoing {
            Err(_) if forget => return self.let_go(did, is_change, true),
            undoing => undoing?,
        };
        let sent = self.submit(did, &kept, &undoing);
        let found = match &sent {
            Err(SubmitError::NotSent(_)) => Ok((settled, now)),
            _ => self.read_back(did, &kept),
        };
        match found {
            Ok((settled, now)) if !stays(&settled) => {
                self.let_go(did, is_change, false)?;
                Ok(ended_so(did, kept, settled, now))
            }
            _ if forget => self.let_go(did, is_change, true),
            Err(why) => Ok(End::Stays(why.to_string())),
            Ok((settled, now)) => Ok(End::Stays(match sent {
                Err(why) => why.to_string(),
                Ok(()) => told(did, &kept, &settled, &now.seen),
            })),
        }
    }

    /// The operation that takes back one that is on its way: it follows the same one, and is
    /// signed by the same key, so that only one of the two can ever land. It says what the DID
    /// said when that was kept, or what it says now if somebody has done something else since
    /// and left its keys as they were. Of other keys nobody here knows whose they are: that is
    /// undone. Either is said, since nothing here tells of what was done after this. The same
    /// bytes each time that it is made of the same.
    fn undoing(
        &self,
        now: &Present,
        kept: &Operation,
        key: Option<&SigningKey>,
    ) -> Result<Vec<u8>, Halt> {
        let unfit = |why: &str| Halt::Unfit(why.to_owned());
        let prev = kept.signed.prev();
        let up_to = |cid: &Cid| {
            let is_it = |op: &Value| plc::cid(op).as_ref() == Some(cid);
            let at = now.log.iter().position(is_it)?;
            now.log.get(..=at)
        };
        // One that follows an earlier operation was to undo the later ones, and this is not to.
        let last = kept.followed.links().last();
        let was = last.and_then(|last| up_to(&last.cid));
        let was = was.and_then(|log| plc::check_log(&now.before.did, log).ok()?);
        let mut was = was.ok_or_else(|| unfit("the operation follows none that can be read"))?;
        if now.seen.chain.links().last() != last {
            let has_its_keys = |state: &&State| {
                state.signing_key() == was.signing_key() && state.rotation_keys == was.rotation_keys
            };
            let did = &now.before.did;
            let what = match now.state.as_ref().filter(has_its_keys) {
                Some(state) => {
                    let new = new_in(&was, state);
                    was = state.clone();
                    format!(
                        "{did} was changed since that was made, and to take it back leaves it so{new}"
                    )
                }
                None => {
                    format!("to take it back undoes what was done with {did} since it was made")
                }
            };
            (self.say)(&format!(
                "{what}. If that was not you, somebody has one of its keys, or a copy of this \
                 store: solarpds plc change --new-keys"
            ));
        }
        let listed = up_to(prev).and_then(<[Value]>::last);
        let listed = listed.map(plc::rotation_keys).unwrap_or_default();
        let named = listed.get(usize::from(kept.signed.place()));
        let is_named = |key: &SigningKey| Some(&key.public().to_did_key()) == named;
        let ours = self.place.store().plc_rotation_keys()?;
        let mut keys = key.into_iter().chain(&ours);
        let key = keys.find(|key| is_named(key)).ok_or_else(|| {
            unfit(
                "the key that signed the operation is not here: give the same `--key` again, or, \
                 if its file is gone, let go of the operation with `--close --forget`",
            )
        })?;
        let mut bytes = Vec::new();
        let signed = plc::sign(&was.operation(Some(prev)), key);
        if !signed.is_some_and(|signed| signed.encode(&mut bytes)) {
            return Err(unfit("the operation that takes it back cannot be written"));
        }
        Ok(bytes)
    }

    /// Has the store let go of what is on its way and close the door. If it is about a change
    /// and none is on its way, nothing is done.
    fn let_go(&self, did: &str, is_change: bool, forget: bool) -> Result<End, Halt> {
        self.place.write(&mut |store| {
            let before = store.before(did)?;
            let kept = before.operation.as_ref().map(|kept| kept.maker);
            match kept {
                Some(maker) if (maker.then() == Then::Change) != is_change => {
                    return Err(Halt::Store(Error::OnItsWay(maker)));
                }
                None if is_change => {}
                _ => store.close_door(&before, forget)?,
            }
            Ok(kept.map_or(End::Nothing, End::LetGo))
        })
    }
}
