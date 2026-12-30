//! One request in, one response out.

pub(crate) mod auth;
pub(crate) mod budget;
mod media;
mod own;
pub(crate) mod procedure;
mod proxy;

pub(crate) use auth::{Auth, Credentials, Grant, Needs, Proved, auth_failure, missing};
use budget::{Budget, Left};
pub(crate) use own::not_here;
pub(crate) use procedure::{
    Call, Takes, begin_upload, blob_too_large, body_refused, finish_upload, upload_failed,
};
pub(crate) use proxy::{
    FEED_SKELETON, MAX_PROXY_ANSWER, MAX_PROXY_BODY, Prepared, ProxyCall, check_address,
    feed_generator, not_passed_back, passed_back, proxy_call, service_token,
};

use crate::crawl::Crawl;
use crate::moving::{self, Doors, Turn};
use crate::oauth::{self, Directory, Memory, Outside};
use crate::serve::Keeping;
use solarpds_drisl::{Cid, Value, json_string, to_json};
use solarpds_http::websocket;
use solarpds_http::{Head, Length, QueryError, Request, single, write_head};
use solarpds_mst::BlockStore;
use solarpds_repo::{write_block, write_header};
use solarpds_store::{Account, Export, MAX_BLOB_LEN, PowerState, Store};
use solarpds_syntax::{AtIdentifier, Did, Handle, Nsid, RecordKey, Tid};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What the server has to be told.
#[derive(Debug, Clone)]
pub struct Config {
    /// The host name clients reach this server at, such as `pds.example`.
    /// The server's own DID is `did:web:` and this name.
    pub hostname: String,
}

/// The store and the settings: everything a request is answered from.
#[derive(Debug)]
pub struct App {
    store: Store,
    did: String,
    events: Arc<Events>,
    /// What session tokens are signed with.
    secret: [u8; 32],
    /// The services requests are passed on to, by `did#service`, and their
    /// addresses.
    services: Vec<(String, String)>,
    /// When uploads no record took up were last cleared away. Opening the
    /// store does it, unless the power state may be left from an earlier
    /// boot, and so does an upload, at most once an hour.
    cleared: std::cell::Cell<std::time::Instant>,
    /// The lexicons records are checked against as they are written, found
    /// in the program's text when the first record is.
    catalog: std::cell::OnceCell<solarpds_lexicon::Catalog>,
    /// What signing in with OAuth keeps in memory, which connections use
    /// with the store free.
    oauth: Arc<Memory>,
    /// What each account has written of what it may in an hour and a day.
    budget: Budget,
    /// What is remembered of doors that accounts move through.
    pub(crate) doors: Arc<Doors>,
    /// The relays to ask to read this server, until it starts and does.
    crawl: Option<Crawl>,
    /// Until when one of them may be on its way: see
    /// [`expected`](crate::crawl::expected). Never, where there is none.
    pub(crate) expected_until: Duration,
    /// Whether a write was refused because the clock is held for ahead, since a relay
    /// was last asked. It is asked for that as for a write that was made, since its
    /// answer says what time it is, and there may be nobody else to say that the clock
    /// is right.
    pub(crate) refused_for_clock: std::cell::Cell<bool>,
}

/// Where firehose subscribers wait for news, and the thread that asks relays
/// to read this server.
///
/// A count goes up each time there may be new events; a subscriber that has
/// seen every event waits for it to change, with no timeout, so a quiet
/// firehose costs nothing. The thread that asks relays waits for the same, but
/// no longer than until the next one is due, if one is. Whoever commits a write
/// in this process moves the count on, and so does any frame a subscriber's
/// client sends, which is how events written by another process, such as the
/// command line, are found.
#[derive(Debug, Default)]
pub struct Events {
    count: Mutex<u64>,
    changed: Condvar,
}

impl Events {
    /// Says there may be new events, waking all who wait.
    pub fn poke(&self) {
        let mut count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        *count = count.wrapping_add(1);
        self.changed.notify_all();
    }

    /// The count as it stands.
    pub fn count(&self) -> u64 {
        *self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the count is no longer `seen`, or `stop` says to stop.
    pub fn wait(&self, seen: u64, stop: &AtomicBool) -> u64 {
        let count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        let count = self
            .changed
            .wait_while(count, |count| {
                *count == seen && !stop.load(Ordering::Relaxed)
            })
            .unwrap_or_else(PoisonError::into_inner);
        *count
    }

    /// Waits until the count is no longer `seen`, or for as long as `most`,
    /// if that is given. It may be over a moment early.
    pub(crate) fn wait_for(&self, seen: u64, most: Option<Duration>) {
        let count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |count: &mut u64| *count == seen;
        match most {
            Some(most) => drop(self.changed.wait_timeout_while(count, most, same)),
            None => drop(self.changed.wait_while(count, same)),
        }
    }
}

impl App {
    /// Puts a store and settings together. Fails if the host name is not
    /// a plain domain name: no port, no path, no address.
    pub fn new(store: Store, config: Config) -> Result<App, String> {
        // A handle is exactly that, and the rule is already written. A
        // colon in particular would be read by `did:web` as a path.
        let did = format!("did:web:{}", config.hostname);
        if Handle::new(&config.hostname).is_err() || Did::new(&did).is_err() {
            return Err(format!(
                "{:?} is not a usable host name: it must be a plain domain name",
                config.hostname
            ));
        }
        let secret = store
            .secret("session")
            .map_err(|e| format!("the store's secret: {e}"))?;
        let kept = store
            .secret("oauth")
            .map_err(|e| format!("the store's secret: {e}"))?;
        let moving = store
            .secret("moving")
            .map_err(|e| format!("the store's secret: {e}"))?;
        let oauth = Memory::new(&config.hostname, &kept, &oauth::random::<32>()?);
        Ok(App {
            store,
            did,
            events: Arc::new(Events::default()),
            secret,
            services: proxy::KNOWN_SERVICES
                .iter()
                .map(|(target, url)| ((*target).to_owned(), (*url).to_owned()))
                .collect(),
            cleared: std::cell::Cell::new(std::time::Instant::now()),
            catalog: std::cell::OnceCell::new(),
            oauth: Arc::new(oauth),
            budget: Budget::default(),
            doors: Arc::new(Doors::new(moving)),
            crawl: None,
            expected_until: Duration::ZERO,
            refused_for_clock: std::cell::Cell::default(),
        })
    }

    /// Gives the address of a service that requests are passed on to, named
    /// as clients name it, `did#service`, such as
    /// `did:web:api.bsky.app#bsky_appview`. It replaces any address the
    /// service had. Fails if either is not of the right shape.
    pub fn set_service(&mut self, target: &str, url: &str) -> Result<(), String> {
        proxy::check_service(target, url)?;
        let url = url.trim_end_matches('/').to_owned();
        match self.services.iter_mut().find(|(t, _)| t == target) {
            Some((_, known)) => *known = url,
            None => self.services.push((target.to_owned(), url)),
        }
        Ok(())
    }

    /// Gives the address of the PLC directory that the documents of DIDs are asked of, in
    /// place of `https://plc.directory`. It is the owner's word, and the only address
    /// this server reads a document at that need not be public: what strangers name is
    /// asked for as before. Fails if it is not of the right shape. To be called before
    /// the server starts.
    pub fn set_plc(&mut self, url: &str) -> Result<(), String> {
        let directory = Directory::given(url)?;
        let memory = Arc::get_mut(&mut self.oauth).ok_or("the server has started already")?;
        memory.directory = directory;
        Ok(())
    }

