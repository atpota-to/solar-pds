//! The listener: connections in, responses out.
//!
//! One thread serves each connection, with ordinary blocking reads and
//! writes. While nothing is asked of the server every thread is asleep in
//! the kernel, waiting on its socket, and the process does not run at all:
//! there is no timer, no polling and nothing to wake it but a packet.
//!
//! The limits below are what keep a careless or hostile client from taking
//! more than its share: a cap on connections, on the size of a request's
//! head, and on how long each step may take.

use crate::respond::{App, Body, Response, refusal, respond};
use solarpds_http::{Head, Length, begin_chunk, end_chunk, parse, write_head, write_last_chunk};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The bounds a connection is held to.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Connections served at once. One more is told the server is busy and
    /// closed.
    pub max_connections: usize,
    /// The largest head a request may have, in bytes.
    pub max_head: usize,
    /// How long a connection may sit with no request on it before it is
    /// closed.
    pub idle: Duration,
    /// How long a request's head may take to arrive, from its first byte.
    pub head: Duration,
    /// How long the client may take to accept each 64 KiB of a response.
    /// One that reads more slowly than that is given up on. It is a rate
    /// and not a pause between bytes, because a client that takes a few
    /// bytes now and then is never quite stalled and would otherwise hold
    /// its connection for ever.
    pub write: Duration,
    /// About how many bytes of a repo export to read from the store and
    /// send at a time.
    pub piece: usize,
    /// Stack for each connection's thread, in bytes.
    pub stack: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_connections: 64,
            max_head: 16 * 1024,
            idle: Duration::from_secs(120),
            head: Duration::from_secs(30),
            write: Duration::from_secs(30),
            piece: 64 * 1024,
            stack: 256 * 1024,
        }
    }
}

struct Shared {
    app: Mutex<App>,
    limits: Limits,
    open: AtomicUsize,
}

impl Shared {
    /// The store is used by one thread at a time. A handler that panicked
    /// while holding it left nothing half done that the next would trip
    /// on: the store's own transactions see to that.
    fn app(&self) -> MutexGuard<'_, App> {
        self.app.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Gives a connection's place back when its thread ends, however it ends.
struct Place(Arc<Shared>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Serves connections arriving on `listener` until the process ends.
///
/// Returns only if the listener itself fails.
pub fn serve(listener: TcpListener, app: App, limits: Limits) -> io::Error {
    let shared = Arc::new(Shared {
        app: Mutex::new(app),
        limits,
        open: AtomicUsize::new(0),
    });
    let mut failures = 0u32;
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            // A connection that went away before it was picked up.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionAborted | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(e) => {
                // Most likely out of file descriptors. Trying again at once
                // would spin, so wait for some to be given back. If it goes
                // on failing the listener itself is broken, and whatever
                // started this process is better placed to start it again.
                failures += 1;
                if failures > 50 {
                    return e;
                }
                eprintln!("solarpds: accepting a connection: {e}");
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        };
        failures = 0;
        if shared.open.fetch_add(1, Ordering::Relaxed) >= shared.limits.max_connections {
            let place = Place(shared.clone());
            busy(stream);
            drop(place);
            continue;
        }
        let place = Place(shared.clone());
        let spawned = std::thread::Builder::new()
            .name("connection".into())
            .stack_size(shared.limits.stack)
            .spawn(move || {
                // Errors here are the client's connection failing, which is
                // the client's business.
                let _ = connection(stream, &place.0);
            });
        if let Err(e) = spawned {
            eprintln!("solarpds: starting a thread: {e}");
        }
    }
}

/// Tells a client there is no room, without letting it hold anything up.
fn busy(mut stream: TcpStream) {
    let response = refusal(503, "ServiceUnavailable", "Too many connections");
    let mut out = Vec::new();
    if let Body::Bytes(body) = &response.body
        && whole(&mut out, &response, body, false, false).is_ok()
    {
        // This runs on the thread that accepts connections, so it must
        // not wait. A new connection has room for a few hundred bytes; if
        // this one somehow has not, it goes without.
        let _ = stream.set_nonblocking(true);
        let _ = stream.write(&out);
    }
}

