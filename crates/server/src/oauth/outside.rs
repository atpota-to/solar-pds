//! What has to be read from other servers, and how much of that is done at
//! once.
//!
//! Anyone on the internet can have this server ask another: naming an app
//! by the address of its document is all it takes. So each of those
//! requests waits for a turn, of which there are few, and one network has
//! no more than its share of them. What was read is kept for a while in a
//! [`Cache`], which is as small as the number of apps one person uses.

use super::directory::Document;
use super::{Memory, hold};
use crate::serve::MAX_LOOKED_UP;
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
    /// The page of a handle's host that says whose the handle is.
    Handle,
    /// A record from a repo with the proof that it is there, as a CAR file.
    Record,
}

impl Wanted {
    /// The most bytes of it that are read.
    pub fn most(self) -> usize {
        match self {
            Wanted::Document | Wanted::Keys | Wanted::Handle => 32 * 1024,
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

    /// As [`Outside::get`], for something about a space. What comes is the
    /// same. The network counts the names it looks up for these apart, so
    /// that a crowd at the spaces cannot keep anyone from signing in.
    fn get_for_spaces(
        &self,
        url: &str,
        wanted: Wanted,
        until: Instant,
    ) -> Result<Vec<u8>, Trouble> {
        self.get(url, wanted, until)
    }

    /// As [`Outside::get`], at an address that the owner of this server gave: that of
    /// a PLC directory other than the usual one. The network goes wherever that is, this
    /// machine too, so nothing a stranger names may come here.
    ///
    /// Whoever stands in for the network and tells the two apart nowhere else need not
    /// write it.
    fn get_given(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        self.get_for_spaces(url, wanted, until)
    }

    /// The TXT records of a name, of which there may be none, each in one
    /// piece. The same goes for `until`.
    fn texts(&self, name: &str, until: Instant) -> Result<Vec<String>, Trouble>;

    /// Asks with a head and a body, which only spaces do. Whatever is
    /// answered is given back; only what did not come is an error. The same
    /// goes for `until`.
    ///
    /// Whoever stands in for the network and has nothing to say to this
    /// need not write it: then nothing can be asked so.
    fn ask(&self, ask: &Ask<'_>, until: Instant) -> Result<Told, Trouble> {
        let _ = (ask, until);
        Err(Trouble::Unreachable(
            "there is no way to ask that here".into(),
        ))
    }

    /// Passes a request on to a service whose address was looked up. `url` is there, so
    /// whoever has its DID chose it, and it may go over one of the connections in `kept`.
    /// Whatever is answered is given back.
    ///
    /// Whoever stands in for the network and has no such services need not write it: then
    /// none can be reached.
    fn pass_on(
        &self,
        kept: &solarpds_fetch::Kept,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        limits: &solarpds_fetch::Limits,
    ) -> Result<solarpds_fetch::Answer, solarpds_fetch::Error> {
        let _ = (kept, method, url, headers, body, limits);
        let why = std::io::Error::other("there is no way to ask that here");
        Err(solarpds_fetch::Error::Connect(why))
    }
}

/// A request that says who sends it, or that has a body, as a space's
/// notices have both.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    /// `GET` or `POST`.
    pub method: &'static str,
    /// Where. `https`, on port 443, at a public name.
    pub url: &'a str,
    /// The `Authorization` header.
    pub authorization: Option<&'a str>,
    /// More headers, as a request to a repo's server with a credential for a
    /// space has. Their names are in small letters.
    pub headers: &'a [(&'a str, &'a str)],
    /// The body, which is JSON. None is sent if it is empty.
    pub json: &'a [u8],
}

/// What was answered, whatever its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// The status.
    pub status: u16,
    /// The `Retry-After` header, if it is a number of seconds. A date, which
    /// it may be too, is not read: it says as much of the other server's
    /// clock as of how long to wait.
    pub retry_after: Option<u64>,
    /// The body, of no more than [`MAX_TOLD`] bytes.
    pub body: Vec<u8>,
}

/// The longest body of an answer to an [`Ask`], in bytes. One that is longer
/// is as good as no answer.
pub const MAX_TOLD: usize = 64 * 1024;

/// How much longer than its body an answer may be, in bytes: its head is
/// counted with it.
const HEAD: usize = 16 * 1024;