    /// Has the store copied into this folder once a day while the server runs, beside a
    /// request. To be called before that.
    pub fn set_copies(&mut self, folder: std::path::PathBuf) -> Result<(), String> {
        let memory = Arc::get_mut(&mut self.oauth).ok_or("the server has started already")?;
        memory.keeping = Keeping::new(folder);
        Ok(())
    }

    /// Has relays asked to read this server while it runs, from when it
    /// starts. To be called before that; with none, nothing is asked.
    pub fn set_crawl(&mut self, crawl: Crawl) {
        // One that has lost this server dials it by itself, and may be here
        // before the first ask, which waits until writes are open.
        self.expected_until = Duration::MAX;
        self.crawl = Some(crawl);
    }

    /// The relays to ask, for the thread that asks them: once, and then no
    /// more.
    pub(crate) fn take_crawl(&mut self) -> Option<Crawl> {
        self.crawl.take()
    }

    /// Puts something else in the place of the network that clients'
    /// documents and permission sets are fetched from, as a test does. To be
    /// called before the server starts: `false`, and nothing is changed,
    /// once it has.
    pub fn set_outside(&mut self, outside: Box<dyn Outside>) -> bool {
        match Arc::get_mut(&mut self.oauth) {
            Some(memory) => {
                memory.outside = outside;
                true
            }
            None => false,
        }
    }

    /// What signing in with OAuth keeps in memory.
    pub(crate) fn oauth(&self) -> &Arc<Memory> {
        &self.oauth
    }

    /// The address of a service requests are passed on to.
    fn service(&self, target: &str) -> Option<&str> {
        self.services
            .iter()
            .find(|(t, _)| t == target)
            .map(|(_, url)| url.as_str())
    }

    /// Whether this server was given the address of a service of this name.
    pub(crate) fn knows_service(&self, target: &str) -> bool {
        self.service(target).is_some()
    }

    /// The store.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// What each account may still write.
    pub(crate) fn budget(&self) -> &Budget {
        &self.budget
    }

    /// The server's own DID.
    pub(crate) fn did(&self) -> &str {
        &self.did
    }

    /// Where firehose subscribers wait.
    pub fn events(&self) -> &Arc<Events> {
        &self.events
    }
}

/// The body of a response.
#[derive(Debug)]
pub enum Body {
    /// All of it, ready to send.
    Bytes(Vec<u8>),
    /// A repo export, to be taken from the store a piece at a time with
    /// [`Store::export_next`] and sent as it comes.
    Repo(Box<Export>),
    /// A blob: its file, to be read and sent as it comes, and its size.
    Blob(std::path::PathBuf, u64),
    /// A file that is open already, to be sent from its beginning as it is
    /// read, and how much of it there is. An archive that was made for an
    /// answer is such a file: it has no name by then, so nothing is left of it
    /// once it has been sent, or if the server stops. Several answers can have
    /// one between them, and so it is read by place and not from where it
    /// stands.
    File(Arc<std::fs::File>, u64),
    /// How long the body would be, where only the head of the answer is wanted
    /// and making the rest of it would cost something.
    Length(u64),
    /// The answer to a firehose subscription's handshake. The connection
    /// becomes a WebSocket that is sent events after `cursor`, or from now
    /// on if there is none.
    Subscribe {
        /// The event to send events after.
        cursor: Option<i64>,
        /// Every `X-Forwarded-For` header, joined in order with commas:
        /// the addresses the proxies in front give, the nearest last.
        forwarded_for: Option<String>,
        /// What the client calls itself, for the log.
        user_agent: Option<String>,
    },
}

/// A response, short of how it is framed on the wire.
#[derive(Debug)]
pub struct Response {
    /// The status code.
    pub status: u16,
    /// Headers that describe the body or say who may read it. The length
    /// and the connection's fate are for whoever sends it to add.
    pub headers: Vec<(&'static str, Cow<'static, str>)>,
    /// The body.
    pub body: Body,
}

/// Appends the head of a response to `out`, framed as `length` says. On every
/// one is that its type is not to be guessed at.
///
/// `date` is the time in seconds since 1970, if it is known. Returns
/// `false`, writing nothing, if a header cannot be written, which no
/// response made by [`respond`] causes.
pub fn write_response_head(
    out: &mut Vec<u8>,
    response: &Response,
    length: Length,
    keep_alive: bool,
    date: Option<u64>,
) -> bool {
    let headers: Vec<(&str, &str)> = response
        .headers
        .iter()
        .map(|(name, value)| (*name, value.as_ref()))
        .chain([("x-content-type-options", "nosniff")])
        .collect();
    write_head(
        out,
        &Head {
            status: response.status,
            length,
            keep_alive,
            date,
            headers: &headers,
        },
    )
}

/// Appends a whole response to `out`: its head and then `body`, or the
/// head alone if `head_only`, as for a `HEAD` request.
pub fn write_whole_response(
    out: &mut Vec<u8>,
    response: &Response,
    body: &[u8],
    keep_alive: bool,
    head_only: bool,
    date: Option<u64>,
) -> bool {
    // The statuses that never have a body are sent with no length either.
    let length = match response.status {
        204 | 304 => Length::Absent,
        _ => Length::Known(body.len() as u64),
    };
    if !write_response_head(out, response, length, keep_alive, date) {
        return false;
    }
    if !head_only && length != Length::Absent {
        out.extend_from_slice(body);
    }
    true
}

pub(crate) const JSON: &str = "application/json";
const CAR: &str = "application/vnd.ipld.car";
const TEXT: &str = "text/plain; charset=utf-8";

/// The most a listing's body may grow to before it stops adding records.
/// A page may hold fewer records than were asked for; it may not hold an
/// unbounded amount of memory.
pub(crate) const MAX_LIST_BYTES: usize = 1024 * 1024;

/// The room a listing's body is given to begin with. Only what is written to
/// takes up memory. A body that grew into its size by doubling would leave
/// the allocator with a spare buffer of each size on the way, 60 KiB in all;
/// a piece as large as this one it maps by itself and gives straight back.
const LIST_ROOM: usize = 128 * 1024;

/// The body of a listing, begun with `start`.
pub(crate) fn listing(start: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(LIST_ROOM);
    body.extend_from_slice(start);
    body
}

/// A request that cannot be answered. Nearly every function here can end in one and makes
/// room for it, so it is one pointer.
#[derive(Debug, Clone)]
pub(crate) struct Failure(Box<Refusal>);

/// What it says, in the shape XRPC reports errors.
#[derive(Debug, Clone)]
pub(crate) struct Refusal {
    /// The status code.
    pub status: u16,
    /// The name of what is wrong, for a program to read.
    pub error: &'static str,
    /// What is wrong, for a person.
    pub message: Cow<'static, str>,
    /// In how many seconds to come back, where that is known.
    wait: Option<u64>,
    /// What the account has left to write, where that is counted.
    left: Option<Left>,
}

impl std::ops::Deref for Failure {
    type Target = Refusal;

    fn deref(&self) -> &Refusal {
        &self.0
    }
}

impl Failure {
    /// A failure with this status, name and message.
    pub(crate) fn new(
        status: u16,
        error: &'static str,
        message: impl Into<Cow<'static, str>>,
    ) -> Failure {
        Failure(Box::new(Refusal {
            status,
            error,
            message: message.into(),
            wait: None,
            left: None,
        }))
    }

