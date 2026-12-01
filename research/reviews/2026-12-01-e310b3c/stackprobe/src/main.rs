//! How much stack does one request through solarpds-fetch take, TLS
//! included? Runs the fetch code (copied, with the probe's root trusted as
//! well as Mozilla's) on a thread with the given stack, against a local TLS
//! server whose chain is shaped like Let's Encrypt's. A stack too small
//! kills the process; the shell loop around it finds the smallest that
//! works.
//!
//!   stackprobe <stack bytes> <certs dir> [http]

mod fetch;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, OnceLock};

pub static PROBE_ROOT: OnceLock<Vec<u8>> = OnceLock::new();

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let stack: usize = args[1].parse().unwrap();
    let dir = &args[2];
    let plain = args.get(3).is_some_and(|a| a == "http");
    let read = |name: &str| std::fs::read(format!("{dir}/{name}")).unwrap();
    PROBE_ROOT.set(read("root.der")).unwrap();
    let chain = vec![
        CertificateDer::from(read("leaf.der")),
        CertificateDer::from(read("int.der")),
    ];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(read("leaf.pk8.der")));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                let body = vec![b'x'; 300_000];
                let mut head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                head.extend_from_slice(&body);
                let mut got = Vec::new();
                let mut piece = [0u8; 4096];
                if plain {
                    let mut s = stream;
                    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = s.read(&mut piece).unwrap();
                        got.extend_from_slice(&piece[..n]);
                    }
                    s.write_all(&head).unwrap();
                } else {
                    let conn = ServerConnection::new(config.clone()).unwrap();
                    let mut tls = StreamOwned::new(conn, stream);
                    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = tls.read(&mut piece).unwrap();
                        got.extend_from_slice(&piece[..n]);
                    }
                    tls.write_all(&head).unwrap();
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                }
            }
        })
        .unwrap();
    let scheme = if plain { "http" } else { "https" };
    let url = format!("{scheme}://localhost:{port}/xrpc/app.bsky.feed.getTimeline?limit=50");
    let client = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let limits = fetch::Limits {
                max_answer: 2 * 1024 * 1024,
                ..fetch::Limits::default()
            };
            let headers = [
                ("accept-encoding", "identity"),
                ("authorization", "Bearer x.y.z"),
            ];
            fetch::request("GET", &url, &headers, &[], &limits)
                .map(|a| (a.status, a.body.len()))
                .map_err(|e| e.to_string())
        })
        .unwrap();
    match client.join() {
        Ok(Ok((status, len))) => println!("ok stack={stack} status={status} body={len}"),
        Ok(Err(e)) => {
            println!("error stack={stack}: {e}");
            std::process::exit(2)
        }
        Err(_) => {
            println!("panic stack={stack}");
            std::process::exit(3)
        }
    }
}
