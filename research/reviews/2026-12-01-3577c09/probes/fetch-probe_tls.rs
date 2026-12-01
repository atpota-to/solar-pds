//! Probes of the handshake loop 3577c09 puts in `solarpds_fetch::open`
//! (crates/fetch/src/lib.rs): `while connection.is_handshaking() {
//! connection.complete_io(&mut stream).map_err(Error::Connect)?; }` before
//! the request head is written.
//!
//! `open` trusts only the roots compiled in (`webpki_roots`), and takes no
//! other, so a handshake that succeeds cannot be had through it on this
//! machine. `a_completed_handshake_*` therefore run the same loop, copied,
//! with a `ClientConfig` like `tls_config`'s but trusting a throwaway CA,
//! against a rustls server on loopback, and look at what the TLS stream
//! does after it: the request and answer, SNI, ALPN, the version, and
//! whether the TLS 1.3 tickets the server sends after the handshake are
//! taken in (a second connection resumes). The others go through
//! `solarpds_fetch::request` itself, against servers that break the
//! handshake, and time it and the CPU it used, to see that the loop
//! neither spins nor hangs, and that each failure is `Error::Connect`.
//!
//! Drop in as crates/fetch/tests/review15_probe_tls.rs; run with
//! `-- --nocapture --test-threads 1` (the CPU figures are per thread).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use rustls::{
    ClientConfig, ClientConnection, HandshakeKind, ProtocolVersion, RootCertStore, ServerConfig,
    ServerConnection, StreamOwned,
};
use solarpds_fetch::{Error, Limits, request};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// A throwaway CA, and a leaf for localhost and 127.0.0.1 it signed
// (P-256, made with openssl for this probe, valid from 2026-12-01).
const CA: &str = "3082019b30820141a003020102021430dae35653f4ec702d765004690e5d17f4a34088300a06082a8648ce3d040302301b3119301706035504030c1052657669657731352074657374204341301e170d3236313230313138303832315a170d3336313132383138303832315a301b3119301706035504030c10526576696577313520746573742043413059301306072a8648ce3d020106082a8648ce3d03010703420004edc5d3650b36a15a35f17b88d850dbe8415952b446e09877f37b85a64752e5395b05ddbcd7a7bd8e458f4fd212423a198d552358865abeee8257d40c22ff565da3633061301d0603551d0e04160414665a43b0c6a48c8060530d91c6ffe203546464da301f0603551d23041830168014665a43b0c6a48c8060530d91c6ffe203546464da300f0603551d130101ff040530030101ff300e0603551d0f0101ff040403020106300a06082a8648ce3d040302034800304502200f23d09fceafd5c8b103068357c98bd8a9ba4ca7069489027d1766d808885bd9022100f09d7e58e57ea06f7c9d9d3a1a1a770925a762880da51cf95f77c67cb3404e07";
const LEAF: &str = "308201c53082016aa003020102021450439f35c68d9021d6427bb4298fb71d5c0391f5300a06082a8648ce3d040302301b3119301706035504030c1052657669657731352074657374204341301e170d3236313230313138303832315a170d3336313132383138303832315a30143112301006035504030c096c6f63616c686f73743059301306072a8648ce3d020106082a8648ce3d03010703420004a26b500e1804c3cc5049cc49a544081538259efa6263d4583105820dffd4301c79c484095af30b2a159de7803b995d7bbf640b0c4b981ff0ef2fe0fa5e2ba15fa3819230818f301a0603551d110413301182096c6f63616c686f737487047f000001300c0603551d130101ff0402300030130603551d25040c300a06082b06010505070301300e0603551d0f0101ff040403020780301d0603551d0e041604144ef1240a29b851ed0591ab2e5d58388513be7acc301f0603551d23041830168014665a43b0c6a48c8060530d91c6ffe203546464da300a06082a8648ce3d0403020349003046022100db5c173fcc80482a0cdf0afcc2f02b76aa1e7a705ffa17698c4350bf52b94491022100aa367f8ed1509cfee5d14a3e2698a9c7fa852b7598de584da3bd2ce6aae47f2d";
const LEAF_KEY: &str = "308187020100301306072a8648ce3d020106082a8648ce3d030107046d306b02010104200d645bd4f0dfd070f917daffd794f324d40d8e89fffefa34025c7b3033724c60a14403420004a26b500e1804c3cc5049cc49a544081538259efa6263d4583105820dffd4301c79c484095af30b2a159de7803b995d7bbf640b0c4b981ff0ef2fe0fa5e2ba15f";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn server_config() -> Arc<ServerConfig> {
    let chain = vec![
        CertificateDer::from(unhex(LEAF)),
        CertificateDer::from(unhex(CA)),
    ];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(unhex(LEAF_KEY)));
    Arc::new(
        ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .unwrap(),
    )
}

