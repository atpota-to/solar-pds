//! The listener: connections in, responses out.
//!
//! One thread serves each connection, with ordinary blocking reads and
//! writes. While nothing is asked of the server every thread is asleep in
//! the kernel, waiting on its socket, and the process does not run at all:
//! there is no timer, no polling and nothing to wake it but a packet.
//!
//! The limits below are what keep a careless or hostile client from taking
//! more than its share: a cap on connections and on long answers at once, on the
//! size of a request's head, and on how long each step may take. A
//! connection that is only waiting for its next request does not keep its
//! place when someone new needs it.

use crate::busy::{self, to_write};
use crate::crawl;
use crate::cursor::{self, Reader, Start, TurnedAway};
use crate::moving::{self, Turn};
use crate::oauth::{self, Memory, Said};
use crate::respond::{
    App, Auth, Body, Call, FEED_SKELETON, MAX_PROXY_ANSWER, MAX_PROXY_BODY, Needs, ProxyCall,
    Response, Takes, answer_procedure, authenticate_call, begin_upload, blob_too_large,
    body_refused, failed, feed_generator, find_service, finish_upload, forwarded_for, log,
    not_passed_back, passed_back, prepare_proxy, private, procedure_call, proxy_call, refusal,
    respond_with, sign_proxy, upload_failed, write_response_head, write_whole_response,
    writes_closed,
};
use crate::space::{self, Notifier};
use solarpds_fetch::Kept;
use solarpds_http::{Length, begin_chunk, end_chunk, parse, websocket, write_last_chunk};
use solarpds_repo::{encode_error, encode_info};
use solarpds_store::PowerState;
use std::cell::RefCell;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod copying;
mod looking;

pub use copying::shortcomings;
pub(crate) use copying::{Keeping, Known};
use looking::Looking;

/// The shortest wait a socket is given. ESP-IDF counts in milliseconds and takes less than
/// one for no limit at all.
const SHORTEST: Duration = Duration::from_millis(1);

/// The bounds a connection is held to.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Connections served at once. When all are taken, a new connection
    /// takes the place of the one that has waited longest for its next
    /// request, or else of one whose client has stopped taking its answer. If
    /// every one is in the middle of a request or of an answer that is being
    /// taken, the new one is told the server is busy and closed.
    pub max_connections: usize,
    /// Repo exports, and blobs and archives larger than 2 MiB, sent at once.
    /// One more is told the server is busy. Any of them can take minutes to a
    /// slow reader, and this keeps a few of them from taking every place.
    pub max_streams: usize,
    /// How long a long answer's writer may wait on its client before its
    /// place can go to a newcomer, when every place is taken, and any answer's
    /// before its connection can go for a new one. A reader that has stopped
    /// keeps its place only while nobody else wants it. One that has not is
    /// waited for as well: the kernel wakes the writer only once much of what it
    /// keeps has been taken. Measured, a reader of 80 KiB a second kept its
    /// place each time, and one of 70 did not always.
    pub stall: Duration,
    /// The memory answers from other services, such as the AppView, may
    /// take at once, counted in answers of the largest size, 2 MiB. Each is
    /// held whole until it has been sent back: it counts as 2 MiB while it
    /// is fetched, since its size is not known, and as its own size from
    /// then until the client has all of it. A request that would go over
    /// waits up to [`Limits::proxy_wait`] for room, and is then told the
    /// server is busy. Services whose address was looked up may have half of
    /// it at most, and those that one person's apps name one place fewer: so
    /// one which never answers leaves the others theirs. Of the requests for
    /// those as many may wait as are half of [`Limits::max_connections`], and
    /// a quarter for one person.
    pub max_proxied: usize,
    /// How long a request for another service waits for room.
    pub proxy_wait: Duration,
    /// How long a connection to another service, such as the AppView, is kept
    /// while no request uses it. No timer closes it: that is done when a
    /// client's connection ends. So this is to be less than [`Limits::idle`]: by
    /// the time the last client's connection has ended by itself, this one is
    /// too old as well.
    pub kept: Duration,
    /// Firehose subscribers at once. Each holds two threads for as long as
    /// it stays, about 50 KiB between them. When all are taken, a new
    /// subscriber takes the place of the one whose client has said nothing
    /// for longest, past [`Limits::quiet`]. Failing that, the group of
    /// addresses (see [`Limits::subscribers_per_group`]) that holds the most
    /// places gives up the one heard from least recently, if it holds at
    /// least two more than the newcomer's group. Failing that, the newcomer
    /// is told the server is busy.
    pub max_subscribers: usize,
    /// Firehose subscribers from one address at once, an IPv6 address
    /// counting by its /64. The address is the connection's, or, for a
    /// connection from this machine or a private network, as through the
    /// proxies in front, the nearest one in `X-Forwarded-For` that is not
    /// itself local. Without one, such connections are not told apart, and
    /// neither this nor the group limit applies. A newcomer from an address
    /// that holds this many takes the place of that address's subscriber
    /// heard from least recently: most likely the same client, reconnecting
    /// after its connection died.
    pub subscribers_per_address: usize,
    /// Firehose subscribers from one group of addresses at once, the same
    /// way: an IPv4 /24 or an IPv6 /48. One home connection is often given
    /// a whole /56 or /48 of IPv6, which is a great many /64s.
    pub subscribers_per_group: usize,
    /// How long a firehose subscriber's client may say nothing before its
    /// place can go to a newcomer, when every place is taken. A relay pings
    /// every 30 s and the reference client every 10 s, so neither is quiet
    /// this long. A client that never speaks keeps its place only while
    /// nobody else wants it.
    pub quiet: Duration,
    /// The largest head a request may have, in bytes.
    pub max_head: usize,
    /// How long a new connection may take to begin its first request. A
    /// proxy opens a connection when it has a request to send.
    pub first: Duration,
    /// How long a connection may sit with no request on it, between one
    /// request and the next, before it is closed.
    pub idle: Duration,
    /// How long a request's head may take to arrive, from its first byte.
    pub head: Duration,
    /// How long the client may take to accept each 64 KiB of a response.
    /// One that reads more slowly than that is given up on. It is a rate
    /// and not a pause between bytes, because a client that takes a few
    /// bytes now and then is never quite stalled and would otherwise hold
    /// its connection for ever. Another service has as long to begin its
    /// answer to a request that is passed on, and then for each 64 KiB of it.
    /// One whose address was looked up has as long for all of its answer.
    pub write: Duration,
    /// About how many bytes of a repo export to read from the store and
    /// send at a time.
    pub piece: usize,
    /// Stack for each connection's thread, in bytes.
    pub stack: usize,
    /// The kernel's send buffer for each connection, in bytes; Linux keeps
    /// twice this. The write limit can only measure a client's rate if the
    /// kernel wakes the writer often: it does so once a third of the buffer
    /// has drained, and left to itself it lets the buffer grow to 4 MiB, so
    /// that a writer would wait for 1.3 MB to drain whatever it was writing.
    /// Small, it also bounds what an abandoned connection holds in the
    /// kernel. The proxy in front is on the same machine, so it costs no
    /// speed.
    pub send_buffer: usize,
}

/// [`Limits::max_proxied`] as it is if nobody says otherwise.
const MAX_PROXIED: usize = 8;

/// How many of the largest answers those of services whose address was looked
/// up may take as much memory as, of `max_proxied` for all. An app can name any
/// service there is, one that is slow or never answers too, and the services
/// that this server was told of are to go on beside it. One person's apps have
/// one fewer, so that somebody else's do as well.
const fn looked_up(max_proxied: usize) -> usize {
    if max_proxied > 1 { max_proxied / 2 } else { 1 }
}

/// The same with the usual limits: how many such services are asked at once.
pub(crate) const MAX_LOOKED_UP: usize = looked_up(MAX_PROXIED);

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_connections: 64,
            max_streams: 4,
            max_proxied: MAX_PROXIED,
            proxy_wait: Duration::from_secs(10),
            kept: Duration::from_secs(90),
            stall: Duration::from_secs(2),
            max_subscribers: 16,
            subscribers_per_address: 2,
            subscribers_per_group: 4,
            quiet: Duration::from_secs(60),
            max_head: 16 * 1024,
            first: Duration::from_secs(10),
            idle: Duration::from_secs(120),
            head: Duration::from_secs(30),
            write: Duration::from_secs(30),
            piece: 64 * 1024,
            stack: 256 * 1024,
            send_buffer: 64 * 1024,
        }
    }
}

/// The largest blob that needs no place for long answers: 2 MiB. The
/// Bluesky app's images are at most 1 MB, and only 64 KiB of a blob is in
/// memory at a time however large it is.
const SMALL_BLOB: u64 = 2 * 1024 * 1024;

/// The amount of a response the client has [`Limits::write`] to take.
const SLICE: usize = 64 * 1024;

/// A body larger than this is written from where it is, not copied in
/// behind its head first.
const COPY_LIMIT: usize = 16 * 1024;

/// What a connection may keep of the buffer it writes from while it waits
/// for the next request. Anything larger was for one large response, and is
/// given back.
const KEEP: usize = 16 * 1024;

/// How long, in all, to go on taking input that will not be read, when
/// closing a connection the client may still be writing to.
const PATIENCE: Duration = Duration::from_secs(2);

/// One connection's entry in the list of places.
#[derive(Debug)]
struct Entry {
    id: u64,
    /// The connection's socket, so that the place can be taken back from another
    /// thread. It is shared and not duplicated: a microcontroller's network stack
    /// has one handle for each.
    socket: Arc<TcpStream>,
    /// When the connection began waiting for its next request, if it is.
    waiting_since: Option<Instant>,
    /// When the head of the request it is reading began to arrive, if it
    /// is. A proxy sends a head all at once, so one that is still arriving
    /// can give up its place like a waiting one: a connection that keeps
    /// the start of its next request always in flight holds nothing anyone
    /// else needs either.
    arriving_since: Option<Instant>,
    /// Whether what is arriving is the body of a request from an app someone
    /// signed in to with OAuth. While there are few of those they give up
    /// their places only if no connection that anyone may open can.
    yields_last: bool,
    /// Whether it holds one of the places for long answers.
    stream: bool,
    /// Since when the writer of its answer has been waiting for the client
    /// to take more, if it is.
    stuck_since: Option<Instant>,
    /// Its place was given to a newer connection. The thread sees this,
    /// or the end of its socket, and stops.
    displaced: bool,
}

impl Entry {
    /// When its turn is to give its place to a newer connection, if it can:
    /// the least goes first.
    ///
    /// Before all others go those that have let the server wait for `stall`
    /// or longer for a request or for the rest of one, and lose nothing. Then
    /// those that have let an answer wait as long. Then whoever else is waited
    /// for: a newcomer whose request is on its way is one of them, and must not
    /// have to go for the next while a stuck answer holds a place. While there
    /// are only a `few` bodies from apps that somebody signed in to, those go
    /// last.
    fn turn_to_go(&self, few: bool, stall: Duration) -> Option<(u8, Instant)> {
        if self.displaced {
            return None;
        }
        let long = |since: Instant| since.elapsed() >= stall;
        if let Some(since) = self.waiting_since.or(self.arriving_since) {
            let turn = match () {
                () if few && self.yields_last => 3,
                () if long(since) => 0,
                () => 2,
            };
            return Some((turn, since));
        }
        let since = self.stuck_since?;
        long(since).then_some((1, since))
    }
}

/// Who holds the places.
#[derive(Debug, Default)]
struct Places {
    entries: Vec<Entry>,
    next_id: u64,
}

impl Places {
    fn held(&self) -> usize {
        self.entries.iter().filter(|e| !e.displaced).count()
    }

    fn entry(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    /// Ends a connection: its thread is woken, if it is asleep on the
    /// socket, and finds it closed.
    fn displace(entry: &mut Entry) {
        entry.displaced = true;
        entry.stream = false;
        let _ = entry.socket.shutdown(Shutdown::Both);
    }
}

struct Shared {
    /// The server, with the store. The notifier has it too.
    app: Arc<Mutex<App>>,
    /// What tells other servers that a space has changed.
    notifier: Notifier,
    /// What signing in with OAuth remembers, used with the store free.
    oauth: Arc<Memory>,
    limits: Limits,
    places: Mutex<Places>,
    subscribers: Mutex<Subscribers>,
    /// What the log was told lately of readers of the firehose that were
    /// turned away.
    turned_away: Mutex<TurnedAway>,
    /// The store's `data_version` when it was last looked at for news.
    version: Mutex<Option<i64>>,
    /// The memory for answers from other services that is taken, and where
    /// those waiting for some wait.
    proxying: Mutex<Vec<Share>>,
    proxy_turn: Condvar,
    /// Connections to the services that requests are passed on to, each kept
    /// for the next request.
    kept: Kept,
    /// How much the log was told lately of what could not be passed on.
    not_passed_on: Mutex<Said>,
    /// When the identities of the accounts are looked at.
    looking: Mutex<Looking>,
}

/// What one answer from another service has of the memory for those: whose app
/// it is for, by a short name, if the service's address was looked up, and how
/// many bytes.
type Share = (Option<u64>, usize);

/// A share of the memory for answers from other services: 2 MiB while the
/// answer is fetched, then the answer's own size until it has been sent.
/// Given back when dropped.
struct ProxyTurn<'a> {
    shared: &'a Shared,
    share: Share,
}

