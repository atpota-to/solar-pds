//! 53edacf has `move-in` open the old server's `getRepo` and `getBlob`
//! with `Limits::max_answer` at 4 GiB (`MAX_TRANSFER` in
//! crates/cli/src/moving.rs), so that a large repo or blob may stream
//! through. But `read_head` (crates/fetch/src/lib.rs) bounds the head of an
//! answer by the same `max_answer`, and holds the whole head in memory
//! until it sees its blank line: a server that sends a head with no end is
//! read into memory up to 4 GiB, eight times what a Pi Zero 2 W has. Each
//! read also searches the whole head again from its start for the blank
//! line, so the time grows with the square of the head's size.
//!
//! Here a server on this machine sends a 4 MiB head that never ends and
//! then closes. The streaming `open`, asked as `move-in` asks, reads all of
//! it and then says the connection ended early; a client with a limit on
//! heads of its own would have stopped long before with `TooLarge`. The
//! control asks with a 1 MiB limit, as the PLC directory is asked, and is
//! stopped.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Instant;

/// A server that answers one request with `HTTP/1.1 200 OK`, then a header
/// line `size` bytes long that never ends, then closes. Returns its URL.
fn endless_head(size: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut piece = [0u8; 4096];
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut piece).unwrap();
            if n == 0 {
                return;
            }
            got.extend_from_slice(&piece[..n]);
        }
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nx-filler: ");
        let filler = vec![b'a'; 64 * 1024];
        let mut sent = 0;
        while sent < size {
            if stream.write_all(&filler).is_err() {
                return;
            }
            sent += filler.len();
        }
    });
    format!("http://{address}/xrpc/com.atproto.sync.getRepo?did=did:plc:x")
}

fn open(url: &str, max_answer: usize) -> Result<solarpds_fetch::Opened, solarpds_fetch::Error> {
    solarpds_fetch::open(
        "GET",
        url,
        &[],
        None,
        &solarpds_fetch::Limits {
            max_answer,
            ..solarpds_fetch::Limits::default()
        },
    )
}

#[test]
fn a_head_with_no_end_is_read_up_to_the_body_limit() {
    let url = endless_head(4 * 1024 * 1024);
    let began = Instant::now();
    // As move-in asks for a repo or a blob.
    // 4 GiB, or as near as a 32-bit system can count.
    let got = open(&url, usize::try_from(4u64 << 30).unwrap_or(usize::MAX));
    let took = began.elapsed();
    eprintln!("{got:?} after {took:?}");
    assert!(
        matches!(got, Err(solarpds_fetch::Error::TooLarge)),
        "a 4 MiB head with no end was read whole, held in memory and searched again \
         at each read ({took:?}), and then refused only because the connection ended: \
         {got:?}. The only bound on a head is the 4 GiB allowed for the body."
    );
}

#[test]
fn the_same_head_against_a_small_limit_is_refused() {
    // The control: with the 1 MiB limit the PLC directory is asked with.
    let url = endless_head(4 * 1024 * 1024);
    let got = open(&url, 1024 * 1024);
    assert!(
        matches!(got, Err(solarpds_fetch::Error::TooLarge)),
        "{got:?}"
    );
}