/// As `tls_config` in crates/fetch/src/lib.rs, but trusting the CA above.
fn client_config() -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(unhex(CA))).unwrap();
    Arc::new(
        ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

/// What the TLS server saw of one connection.
#[derive(Debug, Default, Clone)]
struct Seen {
    sni: Option<String>,
    alpn: Option<Vec<u8>>,
    plaintext: Vec<u8>,
    error: Option<String>,
}

/// A rustls server on loopback: reads a request head, answers `ok`.
fn tls_server() -> (u16, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let kept = seen.clone();
    let config = server_config();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let conn = ServerConnection::new(config.clone()).unwrap();
            let mut tls = StreamOwned::new(conn, stream);
            let mut one = Seen::default();
            let mut piece = [0u8; 4096];
            loop {
                match tls.read(&mut piece) {
                    Ok(0) => break,
                    Ok(n) => {
                        one.plaintext.extend_from_slice(&piece[..n]);
                        if one.plaintext.windows(4).any(|w| w == b"\r\n\r\n") {
                            let _ = tls.write_all(
                                b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
                            );
                            tls.conn.send_close_notify();
                            let _ = tls.flush();
                            break;
                        }
                    }
                    Err(e) => {
                        one.error = Some(e.to_string());
                        break;
                    }
                }
            }
            one.sni = tls.conn.server_name().map(str::to_owned);
            one.alpn = tls.conn.alpn_protocol().map(<[u8]>::to_vec);
            kept.lock().unwrap().push(one);
        }
    });
    (port, seen)
}

/// The CPU time this thread has used, in clock ticks (10 ms).
fn cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
    let after = &stat[stat.rfind(')').unwrap() + 2..];
    let fields: Vec<&str> = after.split(' ').collect();
    // utime and stime are fields 14 and 15, the 12th and 13th after the name.
    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
}

fn limits(io: u64) -> Limits {
    Limits {
        connect: Duration::from_secs(2),
        io: Duration::from_secs(io),
        max_answer: 1024 * 1024,
    }
}

/// `request` against `base`, timed: the result, seconds, CPU ticks.
fn timed(url: &str, limits: &Limits) -> (Result<solarpds_fetch::Answer, Error>, f64, u64) {
    let start = Instant::now();
    let cpu = cpu_ticks();
    let got = request("POST", url, &[], b"{\"op\":1}", limits);
    (got, start.elapsed().as_secs_f64(), cpu_ticks() - cpu)
}

/// A listener that does `then` with each connection.
fn front(then: fn(TcpStream)) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            std::thread::spawn(move || then(stream));
        }
    });
    port
}

fn read_hello(stream: &mut TcpStream) {
    let mut hello = [0u8; 4096];
    let _ = stream.read(&mut hello);
}

fn expect_connect(what: &str, got: &Result<solarpds_fetch::Answer, Error>, secs: f64, cpu: u64) {
    println!("{what}: {got:?} after {secs:.2} s, {cpu} CPU ticks");
    assert!(matches!(got, Err(Error::Connect(_))), "{what}: {got:?}");
    assert!(cpu < 20, "{what}: {cpu} ticks of CPU: the loop spun");
}

// What `open` does with the connection, copied, with a config given.
fn handshake_then_ask(config: &Arc<ClientConfig>, port: u16) -> (String, ClientConnectionInfo) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream.set_nodelay(true).unwrap();
    let name = ServerName::try_from("localhost".to_owned()).unwrap();
    let mut connection = ClientConnection::new(config.clone(), name).unwrap();
    while connection.is_handshaking() {
        connection.complete_io(&mut stream).unwrap();
    }
    let after_loop = (connection.wants_write(), connection.is_handshaking());
    let mut tls = StreamOwned::new(connection, stream);
    tls.write_all(b"GET / HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n")
        .unwrap();
    tls.flush().unwrap();
    let mut answer = Vec::new();
    tls.read_to_end(&mut answer).unwrap();
    let info = ClientConnectionInfo {
        kind: tls.conn.handshake_kind(),
        version: tls.conn.protocol_version(),
        alpn: tls.conn.alpn_protocol().map(<[u8]>::to_vec),
        wants_write_after_loop: after_loop.0,
    };
    (String::from_utf8_lossy(&answer).into_owned(), info)
}

#[derive(Debug)]
struct ClientConnectionInfo {
    kind: Option<HandshakeKind>,
    version: Option<ProtocolVersion>,
    alpn: Option<Vec<u8>>,
    wants_write_after_loop: bool,
}

#[test]
fn a_completed_handshake_then_the_request() {
    let (port, seen) = tls_server();
    let config = client_config();
    let (answer, first) = handshake_then_ask(&config, port);
    println!("first: {first:?}");
    assert!(answer.ends_with("\r\n\r\nok"), "{answer}");
    assert_eq!(first.kind, Some(HandshakeKind::Full));
    assert_eq!(first.version, Some(ProtocolVersion::TLSv1_3));
    assert_eq!(first.alpn, None);
    assert!(!first.wants_write_after_loop);
    // The tickets the server sent after the handshake were taken in while
    // the answer was read: the next connection resumes.
    let (answer, second) = handshake_then_ask(&config, port);
    println!("second: {second:?}");
    assert!(answer.ends_with("\r\n\r\nok"), "{answer}");
    assert_eq!(second.kind, Some(HandshakeKind::Resumed));
    std::thread::sleep(Duration::from_millis(200));
    let seen = seen.lock().unwrap().clone();
    println!("server saw: {seen:?}");
    for one in &seen {
        assert_eq!(one.sni.as_deref(), Some("localhost"));
        assert_eq!(one.alpn, None);
        assert!(one.plaintext.starts_with(b"GET / HTTP/1.1\r\n"));
    }
}

