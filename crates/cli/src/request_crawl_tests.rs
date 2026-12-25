//! What `serve --crawl` is told of a relay that did not say yes: whether it
//! answered. One that did is not asked again a minute after each write, as one
//! that cannot be reached is.

use super::request_crawl;
use std::io::{Read, Write};
use std::net::TcpListener;

/// Asks a relay on this machine that reads the request, sends this and closes.
/// Whether it counts as one that answered, and what is said of it.
fn asked(answer: &'static str) -> (bool, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let relay = format!("http://{}", listener.local_addr().unwrap());
    let answering = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut piece = [0u8; 1024];
        while !got.ends_with(b"\"}") {
            let n = stream.read(&mut piece).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&piece[..n]);
        }
        stream.write_all(answer.as_bytes()).unwrap();
    });
    let failed = request_crawl(&relay, "pds.test").unwrap_err();
    answering.join().unwrap();
    assert!(failed.why.starts_with(&relay), "{}", failed.why);
    (failed.answered, failed.why)
}

#[test]
fn a_relay_that_says_no_has_answered_and_one_that_says_nothing_has_not() {
    for no in [
        "HTTP/1.1 400 No\r\ncontent-length: 2\r\n\r\nno",
        "HTTP/1.1 429 Later\r\ncontent-length: 0\r\n\r\n",
        "HTTP/1.1 500 Error\r\ncontent-length: 0\r\n\r\n",
    ] {
        let (answered, why) = asked(no);
        assert!(answered, "{why}");
    }
    let (answered, why) = asked("");
    assert!(!answered, "{why}");
    // Nobody listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let relay = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let failed = request_crawl(&relay, "pds.test").unwrap_err();
    assert!(!failed.answered, "{}", failed.why);
}
