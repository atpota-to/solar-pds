//! The rest of the internet, as each of the three servers sees it by a
//! stand-in of its own: the other servers, the directory of DIDs, the app that
//! manages spaces, the apps people sign in to, and those who keep copies.
//!
//! What goes from whom to whom can be held up here: a server that cannot be
//! reached, two that do not see each other, an answer that is lost on its way
//! back, an app that hangs.

use super::{APP, NoAnswer, SERVERS, host};
use crate::mover::Directory;
use crate::space_support::oauth::Reply;
use serde_json::{Value, json};
use solarpds_fetch::{Limits as FetchLimits, request};
use solarpds_repo::plc;
use solarpds_server::{Ask, MAX_TOLD, Outside, Told, Trouble, Wanted};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a server is waited for.
const PATIENCE: Duration = Duration::from_secs(30);

// ── The side of a server ──

/// The one address a server asks everything of, as in the example
/// `oauth-standin`.
pub struct StandIn(pub String);

impl StandIn {
    fn read(&self, what: &str, most: usize) -> Result<Vec<u8>, Trouble> {
        let limits = FetchLimits {
            max_answer: most + 16 * 1024,
            ..FetchLimits::default()
        };
        let answer = request("GET", &format!("{}/{what}", self.0), &[], &[], &limits)
            .map_err(|e| Trouble::Unreachable(e.to_string()))?;
        match answer.status {
            200 if answer.body.len() > most => Err(Trouble::Unfit("it is too large")),
            200 => Ok(answer.body),
            status => Err(Trouble::Status(status)),
        }
    }
}

impl Outside for StandIn {
    fn get(&self, url: &str, wanted: Wanted, _: Instant) -> Result<Vec<u8>, Trouble> {
        self.read(&format!("get?{url}"), wanted.most())
    }

    fn texts(&self, name: &str, _: Instant) -> Result<Vec<String>, Trouble> {
        let all = self.read(&format!("txt?{name}"), 4096)?;
        let all = String::from_utf8_lossy(&all);
        Ok(all.lines().map(str::to_owned).collect())
    }

    fn ask(&self, ask: &Ask<'_>, until: Instant) -> Result<Told, Trouble> {
        let limits = FetchLimits {
            max_answer: MAX_TOLD + 16 * 1024,
            deadline: Some(until),
            ..FetchLimits::default()
        };
        let mut headers = vec![("accept", "application/json")];
        if !ask.json.is_empty() {
            headers.push(("content-type", "application/json"));
        }
        if let Some(authorization) = ask.authorization {
            headers.push(("authorization", authorization));
        }
        headers.extend_from_slice(ask.headers);
        let url = format!("{}/ask?{}", self.0, ask.url);
        let answer = request(ask.method, &url, &headers, ask.json, &limits)
            .map_err(|e| Trouble::Unreachable(e.to_string()))?;
        Ok(Told {
            status: answer.status,
            retry_after: answer
                .header("retry-after")
                .and_then(|v| v.trim().parse().ok()),
            body: answer.body,
        })
    }
}

// ── The other side ──

/// What is the matter with somebody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    /// Nothing.
    Well,
    /// Nobody is there.
    Down,
    /// It takes a request and says nothing, until whoever asked is told that
    /// the connection is gone.
    Hangs,
    /// It answers with this status and nothing else.
    Says(u16),
}

/// Something one who keeps copies was told.
#[derive(Debug, Clone)]
pub struct Notice {
    /// The secret it came with.
    pub token: String,
    /// The space.
    pub space: String,
    /// What it says.
    pub update: Value,
    /// When it came, by the test's clock.
    pub at: u64,
}

/// One who keeps copies, as others reach them.
#[derive(Debug)]
pub struct Endpoint {
    /// What they have been told and have not looked at.
    pub notices: Vec<Notice>,
    /// The secrets they know, and the space each is for.
    pub tokens: BTreeMap<String, String>,
    pub mood: Mood,
}

