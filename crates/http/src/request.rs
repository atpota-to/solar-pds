//! Reading the head of a request: its first line and its headers.

use core::fmt;

/// The most header lines a request may have.
pub const MAX_HEADERS: usize = 64;

/// Why a request was refused. Each maps to the status to answer with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestError {
    /// The head does not end within the size allowed.
    HeadTooLarge,
    /// More header lines than [`MAX_HEADERS`].
    TooManyHeaders,
    /// Not the syntax of an HTTP/1 request.
    Syntax,
    /// A line that ends in something other than a carriage return and a
    /// line feed, or one of those two on its own.
    LineEnding,
    /// The target is not a path on this server.
    Target,
    /// A version other than HTTP/1.0 or HTTP/1.1.
    Version,
    /// HTTP/1.1 without exactly one `Host`.
    Host,
    /// A `Content-Length` that is not one plain number, or more than one.
    ContentLength,
    /// More than one statement of where the body ends.
    Framing,
    /// A transfer encoding other than `chunked`.
    TransferEncoding,
}

impl RequestError {
    /// The HTTP status that tells the client what was wrong.
    pub fn status(self) -> u16 {
        match self {
            RequestError::HeadTooLarge | RequestError::TooManyHeaders => 431,
            RequestError::Version => 505,
            RequestError::TransferEncoding => 501,
            _ => 400,
        }
    }
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RequestError::HeadTooLarge => "the request's headers are too large",
            RequestError::TooManyHeaders => "the request has too many headers",
            RequestError::Syntax => "the request is not valid HTTP",
            RequestError::LineEnding => "a line in the request does not end in CR LF",
            RequestError::Target => "the request's target is not a path",
            RequestError::Version => "the request is not HTTP/1.0 or HTTP/1.1",
            RequestError::Host => "the request needs exactly one Host header",
            RequestError::ContentLength => "the request's Content-Length is not one plain number",
            RequestError::Framing => "the request says in two ways where its body ends",
            RequestError::TransferEncoding => "the only transfer encoding accepted is chunked",
        })
    }
}

impl core::error::Error for RequestError {}

/// How the body that follows the head is delimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// There is none.
    None,
    /// This many bytes.
    Length(u64),
    /// Chunks, each with its own length, ended by an empty one.
    Chunked,
}

/// The head of one request. Everything in it borrows from the bytes it was
/// read from.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The method, as sent: `GET`, `POST` and so on. Methods are
    /// case-sensitive.
    pub method: &'a str,
    /// The path, up to but not including any `?`. Not decoded.
    pub path: &'a str,
    /// What follows the `?`, if there is one. Not decoded.
    pub query: Option<&'a str>,
    /// Whether the request is HTTP/1.1. If not it is HTTP/1.0.
    pub http11: bool,
    /// Whether the connection may carry another request after this one. An
    /// HTTP/1.0 connection never does.
    pub keep_alive: bool,
    /// How the body is delimited.
    pub body: Body,
    /// Whether the client is waiting for `100 Continue` before sending the
    /// body. Never for HTTP/1.0, where the header is ignored.
    pub expect_continue: bool,
    headers: [(&'a str, &'a str); MAX_HEADERS],
    header_count: usize,
}

impl<'a> Request<'a> {
    /// The headers in the order they were sent, with white space around the
    /// values removed.
    pub fn headers(&self) -> impl Iterator<Item = (&'a str, &'a str)> + '_ {
        self.headers.iter().take(self.header_count).copied()
    }

    /// The value of the first header with this name. Names are compared
    /// without regard to case.
    pub fn header(&self, name: &str) -> Option<&'a str> {
        self.headers()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    /// The values of every header with this name, in order and with a comma
    /// between, as a list spread over several lines is to be read. `None`
    /// if there is none.
    pub fn header_joined(&self, name: &str) -> Option<alloc::string::String> {
        let mut lines = self
            .headers()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value);
        let mut all = alloc::string::String::from(lines.next()?);
        for line in lines {
            all.push_str(", ");
            all.push_str(line);
        }
        Some(all)
    }

    /// Whether a body follows the head.
    pub fn has_body(&self) -> bool {
        !matches!(self.body, Body::None | Body::Length(0))
    }
}

/// Whether any of the comma-separated words in `value` is `word`.
fn has_token(value: &str, word: &str) -> bool {
    value
        .split(',')
        .any(|part| part.trim_matches([' ', '\t']).eq_ignore_ascii_case(word))
}

/// Looks for the end of a request's head in `buf`.
fn head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|at| at + 4)
}

