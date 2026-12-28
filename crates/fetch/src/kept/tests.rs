//! Kept connections against stand-ins on this machine, which count the connections that are
//! made to them and end those they have in every way that one can end.

use super::*;
use crate::MAX_LOOKUPS;
use crate::deadline::{Lookups, Pace, Timed, timed_out};
use crate::stand_in::{Accepted, accept_tls, server_tls, test_tls};
use socket2::{Domain, SockRef, Socket, Type};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, mpsc};
use std::thread::spawn;

/// How long anything here may take that is sure to come.
const PATIENCE: Duration = Duration::from_secs(60);

/// An answer after which the connection stays.
const HI: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi";

/// What some services say as they close a connection on which nobody has asked anything for
/// long enough.
const LATE: &[u8] =
    b"HTTP/1.1 408 Request Timeout\r\nconnection: close\r\ncontent-length: 4\r\n\r\nlate";

/// What a stand-in does with a request: what it says, if anything, and whether it then waits
/// for the next one or closes the connection.
struct Does(Vec<u8>, bool);

fn stays(says: impl Into<Vec<u8>>) -> Does {
    Does(says.into(), true)
}

fn ends(says: impl Into<Vec<u8>>) -> Does {
    Does(says.into(), false)
}

/// A server on this machine that any name leads to.
struct Stand {
    /// `http` or `https`.
    scheme: &'static str,
    port: u16,
    /// How many connections have been made to it.
    connections: Arc<AtomicUsize>,
    /// The first lines of each request that has come.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Stand {
    /// `does` is told how many requests came before this one, over whichever connection, and
    /// what this one's first lines are.
    fn start(tls: bool, does: impl Fn(usize, &str) -> Does + Send + Sync + 'static) -> Stand {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        Stand::on(listener, tls, does)
    }

    fn on(
        listener: TcpListener,
        tls: bool,
        does: impl Fn(usize, &str) -> Does + Send + Sync + 'static,
    ) -> Stand {
        let stand = Stand {
            scheme: if tls { "https" } else { "http" },
            port: listener.local_addr().unwrap().port(),
            connections: Arc::default(),
            asked: Arc::default(),
        };
        let (connections, asked) = (stand.connections.clone(), stand.asked.clone());
        let (does, settings) = (Arc::new(does), server_tls());
        spawn(move || {
            loop {
                let mut stream: Box<dyn Both> = if tls {
                    Box::new(accept_tls(&listener, settings.clone()))
                } else {
                    Box::new(listener.accept().unwrap().0)
                };
                connections.fetch_add(1, Ordering::SeqCst);
                let (asked, does) = (asked.clone(), does.clone());
                spawn(move || {
                    while let Some(head) = next_request(&mut stream) {
                        let before = {
                            let mut asked = asked.lock().unwrap();
                            asked.push(head.clone());
                            asked.len() - 1
                        };
                        let Does(says, stays) = does(before, &head);
                        stream.write_all(&says).unwrap();
                        stream.flush().unwrap();
                        if !stays {
                            return;
                        }
                    }
                });
            }
        });
        stand
    }

    fn url(&self, path: &str) -> String {
        format!("{}://a.example.com:{}{path}", self.scheme, self.port)
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// A connection of either kind.
trait Both: Read + Write + Send {}
impl<T: Read + Write + Send> Both for T {}

/// A request's first lines, its body read as well, or none where the connection has ended
/// instead.
fn next_request(stream: &mut dyn Read) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let mut lines = head.lines();
    let length = lines.find_map(|line| line.strip_prefix("content-length: "));
    let length = length.map_or(0, |n| n.parse().unwrap());
    stream.read_exact(&mut vec![0; length]).unwrap();
    Some(head)
}

/// Every name leads to this machine, where the stand-ins' authority is trusted.
fn reach() -> Reach {
    Reach {
        lookup: |_, port| Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))]),
        lookups: Box::leak(Box::new(Lookups::up_to(MAX_LOOKUPS))),
        allowed: None,
        own: |_| None,
        tls: test_tls,
    }
}

/// The same with a rule for the addresses, which these are within.
fn guarded() -> Reach {
    Reach {
        allowed: Some(|_| true),
        ..reach()
    }
}

/// Limits as those of the server, for small answers.
fn limits() -> Limits {
    Limits {
        io: PATIENCE,
        max_answer: 1000,
        paced: true,
        ..Limits::default()
    }
}

fn none_kept() -> Kept {
    Kept::up_to(PATIENCE)
}

/// Sends a `GET` with a token, and gives the body of its answer as text.
fn get(kept: &Kept, url: &str, limits: &Limits) -> Result<String, Error> {
    let token = [("authorization", "Bearer token")];
    let answer = kept.request_to("GET", &target(url).unwrap(), &token, &[], limits, &reach())?;
    Ok(String::from_utf8(answer.body).unwrap())
}