impl ProxyTurn<'_> {
    /// Gives back all but `size` bytes, once the answer is known to be that
    /// large.
    fn shrink(&mut self, size: usize) {
        if size < self.share.1 {
            let taken = self.shared.proxying.lock();
            let mut taken = taken.unwrap_or_else(PoisonError::into_inner);
            // Of several that are alike any one will do.
            if let Some(at) = taken.iter().position(|share| *share == self.share) {
                taken.swap_remove(at);
            }
            self.share.1 = size;
            if size > 0 {
                taken.push(self.share);
            }
            self.shared.proxy_turn.notify_all();
        }
    }
}

impl Drop for ProxyTurn<'_> {
    fn drop(&mut self) {
        self.shrink(0);
    }
}

impl Shared {
    /// The store is used by one thread at a time. A handler that panicked
    /// while holding it left nothing half done that the next would trip
    /// on: the store's own transactions see to that.
    fn app(&self) -> MutexGuard<'_, App> {
        self.app.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The refusal of a request that writes, if another program has been writing to the store
    /// for as long as is waited for. Asked right before the request is answered, and with
    /// nothing held.
    fn no_store(&self) -> Option<Response> {
        let why = to_write(&self.app, busy::REQUEST).err()?;
        Some(failed(&why.into()))
    }

    /// Tells a client that uses DPoP its next nonce, with the answer. Every
    /// answer to a request that could be read goes through here, those that
    /// take the place of another too.
    fn marked(&self, mut response: Response, dpop: bool) -> Response {
        if dpop {
            self.oauth.mark(&mut response);
        }
        response
    }

    /// Writes to the log that `what` failed for want of another service, unless
    /// the log has been told of enough of them lately. While a service is out
    /// of reach, every app here asks for it again and again.
    fn could_not_pass_on(&self, what: &str, why: &solarpds_fetch::Error) {
        let said = self.not_passed_on.lock();
        let line = said.unwrap_or_else(PoisonError::into_inner).one_more(
            self.oauth.now_ms(),
            || {
                let why = solarpds_fetch::printable(why.to_string().as_bytes(), 300);
                format!("{what}: {why}")
            },
            "passing requests on",
        );
        if let Some(line) = line {
            log(format_args!("{line}"));
        }
    }

    /// Waits for a turn to pass a request on, up to [`Limits::proxy_wait`]. If
    /// the service's address was looked up, `found_for` says for whose app, by a
    /// short name.
    fn proxy_turn(&self, found_for: Option<u64>) -> Option<ProxyTurn<'_>> {
        let most = self.limits.max_proxied;
        let half = looked_up(most);
        // Whether one more fits beside those that count, which may be `answers` in all.
        let room = |taken: &[Share], answers: usize, counts: &dyn Fn(Option<u64>) -> bool| {
            let counted = taken.iter().filter(|(who, _)| counts(*who));
            let held: usize = counted.map(|(_, bytes)| bytes).sum();
            held.saturating_add(MAX_PROXY_ANSWER) <= answers.saturating_mul(MAX_PROXY_ANSWER)
        };
        let fits = |taken: &[Share]| {
            room(taken, most, &|_| true)
                && (found_for.is_none()
                    || room(taken, half, &|who| who.is_some())
                        && room(taken, (half - 1).max(1), &|who| who == found_for))
        };
        let mut taken = self.proxying.lock().unwrap_or_else(PoisonError::into_inner);
        // Whoever waits keeps the place of a connection, which no newcomer can have. So those
        // who wait for a service that was looked up never have more than half of the places.
        // Each has a share too, of no bytes.
        let waits = (found_for, 0);
        if found_for.is_some() {
            let waiting = |whose: &dyn Fn(Option<u64>) -> bool| {
                let all = taken.iter().filter(|(_, bytes)| *bytes == 0);
                all.filter(|(who, _)| whose(*who)).count()
            };
            let places = self.limits.max_connections;
            if !fits(&taken)
                && (waiting(&|who| who == found_for) >= (places / 4).max(1)
                    || waiting(&|_| true) >= (places / 2).max(1))
            {
                return None;
            }
            taken.push(waits);
        }
        let (mut taken, _) = self
            .proxy_turn
            .wait_timeout_while(taken, self.limits.proxy_wait, |taken| !fits(taken))
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = taken.iter().position(|share| *share == waits) {
            taken.swap_remove(at);
        }
        if !fits(&taken) {
            return None;
        }
        let share = (found_for, MAX_PROXY_ANSWER);
        taken.push(share);
        Some(ProxyTurn {
            shared: self,
            share,
        })
    }

    fn places(&self) -> MutexGuard<'_, Places> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn subscribers(&self) -> MutexGuard<'_, Subscribers> {
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Hears the word that a writer to the store has given, whoever it is.
    fn hear(&self, word: &[u8]) {
        if word == [solarpds_store::ACTIVE] {
            self.notifier.has_come();
        }
        self.news(true);
    }

    /// Wakes the firehose subscribers if another connection has committed to
    /// the store since this was last asked: what a client's ping or another
    /// process's word sets off. Asking costs one small question of the
    /// store, where waking every subscriber costs each a look at the store.
    ///
    /// A commit made through the server's own connection does not change
    /// `data_version`, so whatever writes through it must wake the
    /// subscribers itself with [`crate::Events::poke`], as a write asked
    /// for over the network does.
    ///
    /// Whoever tells other servers hears of it too, and of every `word` even
    /// if nothing was committed elsewhere: it may say that the server is awake
    /// again, or is to wind down. They look at the store only if there is
    /// something in it for them, since the server's own commits come here as
    /// words as well.
    fn news(&self, word: bool) {
        let app = self.app();
        let version = app.store().data_version().ok();
        let moved = {
            let mut seen = self.version.lock().unwrap_or_else(PoisonError::into_inner);
            let moved = version.is_none() || *seen != version;
            *seen = version.or(*seen);
            moved
        };
        if word || moved {
            self.notifier.heard(app.store());
        }
        self.oauth.keeping.heard(app.store());
        let events = app.events().clone();
        drop(app);
        if moved {
            events.poke();
        }
    }

    /// Finds a place for a new connection: a free one, or the place of the
    /// connection that has waited longest for its next request, or whose
    /// request has been longest arriving, or else of the one whose client has
    /// let its answer wait for longest. While bodies from apps someone signed
    /// in to have no more than a quarter of the places, one goes only when
    /// there is no other to go. `None` if every place is in use.
    fn admit(self: &Arc<Self>, stream: &Arc<TcpStream>) -> Option<Place> {
        let socket = stream.clone();
        let mut places = self.places();
        if places.held() >= self.limits.max_connections {
            // The bodies apps are sending go last only while they have no
            // more than a quarter of the places. With one in every place,
            // everyone else would have a single place between them, each
            // newcomer putting out the one before.
            let bodies = |e: &&Entry| e.yields_last && !e.displaced;
            let bodies = places.entries.iter().filter(bodies).count();
            let few = bodies <= self.limits.max_connections / 4;
            let first = places
                .entries
                .iter_mut()
                .filter_map(|e| e.turn_to_go(few, self.limits.stall).map(|turn| (turn, e)))
                .min_by_key(|(turn, _)| *turn)
                .map(|(_, e)| e)?;
            Places::displace(first);
        }
        let id = places.next_id;
        places.next_id += 1;
        places.entries.push(Entry {
            id,
            socket,
            waiting_since: Some(Instant::now()),
            arriving_since: None,
            yields_last: false,
            stream: false,
            stuck_since: None,
            displaced: false,
        });
        Some(Place {
            shared: self.clone(),
            id,
        })
    }
}

/// A connection's place. Given back when its thread ends, however it ends.
struct Place {
    shared: Arc<Shared>,
    id: u64,
}

impl Place {
    /// Marks the connection as waiting for its next request, which lets a
    /// newer one take its place. Returns `false` if that has happened
    /// already.
    fn waiting(&self) -> bool {
        self.mark(|entry| {
            entry.arriving_since = None;
            entry.yields_last = false;
            entry.waiting_since.get_or_insert_with(Instant::now);
        })
    }

    /// Marks the connection as closing: it only waits, for [`PATIENCE`] at
    /// most, for the client to go. A client that has sent all it means to
    /// loses nothing if the connection ends now, and its place may go to a
    /// newcomer as an idle connection's may. A client still sending, as one
    /// sending a body the server refused before reading it, would lose the
    /// refusal if the connection ended with its input unread: with `until`,
    /// its place goes to a newcomer only after the places of connections
    /// that began waiting before then, so that an idle crowd arriving
    /// meanwhile gives way among itself. A quarter of the places at most
    /// are kept so; beyond that, a client still sending waits as an idle
    /// one does, and a crowd of them cannot hold every place. Returns
    /// `false` if its place has been taken.
    fn closing(&self, until: Option<Instant>) -> bool {
        let now = Instant::now();
        let most = self.shared.limits.max_connections / 4;
        let mut places = self.shared.places();
        let kept = places
            .entries
            .iter()
            .filter(|e| e.id != self.id && !e.displaced && e.waiting_since.is_some_and(|w| w > now))
            .count();
        match places.entry(self.id) {
            Some(entry) if !entry.displaced => {
                entry.arriving_since = None;
                entry.yields_last = false;
                // Marked again once the client is found still sending: if
                // no place may be kept for it, it keeps its turn.
                entry.waiting_since = Some(match (until, entry.waiting_since) {
                    (Some(until), _) if kept < most => until,
                    (_, Some(since)) if since <= now => since,
                    _ => now,
                });
                true
            }
            _ => false,
        }
    }

    /// Marks the connection as reading a request whose head began to arrive
    /// at `since`. Returns `false` if its place has been taken.
    fn arriving(&self, since: Instant) -> bool {
        self.mark(|entry| {
            entry.waiting_since = None;
            entry.arriving_since = Some(since);
            entry.yields_last = false;
        })
    }

    /// Marks the connection as reading the body of a request from an app
    /// someone signed in to with OAuth. Returns `false` if its place has
    /// been taken.
    fn app_body(&self) -> bool {
        self.mark(|entry| {
            entry.waiting_since = None;
            entry.arriving_since = Some(Instant::now());
            entry.yields_last = true;
        })
    }

    /// Marks the connection as busy with a request, which keeps its place.
    /// Returns `false` if its place was taken while the request arrived:
    /// the request is not answered.
    fn busy(&self) -> bool {
        self.mark(|entry| {
            entry.waiting_since = None;
            entry.arriving_since = None;
            entry.yields_last = false;
        })
    }

    fn mark(&self, change: impl FnOnce(&mut Entry)) -> bool {
        let mut places = self.shared.places();
        match places.entry(self.id) {
            Some(entry) if !entry.displaced => {
                change(entry);
                true
            }
            _ => false,
        }
    }

    /// Takes one of the places for long answers: a free one, or the place
    /// of the long answer whose writer has waited longest, past
    /// [`Limits::stall`], for its client to take more. That connection ends.
    /// A stalled reader keeps its place only while nobody else wants it.
    /// `None` if every place is in use by a reader that is keeping up.
    fn take_stream(&self, max: usize) -> Option<StreamPlace<'_>> {
        let mut places = self.shared.places();
        let held = |e: &&Entry| !e.displaced && e.stream;
        if places.entries.iter().filter(held).count() >= max {
            let stall = self.shared.limits.stall;
            let stuck = places
                .entries
                .iter_mut()
                .filter(|e| !e.displaced && e.stream && e.id != self.id)
                .filter_map(|e| e.stuck_since.map(|since| (since, e)))
                .filter(|(since, _)| since.elapsed() >= stall)
                .min_by_key(|(since, _)| *since)
                .map(|(_, e)| e)?;
            Places::displace(stuck);
        }
        let entry = places.entry(self.id)?;
        entry.stream = true;
        Some(StreamPlace(self))
    }

    /// Whether it holds one of the places for long answers.
    fn has_stream(&self) -> bool {
        let mut places = self.shared.places();
        places.entry(self.id).is_some_and(|entry| entry.stream)
    }

    /// Notes whether the connection's answer is waiting on the client.
    fn stuck(&self, stuck: bool) {
        let mut places = self.shared.places();
        if let Some(entry) = places.entry(self.id) {
            entry.stuck_since = stuck.then(|| entry.stuck_since.unwrap_or_else(Instant::now));
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut places = self.shared.places();
        places.entries.retain(|e| e.id != self.id);
    }
}

/// One of the places for an export, a large blob or an archive, given back
/// when the answer ends.
struct StreamPlace<'a>(&'a Place);

impl Drop for StreamPlace<'_> {
    fn drop(&mut self) {
        let mut places = self.0.shared.places();
        if let Some(entry) = places.entry(self.0.id) {
            entry.stream = false;
        }
    }
}

/// One firehose subscriber's entry in the list of places.
struct Subscriber {
    id: u64,
    /// Its socket, so that the place can be taken back.
    socket: Arc<TcpStream>,
    /// Who it is, as far as can be told: see [`client_key`].
    client: Option<Client>,
    /// When its client last sent a frame, or subscribed.
    heard: Instant,
}

/// A subscriber's address, as far as it can be told, and the group it is
/// counted in: see [`Limits::subscribers_per_address`] and
/// [`Limits::subscribers_per_group`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Client {
    /// An IPv4 address, or an IPv6 address's /64.
    address: IpAddr,
    /// Its /24, or its /48.
    group: IpAddr,
}

/// Whether an address is this machine or a private network: where the
/// proxy in front of the server would connect from, and where a server may be asked
/// without TLS.
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                // Shared address space, as Tailscale and other overlays use.
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_local(IpAddr::V4(v4)),
            None => {
                let first = v6.segments().first().copied().unwrap_or(0);
                v6.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
            }
        },
    }
}

