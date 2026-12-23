//! What has to be read from other servers, and how much of that is done at
//! once.
//!
//! Anyone on the internet can have this server ask another: naming an app
//! by the address of its document is all it takes. So each of those
//! requests waits for a turn, of which there are few, and one network has
//! no more than its share of them. What was read is kept for a while in a
//! [`Cache`], which is as small as the number of apps one person uses.

use super::{Memory, hold};
use std::cmp::Ordering;
use std::net::IpAddr;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// What is wanted of another server, which says how much of it is read and
/// what it must say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// The document an app describes itself in: JSON, and said to be.
    Document,
    /// The keys an app signs with, which some servers give another type.
    Keys,
    /// The document of a DID.
    Identity,
    /// A record from a repo with the proof that it is there, as a CAR file.
    Record,
}

impl Wanted {
    /// The most bytes of it that are read.
    pub fn most(self) -> usize {
        match self {
            Wanted::Document | Wanted::Keys => 32 * 1024,
            Wanted::Identity => 64 * 1024,
            Wanted::Record => 256 * 1024,
        }
    }
}

/// Why something could not be had from another server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// It could not be reached, or gave no whole answer in time, or is on a
    /// network of this server's own, where nothing is asked. The reason is
    /// for the log. A client is not told it: what this server can reach and
    /// what it cannot, and what its names stand for at home, is not a
    /// stranger's business.
    Unreachable(String),
    /// It answered with this status, and not 200.
    Status(u16),
    /// It is not to be asked, or what it gave is not what was wanted.
    Unfit(&'static str),
}

/// How other servers are asked, for whoever makes an app whose own could not
/// be reached. It is the same for every address, so it tells a stranger
/// nothing of the network this server is on.
pub(crate) const HOW_ASKED: &str =
    "this server asks over TLS 1.3 only, on port 443, at public addresses, and does not wait long";

/// The way to other servers. The network, but for a test, which has its own.
pub trait Outside: Send + Sync {
    /// What is at `url`, an address a stranger may have chosen: the body of
    /// an answer whose status is 200, no longer than [`Wanted::most`]. It is
    /// given up on at `until`, and not begun if that has passed.
    fn get(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble>;

    /// The TXT records of a name, of which there may be none, each in one
    /// piece. The same goes for `until`.
    fn texts(&self, name: &str, until: Instant) -> Result<Vec<String>, Trouble>;

    /// Asks with a head and a body. Whatever is answered is given back; only
    /// what did not come is an error. The same goes for `until`.
    fn ask(&self, ask: &Ask<'_>, until: Instant) -> Result<Told, Trouble> {
        let _ = (ask, until);
        Err(Trouble::Unreachable(
            "there is no way to ask that here".into(),
        ))
    }
}

/// A request that says who sends it, as a space's notices do, or that has a
/// body.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    /// `GET` or `POST`.
    pub method: &'static str,
    /// Where. `https`, on port 443, at a public name.
    pub url: &'a str,
    /// The `Authorization` header.
    pub authorization: Option<&'a str>,
    /// The body, which is JSON. None is sent if it is empty.
    pub json: &'a [u8],
}

/// What was answered, whatever its status.
#[derive(Debug, Clone)]
pub struct Told {
    /// The status.
    pub status: u16,
    /// The `Retry-After` header, if it is a number of seconds.
    pub retry_after: Option<u64>,
    /// The body, of no more than [`MAX_TOLD`] bytes.
    pub body: Vec<u8>,
}

/// The longest body of an answer to an [`Ask`].
pub const MAX_TOLD: usize = 64 * 1024;

/// The real one.
pub(crate) struct Network;

/// The most of a reason that goes to the log, in characters. Some of them
/// have in them what the other server sent.
const MAX_REASON: usize = 300;

/// What is said of a request that failed.
///
/// A name that gives a private address is not told apart from one that gives
/// none. Told of the difference, a stranger could go through the names there
/// may be on a home network and learn which there are.
fn trouble(error: &solarpds_fetch::Error) -> Trouble {
    match error {
        solarpds_fetch::Error::Url => Trouble::Unfit("its address is not one this server asks"),
        solarpds_fetch::Error::TooLarge => Trouble::Unfit("it is too large"),
        other => Trouble::Unreachable(solarpds_fetch::printable(
            other.to_string().as_bytes(),
            MAX_REASON,
        )),
    }
}

