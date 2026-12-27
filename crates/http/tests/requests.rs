//! Reading request heads: what is accepted, what is refused and why.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_http::{Body, MAX_HEADERS, Request, RequestError, parse};
use solarpds_testkit::{Rng, read_json_vector};

const MAX: usize = 8192;

fn ok(bytes: &[u8]) -> (Request<'_>, usize) {
    parse(bytes, MAX)
        .unwrap_or_else(|e| panic!("{:?} refused: {e}", String::from_utf8_lossy(bytes)))
        .unwrap_or_else(|| panic!("{:?} incomplete", String::from_utf8_lossy(bytes)))
}

fn err(bytes: &[u8]) -> RequestError {
    match parse(bytes, MAX) {
        Err(e) => e,
        Ok(found) => panic!(
            "{:?} was not refused: {:?}",
            String::from_utf8_lossy(bytes),
            found.map(|(r, n)| (r.method, r.path, r.body, n))
        ),
    }
}

#[test]
fn an_ordinary_request() {
    let bytes = b"GET /xrpc/com.atproto.repo.getRecord?repo=did%3Aplc%3Aabc&rkey=self HTTP/1.1\r\n\
        Host: pds.example\r\nUser-Agent: test\r\nAccept:  */* \t\r\n\r\nleft over";
    let (request, used) = ok(bytes);
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/xrpc/com.atproto.repo.getRecord");
    assert_eq!(request.query, Some("repo=did%3Aplc%3Aabc&rkey=self"));
    assert!(request.http11 && request.keep_alive && !request.expect_continue);
    assert_eq!(request.body, Body::None);
    assert!(!request.has_body());
    assert_eq!(&bytes[used..], b"left over");
    assert_eq!(request.header("host"), Some("pds.example"));
    assert_eq!(request.header("HOST"), Some("pds.example"));
    // White space around a value is not part of it.
    assert_eq!(request.header("accept"), Some("*/*"));
    assert_eq!(request.header("cookie"), None);
    assert_eq!(request.headers().count(), 3);
}

#[test]
fn a_head_that_has_not_all_arrived_is_waited_for() {
    let bytes = b"POST /xrpc/x.y.z HTTP/1.1\r\nHost: a\r\nContent-Length: 12\r\n\r\n";
    for cut in 0..bytes.len() {
        assert!(
            parse(&bytes[..cut], MAX).unwrap().is_none(),
            "decided at {cut} of {} bytes",
            bytes.len()
        );
    }
    let (request, used) = ok(bytes);
    assert_eq!(used, bytes.len());
    assert_eq!(request.body, Body::Length(12));
    assert!(request.has_body());
}

#[test]
fn requests_follow_one_another() {
    let bytes = b"GET /a HTTP/1.1\r\nHost: a\r\n\r\n\r\n\r\nGET /b HTTP/1.1\r\nHost: a\r\n\r\n";
    let (first, used) = ok(bytes);
    assert_eq!(first.path, "/a");
    // Empty lines before a request are passed over, and counted as used.
    let (second, more) = ok(&bytes[used..]);
    assert_eq!(second.path, "/b");
    assert_eq!(used + more, bytes.len());
}

#[test]
fn whether_the_connection_stays_open() {
    for (head, expected) in [
        ("GET / HTTP/1.1\r\nHost: a\r\n\r\n", true),
        (
            "GET / HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n",
            false,
        ),
        (
            "GET / HTTP/1.1\r\nHost: a\r\nConnection: Keep-Alive, CLOSE\r\n\r\n",
            false,
        ),
        (
            "GET / HTTP/1.1\r\nHost: a\r\nConnection: te\r\nConnection: close\r\n\r\n",
            false,
        ),
        (
            "GET / HTTP/1.1\r\nHost: a\r\nConnection: closed\r\n\r\n",
            true,
        ),
        // HTTP/1.0 connections are never kept, whatever they ask.
        ("GET / HTTP/1.0\r\n\r\n", false),
        ("GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n", false),
    ] {
        assert_eq!(ok(head.as_bytes()).0.keep_alive, expected, "{head:?}");
    }
}