/// One entry of `X-Forwarded-For`: an address, possibly with a port, as
/// `192.0.2.1:4711` or `[2001:db8::1]:4711`.
fn forwarded_address(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    entry
        .parse::<IpAddr>()
        .ok()
        .or_else(|| entry.parse::<std::net::SocketAddr>().ok().map(|a| a.ip()))
        .or_else(|| {
            entry
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .and_then(|inner| inner.parse::<IpAddr>().ok())
        })
}

/// Who a subscriber is, as far as can be told. A connection from the
/// internet is its own address. One from this machine or a private network
/// (`local`, which includes the server's own address) came through proxies,
/// each of which adds the address it was reached from to `X-Forwarded-For`:
/// the entries are read from the nearest, past every local one, and the
/// first that is not local is the client. Entries further out were written
/// by the client and are not believed. `None` when the proxies give no
/// such address, so that clients cannot be told apart.
fn client_key(
    peer: Option<IpAddr>,
    server: Option<IpAddr>,
    forwarded_for: Option<&str>,
) -> Option<Client> {
    // A dual-stack listener sees an IPv4 peer, and itself, as IPv4-mapped
    // IPv6, where a proxy writes the plain IPv4 address.
    let server = server.map(|ip| ip.to_canonical());
    let local = |ip: IpAddr| is_local(ip) || Some(ip.to_canonical()) == server;
    let peer = peer?;
    let ip = if local(peer) {
        let mut entries = forwarded_for?.rsplit(',');
        loop {
            let ip = forwarded_address(entries.next()?)?;
            if !local(ip) {
                break ip;
            }
        }
    } else {
        peer
    };
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    };
    Some(match ip {
        IpAddr::V4(v4) => Client {
            address: ip,
            group: IpAddr::V4(Ipv4Addr::from(u32::from(v4) & 0xffff_ff00)),
        },
        IpAddr::V6(v6) => {
            let bits = u128::from(v6);
            Client {
                address: IpAddr::V6(Ipv6Addr::from(bits & !((1u128 << 64) - 1))),
                group: IpAddr::V6(Ipv6Addr::from(bits & !((1u128 << 80) - 1))),
            }
        }
    })
}

/// Who holds the places for firehose subscribers.
#[derive(Default)]
struct Subscribers {
    entries: Vec<Subscriber>,
    next_id: u64,
}

/// One of the places for a firehose subscriber, given back when the
/// subscription ends.
struct SubscriberPlace {
    shared: Arc<Shared>,
    id: u64,
}

impl SubscriberPlace {
    /// A place for a subscriber from `client`: a free one, or one taken
    /// from another subscriber as [`Limits::max_subscribers`] and
    /// [`Limits::subscribers_per_address`] say, whose connection then ends.
    /// Otherwise the reason it is refused.
    fn take(
        shared: &Arc<Shared>,
        stream: &Arc<TcpStream>,
        client: Option<Client>,
    ) -> Result<Self, &'static str> {
        const BUSY: &str = "Too many firehose subscribers; try again shortly";
        let limits = &shared.limits;
        let socket = stream.clone();
        let mut subscribers = shared.subscribers();
        let entries = &subscribers.entries;
        // The one of `pick` heard from least recently.
        let least_heard = |pick: &dyn Fn(&Subscriber) -> bool| {
            entries
                .iter()
                .enumerate()
                .filter(|(_, s)| pick(s))
                .min_by_key(|(_, s)| s.heard)
                .map(|(i, _)| i)
        };
        let group_of = |c: Option<Client>| c.map(|c| c.group);
        let in_group = |entries: &[Subscriber], group: Option<IpAddr>| match group {
            Some(group) => entries
                .iter()
                .filter(|s| group_of(s.client) == Some(group))
                .count(),
            None => 0,
        };
        let now = Instant::now();
        let quiet = |s: &Subscriber| now.duration_since(s.heard) >= limits.quiet;
        let address_of = |s: &Subscriber| s.client.map(|c| c.address);
        // At its address's or group's limit, a newcomer may take only a
        // place of that address or group whose client has been quiet past
        // the limit: most likely its own, from before its connection died.
        // A place still in use is not taken, or clients behind one address,
        // or neighbours in one block, would throw each other out for ever.
        let mut gone = None;
        if let Some(me) = client {
            if entries
                .iter()
                .filter(|s| address_of(s) == Some(me.address))
                .count()
                >= limits.subscribers_per_address
            {
                gone = Some(
                    least_heard(&|s| address_of(s) == Some(me.address) && quiet(s))
                        .ok_or("Too many firehose subscribers from one address")?,
                );
            } else if in_group(entries, Some(me.group)) >= limits.subscribers_per_group {
                gone = Some(
                    least_heard(&|s| group_of(s.client) == Some(me.group) && quiet(s))
                        .ok_or("Too many firehose subscribers from one network")?,
                );
            }
        }
        if gone.is_none() && entries.len() >= limits.max_subscribers {
            let quietest = least_heard(&quiet);
            // The group with the most places gives up the one heard from
            // least recently, if it holds at least two more than the
            // newcomer's: so that no group, however busily its clients
            // ping, keeps others out, and two cannot trade a place back and
            // forth. Not its newest: a client that reconnected after its
            // connection died has a dead place older than its live one.
            let mine = in_group(entries, group_of(client));
            let crowded = || {
                entries
                    .iter()
                    .filter_map(|s| s.client.map(|c| c.group))
                    .map(|group| (in_group(entries, Some(group)), group))
                    .filter(|(held, _)| *held >= mine + 2)
                    .max_by_key(|(held, _)| *held)
                    .and_then(|(_, group)| least_heard(&|s| group_of(s.client) == Some(group)))
            };
            gone = Some(quietest.or_else(crowded).ok_or(BUSY)?);
        }
        if let Some(gone) = gone {
            let gone = subscribers.entries.swap_remove(gone);
            let _ = gone.socket.shutdown(Shutdown::Both);
        }
        let id = subscribers.next_id;
        subscribers.next_id += 1;
        subscribers.entries.push(Subscriber {
            id,
            socket,
            client,
            heard: Instant::now(),
        });
        Ok(SubscriberPlace {
            shared: shared.clone(),
            id,
        })
    }

    /// Notes that the client has just said something.
    fn heard(&self) {
        let mut subscribers = self.shared.subscribers();
        if let Some(entry) = subscribers.entries.iter_mut().find(|s| s.id == self.id) {
            entry.heard = Instant::now();
        }
    }

    /// Gives the place back before the connection has ended: to be called
    /// before the client is told that this is the end. It may come back the
    /// moment it hears so, and would else find its own place still taken.
    /// Until the client has gone, the connection is held to the limits that
    /// every connection is held to.
    fn give_back(&self) {
        self.shared
            .subscribers()
            .entries
            .retain(|s| s.id != self.id);
    }
}

impl Drop for SubscriberPlace {
    fn drop(&mut self) {
        self.give_back();
    }
}

/// Serves connections arriving on `listener` until the process ends.
///
/// Returns only if the listener itself fails.
pub fn serve(listener: TcpListener, app: App, limits: Limits) -> io::Error {
    serve_with(listener, app, limits, Notifier::new)
}

/// [`serve`], with what tells other servers of changes made by `notifier`.
fn serve_with(
    listener: TcpListener,
    app: App,
    limits: Limits,
    notifier: impl FnOnce(Arc<Mutex<App>>, Arc<Memory>) -> Notifier,
) -> io::Error {
    let oauth = app.oauth().clone();
    let app = Arc::new(Mutex::new(app));
    let shared = Arc::new(Shared {
        notifier: notifier(app.clone(), oauth.clone()),
        oauth,
        app,
        limits,
        places: Mutex::new(Places::default()),
        subscribers: Mutex::new(Subscribers::default()),
        turned_away: Mutex::new(TurnedAway::default()),
        version: Mutex::new(None),
        proxying: Mutex::default(),
        proxy_turn: Condvar::new(),
        kept: Kept::up_to(limits.kept),
        not_passed_on: Mutex::new(Said::new()),
        looking: Mutex::new(Looking::new(Instant::now())),
    });
    listen_for_news(&shared);
    shared.begin_looking();
    shared.begin_copying();
    // What another server was to be told when this one stopped is still to be
    // told.
    shared.notifier.heard(shared.app().store());
    let crawl = shared.app().take_crawl();
    if let Some(crawl) = crawl {
        crawl::start(shared.app.clone(), crawl);
    }
    let mut failures = 0u32;
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => Arc::new(stream),
            // A connection that went away before it was picked up. ESP-IDF calls it one
            // that is not connected.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionAborted | ErrorKind::Interrupted | ErrorKind::NotConnected
                ) =>
            {
                continue;
            }
            Err(e) => {
                // Most likely out of file descriptors. Trying again at once
                // would spin, so wait for some to be given back. If it goes
                // on failing the listener itself is broken, and whatever
                // started this process is better placed to start it again.
                failures += 1;
                if failures > 50 {
                    return e;
                }
                log(format_args!("accepting a connection: {e}"));
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        };
        failures = 0;
        let _ = socket2::SockRef::from(&stream).set_send_buffer_size(shared.limits.send_buffer);
        let Some(place) = shared.admit(&stream) else {
            busy(&stream);
            continue;
        };
        let spawned = std::thread::Builder::new()
            .name("connection".into())
            .stack_size(shared.limits.stack)
            .spawn(move || {
                // Errors here are the client's connection failing, which is
                // the client's business.
                let _ = connection(stream, &place);
                // What was kept for the next client's request and is too old by now.
                // See `Limits::kept`.
                place.shared.kept.tidy();
            });
        if let Err(e) = spawned {
            log(format_args!("starting a thread: {e}"));
        }
    }
}

/// Listens on the store's Unix socket for word from other processes that
/// they have written to it, as `solarpds write` does after each commit.
/// The thread sleeps until a datagram comes. Without the socket, what is
/// written elsewhere is found when a subscriber's client next sends a frame, or
/// when this server writes: until then no subscriber hears of it, and no relay
/// is asked for it.
fn listen_for_news(shared: &Arc<Shared>) {
    // Where no other program can be, the store has no socket and says it in this one.
    if let Some(words) = solarpds_store::heard_here() {
        let hearing = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("news".into())
            .stack_size(shared.limits.stack)
            .spawn(move || words.iter().for_each(|word| hearing.hear(&[word])));
        if let Err(e) = spawned {
            log(format_args!("starting a thread: {e}"));
        }
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        use std::os::unix::net::UnixDatagram;
        let path = shared.app().store().poke_path();
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_socket()) {
            // Another server on the same store, still listening: its
            // subscribers would lose their word of other processes' writes
            // if this one took the socket. One left by a server that has
            // stopped refuses the connection, and is replaced.
            let listening = UnixDatagram::unbound()
                .and_then(|probe| probe.connect(&path))
                .is_ok();
            if listening {
                log(format_args!(
                    "another server is listening at {}; this one finds what others write only \
                     when a reader of the firehose next sends a frame or it writes itself: until \
                     then no reader hears of it, and no relay is asked for it",
                    path.display()
                ));
                return;
            }
            let _ = std::fs::remove_file(&path);
        }
        let socket = match UnixDatagram::bind(&path) {
            Ok(socket) => socket,
            Err(e) => {
                log(format_args!(
                    "listening at {} for other processes' writes: {e}; what they write is found \
                     only when a reader of the firehose next sends a frame or this server writes: \
                     until then no reader hears of it, and no relay is asked for it",
                    path.display()
                ));
                return;
            }
        };
        let shared = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("news".into())
            .stack_size(shared.limits.stack)
            .spawn(move || {
                let mut byte = [0u8; 16];
                loop {
                    match socket.recv(&mut byte) {
                        Ok(n) => shared.hear(byte.get(..n).unwrap_or_default()),
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(e) => {
                            log(format_args!("listening for other processes' writes: {e}"));
                            return;
                        }
                    }
                }
            });
        if let Err(e) = spawned {
            log(format_args!("starting a thread: {e}"));
        }
    }
}

/// Tells a client there is no room, without letting it hold anything up.
fn busy(mut stream: &TcpStream) {
    let response = refusal(503, "ServiceUnavailable", "Too many connections");
    let mut out = Vec::new();
    if let Body::Bytes(body) = &response.body
        && whole(&mut out, &response, body, false, false).is_ok()
    {
        // This runs on the thread that accepts connections, so it must
        // not wait. A new connection has room for a few hundred bytes; if
        // this one somehow has not, it goes without.
        let _ = stream.set_nonblocking(true);
        let _ = stream.write(&out);
    }
}

/// How many long answers, exports and videos, may run at once: one while
/// thrifty, when what can wait, waits.
fn long_places(app: &App, limits: &Limits) -> usize {
    match app.store().power() {
        Ok(power) if power.state == PowerState::Thrifty => 1,
        _ => limits.max_streams,
    }
}

fn now() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn head(
    out: &mut Vec<u8>,
    response: &Response,
    length: Length,
    keep_alive: bool,
) -> io::Result<()> {
    if !write_response_head(out, response, length, keep_alive, now()) {
        return Err(io::Error::other("a response header could not be written"));
    }
    Ok(())
}

fn whole(
    out: &mut Vec<u8>,
    response: &Response,
    body: &[u8],
    keep_alive: bool,
    head_only: bool,
) -> io::Result<()> {
    if !write_whole_response(out, response, body, keep_alive, head_only, now()) {
        return Err(io::Error::other("a response header could not be written"));
    }
    Ok(())
}