/// The body of an answer, if the answer is what was wanted.
fn body(answer: solarpds_fetch::Answer, wanted: Wanted) -> Result<Vec<u8>, Trouble> {
    if answer.status != 200 {
        return Err(Trouble::Status(answer.status));
    }
    if answer.body.len() > wanted.most() {
        return Err(Trouble::Unfit("it is too large"));
    }
    // Nothing here asks for that, and some hosts do it all the same.
    if answer
        .header("content-encoding")
        .is_some_and(|given| !given.trim().eq_ignore_ascii_case("identity"))
    {
        return Err(Trouble::Unfit("it is compressed"));
    }
    // Many sites answer any address with a page of theirs, and any file a
    // stranger can put on one could be a client's document. The reference
    // asks for this too.
    if wanted == Wanted::Document
        && !answer.header("content-type").is_some_and(|given| {
            let given = given.split(';').next().unwrap_or_default().trim();
            given.eq_ignore_ascii_case("application/json")
        })
    {
        return Err(Trouble::Unfit("its content type is not application/json"));
    }
    Ok(answer.body)
}

impl Outside for Network {
    fn get(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        let accept = match wanted {
            Wanted::Document | Wanted::Keys => "application/json",
            Wanted::Identity => "application/did+ld+json, application/json",
            Wanted::Record => "application/vnd.ipld.car",
        };
        let limits = solarpds_fetch::Limits {
            // The head is counted with the body.
            max_answer: wanted.most() + 16 * 1024,
            deadline: Some(until),
            ..solarpds_fetch::Limits::default()
        };
        let accept = [("accept", accept)];
        solarpds_fetch::request_public("GET", url, &accept, &[], &limits)
            .map_err(|e| trouble(&e))
            .and_then(|answer| body(answer, wanted))
    }

    fn texts(&self, name: &str, until: Instant) -> Result<Vec<String>, Trouble> {
        solarpds_fetch::txt(name, until).map_err(|e| trouble(&e))
    }

    fn ask(&self, ask: &Ask<'_>, until: Instant) -> Result<Told, Trouble> {
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_TOLD + 16 * 1024,
            deadline: Some(until),
            ..solarpds_fetch::Limits::default()
        };
        let mut headers = vec![("accept", "application/json")];
        if !ask.json.is_empty() {
            headers.push(("content-type", "application/json"));
        }
        if let Some(authorization) = ask.authorization {
            headers.push(("authorization", authorization));
        }
        let answer =
            solarpds_fetch::request_public(ask.method, ask.url, &headers, ask.json, &limits)
                .map_err(|e| trouble(&e))?;
        Ok(Told {
            status: answer.status,
            retry_after: answer
                .header("retry-after")
                .and_then(|v| v.trim().parse().ok()),
            body: answer.body,
        })
    }
}

/// The turns anyone may have at once. A turn is mostly waiting and takes
/// little, and what is read in one is taken apart one at a time. With
/// fewer, a few networks that name servers which never answer could keep the
/// person who lives here from signing in to an app that is new to them.
const TURNS: usize = 8;
/// The turns there are, one of them only for who has a session here:
/// strangers must not be able to keep an app from refreshing.
const ALL_TURNS: usize = TURNS + 1;
// Nor must names that never answer leave that one turn without a lookup. One
// can hang for longer than the turn it was asked in, through the next and
// into the one after.
const _: () = assert!(solarpds_fetch::MAX_LOOKUPS >= 3 * (ALL_TURNS + FOR_SPACES.all + SENDERS));
/// How many may wait for a turn at once, each holding a connection.
const WAITING: usize = 8;
/// How many of those may be from one network.
const WAITING_EACH: usize = 2;
/// How long one waits for a turn.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long everything asked in one turn may take, together. Reading one
/// permission set takes three requests.
const WHOLE_TURN: Duration = Duration::from_secs(20);
/// How much of a turn has to be left when something is first asked for, if
/// its not coming is to be held against it.
const FAIR: Duration = Duration::from_secs(10);
/// How many turns one network may have in [`WINDOW_MS`].
const SHARE: u32 = 30;
/// How long its turns may take in that time, together, in milliseconds.
/// Most take a second or two. This is for five that nobody answers in. One
/// begun just before that is still let finish, so it is two minutes at the
/// most, and it takes twenty networks to hold every turn all the time.
const SHARE_MS: u64 = 100 * 1000;
/// The time a network's turns are counted over, in milliseconds.
const WINDOW_MS: u64 = 5 * 60 * 1000;
/// The most networks counted at once.
const NETWORKS: usize = 256;