#[test]
fn where_the_body_ends() {
    for (headers, expected) in [
        ("", Body::None),
        ("Content-Length: 0\r\n", Body::Length(0)),
        (
            "content-length: 9999999999999999999\r\n",
            Body::Length(9_999_999_999_999_999_999),
        ),
        ("Transfer-Encoding: chunked\r\n", Body::Chunked),
        ("transfer-encoding:  CHUNKED \r\n", Body::Chunked),
    ] {
        let head = format!("POST /x HTTP/1.1\r\nHost: a\r\n{headers}\r\n");
        assert_eq!(ok(head.as_bytes()).0.body, expected, "{headers:?}");
    }
}

/// The requests a proxy and a server might read differently. Every one is
/// refused.
#[test]
fn two_opinions_about_the_body_are_refused() {
    use RequestError::*;
    for (headers, expected) in [
        ("Content-Length: 5\r\nContent-Length: 5\r\n", ContentLength),
        ("Content-Length: 5\r\nContent-Length: 6\r\n", ContentLength),
        ("Content-Length: 5, 5\r\n", ContentLength),
        ("Content-Length: +5\r\n", ContentLength),
        ("Content-Length: -5\r\n", ContentLength),
        ("Content-Length: 5 5\r\n", ContentLength),
        ("Content-Length: 0x10\r\n", ContentLength),
        ("Content-Length: \r\n", ContentLength),
        ("Content-Length: 5.0\r\n", ContentLength),
        ("Content-Length: 99999999999999999999\r\n", ContentLength),
        (
            "Content-Length: 5\r\nTransfer-Encoding: chunked\r\n",
            Framing,
        ),
        (
            "Transfer-Encoding: chunked\r\nContent-Length: 5\r\n",
            Framing,
        ),
        (
            "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n",
            Framing,
        ),
        (
            "Transfer-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n",
            Framing,
        ),
        ("Transfer-Encoding: gzip, chunked\r\n", TransferEncoding),
        ("Transfer-Encoding: chunked, chunked\r\n", TransferEncoding),
        ("Transfer-Encoding: identity\r\n", TransferEncoding),
        ("Transfer-Encoding: xchunked\r\n", TransferEncoding),
        ("Transfer-Encoding:\r\n", TransferEncoding),
    ] {
        let head = format!("POST /x HTTP/1.1\r\nHost: a\r\n{headers}\r\n");
        assert_eq!(err(head.as_bytes()), expected, "{headers:?}");
    }
    // HTTP/1.0 has no chunked bodies.
    assert_eq!(
        err(b"POST /x HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n"),
        Framing
    );
}