/// What became of a wait for a request.
enum Next {
    /// A response to send, how much input the request used, and what the
    /// request said about itself.
    Respond {
        response: Response,
        /// The turn of a session that moves an account, until a long response is sent.
        turn: Option<Turn>,
        used: usize,
        head_only: bool,
        keep_alive: bool,
        http11: bool,
        /// Whether the client uses DPoP, and is to be told its next nonce.
        dpop: bool,
    },
    /// The request was no good. Send this and close. Whether the request
    /// was `HEAD`, as far as can be told.
    Refuse(Response, bool),
    /// A procedure, whose body is still to be read: what it needs of the
    /// head, how much input the head used, and how the body is delimited.
    Procedure {
        call: Call,
        takes: Takes,
        needs: Needs,
        used: usize,
        framing: solarpds_http::Body,
        expect_continue: bool,
        keep_alive: bool,
        http11: bool,
        dpop: bool,
    },
    /// Something of signing in with OAuth, whose body, if it has one, is
    /// still to be read.
    Oauth {
        call: oauth::Call,
        used: usize,
        framing: solarpds_http::Body,
        expect_continue: bool,
        keep_alive: bool,
        head_only: bool,
        http11: bool,
        dpop: bool,
    },
    /// Something of spaces, whose body, if it has one, is still to be read.
    Space {
        call: Box<space::Call>,
        used: usize,
        framing: solarpds_http::Body,
        expect_continue: bool,
        keep_alive: bool,
        head_only: bool,
        http11: bool,
        dpop: bool,
    },
    /// Something that only a move of an account asks, whose body, if it has one,
    /// is still to be read.
    Moving {
        call: Box<moving::Call>,
        used: usize,
        framing: solarpds_http::Body,
        expect_continue: bool,
        keep_alive: bool,
        head_only: bool,
        http11: bool,
        dpop: bool,
    },
    /// A request for another service, to pass on once its body, if it has
    /// one, has been read.
    Proxy {
        call: ProxyCall,
        used: usize,
        framing: solarpds_http::Body,
        expect_continue: bool,
        keep_alive: bool,
        head_only: bool,
        http11: bool,
        dpop: bool,
    },
    /// The connection is finished with, and there is nothing to send.
    Close,
}

/// Whether what has arrived of a request that cannot be read says it is a
/// `HEAD` request, whose answer must have no body.
fn asks_for_head(buf: &[u8]) -> bool {
    // Empty lines before a request are allowed, and skipped.
    let start = buf
        .iter()
        .position(|b| !matches!(b, b'\r' | b'\n'))
        .unwrap_or(buf.len());
    buf.get(start..)
        .is_some_and(|rest| rest.starts_with(b"HEAD "))
}