/// Whose request it is that another server has to be asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Asker {
    /// The network it came from, or `None` where that cannot be told, which
    /// counts as one network.
    pub from: Option<IpAddr>,
    /// Whether it came with what only an app someone here is signed in to
    /// has. To name such an app is not enough: anyone can, and would learn
    /// from being treated otherwise which apps the people here use.
    pub signed_in: bool,
}

/// How many turns there are, and for whom.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds {
    /// All of them.
    pub all: usize,
    /// Those that anyone may have.
    pub strangers: usize,
    /// How many may wait for one.
    pub waiting: usize,
    /// How many of those from one network.
    pub waiting_each: usize,
}

impl Default for Bounds {
    fn default() -> Bounds {
        SIGNING_IN
    }
}

/// For signing in.
pub(crate) const SIGNING_IN: Bounds = Bounds {
    all: ALL_TURNS,
    strangers: TURNS,
    waiting: WAITING,
    waiting_each: WAITING_EACH,
};

/// For spaces, apart, so that a crowd at one does not shut the other.
pub(crate) const FOR_SPACES: Bounds = Bounds {
    all: 4,
    strangers: 4,
    waiting: 2,
    waiting_each: 1,
};

/// How many notices are on their way at once.
pub(crate) const SENDERS: usize = 4;

/// Who is asking other servers, and who asked lately.
pub(crate) struct Turns {
    /// The two lists.
    state: Mutex<Asking>,
    /// Rung whenever a turn is given back.
    freed: Condvar,
}

/// What [`Turns`] keeps.
#[derive(Default)]
struct Asking {
    /// How many there are.
    bounds: Bounds,
    /// Who has a turn.
    running: Vec<Asker>,
    /// Who waits for one.
    waiting: Vec<Asker>,
    /// What each network has had lately.
    counts: Vec<Count>,
}

/// What one network has had.
struct Count {
    /// The network.
    from: Option<IpAddr>,
    /// When the count began, by the memory's clock.
    began: u64,
    /// How many turns it asked for since.
    turns: u32,
    /// How long those it had took, in milliseconds.
    took: u64,
}

impl Asking {
    /// Whether `asker` could have a turn now. A network has one at a time,
    /// and one more for who has a session.
    fn has_room(&self, asker: Asker) -> bool {
        let strangers = self.running.iter().filter(|other| !other.signed_in);
        self.running.len() < self.bounds.all
            && (asker.signed_in || strangers.count() < self.bounds.strangers)
            && !self.running.contains(&asker)
    }

    /// Whether `asker` may wait for a turn.
    fn may_wait(&self, asker: Asker) -> bool {
        let own = self.waiting.iter().filter(|other| **other == asker);
        self.waiting.len() < self.bounds.waiting && own.count() < self.bounds.waiting_each
    }

    /// Counts a turn for a network, unless it has had its share.
    fn count(&mut self, from: Option<IpAddr>, now_ms: u64) -> bool {
        self.counts
            .retain(|count| now_ms.saturating_sub(count.began) < WINDOW_MS);
        if let Some(count) = self.counts.iter_mut().find(|count| count.from == from) {
            count.turns += 1;
            return count.turns <= SHARE && count.took < SHARE_MS;
        }
        // With this many networks asking, the one counted for longest makes
        // room. It is the turns that hold off a crowd.
        if self.counts.len() >= NETWORKS {
            let oldest = (0..self.counts.len())
                .min_by_key(|at| self.counts.get(*at).map_or(u64::MAX, |count| count.began));
            if let Some(oldest) = oldest {
                self.counts.swap_remove(oldest);
            }
        }
        self.counts.push(Count {
            from,
            began: now_ms,
            turns: 1,
            took: 0,
        });
        true
    }

    /// Whether a network's turns have taken as long as they may.
    fn has_had_its_time(&self, from: Option<IpAddr>) -> bool {
        self.counts
            .iter()
            .any(|count| count.from == from && count.took >= SHARE_MS)
    }

    /// Takes `who` out of a list, once.
    fn leave(list: &mut Vec<Asker>, who: Asker) {
        if let Some(at) = list.iter().position(|other| *other == who) {
            list.swap_remove(at);
        }
    }
}

/// Why there was no turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoTurn {
    /// Everyone's turns are taken.
    Busy,
    /// This network has had its share.
    TooOften,
}