    /// The same, saying in how many seconds to come back.
    pub(crate) fn after(mut self, secs: u64) -> Failure {
        self.0.wait = Some(secs);
        self
    }

    /// Whether a write that failed so may have met writes closed. A full disk has the same
    /// status, and is something else.
    pub(crate) fn may_be_closed(&self) -> bool {
        self.status == 503 && self.error == "ServiceUnavailable"
    }

    /// The same, saying what the account has left to write.
    pub(crate) fn having(mut self, left: Left) -> Failure {
        self.0.left = Some(left);
        self
    }
}

/// What comes of a request.
pub(crate) type Handled = Result<Response, Failure>;

/// A request that is not one this can make anything of.
pub(crate) fn invalid(message: impl Into<Cow<'static, str>>) -> Failure {
    Failure::new(400, "InvalidRequest", message)
}

/// A refusal the method's lexicon has a name for.
pub(crate) fn named(error: &'static str, message: String) -> Failure {
    Failure::new(400, error, message)
}

/// Writes a line to the log, which is standard error.
///
/// `eprintln!` panics if standard error has gone away, and a panic here
/// would end the whole process. A log line that cannot be written is lost
/// instead.
pub(crate) fn log(what: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "solarpds: {what}");
}

/// A failure as the response it is sent as. The three an app is told when
/// its proof or its token is no good come with the header it reads them
/// from: a client library makes a new proof, or refreshes, only if that
/// header names the fault.
pub(crate) fn failed(failure: &Failure) -> Response {
    let mut response = refusal(failure.status, failure.error, &failure.message);
    if failure.status == 401
        && matches!(
            failure.error,
            "use_dpop_nonce" | "invalid_dpop_proof" | "invalid_token"
        )
    {
        response.headers.push((
            "www-authenticate",
            oauth::challenge(failure.error, &failure.message).into(),
        ));
    }
    let usual = (failure.status == 429).then_some(60);
    if let Some(wait) = failure.wait.or(usual) {
        let wait = wait.to_string().into();
        response.headers.push(("retry-after", wait));
    }
    if let Some(left) = &failure.left {
        left.say(&mut response);
    }
    response
}

/// Something went wrong on this side. The details go to the log and not to
/// the client.
pub(crate) fn internal(what: impl std::fmt::Display) -> Failure {
    log(format_args!("{what}"));
    Failure::new(500, "InternalServerError", "Internal Server Error")
}

/// How long whoever wants to write is asked to wait, in seconds, where nobody knows how
/// long it takes until the account takes writes again.
const NO_WRITES_SECS: u64 = 300;

/// What somebody is told of a refusal of the store's, if `e` is one: nothing is wrong here
/// then, and nothing of it goes to the log.
fn refused(e: &solarpds_store::Error) -> Option<Failure> {
    use solarpds_store::Error;
    let busy = |secs| Failure::new(503, "ServiceUnavailable", e.to_string()).after(secs);
    Some(match e {
        // A write that met writes closed after it passed the gate at
        // its head, as one whose body was still coming when the server
        // began to wind down. Whoever has the store says for how long: see
        // [`writes_closed`].
        Error::WritesClosed => busy(NO_WRITES_SECS),
        // The account is on its way to another server, or its identity is there. It
        // is not said that it is not here: it may be again in a minute, as when the
        // owner closes the door. So nobody is sent away for longer than an hour.
        Error::NoWrites(no) => busy(no.until.map_or(NO_WRITES_SECS, |until| {
            let micros = until.saturating_sub(oauth::unix_micros());
            // Never at once, whatever this machine's clock says.
            micros.div_ceil(1_000_000).clamp(1, 3600)
        })),
        // Closed while something came in through it.
        Error::NoDoor => Failure::new(400, "InvalidToken", e.to_string()),
        Error::DoorFull => Failure::new(413, "PayloadTooLarge", e.to_string()),
        // An identity that is on its way, which only a door has anybody go on with.
        Error::Moved | Error::Behind => busy(30),
        Error::OnItsWay(_)
        | Error::BadOperation
        | Error::OtherKey
        | Error::StillNamed
        | Error::WrongCode => invalid(e.to_string()),
        // Another program is writing to it, such as an import from the command line, which
        // ends.
        _ if e.is_busy() => Failure::new(
            503,
            "ServiceUnavailable",
            "Something else has had this server's store for too long. Try again shortly.",
        )
        .after(5),
        _ => return None,
    })
}

impl From<solarpds_store::Error> for Failure {
    fn from(e: solarpds_store::Error) -> Self {
        refused(&e).unwrap_or_else(|| went_wrong(&e, e.is_full()))
    }
}

/// The answer to what is wrong on this side: with the store, or with its disk if that is
/// full. The log has what it was.
fn went_wrong(what: &dyn std::fmt::Display, is_full: bool) -> Failure {
    let failure = internal(what);
    if is_full { no_room() } else { failure }
}

/// The answer when the disk is full. Not that something is wrong with the server or what
/// it was sent: there is no room, and the owner can make some. A client of the reference
/// knows this status by this name.
///
/// It says to come back in a minute. Each try takes points off what the account may write
/// in an hour, so an app that tried every second would have used them up by the time that
/// there is room.
fn no_room() -> Failure {
    let refused = Failure::new(
        503,
        "NotEnoughResources",
        "This server has no room left on its disk.",
    );
    refused.after(60)
}

/// An answer with this status, type and body, which any page may read.
pub(crate) fn with(status: u16, content_type: &'static str, body: Vec<u8>) -> Response {
    Response {
        status,
        headers: vec![
            ("content-type", content_type.into()),
            // Everything served here is public, so any page may read it.
            ("access-control-allow-origin", "*".into()),
        ],
        body: Body::Bytes(body),
    }
}

/// Says on an answer that it was given to somebody signed in and is for them
/// alone: a cache on the way must not keep it, nor a browser on its disk.
pub(crate) fn private(response: &mut Response) {
    let headers = &mut response.headers;
    headers.retain(|(there, _)| *there != "cache-control");
    headers.push(("cache-control", "private, no-store".into()));
    oauth::add(headers, "vary", "Authorization");
}

fn error_body(error: &str, message: &str) -> Vec<u8> {
    let mut body = b"{\"error\":".to_vec();
    json_string(error, &mut body);
    body.extend_from_slice(b",\"message\":");
    json_string(message, &mut body);
    body.push(b'}');
    body
}

/// The response for a request that was refused before it reached a handler,
/// such as one that is not valid HTTP: a status, and a body in the shape
/// XRPC reports errors.
pub fn refusal(status: u16, error: &str, message: &str) -> Response {
    with(status, JSON, error_body(error, message))
}

/// The parameters of a request, and the DID of the account whose access
/// token came with it, if one did and it is good.
pub(crate) struct Params<'a>(pub &'a str, pub Option<String>);