/// One of the ways the network is asked.
type Request = fn(
    &str,
    &str,
    &[(&str, &str)],
    &[u8],
    &solarpds_fetch::Limits,
) -> Result<solarpds_fetch::Answer, solarpds_fetch::Error>;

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

/// What is at `url`, asked for through `request`.
fn read(request: Request, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
    let accept = match wanted {
        Wanted::Document | Wanted::Keys => "application/json",
        Wanted::Identity => "application/did+ld+json, application/json",
        Wanted::Handle => "text/plain",
        Wanted::Record => "application/vnd.ipld.car",
    };
    let limits = solarpds_fetch::Limits {
        max_answer: wanted.most() + HEAD,
        deadline: Some(until),
        ..solarpds_fetch::Limits::default()
    };
    request("GET", url, &[("accept", accept)], &[], &limits)
        .map_err(|e| trouble(&e))
        .and_then(|answer| body(answer, wanted))
}

/// What came back to an [`Ask`], whatever it says.
fn told(answer: solarpds_fetch::Answer) -> Result<Told, Trouble> {
    if answer.body.len() > MAX_TOLD {
        return Err(Trouble::Unfit("it is too large"));
    }
    let retry_after = answer
        .header("retry-after")
        .and_then(|given| given.trim().parse().ok());
    Ok(Told {
        status: answer.status,
        retry_after,
        body: answer.body,
    })
}

impl Outside for Network {
    fn get(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        read(solarpds_fetch::request_public, url, wanted, until)
    }

    fn get_for_spaces(
        &self,
        url: &str,
        wanted: Wanted,
        until: Instant,
    ) -> Result<Vec<u8>, Trouble> {
        read(solarpds_fetch::request_for_spaces, url, wanted, until)
    }

    fn get_given(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        read(solarpds_fetch::request, url, wanted, until)
    }

    fn texts(&self, name: &str, until: Instant) -> Result<Vec<String>, Trouble> {
        solarpds_fetch::txt(name, until).map_err(|e| trouble(&e))
    }

    fn ask(&self, ask: &Ask<'_>, until: Instant) -> Result<Told, Trouble> {
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_TOLD + HEAD,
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
        headers.extend_from_slice(ask.headers);
        solarpds_fetch::request_for_spaces(ask.method, ask.url, &headers, ask.json, &limits)
            .map_err(|e| trouble(&e))
            .and_then(told)
    }

    fn pass_on(
        &self,
        kept: &solarpds_fetch::Kept,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        limits: &solarpds_fetch::Limits,
    ) -> Result<solarpds_fetch::Answer, solarpds_fetch::Error> {
        kept.request_public(method, url, headers, body, limits)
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
// into the one after. The same count has what is asked to find the services
// that apps name, and what is then passed on to them.
const _: () = assert!(
    solarpds_fetch::MAX_LOOKUPS >= 3 * (ALL_TURNS + FOR_SERVICES.running.all + MAX_LOOKED_UP)
);
// The same for spaces and for the notices this server sends of them, which
// have lookups of their own.
const _: () = assert!(
    solarpds_fetch::MAX_SPACE_LOOKUPS
        >= 3 * (FOR_PLC.running.all + FOR_SPACES.running.all + FOR_APPS.running.all + SENDERS)
);
/// How many strangers may wait for a turn at once, each holding a connection.
const WAITING: usize = 8;
/// How many of those may be from one network. As many more may wait who have a
/// session here.
const WAITING_EACH: usize = 2;
/// How long one waits for a turn.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long everything asked in one turn may take, together. Reading one
/// permission set takes three requests.
const WHOLE_TURN: Duration = Duration::from_secs(20);
/// How much of a turn has to be left when something is first asked for, if
/// its not coming is to be held against it.
const FAIR: Duration = Duration::from_secs(10);
/// How many turns one asker may have in [`WINDOW_MS`], from one network.
const SHARE: u32 = 30;
/// How long its turns may take in that time, together, in milliseconds.
/// Most take a second or two. This is for five that nobody answers in. One
/// begun just before that is still let finish, so it is two minutes at the
/// most, and it takes twenty networks to hold every turn all the time.
const SHARE_MS: u64 = 100 * 1000;
/// The time a network's turns are counted over, in milliseconds.
const WINDOW_MS: u64 = 5 * 60 * 1000;
/// The most askers counted at once.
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
    /// Who it is for, by a short name of theirs, if it is about a space and
    /// they have shown who they are and are known there.
    pub known: Option<u64>,
    /// The app that is asked, where it is one that manages a space, or the
    /// service that is looked up.
    pub app: Option<u64>,
}

impl Asker {
    /// Whether nothing is known of who asks.
    fn is_stranger(&self) -> bool {
        !self.signed_in && self.known.is_none()
    }