/// A request a server had sent for it.
#[derive(Debug, Clone)]
pub struct Sent {
    /// Which server.
    pub by: usize,
    pub method: String,
    /// `get`, `txt` or `ask`.
    pub how: String,
    pub url: String,
    pub body: Value,
    /// What came back, or nothing if it was lost.
    pub status: Option<u16>,
    /// What the body of that calls the error.
    pub error: String,
    pub at: u64,
}

/// How everything stands.
pub struct State {
    servers: [Option<SocketAddr>; SERVERS],
    stand_ins: [Option<SocketAddr>; SERVERS],
    /// Which servers cannot be reached by anybody, nor reach anybody.
    pub cut_off: BTreeSet<usize>,
    /// Which pairs do not see each other, the first asking the second.
    pub apart: BTreeSet<(usize, usize)>,
    /// How many answers of each server to others are still to be lost.
    pub lose: [u32; SERVERS],
    /// How many milliseconds a request may take to get somewhere, and its
    /// answer to get back: each takes less, some much less than others.
    pub slow: u64,
    /// What the proxies in front of the servers answer for one that does not
    /// run, or 0 if there are none.
    pub front: u16,
    /// How it goes with the directory.
    pub directory: Mood,
    /// How it goes with the app that manages spaces.
    pub app: Mood,
    /// How it goes with the strangers who asked to be told of what happens in
    /// a space, for whom anything at a name that begins with `ear` stands. They
    /// can always be asked whether they did.
    pub ears: Mood,
    /// What the app says of whom in a space: whether they may read and write.
    pub says: BTreeMap<(String, String), (bool, bool)>,
    /// Those who keep copies.
    pub readers: Vec<Endpoint>,
    documents: BTreeMap<String, String>,
    /// Everything that was sent.
    pub sent: Vec<Sent>,
    /// When there was something last.
    last: Instant,
}

/// The rest of the internet.
pub struct Net {
    state: Mutex<State>,
    going: AtomicUsize,
    /// How many have been on their way slowly.
    sent: AtomicUsize,
    plc: Directory,
}

/// A request, taken apart.
struct Asked {
    method: String,
    how: String,
    url: String,
    /// The lines of its headers, but for those of the connection.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// Reads until the end of a head; gives the head and what came after it.
fn head(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut got = Vec::new();
    let mut piece = [0u8; 65536];
    loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = got.split_off(at + 4);
            return Some((String::from_utf8(got).ok()?, rest));
        }
        let n = stream.read(&mut piece).ok().filter(|n| *n != 0)?;
        got.extend_from_slice(&piece[..n]);
    }
}

/// The headers of a head, their names in lower case.
fn lines(head: &str) -> Vec<(String, String)> {
    head.lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect()
}

/// Reads the rest of a body with a length.
fn rest(
    stream: &mut TcpStream,
    headers: &[(String, String)],
    mut body: Vec<u8>,
) -> Option<Vec<u8>> {
    let length = headers.iter().find(|(name, _)| name == "content-length");
    let length = length.map_or(0, |(_, n)| n.parse().unwrap());
    let mut piece = [0u8; 65536];
    while body.len() < length {
        let n = stream.read(&mut piece).ok().filter(|n| *n != 0)?;
        body.extend_from_slice(&piece[..n]);
    }
    Some(body)
}

impl Asked {
    fn read(stream: &mut TcpStream) -> Option<Asked> {
        let (head, body) = head(stream)?;
        let mut headers = lines(&head);
        let body = rest(stream, &headers, body)?;
        let of_connection = ["host", "connection", "content-length", "user-agent"];
        headers.retain(|(name, _)| !of_connection.contains(&name.as_str()));
        let mut words = head.split(' ');
        let method = words.next()?.to_owned();
        let (how, url) = words.next()?.trim_start_matches('/').split_once('?')?;
        Some(Asked {
            method,
            how: how.into(),
            url: url.into(),
            headers,
            body,
        })
    }
}

