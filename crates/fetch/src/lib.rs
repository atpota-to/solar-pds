//! Requests the server makes of others: of relays, of the PLC directory, of the
//! servers and apps of other people, and of the AppView and its like for what is
//! passed on to them.
//!
//! HTTP/1.1, over a connection of its own for each request, with `Connection:
//! close`. Only what is passed on goes through [`Kept`], which keeps a few
//! connections for the next `GET` to the same place. TLS is
//! rustls with ring, and the roots it trusts are Mozilla's, compiled in, so
//! that nothing on the box has to be kept up to date for it to work: they
//! change when the program is rebuilt. Everything has a limit: the time to
//! connect, the time any read or write may wait, the size of the answer
//! and, for who sets one, the moment the whole of it must be over.
//!
//! [`request`], [`open`] and [`Kept::request`] go wherever they are told, for
//! addresses the owner gave. [`request_public`], [`request_for_spaces`] and
//! [`Kept::request_public`] are for one a stranger gave, and go only where
//! anyone could. No redirect is ever followed: one comes back as the answer.
//! [`txt`] reads TXT records, which the standard library cannot. What answers
//! say of this machine's clock is in [`clock`].

pub mod clock;
mod deadline;
mod dns;
mod kept;
mod public;
#[cfg(test)]
mod stand_in;

pub use deadline::{MAX_LOOKUPS, MAX_SPACE_LOOKUPS};
pub use dns::txt;
pub use kept::Kept;
pub use public::{request_for_spaces, request_public};

use deadline::{Lookup, Lookups, Pace, Timed, left, lookup_by};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The bounds a request is held to.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How long to wait for a connection, to each address the name gives.
    /// With a deadline they share the time left, and at most two IPv4 and
    /// two IPv6 addresses are tried.
    pub connect: Duration,
    /// How long any one read or write may wait.
    pub io: Duration,
    /// The largest answer taken, in bytes, head and body together.
    pub max_answer: usize,
    /// When all of it must be over: the lookup of the name, connecting, the
    /// handshake, sending, and the reading of the answer to its last byte.
    /// The waits above still hold within it. With none, a server that sends
    /// a byte just before each wait runs out is read for as long as it
    /// likes.
    ///
    /// Linux rounds a long wait on a socket up, by as much as an eighth, so
    /// a request can end that much of its last wait late. A body given as a
    /// reader is not hurried: the time its own reads take is the caller's.
    pub deadline: Option<Instant>,
    /// Whether the answer must come at a least pace. Its first byte must then
    /// come within `io` of the request having gone out, and each [`PACE`]
    /// bytes after that within `io` of those before. An answer that keeps
    /// coming may still take long if it is large, which a deadline would cut
    /// off, but one that comes a byte at a time is given up on. Whoever reads
    /// it a piece at a time has to keep up as well.
    pub paced: bool,
}

/// How much of an answer that has to come at a least pace must come within
/// each wait, in bytes. It is what the server asks of those who take answers
/// from it.
pub const PACE: usize = 64 * 1024;

