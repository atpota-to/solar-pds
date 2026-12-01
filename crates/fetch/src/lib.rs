//! Requests the server makes of others: a relay asked to read its firehose,
//! and, to come, the AppView and the PLC directory.
//!
//! One request a connection, HTTP/1.1, with `Connection: close`. TLS is
//! rustls with ring, and the roots it trusts are Mozilla's, compiled in, so
//! that nothing on the box has to be kept up to date for it to work: they
//! change when the program is rebuilt. Everything has a limit: the time to
//! connect, the time any read or write may wait, and the size of the answer.

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// The bounds a request is held to.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How long to wait for a connection, to each address the name gives.
    pub connect: Duration,
    /// How long any one read or write may wait.
    pub io: Duration,
    /// The largest answer taken, in bytes, head and body together.
    pub max_answer: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            connect: Duration::from_secs(10),
            io: Duration::from_secs(30),
            max_answer: 1024 * 1024,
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
    /// The name did not resolve, or no address it gave would connect.
    Connect(io::Error),
    /// Reading or writing failed, TLS included, or took too long.
    Io(io::Error),
    /// The answer was not HTTP/1.1 this can read.
    Answer(&'static str),
    /// The answer was larger than allowed.
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Url => f.write_str("not a URL that can be asked"),
            Error::Connect(e) => write!(f, "connecting: {e}"),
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

/// The TLS settings, made once: ring, TLS 1.2 or 1.3, Mozilla's roots.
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

fn connect(target: &Target<'_>, limits: &Limits) -> Result<TcpStream, Error> {
    let addresses = (target.host, target.port)
        .to_socket_addrs()
        .map_err(Error::Connect)?;
    let mut last = io::Error::new(io::ErrorKind::NotFound, "the name gave no address");
    for address in addresses {
        match TcpStream::connect_timeout(&address, limits.connect) {
            Ok(stream) => {
                stream.set_read_timeout(Some(limits.io))?;
                stream.set_write_timeout(Some(limits.io))?;
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Err(e) => last = e,
        }
    }
    Err(Error::Connect(last))
}

/// Makes one request and reads its answer whole. `headers` are added to
/// `Host`, `Connection: close` and, with a body, `Content-Length`.
pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
) -> Result<Answer, Error> {
    let target = target(url).ok_or(Error::Url)?;
    let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && b != b':');
    let value = |s: &str| s.bytes().all(|b| b == b'\t' || (b' '..=b'~').contains(&b));
    if !token(method) || !headers.iter().all(|(n, v)| token(n) && value(v)) {
        return Err(Error::Url);
    }
    let mut out = Vec::with_capacity(256 + body.len());
    let host = if target.port == if target.tls { 443 } else { 80 } {
        target.host.to_owned()
    } else {
        format!("{}:{}", target.host, target.port)
    };
    out.extend_from_slice(
        format!(
            "{method} {} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\nuser-agent: solarpds\r\n",
            target.path
        )
        .as_bytes(),
    );
    if !body.is_empty() || method != "GET" {
        out.extend_from_slice(format!("content-length: {}\r\n", body.len()).as_bytes());
    }
    for (name, value) in headers {
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);

    let stream = connect(&target, limits)?;
    let head_only = method == "HEAD";
    if target.tls {
        let name = ServerName::try_from(target.host.to_owned()).map_err(|_| Error::Url)?;
        let connection = ClientConnection::new(tls_config()?, name)
            .map_err(|e| Error::Io(io::Error::other(e)))?;
        let mut tls = StreamOwned::new(connection, stream);
        tls.write_all(&out)?;
        tls.flush()?;
        read_answer(&mut tls, head_only, limits.max_answer)
    } else {
        let mut stream = stream;
        stream.write_all(&out)?;
        read_answer(&mut stream, head_only, limits.max_answer)
    }
}