/// How many are kept.
fn how_many(kept: &Kept) -> usize {
    kept.all().len()
}

/// Waits until something has come over the one connection that is kept, an end or an error
/// among it.
fn wait_for_something(kept: &Kept) {
    let mut all = kept.all();
    let timed = all[0].input.timed().unwrap();
    timed.stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let came = timed.stream.peek(&mut [0]);
    assert!(!matches!(&came, Err(e) if e.kind() == ErrorKind::WouldBlock));
}

#[test]
fn one_request_after_another_goes_over_one_connection() {
    for tls in [false, true] {
        let stand = Stand::start(tls, |_, head| {
            let path = head.split(' ').nth(1).unwrap();
            let length = path.len();
            stays(format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n{path}"
            ))
        });
        let kept = none_kept();
        for path in ["/one", "/two", "/three"] {
            assert_eq!(get(&kept, &stand.url(path), &limits()).unwrap(), path);
        }
        assert_eq!((stand.connections(), stand.asked().len()), (1, 3));
        // Nothing is said of the connection, which is how HTTP/1.1 says that it stays.
        let port = stand.port;
        for (asked, path) in stand.asked().iter().zip(["/one", "/two", "/three"]) {
            assert_eq!(
                *asked,
                format!(
                    "GET {path} HTTP/1.1\r\nhost: a.example.com:{port}\r\n\
                     user-agent: solarpds\r\nauthorization: Bearer token\r\n\r\n"
                )
            );
        }
    }
}

/// What must not be sent twice goes by itself, and so does what has a body, whatever is kept.
#[test]
fn only_a_get_without_a_body_goes_over_a_kept_one_or_leaves_one() {
    let stand = Stand::start(true, |_, head| {
        stays(if head.starts_with("HEAD") {
            &b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n"[..]
        } else {
            HI
        })
    });
    let kept = none_kept();
    let url = stand.url("/");
    let ask = |method: &str, body: &[u8]| {
        let target = target(&url).unwrap();
        let got = kept.request_to(method, &target, &[], body, &limits(), &reach());
        assert_eq!(got.unwrap().status, 200, "{method}");
    };
    for (method, body) in [
        ("POST", &b"{}"[..]),
        ("POST", b""),
        ("GET", b"{}"),
        ("HEAD", b""),
    ] {
        ask(method, body);
        assert_eq!(how_many(&kept), 0, "{method}");
    }
    assert_eq!(stand.connections(), 4);
    ask("GET", b"");
    ask("POST", b"{}");
    ask("GET", b"");
    // The second went by itself, past the one that the first and the third had.
    assert_eq!(stand.connections(), 6);
    let closing: Vec<bool> = stand
        .asked()
        .iter()
        .map(|head| head.contains("\r\nconnection: close\r\n"))
        .collect();
    assert_eq!(closing, [true, true, true, true, false, true, false]);
}