#[test]
fn malformed_heads_are_refused() {
    use RequestError::*;
    for (head, expected) in [
        // Line endings: a bare line feed, a bare carriage return.
        ("GET / HTTP/1.1\nHost: a\r\n\r\n", LineEnding),
        ("GET / HTTP/1.1\r\nHost: a\nX: y\r\n\r\n", LineEnding),
        ("GET / HTTP/1.1\r\nHost: a\rb\r\n\r\n", LineEnding),
        ("GET / HTTP/1.1\r\nHost: a\r\nX: y\n\r\n\r\n", LineEnding),
        // A header continued onto a second line.
        ("GET / HTTP/1.1\r\nHost: a\r\nX: y\r\n z\r\n\r\n", Syntax),
        // Space between a header's name and its colon.
        ("GET / HTTP/1.1\r\nHost : a\r\n\r\n", Syntax),
        ("GET / HTTP/1.1\r\nHost: a\r\n: empty\r\n\r\n", Syntax),
        ("GET / HTTP/1.1\r\nHost: a\r\nno colon\r\n\r\n", Syntax),
        ("GET / HTTP/1.1\r\nHost: a\r\nX: nul\0\r\n\r\n", Syntax),
        // The first line.
        ("GET  / HTTP/1.1\r\nHost: a\r\n\r\n", Syntax),
        ("GET /a b HTTP/1.1\r\nHost: a\r\n\r\n", Syntax),
        (" GET / HTTP/1.1\r\nHost: a\r\n\r\n", Syntax),
        ("GET / HTTP/1.1 \r\nHost: a\r\n\r\n", Syntax),
        ("G(T / HTTP/1.1\r\nHost: a\r\n\r\n", Syntax),
        ("GET /\r\nHost: a\r\n\r\n", Syntax),
        ("GET / HTTP/2.0\r\nHost: a\r\n\r\n", Version),
        ("PRI * HTTP/2.0\r\n\r\n", Version),
        ("GET / HTTP/1.2\r\nHost: a\r\n\r\n", Version),
        ("GET / http/1.1\r\nHost: a\r\n\r\n", Version),
        // Targets that are not a path here.
        (
            "GET http://pds.example/ HTTP/1.1\r\nHost: a\r\n\r\n",
            Target,
        ),
        ("GET pds.example:443 HTTP/1.1\r\nHost: a\r\n\r\n", Target),
        ("GET * HTTP/1.1\r\nHost: a\r\n\r\n", Target),
        ("OPTIONS *?x HTTP/1.1\r\nHost: a\r\n\r\n", Target),
        ("GET /a#b HTTP/1.1\r\nHost: a\r\n\r\n", Target),
        ("GET ?a=b HTTP/1.1\r\nHost: a\r\n\r\n", Target),
        // Host.
        ("GET / HTTP/1.1\r\n\r\n", Host),
        ("GET / HTTP/1.1\r\nHost: a\r\nHost: a\r\n\r\n", Host),
        ("GET / HTTP/1.0\r\nHost: a\r\nhost: b\r\n\r\n", Host),
    ] {
        assert_eq!(err(head.as_bytes()), expected, "{head:?}");
    }
    // A value may hold text beyond ASCII if it is UTF-8, and not otherwise.
    let accented = "GET / HTTP/1.1\r\nHost: a\r\nX: caf\u{e9}\r\n\r\n";
    assert_eq!(ok(accented.as_bytes()).0.header("x"), Some("caf\u{e9}"));
    assert_eq!(
        err(b"GET / HTTP/1.1\r\nHost: a\r\nX: caf\xe9\r\n\r\n"),
        Syntax
    );
    assert!(ok(b"OPTIONS * HTTP/1.1\r\nHost: a\r\n\r\n").0.path == "*");
    // A method this server has no use for is still a valid request; saying
    // no to it is the router's job.
    assert_eq!(ok(b"get / HTTP/1.1\r\nHost: a\r\n\r\n").0.method, "get");
}

#[test]
fn each_refusal_has_a_status() {
    use RequestError::*;
    for (error, status) in [
        (HeadTooLarge, 431),
        (TooManyHeaders, 431),
        (Syntax, 400),
        (LineEnding, 400),
        (Target, 400),
        (Version, 505),
        (Host, 400),
        (ContentLength, 400),
        (Framing, 400),
        (TransferEncoding, 501),
    ] {
        assert_eq!(error.status(), status);
        assert!(!error.to_string().is_empty());
    }
}