    /// Whether this one and another are one asker: one person, if they are
    /// known, and else one network. Whoever is known is a person, so that they
    /// are not held up by anybody else, wherever they ask from. A stranger is
    /// not: they can have as many names as they like.
    fn is_one_with(&self, other: &Asker) -> bool {
        match (self.known, other.known) {
            (None, None) => (self.from, self.signed_in) == (other.from, other.signed_in),
            (one, other) => one == other,
        }
    }
}

/// How many places there are, to ask in or to wait in, and for whom.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Places {
    /// All of them.
    pub all: usize,
    /// How many strangers may have at once.
    pub strangers: usize,
    /// How many one asker may have at once.
    pub each: usize,
}

impl Places {
    /// Whether `asker` may have one beside those who have one. Where an app is
    /// asked, no one app has the last of all of them, nor the last of those of
    /// strangers or of one asker: that is for the next app.
    fn room_for(&self, taken: &[Asker], asker: &Asker) -> bool {
        let fewer_than = |most: usize, counts: fn(&Asker, &Asker) -> bool| {
            let all = || taken.iter().filter(|other| counts(other, asker));
            let there = all().filter(|other| other.app == asker.app).count();
            all().count() < most && (asker.app.is_none() || there + 1 < most)
        };
        fewer_than(self.all, |_, _| true)
            && (!asker.is_stranger() || fewer_than(self.strangers, |other, _| other.is_stranger()))
            && fewer_than(self.each, Asker::is_one_with)
    }

    /// Whether there is one left when strangers and one person who is known
    /// have all that they may.
    const fn leave_one(&self) -> bool {
        self.strangers + self.each < self.all
    }
}

/// How many turns there are, and for whom.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds {
    /// The turns there are at once.
    pub running: Places,
    /// The places to wait for one in.
    pub waiting: Places,
    /// How many one asker may have in [`WINDOW_MS`], from one network.
    pub share: u32,
    /// How long those may take, together, in milliseconds.
    pub share_ms: u64,
}

/// For signing in.
pub(crate) const SIGNING_IN: Bounds = Bounds {
    running: Places {
        all: ALL_TURNS,
        strangers: TURNS,
        each: 1,
    },
    waiting: Places {
        all: WAITING + WAITING_EACH,
        strangers: WAITING,
        each: WAITING_EACH,
    },
    share: SHARE,
    share_ms: SHARE_MS,
};

/// For what spaces need of anyone's server, apart from signing in, so that
/// a crowd at the one does not shut the other. Two, and two places to wait in,
/// are only for those who are known in the space it is about, once they have
/// shown who they are. They are not for finding that out: whoever a token says
/// it is from may have nothing to do with it, and would be seen to be known by
/// getting an answer.
pub(crate) const FOR_SPACES: Bounds = Bounds {
    running: Places {
        all: 6,
        strangers: 4,
        each: 1,
    },
    waiting: Places {
        all: 4,
        strangers: 2,
        each: 1,
    },
    share: SHARE,
    share_ms: SHARE_MS,
};

/// For what spaces need of the PLC directory, which answers in a moment
/// whoever a stranger names. Apart from the last, because a large server is
/// one network and sends notices for all who live there, each with a DID to
/// look up: its share is as many as that takes, and servers that never
/// answer do not use it up. How long they take is not held against anyone.
/// If it is long, that is the directory's doing.
///
/// None are kept back here for those who are known, since nearly all that is
/// asked here is asked to find out who somebody is.
pub(crate) const FOR_PLC: Bounds = Bounds {
    running: Places {
        all: 4,
        strangers: 4,
        each: 2,
    },
    waiting: Places {
        all: 4,
        strangers: 4,
        each: 2,
    },
    share: 300,
    share_ms: u64::MAX,
};