/// The first answer, and whether the connection is good for another request after it. That
/// has its own answer either way.
#[test]
fn a_connection_stays_only_after_an_answer_whose_end_is_beyond_doubt() {
    let cases: [(&[u8], bool); 29] = [
        (HI, true),
        (b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", true),
        (
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n",
            true,
        ),
        (
            b"HTTP/1.1 400 Bad Request\r\ncontent-length: 2\r\n\r\nno",
            true,
        ),
        (
            b"HTTP/1.1 200 OK\r\nconnection: keep-alive\r\ncontent-length: 2\r\n\r\nhi",
            true,
        ),
        // One in between, which is no answer yet.
        (
            b"HTTP/1.1 103 Early Hints\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi",
            true,
        ),
        // It is to be closed, or was made by who may know nothing of keeping one.
        (
            b"HTTP/1.1 200 OK\r\nConnection: Close\r\ncontent-length: 2\r\n\r\nhi",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\nconnection: x-hop, close\r\ncontent-length: 2\r\n\r\nhi",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\nconnection: x\r\nconnection: close\r\ncontent-length: 2\r\n\r\nhi",
            false,
        ),
        (b"HTTP/1.0 200 OK\r\ncontent-length: 2\r\n\r\nhi", false),
        (
            b"HTTP/1.0 200 OK\r\nconnection: keep-alive\r\ncontent-length: 2\r\n\r\nhi",
            false,
        ),
        // Two ways to tell where it ends, or one that is not the usual.
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\ntransfer-encoding: chunked\r\n\r\n\
              2\r\nhi\r\n0\r\n\r\n",
            false,
        ),
        // The same, before its last line has come.
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\ntransfer-encoding: chunked\r\n\r\n\
              2\r\nhi\r\n0\r\n",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\ncontent-length: 9\r\n\r\nhi",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\ncontent-length: 2\r\n\r\nhi",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\ntransfer-encoding: chunked\r\n\r\n\
              2\r\nhi\r\n0\r\n\r\n",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: gzip, chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n",
            false,
        ),
        // Lines after the last chunk, which are not read.
        (
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\nx: y\r\n\r\n",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n",
            false,
        ),
        // Those that have no body, some with a length all the same.
        (
            b"HTTP/1.1 101 Switching Protocols\r\ncontent-length: 0\r\n\r\n",
            false,
        ),
        (b"HTTP/1.1 204 No Content\r\n\r\n", false),
        (
            b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\n\r\n",
            false,
        ),
        (
            b"HTTP/1.1 304 Not Modified\r\ncontent-length: 5\r\n\r\n",
            false,
        ),
        // More than there should be: another answer, or the start of one.
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi\
              HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nwrong",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhiHTTP/1.1 100 Continue\r\n\r\n",
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\nx",
            false,
        ),
        // What cannot be read, or is too much.
        (b"HTTP/1.1 200 OK\r\ncontent-length: 5000\r\n\r\nxx", false),
        (
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nzz\r\n",
            false,
        ),
        (b"HTTP/1.1 200 OK\r\ncontent-length: 2x\r\n\r\nhi", false),
    ];
    for tls in [false, true] {
        for (first, good) in cases {
            let stand = Stand::start(tls, move |before, _| {
                stays(match before {
                    0 => first,
                    _ => b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\n\r\nnext",
                })
            });
            let kept = none_kept();
            let _ = get(&kept, &stand.url("/one"), &limits());
            let text = String::from_utf8_lossy(first);
            assert_eq!(how_many(&kept), usize::from(good), "{text}");
            let next = get(&kept, &stand.url("/two"), &limits());
            assert_eq!(next.unwrap(), "next", "{text}");
            let connections = if good { 1 } else { 2 };
            assert_eq!((stand.connections(), stand.asked().len()), (connections, 2));
        }
    }
}

/// Whether a connection is still good for a request once the other side has done this to it
/// while it was kept. If it is, a request does go over it.
fn is_good_after(act: impl FnOnce(Accepted) -> Option<Accepted> + Send + 'static) -> bool {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (go, told) = mpsc::channel::<()>();
    let serving = spawn(move || {
        let mut stream = accept_tls(&listener, server_tls());
        next_request(&mut stream).unwrap();
        stream.write_all(HI).unwrap();
        told.recv().unwrap();
        let mut stream = act(stream)?;
        while next_request(&mut stream).is_some() {
            stream.write_all(HI).unwrap();
        }
        Some(())
    });
    let kept = none_kept();
    let url = format!("https://a.example.com:{port}/");
    get(&kept, &url, &limits()).unwrap();
    assert_eq!(how_many(&kept), 1);
    go.send(()).unwrap();
    wait_for_something(&kept);
    // The last request was long ago. A look that was held to its time would read nothing.
    if let Some(timed) = kept.all()[0].input.timed() {
        timed.deadline = Some(Instant::now());
        timed.pace = Some(Pace::from_now(Duration::ZERO));
    }
    let target = target(&url).unwrap();
    let taken = kept.take(&target, &limits(), &reach());
    assert_eq!(how_many(&kept), 0);
    let good = taken.is_some();
    if let Some(input) = taken {
        kept.put(&target, &reach(), input);
        assert_eq!(get(&kept, &url, &limits()).unwrap(), "hi");
        assert_eq!(how_many(&kept), 1);
    }
    drop(kept);
    serving.join().unwrap();
    good
}

/// However it ends, that is seen before anything is sent over it, and so is what nobody
/// asked for.
#[test]
fn what_has_ended_or_has_something_on_it_is_not_used() {
    fn say_the_end(stream: &mut Accepted) {
        stream.conn.send_close_notify();
        stream.flush().unwrap();
    }
    assert!(!is_good_after(|mut stream| {
        say_the_end(&mut stream);
        Some(stream)
    }));
    assert!(!is_good_after(|mut stream| {
        say_the_end(&mut stream);
        None
    }));
    assert!(!is_good_after(|stream| {
        stream.sock.shutdown(Shutdown::Write).unwrap();
        Some(stream)
    }));
    // A reset.
    assert!(!is_good_after(|stream| {
        let none = Some(Duration::ZERO);
        SockRef::from(&stream.sock).set_linger(none).unwrap();
        None
    }));
    for says in [&b"x"[..], HI] {
        assert!(!is_good_after(move |mut stream| {
            stream.write_all(says).unwrap();
            Some(stream)
        }));
    }
    // What is no TLS at all.
    assert!(!is_good_after(|mut stream| {
        stream.sock.write_all(HI).unwrap();
        Some(stream)
    }));
}