impl<'a> Params<'a> {
    /// A parameter's value, if it has one. An empty value is the same as
    /// none, as the reference implementation reads it: a client that always
    /// writes `cursor=` into its URL means the first page.
    pub(crate) fn optional(&self, name: &str) -> Result<Option<Cow<'a, str>>, Failure> {
        single(self.0, name)
            .map(|value| value.filter(|v| !v.is_empty()))
            .map_err(|e| match e {
                QueryError::Encoding => invalid("the query string is not validly encoded"),
                QueryError::Repeated => invalid(format!("{name} is given more than once")),
            })
    }

    /// A parameter's value, which the request must give.
    pub(crate) fn required(&self, name: &str) -> Result<Cow<'a, str>, Failure> {
        self.optional(name)?
            .ok_or_else(|| invalid(format!("the request needs a {name} parameter")))
    }

    /// A whole number no less than `min` and no more than `max`, or
    /// `default` if none is given.
    pub(crate) fn integer(
        &self,
        name: &str,
        min: u64,
        max: u64,
        default: u64,
    ) -> Result<u64, Failure> {
        let Some(text) = self.optional(name)? else {
            return Ok(default);
        };
        // Digits only: no sign, no spaces, and short enough not to overflow.
        if text.is_empty() || text.len() > 9 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid(format!("{name} must be a whole number")));
        }
        let value: u64 = text
            .parse()
            .map_err(|_| invalid(format!("{name} must be a whole number")))?;
        if value < min {
            return Err(invalid(format!("{name} cannot be less than {min}")));
        }
        if value > max {
            return Err(invalid(format!("{name} cannot be greater than {max}")));
        }
        Ok(value)
    }

    /// Yes or no, and no if neither is given.
    pub(crate) fn boolean(&self, name: &str) -> Result<bool, Failure> {
        match self.optional(name)?.as_deref() {
            None | Some("false") => Ok(false),
            Some("true") => Ok(true),
            Some(_) => Err(invalid(format!("{name} must be true or false"))),
        }
    }

    /// A required parameter that names a repo by its DID.
    fn did(&self) -> Result<Cow<'a, str>, Failure> {
        let did = self.required("did")?;
        if Did::new(&did).is_err() {
            return Err(invalid("did must be a valid DID"));
        }
        Ok(did)
    }

    fn collection(&self) -> Result<Cow<'a, str>, Failure> {
        let collection = self.required("collection")?;
        if Nsid::new(&collection).is_err() {
            return Err(invalid("collection must be a valid NSID"));
        }
        Ok(collection)
    }

    fn rkey(&self) -> Result<Cow<'a, str>, Failure> {
        let rkey = self.required("rkey")?;
        if RecordKey::new(&rkey).is_err() {
            return Err(invalid("rkey must be a valid record key"));
        }
        Ok(rkey)
    }
}

/// The account a sync call names by DID.
fn repo_by_did(app: &App, did: &str) -> Result<Account, Failure> {
    app.store.account(did)?.ok_or_else(|| {
        named(
            "RepoNotFound",
            format!("Could not find repo for DID: {did}"),
        )
    })
}

/// The account a sync call names, if its repo may be read: not one that is
/// deactivated, as the reference has it, unless the account itself asks.
fn available_repo(app: &App, params: &Params<'_>, did: &str) -> Result<Account, Failure> {
    let account = repo_by_did(app, did)?;
    if params.1.as_deref() != Some(did) && app.store.account_status(&account)?.is_some() {
        return Err(named(
            "RepoDeactivated",
            format!("Repo has been deactivated: {did}"),
        ));
    }
    Ok(account)
}

/// The account a repo call names by handle or DID, and its DID; not one
/// that is deactivated.
fn repo_by_identifier(
    app: &App,
    params: &Params<'_>,
) -> Result<Option<(Account, String)>, Failure> {
    match any_repo_by_identifier(app, params)? {
        Some((account, _)) if app.store.account_status(&account)?.is_some() => Ok(None),
        found => Ok(found),
    }
}

/// The account a repo call names by handle or DID, deactivated or not.
fn any_repo_by_identifier(
    app: &App,
    params: &Params<'_>,
) -> Result<Option<(Account, String)>, Failure> {
    let repo = params.required("repo")?;
    let found = match AtIdentifier::new(&repo) {
        Ok(AtIdentifier::Did(did)) => app.store.account(did.as_str())?,
        Ok(AtIdentifier::Handle(handle)) => app.store.account_by_handle(handle.as_str())?,
        Err(_) => return Err(invalid("repo must be a valid handle or DID")),
    };
    Ok(found.map(|account| {
        let did = account.did.clone();
        (account, did)
    }))
}

/// Writes a field of a JSON object, a name and its text, without the comma
/// before it.
pub(crate) fn field(out: &mut Vec<u8>, name: &str, value: &str) {
    out.push(b'"');
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b"\":");
    json_string(value, out);
}

/// Appends one record the way `getRecord` and `listRecords` show it.
fn record_json(
    out: &mut Vec<u8>,
    did: &str,
    collection: &str,
    rkey: &str,
    cid: &Cid,
    bytes: &[u8],
) -> Result<(), solarpds_drisl::Error> {
    out.push(b'{');
    field(out, "uri", &format!("at://{did}/{collection}/{rkey}"));
    out.push(b',');
    field(out, "cid", &cid.to_string());
    out.extend_from_slice(b",\"value\":");
    to_json(bytes, out)?;
    out.push(b'}');
    Ok(())
}

fn describe_server(app: &App, _: &Params<'_>) -> Handled {
    // Accounts are made by the owner at the command line. Nobody signs up,
    // so no handle suffix is on offer and an invitation would be needed.
    let mut body = b"{".to_vec();
    field(&mut body, "did", &app.did);
    body.extend_from_slice(
        format!(
            ",\"availableUserDomains\":[],\"inviteCodeRequired\":true,\"blobUploadLimit\":\
             {MAX_BLOB_LEN},\"links\":{{}},\"contact\":{{}}}}"
        )
        .as_bytes(),
    );
    Ok(with(200, JSON, body))
}

fn get_repo(app: &App, params: &Params<'_>) -> Handled {
    let did = params.did()?;
    let since = match params.optional("since")? {
        Some(text) => Some(Tid::parse(&text).map_err(|_| invalid("since must be a valid TID"))?),
        None => None,
    };
    let account = available_repo(app, params, &did)?;
    let mut response = with(200, CAR, Vec::new());
    response.body = Body::Repo(Box::new(app.store.export_start(&account, since)));
    Ok(response)
}

/// Passes reads through to a store and copies every block found into a CAR
/// file as it goes, which leaves exactly the blocks a lookup needed.
struct IntoCar<'a, S> {
    inner: S,
    car: &'a mut Vec<u8>,
}

impl<S: BlockStore> BlockStore for IntoCar<'_, S> {
    type Error = S::Error;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Self::Error> {
        let found = self.inner.get(cid, buf)?;
        if found {
            write_block(self.car, cid, buf);
        }
        Ok(found)
    }
}

/// The blocks that prove a record is in the repo, or that it is not: the
/// commit, the tree nodes on the way to where its key belongs, and the
/// record itself if it is there.
fn sync_get_record(app: &App, params: &Params<'_>) -> Handled {
    let did = params.did()?;
    let collection = params.collection()?;
    let rkey = params.rkey()?;
    let account = available_repo(app, params, &did)?;
    let mut car = Vec::new();
    write_header(&mut car, &account.commit);
    write_block(
        &mut car,
        &account.commit,
        &app.store.commit_bytes(&account)?,
    );
    let mut nodes = IntoCar {
        inner: app.store.nodes(&account),
        car: &mut car,
    };
    let key = format!("{collection}/{rkey}");
    let found = solarpds_mst::get(&mut nodes, &account.data, key.as_bytes()).map_err(internal)?;
    if let Some(cid) = found {
        let record = app
            .store
            .record(&account, &collection, &rkey)?
            .filter(|record| record.cid == cid)
            .ok_or_else(|| internal("the tree names a record the store does not have"))?;
        write_block(&mut car, &record.cid, &record.bytes);
    }
    Ok(with(200, CAR, car))
}