#[test]
fn the_size_limit_is_exact() {
    let fit = |len: usize| {
        let fixed = "GET / HTTP/1.1\r\nHost: a\r\nX: \r\n\r\n".len();
        format!(
            "GET / HTTP/1.1\r\nHost: a\r\nX: {}\r\n\r\n",
            "v".repeat(len - fixed)
        )
    };
    let exact = fit(300);
    assert_eq!(exact.len(), 300);
    assert_eq!(parse(exact.as_bytes(), 300).unwrap().unwrap().1, 300);
    assert_eq!(
        parse(exact.as_bytes(), 299).unwrap_err(),
        RequestError::HeadTooLarge
    );
    // With more waiting behind it, the limit is on the head alone.
    let mut two = exact.clone().into_bytes();
    two.extend_from_slice(exact.as_bytes());
    assert_eq!(parse(&two, 300).unwrap().unwrap().1, 300);

    // A head with no end is refused as soon as it could no longer fit, and
    // not before.
    let endless = format!("GET / HTTP/1.1\r\nHost: a\r\nX: {}", "v".repeat(400));
    assert!(parse(&endless.as_bytes()[..299], 300).unwrap().is_none());
    assert_eq!(
        parse(&endless.as_bytes()[..300], 300).unwrap_err(),
        RequestError::HeadTooLarge
    );
    // Empty lines count towards it.
    assert_eq!(
        parse("\r\n".repeat(200).as_bytes(), 300).unwrap_err(),
        RequestError::HeadTooLarge
    );
    assert!(parse("\r\n".repeat(100).as_bytes(), 300).unwrap().is_none());
    assert_eq!(parse(b"", 0).unwrap_err(), RequestError::HeadTooLarge);
}

#[test]
fn the_number_of_headers_is_limited() {
    let with = |count: usize| {
        let mut head = String::from("GET / HTTP/1.1\r\nHost: a\r\n");
        for i in 1..count {
            head.push_str(&format!("x-{i}: {i}\r\n"));
        }
        head + "\r\n"
    };
    let most = with(MAX_HEADERS);
    let (request, _) = ok(most.as_bytes());
    assert_eq!(request.headers().count(), MAX_HEADERS);
    assert_eq!(request.header("x-63"), Some("63"));
    assert_eq!(
        err(with(MAX_HEADERS + 1).as_bytes()),
        RequestError::TooManyHeaders
    );
}

/// A second reading of a head, written the plain way: split on lines, split
/// on the first colon. Only for heads that were accepted.
fn reread(head: &str) -> (String, String, Vec<(String, String)>) {
    let mut lines = head.trim_start_matches("\r\n").split("\r\n");
    let first = lines.next().unwrap();
    let mut words = first.split(' ');
    let (method, target) = (words.next().unwrap(), words.next().unwrap());
    let headers = lines
        .take_while(|line| !line.is_empty())
        .map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            (
                name.to_string(),
                value.trim_matches([' ', '\t']).to_string(),
            )
        })
        .collect();
    (method.to_string(), target.to_string(), headers)
}