/// TLS has things of its own to say at any time, which are not of the answer.
#[test]
fn a_new_key_is_no_reason_to_give_a_connection_up() {
    assert!(is_good_after(|mut stream| {
        stream.conn.refresh_traffic_keys().unwrap();
        while stream.conn.wants_write() {
            stream.conn.write_tls(&mut stream.sock).unwrap();
        }
        Some(stream)
    }));
}

/// Whatever time the last request had, and whether that is over.
#[test]
fn the_time_of_the_last_request_does_not_count_for_the_next() {
    let stand = Stand::start(true, |_, _| stays(HI));
    let kept = none_kept();
    let by_a_deadline = Limits {
        deadline: Some(Instant::now() + PATIENCE),
        ..limits()
    };
    let without_a_pace = Limits {
        paced: false,
        ..limits()
    };
    for limits in [limits(), by_a_deadline, without_a_pace, limits()] {
        assert_eq!(get(&kept, &stand.url("/"), &limits).unwrap(), "hi");
        assert_eq!(how_many(&kept), 1);
        // As if that request had been long ago.
        let mut all = kept.all();
        all[0].input.timed().unwrap().deadline = Some(Instant::now());
    }
    assert_eq!(stand.connections(), 1);
}

/// The other side can close a connection just as the next request goes out. That is asked
/// once more, word for word and at once, and whoever asked hears nothing of it.
#[test]
fn one_that_ends_as_it_is_asked_is_asked_once_more_on_a_new_connection() {
    let mut fastest = PATIENCE;
    for (tls, says) in [(false, &b""[..]), (true, b""), (false, LATE), (true, LATE)] {
        let stand = Stand::start(tls, move |before, _| match before {
            1 => ends(says),
            _ => stays(HI),
        });
        let kept = none_kept();
        let began = Instant::now();
        for path in ["/one", "/two", "/three"] {
            assert_eq!(get(&kept, &stand.url(path), &limits()).unwrap(), "hi");
        }
        fastest = fastest.min(began.elapsed());
        let asked = stand.asked();
        assert_eq!((stand.connections(), asked.len()), (2, 4));
        assert!(asked[1].starts_with("GET /two "));
        assert_eq!(asked[1], asked[2]);
    }
    assert!(fastest < Duration::from_secs(1), "{fastest:?}");
}

/// Over a new connection a 408 is an answer like any other.
#[test]
fn a_408_that_comes_twice_is_passed_on() {
    let stand = Stand::start(true, |before, _| match before {
        0 => stays(HI),
        _ => ends(LATE),
    });
    let kept = none_kept();
    get(&kept, &stand.url("/one"), &limits()).unwrap();
    assert_eq!(get(&kept, &stand.url("/two"), &limits()).unwrap(), "late");
    assert_eq!((stand.connections(), stand.asked().len()), (2, 3));
}

/// Once more, and no more than that.
#[test]
fn what_fails_on_a_new_connection_is_not_asked_again() {
    for tls in [false, true] {
        let stand = Stand::start(tls, |before, _| match before {
            0 => stays(HI),
            _ => ends(b""),
        });
        let kept = none_kept();
        get(&kept, &stand.url("/one"), &limits()).unwrap();
        get(&kept, &stand.url("/two"), &limits()).unwrap_err();
        assert_eq!((stand.connections(), stand.asked().len()), (2, 3));
        get(&kept, &stand.url("/three"), &limits()).unwrap_err();
        assert_eq!((stand.connections(), stand.asked().len()), (3, 4));
        assert_eq!(how_many(&kept), 0);
    }
}

#[test]
fn an_answer_that_has_begun_is_not_asked_for_again() {
    let parts: [&[u8]; 4] = [
        b"H",
        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n2\r\nh",
        b"HTTP/1.1 103 Early Hints\r\n\r\n",
    ];
    for tls in [false, true] {
        for part in parts {
            let stand = Stand::start(tls, move |before, _| match before {
                0 => stays(HI),
                _ => ends(part),
            });
            let kept = none_kept();
            get(&kept, &stand.url("/one"), &limits()).unwrap();
            get(&kept, &stand.url("/two"), &limits()).unwrap_err();
            assert_eq!((stand.connections(), stand.asked().len()), (1, 2));
            assert_eq!(how_many(&kept), 0);
        }
    }
}

/// Nor is one that has not begun when the wait for it is over: whoever asked has waited
/// long enough. The wait is that of this request and not of the one before.
#[test]
fn a_wait_that_ran_out_is_not_begun_again() {
    for paced in [false, true] {
        let stand = Stand::start(true, |before, _| stays(if before == 0 { HI } else { b"" }));
        let kept = none_kept();
        get(&kept, &stand.url("/one"), &limits()).unwrap();
        let short = Limits {
            io: Duration::from_millis(300),
            paced,
            ..limits()
        };
        let began = Instant::now();
        let e = get(&kept, &stand.url("/two"), &short).unwrap_err();
        assert!(began.elapsed() < PATIENCE / 2);
        assert_eq!(e.to_string(), "no answer in time");
        assert_eq!((stand.connections(), stand.asked().len()), (1, 2));
        assert_eq!(how_many(&kept), 0);
    }
}