#[test]
fn a_certificate_not_trusted_is_connect_and_nothing_reached_the_server() {
    let (port, seen) = tls_server();
    let (got, secs, cpu) = timed(&format!("https://localhost:{port}/x"), &limits(5));
    expect_connect("an untrusted certificate", &got, secs, cpu);
    std::thread::sleep(Duration::from_millis(300));
    let seen = seen.lock().unwrap().clone();
    println!("server saw: {seen:?}");
    assert_eq!(seen.len(), 1);
    assert!(seen[0].plaintext.is_empty(), "{seen:?}");
}

#[test]
fn a_peer_that_never_answers_is_connect_after_the_read_timeout() {
    let port = front(|mut stream| {
        read_hello(&mut stream);
        std::thread::sleep(Duration::from_secs(10));
    });
    let (got, secs, cpu) = timed(&format!("https://127.0.0.1:{port}/x"), &limits(1));
    expect_connect("silent", &got, secs, cpu);
    assert!(secs < 3.0, "{secs}");
}

#[test]
fn a_peer_that_closes_mid_handshake_is_connect() {
    let port = front(|mut stream| read_hello(&mut stream));
    let (got, secs, cpu) = timed(&format!("https://127.0.0.1:{port}/x"), &limits(5));
    expect_connect("closed", &got, secs, cpu);
    assert!(secs < 1.0, "{secs}");
}

#[test]
fn a_peer_that_drips_a_record_is_connect_after_it_stops() {
    let port = front(|mut stream| {
        read_hello(&mut stream);
        // The start of a handshake record, a byte at a time, then nothing.
        for b in [0x16u8, 0x03, 0x03, 0x00, 0x7a, 0x02, 0x00, 0x00] {
            std::thread::sleep(Duration::from_millis(300));
            if stream.write_all(&[b]).is_err() {
                return;
            }
        }
        std::thread::sleep(Duration::from_secs(10));
    });
    let (got, secs, cpu) = timed(&format!("https://127.0.0.1:{port}/x"), &limits(1));
    expect_connect("dripped", &got, secs, cpu);
    assert!(secs < 6.0, "{secs}");
}

#[test]
fn warning_alerts_before_the_server_hello_do_not_spin() {
    // A warning close_notify, which rustls takes before the version is
    // agreed (it honours close_notify only once traffic may flow), then
    // silence: three of them, and then ten.
    fn alerts(stream: &mut TcpStream, n: usize) {
        read_hello(stream);
        for _ in 0..n {
            let _ = stream.write_all(&[0x15, 0x03, 0x03, 0x00, 0x02, 0x01, 0x00]);
        }
        std::thread::sleep(Duration::from_secs(10));
    }
    let three = front(|mut s| alerts(&mut s, 3));
    let (got, secs, cpu) = timed(&format!("https://127.0.0.1:{three}/x"), &limits(1));
    expect_connect("three warning alerts", &got, secs, cpu);
    assert!(secs < 3.0, "{secs}");
    let ten = front(|mut s| alerts(&mut s, 10));
    let (got, secs, cpu) = timed(&format!("https://127.0.0.1:{ten}/x"), &limits(1));
    expect_connect("ten warning alerts", &got, secs, cpu);
}

#[test]
fn a_server_speaking_only_tls_1_2() {
    // Seen in passing: the client offers TLS 1.3 only, since rustls's
    // `tls12` feature is not enabled. Needs openssl.
    let dir = std::env::temp_dir().join(format!("review15-tls12-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pem = |der: &str, label: &str| {
        use std::fmt::Write as _;
        let b64 = base64(&unhex(der));
        let mut out = format!("-----BEGIN {label}-----\n");
        for line in b64.as_bytes().chunks(64) {
            writeln!(out, "{}", std::str::from_utf8(line).unwrap()).unwrap();
        }
        writeln!(out, "-----END {label}-----").unwrap();
        out
    };
    std::fs::write(dir.join("cert.pem"), pem(LEAF, "CERTIFICATE")).unwrap();
    std::fs::write(dir.join("key.pem"), pem(LEAF_KEY, "PRIVATE KEY")).unwrap();
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let Ok(mut server) = std::process::Command::new("openssl")
        .args(["s_server", "-quiet", "-tls1_2", "-accept"])
        .arg(port.to_string())
        .arg("-cert")
        .arg(dir.join("cert.pem"))
        .arg("-key")
        .arg(dir.join("key.pem"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        println!("no openssl");
        return;
    };
    std::thread::sleep(Duration::from_millis(700));
    let (got, secs, cpu) = timed(&format!("https://localhost:{port}/x"), &limits(5));
    let _ = server.kill();
    let _ = std::fs::remove_dir_all(&dir);
    println!("TLS 1.2 only: {got:?} after {secs:.2} s, {cpu} CPU ticks");
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(T[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}