/// Reads an answer: the head, then the body by its length, in chunks, or to
/// the end of the connection.
fn read_answer(input: &mut dyn Read, head_only: bool, max: usize) -> Result<Answer, Error> {
    let mut buf = Vec::new();
    let mut piece = [0u8; 8192];
    // Interim answers, such as `100 Continue` or `103 Early Hints`, may come
    // before the answer, any number of them: RFC 9110 has a client read past
    // them. Together they count towards the limit on the answer.
    let mut interim = 0usize;
    let (status, headers, head_end) = loop {
        let head_end = loop {
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
            if interim + buf.len() > max {
                return Err(Error::TooLarge);
            }
            match read_some(input, &mut piece)? {
                0 => return Err(Error::Answer("the connection ended before the head did")),
                n => buf.extend_from_slice(piece.get(..n).unwrap_or_default()),
            }
        };
        let mut slots = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Response::new(&mut slots);
        let head = buf.get(..head_end).unwrap_or_default();
        match parsed.parse(head) {
            Ok(httparse::Status::Complete(_)) => {}
            _ => return Err(Error::Answer("a malformed head")),
        }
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
        break (status, headers, head_end);
    };
    let mut answer = Answer {
        status,
        headers,
        body: Vec::new(),
    };
    let mut rest = buf.split_off(head_end);
    if head_only || status == 204 || status == 304 || (100..200).contains(&status) {
        return Ok(answer);
    }
    let chunked = answer
        .header("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    if chunked {
        answer.body = read_chunked(input, rest, max)?;
    } else if let Some(length) = answer.header("content-length") {
        let length: usize = length
            .parse()
            .map_err(|_| Error::Answer("a malformed content-length"))?;
        if length > max {
            return Err(Error::TooLarge);
        }
        while rest.len() < length {
            match read_some(input, &mut piece)? {
                0 => return Err(Error::Answer("the body ended short")),
                n => rest.extend_from_slice(piece.get(..n).unwrap_or_default()),
            }
        }
        rest.truncate(length);
        answer.body = rest;
    } else {
        // Delimited by the end of the connection: only a clean end counts.
        loop {
            match read_some(input, &mut piece)? {
                0 => break,
                n => rest.extend_from_slice(piece.get(..n).unwrap_or_default()),
            }
            if rest.len() > max {
                return Err(Error::TooLarge);
            }
        }
        answer.body = rest;
    }
    Ok(answer)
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

/// Reads a chunked body, given what has already arrived after the head.
fn read_chunked(input: &mut dyn Read, mut buf: Vec<u8>, max: usize) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    let mut piece = [0u8; 8192];
    let mut fill = |buf: &mut Vec<u8>| -> Result<(), Error> {
        match read_some(input, &mut piece)? {
            0 => Err(Error::Answer("the body ended short")),
            n => {
                buf.extend_from_slice(piece.get(..n).unwrap_or_default());
                Ok(())
            }
        }
    };
    loop {
        // The size line.
        let line_end = loop {
            if let Some(at) = buf.windows(2).position(|w| w == b"\r\n") {
                break at;
            }
            if buf.len() > 1024 {
                return Err(Error::Answer("a chunk size line too long"));
            }
            fill(&mut buf)?;
        };
        let line = std::str::from_utf8(buf.get(..line_end).unwrap_or_default())
            .map_err(|_| Error::Answer("a malformed chunk size"))?;
        let digits = line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(digits, 16)
            .map_err(|_| Error::Answer("a malformed chunk size"))?;
        buf.drain(..line_end + 2);
        if size == 0 {
            // Trailers are not wanted; the answer is whole.
            return Ok(body);
        }
        if body.len().saturating_add(size) > max {
            return Err(Error::TooLarge);
        }
        while buf.len() < size + 2 {
            fill(&mut buf)?;
        }
        body.extend_from_slice(buf.get(..size).unwrap_or_default());
        if buf.get(size..size + 2) != Some(b"\r\n") {
            return Err(Error::Answer("a chunk without its line end"));
        }
        buf.drain(..size + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let read = |raw: &[u8]| read_answer(&mut &raw[..], false, 1000);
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