/// A turn to ask other servers, given back when dropped.
pub(crate) struct Turn<'a> {
    /// Where it goes back to.
    turns: &'a Turns,
    /// Who has it.
    asker: Asker,
    /// When it began.
    began: Instant,
    /// When everything asked in it must be over.
    until: Instant,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let took = u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut state = hold(&self.turns.state);
        Asking::leave(&mut state.running, self.asker);
        let from = self.asker.from;
        if !self.asker.signed_in
            && let Some(count) = state.counts.iter_mut().find(|count| count.from == from)
        {
            count.took = count.took.saturating_add(took);
        }
        drop(state);
        self.turns.freed.notify_all();
    }
}

impl Turns {
    /// Nobody asking.
    pub(crate) fn new() -> Turns {
        Turns::within(SIGNING_IN)
    }

    /// The same, with other bounds.
    pub(crate) fn within(bounds: Bounds) -> Turns {
        Turns {
            state: Mutex::new(Asking {
                bounds,
                ..Asking::default()
            }),
            freed: Condvar::new(),
        }
    }

    /// Waits for a turn, for a moment.
    fn take(&self, asker: Asker, now_ms: u64) -> Result<Turn<'_>, NoTurn> {
        let mut state = hold(&self.state);
        if !asker.signed_in && !state.count(asker.from, now_ms) {
            return Err(NoTurn::TooOften);
        }
        if !state.has_room(asker) {
            if !state.may_wait(asker) {
                return Err(NoTurn::Busy);
            }
            state.waiting.push(asker);
            let (woken, _) = self
                .freed
                .wait_timeout_while(state, PATIENCE, |state| !state.has_room(asker))
                .unwrap_or_else(PoisonError::into_inner);
            state = woken;
            Asking::leave(&mut state.waiting, asker);
            if !state.has_room(asker) {
                return Err(NoTurn::Busy);
            }
            // The turn it waited for the end of can have been the last of its
            // network's share.
            if !asker.signed_in && state.has_had_its_time(asker.from) {
                return Err(NoTurn::TooOften);
            }
        }
        state.running.push(asker);
        let began = Instant::now();
        Ok(Turn {
            turns: self,
            asker,
            began,
            until: began + WHOLE_TURN,
        })
    }
}

/// Why something could not be had, with the reasons on this side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Missing {
    /// The other server's fault, or the fault of whoever gave its address.
    Theirs(Trouble),
    /// Nothing is wrong but the moment.
    NoTurn(NoTurn),
}

impl From<NoTurn> for Missing {
    fn from(why: NoTurn) -> Missing {
        Missing::NoTurn(why)
    }
}

/// Everything one request needs from other servers. It takes a turn when
/// the first of it is asked for, and has that one until it is dropped, so
/// that a request which has begun is not left half way for want of another.
/// It must not be kept while the store is taken: see [`super::Office::app`].
pub(crate) struct Errand<'a> {
    /// The memory, which has the way out.
    memory: &'a Memory,
    /// The turns it takes one of, or `None` for the server's own errands,
    /// which have a time and no turn: see [`Errand::own`].
    turns: Option<&'a Turns>,
    /// When one of the server's own must be over.
    own_until: Option<Instant>,
    /// Who asks.
    asker: Asker,
    /// When it began, by the memory's clock. What it reads is dated by this
    /// and not by when it came, so that nothing is ever thought newer than
    /// it is.
    began_ms: u64,
    /// The turn, once there is one.
    turn: Option<Turn<'a>>,
}