/// Reads the head of a request from the front of `buf`.
///
/// Returns `Ok(None)` if the head has not all arrived yet: read more and
/// call again with everything received so far. Otherwise returns the request
/// and how many bytes its head took. What follows those bytes is the body,
/// if there is one, and then the next request.
///
/// A head longer than `max_head` bytes is refused, whether or not all of it
/// has arrived.
pub fn parse(buf: &[u8], max_head: usize) -> Result<Option<(Request<'_>, usize)>, RequestError> {
    // Empty lines before a request are to be ignored. They count towards the
    // size limit, so a peer cannot send them for ever.
    let mut skipped = 0;
    while buf.get(skipped..).is_some_and(|b| b.starts_with(b"\r\n")) {
        skipped += 2;
    }
    let rest = buf.get(skipped..).unwrap_or_default();
    let room = max_head.saturating_sub(skipped);
    let window = rest.get(..room).unwrap_or(rest);
    let Some(len) = head_end(window) else {
        return if rest.len() >= room {
            Err(RequestError::HeadTooLarge)
        } else {
            Ok(None)
        };
    };
    let head = window.get(..len).unwrap_or_default();

    // Every line ends in CR LF and neither appears anywhere else. A parser
    // in front of this one may count lines differently if they do.
    let mut previous = 0u8;
    for &byte in head {
        if (byte == b'\n') != (previous == b'\r') {
            return Err(RequestError::LineEnding);
        }
        previous = byte;
    }

    // The first line is three words with one space between each. Checked
    // here so that a stray space is a syntax error and not, as the splitter
    // would have it, an unknown version.
    let first = head.split(|&b| b == b'\r').next().unwrap_or_default();
    if first.split(|&b| b == b' ').count() != 3 || first.split(|&b| b == b' ').any(<[u8]>::is_empty)
    {
        return Err(RequestError::Syntax);
    }

    let mut lines = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut parsed = httparse::Request::new(&mut lines);
    match parsed.parse(head) {
        Ok(httparse::Status::Complete(n)) if n == len => {}
        Ok(_) => return Err(RequestError::Syntax),
        Err(httparse::Error::TooManyHeaders) => return Err(RequestError::TooManyHeaders),
        Err(httparse::Error::Version) => return Err(RequestError::Version),
        Err(_) => return Err(RequestError::Syntax),
    }
    let (Some(method), Some(target), Some(version)) = (parsed.method, parsed.path, parsed.version)
    else {
        return Err(RequestError::Syntax);
    };
    let http11 = version == 1;

    // Only a path on this server, or `*` for a question about the server
    // as a whole. A full URL is a request to a proxy, which this is not.
    if target.contains('#') {
        return Err(RequestError::Target);
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    };
    if !(path.starts_with('/') || (path == "*" && method == "OPTIONS" && query.is_none())) {
        return Err(RequestError::Target);
    }

    let mut headers = [("", ""); MAX_HEADERS];
    let mut header_count = 0;
    let (mut hosts, mut lengths, mut encodings) = (0u32, 0u32, 0u32);
    let (mut length, mut encoding) = ("", "");
    let (mut close, mut expect_continue) = (false, false);
    for (line, slot) in parsed.headers.iter().zip(headers.iter_mut()) {
        // Bytes above ASCII are allowed in a value by the grammar, with no
        // agreed meaning. UTF-8 is taken as text. Anything else is refused,
        // so that every value can be handed out as a string.
        let value = core::str::from_utf8(line.value)
            .map_err(|_| RequestError::Syntax)?
            .trim_matches([' ', '\t']);
        *slot = (line.name, value);
        header_count += 1;
        if line.name.eq_ignore_ascii_case("host") {
            hosts += 1;
        } else if line.name.eq_ignore_ascii_case("content-length") {
            lengths += 1;
            length = value;
        } else if line.name.eq_ignore_ascii_case("transfer-encoding") {
            encodings += 1;
            encoding = value;
        } else if line.name.eq_ignore_ascii_case("connection") {
            close |= has_token(value, "close");
        } else if line.name.eq_ignore_ascii_case("expect") {
            expect_continue |= value.eq_ignore_ascii_case("100-continue");
        }
    }

    if hosts > 1 || (http11 && hosts == 0) {
        return Err(RequestError::Host);
    }
    let body = match (encodings, lengths) {
        (0, 0) => Body::None,
        (0, 1) => {
            // Digits and nothing else: no sign, no spaces, no list. Nineteen
            // digits always fit in 64 bits.
            if length.is_empty() || length.len() > 19 || !length.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(RequestError::ContentLength);
            }
            Body::Length(length.parse().map_err(|_| RequestError::ContentLength)?)
        }
        (0, _) => return Err(RequestError::ContentLength),
        (1, 0) if http11 => {
            if !encoding.eq_ignore_ascii_case("chunked") {
                return Err(RequestError::TransferEncoding);
            }
            Body::Chunked
        }
        _ => return Err(RequestError::Framing),
    };

    let request = Request {
        method,
        path,
        query,
        http11,
        keep_alive: http11 && !close,
        body,
        // An HTTP/1.0 client knows nothing of `100 Continue`, and would take
        // it for the answer: RFC 9110 has the server ignore the header then.
        expect_continue: expect_continue && http11,
        headers,
        header_count,
    };
    Ok(Some((request, skipped + len)))
}