/// Reads until `buf` holds the head of a request, and answers it.
///
/// `first` says whether this would be the connection's first request.
fn next(mut stream: &TcpStream, buf: &mut Vec<u8>, place: &Place, first: bool) -> io::Result<Next> {
    let shared = &place.shared;
    let limits = &shared.limits;
    // Empty lines before a request are allowed, and mean nothing: they do
    // not start one.
    skip_empty_lines(buf);
    // If part of a request is already here, its time has started.
    let mut began = (!buf.is_empty()).then(Instant::now);
    if let Some(since) = began
        && !place.arriving(since)
    {
        return Ok(Next::Close);
    }
    loop {
        match parse(buf, limits.max_head) {
            Ok(Some((request, used))) => {
                if !place.busy() {
                    return Ok(Next::Close);
                }
                shared.look();
                shared.copy();
                let dpop = oauth::brings_proof(&request);
                if let Some(mut call) = oauth::call(&request) {
                    call.from = client_key(
                        stream.peer_addr().ok().map(|a| a.ip()),
                        stream.local_addr().ok().map(|a| a.ip()),
                        forwarded_for(&request).as_deref(),
                    )
                    .map(|client| client.group);
                    return Ok(Next::Oauth {
                        call,
                        used,
                        framing: request.body,
                        expect_continue: request.expect_continue,
                        keep_alive: request.keep_alive,
                        head_only: request.method == "HEAD",
                        http11: request.http11,
                        dpop,
                    });
                }
                // A proof's signature is checked before the store is taken.
                let credentials = shared.oauth.credentials(&request);
                // What is about spaces is told by its name, whichever way it
                // is asked and whatever service it names.
                let from = || {
                    client_key(
                        stream.peer_addr().ok().map(|a| a.ip()),
                        stream.local_addr().ok().map(|a| a.ip()),
                        forwarded_for(&request).as_deref(),
                    )
                    .map(|client| client.group)
                };
                let known = |service: &str| shared.app().knows_service(service);
                if let Some(call) = space::call(&request, &credentials, &from, &known) {
                    return Ok(Next::Space {
                        call: Box::new(call),
                        used,
                        framing: request.body,
                        expect_continue: request.expect_continue,
                        keep_alive: request.keep_alive,
                        head_only: request.method == "HEAD",
                        http11: request.http11,
                        dpop,
                    });
                }
                if let Some(call) = moving::call(&request, &credentials) {
                    return Ok(Next::Moving {
                        call: Box::new(call),
                        used,
                        framing: request.body,
                        expect_continue: request.expect_continue,
                        keep_alive: request.keep_alive,
                        head_only: request.method == "HEAD",
                        http11: request.http11,
                        dpop,
                    });
                }
                // A procedure's body is read before the store is taken: a
                // slow client must not hold up everyone else.
                if let Some((call, takes, needs)) = procedure_call(&request, &credentials) {
                    return Ok(Next::Procedure {
                        call,
                        takes,
                        needs,
                        used,
                        framing: request.body,
                        expect_continue: request.expect_continue,
                        keep_alive: request.keep_alive,
                        http11: request.http11,
                        dpop,
                    });
                }
                // So is a request for another service: the answer is waited
                // for with the store not taken.
                let hosted = |who: &str| {
                    let app = shared.app();
                    let found = if who.starts_with("did:") {
                        app.store().account(who)
                    } else {
                        app.store().account_by_handle(who)
                    };
                    found.is_ok_and(|found| found.is_some())
                };
                if let Some(call) = proxy_call(&request, &credentials, &hosted) {
                    return Ok(Next::Proxy {
                        call,
                        used,
                        framing: request.body,
                        expect_continue: request.expect_continue,
                        keep_alive: request.keep_alive,
                        head_only: request.method == "HEAD",
                        http11: request.http11,
                        dpop,
                    });
                }
                let (response, turn) = respond_with(&shared.app(), &request, &credentials);
                return Ok(Next::Respond {
                    response,
                    turn,
                    used,
                    head_only: request.method == "HEAD",
                    // A body is never read here, so what follows a request
                    // that has one cannot be told from the body. The
                    // connection ends with the response.
                    keep_alive: request.keep_alive && !request.has_body(),
                    http11: request.http11,
                    dpop,
                });
            }
            Ok(None) => {}
            Err(e) => {
                return Ok(Next::Refuse(
                    refusal(e.status(), "InvalidRequest", &e.to_string()),
                    asks_for_head(buf),
                ));
            }
        }
        let wait = match began {
            None => {
                // Between requests the place is anyone's who needs it.
                if !place.waiting() {
                    return Ok(Next::Close);
                }
                if first { limits.first } else { limits.idle }
            }
            Some(began) => match limits.head.checked_sub(began.elapsed()) {
                Some(left) if !left.is_zero() => left,
                _ => return Ok(late(buf)),
            },
        };
        stream.set_read_timeout(Some(wait.max(SHORTEST)))?;
        let mut piece = [0u8; 4096];
        match stream.read(&mut piece) {
            Ok(0) => return Ok(Next::Close),
            Ok(n) => {
                buf.extend_from_slice(piece.get(..n).unwrap_or_default());
                if began.is_none() {
                    skip_empty_lines(buf);
                    if !buf.is_empty() {
                        let now = Instant::now();
                        if !place.arriving(now) {
                            return Ok(Next::Close);
                        }
                        began = Some(now);
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                // Nothing came in time. With no request begun that is an
                // idle connection, closed quietly.
                return Ok(if began.is_some() {
                    late(buf)
                } else {
                    Next::Close
                });
            }
            Err(e) => return Err(e),
        }
    }
}

/// Removes empty lines from the start of what has arrived.
fn skip_empty_lines(buf: &mut Vec<u8>) {
    let start = buf
        .iter()
        .position(|b| !matches!(b, b'\r' | b'\n'))
        .unwrap_or(buf.len());
    buf.drain(..start);
}

/// Writes all of `data`, giving up if the client does not take it at the
/// rate the limits ask for: each 64 KiB within [`Limits::write`]. What is no
/// answer goes this way: a word to go on, and what a subscriber is sent, whose
/// place is given up by [rules of its own](SubscriberPlace).
fn send(stream: &TcpStream, data: &[u8], limits: &Limits) -> io::Result<()> {
    for slice in data.chunks(SLICE) {
        send_slice(stream, slice, limits.write, None)?;
    }
    Ok(())
}

/// The same, for an answer or a part of one: whenever the writer waits on
/// the client, its place says since when, so that a newcomer can take the
/// place of the one that has waited longest.
fn answer_with(stream: &TcpStream, data: &[u8], place: &Place) -> io::Result<()> {
    let limits = &place.shared.limits;
    for slice in data.chunks(SLICE) {
        send_slice(stream, slice, limits.write, Some(place))?;
    }
    Ok(())
}

fn send_slice(
    mut stream: &TcpStream,
    mut data: &[u8],
    allowed: Duration,
    place: Option<&Place>,
) -> io::Result<()> {
    let began = Instant::now();
    while !data.is_empty() {
        // The kernel's own timeout only covers a write that moves nothing
        // at all, so it is set afresh to what is left of the allowance.
        let left = allowed
            .checked_sub(began.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or(ErrorKind::TimedOut)?;
        stream.set_write_timeout(Some(left.max(SHORTEST)))?;
        if let Some(place) = place {
            place.stuck(true);
        }
        match stream.write(data) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => {
                data = data.get(n..).unwrap_or_default();
                if let Some(place) = place {
                    place.stuck(false);
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn late(buf: &[u8]) -> Next {
    Next::Refuse(
        refusal(408, "RequestTimeout", "the request took too long to arrive"),
        asks_for_head(buf),
    )
}

/// Closes a connection the client may still be writing to.
///
/// Closing with unread input makes the kernel reset the connection, and a
/// reset can overtake the response and destroy it before the client reads
/// it. So: say there is no more to come, then take in and discard what the
/// client sends for a short while, then close. The while is bounded by
/// time and not by bytes: a proxy passing on a large body takes a moment
/// to stop, and closing on it before then loses the answer.
fn close_gently(mut stream: &TcpStream, place: &Place) {
    // Nothing more is asked of the connection: it only waits for the client
    // to go, and its place may go to a newcomer meanwhile. A client that
    // sends requests which end their connections, one after another, then
    // holds no place for long. One still sending is given longer, as
    // `Place::closing` says.
    let until = Instant::now() + PATIENCE;
    let mut sending = match unread(stream) {
        Some(sending) => sending,
        // The client has gone already.
        None => return,
    };
    if !place.closing(sending.then_some(until)) {
        return;
    }
    let _ = stream.shutdown(Shutdown::Write);
    let mut scrap = [0u8; 4096];
    while let Some(left) = until
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
    {
        if stream.set_read_timeout(Some(left.max(SHORTEST))).is_err() {
            break;
        }
        match stream.read(&mut scrap) {
            Ok(0) | Err(_) => break,
            Ok(_) if !sending => {
                sending = true;
                if !place.closing(Some(until)) {
                    return;
                }
            }
            Ok(_) => {}
        }
    }
}

/// Whether the client has sent what has not been read, without waiting:
/// `None` if it has closed its side and sent nothing more, or the
/// connection has failed.
fn unread(stream: &TcpStream) -> Option<bool> {
    stream.set_nonblocking(true).ok()?;
    let peeked = stream.peek(&mut [0u8; 1]);
    stream.set_nonblocking(false).ok()?;
    match peeked {
        Ok(0) => None,
        Ok(_) => Some(true),
        Err(e) if e.kind() == ErrorKind::WouldBlock => Some(false),
        Err(_) => None,
    }
}

fn connection(stream: Arc<TcpStream>, place: &Place) -> io::Result<()> {
    let shared = &place.shared;
    // Responses are written whole, so there is nothing to gain from the
    // kernel holding a small one back in the hope of more.
    stream.set_nodelay(true)?;
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut first = true;
    loop {
        // What one large request or response needed is not kept while
        // waiting for the next.
        if out.capacity() > KEEP {
            out = Vec::new();
        }
        out.clear();
        if buf.is_empty() && buf.capacity() > KEEP {
            buf = Vec::new();
        }
        // Until a long answer has been sent: the end of this turn of the loop.
        let _turn;
        let (response, used, head_only, keep_alive, http11, dpop) =
            match next(&stream, &mut buf, place, first)? {
                Next::Respond {
                    response,
                    turn,
                    used,
                    head_only,
                    keep_alive,
                    http11,
                    dpop,
                } => {
                    _turn = moving::while_sent(turn, &response);
                    (
                        shared.marked(response, dpop),
                        used,
                        head_only,
                        keep_alive,
                        http11,
                        dpop,
                    )
                }
                Next::Refuse(response, head_only) => {
                    if let Body::Bytes(body) = &response.body {
                        whole(&mut out, &response, body, false, head_only)?;
                        answer_with(&stream, &out, place)?;
                    }
                    close_gently(&stream, place);
                    return Ok(());
                }
                Next::Close => return Ok(()),
                Next::Procedure {
                    call,
                    takes,
                    needs,
                    used,
                    framing,
                    expect_continue,
                    keep_alive,
                    http11,
                    dpop,
                } => {
                    first = false;
                    buf.drain(..used.min(buf.len()));
                    let (mut response, whole_body) = run_procedure(
                        &stream,
                        &mut buf,
                        place,
                        &call,
                        (takes, needs),
                        framing,
                        expect_continue,
                    )?;
                    // Every one of them is for somebody signed in, or gives
                    // the tokens for that.
                    private(&mut response);
                    // A body not read to its end cannot be told from what
                    // follows it: the connection ends with the answer.
                    let keep_alive = keep_alive && whole_body;
                    let answer = (shared.marked(response, dpop), ());
                    let how = How {
                        keep_alive,
                        head_only: false,
                        http11,
                        dpop,
                    };
                    if !finish(&stream, &mut out, place, answer, how)? {
                        return Ok(());
                    }
                    continue;
                }
                Next::Oauth {
                    call,
                    used,
                    framing,
                    expect_continue,
                    keep_alive,
                    head_only,
                    http11,
                    dpop,
                } => {
                    first = false;
                    buf.drain(..used.min(buf.len()));
                    let (response, whole_body) =
                        run_oauth(&stream, &mut buf, place, &call, framing, expect_continue)?;
                    let keep_alive = keep_alive && whole_body;
                    let answer = (shared.marked(response, dpop), ());
                    let how = How {
                        keep_alive,
                        head_only,
                        http11,
                        dpop,
                    };
                    if !finish(&stream, &mut out, place, answer, how)? {
                        return Ok(());
                    }
                    continue;
                }
                Next::Space {
                    call,
                    used,
                    framing,
                    expect_continue,
                    keep_alive,
                    head_only,
                    http11,
                    dpop,
                } => {
                    first = false;
                    buf.drain(..used.min(buf.len()));
                    let (response, whole_body, long) = run_space(
                        &stream,
                        &mut buf,
                        place,
                        &call,
                        (framing, expect_continue),
                        head_only,
                    )?;
                    let keep_alive = keep_alive && whole_body;
                    let answer = (shared.marked(response, dpop), long);
                    let how = How {
                        keep_alive,
                        head_only,
                        http11,
                        dpop,
                    };
                    if !finish(&stream, &mut out, place, answer, how)? {
                        return Ok(());
                    }
                    continue;
                }
                Next::Moving {
                    call,
                    used,
                    framing,
                    expect_continue,
                    keep_alive,
                    head_only,
                    http11,
                    dpop,
                } => {
                    first = false;
                    buf.drain(..used.min(buf.len()));
                    let (mut response, whole_body) =
                        run_moving(&stream, &mut buf, place, &call, (framing, expect_continue))?;
                    // A new account's tokens are among them.
                    private(&mut response);
                    let keep_alive = keep_alive && whole_body;
                    let answer = (shared.marked(response, dpop), ());
                    let how = How {
                        keep_alive,
                        head_only,
                        http11,
                        dpop,
                    };
                    if !finish(&stream, &mut out, place, answer, how)? {
                        return Ok(());
                    }
                    continue;
                }
                Next::Proxy {
                    call,
                    used,
                    framing,
                    expect_continue,
                    keep_alive,
                    head_only,
                    http11,
                    dpop,
                } => {
                    first = false;
                    buf.drain(..used.min(buf.len()));
                    let (mut response, whole_body, turn) =
                        run_proxy(&stream, &mut buf, place, &call, framing, expect_continue)?;
                    private(&mut response);
                    let keep_alive = keep_alive && whole_body;
                    let answer = (shared.marked(response, dpop), turn);
                    let how = How {
                        keep_alive,
                        head_only,
                        http11,
                        dpop,
                    };
                    if !finish(&stream, &mut out, place, answer, how)? {
                        return Ok(());
                    }
                    continue;
                }
            };
        first = false;
        buf.drain(..used.min(buf.len()));

        let how = How {
            keep_alive,
            head_only,
            http11,
            dpop,
        };
        let keep_alive = match &response.body {
            Body::Subscribe {
                cursor,
                forwarded_for,
                user_agent,
            } => {
                let client = client_key(
                    stream.peer_addr().ok().map(|a| a.ip()),
                    stream.local_addr().ok().map(|a| a.ip()),
                    forwarded_for.as_deref(),
                );
                if head_only {
                    let refused = refusal(
                        400,
                        "InvalidRequest",
                        "a subscription is asked for with GET",
                    );
                    let refused = shared.marked(refused, dpop);
                    send_refusal(&stream, &mut out, &refused, false, true, place)?;
                    false
                } else {
                    match SubscriberPlace::take(shared, &stream, client) {
                        Ok(held) => {
                            // A client that vanishes without closing would
                            // otherwise keep its place until a write to it
                            // failed, which on a quiet store is never. The
                            // kernel's probes find it: they begin after two
                            // quiet minutes, every 30 s, and four unanswered
                            // end the connection, four minutes in all. No
                            // thread here wakes for them. Behind a proxy on
                            // this machine they reach only the proxy, which
                            // answers them; there it is the proxy that has
                            // to notice, and the quiet rule that frees the
                            // place when it is wanted.
                            let probes =
                                socket2::TcpKeepalive::new().with_time(Duration::from_secs(120));
                            // `socket2` cannot set these two on ESP-IDF, which has
                            // its own: nine probes, 75 s apart.
                            #[cfg(not(target_os = "espidf"))]
                            let probes = probes
                                .with_interval(Duration::from_secs(30))
                                .with_retries(4);
                            let _ = socket2::SockRef::from(&*stream).set_tcp_keepalive(&probes);
                            head(&mut out, &response, Length::Absent, true)?;
                            let reader = Reader {
                                cursor: *cursor,
                                address: client.map(|client| client.address),
                                agent: user_agent.as_deref(),
                            };
                            let result = subscription(
                                stream,
                                &out,
                                std::mem::take(&mut buf),
                                reader,
                                place,
                                &held,
                            );
                            drop(held);
                            return result;
                        }
                        Err(why) => {
                            let refused =
                                shared.marked(refusal(503, "ServiceUnavailable", why), dpop);
                            send_refusal(&stream, &mut out, &refused, keep_alive, false, place)?;
                            keep_alive
                        }
                    }
                }
            }
            _ => send_answer(&stream, &mut out, place, response, how)?,
        };
        if !keep_alive {
            close_gently(&stream, place);
            return Ok(());
        }
    }
}

/// How an answer is to be sent.
#[derive(Debug, Clone, Copy)]
struct How {
    /// Whether the connection goes on after it.
    keep_alive: bool,
    /// Whether only its head is wanted.
    head_only: bool,
    /// Whether the client speaks HTTP/1.1, and so understands chunks.
    http11: bool,
    /// Whether the client uses DPoP.
    dpop: bool,
}

/// Sends an answer of any kind but the start of a subscription, which takes
/// the connection over and is not sent from here. Returns whether the
/// connection goes on.
///
/// Kept out of [`connection`], as [`run_oauth`] is.
#[inline(never)]
fn send_answer(
    stream: &TcpStream,
    out: &mut Vec<u8>,
    place: &Place,
    response: Response,
    how: How,
) -> io::Result<bool> {
    let How {
        keep_alive,
        head_only,
        http11,
        dpop,
    } = how;
    let shared = &place.shared;
    match &response.body {
        Body::Bytes(body) => {
            send_bytes(stream, out, &response, body, keep_alive, head_only, place)?;
            Ok(keep_alive)
        }
        Body::Repo(export) => {
            // The export has begun, so what its account deletes is set aside
            // for it from now on. Only a few may be sent at once, which
            // bounds the memory that this takes. So where the client is told
            // something else, the export goes first, with the rest of its
            // answer: the writer may wait on the client there as well, and
            // on every connection at once.
            //
            // The length is not known until it has all been read, so it
            // goes out in chunks. HTTP/1.0 has no chunks, and a body
            // that ends with the connection cannot show it was cut
            // short, which an export can be.
            if !http11 {
                let mut refused = refusal(
                    426,
                    "InvalidRequest",
                    "A repo is sent in chunks, which needs HTTP/1.1",
                );
                // RFC 9110 asks that a sender of Upgrade also name it
                // in Connection.
                refused.headers.push(("upgrade", "HTTP/1.1".into()));
                refused.headers.push(("connection", "upgrade".into()));
                let refused = shared.marked(refused, dpop);
                drop(response);
                send_refusal(stream, out, &refused, false, head_only, place)?;
                return Ok(false);
            }
            if head_only {
                head(out, &response, Length::Chunked, keep_alive)?;
                drop(response);
                answer_with(stream, out, place)?;
                return Ok(keep_alive);
            }
            // An answer that is the commit alone is a few hundred bytes,
            // and needs no place for long answers.
            let held = if export.commit_only() {
                None
            } else {
                match take_long(place) {
                    Some(held) => Some(held),
                    None => {
                        drop(response);
                        return refuse_long(stream, out, place, how);
                    }
                }
            };
            head(out, &response, Length::Chunked, keep_alive)?;
            // Taken out of the answer, since it cannot be copied.
            if let Body::Repo(mut export) = response.body {
                send_export(stream, out, &mut export, place)?;
            }
            drop(held);
            Ok(keep_alive)
        }
        Body::Blob(path, size) => {
            let file = std::fs::File::open(path);
            let file = file.as_ref();
            send_stored(stream, out, place, (&response, file, *size), how)
        }
        Body::File(file, size) => {
            send_stored(stream, out, place, (&response, Ok(file), *size), how)
        }
        Body::Length(size) if how.head_only => {
            head(out, &response, Length::Known(*size), keep_alive)?;
            answer_with(stream, out, place)?;
            Ok(keep_alive)
        }
        Body::Length(_) => Err(io::Error::other(
            "there is only a head, and all was asked for",
        )),
        Body::Subscribe { .. } => Err(io::Error::other("a subscription is not sent like this")),
    }
}

/// Takes a place for a long answer, if there is one.
fn take_long(place: &Place) -> Option<StreamPlace<'_>> {
    let shared = &place.shared;
    let most = long_places(&shared.app(), &shared.limits);
    place.take_stream(most)
}

/// Tells a client that every place for long answers is taken. Returns
/// whether the connection goes on.
fn refuse_long(stream: &TcpStream, out: &mut Vec<u8>, place: &Place, how: How) -> io::Result<bool> {
    let refused = place.shared.marked(too_many(), how.dpop);
    send_refusal(stream, out, &refused, how.keep_alive, false, place)?;
    Ok(how.keep_alive)
}

/// Sends an answer whose body is a file: a blob, or an archive made for this
/// answer. Returns whether the connection goes on.
fn send_stored(
    stream: &TcpStream,
    out: &mut Vec<u8>,
    place: &Place,
    (response, file, size): (&Response, Result<&std::fs::File, &io::Error>, u64),
    how: How,
) -> io::Result<bool> {
    let How {
        keep_alive,
        head_only,
        dpop,
        ..
    } = how;
    if head_only {
        head(out, response, Length::Known(size), keep_alive)?;
        answer_with(stream, out, place)?;
        return Ok(keep_alive);
    }
    // A video can hold its connection as long as a slow reader takes, like
    // an export, and shares the same places. An image does not: images are
    // what a reader of the account's posts asks for most, and they must not
    // wait on exports. What was long to make has its place already.
    let held = if size <= SMALL_BLOB || place.has_stream() {
        None
    } else {
        match take_long(place) {
            Some(held) => Some(held),
            None => return refuse_long(stream, out, place, how),
        }
    };
    match file {
        Ok(file) => {
            head(out, response, Length::Known(size), keep_alive)?;
            answer_with(stream, out, place)?;
            // The head has gone. If the file turns out shorter than it was
            // said to be, the connection ends before the length it promised,
            // which a client notices.
            send_file(stream, out, file, size, place)?;
        }
        Err(e) => {
            log(format_args!("a blob's file cannot be read: {e}"));
            let refused = refusal(500, "InternalServerError", "Internal Server Error");
            let refused = place.shared.marked(refused, dpop);
            send_refusal(stream, out, &refused, keep_alive, false, place)?;
        }
    }
    drop(held);
    Ok(keep_alive)
}

/// Sends the answer to a request that was dealt with outside [`next`], and
/// then ends the connection, or gives its place to whoever needs it until
/// the next request. Returns whether the connection goes on.
///
/// Whatever is `held` for the answer is kept until it has been sent: the
/// memory of one passed on is counted until then, and the place of a long
/// one is taken.
fn finish<T>(
    stream: &TcpStream,
    out: &mut Vec<u8>,
    place: &Place,
    (response, held): (Response, T),
    how: How,
) -> io::Result<bool> {
    let keep_alive = send_answer(stream, out, place, response, how)?;
    drop(held);
    if !keep_alive {
        close_gently(stream, place);
        return Ok(false);
    }
    Ok(place.waiting())
}

/// Sends a response whose body is all there. A small body goes out with the
/// head in one write. A large one is written from where it is, so that it
/// is never held twice.
fn send_bytes(
    stream: &TcpStream,
    out: &mut Vec<u8>,
    response: &Response,
    body: &[u8],
    keep_alive: bool,
    head_only: bool,
    place: &Place,
) -> io::Result<()> {
    if body.len() <= COPY_LIMIT || head_only {
        whole(out, response, body, keep_alive, head_only)?;
        return answer_with(stream, out, place);
    }
    head(out, response, Length::Known(body.len() as u64), keep_alive)?;
    answer_with(stream, out, place)?;
    answer_with(stream, body, place)
}

/// The largest frame a firehose client may send. It has nothing to say but
/// pings and the close.
const MAX_CLIENT_FRAME: usize = 4096;

/// How long after a client's frame had it asked whether another process has
/// written something its next one may.
const BETWEEN_QUESTIONS: Duration = Duration::from_millis(250);

/// Locks a socket that two threads write to, so that their frames do not
/// interleave.
fn lock(writer: &Mutex<Arc<TcpStream>>) -> MutexGuard<'_, Arc<TcpStream>> {
    writer.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Serves a firehose subscription on a connection that is to be upgraded,
/// which `upgraded` is the answer to.
///
/// This thread reads what the client sends: it answers pings, honours the
/// close, and takes any frame as a prompt to look for events another
/// process may have written, in case its word was lost. A second thread
/// sends events, the ones after the cursor first and then each as it comes,
/// and between them waits without a timeout. Either ending ends both.
fn subscription(
    stream: Arc<TcpStream>,
    upgraded: &[u8],
    mut buf: Vec<u8>,
    reader: Reader<'_>,
    place: &Place,
    held: &SubscriberPlace,
) -> io::Result<()> {
    let shared = place.shared.clone();
    let limits = shared.limits;
    let writer = Arc::new(Mutex::new(stream.clone()));
    let (events, newest, expected) = {
        let app = shared.app();
        let expected = crawl::expected(&app, crawl::clock(&shared.oauth));
        (app.events().clone(), app.store().newest_event(), expected)
    };
    let newest = newest.map_err(io::Error::other)?;
    // Only once it is settled where now is. A subscriber that has been told
    // it is one hears of everything written from then on.
    send(&stream, upgraded, &limits)?;
    let mut out = Vec::new();
    let cursor = reader.cursor.or(expected);
    let after = match cursor::start(cursor, newest, oauth::unix_micros()) {
        Start::After(after) => after,
        Start::Future => {
            let line = cursor::turned_away(
                &mut oauth::hold(&shared.turned_away),
                shared.oauth.now_ms(),
                &reader,
                newest,
            );
            if let Some(line) = line {
                log(format_args!("{line}"));
            }
            encode_error_frame(&mut out, "FutureCursor", "Cursor in the future.");
            websocket::write_close(&mut out, 1000, "FutureCursor");
            held.give_back();
            let _ = send(&lock(&writer), &out, &limits);
            close_gently(&stream, place);
            return Ok(());
        }
    };

    let stop = Arc::new(AtomicBool::new(false));
    let sender = {
        let (shared, writer, events, stop) =
            (shared.clone(), writer.clone(), events.clone(), stop.clone());
        std::thread::Builder::new()
            .name("firehose".into())
            .stack_size(limits.stack)
            .spawn(move || {
                let mut after = after;
                let mut out = Vec::new();
                'serving: while !stop.load(Ordering::Relaxed) {
                    // Read the count before asking the store, so that news
                    // that arrives in between is not missed.
                    let seen = events.count();
                    let next = shared.app().store().next_events(after, 1 << 20);
                    let mut next = match next {
                        Ok(next) => next,
                        Err(e) => {
                            log(format_args!("reading events: {e}"));
                            break;
                        }
                    };
                    if next.events.is_empty() {
                        events.wait(seen, &stop);
                        continue;
                    }
                    for (seq, frame) in next.events {
                        out.clear();
                        // Events this reader had yet to reach are trimmed
                        // already, whether its cursor was too old to begin
                        // with or trimming has overtaken it: it is told
                        // before the first that is left.
                        if std::mem::take(&mut next.missed) {
                            let mut info = Vec::new();
                            encode_info(
                                "OutdatedCursor",
                                "Requested cursor exceeded limit. Possibly missing events",
                                &mut info,
                            );
                            websocket::write_frame(&mut out, websocket::BINARY, &info);
                        }
                        websocket::write_frame(&mut out, websocket::BINARY, &frame);
                        if send(&lock(&writer), &out, &shared.limits).is_err() {
                            break 'serving;
                        }
                        after = seq;
                    }
                }
                stop.store(true, Ordering::Relaxed);
                // Wakes the reader, which is waiting on the socket.
                let _ = lock(&writer).shutdown(Shutdown::Both);
            })?
    };

    // The client has nothing to say but pings and the close, and it may
    // say nothing for a long time: a relay pings every 30 s, and other
    // readers may never. So there is no timeout on reading.
    stream.set_read_timeout(None)?;
    let mut piece = [0u8; 4096];
    let mut asked: Option<Instant> = None;
    'reading: while !stop.load(Ordering::Relaxed) {
        loop {
            match websocket::read_frame(&buf, MAX_CLIENT_FRAME) {
                Ok(Some((frame, used))) => {
                    buf.drain(..used.min(buf.len()));
                    held.heard();
                    // This is asked with the store in hand, which every
                    // request needs, so not for each of a flood of frames. A
                    // write that one of them could have found is found with
                    // the next after that.
                    if asked.is_none_or(|at| at.elapsed() >= BETWEEN_QUESTIONS) {
                        shared.news(false);
                        asked = Some(Instant::now());
                    }
                    out.clear();
                    match frame.opcode {
                        websocket::PING => {
                            websocket::write_frame(&mut out, websocket::PONG, &frame.payload);
                            // A client that cannot be answered has gone,
                            // whatever it left unread behind it.
                            if send(&lock(&writer), &out, &limits).is_err() {
                                break 'reading;
                            }
                        }
                        websocket::CLOSE => {
                            websocket::write_close(&mut out, 1000, "");
                            held.give_back();
                            send_close(&writer, &out, &limits, &stop);
                            break 'reading;
                        }
                        _ => {}
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    out.clear();
                    websocket::write_close(&mut out, 1002, "");
                    send_close(&writer, &out, &limits, &stop);
                    break 'reading;
                }
            }
        }
        match (&*stream).read(&mut piece) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(piece.get(..n).unwrap_or_default()),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    stop.store(true, Ordering::Relaxed);
    events.poke();
    let _ = stream.shutdown(Shutdown::Both);
    let _ = sender.join();
    Ok(())
}

/// Sends a close frame, and ends the sending side there while no other
/// frame can be part way out: nothing may follow a close. A frame the other
/// thread was about to send fails instead.
fn send_close(writer: &Mutex<Arc<TcpStream>>, out: &[u8], limits: &Limits, stop: &AtomicBool) {
    let socket = lock(writer);
    stop.store(true, Ordering::Relaxed);
    let _ = send(&socket, out, limits);
    let _ = socket.shutdown(Shutdown::Write);
}

/// Reads a procedure's body and answers it. Returns the answer, and whether
/// the body was read to its end.
fn run_procedure(
    stream: &TcpStream,
    buf: &mut Vec<u8>,
    place: &Place,
    call: &Call,
    (takes, needs): (Takes, Needs),
    framing: solarpds_http::Body,
    expect_continue: bool,
) -> io::Result<(Response, bool)> {
    let shared = &place.shared;
    let limits = &shared.limits;
    // While writes are closed for want of power, a write is turned away
    // before anything else, unread.
    let closed = writes_closed(&shared.app(), &call.nsid);
    if let Some(refused) = closed {
        return Ok((refused, false));
    }
    // The token first: a request that is refused is not read.
    let auth = authenticate_call(&|| shared.app(), call, needs);
    let auth = match auth {
        Ok(auth) => auth,
        Err(refused) => return Ok((*refused, false)),
    };
    match takes {
        Takes::Json(max) => {
            // Anyone may send a body that needs no token, such as a
            // sign-in's. Until all of it has come its place goes to a
            // newcomer if every place is taken, as for a head still
            // arriving, and all of it must come within the time a head has.
            // An app someone signed in to with OAuth is less than they are,
            // and gives its place up too, though it may take its time.
            let open_to_anyone = auth.is_none();
            let gives_way = open_to_anyone || auth.as_ref().is_some_and(Auth::gives_way);
            let kept = match (open_to_anyone, gives_way) {
                (true, _) => place.arriving(Instant::now()),
                (false, true) => place.app_body(),
                (false, false) => true,
            };
            if !kept {
                return Err(body_error("the place was taken"));
            }
            // A tool that moves an account sends these from a good line, or not at all,
            // and has two at once at the most.
            let moves = auth.as_ref().is_some_and(|auth| auth.moving().is_some());
            let deadline = (open_to_anyone || moves).then(|| Instant::now() + limits.head);
            let read = read_small_body(
                stream,
                buf,
                framing,
                expect_continue,
                (max, deadline),
                limits,
            )?;
            if gives_way && !place.busy() {
                return Err(body_error("the place was taken"));
            }
            let bytes = match read {
                Ok(bytes) => bytes,
                Err(refused) => return Ok((*refused, false)),
            };
            if let Some(refused) = shared.no_store() {
                return Ok((refused, true));
            }
            let answer = answer_procedure(|| shared.app(), call, auth.as_ref(), &bytes);
            Ok((answer, true))
        }
        Takes::Blob => {
            // One said to be too large is refused before it is invited.
            if let solarpds_http::Body::Length(length) = framing
                && length > solarpds_store::MAX_BLOB_LEN
            {
                return Ok((blob_too_large(), false));
            }
            let Some(auth) = auth else {
                return Ok((body_refused("an upload needs a token"), false));
            };
            // An app someone signed in to gives its place up here too, and so
            // does a tool that moves an account. Slow uploads could otherwise
            // hold every place, and the person who let them in would find
            // their own server busy.
            let gives_way = auth.gives_way();
            if gives_way && !place.app_body() {
                return Err(body_error("the place was taken"));
            }
            // Begun, or refused, as when too much waits unused, before the
            // client is told to go on.
            if let Some(refused) = shared.no_store() {
                return Ok((refused, false));
            }
            let begun = begin_upload(&shared.app(), &auth);
            let mut intake = match begun {
                Ok(intake) => intake,
                Err(refused) => return Ok((*refused, false)),
            };
            if expect_continue
                && !matches!(
                    framing,
                    solarpds_http::Body::None | solarpds_http::Body::Length(0)
                )
            {
                send(stream, b"HTTP/1.1 100 Continue\r\n\r\n", limits)?;
            }
            let mut body = BodyReader::new(stream, buf, framing, limits);
            // The bytes go to the scratch file with the store not taken. A
            // connection that breaks off or is too slow ends here. Then they
            // are synced to disk and their CID worked out, still with the
            // store free: the slow part of finishing.
            match intake.take(&mut body).and_then(|()| intake.settle()) {
                Ok(()) => {}
                Err(solarpds_store::BlobError::TooLarge) => {
                    return Ok((blob_too_large(), false));
                }
                Err(solarpds_store::BlobError::Input(e)) => return Err(e),
                // The disk's fault, as where it is full.
                Err(e) => return Ok((upload_failed("taking an upload in", &e), false)),
            }
            if gives_way && !place.busy() {
                return Err(body_error("the place was taken"));
            }
            if let Some(refused) = shared.no_store() {
                return Ok((refused, true));
            }
            let answer = finish_upload(&shared.app(), call, &auth, intake);
            Ok((answer, true))
        }
    }
}

/// Answers something of signing in with OAuth, its body read first if it has
/// one. Returns the answer, and whether the body was read to its end. None
/// of it is a write to a repo, and it is answered whatever the power state.
///
/// Never made part of [`connection`]: what it needs of the stack would then
/// be held by every connection for as long as it waits.
#[inline(never)]
fn run_oauth(
    stream: &TcpStream,
    buf: &mut Vec<u8>,
    place: &Place,
    call: &oauth::Call,
    framing: solarpds_http::Body,
    expect_continue: bool,
) -> io::Result<(Response, bool)> {
    let shared = &place.shared;
    let limits = &shared.limits;
    let office = oauth::Office::new(&shared.app, &shared.oauth);
    if !call.takes_body() {
        let no_body = matches!(
            framing,
            solarpds_http::Body::None | solarpds_http::Body::Length(0)
        );
        return Ok((oauth::answer(office, call, &[]), no_body));
    }
    // Anyone may send one, so it is waited for as a sign-in's is. From then
    // on the connection keeps its place, even while it waits for another
    // server. Given to a newcomer, the place would be free and the thread
    // still there, and there would be no end to the threads.
    if !place.arriving(Instant::now()) {
        return Err(body_error("the place was taken"));
    }
    let read = read_small_body(
        stream,
        buf,
        framing,
        expect_continue,
        (oauth::MAX_BODY, Some(Instant::now() + limits.head)),
        limits,
    )?;
    if !place.busy() {
        return Err(body_error("the place was taken"));
    }
    Ok(match read {
        // The store is let go of again before the answer, which takes it by itself.
        Ok(body) => match call
            .writes(&body)
            .then(|| to_write(&shared.app, busy::REQUEST).err())
        {
            Some(Some(why)) => (oauth::no_store(office, call, why), true),
            _ => (oauth::answer(office, call, &body), true),
        },
        Err(_) => (oauth::too_large(office, call), false),
    })
}

/// Answers something that only a move of an account asks, whose handler reads the body as it
/// comes. Returns the answer, and whether the body was read to its end.
///
/// Kept out of [`connection`], as [`run_oauth`] is.
#[inline(never)]
fn run_moving(
    stream: &TcpStream,
    buf: &mut Vec<u8>,
    place: &Place,
    call: &moving::Call,
    (framing, expect_continue): (solarpds_http::Body, bool),
) -> io::Result<(Response, bool)> {
    let shared = &place.shared;
    let limits = &shared.limits;
    let office = space::Office::new(&shared.app, &shared.oauth, &shared.notifier);
    let no_body = matches!(
        framing,
        solarpds_http::Body::None | solarpds_http::Body::Length(0)
    );
    // Who is asking, before the body: a request that is refused is not read.
    let auth = match moving::admit(office, call) {
        Ok(auth) => auth,
        Err(refused) => return Ok((*refused, no_body)),
    };
    if call.takes == moving::Takes::Nothing {
        let answer = moving::answer(office, call, auth.as_ref(), space::Given::Nothing);
        return Ok((answer, no_body));
    }
    let max = call.takes.most();
    let too_large = || {
        let why = format!("the body is larger than {max} bytes");
        refusal(413, "PayloadTooLarge", &why)
    };
    if let solarpds_http::Body::Length(length) = framing
        && length > max
    {
        return Ok((too_large(), false));
    }
    // Whoever has shown nothing yet is waited for as a sign-in is, and a tool's words come
    // as fast. The repo is what a door was opened for: it may take its time, and nobody
    // gets its place meanwhile. A door has two at the most.
    let (kept, deadline) = match call.takes {
        moving::Takes::Car => (place.busy(), None),
        moving::Takes::Stranger => (place.arriving(Instant::now()), Some(limits.head)),
        moving::Takes::Json | moving::Takes::Nothing => (place.app_body(), Some(limits.head)),
    };
    if !kept {
        return Err(body_error("the place was taken"));
    }
    if let Some(refused) = shared.no_store() {
        return Ok((refused, false));
    }
    let deadline = deadline.map(|most| Instant::now() + most);
    let mut body = Coming {
        body: BodyReader::new(stream, buf, framing, limits).until(deadline),
        place,
        invite: expect_continue && !no_body,
        left: max,
        state: Arrival::Coming,
    };
    let answer = moving::answer(office, call, auth.as_ref(), space::Given::Body(&mut body));
    match body.state {
        Arrival::Whole => Ok((answer, true)),
        Arrival::TooLarge => Ok((too_large(), false)),
        // The client has gone, or is as good as gone.
        Arrival::Broken => Err(body_error("the body did not come")),
        // Answered without all of it being read.
        Arrival::Coming if place.busy() => Ok((answer, no_body)),
        Arrival::Coming => Err(body_error("the place was taken")),
    }
}

/// What is kept until a request about a space has been answered: the place the answer has
/// and the turn of a session that moves an account, each if it is a long one.
type HeldForSpace<'a> = (Option<StreamPlace<'a>>, Option<Turn>);

/// What a request about a space comes to: the answer, whether the body was
/// read to its end, and what is held until it has been sent.
type SpaceAnswer<'a> = (Response, bool, HeldForSpace<'a>);

/// Answers something of spaces, its body read first if it has one that is
/// JSON.
///
/// Kept out of [`connection`], as [`run_oauth`] is.
#[inline(never)]
fn run_space<'a>(
    stream: &TcpStream,
    buf: &mut Vec<u8>,
    place: &'a Place,
    call: &space::Call,
    (framing, expect_continue): (solarpds_http::Body, bool),
    head_only: bool,
) -> io::Result<SpaceAnswer<'a>> {
    let shared = &place.shared;
    let limits = &shared.limits;
    let long = RefCell::new(None);
    // The store is in the hands of whoever asks for a place, so it is not
    // taken for this.
    let take = |app: &App| {
        let mut long = long.borrow_mut();
        if long.is_none() {
            *long = place.take_stream(long_places(app, limits));
        }
        long.is_some()
    };
    let office =
        space::Office::new(&shared.app, &shared.oauth, &shared.notifier).with_places(&take);
    let no_body = matches!(
        framing,
        solarpds_http::Body::None | solarpds_http::Body::Length(0)
    );
    // Who is asking, before the body: a request that is refused is not read.
    let caller = match space::admit(office, call) {
        Ok(caller) => caller,
        Err(refused) => return Ok((*refused, no_body, (None, None))),
    };
    if !call.method.reads
        && let Some(refused) = shared.no_store()
    {
        return Ok((space::dressed(call, refused), no_body, (None, None)));
    }
    let too_large = |max: u64| {
        let why = format!("the body is larger than {max} bytes");
        space::dressed(call, refusal(413, "PayloadTooLarge", &why))
    };
    let (mut response, whole_body) = match call.takes() {
        space::Takes::Nothing => (
            space::answer(office, call, &caller, space::Given::Nothing),
            no_body,
        ),
        space::Takes::Json(max) => {
            // A stranger's body is waited for as a sign-in's is: its place
            // goes to a newcomer if every place is taken, and it must all
            // come within the time a head has. An app someone here is signed
            // in to may take its time, and its place goes last.
            let stranger = !caller.is_account();
            let kept = if stranger {
                place.arriving(Instant::now())
            } else {
                place.app_body()
            };
            if !kept {
                return Err(body_error("the place was taken"));
            }
            let deadline = stranger.then(|| Instant::now() + limits.head);
            let read = read_small_body(
                stream,
                buf,
                framing,
                expect_continue,
                (max, deadline),
                limits,
            )?;
            if !place.busy() {
                return Err(body_error("the place was taken"));
            }
            match read {
                Ok(bytes) => {
                    let given = space::Given::Json(&bytes);
                    (space::answer(office, call, &caller, given), true)
                }
                Err(_) => (too_large(max as u64), false),
            }
        }
        space::Takes::File(max) => {
            if let solarpds_http::Body::Length(length) = framing
                && length > max
            {
                return Ok((too_large(max), false, (None, None)));
            }
            // It gives its place up as an upload does.
            if !place.app_body() {
                return Err(body_error("the place was taken"));
            }
            let mut body = Coming {
                body: BodyReader::new(stream, buf, framing, limits),
                place,
                invite: expect_continue,
                left: max,
                state: Arrival::Coming,
            };
            let given = space::Given::Body(&mut body);
            let answer = space::answer(office, call, &caller, given);
            match body.state {
                Arrival::Whole => (answer, true),
                Arrival::TooLarge => (too_large(max), false),
                // The client has gone, or is as good as gone.
                Arrival::Broken => return Err(body_error("the body did not come")),
                // Refused without all of it being read.
                Arrival::Coming if place.busy() => (answer, false),
                Arrival::Coming => return Err(body_error("the place was taken")),
            }
        }
    };
    // One that is long and was made without asking for a place, such as a
    // video, which is not made at all, takes one now or is not sent.
    if let Body::File(_, size) | Body::Blob(_, size) = &response.body
        && *size > SMALL_BLOB
        && !head_only
        && !take(&shared.app())
    {
        response = space::dressed(call, too_many());
    }
    let turn = moving::while_sent(caller.turn(), &response);
    Ok((response, whole_body, (long.into_inner(), turn)))
}

/// What has become of a body that a handler reads as it comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    /// There is more of it, or its end has not been seen.
    Coming,
    /// All of it has come.
    Whole,
    /// There was more of it than is taken.
    TooLarge,
    /// The connection ended in it, or it came too slowly, or its place was
    /// given to a newcomer.
    Broken,
}

/// The body of a request about a space, for its handler to read as it comes.
/// The connection may lose its place until all of it has.
struct Coming<'a> {
    /// Where it comes from.
    body: BodyReader<'a>,
    /// The connection's place.
    place: &'a Place,
    /// Whether the client waits to be told to send it.
    invite: bool,
    /// How much more of it is taken, in bytes.
    left: u64,
    /// What has become of it.
    state: Arrival,
}