impl Default for Limits {
    fn default() -> Self {
        Limits {
            connect: Duration::from_secs(10),
            io: Duration::from_secs(30),
            max_answer: 1024 * 1024,
            deadline: None,
            paced: false,
        }
    }
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The status code.
    pub status: u16,
    /// The headers, names in lowercase.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Answer {
    /// The value of the first header with this name, given in lowercase.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Why a request failed.
#[derive(Debug)]
pub enum Error {
    /// The URL is not one this can ask: `https://` or `http://`, a host,
    /// an optional port and a path.
    Url,
    /// The URL is not one a stranger may have this ask, or its name gave an
    /// address that is not public, and why. Nothing was connected to. Only
    /// [`request_public`] says this.
    NotPublic(&'static str),
    /// The name did not resolve, or no address it gave would connect, or the TLS
    /// handshake failed. Nothing of the request went out.
    Connect(io::Error),
    /// Reading or writing failed, TLS included, or took too long.
    Io(io::Error),
    /// The answer was not HTTP/1.1 this can read.
    Answer(&'static str),
    /// The answer was larger than allowed.
    TooLarge,
}

impl Error {
    /// Whether there is nobody there, for others no more than for this program: the
    /// name has no address, or every address it has refused the connection. With glibc, as
    /// in a build of one's own, a name counts as without an address too if its name servers
    /// fail for one kind of address and have none of the other: that library does not tell
    /// the two apart.
    pub fn is_nobody(&self) -> bool {
        use io::ErrorKind::{ConnectionRefused, NotFound};
        matches!(self, Error::Connect(e) if matches!(e.kind(), NotFound | ConnectionRefused))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // For a wait that ran out the system has words that tell nobody that.
        let late = |e: &io::Error| {
            matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
        };
        match self {
            Error::Url => f.write_str("not a URL that can be asked"),
            Error::NotPublic(why) => write!(f, "not a public address: {why}"),
            Error::Connect(e) if late(e) => f.write_str("connecting: no answer in time"),
            Error::Connect(e) => write!(f, "connecting: {e}"),
            Error::Io(e) if late(e) => f.write_str("no answer in time"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Answer(why) => write!(f, "the answer could not be read: {why}"),
            Error::TooLarge => f.write_str("the answer was too large"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// A URL taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target<'a> {
    tls: bool,
    host: &'a str,
    port: u16,
    path: &'a str,
}

fn target(url: &str) -> Option<Target<'_>> {
    let (tls, rest) = match url.split_once("://")? {
        ("https", rest) => (true, rest),
        ("http", rest) => (false, rest),
        _ => return None,
    };
    let (authority, path) = match rest.find('/') {
        Some(at) => (rest.get(..at)?, rest.get(at..)?),
        None => (rest, "/"),
    };
    // No user information, no IPv6 literal: neither is needed here.
    if authority.is_empty() || authority.contains(['@', '[', ']']) {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (authority, if tls { 443 } else { 80 }),
    };
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    if host.is_empty() || !host.chars().all(fine) {
        return None;
    }
    if path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return None;
    }
    Some(Target {
        tls,
        host,
        port,
        path,
    })
}

/// The TLS settings, made once: ring, TLS 1.3 only (rustls is built
/// without its `tls12` feature), Mozilla's roots.
fn tls_config() -> Result<Arc<ClientConfig>, Error> {
    static CONFIG: OnceLock<Option<Arc<ClientConfig>>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .ok()
                .map(|builder| {
                    Arc::new(builder.with_root_certificates(roots).with_no_client_auth())
                })
        })
        .clone()
        .ok_or(Error::Answer("no TLS settings could be made"))
}

/// Where a request may go, and how it finds its way there. There are three
/// in the program, [`ANYWHERE`] and the ones [`request_public`] and
/// [`request_for_spaces`] use. The parts are named here so that this crate's
/// own tests can stand in for them, and nothing outside the crate can.
struct Reach {
    /// Finds a name's addresses.
    lookup: Lookup,
    /// How many lookups are running for requests that have a deadline,
    /// those given up on included. Each has its own count, so that names
    /// strangers give, made to hang, cannot hold up the server's own
    /// requests.
    lookups: &'static Lookups,
    /// Which addresses may be connected to, or `None` for any.
    allowed: Option<fn(IpAddr) -> bool>,
    /// Which of this machine's addresses a connection there would come from.
    /// Asked only where not every address is allowed.
    own: fn(SocketAddr) -> Option<IpAddr>,
    /// The TLS settings, with the roots that are trusted.
    tls: fn() -> Result<Arc<ClientConfig>, Error>,
}

/// Wherever the caller says.
static ANYWHERE: Reach = Reach {
    lookup: system_lookup,
    lookups: {
        static LOOKUPS: Lookups = Lookups::up_to(MAX_LOOKUPS);
        &LOOKUPS
    },
    allowed: None,
    own: |_| None,
    tls: tls_config,
};

impl Reach {
    /// Whether it leads only where anyone could go.
    fn is_guarded(&self) -> bool {
        self.allowed.is_some()
    }
}

/// The addresses the system gives for a name.
fn system_lookup(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let found = (host, port).to_socket_addrs();
    let found = found.map(Iterator::collect).map_err(or_no_address);
    // There the library has no words for why.
    #[cfg(target_os = "espidf")]
    let found = found.map_err(|e| {
        if dns::has_no_address(host) {
            io::Error::new(io::ErrorKind::NotFound, "the name has no address")
        } else {
            e
        }
    });
    found
}

/// A failed lookup, of the kind `NotFound` if it is that the name has no address. The
/// standard library has one kind for that and for name servers that cannot say, so this
/// goes by what the C library calls it: the first two are glibc's words, the others musl's.
fn or_no_address(e: io::Error) -> io::Error {
    let said = e.to_string();
    let none = [
        "Name or service not known",
        "No address associated with hostname",
        "Name does not resolve",
        "Name has no usable address",
    ];
    if none.iter().any(|none| said.ends_with(none)) {
        io::Error::new(io::ErrorKind::NotFound, said)
    } else {
        e
    }
}

/// Finds the name's addresses, once, checks all of them if they are to be
/// checked, and connects to the first of them that answers.
fn connect(target: &Target<'_>, limits: &Limits, reach: &Reach) -> Result<Timed, Error> {
    let mut addresses = match limits.deadline {
        Some(deadline) => lookup_by(
            deadline,
            reach.lookup,
            reach.lookups,
            target.host,
            target.port,
        ),
        None => (reach.lookup)(target.host, target.port),
    }
    .map_err(Error::Connect)?;
    let all = addresses.len();
    if let Some(allowed) = reach.allowed {
        if !addresses.iter().all(|address| allowed(address.ip())) {
            return Err(Error::NotPublic("the name gives an address that is not"));
        }
        // These are left out and not refused, since a name can have a good
        // reason to be there: an app its owner keeps at home too, or one
        // that rents its machine where this server's is rented.
        let any = !addresses.is_empty();
        addresses.retain(|address| {
            !(reach.own)(*address).is_some_and(|own| public::next_door(own, address.ip()))
        });
        if any && addresses.is_empty() {
            return Err(Error::NotPublic("it is on this server's own network"));
        }
    }
    if limits.deadline.is_some() {
        // A few of each kind are enough, and leave each a fair share of the
        // time. Of each kind, because where IPv6 is there but leads
        // nowhere, all of a name's IPv6 addresses may come first.
        let (mut v4, mut v6) = (0, 0);
        addresses.retain(|address| {
            let tried = if address.is_ipv4() { &mut v4 } else { &mut v6 };
            *tried += 1;
            *tried <= 2
        });
    }
    // If some were left out, this stays what is said where all the others refuse, since
    // those may not: see `is_nobody`.
    let mut last = if addresses.len() == all {
        io::Error::new(io::ErrorKind::NotFound, "the name gave no address")
    } else {
        io::Error::other("refused, and not every address of the name was tried")
    };
    let mut untried = addresses.len() as u32;
    for address in addresses {
        let wait = match limits.deadline {
            Some(deadline) => {
                let share = left(deadline).map_err(Error::Connect)? / untried.max(1);
                share.max(Duration::from_millis(1)).min(limits.connect)
            }
            None => limits.connect,
        };
        untried = untried.saturating_sub(1);
        match TcpStream::connect_timeout(&address, wait) {
            Ok(stream) => {
                stream.set_read_timeout(Some(limits.io))?;
                stream.set_write_timeout(Some(limits.io))?;
                stream.set_nodelay(true)?;
                return Ok(Timed {
                    stream,
                    io: limits.io,
                    deadline: limits.deadline,
                    pace: None,
                    begun: false,
                });
            }
            // Refused is what is said only if all of them refuse: see `is_nobody`.
            Err(e)
                if e.kind() != io::ErrorKind::ConnectionRefused
                    || last.kind() == io::ErrorKind::NotFound =>
            {
                last = e;
            }
            Err(_) => {}
        }
    }
    Err(Error::Connect(last))
}

/// Text another server sent, made safe to show: at most `max` characters,
/// with those that [nobody sees](solarpds_syntax::is_unseen), or that a terminal could take
/// as commands, written as escapes.
pub fn printable(text: &[u8], max: usize) -> String {
    let mut out = String::new();
    for c in String::from_utf8_lossy(text).chars().take(max) {
        if solarpds_syntax::is_unseen(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// Makes one request and reads its answer whole, up to
/// [`Limits::max_answer`]. `headers` are added to `Host`, `Connection:
/// close` and, with a body, `Content-Length`.
pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
) -> Result<Answer, Error> {
    let target = target(url).ok_or(Error::Url)?;
    request_to(method, &target, headers, body, limits, &ANYWHERE)
}

/// [`request`], of a URL already taken apart, within `reach`.
fn request_to(
    method: &str,
    target: &Target<'_>,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
    reach: &Reach,
) -> Result<Answer, Error> {
    let mut sent = body;
    let length = body.len() as u64;
    let with_body = !body.is_empty() || method != "GET";
    let opened = open_to(
        method,
        target,
        headers,
        with_body.then_some((&mut sent as &mut dyn Read, length)),
        limits,
        reach,
    )?;
    Ok(opened.whole()?.0)
}

/// An answer whose body is read as it arrives.
pub struct Opened {
    /// The status code.
    pub status: u16,
    /// The headers, names in lowercase.
    pub headers: Vec<(String, String)>,
    /// The body, as it comes, up to [`Limits::max_answer`] bytes.
    pub body: BodyReader,
}

impl Opened {
    /// The value of the first header with this name, given in lowercase.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The answer with its body read to the end, and the reader that is done with it.
    fn whole(mut self) -> Result<(Answer, BodyReader), Error> {
        let mut body = Vec::new();
        if let Err(e) = self.body.read_to_end(&mut body) {
            return Err(self.body.failure.take().unwrap_or(Error::Io(e)));
        }
        let answer = Answer {
            status: self.status,
            headers: self.headers,
            body,
        };
        Ok((answer, self.body))
    }
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opened")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

/// Makes one request, sending `body`, if there is one, from a reader with
/// its length given, and returns the answer with its body still to read:
/// for a repo or a blob, which is taken in as it comes rather than held.
pub fn open(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<(&mut dyn Read, u64)>,
    limits: &Limits,
) -> Result<Opened, Error> {
    let target = target(url).ok_or(Error::Url)?;
    open_to(method, &target, headers, body, limits, &ANYWHERE)
}

/// [`open`], of a URL already taken apart, within `reach`.
fn open_to(
    method: &str,
    target: &Target<'_>,
    headers: &[(&str, &str)],
    body: Option<(&mut dyn Read, u64)>,
    limits: &Limits,
    reach: &Reach,
) -> Result<Opened, Error> {
    let length = body.as_ref().map(|(_, length)| *length);
    let request = request_head(method, target, headers, length, "connection: close\r\n")?;
    let mut input = dial(target, limits, reach)?;
    let head = ask(&mut *input, &request, body, target, limits, reach)?;
    head.opened(input, method == "HEAD", limits.max_answer)
}

/// The first lines of a request. `connection` is the line that says what is to become of
/// the connection, or nothing if it is to be kept, which HTTP/1.1 takes for granted.
fn request_head(
    method: &str,
    target: &Target<'_>,
    headers: &[(&str, &str)],
    length: Option<u64>,
    connection: &str,
) -> Result<Vec<u8>, Error> {
    let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && b != b':');
    let value = |s: &str| s.bytes().all(|b| b == b'\t' || (b' '..=b'~').contains(&b));
    if !token(method) || !headers.iter().all(|(n, v)| token(n) && value(v)) {
        return Err(Error::Url);
    }
    let mut head = Vec::with_capacity(256);
    let host = if target.port == if target.tls { 443 } else { 80 } {
        target.host.to_owned()
    } else {
        format!("{}:{}", target.host, target.port)
    };
    head.extend_from_slice(
        format!(
            "{method} {} HTTP/1.1\r\nhost: {host}\r\n{connection}user-agent: solarpds\r\n",
            target.path
        )
        .as_bytes(),
    );
    if let Some(length) = length {
        head.extend_from_slice(format!("content-length: {length}\r\n").as_bytes());
    }
    for (name, value) in headers {
        head.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    head.extend_from_slice(b"\r\n");
    Ok(head)
}

/// A new connection to the target, its handshake done.
fn dial(target: &Target<'_>, limits: &Limits, reach: &Reach) -> Result<Box<dyn ReadWrite>, Error> {
    let mut stream = connect(target, limits, reach)?;
    Ok(if target.tls {
        let name = ServerName::try_from(target.host.to_owned()).map_err(|_| Error::Url)?;
        let mut connection = ClientConnection::new((reach.tls)()?, name)
            .map_err(|e| Error::Io(io::Error::other(e)))?;
        // The handshake is finished before any of the request is written,
        // so that a failure in it is a failure to connect: nothing of the
        // request can have reached the other side, which a caller sending
        // something that must not be sent twice needs to know.
        while connection.is_handshaking() {
            connection
                .complete_io(&mut stream)
                .map_err(Error::Connect)?;
        }
        Box::new(StreamOwned::new(connection, stream))
    } else {
        Box::new(stream)
    })
}

/// Sends a request over a connection and reads the head of its answer.
fn ask(
    input: &mut dyn ReadWrite,
    request: &[u8],
    body: Option<(&mut dyn Read, u64)>,
    target: &Target<'_>,
    limits: &Limits,
    reach: &Reach,
) -> Result<Head, Error> {
    input.write_all(request)?;
    let mut cut = None;
    if let Some((reader, length)) = body {
        use io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
        // Exactly the length said, no more and no less.
        match io::copy(&mut reader.take(length), input) {
            Ok(sent) if sent == length => {}
            Ok(_) => {
                let short = "the body to send was shorter than its length";
                return Err(Error::Io(io::Error::new(UnexpectedEof, short)));
            }
            // Whoever takes no body of that length says so before all of it has come, and
            // hangs up.
            Err(e) if matches!(e.kind(), BrokenPipe | ConnectionReset) => cut = Some(e),
            Err(e) => return Err(Error::Io(e)),
        }
    }
    if cut.is_none() {
        input.flush()?;
    }
    if limits.paced {
        input.is_due();
    }
    let head = match (read_head(input, limits.max_answer), cut) {
        (answer, None) => answer?,
        (Ok(answer), Some(_)) if answer.status >= 400 => answer,
        // Nor can anybody have said yes to what was not sent.
        (_, Some(cut)) => return Err(Error::Io(cut)),
    };
    // Where any address will do, the owner has named the host. One that a stranger
    // named could say any time it liked, and so could whoever sits in between without
    // TLS. An answer out of a cache is as old as its `Age`.
    if target.tls && reach.allowed.is_none() {
        let header = |name| head.headers.iter().find(|(n, _)| n == name);
        if let (Some((_, date)), None) = (header("date"), header("age")) {
            clock::hear(target.host, date);
        }
    }
    Ok(head)
}

/// How an answer's body is delimited: not at all for `HEAD` and the
/// statuses that have none, then chunks, a length, or the connection's end.
fn framing(
    status: u16,
    headers: &[(String, String)],
    head_only: bool,
    max: usize,
) -> Result<Frame, Error> {
    if head_only || status == 204 || status == 304 {
        return Ok(Frame::Done);
    }
    if headers
        .iter()
        .any(|(n, v)| n == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"))
    {
        return Ok(Frame::Size);
    }
    match headers.iter().find(|(n, _)| n == "content-length") {
        Some((_, length)) => {
            let length: u64 = length
                .parse()
                .map_err(|_| Error::Answer("a malformed content-length"))?;
            if length > max as u64 {
                return Err(Error::TooLarge);
            }
            Ok(Frame::Length(length))
        }
        None => Ok(Frame::ToEnd),
    }
}

/// A connection, plain or over TLS, read from and written to.
trait ReadWrite: Read + Write + Send {
    /// The connection beneath. Only what stands in for one in a test has none.
    fn timed(&mut self) -> Option<&mut Timed>;

    /// The request has gone out: from now on the answer has a pace to keep.
    fn is_due(&mut self) {
        if let Some(timed) = self.timed() {
            timed.pace = Some(Pace::from_now(timed.io));
        }
    }

    /// That many bytes of the answer have come. They are counted here, where it
    /// is known what they are: what frames them, TLS or the chunks, can be a
    /// thousand times as long.
    fn came(&mut self, bytes: usize) {
        if let Some(timed) = self.timed() {
            timed.begun = true;
            if let Some(pace) = &mut timed.pace {
                pace.came(bytes, timed.io);
            }
        }
    }
}

impl ReadWrite for Timed {
    fn timed(&mut self) -> Option<&mut Timed> {
        Some(self)
    }
}

impl ReadWrite for StreamOwned<ClientConnection, Timed> {
    fn timed(&mut self) -> Option<&mut Timed> {
        Some(&mut self.sock)
    }
}

/// Stands in for a connection that has all of an answer at once.
#[cfg(test)]
impl ReadWrite for io::Cursor<Vec<u8>> {
    fn timed(&mut self) -> Option<&mut Timed> {
        None
    }
}

/// Where a body reader is in the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// This many bytes left.
    Length(u64),
    /// A chunk's size line comes next.
    Size,
    /// This many bytes of the chunk left, then its line end.
    Chunk(u64),
    /// To the end of the connection, which must be a clean one.
    ToEnd,
    /// The end.
    Done,
}

/// An answer's body, as it arrives: what came with the head first, then
/// the connection, chunks taken apart. Refused past [`Limits::max_answer`]
/// bytes. When a read fails, [`BodyReader::failure`] says why.
pub struct BodyReader {
    input: Box<dyn ReadWrite>,
    buf: Vec<u8>,
    framing: Frame,
    left: u64,
    failure: Option<Error>,
}

impl fmt::Debug for BodyReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyReader")
            .field("framing", &self.framing)
            .finish_non_exhaustive()
    }
}

impl BodyReader {
    /// Why the last read failed, if it did, taken: the answer was too
    /// large, or malformed, or the connection failed.
    pub fn failure(&mut self) -> Option<Error> {
        self.failure.take()
    }

    fn fail(&mut self, e: Error) -> io::Error {
        let out = match &e {
            Error::Io(io) => io::Error::new(io.kind(), io.to_string()),
            other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
        };
        self.failure = Some(e);
        out
    }

    /// More from the connection onto `buf`; `false` at its end.
    fn fill(&mut self) -> Result<bool, Error> {
        let mut piece = [0u8; 16 * 1024];
        let n = read_some(&mut self.input, &mut piece)?;
        self.buf
            .extend_from_slice(piece.get(..n).unwrap_or_default());
        Ok(n > 0)
    }

    /// Up to `limit` bytes of data into `out`, from `buf` first.
    fn data(&mut self, out: &mut [u8], limit: u64, at_end: &'static str) -> Result<usize, Error> {
        if self.buf.is_empty() && !self.fill()? {
            return if at_end.is_empty() {
                Ok(0)
            } else {
                Err(Error::Answer(at_end))
            };
        }
        let n = out
            .len()
            .min(self.buf.len())
            .min(usize::try_from(limit).unwrap_or(usize::MAX));
        if n as u64 > self.left {
            return Err(Error::TooLarge);
        }
        self.left -= n as u64;
        if let (Some(to), Some(from)) = (out.get_mut(..n), self.buf.get(..n)) {
            to.copy_from_slice(from);
        }
        self.buf.drain(..n);
        self.input.came(n);
        Ok(n)
    }

    /// A line of the chunked framing, without its end.
    fn line(&mut self) -> Result<Vec<u8>, Error> {
        loop {
            if let Some(at) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let line = self.buf.get(..at).unwrap_or_default().to_vec();
                self.buf.drain(..at + 2);
                return Ok(line);
            }
            if self.buf.len() > 1024 {
                return Err(Error::Answer("a chunk size line too long"));
            }
            if !self.fill()? {
                return Err(Error::Answer("the body ended short"));
            }
        }
    }

    fn step(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        loop {
            match self.framing {
                Frame::Done | Frame::Length(0) => {
                    self.framing = Frame::Done;
                    return Ok(0);
                }
                Frame::Length(left) => {
                    let n = self.data(out, left, "the body ended short")?;
                    self.framing = Frame::Length(left - n as u64);
                    return Ok(n);
                }
                Frame::ToEnd => {
                    let n = self.data(out, u64::MAX, "")?;
                    if n == 0 {
                        self.framing = Frame::Done;
                    }
                    return Ok(n);
                }
                Frame::Size => {
                    let line = self.line()?;
                    let line = std::str::from_utf8(&line)
                        .map_err(|_| Error::Answer("a malformed chunk size"))?;
                    let digits = line.split(';').next().unwrap_or_default().trim();
                    let size = u64::from_str_radix(digits, 16)
                        .map_err(|_| Error::Answer("a malformed chunk size"))?;
                    // Trailers are not wanted: the answer is whole.
                    self.framing = if size == 0 {
                        Frame::Done
                    } else {
                        Frame::Chunk(size)
                    };
                }
                Frame::Chunk(0) => {
                    if !self.line()?.is_empty() {
                        return Err(Error::Answer("a chunk without its line end"));
                    }
                    self.framing = Frame::Size;
                }
                Frame::Chunk(left) => {
                    let n = self.data(out, left, "the body ended short")?;
                    self.framing = Frame::Chunk(left - n as u64);
                    return Ok(n);
                }
            }
        }
    }
}

impl Read for BodyReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        self.step(out).map_err(|e| self.fail(e))
    }
}

/// An answer's head.
struct Head {
    /// Whether it says HTTP/1.1, after which a connection stays open if nothing else is
    /// said of it.
    current: bool,
    status: u16,
    /// Names in lowercase.
    headers: Vec<(String, String)>,
    /// What of the body came with it.
    rest: Vec<u8>,
}

impl Head {
    /// The answer, with the rest of its body to be read from `input`.
    fn opened(
        self,
        input: Box<dyn ReadWrite>,
        head_only: bool,
        max: usize,
    ) -> Result<Opened, Error> {
        let framing = framing(self.status, &self.headers, head_only, max)?;
        Ok(Opened {
            status: self.status,
            headers: self.headers,
            body: BodyReader {
                input,
                buf: self.rest,
                framing,
                left: max as u64,
                failure: None,
            },
        })
    }
}

/// The most an answer's heads may take, interim ones with it, whatever its
/// body may: a server that never ends its head is not read for long.
const MAX_HEAD: usize = 64 * 1024;

/// Reads an answer's head, past any interim answers, such as `100
/// Continue` or `103 Early Hints`, which RFC 9110 has a client read past.
/// Together they count towards the limit on the answer.
fn read_head(input: &mut dyn ReadWrite, max: usize) -> Result<Head, Error> {
    let max = max.min(MAX_HEAD);
    let mut buf = Vec::new();
    let mut piece = [0u8; 8192];
    let mut interim = 0usize;
    loop {
        // Where the blank line has not been found: only what comes after
        // it, and the three bytes before, are searched again.
        let mut searched = 0usize;
        let head_end = loop {
            let from = searched.saturating_sub(3);
            if let Some(at) = buf
                .get(from..)
                .and_then(|new| new.windows(4).position(|w| w == b"\r\n\r\n"))
            {
                break from + at + 4;
            }
            searched = buf.len();
            if interim + buf.len() > max {
                return Err(Error::TooLarge);
            }
            match read_some(input, &mut piece)? {
                0 => return Err(Error::Answer("the connection ended before the head did")),
                n => {
                    input.came(n);
                    buf.extend_from_slice(piece.get(..n).unwrap_or_default());
                }
            }
        };
        let mut slots = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Response::new(&mut slots);
        let head = buf.get(..head_end).unwrap_or_default();
        match parsed.parse(head) {
            Ok(httparse::Status::Complete(_)) => {}
            _ => return Err(Error::Answer("a malformed head")),
        }
        let current = parsed.version == Some(1);
        let status = parsed.code.ok_or(Error::Answer("no status"))?;
        if (100..200).contains(&status) && status != 101 {
            interim += head_end;
            buf.drain(..head_end);
            continue;
        }
        let mut headers = Vec::new();
        for header in parsed.headers.iter() {
            let value = std::str::from_utf8(header.value)
                .map_err(|_| Error::Answer("a header that is not text"))?;
            headers.push((header.name.to_ascii_lowercase(), value.trim().to_owned()));
        }
        let rest = buf.split_off(head_end);
        return Ok(Head {
            current,
            status,
            headers,
            rest,
        });
    }
}

fn read_some(input: &mut dyn Read, piece: &mut [u8]) -> Result<usize, Error> {
    loop {
        match input.read(piece) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Io(e)),
        }
    }
}