/// For asking the apps that manage spaces, which is done for every reader and
/// every write there. An app may be slow, or never answer. So of each number
/// here one app has at most one fewer: at one app five are asked about at
/// once, of whom two are strangers, and each asker has one of these turns and
/// four places to wait in. One app that hangs then leaves everybody something
/// at the next.
///
/// Two that hang, and two networks, have all that strangers have, and nothing
/// of what is kept for those who are known. Those wait for one another only at
/// an app that hangs, or where several of them keep two such apps busy.
pub(crate) const FOR_APPS: Bounds = Bounds {
    running: Places {
        all: 6,
        strangers: 3,
        each: 2,
    },
    waiting: Places {
        all: 16,
        strangers: 8,
        each: 5,
    },
    share: 300,
    share_ms: u64::MAX,
};

/// For finding the services that the apps of the people here name to have
/// requests passed on to. Nobody else can ask for that, so everyone who does is
/// known, and none of it is for strangers.
///
/// An app may name one that never answers. Of what a person may have, one
/// service has one fewer, as with the apps above: so it holds up nothing but
/// itself. An app that is opened asks for many things at once of one service:
/// the first finds it, and up to sixteen more wait for that.
pub(crate) const FOR_SERVICES: Bounds = Bounds {
    running: Places {
        all: 6,
        strangers: 0,
        each: 2,
    },
    waiting: Places {
        all: 64,
        strangers: 0,
        each: 17,
    },
    share: 300,
    share_ms: u64::MAX,
};

// Whatever strangers do, and any one person who is known, the next who is
// known can be asked about, or wait for it.
const _: () = assert!(
    FOR_SPACES.running.leave_one()
        && FOR_SPACES.waiting.leave_one()
        && FOR_APPS.running.leave_one()
        && FOR_APPS.waiting.leave_one()
        && FOR_SERVICES.running.leave_one()
        && FOR_SERVICES.waiting.leave_one()
);

/// How many of this server's own notices are on their way at once.
pub(crate) const SENDERS: usize = 3;

/// Who is asking other servers, and who asked lately.
pub(crate) struct Turns {
    /// The two lists.
    state: Mutex<Asking>,
    /// Rung whenever a turn is given back.
    freed: Condvar,
}

/// What [`Turns`] keeps.
struct Asking {
    /// How many there are.
    bounds: Bounds,
    /// Who has a turn.
    running: Vec<Asker>,
    /// Who waits for one.
    waiting: Vec<Asker>,
    /// What each asker has had lately, from each network.
    counts: Vec<Count>,
}

/// Nobody asking, with the bounds of signing in.
impl Default for Asking {
    fn default() -> Asking {
        Asking::within(SIGNING_IN)
    }
}

/// What one asker has had from one network.
struct Count {
    /// Whose it is, and from where, by the first they asked for.
    who: Asker,
    /// When the count began, by the memory's clock.
    began: u64,
    /// How many turns it asked for since.
    turns: u32,
    /// How long those it had took, in milliseconds.
    took: u64,
}

impl Asking {
    /// Nobody asking.
    fn within(bounds: Bounds) -> Asking {
        Asking {
            bounds,
            running: Vec::new(),
            waiting: Vec::new(),
            counts: Vec::new(),
        }
    }

    /// Whether `asker` could have a turn now.
    fn has_room(&self, asker: Asker) -> bool {
        self.bounds.running.room_for(&self.running, &asker)
    }

    /// Whether `asker` may wait for a turn.
    fn may_wait(&self, asker: Asker) -> bool {
        self.bounds.waiting.room_for(&self.waiting, &asker)
    }

    /// What `asker` has had from where they ask, if anything is counted of
    /// that. Whoever is known has a count for each network: each of their apps
    /// asks from its own, and so does their server, and none of them is to use
    /// up what the next may have. What they have at one moment is theirs
    /// wherever they ask from, or two people could have every turn.
    ///
    /// So two of them who ask from several networks each can keep the turns that
    /// strangers may not have, for as long as they go on. Were what they had at
    /// all of these held against that, one app that hangs would shut out the
    /// others of its person whenever strangers have all that is theirs.
    fn count_of(&mut self, asker: &Asker) -> Option<&mut Count> {
        self.counts
            .iter_mut()
            .find(|count| count.who.from == asker.from && count.who.is_one_with(asker))
    }