impl Coming<'_> {
    /// The next of it, and what that makes of the whole.
    fn next(&mut self, out: &mut [u8]) -> Result<usize, (Arrival, io::Error)> {
        let broken = |e| (Arrival::Broken, e);
        if std::mem::take(&mut self.invite) {
            send(
                self.body.stream,
                b"HTTP/1.1 100 Continue\r\n\r\n",
                self.body.limits,
            )
            .map_err(broken)?;
            // What went before was this server's time and not the client's.
            self.body.slice_start = Instant::now();
        }
        let n = self.body.read(out).map_err(broken)?;
        if n == 0 {
            // From here on the work is this server's own.
            if !self.place.busy() {
                return Err(broken(body_error("the place was taken")));
            }
            self.state = Arrival::Whole;
        }
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| (Arrival::TooLarge, body_error("the body is too large")))?;
        Ok(n)
    }
}

impl Read for Coming<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self.state {
            _ if out.is_empty() => Ok(0),
            Arrival::Whole => Ok(0),
            Arrival::Coming => self.next(out).map_err(|(state, e)| {
                self.state = state;
                e
            }),
            Arrival::TooLarge | Arrival::Broken => Err(body_error("there is no more of the body")),
        }
    }
}

/// Reads a body of at most `max` bytes whole, first telling a client that
/// waits for it to go on. A body said to be larger is refused unread.
fn read_small_body(
    stream: &TcpStream,
    buf: &mut Vec<u8>,
    framing: solarpds_http::Body,
    expect_continue: bool,
    (max, deadline): (usize, Option<Instant>),
    limits: &Limits,
) -> io::Result<Result<Vec<u8>, Box<Response>>> {
    let too_large = || {
        Box::new(body_refused(&format!(
            "the body is larger than {max} bytes"
        )))
    };
    let known = match framing {
        solarpds_http::Body::Length(length) => Some(length),
        solarpds_http::Body::None => Some(0),
        solarpds_http::Body::Chunked => None,
    };
    if known.is_some_and(|length| length > max as u64) {
        return Ok(Err(too_large()));
    }
    if expect_continue && known != Some(0) {
        send(stream, b"HTTP/1.1 100 Continue\r\n\r\n", limits)?;
    }
    let mut body = BodyReader::new(stream, buf, framing, limits).until(deadline);
    let mut bytes = Vec::new();
    let mut piece = [0u8; 8192];
    loop {
        let n = body.read(&mut piece)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(piece.get(..n).unwrap_or_default());
        if bytes.len() > max {
            return Ok(Err(too_large()));
        }
    }
    Ok(Ok(bytes))
}