/// Reads a whole answer from `input`, as [`request`] does: for tests.
#[cfg(test)]
fn read_answer(raw: &[u8], head_only: bool, max: usize) -> Result<Answer, Error> {
    let mut input: Box<dyn ReadWrite> = Box::new(io::Cursor::new(raw.to_vec()));
    let head = read_head(&mut *input, max)?;
    Ok(head.opened(input, head_only, max)?.whole()?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that takes a connection and says nothing is told of in words, and
    /// the kind of the error is still what it was.
    #[test]
    fn a_wait_that_ran_out_is_said_in_words() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let limits = Limits {
            io: Duration::from_millis(50),
            ..Limits::default()
        };
        let url = format!("http://{}/", silent.local_addr().unwrap());
        let e = request("GET", &url, &[], &[], &limits).unwrap_err();
        assert_eq!(e.to_string(), "no answer in time");
        assert!(matches!(&e, Error::Io(e) if e.kind() == io::ErrorKind::WouldBlock));
        let e = Error::Connect(io::ErrorKind::TimedOut.into());
        assert_eq!(e.to_string(), "connecting: no answer in time");
        let e = Error::Io(io::Error::other("no TLS there"));
        assert_eq!(e.to_string(), "no TLS there");
    }

    /// What another server writes neither drives a terminal nor looks like something else.
    #[test]
    fn what_others_write_is_shown_as_it_is() {
        let said = "caf\u{e9} \u{1f33b} \u{1b}[2J\u{202e}ten.elpmaxe\u{2066}\u{200b}\u{feff}";
        let shown = "caf\u{e9} \u{1f33b} \\u{1b}[2J\\u{202e}ten.elpmaxe\\u{2066}\\u{200b}\\u{feff}";
        assert_eq!(printable(said.as_bytes(), 100), shown);
        assert_eq!(printable(said.as_bytes(), 4), "caf\u{e9}");
    }

    /// Nobody is there only where that is sure: not where the name servers cannot say,
    /// nor where one address refuses and another cannot be reached.
    #[test]
    fn nobody_is_told_from_what_failed() {
        let lookup = |said: &str| {
            let all = format!("failed to lookup address information: {said}");
            let e = or_no_address(io::Error::other(all.clone()));
            assert_eq!(e.to_string(), all);
            Error::Connect(e).is_nobody()
        };
        assert!(lookup("Name or service not known"));
        assert!(lookup("No address associated with hostname"));
        assert!(lookup("Name does not resolve"));
        assert!(lookup("Name has no usable address"));
        assert!(!lookup("Temporary failure in name resolution"));
        assert!(!lookup("Try again"));

        // Nothing listens at the one, and nobody has the other.
        const REFUSES: ([u8; 4], u16) = ([127, 0, 0, 1], 1);
        const UNREACHABLE: ([u8; 4], u16) = ([255; 4], 1);
        fn ask(lookup: Lookup) -> Error {
            let target = target("http://a.example.com/").unwrap();
            let reach = Reach { lookup, ..ANYWHERE };
            request_to("GET", &target, &[], &[], &Limits::default(), &reach).unwrap_err()
        }
        let none = ask(|_, _| Ok(vec![]));
        assert!(none.is_nobody(), "{none:?}");
        let refused = ask(|_, _| Ok(vec![REFUSES.into(); 2]));
        assert!(refused.is_nobody(), "{refused:?}");
        for e in [
            ask(|_, _| Ok(vec![REFUSES.into(), UNREACHABLE.into()])),
            ask(|_, _| Ok(vec![UNREACHABLE.into(), REFUSES.into()])),
            Error::Connect(io::ErrorKind::TimedOut.into()),
            Error::Connect(io::ErrorKind::InvalidData.into()),
            Error::Io(io::ErrorKind::ConnectionRefused.into()),
            Error::NotPublic("next door"),
        ] {
            assert!(!e.is_nobody(), "{e:?}");
        }

        // With a deadline two of a kind are tried, and nothing is known of a third.
        fn ask_soon(lookup: Lookup) -> Error {
            let target = target("http://a.example.com/").unwrap();
            let reach = Reach { lookup, ..ANYWHERE };
            let limits = Limits {
                deadline: Some(Instant::now() + Duration::from_secs(20)),
                ..Limits::default()
            };
            request_to("GET", &target, &[], &[], &limits, &reach).unwrap_err()
        }
        let both = ask_soon(|_, _| Ok(vec![REFUSES.into(); 2]));
        assert!(both.is_nobody(), "{both:?}");
        let two_of_three = ask_soon(|_, _| Ok(vec![REFUSES.into(); 3]));
        assert!(!two_of_three.is_nobody(), "{two_of_three:?}");
        assert_eq!(
            two_of_three.to_string(),
            "connecting: refused, and not every address of the name was tried"
        );
    }

    #[test]
    fn urls() {
        let t = target("https://bsky.network/xrpc/com.atproto.sync.requestCrawl");
        assert_eq!(
            t,
            Some(Target {
                tls: true,
                host: "bsky.network",
                port: 443,
                path: "/xrpc/com.atproto.sync.requestCrawl"
            })
        );
        assert_eq!(
            target("http://127.0.0.1:8080").map(|t| (t.port, t.path)),
            Some((8080, "/"))
        );
        for bad in [
            "ftp://x/",
            "https://",
            "https://a@b/",
            "https://[::1]/",
            "https://a b/",
            "https://a/b c",
            "https://a:x/",
            "noscheme",
        ] {
            assert_eq!(target(bad), None, "{bad}");
        }
    }

    #[test]
    fn answers() {
        let read = |raw: &[u8]| read_answer(raw, false, 1000);
        let a = read(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-A: b\r\n\r\nhelloEXTRA").unwrap();
        assert_eq!(
            (a.status, a.body.as_slice(), a.header("x-a")),
            (200, &b"hello"[..], Some("b"))
        );
        let a = read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6;x=y\r\n world\r\n0\r\n\r\n").unwrap();
        assert_eq!(a.body, b"hello world");
        let a = read(b"HTTP/1.1 200 OK\r\n\r\nto the end").unwrap();
        assert_eq!(a.body, b"to the end");
        let a = read(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap();
        assert!(a.body.is_empty());
        assert!(matches!(
            read(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhel"),
            Err(Error::Answer(_))
        ));
        assert!(matches!(
            read(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n"),
            Err(Error::TooLarge)
        ));
        assert!(matches!(
            read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"),
            Err(Error::Answer(_))
        ));
        assert!(matches!(read(b"garbage\r\n\r\n"), Err(Error::Answer(_))));
    }
}
