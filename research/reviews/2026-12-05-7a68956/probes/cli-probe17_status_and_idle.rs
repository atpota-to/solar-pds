//! Probe, not a test: what /xrpc/_status says in each state and to each
//! method, and whether a server started with `--waking` and asked for its
//! status ever runs while nothing is asked of it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{PowerState, Store};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::Duration;

const DID: &str = "did:plc:qqqqqqqqqqqqqqqqqqqqqqqq";

fn ask(address: &str, request: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    String::from_utf8_lossy(&got).into_owned()
}

fn switches(pid: u32) -> u64 {
    let mut total = 0;
    for task in std::fs::read_dir(format!("/proc/{pid}/task")).unwrap() {
        let status = std::fs::read_to_string(task.unwrap().path().join("status")).unwrap();
        for line in status.lines() {
            if line.starts_with("voluntary_ctxt_switches") || line.starts_with("nonvoluntary_ctxt_switches") {
                total += line.split_whitespace().last().unwrap().parse::<u64>().unwrap();
            }
        }
    }
    total
}

#[test]
fn probe_status_and_idle() {
    let dir = TempDir::new("probe17-status");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x64; 32]).unwrap();
    store.create_account(DID, &key, 1_800_000_000_000_000).unwrap();
    let mut server = Command::new(env!("CARGO_BIN_EXE_solarpds"))
        .current_dir(&dir.0)
        .args(["serve", "s.db", "--hostname", "pds.test", "--listen", "127.0.0.1:0", "--waking"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let address = line.trim().strip_prefix("listening on ").unwrap().to_owned();
    let get = "GET /xrpc/_status HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\r\n";
    let body = |reply: &str| reply.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    println!("after serve --waking: {}", body(&ask(&address, get)));
    store.set_battery(42).unwrap();
    println!("battery 42: {}", body(&ask(&address, get)));
    for (state, retry) in [
        (PowerState::Awake, None),
        (PowerState::Thrifty, None),
        (PowerState::WindingDown, Some(7200)),
        (PowerState::Waking, None),
    ] {
        store.set_power(state, retry, 1_800_000_000_123_456).unwrap();
        println!("{}: {}", state.name(), body(&ask(&address, get)));
    }
    let head = ask(&address, "HEAD /xrpc/_status HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\r\n");
    println!("HEAD: {head:?}");
    let post = ask(&address, "POST /xrpc/_status HTTP/1.1\r\nHost: pds.test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    println!("POST: {post:?}");
    let full = ask(&address, get);
    println!("whole GET reply: {full:?}");

    // Idle: one keep-alive connection left open after a status request.
    let mut idle = TcpStream::connect(&address).unwrap();
    idle.write_all(b"GET /xrpc/_status HTTP/1.1\r\nHost: pds.test\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let before = switches(server.id());
    std::thread::sleep(Duration::from_secs(20));
    let after = switches(server.id());
    println!("context switches in 20 s idle, writes closed, a keep-alive connection open: {}", after - before);
    drop(idle);
    server.kill().unwrap();
    let _ = server.wait();
}
