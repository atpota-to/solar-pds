//! A deadline for the whole of a request, against servers on this machine
//! that take their time over each part of it in turn. Each says something
//! well within the wait for one read or write, so that only the deadline
//! can end it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_fetch::{Error, Limits, open, request};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

fn within(millis: u64) -> Limits {
    Limits {
        deadline: Some(Instant::now() + Duration::from_millis(millis)),
        ..Limits::default()
    }
}

/// A server that does `serve` with one connection. Returns its URL, without
/// the scheme.
fn server(serve: impl FnOnce(TcpStream) + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    spawn(move || serve(listener.accept().unwrap().0));
    format!("{address}/")
}

fn read_head(stream: &mut TcpStream) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
}

/// Sends `piece` over and over, a little apart, until the other side goes.
fn drip(stream: &mut TcpStream, piece: &[u8]) {
    while stream.write_all(piece).is_ok() {
        sleep(Duration::from_millis(50));
    }
}

/// That `ask` runs out of time at a deadline of a second.
fn runs_out(ask: impl FnOnce(&Limits) -> Result<(), Error>) {
    let began = Instant::now();
    let e = ask(&within(1_000)).unwrap_err();
    let took = began.elapsed();
    assert!(took >= Duration::from_millis(900), "{took:?}: {e:?}");
    assert!(took < Duration::from_secs(10), "{took:?}: {e:?}");
    match &e {
        Error::Io(io) | Error::Connect(io) if io.kind() == ErrorKind::TimedOut => {}
        _ => panic!("{e:?}"),
    }
}

fn get(url: &str, limits: &Limits) -> Result<(), Error> {
    request("GET", url, &[], &[], limits).map(|_| ())
}

#[test]
fn an_answer_in_time_is_the_answer() {
    let at = server(|mut stream| {
        read_head(&mut stream);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi")
            .unwrap();
    });
    let answer = request("GET", &format!("http://{at}"), &[], &[], &within(20_000)).unwrap();
    assert_eq!((answer.status, answer.body.as_slice()), (200, &b"hi"[..]));
}

#[test]
fn a_head_that_comes_slowly_is_ended_by_the_deadline() {
    let at = server(|mut stream| {
        read_head(&mut stream);
        stream.write_all(b"HTTP/1.1 200 OK\r\nx: ").unwrap();
        drip(&mut stream, b"a");
    });
    runs_out(|limits| get(&format!("http://{at}"), limits));
}

#[test]
fn interim_answers_without_end_are_ended_by_the_deadline() {
    let at = server(|mut stream| {
        read_head(&mut stream);
        drip(&mut stream, b"HTTP/1.1 103 Early Hints\r\n\r\n");
    });
    runs_out(|limits| get(&format!("http://{at}"), limits));
}

#[test]
fn a_body_that_comes_slowly_is_ended_by_the_deadline() {
    let at = server(|mut stream| {
        read_head(&mut stream);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100000\r\n\r\n")
            .unwrap();
        drip(&mut stream, b"a");
    });
    runs_out(|limits| get(&format!("http://{at}"), limits));
    let at = server(|mut stream| {
        read_head(&mut stream);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n")
            .unwrap();
        drip(&mut stream, b"1\r\na\r\n");
    });
    runs_out(|limits| get(&format!("http://{at}"), limits));
}

#[test]
fn a_body_read_as_it_arrives_is_ended_by_the_same_deadline() {
    let at = server(|mut stream| {
        read_head(&mut stream);
        stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
        drip(&mut stream, b"a");
    });
    runs_out(|limits| {
        let mut opened = open("GET", &format!("http://{at}"), &[], None, limits)?;
        let e = opened.body.read_to_end(&mut Vec::new()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::TimedOut);
        Err(opened.body.failure().unwrap())
    });
}

#[test]
fn a_server_that_takes_the_request_slowly_is_ended_by_the_deadline() {
    // More than the system holds for a server that reads a little at a time.
    let body = vec![b'a'; 64 << 20];
    let at = server(|mut stream| {
        let mut piece = [0u8; 4096];
        while stream.read(&mut piece).is_ok_and(|n| n > 0) {
            sleep(Duration::from_millis(50));
        }
    });
    let url = format!("http://{at}");
    runs_out(|limits| request("POST", &url, &[], &body, limits).map(|_| ()));
}

#[test]
fn a_handshake_that_never_ends_is_a_failure_to_connect() {
    let at = server(|mut stream| {
        // The start of a long record.
        let start = [22, 3, 3, 0x3f, 0xff, 2, 0, 0x3f, 0xfb];
        stream.write_all(&start).unwrap();
        drip(&mut stream, &[0]);
    });
    runs_out(|limits| {
        let e = get(&format!("https://{at}"), limits).unwrap_err();
        assert!(matches!(e, Error::Connect(_)), "{e:?}");
        Err(e)
    });
}

#[test]
fn a_connection_that_never_opens_is_ended_by_the_deadline() {
    // A listener that takes one connection to wait and has it. The system
    // says nothing to the next.
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    let any = SocketAddr::from(([127, 0, 0, 1], 0));
    socket.bind(&any.into()).unwrap();
    socket.listen(0).unwrap();
    let address = socket.local_addr().unwrap().as_socket().unwrap();
    let wait = Duration::from_millis(200);
    let mut held = Vec::new();
    while let Ok(stream) = TcpStream::connect_timeout(&address, wait) {
        held.push(stream);
        assert!(held.len() < 16, "the listener's queue never fills here");
    }
    runs_out(|limits| get(&format!("http://{address}/"), limits));
}

#[test]
fn a_deadline_that_has_passed_asks_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let limits = Limits {
        deadline: Some(Instant::now()),
        ..Limits::default()
    };
    let e = get(&url, &limits).unwrap_err();
    assert!(
        matches!(&e, Error::Connect(e) if e.kind() == ErrorKind::TimedOut),
        "{e:?}"
    );
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err());
}

#[test]
fn the_wait_for_one_read_still_holds_within_the_deadline() {
    let at = server(|mut stream| {
        read_head(&mut stream);
        sleep(Duration::from_secs(20));
    });
    let began = Instant::now();
    let limits = Limits {
        io: Duration::from_millis(200),
        ..within(15_000)
    };
    let e = get(&format!("http://{at}"), &limits).unwrap_err();
    assert!(
        matches!(&e, Error::Io(e) if e.kind() == ErrorKind::TimedOut),
        "{e:?}"
    );
    assert!(began.elapsed() < Duration::from_secs(10));
}
