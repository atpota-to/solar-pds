//! Probe: time and peak memory of `open` against a head with no end, by size.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Instant;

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
    format!("http://{address}/x")
}

fn peak_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .unwrap()
        .trim()
        .trim_end_matches(" kB")
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn measure_heads() {
    let sizes: Vec<usize> = std::env::var("HEAD_MIB")
        .unwrap_or("2,4,8,16".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    for mib in sizes {
        let url = endless_head(mib * 1024 * 1024);
        let before = peak_kib();
        let began = Instant::now();
        let got = solarpds_fetch::open(
            "GET",
            &url,
            &[],
            None,
            &solarpds_fetch::Limits {
                max_answer: 4 * 1024 * 1024 * 1024,
                ..solarpds_fetch::Limits::default()
            },
        );
        eprintln!(
            "{mib} MiB head: {:?} in {:?}; peak resident {} KiB (was {} KiB)",
            got.err(),
            began.elapsed(),
            peak_kib(),
            before
        );
    }
}