/// Passes a request on to the service it is for and returns the service's
/// answer, and whether the request's body was read to its end. The store is
/// taken only to check the token and sign the service token; the answer is
/// waited for without it.
///
/// Kept out of [`connection`], as [`run_oauth`] is.
#[inline(never)]
fn run_proxy<'a>(
    stream: &TcpStream,
    buf: &mut Vec<u8>,
    place: &'a Place,
    call: &ProxyCall,
    framing: solarpds_http::Body,
    expect_continue: bool,
) -> io::Result<(Response, bool, Option<ProxyTurn<'a>>)> {
    let shared = &place.shared;
    let limits = &shared.limits;
    let no_body = matches!(
        framing,
        solarpds_http::Body::None | solarpds_http::Body::Length(0)
    );
    // The token first: a request that is refused is not read.
    let prepared = prepare_proxy(&shared.app(), call);
    let mut prepared = match prepared {
        Ok(prepared) => prepared,
        Err(refused) => return Ok((*refused, no_body, None)),
    };
    // Then where it goes, if that is not known: without the store, and with no
    // turn that another request may be waiting for.
    let mut found = None;
    if let Some(named) = &prepared.to_find {
        let office = space::Office::new(&shared.app, &shared.oauth, &shared.notifier);
        match find_service(office, &prepared.auth.account.did, named) {
            Ok(origin) => {
                prepared.url.insert_str(0, &origin);
                found = Some(origin);
            }
            Err(refused) => return Ok((*refused, no_body, None)),
        }
    }
    // Only a procedure's body is passed on. Any other request's body is
    // left unread, and the connection ends with the answer.
    let (body, whole_body) = if prepared.method == "POST" {
        let gives_way = prepared.auth.gives_way();
        if gives_way && !place.app_body() {
            return Err(body_error("the place was taken"));
        }
        let read = read_small_body(
            stream,
            buf,
            framing,
            expect_continue,
            (MAX_PROXY_BODY, None),
            limits,
        )?;
        if gives_way && !place.busy() {
            return Err(body_error("the place was taken"));
        }
        match read {
            Ok(bytes) => (bytes, true),
            Err(refused) => return Ok((*refused, false, None)),
        }
    } else {
        (Vec::new(), no_body)
    };
    let who = &prepared.auth.account.did;
    let found_for = found.is_some().then(|| space::short(&[who]));
    let Some(mut turn) = shared.proxy_turn(found_for) else {
        return Ok((
            refusal(
                503,
                "ServiceUnavailable",
                "too many requests are being passed on to other services: try again soon",
            ),
            whole_body,
            None,
        ));
    };
    // Each holds one of a few turns, and an answer that came a byte at a time
    // would hold it for as long as the service liked.
    let fetch_limits = solarpds_fetch::Limits {
        max_answer: MAX_PROXY_ANSWER,
        io: limits.write,
        paced: true,
        ..solarpds_fetch::Limits::default()
    };
    // A custom feed's token is for its generator, found first in its record.
    if let Some(record) = &prepared.feed {
        let found = shared.kept.request("GET", record, &[], &[], &fetch_limits);
        let generator = match found {
            Ok(answer) => feed_generator(answer),
            Err(e) => {
                shared.could_not_pass_on("looking up a feed's generator", &e);
                Err(Box::new(not_passed_back(&e)))
            }
        };
        match generator {
            Ok(did) => {
                prepared.aud = did;
                prepared.lxm = FEED_SKELETON.to_owned();
            }
            Err(refused) => return Ok((*refused, whole_body, Some(turn))),
        }
    }
    let signed = sign_proxy(&shared.app(), &mut prepared);
    if let Err(refused) = signed {
        return Ok((*refused, whole_body, Some(turn)));
    }
    let headers: Vec<(&str, &str)> = prepared
        .headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let (method, url) = (prepared.method, &*prepared.url);
    let sent = if found.is_some() {
        // Nobody here chose it, so all of the answer has to be there by then.
        let limits = solarpds_fetch::Limits {
            deadline: Some(Instant::now() + limits.write),
            ..fetch_limits
        };
        let outside = &shared.oauth.outside;
        outside.pass_on(&shared.kept, method, url, &headers, &body, &limits)
    } else {
        let kept = &shared.kept;
        kept.request(method, url, &headers, &body, &fetch_limits)
    };
    let response = match sent {
        Ok(answer) => {
            // From now on the answer is held at its own size.
            turn.shrink(answer.body.len().saturating_add(1024));
            passed_back(answer)
        }
        Err(e) => {
            let to = found.map_or(String::new(), |origin| format!(" to {origin}"));
            shared.could_not_pass_on(&format!("passing on {}{to}", call.nsid), &e);
            turn.shrink(0);
            not_passed_back(&e)
        }
    };
    Ok((response, whole_body, Some(turn)))
}