    /// Counts a turn for whoever asks, unless they have had their share.
    fn count(&mut self, asker: Asker, now_ms: u64) -> bool {
        self.counts
            .retain(|count| now_ms.saturating_sub(count.began) < WINDOW_MS);
        let Bounds {
            share, share_ms, ..
        } = self.bounds;
        if let Some(count) = self.count_of(&asker) {
            count.turns += 1;
            return count.turns <= share && count.took < share_ms;
        }
        // With this many asking, the one counted for longest makes room. It is
        // the turns that hold off a crowd.
        if self.counts.len() >= NETWORKS {
            let oldest = (0..self.counts.len())
                .min_by_key(|at| self.counts.get(*at).map_or(u64::MAX, |count| count.began));
            if let Some(oldest) = oldest {
                self.counts.swap_remove(oldest);
            }
        }
        self.counts.push(Count {
            who: asker,
            began: now_ms,
            turns: 1,
            took: 0,
        });
        true
    }

    /// Whether the turns of whoever asks have taken as long as they may.
    fn has_had_its_time(&mut self, asker: Asker) -> bool {
        let share_ms = self.bounds.share_ms;
        self.count_of(&asker)
            .is_some_and(|count| count.took >= share_ms)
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
    /// This network has had its share, or this person, if they are known, has
    /// had theirs for this network.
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
        let asker = self.asker;
        if !asker.signed_in
            && let Some(count) = state.count_of(&asker)
        {
            count.took = count.took.saturating_add(took);
        }
        drop(state);
        self.turns.freed.notify_all();
    }
}

impl Turns {
    /// Nobody asking, with as many turns as signing in has.
    pub(crate) fn new() -> Turns {
        Turns::within(SIGNING_IN)
    }

    /// Nobody asking, within these bounds.
    pub(crate) fn within(bounds: Bounds) -> Turns {
        Turns {
            state: Mutex::new(Asking::within(bounds)),
            freed: Condvar::new(),
        }
    }