/// Damaged requests never panic, and whatever is accepted reads the same to
/// the plain reader above and keeps the promises the type makes.
#[test]
fn damaged_requests() {
    let samples: [&[u8]; 4] = [
        b"GET /xrpc/a.b.c?did=did:plc:x&limit=5 HTTP/1.1\r\nHost: pds.example\r\nAccept: */*\r\n\r\n",
        b"POST /xrpc/a.b.c HTTP/1.1\r\nHost: a\r\nContent-Length: 42\r\nContent-Type: application/json\r\n\r\n",
        b"POST /x HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        b"OPTIONS * HTTP/1.0\r\nExpect: 100-continue\r\n\r\n",
    ];
    let spice: &[u8] = b"\r\n\r\n :,\t\0?#*/%+=aA09\x7f\x80\xffchunkedContent-Length: 1\r\n";
    let mut rng = Rng::new(0x48545450);
    let (mut accepted, mut refused, mut waiting) = (0u32, 0u32, 0u32);
    for round in 0..60_000 {
        let mut bytes = samples[round % samples.len()].to_vec();
        for _ in 0..=rng.below(3) {
            let at = rng.index(bytes.len() + 1);
            match rng.below(4) {
                0 if at < bytes.len() => bytes[at] = spice[rng.index(spice.len())],
                1 if at < bytes.len() => {
                    bytes.remove(at);
                }
                2 => bytes.insert(at, spice[rng.index(spice.len())]),
                _ => {
                    let from = rng.index(spice.len());
                    let to = (from + 1 + rng.index(8)).min(spice.len());
                    bytes.splice(at..at, spice[from..to].iter().copied());
                }
            }
        }
        match parse(&bytes, MAX) {
            Err(_) => refused += 1,
            Ok(None) => {
                waiting += 1;
                assert!(!bytes.windows(4).any(|w| w == b"\r\n\r\n") || bytes.starts_with(b"\r\n"));
            }
            Ok(Some((request, used))) => {
                accepted += 1;
                let head = std::str::from_utf8(&bytes[..used]).unwrap();
                assert!(head.ends_with("\r\n\r\n"));
                assert!(!head.replace("\r\n", "").contains(['\r', '\n']));
                let (method, target, headers) = reread(head);
                assert_eq!(request.method, method);
                let rebuilt = match request.query {
                    Some(query) => format!("{}?{query}", request.path),
                    None => request.path.to_string(),
                };
                assert_eq!(rebuilt, target);
                assert!(request.path.starts_with('/') || request.path == "*");
                let ours: Vec<(String, String)> = request
                    .headers()
                    .map(|(n, v)| (n.to_string(), v.to_string()))
                    .collect();
                assert_eq!(ours, headers);
                // At most one statement about the body, and it is the one
                // reported.
                let named = |name: &str| {
                    headers
                        .iter()
                        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
                        .collect::<Vec<_>>()
                };
                let (lengths, encodings) = (named("content-length"), named("transfer-encoding"));
                assert!(lengths.len() + encodings.len() <= 1, "{head:?}");
                match request.body {
                    Body::None => assert!(lengths.is_empty() && encodings.is_empty()),
                    Body::Length(n) => assert_eq!(lengths[0].1.parse::<u64>().unwrap(), n),
                    Body::Chunked => assert!(encodings[0].1.eq_ignore_ascii_case("chunked")),
                }
                assert!(named("host").len() <= 1);
                assert!(!request.keep_alive || request.http11);
            }
        }
    }
    // The damage is light enough that all three outcomes are well covered.
    assert!(
        accepted > 5_000 && refused > 5_000 && waiting > 500,
        "{accepted} {refused} {waiting}"
    );
}

/// The reference's PDS reads its headers through Node, and what it signs or
/// checks a signature over is what Node made of them.
#[test]
fn a_header_on_several_lines_is_read_as_node_reads_it() {
    let (mut read, mut refused) = (0, 0);
    for case in read_json_vector("../spaces/http-joining.json")["cases"]
        .as_array()
        .unwrap()
    {
        let name = case["name"].as_str().unwrap();
        let lines = case["lines"].as_array().unwrap();
        // Each letter is one byte.
        let mut bytes = b"GET / HTTP/1.1\r\nHost: x\r\n".to_vec();
        for line in lines {
            bytes.extend(line.as_str().unwrap().chars().map(|c| c as u8));
            bytes.extend(b"\r\n");
        }
        bytes.extend(b"\r\n");
        if case["reaches_handler"] != true {
            err(&bytes);
            refused += 1;
            continue;
        }
        let (request, _) = ok(&bytes);
        let (header, _) = lines[0].as_str().unwrap().split_once(':').unwrap();
        // Node keeps the first Authorization, and has a list of the others.
        let ours = if header == "Authorization" {
            request.header(header).map(str::to_owned)
        } else {
            request.header_joined(header)
        };
        let theirs = case["value"].as_str().unwrap();
        let theirs = theirs.chars().map(|c| c as u8).collect::<Vec<_>>();
        assert_eq!(ours.unwrap().as_bytes(), theirs, "{name}");
        assert_eq!(request.header_joined("signature-inputs"), None);
        read += 1;
    }
    assert_eq!((read, refused), (11, 1));
}