impl<'a> Errand<'a> {
    /// An errand for a request from the network `from` that anyone could
    /// have made, with nothing asked yet.
    pub(crate) fn new(memory: &'a Memory, from: Option<IpAddr>) -> Errand<'a> {
        Errand {
            memory,
            turns: Some(&memory.turns),
            own_until: None,
            asker: Asker {
                from,
                signed_in: false,
            },
            began_ms: memory.now_ms(),
            turn: None,
        }
    }

    /// The same for a request that came with what only an app someone here
    /// is signed in to has.
    pub(crate) fn signed_in(memory: &'a Memory, from: Option<IpAddr>) -> Errand<'a> {
        let mut errand = Errand::new(memory, from);
        errand.asker.signed_in = true;
        errand
    }

    /// An errand for a request about a space, which takes one of the turns
    /// kept for those.
    pub(crate) fn for_spaces(memory: &'a Memory, from: Option<IpAddr>) -> Errand<'a> {
        let mut errand = Errand::new(memory, from);
        errand.turns = Some(&memory.space_turns);
        errand
    }

    /// One of the server's own, which nobody asked for: a notice. How many
    /// run at once is for the notifier to say.
    pub(crate) fn own(memory: &'a Memory, until: Instant) -> Errand<'a> {
        let mut errand = Errand::new(memory, None);
        errand.turns = None;
        errand.own_until = Some(until);
        errand
    }

    /// The memory it is run from.
    pub(crate) fn memory(&self) -> &'a Memory {
        self.memory
    }

    /// When it began, by the memory's clock.
    pub(crate) fn began_ms(&self) -> u64 {
        self.began_ms
    }

    /// Says in the log why `what` could not be reached, unless a good deal
    /// has been said of that lately. Whoever asked is not told: they could
    /// learn from it what there is on the network this server is on.
    pub(crate) fn unreachable(&self, what: &str, why: &str) {
        let line = hold(&self.memory.said).line(what, why, self.began_ms);
        if let Some(line) = line {
            crate::respond::log(format_args!("{line}"));
        }
    }

    /// Whether what is asked for from here on has a fair part of the turn.
    /// If it has not, and does not come, that may be the fault of what was
    /// asked for before it, and is not to be remembered: a request that
    /// names first a server that never answers, and then someone else's
    /// permission set, would leave that set refused to everyone.
    pub(crate) fn has_time(&self) -> bool {
        self.turn
            .as_ref()
            .is_none_or(|turn| turn.until.saturating_duration_since(Instant::now()) >= FAIR)
    }

    /// Waits for a turn, if it has none yet, and says when it must be over.
    /// While it waited somebody else may have read what it was going to:
    /// the caller looks in its cache once more.
    pub(crate) fn begin(&mut self) -> Result<Instant, NoTurn> {
        if let Some(turn) = &self.turn {
            return Ok(turn.until);
        }
        let Some(turns) = self.turns else {
            return Ok(self.own_until.unwrap_or_else(Instant::now));
        };
        let turn = turns.take(self.asker, self.began_ms)?;
        let until = turn.until;
        self.turn = Some(turn);
        Ok(until)
    }

    /// What is at `url`. See [`Outside::get`].
    pub(crate) fn get(&mut self, url: &str, wanted: Wanted) -> Result<Vec<u8>, Missing> {
        let until = self.begin()?;
        self.memory
            .outside
            .get(url, wanted, until)
            .map_err(Missing::Theirs)
    }

    /// Asks with a head and a body, for no longer than `most` and what is
    /// left of the turn. See [`Outside::ask`].
    pub(crate) fn ask(&mut self, ask: &Ask<'_>, most: Duration) -> Result<Told, Missing> {
        let until = self.begin()?.min(Instant::now() + most);
        self.memory.outside.ask(ask, until).map_err(Missing::Theirs)
    }

    /// The TXT records of `name`. See [`Outside::texts`].
    pub(crate) fn texts(&mut self, name: &str) -> Result<Vec<String>, Missing> {
        let until = self.begin()?;
        self.memory
            .outside
            .texts(name, until)
            .map_err(Missing::Theirs)
    }
}

/// The most lines about what could not be reached that go to the log in
/// [`WINDOW_MS`], whoever asked for it.
const LINES: u32 = 10;

/// The most of an address that goes to the log, in bytes.
const MAX_SHOWN: usize = 200;

/// How many lines have gone to the log about what could not be reached.
/// Strangers choose what is asked for, each address can be a new one, and
/// the log is on the SD card, so only the first of them are written.
pub(crate) struct Said {
    /// When the count began, by the memory's clock.
    began_ms: u64,
    /// The lines since then, those not written included.
    lines: u32,
}

impl Said {
    /// Nothing said yet.
    pub(crate) const fn new() -> Said {
        Said {
            began_ms: 0,
            lines: 0,
        }
    }

    /// The line to write about `what`, which could not be reached because of
    /// `why`, if there is to be one.
    fn line(&mut self, what: &str, why: &str, now_ms: u64) -> Option<String> {
        if now_ms.saturating_sub(self.began_ms) >= WINDOW_MS {
            *self = Said {
                began_ms: now_ms,
                lines: 0,
            };
        }
        self.lines = self.lines.saturating_add(1);
        match self.lines.cmp(&LINES) {
            Ordering::Less => {
                let shown = what.get(..MAX_SHOWN).unwrap_or(what);
                let cut = if shown.len() < what.len() { "..." } else { "" };
                Some(format!("reading {shown}{cut}: {why}"))
            }
            Ordering::Equal => Some(
                "reading what apps ask for: too much of it cannot be reached to write all of it \
                 here, and the next few minutes are left out"
                    .into(),
            ),
            Ordering::Greater => None,
        }
    }
}

/// How long it is remembered that something could not be had, in
/// milliseconds: long enough that asking again and again is of no use to
/// anyone, and short enough for whoever is putting it right.
const FAILED_MS: u64 = 60_000;

/// What was read from elsewhere, kept for a while: a few things, of a few
/// bytes, the one unused for longest going first.
pub(crate) struct Cache<V, E> {
    /// What is kept.
    entries: Vec<Entry<V, E>>,
    /// How many of them there may be.
    most: usize,
    /// How many bytes they may come to.
    most_bytes: usize,
    /// How long one is good for, in milliseconds.
    lasts_ms: u64,
}

/// One thing in a [`Cache`].
struct Entry<V, E> {
    /// What it is known by.
    key: String,
    /// It, and when it was read.
    good: Option<(Arc<V>, u64)>,
    /// Why it could not be had, and when that was. There may be a copy from
    /// before, and that one is still good: a stranger can have a document
    /// read again, and need only wait for its server to be down.
    failed: Option<(E, u64)>,
    /// When it was last wanted.
    used_ms: u64,
    /// About how many bytes it takes.
    size: usize,
}

/// What a [`Cache`] had.
pub(crate) struct Kept<V> {
    /// It.
    pub value: Arc<V>,
    /// How long ago it was read, in milliseconds.
    pub age_ms: u64,
}

impl<V, E: Clone> Cache<V, E> {
    /// An empty one.
    pub(crate) const fn new(most: usize, most_bytes: usize, lasts_ms: u64) -> Cache<V, E> {
        Cache {
            entries: Vec::new(),
            most,
            most_bytes,
            lasts_ms,
        }
    }

    /// What is kept by this name and was read no longer than `at_most_ms`
    /// ago. Failing that, why it could not be had, if that was found out in
    /// the last minute.
    pub(crate) fn find(
        &mut self,
        key: &str,
        at_most_ms: u64,
        now_ms: u64,
    ) -> Option<Result<Kept<V>, E>> {
        let lasts_ms = self.lasts_ms;
        self.entries.retain_mut(|entry| {
            let over = |since: u64, lasts: u64| now_ms.saturating_sub(since) >= lasts;
            entry.good.take_if(|(_, read)| over(*read, lasts_ms));
            entry.failed.take_if(|(_, since)| over(*since, FAILED_MS));
            entry.good.is_some() || entry.failed.is_some()
        });
        let entry = self.entries.iter_mut().find(|entry| entry.key == key)?;
        entry.used_ms = now_ms;
        if let Some((value, read_ms)) = &entry.good {
            let age_ms = now_ms.saturating_sub(*read_ms);
            if age_ms <= at_most_ms {
                let value = value.clone();
                return Some(Ok(Kept { value, age_ms }));
            }
        }
        entry.failed.as_ref().map(|(why, _)| Err(why.clone()))
    }

    /// Keeps `value`, which takes about `size` bytes, or why it could not be
    /// had. What there is no room for at all is not kept.
    pub(crate) fn keep(&mut self, key: &str, value: Result<Arc<V>, E>, size: usize, now_ms: u64) {
        let there = self.entries.iter().position(|entry| entry.key == key);
        let there = there.map(|at| self.entries.swap_remove(at));
        let size = size.saturating_add(key.len()).saturating_add(128);
        let (good, failed, size) = match value {
            Ok(value) => (Some((value, now_ms)), None, size),
            Err(why) => {
                // Beside a copy the reason is not counted. It is a sentence, and
                // the copy must not be lost for want of room for it.
                let (good, size) = there.map_or((None, size), |there| (there.good, there.size));
                (good, Some((why, now_ms)), size)
            }
        };
        if size > self.most_bytes {
            return;
        }
        let bytes = |entries: &[Entry<V, E>]| {
            entries
                .iter()
                .fold(size, |sum, entry| sum.saturating_add(entry.size))
        };
        while self.entries.len() >= self.most || bytes(&self.entries) > self.most_bytes {
            let first = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.used_ms)
                .map(|(at, _)| at);
            let Some(first) = first else {
                return;
            };
            self.entries.swap_remove(first);
        }
        self.entries.push(Entry {
            key: key.to_owned(),
            good,
            failed,
            used_ms: now_ms,
            size,
        });
    }
}

#[cfg(test)]
#[path = "outside_tests.rs"]
mod tests;