    /// Waits for a turn, for a moment.
    fn take(&self, asker: Asker, now_ms: u64) -> Result<Turn<'_>, NoTurn> {
        let mut state = hold(&self.state);
        if !asker.signed_in && !state.count(asker, now_ms) {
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
            // share.
            if !asker.signed_in && state.has_had_its_time(asker) {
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

/// The turns kept for spaces.
pub(crate) struct SpaceTurns {
    /// To ask the PLC directory.
    plc: Turns,
    /// To ask an app that manages a space.
    apps: Turns,
    /// To ask anyone else.
    rest: Turns,
}

impl SpaceTurns {
    /// Nobody asking.
    pub(crate) fn new() -> SpaceTurns {
        SpaceTurns {
            plc: Turns::within(FOR_PLC),
            apps: Turns::within(FOR_APPS),
            rest: Turns::within(FOR_SPACES),
        }
    }
}

/// Which turns an errand takes.
#[derive(Clone, Copy)]
enum Way<'a> {
    /// One of these, held to the end of the errand.
    Held(&'a Turns),
    /// One of those for spaces.
    Spaces(&'a SpaceTurns),
    /// None. It is this server's own, and over by then.
    Own(Instant),
}

/// Everything one request needs from other servers. It takes a turn when
/// the first of it is asked for, and has that one until it is dropped, so
/// that a request which has begun is not left half way for want of another.
/// It must not be kept while the store is taken: see [`super::Office::app`].
///
/// One about a space has a turn of its own for each question to the PLC
/// directory, given back with the answer. So it never waits for one kind
/// while it keeps the other from somebody, but for the moment the directory
/// takes, and a server that does not answer holds up nobody whose DID is
/// all that is wanted. What it asks an app that manages a space it asks in a
/// turn of a third kind, and holds no other meanwhile: see
/// [`Errand::at_app`].
pub(crate) struct Errand<'a> {
    /// The memory, which has the way out.
    memory: &'a Memory,
    /// Which turns it takes.
    way: Way<'a>,
    /// Who asks.
    asker: Asker,
    /// The app that is asked just now, if it is one that manages a space, or
    /// the service that this is to find.
    at_app: Option<u64>,
    /// When it began, by the memory's clock. What it reads is dated by this
    /// and not by when it came, so that nothing is ever thought newer than
    /// it is.
    began_ms: u64,
    /// The turn it holds, once there is one.
    turn: Option<Turn<'a>>,
    /// When it must be over whatever turn it takes yet: the end of the first
    /// it had to ask the PLC directory, or of its own time. The end of the
    /// turn it holds counts too: see [`Errand::until`].
    over: Option<Instant>,
}

impl<'a> Errand<'a> {
    /// An errand for a request from the network `from` that anyone could
    /// have made, with nothing asked yet.
    pub(crate) fn new(memory: &'a Memory, from: Option<IpAddr>) -> Errand<'a> {
        Errand {
            memory,
            way: Way::Held(&memory.turns),
            asker: Asker {
                from,
                signed_in: false,
                known: None,
                app: None,
            },
            at_app: None,
            began_ms: memory.now_ms(),
            turn: None,
            over: None,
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
    /// kept for those: which kind is told by what is asked.
    pub(crate) fn for_spaces(memory: &'a Memory, from: Option<IpAddr>) -> Errand<'a> {
        Errand {
            way: Way::Spaces(&memory.space_turns),
            ..Errand::new(memory, from)
        }
    }

    /// One to find the service of `service`, a DID, for an app of the account
    /// `who`. Both are short names.
    pub(crate) fn for_a_service(memory: &'a Memory, who: u64, service: u64) -> Errand<'a> {
        let mut errand = Errand {
            way: Way::Held(&memory.service_turns),
            at_app: Some(service),
            ..Errand::new(memory, None)
        };
        errand.is_known(who);
        errand
    }

    /// One of the server's own, which nobody asked for: a notice. It takes
    /// no turn, since how many run at once is for the notifier to say, and
    /// is over at `until`.
    pub(crate) fn own(memory: &'a Memory, until: Instant) -> Errand<'a> {
        Errand {
            way: Way::Own(until),
            over: Some(until),
            ..Errand::new(memory, None)
        }
    }

    /// Says that it is for somebody who is known in the space it is about, by
    /// a short name of theirs. They have to have shown who they are.
    pub(crate) fn is_known(&mut self, who: u64) {
        self.asker.known = Some(who);
    }

    /// Does what has to be asked of an app that manages a space, and to find
    /// out where the app is, in a turn of those kept for that. `app` is a short
    /// name of it. A turn of another kind is given back before, so that a slow
    /// app keeps none from anybody, and this one after, whatever came of it.
    /// When it must all be over stays as it was.
    pub(crate) fn at_app<T>(&mut self, app: u64, asks: impl FnOnce(&mut Errand<'a>) -> T) -> T {
        self.give_back();
        self.at_app = Some(app);
        let said = asks(self);
        self.give_back();
        self.at_app = None;
        said
    }

    /// Gives back the turn it holds, if it does.
    fn give_back(&mut self) {
        self.over = self.until();
        self.turn = None;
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
        self.until()
            .is_none_or(|until| until.saturating_duration_since(Instant::now()) >= FAIR)
    }

    /// When everything asked in it must be over: as long after its first
    /// turn as a turn lasts, however many it takes. `None` until it has one.
    fn until(&self) -> Option<Instant> {
        let turn = self.turn.as_ref().map(|turn| turn.until);
        turn.into_iter().chain(self.over).min()
    }

    /// Whether whatever it asks is asked in one turn, the PLC directory too.
    pub(crate) fn has_one_turn(&self) -> bool {
        matches!(self.way, Way::Held(_))
    }

    /// Waits for a turn, if it has none yet, and says when it must be over.
    /// While it waited somebody else may have read what it was going to:
    /// the caller looks in its cache once more.
    pub(crate) fn begin(&mut self) -> Result<Instant, NoTurn> {
        let turns = match self.way {
            Way::Own(until) => return Ok(until),
            Way::Held(turns) => turns,
            Way::Spaces(turns) if self.at_app.is_some() => &turns.apps,
            Way::Spaces(turns) => &turns.rest,
        };
        if self.turn.is_none() {
            let asker = Asker {
                app: self.at_app,
                ..self.asker
            };
            self.turn = Some(turns.take(asker, self.began_ms)?);
        }
        Ok(self.until().unwrap_or_else(Instant::now))
    }

    /// The same for one question, at `url`: how long it may take, and the
    /// turn to give back with its answer, if it has one of its own.
    fn begin_at(&mut self, url: &str) -> Result<(Instant, Option<Turn<'a>>), NoTurn> {
        match self.way {
            Way::Spaces(turns) if self.memory.directory.has(url) => {
                let turn = turns.plc.take(self.asker, self.began_ms)?;
                let until = self.until().unwrap_or(turn.until);
                self.over = Some(until);
                Ok((until, Some(turn)))
            }
            _ => Ok((self.begin()?, None)),
        }
    }

    /// The document of a DID, from where the memory's directory says that it is. One at
    /// a directory that the owner gave is the only thing this server reads at an address
    /// that need not be public.
    pub(crate) fn document(&mut self, document: &Document) -> Result<Vec<u8>, Missing> {
        if !document.is_given() {
            return self.get(document.url(), Wanted::Identity);
        }
        let (until, _turn) = self.begin_at(document.url())?;
        self.memory
            .outside
            .get_given(document.url(), Wanted::Identity, until)
            .map_err(Missing::Theirs)
    }

    /// What is at `url`, which a stranger may have chosen. See [`Outside::get`].
    pub(crate) fn get(&mut self, url: &str, wanted: Wanted) -> Result<Vec<u8>, Missing> {
        let (until, _turn) = self.begin_at(url)?;
        let outside = &self.memory.outside;
        match self.way {
            Way::Held(_) => outside.get(url, wanted, until),
            Way::Spaces(_) | Way::Own(_) => outside.get_for_spaces(url, wanted, until),
        }
        .map_err(Missing::Theirs)
    }

    /// Asks with a head and a body, for no longer than `most` and what is
    /// left of the turn. See [`Outside::ask`].
    pub(crate) fn ask(&mut self, ask: &Ask<'_>, most: Duration) -> Result<Told, Missing> {
        let (until, _turn) = self.begin_at(ask.url)?;
        let until = until.min(Instant::now() + most);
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

/// The most lines about one sort of thing that could not be reached that go to
/// the log in [`WINDOW_MS`], whoever asked for it.
const LINES: u32 = 10;

/// The most of an address that goes to the log, in bytes.
const MAX_SHOWN: usize = 200;

/// How many lines have gone to the log about what could not be reached: what
/// strangers have read, or, in a count of its own, what is passed on for the
/// apps. Strangers choose what is asked for, each address can be a new one, an
/// app asks again and again, and the log is on the SD card, so only the first
/// of them are written.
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
        let line = || {
            let shown = what.get(..MAX_SHOWN).unwrap_or(what);
            let cut = if shown.len() < what.len() { "..." } else { "" };
            format!("reading {shown}{cut}: {why}")
        };
        self.one_more(now_ms, line, "reading what apps ask for")
    }

    /// The same for any line. The last one that is written says of `doing`
    /// that no more are.
    pub(crate) fn one_more(
        &mut self,
        now_ms: u64,
        line: impl FnOnce() -> String,
        doing: &str,
    ) -> Option<String> {
        if now_ms.saturating_sub(self.began_ms) >= WINDOW_MS {
            *self = Said {
                began_ms: now_ms,
                lines: 0,
            };
        }
        self.lines = self.lines.saturating_add(1);
        match self.lines.cmp(&LINES) {
            Ordering::Less => Some(line()),
            Ordering::Equal => Some(format!(
                "{doing}: too much of it cannot be reached to write all of it here, and the next \
                 few minutes are left out"
            )),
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

    /// Forgets that what goes by this name could not be had, so that the next to
    /// want it has it asked for. A copy that is still good stays.
    pub(crate) fn forget_failure(&mut self, key: &str) {
        self.entries.retain_mut(|entry| {
            entry.failed.take_if(|_| entry.key == key);
            entry.good.is_some() || entry.failed.is_some()
        });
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

#[cfg(test)]
#[path = "outside_space_tests.rs"]
mod space_tests;

#[cfg(test)]
#[path = "review34_doors_turns.rs"]
mod review34_doors_turns;