/// An answer with this status and body.
fn said(status: u16, body: impl Into<Vec<u8>>) -> Reply {
    Reply {
        status,
        headers: Vec::new(),
        body: body.into(),
    }
}

impl Net {
    pub fn new(plc: Directory) -> Arc<Net> {
        let readers = (0..SERVERS).map(|_| Endpoint {
            notices: Vec::new(),
            tokens: BTreeMap::new(),
            mood: Mood::Well,
        });
        let net = Arc::new(Net {
            state: Mutex::new(State {
                servers: [None; SERVERS],
                stand_ins: [None; SERVERS],
                cut_off: BTreeSet::new(),
                apart: BTreeSet::new(),
                lose: [0; SERVERS],
                slow: 0,
                front: 0,
                directory: Mood::Well,
                app: Mood::Well,
                ears: Mood::Well,
                says: BTreeMap::new(),
                readers: readers.collect(),
                documents: BTreeMap::new(),
                sent: Vec::new(),
                last: Instant::now(),
            }),
            going: AtomicUsize::new(0),
            sent: AtomicUsize::new(0),
            plc,
        });
        for by in 0..SERVERS {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            net.state().stand_ins[by] = Some(listener.local_addr().unwrap());
            let net = Arc::downgrade(&net);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let (Some(net), Ok(stream)) = (net.upgrade(), stream) else {
                        return;
                    };
                    std::thread::spawn(move || net.serve(by, stream));
                }
            });
        }
        net
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Where a server asks everything.
    pub fn stand_in(&self, n: usize) -> String {
        format!("http://{}", self.state().stand_ins[n].unwrap())
    }

    /// Says where a server is, if it is anywhere.
    pub fn put_server(&self, n: usize, at: Option<SocketAddr>) {
        self.state().servers[n] = at;
    }

    /// Puts a document at a URL.
    pub fn put_document(&self, at: &str, body: String) {
        self.state().documents.insert(at.into(), body);
    }

    /// Whether nobody has asked anything for so long.
    pub fn quiet_for(&self, time: Duration) -> bool {
        self.going.load(Ordering::SeqCst) == 0 && self.state().last.elapsed() >= time
    }

    /// Notes that something goes on.
    pub fn stir(&self) {
        self.state().last = Instant::now();
    }

    /// Answers one request of a server.
    fn serve(&self, by: usize, mut stream: TcpStream) {
        self.going.fetch_add(1, Ordering::SeqCst);
        self.stir();
        if let Some(asked) = Asked::read(&mut stream) {
            self.dawdle();
            let answer = self.answer(by, &asked);
            self.dawdle();
            let sent = Sent {
                by,
                method: asked.method,
                how: asked.how,
                url: asked.url,
                body: serde_json::from_slice(&asked.body).unwrap_or(Value::Null),
                status: answer.as_ref().map(|reply| reply.status),
                error: answer
                    .as_ref()
                    .map_or(String::new(), |reply| reply.error().1),
                at: super::now(),
            };
            self.state().sent.push(sent);
            if let Some(reply) = answer {
                let mut head = format!("HTTP/1.1 {} X\r\n", reply.status);
                for (name, value) in &reply.headers {
                    if name == "retry-after" {
                        head += &format!("{name}: {value}\r\n");
                    }
                }
                head += &format!(
                    "content-length: {}\r\nconnection: close\r\n\r\n",
                    reply.body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&reply.body);
            }
        }
        drop(stream);
        self.stir();
        self.going.fetch_sub(1, Ordering::SeqCst);
    }

    /// Lets a request or an answer be on its way for a while.
    fn dawdle(&self) {
        let slow = self.state().slow;
        if slow > 0 {
            let n = self.sent.fetch_add(1, Ordering::SeqCst) as u64;
            let luck = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
            std::thread::sleep(Duration::from_millis(luck % slow));
        }
    }

    /// What somebody in this mood answers, if it is not what they would.
    fn mood(mood: Mood) -> Result<(), Option<Reply>> {
        match mood {
            Mood::Well => Ok(()),
            Mood::Down => Err(None),
            Mood::Hangs => {
                std::thread::sleep(Duration::from_millis(150));
                Err(None)
            }
            Mood::Says(status) => Err(Some(said(status, "no"))),
        }
    }

    /// What comes back for one request of a server's, or nothing if there is
    /// nobody there.
    fn answer(&self, by: usize, asked: &Asked) -> Option<Reply> {
        let rest = asked.url.strip_prefix("https://")?;
        let name = rest.split(['/', '?']).next()?;
        if self.state().cut_off.contains(&by) {
            return None;
        }
        if name == "plc.directory" {
            let mood = self.state().directory;
            if let Err(instead) = Net::mood(mood) {
                return instead;
            }
            return Some(self.document(rest.strip_prefix("plc.directory/")?));
        }
        if name == "app.test" {
            let mood = self.state().app;
            if let Err(instead) = Net::mood(mood) {
                return instead;
            }
            return Some(self.app(&rest[name.len()..]));
        }
        if let Some(n) = (0..SERVERS).find(|n| host(*n) == name) {
            {
                let state = self.state();
                if state.cut_off.contains(&n) || state.apart.contains(&(by, n)) {
                    return None;
                }
            }
            let mut headers = String::new();
            for (name, value) in &asked.headers {
                headers += &format!("{name}: {value}\r\n");
            }
            let path = &rest[name.len()..];
            let reply = self.forward(n, by, &asked.method, path, &headers, &asked.body);
            let mut state = self.state();
            if state.lose[n] > 0 {
                state.lose[n] -= 1;
                return None;
            }
            if reply.is_err() && state.servers[n].is_none() && state.front > 0 {
                return Some(said(state.front, "<html>it is not here</html>"));
            }
            return reply.ok();
        }
        if let Some(n) = (0..SERVERS).find(|n| format!("reader{n}.test") == name) {
            let mood = self.state().readers[n].mood;
            if let Err(instead) = Net::mood(mood) {
                return instead;
            }
            return Some(self.told(n, &rest[name.len()..], &asked.body));
        }
        // A server that takes its time over everything and then says nothing.
        if name.starts_with("tar") {
            std::thread::sleep(Duration::from_millis(250));
            return None;
        }
        if name.starts_with("ear") {
            if asked.url.ends_with("confirmRegistration") {
                let body: Value = serde_json::from_slice(&asked.body).ok()?;
                let answer = json!({"challenge": body["challenge"]});
                return Some(said(200, answer.to_string()));
            }
            let mood = self.state().ears;
            return Net::mood(mood).map_or_else(|instead| instead, |()| Some(said(200, "{}")));
        }
        let there = self.state().documents.get(&asked.url).cloned();
        Some(there.map_or(said(404, "nothing"), |body| said(200, body)))
    }

    /// Someone's document, as the directory has it.
    fn document(&self, did: &str) -> Reply {
        if self.plc.log(did).is_empty() {
            return said(404, "not registered");
        }
        let mut bytes = Vec::new();
        assert!(plc::document(did, &self.plc.state(did)).encode(&mut bytes));
        let mut out = Vec::new();
        solarpds_drisl::to_json(&bytes, &mut out).unwrap();
        said(200, out)
    }

    /// What the app says that manages spaces.
    fn app(&self, path: &str) -> Reply {
        if path == "/.well-known/did.json" {
            let did = APP.split('#').next().unwrap();
            let document = json!({
                "id": did,
                "service": [{
                    "id": "#access", "type": "Access", "serviceEndpoint": "https://app.test",
                }],
            });
            return said(200, document.to_string());
        }
        let (method, query) = path.split_once('?').unwrap();
        assert_eq!(method, "/xrpc/com.atproto.managedspace.checkAccess");
        let field = |name: &str| {
            let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
            let found = pairs.find(|(n, _)| *n == name);
            found.map(|(_, value)| value.replace("%3A", ":").replace("%2F", "/"))
        };
        let key = (field("space").unwrap(), field("repo").unwrap_or_default());
        let (read, write) = self.state().says.get(&key).copied().unwrap_or_default();
        said(200, json!({"read": read, "write": write}).to_string())
    }

    /// Takes what somebody who keeps copies is told.
    fn told(&self, n: usize, path: &str, body: &[u8]) -> Reply {
        let body: Value = serde_json::from_slice(body).unwrap();
        let text = |name: &str| body[name].as_str().unwrap().to_owned();
        let mut state = self.state();
        let reader = &mut state.readers[n];
        let known = reader.tokens.get(&text("token")) == Some(&text("space"));
        match path {
            _ if !known => said(400, json!({"error": "UnknownToken"}).to_string()),
            "/xrpc/com.atproto.space.confirmRegistration" => {
                said(200, json!({"challenge": text("challenge")}).to_string())
            }
            "/xrpc/com.atproto.space.notifySpaceUpdate" => {
                reader.notices.push(Notice {
                    token: text("token"),
                    space: text("space"),
                    update: body["update"].clone(),
                    at: super::now(),
                });
                said(200, "{}")
            }
            other => panic!("{other}"),
        }
    }

    /// Passes a request on to a server.
    fn forward(
        &self,
        n: usize,
        network: usize,
        method: &str,
        path: &str,
        headers: &str,
        body: &[u8],
    ) -> Result<Reply, NoAnswer> {
        let address = self.state().servers[n];
        let lost = |why: &dyn std::fmt::Display| NoAnswer(format!("{}: {why}", host(n)));
        let address = address.ok_or_else(|| lost(&"it does not run"))?;
        let mut stream = TcpStream::connect(address).map_err(|e| lost(&e))?;
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let start = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nX-Forwarded-For: 198.18.{network}.1\r\n\
             {headers}Connection: close\r\nContent-Length: {}\r\n\r\n",
            host(n),
            body.len()
        );
        stream.write_all(start.as_bytes()).map_err(|e| lost(&e))?;
        stream.write_all(body).map_err(|e| lost(&e))?;
        let (head, body) = head(&mut stream).ok_or_else(|| lost(&"no answer"))?;
        let headers = lines(&head);
        let status = head[9..12].parse().unwrap();
        let chunked = headers
            .iter()
            .any(|(name, value)| name == "transfer-encoding" && value == "chunked");
        let body = if chunked {
            let mut all = body;
            stream.read_to_end(&mut all).map_err(|e| lost(&e))?;
            unchunked(&all).ok_or_else(|| lost(&"a body that was cut short"))?
        } else {
            rest(&mut stream, &headers, body).ok_or_else(|| lost(&"half an answer"))?
        };
        Ok(Reply {
            status,
            headers,
            body,
        })
    }

    /// Asks a server something from this network, which is nobody's server.
    pub fn ask_server(
        &self,
        n: usize,
        network: usize,
        method: &str,
        path: &str,
        headers: &str,
        body: &[u8],
    ) -> Result<Reply, NoAnswer> {
        if self.state().cut_off.contains(&n) {
            return Err(NoAnswer(format!("{} is cut off", host(n))));
        }
        self.going.fetch_add(1, Ordering::SeqCst);
        let reply = self.forward(n, network, method, path, headers, body);
        self.stir();
        self.going.fetch_sub(1, Ordering::SeqCst);
        reply
    }
}

/// The body in a chunked one, if it is whole.
fn unchunked(mut all: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = all.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&all[..end]).ok()?, 16).ok()?;
        all = &all[end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(all.get(..size)?);
        all = all.get(size + 2..)?;
    }
}