/// Nor does an answer that has begun have for ever, over a used connection no more than over
/// a new one: it has a pace to keep, or a moment to be over.
#[test]
fn an_answer_that_drips_over_a_used_one_is_given_up_on() {
    for paced in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            next_request(&mut stream).unwrap();
            stream.write_all(HI).unwrap();
            next_request(&mut stream).unwrap();
            let head = b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\n\r\n";
            stream.write_all(head).unwrap();
            // It would be there after ten seconds.
            while stream.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let kept = none_kept();
        let url = format!("http://a.example.com:{port}/");
        get(&kept, &url, &limits()).unwrap();
        let second = Duration::from_secs(1);
        let short = if paced {
            Limits {
                io: second,
                ..limits()
            }
        } else {
            Limits {
                deadline: Some(Instant::now() + second),
                paced: false,
                ..limits()
            }
        };
        let e = get(&kept, &url, &short).unwrap_err();
        assert_eq!(e.to_string(), "no answer in time", "{paced}");
    }
}

/// A connection over which something of TLS's own never stops coming, such as tickets: a
/// read goes on until its time is over, and has nothing for whoever asked.
struct Talks(Timed);

impl Read for Talks {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let over = self.0.deadline.expect("this would never end");
        std::thread::sleep(over.saturating_duration_since(Instant::now()));
        self.0.read(out)
    }
}

impl Write for Talks {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl ReadWrite for Talks {
    fn timed(&mut self) -> Option<&mut Timed> {
        Some(&mut self.0)
    }
}

/// The answer is here already when a connection is put away, and must not wait for that.
#[test]
fn a_service_that_never_stops_talking_holds_nobody_up_and_is_not_kept() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("http://a.example.com:{port}/");
    let stream = crate::connect(&target(&url).unwrap(), &limits(), &reach()).unwrap();
    let began = Instant::now();
    assert!(!is_ready(&mut Talks(stream), &limits()));
    assert!(began.elapsed() < PATIENCE / 2);
}

/// How long the other side may take to acknowledge what is sent, if that is said.
fn unheard(input: &mut dyn ReadWrite) -> Option<Duration> {
    let stream = &input.timed().unwrap().stream;
    SockRef::from(stream).tcp_user_timeout().unwrap()
}

/// A connection to a listener, looked at and good, and the other side's end of it.
fn looked_at() -> (Box<dyn ReadWrite>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("http://a.example.com:{port}/");
    let mut input = dial(&target(&url).unwrap(), &limits(), &reach()).unwrap();
    let (theirs, _) = listener.accept().unwrap();
    // A new one may take as long as the system likes to be heard.
    assert_eq!(unheard(&mut *input), None);
    // The waits of a used one are those of the next request.
    let next = Limits {
        io: PATIENCE / 2,
        ..limits()
    };
    assert!(is_ready(&mut *input, &next));
    let stream = &input.timed().unwrap().stream;
    assert_eq!(stream.read_timeout().unwrap(), Some(next.io));
    assert_eq!(stream.write_timeout().unwrap(), Some(next.io));
    assert_eq!(unheard(&mut *input), Some(Duration::from_secs(5)));
    (input, theirs)
}

/// A connection can end between the look at it and the request, and the system has several
/// names for what then fails.
#[test]
fn whatever_the_end_is_called_the_request_is_sent_again() {
    for (reset, told) in [(false, false), (true, false), (true, true)] {
        let (mut input, theirs) = looked_at();
        if reset {
            let none = Some(Duration::ZERO);
            SockRef::from(&theirs).set_linger(none).unwrap();
        }
        drop(theirs);
        // Once somebody has been told of a reset, what is sent finds a broken pipe.
        let stream = &input.timed().unwrap().stream;
        while told && stream.take_error().unwrap().is_none() {
            std::thread::yield_now();
        }
        let url = target("http://a.example.com/").unwrap();
        let request = b"GET / HTTP/1.1\r\n\r\n";
        let failed = ask(&mut *input, request, None, &url, &limits(), &reach());
        let e = failed.err().unwrap();
        assert!(is_to_be_repeated(&mut *input, &e), "{e:?}");
    }
    // Linux's numbers for a broken pipe, a reset, what nobody acknowledged and a host that
    // cannot be reached. What this program calls late has none.
    let (mut input, _theirs) = looked_at();
    let mut again = |e| is_to_be_repeated(&mut *input, &Error::Io(e));
    for number in [32, 104, 110, 113] {
        assert!(again(io::Error::from_raw_os_error(number)), "{number}");
    }
    assert!(!again(timed_out()));
    assert!(!again(ErrorKind::WouldBlock.into()));
}

