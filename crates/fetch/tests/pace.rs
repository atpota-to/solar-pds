//! A least pace for an answer, against servers on this machine that send
//! theirs a little at a time. None of them ever keeps silent for as long as one
//! read may wait, so that only the pace can end it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solarpds_fetch::{Answer, Error, Limits, PACE, request};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

/// What one wait is here. The server's own requests have thirty seconds.
const WAIT: Duration = Duration::from_secs(2);

/// Asks a server that takes one request and then does `answer`.
fn ask(paced: bool, answer: impl FnOnce(&mut TcpStream) + Send + 'static) -> Result<Answer, Error> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.extend(byte);
        }
        answer(&mut stream);
    });
    let limits = Limits {
        io: WAIT,
        paced,
        ..Limits::default()
    };
    request("GET", &url, &[], &[], &limits)
}

/// Sends `piece` over and over, `apart` from one another, `times` or until the
/// other side goes.
fn drip(stream: &mut TcpStream, piece: &[u8], apart: Duration, times: usize) {
    for _ in 0..times {
        if stream.write_all(piece).is_err() {
            return;
        }
        sleep(apart);
    }
}

/// That it was given up on, and within `most` waits.
fn is_given_up(got: Result<Answer, Error>, began: Instant, most: u32) {
    let took = began.elapsed();
    match got {
        Err(Error::Io(e)) if e.kind() == ErrorKind::TimedOut => {}
        other => panic!("{other:?} after {took:?}"),
    }
    // Linux rounds a long wait up, and this machine may be busy.
    assert!(took < WAIT * (most + 1), "{took:?}");
}

#[test]
fn an_answer_that_comes_a_byte_at_a_time_is_given_up_on() {
    let often = Duration::from_millis(100);
    // Its body.
    let began = Instant::now();
    let got = ask(true, move |stream| {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 900000\r\n\r\n")
            .unwrap();
        drip(stream, b"x", often, 200);
    });
    is_given_up(got, began, 1);
    // Its head, begun when the wait for that was almost over.
    let began = Instant::now();
    let got = ask(true, move |stream| {
        sleep(WAIT * 3 / 4);
        stream.write_all(b"HTTP/1.1 200 OK\r\nx: ").unwrap();
        drip(stream, b"x", often, 200);
    });
    is_given_up(got, began, 2);
    // A byte at a time, and a thousand with each that say nothing: that would
    // be pace enough if they were of the answer.
    let began = Instant::now();
    let got = ask(true, move |stream| {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n")
            .unwrap();
        let chunk = format!("1;{}\r\nx\r\n", "a".repeat(1000));
        drip(stream, chunk.repeat(10).as_bytes(), often, 200);
    });
    is_given_up(got, began, 1);
}

/// An answer may take as long to begin as before, and much longer than that in
/// all if it is long.
#[test]
fn a_long_answer_that_keeps_coming_is_had_whole() {
    let part = PACE / 2;
    let parts = 5;
    let began = Instant::now();
    let got = ask(true, move |stream| {
        sleep(WAIT / 2);
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
            part * parts
        );
        stream.write_all(head.as_bytes()).unwrap();
        // Two of them make a piece, with half of its time to spare.
        drip(stream, &vec![b'x'; part], WAIT / 4, parts);
    });
    assert_eq!(got.unwrap().body.len(), part * parts);
    assert!(began.elapsed() > WAIT);
}

/// Who asks for no pace is held to none: another server may take minutes to
/// take in a whole repo, and say so a line at a time.
#[test]
fn without_a_pace_an_answer_may_come_as_slowly_as_it_likes() {
    let began = Instant::now();
    let got = ask(false, |stream| {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n")
            .unwrap();
        drip(stream, b"x", WAIT / 2, 5);
    });
    assert_eq!(got.unwrap().body, b"xxxxx");
    assert!(began.elapsed() > WAIT * 2);
}