fn get_record(app: &App, params: &Params<'_>) -> Handled {
    let found = repo_by_identifier(app, params)?;
    let collection = params.collection()?;
    let rkey = params.rkey()?;
    let wanted = match params.optional("cid")? {
        Some(text) => Some(Cid::parse(&text).map_err(|_| invalid("cid must be a valid CID"))?),
        None => None,
    };
    let record = match &found {
        Some((account, _)) => app.store.record(account, &collection, &rkey)?,
        None => None,
    };
    // A CID asks for one version of the record. Only the current one is
    // kept, so any other is not here.
    let (Some((_, did)), Some(record)) = (
        &found,
        record.filter(|record| wanted.is_none_or(|cid| cid == record.cid)),
    ) else {
        let repo = params.required("repo")?;
        return Err(named(
            "RecordNotFound",
            format!("Could not locate record: at://{repo}/{collection}/{rkey}"),
        ));
    };
    let mut body = Vec::with_capacity(record.bytes.len() * 2 + 256);
    record_json(
        &mut body,
        did,
        &collection,
        &rkey,
        &record.cid,
        &record.bytes,
    )
    .map_err(internal)?;
    Ok(with(200, JSON, body))
}

fn list_records(app: &App, params: &Params<'_>) -> Handled {
    let found = repo_by_identifier(app, params)?;
    let collection = params.collection()?;
    let limit = params.integer("limit", 1, 100, 50)? as usize;
    let cursor = params.optional("cursor")?;
    let reverse = params.boolean("reverse")?;
    let Some((account, did)) = found else {
        return Err(invalid(format!(
            "Could not find repo: {}",
            params.required("repo")?
        )));
    };
    let mut body = listing(b"{\"records\":[");
    let mut last = String::new();
    let mut broken = None;
    // Newest first unless asked otherwise, which with record keys made
    // from the time is the highest key first.
    let count = app.store.list_records(
        &account,
        &collection,
        cursor.as_deref(),
        !reverse,
        limit,
        |rkey, cid, bytes| {
            if !last.is_empty() {
                body.push(b',');
            }
            if let Err(e) = record_json(&mut body, &did, &collection, rkey, cid, bytes) {
                broken = Some(e);
                return false;
            }
            last.clear();
            last.push_str(rkey);
            body.len() < MAX_LIST_BYTES
        },
    )?;
    if let Some(e) = broken {
        return Err(internal(format!("a stored record cannot be read: {e}")));
    }
    body.push(b']');
    // A full page, or one cut short for size, may have more behind it. The
    // key of the last record is where the next page starts.
    if count == limit || body.len() >= MAX_LIST_BYTES {
        body.push(b',');
        field(&mut body, "cursor", &last);
    }
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// A handle hosted here, resolved to its account's DID. Anyone else's is
/// passed on to the AppView for a signed-in client, as the reference asks
/// it, and is not found for anyone else.
fn resolve_handle(app: &App, params: &Params<'_>) -> Handled {
    let handle = params.required("handle")?;
    let handle = Handle::new(&handle).map_err(|_| invalid("handle must be a valid handle"))?;
    // A deactivated account's handle is not resolved here, as in the
    // reference.
    let account = active_by_handle(app, handle.as_str())?
        .ok_or_else(|| invalid("Unable to resolve handle"))?;
    let mut body = b"{".to_vec();
    field(&mut body, "did", &account.did);
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// The handle a DID document gives: the first `at://` name it is also known
/// as.
fn handle_in_document(doc: &[u8]) -> Option<String> {
    let doc = Value::decode(doc).ok()?;
    let Some(Value::Array(names)) = doc.get("alsoKnownAs") else {
        return None;
    };
    names.iter().find_map(|name| match name {
        Value::Text(text) => text.strip_prefix("at://").map(str::to_ascii_lowercase),
        _ => None,
    })
}

fn describe_repo(app: &App, params: &Params<'_>) -> Handled {
    let Some((account, did)) = any_repo_by_identifier(app, params)? else {
        return Err(named(
            "RepoNotFound",
            format!("Could not find repo: {}", params.required("repo")?),
        ));
    };
    // Said as the sync calls say it, as in the reference, even to the
    // account itself.
    if app.store.account_status(&account)?.is_some() {
        return Err(named(
            "RepoDeactivated",
            format!("Repo has been deactivated: {}", params.required("repo")?),
        ));
    }
    // There is no way to look the document up yet: the owner gives it.
    let doc = app.store.did_doc(&account)?.ok_or_else(|| {
        invalid(format!(
            "Could not resolve DID: the DID document of {did} is not known here"
        ))
    })?;
    let handle_is_correct = account.handle.is_some() && handle_in_document(&doc) == account.handle;
    let mut body = b"{".to_vec();
    field(
        &mut body,
        "handle",
        account.handle.as_deref().unwrap_or("handle.invalid"),
    );
    body.push(b',');
    field(&mut body, "did", &did);
    body.extend_from_slice(b",\"didDoc\":");
    to_json(&doc, &mut body).map_err(internal)?;
    body.extend_from_slice(b",\"collections\":[");
    for (i, collection) in app.store.collections(&account)?.iter().enumerate() {
        if i > 0 {
            body.push(b',');
        }
        json_string(collection, &mut body);
    }
    body.extend_from_slice(b"],\"handleIsCorrect\":");
    body.extend_from_slice(if handle_is_correct { b"true" } else { b"false" });
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// A MIME type that can be sent as a header as it is, or none.
pub(crate) fn safe_mime(mime: &str) -> Option<&str> {
    let ok =
        !mime.is_empty() && mime.len() <= 255 && mime.bytes().all(|b| (b' '..=b'~').contains(&b));
    ok.then_some(mime)
}

fn get_blob(app: &App, params: &Params<'_>) -> Handled {
    let did = params.did()?;
    let cid =
        Cid::parse(&params.required("cid")?).map_err(|_| invalid("cid must be a valid CID"))?;
    let account = available_repo(app, params, &did)?;
    let blob = app
        .store
        .blob(&account, &cid)?
        .ok_or_else(|| named("BlobNotFound", "Blob not found".into()))?;
    let mime = safe_mime(&blob.mime).unwrap_or("application/octet-stream");
    Ok(Response {
        status: 200,
        headers: vec![
            ("content-type", mime.to_owned().into()),
            ("access-control-allow-origin", "*".into()),
            // What the reference sends, and why: the browser must offer the
            // blob as a download rather than show it, and must not run
            // anything in it, nor guess the type, which it is told with every
            // answer. A blob is whatever the account's owner uploaded.
            (
                "content-disposition",
                format!("attachment; filename=\"{cid}\"").into(),
            ),
            (
                "content-security-policy",
                "default-src 'none'; sandbox".into(),
            ),
        ],
        body: Body::Blob(blob.path, blob.size),
    })
}

fn list_blobs(app: &App, params: &Params<'_>) -> Handled {
    let did = params.did()?;
    let since = match params.optional("since")? {
        Some(text) => Some(Tid::parse(&text).map_err(|_| invalid("since must be a valid TID"))?),
        None => None,
    };
    let limit = params.integer("limit", 1, 1000, 500)? as usize;
    let cursor = match params.optional("cursor")? {
        Some(text) => {
            Some(Cid::parse(&text).map_err(|_| invalid("cursor is not one this server gave"))?)
        }
        None => None,
    };
    let account = available_repo(app, params, &did)?;
    let cids = app
        .store
        .list_blobs(&account, since, cursor.as_ref(), limit)?;
    let mut body = Vec::new();
    body.push(b'{');
    if let Some(last) = cids.last().filter(|_| cids.len() == limit) {
        field(&mut body, "cursor", &last.to_string());
        body.push(b',');
    }
    body.extend_from_slice(b"\"cids\":[");
    for (i, cid) in cids.iter().enumerate() {
        if i > 0 {
            body.push(b',');
        }
        json_string(&cid.to_string(), &mut body);
    }
    body.extend_from_slice(b"]}");
    Ok(with(200, JSON, body))
}

/// The handle check: a resolver asks the host a handle names which DID it
/// belongs to, by fetching this path from it. The answer is the DID as
/// plain text, or 404.
fn atproto_did(app: &App, request: &Request<'_>) -> Handled {
    let account = host_name(request).map(|host| active_by_handle(app, host));
    Ok(match account.transpose()?.flatten() {
        Some(account) => with(200, TEXT, account.did.into_bytes()),
        None => with(404, TEXT, b"User not found".to_vec()),
    })
}

/// The name that this server was asked by, if a handle can be that. With a dot at its end it is
/// the same name.
pub(crate) fn host_name<'a>(request: &Request<'a>) -> Option<&'a str> {
    let host = request.header("host")?;
    // A port is not part of a handle.
    let host = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    Handle::new(host).is_ok().then_some(host)
}

/// The account with a handle, if it is not deactivated.
fn active_by_handle(app: &App, handle: &str) -> Result<Option<Account>, Failure> {
    match app.store.account_by_handle(handle)? {
        Some(account) if app.store.account_status(&account)?.is_none() => Ok(Some(account)),
        _ => Ok(None),
    }
}

fn get_latest_commit(app: &App, params: &Params<'_>) -> Handled {
    let account = available_repo(app, params, &params.did()?)?;
    let mut body = b"{".to_vec();
    field(&mut body, "cid", &account.commit.to_string());
    body.push(b',');
    field(&mut body, "rev", &account.rev.to_string());
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// An account's place in `listRepos` (with its head) or its answer to
/// `getRepoStatus` (without, and with its revision only while it is
/// active), as the reference gives them.
fn repo_status(out: &mut Vec<u8>, account: &Account, listed: bool, status: Option<&str>) {
    out.push(b'{');
    field(out, "did", &account.did);
    if listed {
        out.push(b',');
        field(out, "head", &account.commit.to_string());
    }
    if listed || status.is_none() {
        out.push(b',');
        field(out, "rev", &account.rev.to_string());
    }
    match status {
        None => out.extend_from_slice(b",\"active\":true"),
        Some(status) => {
            out.extend_from_slice(b",\"active\":false,");
            field(out, "status", status);
        }
    }
    out.push(b'}');
}

fn get_repo_status(app: &App, params: &Params<'_>) -> Handled {
    let account = repo_by_did(app, &params.did()?)?;
    let status = app.store.account_status(&account)?;
    let mut body = Vec::new();
    repo_status(&mut body, &account, false, status.as_deref());
    Ok(with(200, JSON, body))
}

fn list_repos(app: &App, params: &Params<'_>) -> Handled {
    let limit = params.integer("limit", 1, 1000, 500)? as usize;
    let cursor = params.optional("cursor")?;
    let accounts = app.store.accounts_page(cursor.as_deref(), limit)?;
    let mut body = listing(b"{\"repos\":[");
    for (i, account) in accounts.iter().enumerate() {
        if i > 0 {
            body.push(b',');
        }
        let status = app.store.account_status(account)?;
        repo_status(&mut body, account, true, status.as_deref());
    }
    body.push(b']');
    if let Some(last) = accounts.last().filter(|_| accounts.len() == limit) {
        body.push(b',');
        field(&mut body, "cursor", &last.did);
    }
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// Answers a browser asking, before a request from a web page, whether the
/// page may make it.
fn preflight(request: &Request<'_>) -> Response {
    let mut headers: Vec<(&'static str, Cow<'static, str>)> = vec![
        ("access-control-allow-origin", "*".into()),
        (
            "access-control-allow-methods",
            "GET, HEAD, POST, OPTIONS".into(),
        ),
        ("access-control-max-age", "86400".into()),
    ];
    // Whatever headers the page wants to send, it may. The value is printable
    // ASCII or it is left out; anything else could not be sent back safely.
    if let Some(wanted) = request.header("access-control-request-headers")
        && !wanted.is_empty()
        && wanted.bytes().all(|b| (b' '..=b'~').contains(&b))
    {
        headers.push(("access-control-allow-headers", wanted.to_owned().into()));
    }
    let mut response = Response {
        status: 204,
        headers,
        body: Body::Bytes(Vec::new()),
    };
    if let Some(name) = request.path.strip_prefix("/xrpc/")
        && crate::space::is_ours(name)
    {
        crate::space::dress(name, &mut response);
    }
    response
}

/// The power state, for anyone asking: the state, whether writes are taken and since
/// when, and how full the battery is with when that was read, if something says so. The
/// rest of what is read is the owner's: what comes in from the sun says where the box
/// stands. What the charge tells a stranger is in docs/power.md.
fn power_status(app: &App, _: &Params<'_>) -> Handled {
    let power = app.store.power()?;
    let mut body = b"{".to_vec();
    field(&mut body, "state", power.state.name());
    body.extend_from_slice(b",\"writes\":");
    body.extend_from_slice(if power.state.writes_open() && !crate::clock::is_ahead() {
        b"true"
    } else {
        b"false"
    });
    if power.since_micros > 0 {
        body.push(b',');
        field(
            &mut body,
            "since",
            &solarpds_repo::datetime(power.since_micros),
        );
    }
    if let Some((battery, read)) = power.charge(oauth::unix_micros()) {
        body.extend_from_slice(format!(",\"battery\":{battery},").as_bytes());
        field(&mut body, "batteryReadAt", &solarpds_repo::datetime(read));
    }
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// The refusal of a write while the power state closes writes, or the clock is
/// known to be ahead, before anything of the request is read: 503, and when to
/// come back. Signing in, refreshing and signing out are not writes to the
/// repo, and are taken. Nor is revoking an app password, which the page does
/// then too.
pub(crate) fn writes_closed(app: &App, nsid: &str) -> Option<Response> {
    if matches!(
        nsid,
        "com.atproto.server.createSession"
            | "com.atproto.server.refreshSession"
            | "com.atproto.server.deleteSession"
            | procedure::REVOKE_APP_PASSWORD
    ) {
        return None;
    }
    let power = match app.store.power() {
        Ok(power) => power,
        // A store that cannot say is not a reason to refuse: the write
        // itself will meet the same store.
        Err(_) => return None,
    };
    let (message, wait) = match power.state {
        PowerState::Awake | PowerState::Thrifty if !crate::clock::is_ahead() => return None,
        PowerState::Awake | PowerState::Thrifty => {
            if !app.refused_for_clock.replace(true) {
                app.events.poke();
            }
            let message = "Writes are closed until this server's clock is right: it is ahead";
            (message, 300)
        }
        PowerState::WindingDown => ("Writes are closed while the server winds down", 3600),
        PowerState::Waking => ("Writes are closed until the server has finished waking", 60),
        PowerState::Asleep => ("Writes are closed while the server sleeps", 3600),
    };
    let mut response = refusal(503, "ServiceUnavailable", message);
    response.headers.push((
        "retry-after",
        power.retry_after.unwrap_or(wait).to_string().into(),
    ));
    Some(response)
}

/// Whether all is well, for a program that watches the server and asks now and then.
const HEALTH: &str = "_health";

/// All is well if the store can be read, by the least there is to read in it. If it cannot,
/// [`route`] says [`unwell`].
fn health(app: &App, _: &Params<'_>) -> Handled {
    app.store.power()?;
    Ok(version(200, ""))
}

/// The server is there, and its store is not. In the reference's words, which has no
/// `message` with them.
fn unwell() -> Response {
    version(503, ",\"error\":\"Service Unavailable\"")
}

/// Which version of the program this is, and what there is to say after that.
fn version(status: u16, more: &str) -> Response {
    let version = env!("CARGO_PKG_VERSION");
    let body = format!("{{\"version\":\"{version}\"{more}}}");
    with(status, JSON, body.into_bytes())
}

type Handler = fn(&App, &Params<'_>) -> Handled;

/// The queries that this server answers to everybody.
pub(crate) static QUERIES: [(&str, Handler); 14] = [
    (HEALTH, health),
    ("_status", power_status),
    ("com.atproto.server.describeServer", describe_server),
    ("com.atproto.sync.getRepo", get_repo),
    ("com.atproto.sync.getRecord", sync_get_record),
    ("com.atproto.sync.getLatestCommit", get_latest_commit),
    ("com.atproto.sync.getRepoStatus", get_repo_status),
    ("com.atproto.sync.listRepos", list_repos),
    ("com.atproto.sync.getBlob", get_blob),
    ("com.atproto.sync.listBlobs", list_blobs),
    ("com.atproto.repo.describeRepo", describe_repo),
    ("com.atproto.repo.getRecord", get_record),
    ("com.atproto.repo.listRecords", list_records),
    ("com.atproto.identity.resolveHandle", resolve_handle),
];

/// What answers one of them.
fn handler(nsid: &str) -> Option<Handler> {
    QUERIES
        .iter()
        .find(|(name, _)| *name == nsid)
        .map(|(_, handler)| *handler)
}

/// Whether this server answers a method itself, whatever service a request
/// for it names.
fn answered_here(nsid: &str) -> bool {
    nsid == "com.atproto.sync.subscribeRepos"
        || handler(nsid).is_some()
        || procedure::procedure(nsid).is_some()
        || procedure::signed_in_query(nsid).is_some()
}

/// Answers a request. `turn` is given the turn that a session of a move has for it, to be
/// held until the answer has been sent.
fn route(
    app: &App,
    request: &Request<'_>,
    credentials: &Credentials,
    turn: &mut Option<Turn>,
) -> Handled {
    if request.method == "OPTIONS" {
        return Ok(preflight(request));
    }
    let reading = matches!(request.method, "GET" | "HEAD");
    if let Some(nsid) = request.path.strip_prefix("/xrpc/") {
        if nsid == "com.atproto.sync.subscribeRepos" {
            return subscribe(app, request);
        }
        if procedure::procedure(nsid).is_some() {
            return Err(invalid(format!(
                "Incorrect HTTP method ({}) expected POST",
                request.method
            )));
        }
        if let Some(query) = procedure::signed_in_query(nsid) {
            if !reading {
                return Err(invalid(format!(
                    "Incorrect HTTP method ({}) expected GET",
                    request.method
                )));
            }
            let auth = auth::authenticate(app, nsid, credentials, Needs::Access)?
                .ok_or_else(|| internal("a token was checked and gave no one"))?;
            auth.may_ask(nsid, None)?;
            *turn = auth.turn();
            let params = Params(request.query.unwrap_or_default(), None);
            return app.store.snapshot(|_| query(app, &auth, &params));
        }
        // An unknown name is answered before the method is looked at, so
        // that a client learns the call is not here whichever way it asks.
        let Some(handler) = handler(nsid) else {
            if Nsid::new(nsid).is_ok() && own::stays_here(nsid) {
                moving::refuse(app, credentials, nsid)?;
                return Err(own::not_here(nsid, credentials));
            }
            return Err(not_implemented());
        };
        if !reading {
            return Err(invalid(format!(
                "Incorrect HTTP method ({}) expected GET",
                request.method
            )));
        }
        // A good access token lets its account read its own repo while it
        // is deactivated, as in the reference. A token given to one of the
        // sync calls that read the repo, which the reference checks, is
        // refused if it is not good, so that an owner whose token has run
        // out is told to refresh it; elsewhere, getRepoStatus and listRepos
        // among them, it is not needed, and not looked at further.
        const CHECKS_TOKEN: [&str; 5] = [
            "com.atproto.sync.getRepo",
            "com.atproto.sync.getRecord",
            "com.atproto.sync.getLatestCommit",
            "com.atproto.sync.getBlob",
            "com.atproto.sync.listBlobs",
        ];
        let reader = match credentials {
            Credentials::None => None,
            _ => match auth::authenticate(app, nsid, credentials, Needs::Access) {
                Ok(auth) => auth.map(|auth| {
                    *turn = auth.turn();
                    auth.account.did
                }),
                Err(refused) if CHECKS_TOKEN.contains(&nsid) => return Err(refused),
                Err(_) => None,
            },
        };
        // Some answers take several reads (a proof is the commit, the tree
        // and the record), and all of them must be of the same repo.
        let params = Params(request.query.unwrap_or_default(), reader);
        let answer = app.store.snapshot(|_| handler(app, &params));
        // Here and not in `health`: a store that fails can do so in letting go of the
        // snapshot as well.
        return answer.or_else(|why| {
            if nsid == HEALTH {
                Ok(unwell())
            } else {
                Err(why)
            }
        });
    }
    if !reading {
        let mut response = refusal(405, "MethodNotAllowed", "Method Not Allowed");
        response
            .headers
            .push(("allow", "GET, HEAD, OPTIONS".into()));
        return Ok(response);
    }
    match request.path {
        "/.well-known/atproto-did" => atproto_did(app, request),
        // Where a password manager sends whoever is to change a password. It is done on that
        // page. By the server's own name, as the address of a handle leads here
        // too, and nobody has a password there.
        "/.well-known/change-password" => {
            let mut leads = with(302, TEXT, Vec::new());
            let to = format!("{}/account/settings", app.oauth.origin);
            leads.headers.push(("location", to.into()));
            Ok(leads)
        }
        // Whoever goes by it leaves the battery what the newest page does not need.
        "/robots.txt" => {
            let says: &[u8] = b"User-agent: *\nDisallow: /*?before=\nDisallow: /*/picture/\n";
            Ok(with(200, TEXT, says.to_vec()))
        }
        "/" => {
            let mut door = if takes_a_page(request) {
                // At the address of a handle there may be a page of somebody's own.
                // What goes wrong with that does not keep the door shut.
                let own = oauth::own(app, request, true).ok().flatten();
                own.unwrap_or_else(|| oauth::front_door(app))
            } else {
                let says: &[u8] = b"This is an atproto personal data server.\n\nMost of what it \
                                   serves is under /xrpc/\n";
                with(200, TEXT, says.to_vec())
            };
            oauth::add(&mut door.headers, "vary", "Accept");
            Ok(door)
        }
        path if path.starts_with("/@") || path.starts_with("/%40") => {
            match oauth::own(app, request, false)? {
                Some(own) => Ok(own),
                None if takes_a_page(request) => Ok(oauth::not_found(app)),
                None => Err(Failure::new(404, "NotFound", "Not Found")),
            }
        }
        // What is asked for there is asked for by a program, or by somebody who writes one
        // and wants to see what it would get.
        path if !path.starts_with("/.well-known/")
            && !path.starts_with("/oauth/")
            && takes_a_page(request) =>
        {
            Ok(oauth::not_found(app))
        }
        _ => Err(Failure::new(404, "NotFound", "Not Found")),
    }
}

/// Whether this comes from a browser that somebody looks at. It says so by asking for HTML
/// by its name. A program that takes whatever there is does not, and gets no page.
fn takes_a_page(request: &Request<'_>) -> bool {
    request
        .header("accept")
        .is_some_and(|accept| accept.to_ascii_lowercase().contains("text/html"))
}

/// The firehose: the WebSocket handshake, answered. What the cursor means
/// is for the listener, which sends the events.
fn subscribe(_: &App, request: &Request<'_>) -> Handled {
    let has_token = |header: &str, token: &str| {
        request.header(header).is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    };
    let upgrade = request.method == "GET"
        && request.http11
        && has_token("upgrade", "websocket")
        && has_token("connection", "upgrade");
    if !upgrade {
        let mut refused = refusal(
            426,
            "InvalidRequest",
            "subscribeRepos is a WebSocket: ask with GET, HTTP/1.1 and Upgrade: websocket",
        );
        refused.headers.push(("upgrade", "websocket".into()));
        refused.headers.push(("connection", "upgrade".into()));
        return Ok(refused);
    }
    if request.header("sec-websocket-version").map(str::trim) != Some("13") {
        let mut refused = refusal(400, "InvalidRequest", "only WebSocket version 13 is spoken");
        refused.headers.push(("sec-websocket-version", "13".into()));
        return Ok(refused);
    }
    let accept = request
        .header("sec-websocket-key")
        .and_then(websocket::accept_key)
        .ok_or_else(|| invalid("Sec-WebSocket-Key is missing or malformed"))?;
    let params = Params(request.query.unwrap_or_default(), None);
    // The lexicon allows any integer. One below zero is before every event,
    // as zero is, and is taken as zero, as the reference implementation
    // replays from the start for it.
    let cursor = match params.optional("cursor")? {
        Some(text) => {
            let digits = text.strip_prefix('-').unwrap_or(&text);
            let ok = !digits.is_empty()
                && digits.len() <= 18
                && digits.bytes().all(|b| b.is_ascii_digit());
            Some(
                text.parse::<i64>()
                    .ok()
                    .filter(|_| ok)
                    .ok_or_else(|| invalid("cursor must be a whole number"))?
                    .max(0),
            )
        }
        None => None,
    };
    Ok(Response {
        status: 101,
        headers: vec![
            ("upgrade", "websocket".into()),
            ("connection", "Upgrade".into()),
            ("sec-websocket-accept", accept.into()),
        ],
        body: Body::Subscribe {
            cursor,
            forwarded_for: forwarded_for(request),
            user_agent: request.header("user-agent").map(str::to_owned),
        },
    })
}

/// Every `X-Forwarded-For` header of a request, joined into one, in which
/// each proxy on the way has put where the request came to it from.
pub(crate) fn forwarded_for(request: &Request<'_>) -> Option<String> {
    let all: Vec<&str> = request
        .headers()
        .filter(|(name, _)| name.eq_ignore_ascii_case("x-forwarded-for"))
        .map(|(_, value)| value)
        .collect();
    (!all.is_empty()).then(|| all.join(","))
}

/// The refusal of a method this server has not.
pub(crate) fn not_implemented() -> Failure {
    Failure::new(501, "MethodNotImplemented", "Method Not Implemented")
}

/// What a procedure needs, if `request` asks for one: what its body is,
/// which token it must carry, and what of its head is needed later.
pub(crate) fn procedure_call(
    request: &Request<'_>,
    credentials: &Credentials,
) -> Option<(Call, Takes, Needs)> {
    let nsid = request.path.strip_prefix("/xrpc/")?;
    if request.method != "POST" || proxy::preferences_elsewhere(request, credentials, nsid) {
        return None;
    }
    let (takes, needs) = procedure::procedure(nsid)?;
    Some((
        Call {
            nsid: nsid.to_owned(),
            credentials: credentials.clone(),
            content_type: request.header("content-type").map(str::to_owned),
        },
        takes,
        needs,
    ))
}

/// Checks a procedure's token, before its body is read. `app` takes the
/// store, and is called more than once: a service token's signature is
/// checked in between, with the store free.
pub(crate) fn authenticate_call<'a>(
    app: &dyn Fn() -> MutexGuard<'a, App>,
    call: &Call,
    needs: Needs,
) -> Result<Option<Auth>, Box<Response>> {
    auth::authenticate_for(app, call, needs).map_err(|failure| Box::new(failed(&failure)))
}

/// Checks a request for another service, and makes what it is sent with.
pub(crate) fn prepare_proxy(app: &App, call: &ProxyCall) -> Result<Prepared, Box<Response>> {
    proxy::prepare(app, call).map_err(|failure| Box::new(failed(&failure)))
}

/// Finds the service `named`, which this server does not know the address of, for the
/// account `who`: what its URLs begin with. The store has to be free.
pub(crate) fn find_service(
    office: crate::space::Office<'_>,
    who: &str,
    named: &str,
) -> Result<String, Box<Response>> {
    proxy::find(office, who, named).map_err(|failure| Box::new(failed(&failure)))
}

/// Adds the service token to a request for another service.
pub(crate) fn sign_proxy(app: &App, prepared: &mut Prepared) -> Result<(), Box<Response>> {
    proxy::sign(app, prepared).map_err(|failure| Box::new(failed(&failure)))
}

/// Answers a procedure whose body is JSON, read whole. `app` takes the store.
pub(crate) fn answer_procedure<'a>(
    app: impl FnOnce() -> MutexGuard<'a, App>,
    call: &Call,
    auth: Option<&Auth>,
    body: &[u8],
) -> Response {
    let (turn, mut read, app) = procedure::read_then(body, app);
    let response = procedure::answer_json(&app, call, auth, (&mut read, body.len()));
    // What was read goes after the store does: to let go of all its pieces
    // takes as long as to make them. Only then may the next be read.
    drop(app);
    drop(read);
    drop(turn);
    response
}

/// Answers one request that has no body to read: a query, a refusal, or
/// a procedure asked for the wrong way. Procedures with a body are answered
/// through `answer_procedure` once the body has been read. Requests for
/// another service are the listener's to pass on; here they are answered
/// as not implemented.
pub fn respond(app: &App, request: &Request<'_>) -> Response {
    let credentials = app.oauth.credentials(request);
    let (mut response, _) = respond_with(app, request, &credentials);
    if oauth::brings_proof(request) {
        app.oauth.mark(&mut response);
    }
    response
}

/// As [`respond`], for a caller that has looked at what the request says
/// about who sent it already, before it took the store. What comes with the answer is to be
/// kept until that has been sent.
pub(crate) fn respond_with(
    app: &App,
    request: &Request<'_>,
    credentials: &Credentials,
) -> (Response, Option<Turn>) {
    let mut turn = None;
    let answer = route(app, request, credentials, &mut turn);
    let mut response = answer.unwrap_or_else(|failure| failed(&failure));
    // An owner may read here what nobody else may, by public methods too, so
    // it goes by whether the request says who sent it.
    if !matches!(credentials, Credentials::None) {
        private(&mut response);
    }
    (response, turn)
}