/// Where nobody is there any more, nothing comes back, not even that. The stand-in for that
/// is one that takes nothing in: its machine has room for a few KiB, and what is sent is more.
/// It is asked again long before the wait for an answer is over.
#[test]
fn what_nobody_acknowledges_is_sent_again_after_seconds() {
    let listener = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    listener.set_recv_buffer_size(4096).unwrap();
    let any = SocketAddr::from(([127, 0, 0, 1], 0));
    listener.bind(&any.into()).unwrap();
    listener.listen(8).unwrap();
    let listener = TcpListener::from(listener);
    let port = listener.local_addr().unwrap().port();
    let serving = spawn(move || {
        let (mut first, _) = listener.accept().unwrap();
        next_request(&mut first).unwrap();
        first.write_all(HI).unwrap();
        // It stays open, and nobody reads from it.
        let (mut second, _) = listener.accept().unwrap();
        let (mut piece, mut end) = (vec![0; 64 * 1024], Vec::new());
        while !end.ends_with(b"\r\n\r\n") {
            let n = second.read(&mut piece).unwrap();
            end.extend_from_slice(&piece[..n]);
            end.drain(..end.len().saturating_sub(4));
        }
        second.write_all(HI).unwrap();
        // The first is still there, with what did come.
        drop(first);
    });
    let kept = none_kept();
    let url = format!("http://a.example.com:{port}/");
    get(&kept, &url, &limits()).unwrap();
    // It has been looked at and got ready already, which is also what gives its room back.
    assert_eq!(unheard(&mut *kept.all()[0].input), Some(UNHEARD));
    let long = "x".repeat(8 * 1024 * 1024);
    let began = Instant::now();
    let answer = kept.request_to(
        "GET",
        &target(&url).unwrap(),
        &[("x-long", &long)],
        &[],
        &limits(),
        &reach(),
    );
    let took = began.elapsed();
    assert_eq!(answer.unwrap().body, b"hi");
    assert!(took >= UNHEARD, "{took:?}");
    assert!(took < PATIENCE / 2, "{took:?}");
    serving.join().unwrap();
}

/// The next of a wave needs no new connection as long as four are enough for it.
#[test]
fn never_more_than_four_are_kept() {
    let (six, four) = (Barrier::new(6), Barrier::new(4));
    // Nobody is answered until all of a wave have asked.
    let stand = Stand::start(true, move |before, _| {
        if before < 6 {
            six.wait();
        } else if before < 18 {
            four.wait();
        }
        stays(HI)
    });
    let kept = none_kept();
    let wave = |of: usize| {
        std::thread::scope(|scope| {
            for _ in 0..of {
                scope.spawn(|| get(&kept, &stand.url("/"), &limits()).unwrap());
            }
        });
    };
    wave(6);
    assert_eq!((stand.connections(), how_many(&kept)), (6, 4));
    for _ in 0..3 {
        wave(4);
        assert_eq!((stand.connections(), how_many(&kept)), (6, 4));
    }
    // Who asks alone has the one used last, so that the others grow old and are closed.
    let since = || -> Vec<Instant> { kept.all().iter().map(|idle| idle.since).collect() };
    let before = since();
    get(&kept, &stand.url("/"), &limits()).unwrap();
    assert_eq!((stand.connections(), how_many(&kept)), (6, 4));
    assert_eq!(since()[..3], before[..3]);
    // They are four in all, wherever they lead. The one that waited longest goes.
    let before = since();
    let other = Stand::start(false, |_, _| stays(HI));
    for _ in 0..2 {
        get(&kept, &other.url("/"), &limits()).unwrap();
        assert_eq!((other.connections(), how_many(&kept)), (1, 4));
        assert_eq!(since()[..3], before[1..]);
    }
}

/// What is wrong with one of them is most likely wrong with them all, whether it ended or
/// nobody answers on it any more. Were those kept, each would cost somebody a whole wait.
#[test]
fn when_one_fails_the_others_are_closed_too() {
    for repeated in [true, false] {
        let two = Barrier::new(2);
        let stand = Stand::start(true, move |before, _| match before {
            0 | 1 => {
                two.wait();
                stays(HI)
            }
            2 => Does(Vec::new(), !repeated),
            _ => stays(HI),
        });
        let kept = none_kept();
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| get(&kept, &stand.url("/"), &limits()).unwrap());
            }
        });
        assert_eq!((stand.connections(), how_many(&kept)), (2, 2));
        let mut next = limits();
        if !repeated {
            next.io = Duration::from_millis(300);
        }
        let got = get(&kept, &stand.url("/"), &next);
        assert_eq!(got.is_ok(), repeated);
        assert_eq!(how_many(&kept), usize::from(repeated));
        get(&kept, &stand.url("/"), &limits()).unwrap();
        assert_eq!((stand.connections(), how_many(&kept)), (3, 1));
    }
}

