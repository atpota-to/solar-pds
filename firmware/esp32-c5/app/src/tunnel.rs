//! The board's end of the tunnel. The board makes one connection over TLS to a program of its
//! owner's at Cloudflare, `deploy/tunnel`, and keeps it. What is asked at the server's public name
//! comes back through it, each request as a stream of its own (`frames.rs`), and goes to the server
//! at an address that only this board can reach. So no port has to be open to the outside.
//!
//! What a request says is for the server to read: here it is bytes. None of them is ever sent to
//! the server twice, so if the connection is lost, whoever asked has to ask again.
//!
//! One thread does all of it, and nothing that comes in may end it.

use crate::frames::{Broken, Came, Message, Messages, READERS, REQUESTS, Streams, TEXT, WINDOW};
use crate::poll::{Wait, poll};
use ring::rand::{SystemRandom, generate};
use rustls::client::Resumption;
use rustls::pki_types::ServerName;
use rustls::{CipherSuite, ClientConfig, ClientConnection, RootCertStore};
use std::fmt;
use std::io::{BufRead, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often the far end is asked whether it is there, and for how long it may say nothing. It waits
/// for 75 seconds itself.
const PING: Duration = Duration::from_secs(25);
const SILENCE: Duration = Duration::from_secs(60);
/// How long it has to answer in a network that was just joined: the connection may be from the one
/// before, and nobody would say so.
const HURRY: Duration = Duration::from_secs(5);
/// How long one address is tried, and then how long the connection may take to be made.
const CONNECT: Duration = Duration::from_secs(10);
const OPENING: Duration = Duration::from_secs(20);
/// How long the server has to take a connection.
const NEAR: Duration = Duration::from_secs(1);
/// How long the radio stays awake after something went through.
const AWAKE: Duration = Duration::from_secs(2);
/// How long it waits at most before it looks whether the board is in another network.
const LOOK: Duration = Duration::from_secs(5);
/// How often the time is asked.
const TIME: Duration = Duration::from_secs(6 * 60 * 60);
/// The longest wait until it is tried again. If a person has to do something, always as long.
const MINUTE: Duration = Duration::from_secs(60);
/// The most that TLS holds of what is to be sent.
const HOLDS: usize = 32 * 1024;
/// The shortest key that is used: the far end takes no other.
pub const SHORTEST_KEY: usize = 32;

/// Where the tunnel goes.
pub struct Far {
    /// The name and port that are dialled.
    pub name: String,
    pub port: u16,
    /// What both ends know.
    pub key: String,
    /// Where the server is.
    pub server: SocketAddr,
}

/// How it is with the tunnel, for whoever looks at the board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    /// The settings want none.
    #[default]
    None,
    /// The server can be reached by its name.
    Open,
    /// It cannot, for this reason. If that does not pass by itself it `lasts`.
    Shut { why: &'static str, lasts: bool },
}

/// Before it was tried for the first time.
pub const DIALLING: Way = Way::Shut {
    why: DIALS,
    lasts: false,
};

const DIALS: &str = "dialling";

/// What the tunnel needs of a board.
pub trait Ground {
    /// The network that it is in: another number each time one was joined. Nothing if it is in none.
    fn network(&self) -> Option<u32>;
    /// Whether the radio is to stay awake between two packets.
    fn stay_awake(&self, yes: bool);
    fn way(&self, is: Way);
    /// The far end has said what time it is, in milliseconds since 1970.
    fn time(&self, now: u64);
    /// The far end has not answered for so long in this network. This is said after each try, and
    /// not if it has refused, or was there and was lost a moment ago.
    fn out_of_reach(&self, network: u32, since: Duration);
}

/// Why there is no connection any more, or none was made.
#[derive(Debug, PartialEq)]
enum Over {
    /// Something that can pass, and how to say it on a small screen.
    Lost(&'static str, String),
    /// The same, but it has answered, with this.
    Odd(String),
    /// The far end does not keep to what was agreed.
    Broken(&'static str),
    /// A person has to do something.
    Refused(&'static str),
    /// Another board came with the same key, and has the name now.
    Replaced,
    /// It still has it.
    Taken,
}

const TAKEN: &str = "another board has the name. If you have only one, change the key";

/// All that the screen can say of it, which has to fit there.
#[cfg(test)]
pub const WORDS: [&str; 15] = [
    TAKEN,
    "dialling",
    "the tunnel was cut",
    "the tunnel is out of step",
    "the tunnel does not answer",
    "no way to the tunnel",
    "the tunnel refuses",
    "the tunnel's name is not found",
    "the tunnel's name cannot be one",
    "the tunnel's key is refused",
    "the tunnel's key was changed",
    "the tunnel has no key at Cloudflare",
    "there is no tunnel at that name",
    "too many requests came today",
    "no tunnel: its key is too short",
];

impl Over {
    /// What to say of it on the screen.
    fn why(&self) -> &'static str {
        match self {
            Over::Lost(why, _) | Over::Refused(why) => why,
            Over::Odd(_) => "the tunnel refuses",
            Over::Broken(_) => "the tunnel is out of step",
            Over::Replaced | Over::Taken => TAKEN,
        }
    }
}

impl fmt::Display for Over {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Over::Lost(why, what) if !what.is_empty() => write!(f, "{why}: {what}"),
            Over::Broken(what) => write!(f, "{}: {what}", self.why()),
            Over::Odd(what) => write!(f, "{}: {what}", self.why()),
            other => f.write_str(other.why()),
        }
    }
}

impl From<Broken> for Over {
    fn from(Broken(what): Broken) -> Over {
        Over::Broken(what)
    }
}

fn lost(error: impl fmt::Display) -> Over {
    Over::Lost("the tunnel was cut", error.to_string())
}

/// Random bytes. The chip always has some; if it had none, zeros would be as good to mask with.
fn random<const N: usize>() -> [u8; N]
where
    [u8; N]: ring::rand::RandomlyConstructable,
{
    generate(&SystemRandom::new()).map_or([0; N], |some| some.expose())
}

/// Keeps the tunnel open for as long as the board runs.
pub fn for_ever(far: &Far, ground: &impl Ground) -> Result<(), String> {
    let settings = Arc::new(settings()?);
    let mut waits = Waits::new();
    loop {
        // Until the board is in a network there is nothing to try, and the screen says that.
        let Some(network) = ground.network() else {
            waits.reached = Instant::now();
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        ground.way(waits.way());
        println!("the tunnel: dialling {}", far.name);
        let mut opened = None;
        let over = match open(far, settings.clone(), waits.yields) {
            Ok((session, time)) => {
                println!("the tunnel: {} is there", far.name);
                opened = Some(Instant::now());
                ground.way(Way::Open);
                if let Some(time) = time {
                    ground.time(time);
                }
                let over = session.run(ground, network);
                ground.stay_awake(false);
                over
            }
            Err(over) => over,
        };
        let wait = waits.after(&over, opened.map(|opened| opened.elapsed()), random());
        let mut said = waits.way();
        ground.way(said);
        println!("the tunnel: {over}. Again in {:.1} s", wait.as_secs_f32());
        ground.out_of_reach(network, waits.reached.elapsed());
        let until = Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            // In another network it can be another matter.
            if ground.network().is_some_and(|now| now != network) {
                waits.again();
                waits.reached = Instant::now();
                break;
            }
            std::thread::sleep(left.min(Duration::from_secs(1)));
            // It may have been long enough by now to be worth saying.
            if waits.way() != said {
                said = waits.way();
                ground.way(said);
            }
        }
    }
}

/// When to try again, and what to say until then.
struct Waits {
    next: Duration,
    /// Whether another board keeps the name if it has it. That is for one that was replaced: or two
    /// boards would go on throwing each other out.
    yields: bool,
    why: Option<&'static str>,
    lasts: bool,
    /// Since when there is no tunnel.
    shut: Instant,
    /// When the far end was there last, whatever it said.
    reached: Instant,
}

impl Waits {
    fn new() -> Waits {
        Waits {
            next: Duration::from_secs(1),
            yields: false,
            why: None,
            lasts: false,
            shut: Instant::now(),
            reached: Instant::now(),
        }
    }

    fn again(&mut self) {
        self.next = Duration::from_secs(1);
    }

    /// How it is while there is none.
    fn way(&self) -> Way {
        Way::Shut {
            why: self.why.unwrap_or(DIALS),
            lasts: self.lasts || self.shut.elapsed() >= MINUTE,
        }
    }

    /// How long to wait after this, if there was a tunnel for so long.
    fn after(&mut self, over: &Over, opened: Option<Duration>, chance: [u8; 2]) -> Duration {
        if let Some(opened) = opened {
            (self.yields, self.shut) = (false, Instant::now());
            if opened >= MINUTE {
                self.again();
            }
        }
        let passes = matches!(over, Over::Lost(..) | Over::Odd(_) | Over::Broken(_));
        if opened.is_some() || !matches!(over, Over::Lost(..)) {
            self.reached = Instant::now();
        }
        (self.why, self.lasts) = (Some(over.why()), !passes);
        self.yields |= *over == Over::Replaced;
        let wait = match over {
            Over::Replaced | Over::Taken => MINUTE,
            // A key that is refused as well: it may be on its way to all the places of the far end.
            _ => {
                let now = self.next;
                self.next = (now * 2).min(MINUTE);
                now
            }
        };
        // Half of it up to one and a half, so that not all boards come back at once.
        wait / 2 + wait * u32::from(u16::from_le_bytes(chance)) / 65_536
    }
}

/// The settings of TLS: as the crate `fetch` has them, with the cipher first that is the fastest
/// without hardware for it.
fn settings() -> Result<ClientConfig, String> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut ring = rustls::crypto::ring::default_provider();
    ring.cipher_suites
        .sort_by_key(|one| one.suite() != CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
    let mut settings = ClientConfig::builder_with_provider(Arc::new(ring))
        .with_safe_default_protocol_versions()
        .map_err(|error| format!("no TLS for the tunnel: {error}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    settings.alpn_protocols = vec![b"http/1.1".to_vec()];
    // It is seldom done anew, and what this would keep takes memory.
    settings.resumption = Resumption::disabled();
    Ok(settings)
}

/// The connection to the far end.
struct Link {
    tls: ClientConnection,
    tcp: TcpStream,
    /// When something came last.
    heard: Instant,
}

impl Link {
    /// Sends what TLS holds, as far as the network takes it now.
    fn send(&mut self) -> Result<(), Over> {
        while self.tls.wants_write() {
            match self.tls.write_tls(&mut self.tcp) {
                Ok(0) => return Err(lost("it takes nothing")),
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(lost(error)),
            }
        }
        Ok(())
    }

    /// Takes what has come, up to where there is something to read in it. All there was before has
    /// to have been read.
    fn receive(&mut self) -> Result<(), Over> {
        loop {
            match self.tls.read_tls(&mut self.tcp) {
                Ok(0) => return Err(lost("the far end has hung up")),
                Ok(_) => {
                    self.heard = Instant::now();
                    let state = self.tls.process_new_packets();
                    if state.map_err(lost)?.plaintext_bytes_to_read() > 0 {
                        return Ok(());
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(lost(error)),
            }
        }
    }

    /// Gives TLS something to send, which has nothing else then.
    fn write(&mut self, some: &[u8]) -> Result<(), Over> {
        match self.tls.writer().write(some) {
            Ok(count) if count == some.len() => Ok(()),
            // The rest would be missing, and nobody would know.
            Ok(_) => Err(lost("TLS has not taken all")),
            Err(error) => Err(lost(error)),
        }
    }

    /// What has come and was not read yet: nothing if all was.
    fn some(tls: &mut ClientConnection) -> Result<&[u8], Over> {
        match tls.reader().into_first_chunk() {
            Ok([]) => Err(lost("the far end has closed")),
            Ok(some) => Ok(some),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(&[]),
            Err(error) => Err(lost(error)),
        }
    }

    /// The next byte, if it comes until then.
    fn byte(&mut self, until: Instant) -> Result<u8, Over> {
        loop {
            self.send()?;
            if let [byte, ..] = Link::some(&mut self.tls)? {
                let byte = *byte;
                self.tls.reader().consume(1);
                return Ok(byte);
            }
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return Err(Over::Lost("the tunnel does not answer", String::new()));
            };
            let mut one = [Wait::new(&self.tcp, true, self.tls.wants_write())];
            poll(&mut one, left).map_err(lost)?;
            if one[0].reads() {
                self.receive()?;
            }
        }
    }
}

/// Makes a connection to the far end, and says what time it is there.
fn open(
    far: &Far,
    settings: Arc<ClientConfig>,
    yields: bool,
) -> Result<(Session, Option<u64>), Over> {
    let name = ServerName::try_from(far.name.clone())
        .map_err(|_| Over::Refused("the tunnel's name cannot be one"))?;
    let tcp = connect(far)?;
    let until = Instant::now() + OPENING;
    let mut tls = ClientConnection::new(settings, name).map_err(lost)?;
    tls.set_buffer_limit(Some(HOLDS));
    let heard = Instant::now();
    let mut link = Link { tls, tcp, heard };
    let nonce = nonce();
    let Far { name, key, .. } = far;
    let yields = if yields { "x-tunnel-yield: 1\r\n" } else { "" };
    let asks = format!(
        "GET /.tunnel/1 HTTP/1.1\r\nHost: {name}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {nonce}\r\nAuthorization: Bearer {key}\r\n\
         User-Agent: solarpds\r\nx-tunnel-streams: {REQUESTS}\r\nx-tunnel-readers: {READERS}\r\n\
         x-tunnel-window: {WINDOW}\r\n{yields}\r\n"
    );
    link.write(asks.as_bytes())?;
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() == HOLDS {
            return Err(lost("its answer is too long"));
        }
        head.push(link.byte(until)?);
    }
    let head = String::from_utf8_lossy(&head);
    let status = head.split(' ').nth(1).unwrap_or_default();
    if status != "101" {
        let length = number(&head, "content-length").unwrap_or_default();
        let mut said = Vec::new();
        // What it says is short, and the status is enough if it does not come.
        while said.len() < length.min(1000) as usize
            && let Ok(byte) = link.byte(until)
        {
            said.push(byte);
        }
        return Err(refusal(status, &String::from_utf8_lossy(&said)));
    }
    let accepts = header(&head, "sec-websocket-accept");
    if accepts.is_none() || accepts != solarpds_http::websocket::accept_key(&nonce).as_deref() {
        return Err(lost("whoever answers does not know WebSockets"));
    }
    // None was asked for, and with one the messages could come packed.
    if header(&head, "sec-websocket-extensions").is_some() {
        return Err(lost("whoever answers wants an extension"));
    }
    let window = number(&head, "x-tunnel-window").and_then(|window| u32::try_from(window).ok());
    let window = window.ok_or_else(|| lost("whoever answers is no tunnel"))?;
    let session = Session {
        link,
        server: far.server,
        messages: Messages::new(),
        streams: Streams::new(window.min(1 << 30), random),
        out: Vec::new(),
        is_behind: false,
        moved: None,
    };
    Ok((session, number(&head, "x-tunnel-time")))
}

fn connect(far: &Far) -> Result<TcpStream, Over> {
    let found = (&*far.name, far.port).to_socket_addrs();
    let found =
        found.map_err(|error| Over::Lost("the tunnel's name is not found", error.to_string()));
    let mut last = Over::Lost("the tunnel's name is not found", String::new());
    // A few: each that leads nowhere takes its time.
    for address in found?.take(4) {
        let made = TcpStream::connect_timeout(&address, CONNECT)
            .and_then(|tcp| tcp.set_nodelay(true).map(|()| tcp))
            .and_then(|tcp| tcp.set_nonblocking(true).map(|()| tcp));
        match made {
            Ok(tcp) => return Ok(tcp),
            Err(error) => {
                last = Over::Lost("no way to the tunnel", format!("{address}: {error}"));
            }
        }
    }
    Err(last)
}

/// Sixteen random bytes in base64, as a WebSocket begins with.
fn nonce() -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let letter = |byte: u8| char::from(LETTERS[usize::from(byte & 63)]);
    // 21 letters have all of them but the last two bits, which are zero with this end.
    let most = random::<32>().into_iter().take(21).map(letter);
    most.chain("A==".chars()).collect()
}

/// What an answer says under this name, which is in small letters.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (is, value) = line.split_once(':')?;
        is.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

fn number(head: &str, name: &str) -> Option<u64> {
    header(head, name)?.parse().ok()
}

/// What it means that the far end answers with this status, and says this.
fn refusal(status: &str, said: &str) -> Over {
    match status {
        "403" if said.contains("\"WrongKey\"") => Over::Refused("the tunnel's key is refused"),
        "503" if said.contains("\"NoKey\"") => Over::Refused("the tunnel has no key at Cloudflare"),
        "409" => Over::Taken,
        "404" => Over::Refused("there is no tunnel at that name"),
        "429" => Over::Refused("too many requests came today"),
        _ => {
            let said = solarpds_fetch::printable(said.as_bytes(), 200);
            Over::Odd(format!("{status} {said}"))
        }
    }
}

/// A tunnel that is open.
struct Session {
    link: Link,
    server: SocketAddr,
    messages: Messages,
    streams: Streams<TcpStream>,
    /// A message on its way to TLS.
    out: Vec<u8>,
    /// Whether something that came was left until there is less to send.
    is_behind: bool,
    /// When something went through last.
    moved: Option<Instant>,
}

impl Session {
    fn run(mut self, ground: &impl Ground, mut network: u32) -> Over {
        let over = match self.go_on(ground, &mut network) {
            Ok(never) => match never {},
            Err(over) => over,
        };
        // If it can still be told: one end closes, and the other says that it has understood.
        let is_broken = matches!(over, Over::Broken(_));
        self.streams.close(if is_broken { 1002 } else { 1000 });
        let last = self.streams.owed();
        if !self.link.tls.wants_write() && self.link.write(&last).is_ok() {
            self.link.tls.send_close_notify();
            let _ = self.link.send();
        }
        over
    }

    fn go_on(
        &mut self,
        ground: &impl Ground,
        network: &mut u32,
    ) -> Result<std::convert::Infallible, Over> {
        let (mut pinged, mut asked) = (Instant::now(), Instant::now());
        // Since when an answer is waited for that has to come soon.
        let mut hurries: Option<Instant> = None;
        let mut is_awake = false;
        loop {
            self.take_in(ground)?;
            self.streams.pass_on(|to, some| match to.write(some) {
                Ok(count) => Some(count),
                Err(error) => is_early(&error).then_some(0),
            });
            self.send_out()?;

            let now = Instant::now();
            let since = |then: Instant| now.saturating_duration_since(then);
            if since(self.link.heard) >= SILENCE {
                return Err(lost("nothing was heard of the far end for a minute"));
            }
            if let Some(joined) = ground.network().filter(|now| now != network) {
                *network = joined;
                hurries = Some(now);
                pinged = now;
                self.streams.say(TEXT, b"ping");
            }
            if hurries.is_some_and(|then| self.link.heard > then) {
                hurries = None;
            }
            if hurries.is_some_and(|then| since(then) >= HURRY) {
                return Err(lost("the board is in another network"));
            }
            if since(pinged) >= PING {
                pinged = now;
                self.streams.say(TEXT, b"ping");
            }
            if since(asked) >= TIME {
                asked = now;
                self.streams.say(TEXT, b"time");
            }
            self.moved = self.moved.filter(|then| since(*then) < AWAKE);
            if self.moved.is_some() != is_awake {
                is_awake = !is_awake;
                ground.stay_awake(is_awake);
            }
            let next = [
                Some(pinged + PING),
                Some(self.link.heard + SILENCE),
                hurries.map(|then| then + HURRY),
                self.moved.map(|then| then + AWAKE),
            ];
            let next = next.into_iter().flatten().min().unwrap_or(now);
            self.wait(next.saturating_duration_since(now).min(LOOK))?;
        }
    }

    /// Does what the far end asks for, in all that has come. That never waits for a stream: there is
    /// room for what it may send.
    fn take_in(&mut self, ground: &impl Ground) -> Result<(), Over> {
        loop {
            self.is_behind = self.streams.is_full();
            if self.is_behind {
                return Ok(());
            }
            let some = Link::some(&mut self.link.tls)?;
            if some.is_empty() {
                return Ok(());
            }
            let mut rest = some;
            match self.messages.next(&mut rest)? {
                Some(Message::Binary(message)) => {
                    self.moved = Some(Instant::now());
                    let server = self.server;
                    self.streams.take(message, || reach(server))?;
                }
                Some(Message::Text(said)) => {
                    let said = std::str::from_utf8(said).ok();
                    let time = said.and_then(|said| said.strip_prefix("time ")?.parse().ok());
                    if let Some(time) = time {
                        ground.time(time);
                    }
                }
                Some(Message::Ping(said)) => self.streams.answer_ping(said),
                Some(Message::Close(code)) => {
                    return Err(match code {
                        Some(4001) => Over::Replaced,
                        Some(4003) => Over::Refused("the tunnel's key was changed"),
                        code => lost(format_args!("the far end closes ({code:?})")),
                    });
                }
                Some(Message::Pong) | None => {}
            }
            let used = some.len() - rest.len();
            self.link.tls.reader().consume(used);
        }
    }

    /// Sends what there is, one message after the other, and the next only once TLS has nothing more
    /// of the one before: so what is owed never waits long. Not without end, as something can have
    /// come.
    fn send_out(&mut self) -> Result<(), Over> {
        for _ in 0..8 {
            self.link.send()?;
            if self.link.tls.wants_write() {
                break;
            }
            let mut out = self.streams.owed();
            if out.is_empty() {
                out = std::mem::take(&mut self.out);
                out.clear();
                let sends = self
                    .streams
                    .send(&mut out, |from, place| match from.read(place) {
                        Ok(0) => Came::End,
                        Ok(count) => Came::Some(count),
                        Err(error) if is_early(&error) => Came::Nothing,
                        Err(_) => Came::Cut,
                    });
                if sends {
                    self.moved = Some(Instant::now());
                }
            }
            if !out.is_empty() {
                self.link.write(&out)?;
                self.out = out;
            } else if !self.streams.is_owing() {
                break;
            }
        }
        Ok(())
    }

    /// Waits until there is something to do, for this long at most.
    fn wait(&mut self, mut most: Duration) -> Result<(), Over> {
        // While TLS has something to send nothing is taken from the server, but it is noticed who has
        // something: whoever is not noticed has no turn, and the others can go on for minutes.
        let sends = self.link.tls.wants_write();
        let can_go_on = !sends && (self.streams.has_news() || self.streams.is_owing());
        if can_go_on || (self.is_behind && !self.streams.is_full()) {
            most = Duration::ZERO;
        }
        let reads = !self.is_behind;
        let mut all = Vec::with_capacity(1 + self.streams.len());
        if reads || sends {
            all.push(Wait::new(&self.link.tcp, reads, sends));
        }
        let first = all.len();
        let wants = |one: &crate::frames::Stream<TcpStream>| {
            let reads = !one.has_news && one.has_room();
            (reads, one.has_more())
        };
        for one in self.streams.iter_mut() {
            let (reads, writes) = wants(one);
            if reads || writes {
                all.push(Wait::new(&one.to, reads, writes));
            }
        }
        poll(&mut all, most).map_err(lost)?;
        let (link, streams) = all.split_at(first);
        let mut came = streams.iter();
        for one in self.streams.iter_mut() {
            let (reads, writes) = wants(one);
            if reads || writes {
                one.has_news |= came.next().is_some_and(Wait::reads);
            }
        }
        if link.iter().any(Wait::reads) {
            self.link.receive()?;
        }
        Ok(())
    }
}

/// Whether it can be done later.
fn is_early(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

/// Makes a connection to the server.
fn reach(server: SocketAddr) -> Option<TcpStream> {
    let made = TcpStream::connect_timeout(&server, NEAR)
        .and_then(|tcp| tcp.set_nodelay(true).map(|()| tcp))
        .and_then(|tcp| tcp.set_nonblocking(true).map(|()| tcp));
    made.inspect_err(|error| println!("the tunnel: the server: {error}"))
        .ok()
}

/// What time it is, in seconds since 1970, for a board that no time server answers: many networks
/// let nothing out but what a browser asks for. TLS needs the time first, so this comes without it,
/// and is right only as far as the network is honest. It is taken from nobody but who sends whoever
/// asks on to the same name with TLS, as the far end does. A page to sign in to a network does not.
pub fn time_at(name: &str) -> Result<u64, String> {
    let limits = solarpds_fetch::Limits {
        deadline: Some(Instant::now() + CONNECT),
        ..Default::default()
    };
    let answer = solarpds_fetch::request("HEAD", &format!("http://{name}/"), &[], &[], &limits)
        .map_err(|error| error.to_string())?;
    let goes_on = answer.header("location").is_some_and(|to| {
        let to = to
            .strip_prefix("https://")
            .and_then(|to| to.strip_prefix(name));
        to.is_some_and(|rest| rest.starts_with('/'))
    });
    if !matches!(answer.status, 301 | 308) || !goes_on {
        return Err(format!(
            "its answer, {}, is not the far end's",
            answer.status
        ));
    }
    let date = answer.header("date").and_then(seconds);
    date.ok_or_else(|| "its answer has no date".to_owned())
}

/// The seconds since 1970 of a time as HTTP writes it: `Fri, 25 Dec 2026 18:30:00 GMT`.
fn seconds(date: &str) -> Option<u64> {
    let [_, day, month, year, time, "GMT"] = date.split(' ').collect::<Vec<_>>()[..] else {
        return None;
    };
    let number = |text: &str, most: u64| {
        let is_one = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        text.parse().ok().filter(|n: &u64| is_one && *n <= most)
    };
    let [hour, minute, second] = time.split(':').collect::<Vec<_>>()[..] else {
        return None;
    };
    let clock = number(hour, 23)? * 3600 + number(minute, 59)? * 60 + number(second, 60)?;
    let at = "MarAprMayJunJulAugSepOctNovDecJanFeb".find(month)?;
    let month = (month.len() == 3 && at % 3 == 0).then_some(at as u64 / 3)?;
    // Counted in years that begin in March, so that a leap day is the last of its year.
    let year = number(year, 9999)?.checked_sub(u64::from(month > 9))?;
    let days = number(day, 31)?.checked_sub(1)? + (153 * month + 2) / 5;
    let days = days + year * 365 + year / 4 - year / 100 + year / 400;
    // From 1 March of the year 0 to 1 January 1970.
    Some(days.checked_sub(719_468)? * 86_400 + clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_as_many_seconds() {
        for (date, is) in [
            ("Thu, 01 Jan 1970 00:00:00 GMT", Some(0)),
            ("Tue, 29 Dec 2026 00:00:00 GMT", Some(1_798_502_400)),
            ("Fri, 25 Dec 2026 18:30:05 GMT", Some(1_798_223_405)),
            ("Tue, 29 Feb 2028 23:59:59 GMT", Some(1_835_481_599)),
            ("Wed, 01 Mar 2028 00:00:00 GMT", Some(1_835_481_600)),
            ("Wed, 31 Dec 1969 23:59:59 GMT", None),
            ("Sun, 06 Nov 1994 08:49:37 UTC", None),
            ("Sun, 06 nov 1994 08:49:37 GMT", None),
            ("Sun, 06 ovD 1994 08:49:37 GMT", None),
            ("Sun, 06  1994 08:49:37 GMT", None),
            ("Sun, 00 Nov 1994 08:49:37 GMT", None),
            ("Sun, 06 Nov 99999999999999999999 08:49:37 GMT", None),
            ("Sun, +6 Nov 1994 08:49:37 GMT", None),
            ("Sun, 06 Jan 0 08:49:37 GMT", None),
            ("Sunday, 06-Nov-94 08:49:37 GMT", None),
            ("", None),
        ] {
            assert_eq!(seconds(date), is, "{date}");
        }
    }

    #[test]
    fn an_answer_is_read() {
        let head =
            "HTTP/1.1 101 x\r\nX-Tunnel-Window: 65536 \r\nno header\r\nx-tunnel-time:-1\r\n\r\n";
        assert_eq!(number(head, "x-tunnel-window"), Some(65_536));
        assert_eq!(number(head, "x-tunnel-time"), None);
        assert_eq!(header(head, "http/1.1 101 x"), None);
        let refused = |status, said| refusal(status, said);
        let key = r#"{"error":"WrongKey","message":"That is not the key"}"#;
        assert!(matches!(refused("403", key), Over::Refused(_)));
        // Somebody else on the way can say that too, and that can pass.
        assert!(matches!(refused("403", "<html>"), Over::Odd(_)));
        assert!(matches!(
            refused("503", "{\"error\":\"NoKey\"}"),
            Over::Refused(_)
        ));
        assert!(matches!(refused("503", ""), Over::Odd(_)));
        assert_eq!(refused("409", ""), Over::Taken);
        let noise = refused("200", "a\u{1b}[2J").to_string();
        assert_eq!(noise, "the tunnel refuses: 200 a\\u{1b}[2J");
    }

    #[test]
    fn a_nonce_is_sixteen_bytes() {
        for _ in 0..100 {
            assert!(solarpds_http::websocket::accept_key(&nonce()).is_some());
        }
        assert_ne!(nonce(), nonce());
    }

    #[test]
    fn it_waits_longer_each_time_and_a_minute_at_most() {
        let second = Duration::from_secs(1);
        let mut waits = Waits::new();
        let cut = lost("a test");
        let middle = [0, 0x80];
        for seconds in [1, 2, 4, 8, 16, 32, 60, 60] {
            assert_eq!(waits.after(&cut, None, middle), second * seconds);
        }
        assert_eq!(waits.after(&cut, None, [0, 0]), second * 30);
        assert!(waits.after(&cut, None, [0xff, 0xff]) < second * 90);
        // One that was open for a moment only is no better than none.
        assert_eq!(waits.after(&cut, Some(second * 59), middle), MINUTE);
        assert_eq!(waits.after(&cut, Some(MINUTE), middle), second);
        assert_eq!(waits.after(&cut, None, middle), second * 2);
        assert!(!waits.yields);
        assert_eq!(waits.after(&Over::Replaced, Some(second), middle), MINUTE);
        // From then on it leaves the name to who has it, until it is let in.
        for over in [&Over::Taken, &cut, &Over::Refused("a test"), &Over::Taken] {
            waits.after(over, None, middle);
            assert!(waits.yields);
        }
        assert_eq!(
            waits.way(),
            Way::Shut {
                why: TAKEN,
                lasts: true
            }
        );
        waits.after(&cut, Some(second), middle);
        assert!(!waits.yields);
        let Way::Shut { lasts: false, .. } = waits.way() else {
            panic!("it may pass");
        };
        // A key that is refused is said at once, and tried again like all else.
        let changed = Over::Refused("another key");
        assert_eq!(waits.after(&changed, Some(MINUTE), middle), second);
        let (why, lasts) = ("another key", true);
        assert_eq!(waits.way(), Way::Shut { why, lasts });
        assert_eq!(waits.after(&changed, None, middle), second * 2);
    }
}