/// A body that broke off, came too slowly, or was not well formed.
fn body_error(why: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, why)
}

/// Where a body reader is in the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    /// This many bytes left.
    Length(u64),
    /// A chunk's size line comes next.
    Size,
    /// This many bytes of the chunk left, then its line end.
    Chunk(u64),
    /// The lines after the last chunk.
    Trailers,
    /// The end.
    Done,
}

/// A request's body, as it arrives: what is already in `buf` first, then
/// the connection, the chunks taken apart. Each 64 KiB must come within
/// [`Limits::write`], the same rate a response must be taken at. What
/// follows the body stays in `buf`.
struct BodyReader<'a> {
    stream: &'a TcpStream,
    buf: &'a mut Vec<u8>,
    framing: Framing,
    limits: &'a Limits,
    slice_start: Instant,
    slice_taken: usize,
    /// What may still come of a chunked body's lines that are not data:
    /// the sizes, their extensions, and the trailers. They count towards
    /// the rate the body is read at but not towards its size, so without a
    /// limit of their own a client could send them for ever. The allowance
    /// is [`Limits::max_head`] and as many bytes again as the data that has
    /// come: a long upload in small chunks needs about eight bytes of
    /// framing for each chunk, and trailers sent for ever do not get far.
    framing_left: usize,
    /// When the whole body must have come by, if it must.
    deadline: Option<Instant>,
}

impl<'a> BodyReader<'a> {
    fn new(
        stream: &'a TcpStream,
        buf: &'a mut Vec<u8>,
        framing: solarpds_http::Body,
        limits: &'a Limits,
    ) -> Self {
        BodyReader {
            stream,
            buf,
            framing: match framing {
                solarpds_http::Body::None => Framing::Done,
                solarpds_http::Body::Length(n) => Framing::Length(n),
                solarpds_http::Body::Chunked => Framing::Size,
            },
            limits,
            slice_start: Instant::now(),
            slice_taken: 0,
            framing_left: limits.max_head,
            deadline: None,
        }
    }

    /// The same, with all of the body to come by `deadline`.
    fn until(mut self, deadline: Option<Instant>) -> Self {
        self.deadline = deadline;
        self
    }

    /// Reads more from the connection onto `buf`.
    fn fill(&mut self) -> io::Result<()> {
        if self.slice_taken >= SLICE {
            self.slice_start = Instant::now();
            self.slice_taken = 0;
        }
        // The time left for this slice at the rate a body must keep, and no
        // more than is left before the deadline.
        let by_rate = self.limits.write.checked_sub(self.slice_start.elapsed());
        let left = match self.deadline {
            None => by_rate,
            Some(deadline) => by_rate
                .zip(deadline.checked_duration_since(Instant::now()))
                .map(|(rate, deadline)| rate.min(deadline)),
        };
        let left = left
            .filter(|left| !left.is_zero())
            .ok_or_else(|| body_error("the body came too slowly"))?;
        self.stream.set_read_timeout(Some(left.max(SHORTEST)))?;
        let mut piece = [0u8; 16 * 1024];
        loop {
            match self.stream.read(&mut piece) {
                Ok(0) => return Err(body_error("the connection ended in the body")),
                Ok(n) => {
                    self.buf
                        .extend_from_slice(piece.get(..n).unwrap_or_default());
                    self.slice_taken += n;
                    return Ok(());
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Err(body_error("the body came too slowly"));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// A line of a chunked body's framing from `buf`, without its end,
    /// reading more as needed. Each is at most 1 KiB, and all of them
    /// together within the allowance above.
    fn line(&mut self) -> io::Result<Vec<u8>> {
        loop {
            let found = self.buf.windows(2).position(|w| w == b"\r\n");
            if found.unwrap_or(self.buf.len()) > 1024 {
                return Err(body_error("a chunk's line is too long"));
            }
            if let Some(at) = found {
                self.framing_left = self
                    .framing_left
                    .checked_sub(at + 2)
                    .ok_or_else(|| body_error("the chunks' framing is too long"))?;
                let line = self.buf.get(..at).unwrap_or_default().to_vec();
                self.buf.drain(..at + 2);
                return Ok(line);
            }
            self.fill()?;
        }
    }

    /// Up to `left` bytes of the body into `out`.
    fn some(&mut self, out: &mut [u8], left: u64) -> io::Result<usize> {
        if self.buf.is_empty() {
            self.fill()?;
        }
        let n = out
            .len()
            .min(self.buf.len())
            .min(usize::try_from(left).unwrap_or(usize::MAX));
        if let (Some(to), Some(from)) = (out.get_mut(..n), self.buf.get(..n)) {
            to.copy_from_slice(from);
        }
        self.buf.drain(..n);
        Ok(n)
    }
}

impl Read for BodyReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            match self.framing {
                Framing::Done | Framing::Length(0) => {
                    self.framing = Framing::Done;
                    return Ok(0);
                }
                Framing::Length(left) => {
                    let n = self.some(out, left)?;
                    self.framing = Framing::Length(left - n as u64);
                    return Ok(n);
                }
                Framing::Size => {
                    let line = self.line()?;
                    // Hex digits, then perhaps white space before an
                    // extension, and nothing else: no sign, no white space
                    // in front, as RFC 9112 has it.
                    let digits = line.split(|&b| b == b';').next().unwrap_or_default();
                    let digits = std::str::from_utf8(digits)
                        .ok()
                        .map(|d| d.trim_end_matches([' ', '\t']))
                        .filter(|d| {
                            !d.is_empty()
                                && d.len() <= 15
                                && d.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                        .ok_or_else(|| body_error("a chunk's size is malformed"))?;
                    let size = u64::from_str_radix(digits, 16)
                        .map_err(|_| body_error("a chunk's size is malformed"))?;
                    self.framing = if size == 0 {
                        Framing::Trailers
                    } else {
                        Framing::Chunk(size)
                    };
                }
                Framing::Chunk(0) => {
                    if !self.line()?.is_empty() {
                        return Err(body_error("a chunk is longer than it said"));
                    }
                    self.framing = Framing::Size;
                }
                Framing::Chunk(left) => {
                    let n = self.some(out, left)?;
                    self.framing = Framing::Chunk(left - n as u64);
                    self.framing_left = self.framing_left.saturating_add(n);
                    return Ok(n);
                }
                Framing::Trailers => {
                    if self.line()?.is_empty() {
                        self.framing = Framing::Done;
                    }
                }
            }
        }
    }
}

/// An error frame, which ends the stream.
fn encode_error_frame(out: &mut Vec<u8>, error: &str, message: &str) {
    let mut frame = Vec::new();
    encode_error(error, message, &mut frame);
    websocket::write_frame(out, websocket::BINARY, &frame);
}

/// Sends a refusal made by the listener itself, whose body is all there.
fn send_refusal(
    stream: &TcpStream,
    out: &mut Vec<u8>,
    refused: &Response,
    keep_alive: bool,
    head_only: bool,
    place: &Place,
) -> io::Result<()> {
    match &refused.body {
        Body::Bytes(body) => send_bytes(stream, out, refused, body, keep_alive, head_only, place),
        _ => Err(io::Error::other("a refusal with a body that is not bytes")),
    }
}

fn too_many() -> Response {
    refusal(
        503,
        "ServiceUnavailable",
        "Too many repos or blobs are being sent at once; try again shortly",
    )
}

/// Sends the first `size` bytes of a file, a slice at a time. Others may be
/// sent the same file meanwhile, so it is read by place.
fn send_file(
    stream: &TcpStream,
    out: &mut Vec<u8>,
    file: &std::fs::File,
    size: u64,
    place: &Place,
) -> io::Result<()> {
    let mut at = 0;
    while at < size {
        let n = usize::try_from((size - at).min(SLICE as u64)).unwrap_or(SLICE);
        out.clear();
        out.resize(n, 0);
        file.read_exact_at(out.get_mut(..n).unwrap_or_default(), at)?;
        answer_with(stream, out, place)?;
        at += n as u64;
    }
    Ok(())
}

/// Sends a repo export a piece at a time, each piece one chunk, after the
/// head already in `out`.
fn send_export(
    stream: &TcpStream,
    out: &mut Vec<u8>,
    export: &mut solarpds_store::Export,
    place: &Place,
) -> io::Result<()> {
    let shared = &place.shared;
    let limits = &shared.limits;
    loop {
        let at = begin_chunk(out);
        // The store is held for one piece at a time, never while waiting
        // on the client.
        let more = shared
            .app()
            .store()
            .export_next(export, out, limits.piece)
            // The head has gone, so there is no way left to report this but
            // to stop short. A client sees a body that ends without its
            // final chunk.
            .map_err(io::Error::other)?;
        end_chunk(out, at);
        if !more {
            write_last_chunk(out);
        }
        answer_with(stream, out, place)?;
        out.clear();
        if !more {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{client_key, is_local};
    use std::net::IpAddr;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap_or(IpAddr::from([0, 0, 0, 0]))
    }

    #[test]
    fn where_a_proxy_connects_from() {
        for local in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.9",
            "172.16.5.5",
            "100.64.0.1",
            "::1",
            "fd12::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_local(ip(local)), "{local}");
        }
        for public in [
            "203.0.113.9",
            "8.8.8.8",
            "100.128.0.1",
            "2001:db8::1",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_local(ip(public)), "{public}");
        }
    }

    fn key(text: &str) -> Option<IpAddr> {
        client_key(Some(ip("127.0.0.1")), None, Some(text)).map(|c| c.address)
    }

    #[test]
    fn who_a_subscriber_is() {
        let proxy = Some(ip("127.0.0.1"));
        // Through the proxy: the address it gives, with or without a port.
        assert_eq!(key("203.0.113.9"), Some(ip("203.0.113.9")));
        assert_eq!(key(" 203.0.113.9 "), Some(ip("203.0.113.9")));
        assert_eq!(key("203.0.113.9:4711"), Some(ip("203.0.113.9")));
        assert_eq!(key("[2001:db8::1]:4711"), Some(ip("2001:db8::")));
        assert_eq!(key("[2001:db8::1]"), Some(ip("2001:db8::")));
        // Through two local proxies: past the nearer, to the client. What
        // the client wrote further out is not believed.
        assert_eq!(
            key("198.51.100.7, 203.0.113.9, 127.0.0.1"),
            Some(ip("203.0.113.9"))
        );
        assert_eq!(
            key("203.0.113.9, 172.17.0.1, 10.0.0.2"),
            Some(ip("203.0.113.9"))
        );
        assert_eq!(key("127.0.0.1, 10.0.0.2"), None);
        assert_eq!(key("unknown, 127.0.0.1"), None);
        // The server's own address counts as local.
        let me = Some(ip("192.0.2.50"));
        let through_me = client_key(me, me, Some("203.0.113.9")).map(|c| c.address);
        assert_eq!(through_me, Some(ip("203.0.113.9")));
        // An IPv6 address by its /64, in a group by its /48; a mapped IPv4
        // one as itself, in its /24.
        let v6 = client_key(proxy, None, Some("2001:db8:1:2:aaaa::1")).unwrap();
        assert_eq!(
            (v6.address, v6.group),
            (ip("2001:db8:1:2::"), ip("2001:db8:1::"))
        );
        let v4 = client_key(proxy, None, Some("::ffff:203.0.113.9")).unwrap();
        assert_eq!(
            (v4.address, v4.group),
            (ip("203.0.113.9"), ip("203.0.113.0"))
        );
        // The proxy says nothing: not told apart.
        assert_eq!(client_key(proxy, None, None), None);
        // Straight from the internet: its own address, whatever it claims.
        let direct = client_key(Some(ip("198.51.100.20")), None, Some("203.0.113.9"));
        assert_eq!(direct.map(|c| c.address), Some(ip("198.51.100.20")));
        assert_eq!(client_key(None, None, Some("203.0.113.9")), None);
    }
}

#[cfg(test)]
#[path = "serve_news_tests.rs"]
mod news_tests;