/// But for one that a stranger may have put up, which can fail as often as it likes: that
/// closes those of such services, and never the ones to the services of the owner's choice.
#[test]
fn a_strangers_service_that_fails_has_no_other_opened_anew() {
    let guarded = guarded();
    for says in [&b""[..], LATE] {
        let (owners, strangers) = (
            Stand::start(true, |_, _| stays(HI)),
            Stand::start(true, |_, _| stays(HI)),
        );
        let fails = Stand::start(true, move |before, _| match before {
            0 => stays(HI),
            _ => ends(says),
        });
        let kept = none_kept();
        let ask = |stand: &Stand, reach: &Reach| {
            let url = stand.url("/");
            let target = target(&url).unwrap();
            let _ = kept.request_to("GET", &target, &[], &[], &limits(), reach);
        };
        ask(&owners, &reach());
        ask(&strangers, &guarded);
        ask(&fails, &guarded);
        assert_eq!(how_many(&kept), 3);
        ask(&fails, &guarded);
        assert_eq!((fails.connections(), how_many(&kept)), (2, 1));
        ask(&owners, &reach());
        ask(&strangers, &guarded);
        assert_eq!((owners.connections(), strangers.connections()), (1, 2));
    }
    // One of the owner's that fails has all of them closed: it may well be this home that has
    // a new address.
    let fails = Stand::start(true, |before, _| match before {
        0 => stays(HI),
        _ => ends(""),
    });
    let strangers = Stand::start(true, |_, _| stays(HI));
    let kept = none_kept();
    let url = strangers.url("/");
    let target = target(&url).unwrap();
    let got = kept.request_to("GET", &target, &[], &[], &limits(), &guarded);
    assert_eq!(got.unwrap().status, 200);
    get(&kept, &fails.url("/"), &limits()).unwrap();
    assert_eq!(how_many(&kept), 2);
    get(&kept, &fails.url("/"), &limits()).unwrap_err();
    assert_eq!(how_many(&kept), 0);
}

/// A connection leads to one place: a name, a port, and with TLS or without.
#[test]
fn another_place_never_gets_a_connection_that_leads_elsewhere() {
    for tls in [false, true] {
        let stand = Stand::start(tls, |_, _| stays(HI));
        let kept = none_kept();
        let url = stand.url("/");
        get(&kept, &url, &limits()).unwrap();
        // Another name for the same machine, which could be somebody else's there.
        let named = url.replace("a.example", "b.example");
        get(&kept, &named, &limits()).unwrap();
        assert_eq!((stand.connections(), how_many(&kept)), (2, 2));
        let another = Stand::start(tls, |_, _| stays(HI));
        get(&kept, &another.url("/"), &limits()).unwrap();
        assert_eq!((stand.connections(), another.connections()), (2, 1));
        // The other way to speak to the same port, which nobody there does.
        let (from, to) = if tls {
            ("https", "http")
        } else {
            ("http", "https")
        };
        let otherwise = url.replacen(from, to, 1);
        let short = Limits {
            io: Duration::from_secs(2),
            ..limits()
        };
        get(&kept, &otherwise, &short).unwrap_err();
        assert_eq!((stand.connections(), how_many(&kept)), (3, 3));
        // Each is still there for its own.
        for url in [url, named, another.url("/")] {
            get(&kept, &url, &limits()).unwrap();
        }
        assert_eq!((stand.connections(), another.connections()), (3, 1));
    }
}

/// Nor does whoever may only go where anyone could get one that was opened without that
/// bound, or the other way about, though both lead to one name and port.
#[test]
fn a_connection_opened_under_one_rule_is_never_used_under_the_other() {
    let stand = Stand::start(true, |_, _| stays(HI));
    let kept = none_kept();
    let url = stand.url("/");
    let guarded = guarded();
    let get = |reach: &Reach| {
        let target = target(&url).unwrap();
        let got = kept.request_to("GET", &target, &[], &[], &limits(), reach);
        assert_eq!(got.unwrap().status, 200);
        (stand.connections(), how_many(&kept))
    };
    assert_eq!(get(&reach()), (1, 1));
    assert_eq!(get(&guarded), (2, 2));
    // Each is still there for its own, whichever was used last.
    for rule in [&guarded, &reach(), &reach(), &guarded] {
        assert_eq!(get(rule), (2, 2));
    }
    // With only the other kind there, a new one is opened, whichever is there.
    for (there, asks) in [(guarded.allowed, None), (None, guarded.allowed)] {
        kept.all().clear();
        let before = stand.connections();
        for allowed in [there, asks] {
            get(&Reach { allowed, ..reach() });
        }
        assert_eq!(stand.connections(), before + 2);
    }
}