fn now() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// Writes a response's head into `out`. Returns how long it is.
fn head(
    out: &mut Vec<u8>,
    response: &Response,
    length: Length,
    keep_alive: bool,
) -> io::Result<usize> {
    let headers: Vec<(&str, &str)> = response
        .headers
        .iter()
        .map(|(name, value)| (*name, value.as_ref()))
        .collect();
    let start = out.len();
    let written = write_head(
        out,
        &Head {
            status: response.status,
            length,
            keep_alive,
            date: now(),
            headers: &headers,
        },
    );
    if !written {
        return Err(io::Error::other("a response header could not be written"));
    }
    Ok(out.len() - start)
}

/// Writes a response whose body is all in hand into `out`.
fn whole(
    out: &mut Vec<u8>,
    response: &Response,
    body: &[u8],
    keep_alive: bool,
    head_only: bool,
) -> io::Result<()> {
    // The statuses that never have a body are sent with no length either.
    let length = match response.status {
        204 | 304 => Length::Absent,
        _ => Length::Known(body.len() as u64),
    };
    head(out, response, length, keep_alive)?;
    if !head_only && length != Length::Absent {
        out.extend_from_slice(body);
    }
    Ok(())
}

/// What became of a wait for a request.
enum Next {
    /// A response to send, how much input the request used, and what the
    /// request said about itself.
    Respond {
        response: Response,
        used: usize,
        head_only: bool,
        keep_alive: bool,
        http11: bool,
    },
    /// The request was no good. Send this and close.
    Refuse(Response),
    /// The connection is finished with, and there is nothing to send.
    Close,
}

/// Reads until `buf` holds the head of a request, and answers it.
fn next(stream: &mut TcpStream, buf: &mut Vec<u8>, shared: &Shared) -> io::Result<Next> {
    let limits = &shared.limits;
    // If part of a request is already here, its time has started.
    let mut began = (!buf.is_empty()).then(Instant::now);
    loop {
        match parse(buf, limits.max_head) {
            Ok(Some((request, used))) => {
                let response = respond(&shared.app(), &request);
                return Ok(Next::Respond {
                    response,
                    used,
                    head_only: request.method == "HEAD",
                    // A body is never read here, so what follows a request
                    // that has one cannot be told from the body. The
                    // connection ends with the response.
                    keep_alive: request.keep_alive && !request.has_body(),
                    http11: request.http11,
                });
            }
            Ok(None) => {}
            Err(e) => {
                return Ok(Next::Refuse(refusal(
                    e.status(),
                    "InvalidRequest",
                    &e.to_string(),
                )));
            }
        }
        let wait = match began {
            None => limits.idle,
            Some(began) => match limits.head.checked_sub(began.elapsed()) {
                Some(left) if !left.is_zero() => left,
                _ => return Ok(late()),
            },
        };
        stream.set_read_timeout(Some(wait))?;
        let mut piece = [0u8; 4096];
        match stream.read(&mut piece) {
            Ok(0) => return Ok(Next::Close),
            Ok(n) => {
                buf.extend_from_slice(piece.get(..n).unwrap_or_default());
                began.get_or_insert_with(Instant::now);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                // Nothing came in time. With no request begun that is an
                // idle connection, closed quietly.
                return Ok(if began.is_some() { late() } else { Next::Close });
            }
            Err(e) => return Err(e),
        }
    }
}