/// What whoever has a DID wrote in its document is asked only where anyone could go, over
/// kept connections too, and a long question is no reason to refuse it.
#[test]
fn an_address_a_stranger_gave_is_held_to_the_bounds_for_those() {
    let kept = none_kept();
    let ask = |url: &str, limits: &Limits| {
        let got = kept.request_public("GET", url, &[], &[], limits);
        got.unwrap_err()
    };
    for url in [
        "http://a.example.com/",
        "https://a.example.com:8443/",
        "https://127.0.0.1/",
        "https://localhost/",
        "https://printer.local/",
    ] {
        let why = ask(url, &limits());
        assert!(matches!(why, Error::NotPublic(_)), "{url}: {why:?}");
    }
    // Were the length a reason to refuse it, that would be `Url`. The time is over before a
    // name is looked up, so nobody is asked.
    let long = format!("https://a.example.com/?uris={}", "a".repeat(8000));
    let over = Limits {
        deadline: Some(Instant::now()),
        ..limits()
    };
    let why = ask(&long, &over);
    assert!(matches!(why, Error::Connect(_)), "{why:?}");
}

/// Whether an address is asked within those bounds shows in which connection is used, with one
/// opened under each rule. Both are said to be for a name that nobody has to look up.
#[test]
fn whoever_asks_for_a_stranger_is_given_only_what_was_opened_within_bounds() {
    let kept = none_kept();
    let stands = [(reach(), &b"open"[..]), (guarded(), b"held")].map(|(reach, says)| {
        let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", says.len());
        let stand = Stand::start(true, move |_, _| stays([head.as_bytes(), says].concat()));
        let url = stand.url("/");
        let target = target(&url).unwrap();
        let got = kept.request_to("GET", &target, &[], &[], &limits(), &reach);
        assert_eq!(got.unwrap().body, says);
        stand
    });
    for idle in &mut *kept.all() {
        idle.port = 443;
    }
    let url = "https://a.example.com/";
    for _ in 0..2 {
        let got = kept.request_public("GET", url, &[], &[], &limits());
        assert_eq!(got.unwrap().body, b"held");
        let got = kept.request("GET", url, &[], &[], &limits());
        assert_eq!(got.unwrap().body, b"open");
    }
    assert_eq!(stands.map(|stand| stand.connections()), [1, 1]);
}

/// Nobody uses one that has waited for too long, and whoever comes by has it closed.
#[test]
fn one_that_nobody_uses_is_closed_after_a_while() {
    let stand = Stand::start(true, |_, _| stays(HI));
    let kept = none_kept();
    let get = || get(&kept, &stand.url("/"), &limits()).unwrap();
    let long_ago = || {
        for idle in kept.all().iter_mut() {
            idle.since = idle.since.checked_sub(PATIENCE).unwrap();
        }
    };
    let before = Instant::now();
    get();
    kept.tidy();
    assert_eq!(how_many(&kept), 1);
    assert!(kept.all()[0].since >= before);
    long_ago();
    kept.tidy();
    assert_eq!(how_many(&kept), 0);
    get();
    assert_eq!(stand.connections(), 2);
    long_ago();
    get();
    assert_eq!((stand.connections(), how_many(&kept)), (3, 1));
    // Also by a request that has no use for it.
    long_ago();
    let url = stand.url("/");
    let there = target(&url).unwrap();
    let posted = kept.request_to("POST", &there, &[], b"{}", &limits(), &reach());
    assert_eq!(posted.unwrap().status, 200);
    assert_eq!((stand.connections(), how_many(&kept)), (4, 0));
}

/// Four at a time over and over, to a stand-in that closes every fifth connection right
/// after it has answered, as at the end of a wait of its own: each has its own answer.
#[test]
fn of_many_at_once_each_has_its_own_answer() {
    const EACH: usize = 100;
    let stand = Stand::start(true, |before, head| {
        let path = head.split(' ').nth(1).unwrap();
        let length = path.len();
        let says = format!("HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n{path}");
        if before % 5 == 4 {
            ends(says)
        } else {
            stays(says)
        }
    });
    let kept = none_kept();
    std::thread::scope(|scope| {
        for who in 0..4 {
            let (kept, stand) = (&kept, &stand);
            scope.spawn(move || {
                for n in 0..EACH {
                    let path = format!("/{who}/{n}");
                    let got = get(kept, &stand.url(&path), &limits());
                    assert_eq!(got.unwrap(), path);
                }
            });
        }
    });
    let (connections, asked) = (stand.connections(), stand.asked().len());
    assert!(asked >= 4 * EACH, "{asked}");
    // Each fifth answer costs one, and each failure the three that were kept beside it.
    assert!(connections < 4 * EACH * 9 / 10, "{connections} for {asked}");
}