/// Writes all of `data`, giving up if the client does not take it at the
/// rate the limits ask for.
fn send(stream: &mut TcpStream, mut data: &[u8], limits: &Limits) -> io::Result<()> {
    let allowed = limits
        .write
        .saturating_mul(1 + u32::try_from(data.len() / (64 * 1024)).unwrap_or(u32::MAX - 1));
    let began = Instant::now();
    while !data.is_empty() {
        // The kernel's own timeout only covers a write that moves nothing
        // at all, so it is set afresh to what is left of the allowance.
        let left = allowed
            .checked_sub(began.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or(ErrorKind::TimedOut)?;
        stream.set_write_timeout(Some(left))?;
        match stream.write(data) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => data = data.get(n..).unwrap_or_default(),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn late() -> Next {
    Next::Refuse(refusal(
        408,
        "RequestTimeout",
        "the request took too long to arrive",
    ))
}

/// Closes a connection the client may still be writing to.
///
/// Closing with unread input makes the kernel reset the connection, and a
/// reset can overtake the response and destroy it before the client reads
/// it. So: say there is no more to come, then take in and discard what the
/// client sends for a short while, then close.
fn close_gently(stream: &mut TcpStream) {
    /// How long, in all, to go on taking input that will not be read.
    const PATIENCE: Duration = Duration::from_secs(2);
    let _ = stream.shutdown(Shutdown::Write);
    let began = Instant::now();
    let mut scrap = [0u8; 4096];
    let mut taken = 0usize;
    while taken < 256 * 1024 {
        let Some(left) = PATIENCE
            .checked_sub(began.elapsed())
            .filter(|d| !d.is_zero())
        else {
            break;
        };
        if stream.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match stream.read(&mut scrap) {
            Ok(0) | Err(_) => break,
            Ok(n) => taken += n,
        }
    }
}

fn connection(mut stream: TcpStream, shared: &Shared) -> io::Result<()> {
    let limits = &shared.limits;
    // Responses are written whole, so there is nothing to gain from the
    // kernel holding a small one back in the hope of more.
    stream.set_nodelay(true)?;
    let mut buf = Vec::new();
    let mut out = Vec::new();
    loop {
        out.clear();
        let (response, used, head_only, keep_alive, http11) =
            match next(&mut stream, &mut buf, shared)? {
                Next::Respond {
                    response,
                    used,
                    head_only,
                    keep_alive,
                    http11,
                } => (response, used, head_only, keep_alive, http11),
                Next::Refuse(response) => {
                    if let Body::Bytes(body) = &response.body {
                        whole(&mut out, &response, body, false, false)?;
                        send(&mut stream, &out, limits)?;
                    }
                    close_gently(&mut stream);
                    return Ok(());
                }
                Next::Close => return Ok(()),
            };
        buf.drain(..used.min(buf.len()));

        let keep_alive = match &response.body {
            Body::Bytes(body) => {
                whole(&mut out, &response, body, keep_alive, head_only)?;
                send(&mut stream, &out, limits)?;
                keep_alive
            }
            Body::Repo(export) => {
                // The length is not known until it has all been read, so it
                // goes out in chunks, or to an HTTP/1.0 client as a body that
                // ends with the connection.
                let length = if http11 {
                    Length::Chunked
                } else {
                    Length::UntilClose
                };
                head(&mut out, &response, length, keep_alive)?;
                if !head_only {
                    let mut export = export.clone();
                    loop {
                        let at = if http11 {
                            begin_chunk(&mut out)
                        } else {
                            out.len()
                        };
                        // The store is held for one piece at a time, never
                        // while waiting on the client.
                        let more = shared
                            .app()
                            .store()
                            .export_next(&mut export, &mut out, limits.piece)
                            // The head has gone, so there is no way left to
                            // report this but to stop short. A client sees
                            // a body that ends without its final chunk.
                            .map_err(io::Error::other)?;
                        if http11 {
                            end_chunk(&mut out, at);
                            if !more {
                                write_last_chunk(&mut out);
                            }
                        }
                        send(&mut stream, &out, limits)?;
                        out.clear();
                        if !more {
                            break;
                        }
                    }
                } else {
                    send(&mut stream, &out, limits)?;
                }
                keep_alive && http11
            }
        };
        if !keep_alive {
            close_gently(&mut stream);
            return Ok(());
        }
    }
}
