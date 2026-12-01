//! `solarpds serve`, on tokio's single-threaded runtime.
//!
//! Everything a request is answered with comes from the same crates as the
//! real server: the parser, the handlers, the framing, the store. Only the
//! part that waits on sockets differs. It keeps the same limits, so the two
//! can be compared like for like.

use solarpds_http::{Length, begin_chunk, end_chunk, parse, write_last_chunk};
use solarpds_server::{
    App, Body, Config, Response, refusal, respond, write_response_head, write_whole_response,
};
use solarpds_store::Store;
use std::cell::Cell;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, timeout, timeout_at};

const MAX_CONNECTIONS: usize = 64;
const MAX_HEAD: usize = 16 * 1024;
const IDLE: Duration = Duration::from_secs(120);
const HEAD: Duration = Duration::from_secs(30);
const WRITE: Duration = Duration::from_secs(30);
const PIECE: usize = 64 * 1024;

fn now() -> Option<u64> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

fn timed_out() -> io::Error {
    io::ErrorKind::TimedOut.into()
}

/// Writes all of `data`, at no less than 64 KiB for every `WRITE`.
async fn send(stream: &mut TcpStream, data: &[u8]) -> io::Result<()> {
    let allowed = WRITE.saturating_mul(1 + (data.len() / (64 * 1024)) as u32);
    timeout(allowed, stream.write_all(data)).await.map_err(|_| timed_out())?
}

async fn close_gently(stream: &mut TcpStream) {
    let _ = stream.shutdown().await;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut scrap = [0u8; 4096];
    let mut taken = 0;
    while taken < 256 * 1024 {
        match timeout_at(deadline, stream.read(&mut scrap)).await {
            Ok(Ok(n)) if n > 0 => taken += n,
            _ => break,
        }
    }
}

async fn refuse(stream: &mut TcpStream, response: Response) -> io::Result<()> {
    let mut out = Vec::new();
    if let Body::Bytes(body) = &response.body {
        write_whole_response(&mut out, &response, body, false, false, now());
        send(stream, &out).await?;
    }
    close_gently(stream).await;
    Ok(())
}

async fn connection(mut stream: TcpStream, app: &App) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut buf: Vec<u8> = Vec::new();
    let mut out = Vec::new();
    loop {
        out.clear();
        let mut began = (!buf.is_empty()).then(Instant::now);
        let (response, used, head_only, keep_alive, http11) = loop {
            match parse(&buf, MAX_HEAD) {
                Ok(Some((request, used))) => {
                    break (
                        respond(app, &request),
                        used,
                        request.method == "HEAD",
                        request.keep_alive && !request.has_body(),
                        request.http11,
                    );
                }
                Ok(None) => {}
                Err(e) => {
                    let response = refusal(e.status(), "InvalidRequest", &e.to_string());
                    return refuse(&mut stream, response).await;
                }
            }
            let deadline = match began {
                None => Instant::now() + IDLE,
                Some(began) => began + HEAD,
            };
            let mut piece = [0u8; 4096];
            match timeout_at(deadline, stream.read(&mut piece)).await {
                Ok(Ok(0)) => return Ok(()),
                Ok(Ok(n)) => {
                    buf.extend_from_slice(&piece[..n]);
                    began.get_or_insert_with(Instant::now);
                }
                Ok(Err(e)) => return Err(e),
                Err(_) if began.is_some() => {
                    let late = refusal(408, "RequestTimeout", "the request took too long to arrive");
                    return refuse(&mut stream, late).await;
                }
                Err(_) => return Ok(()),
            }
        };
        buf.drain(..used.min(buf.len()));

        let keep_alive = match &response.body {
            Body::Bytes(body) => {
                write_whole_response(&mut out, &response, body, keep_alive, head_only, now());
                send(&mut stream, &out).await?;
                keep_alive
            }
            Body::Repo(export) => {
                let length = if http11 { Length::Chunked } else { Length::UntilClose };
                write_response_head(&mut out, &response, length, keep_alive, now());
                if head_only {
                    send(&mut stream, &out).await?;
                } else {
                    let mut export = export.clone();
                    loop {
                        let at = if http11 { begin_chunk(&mut out) } else { out.len() };
                        let more = app
                            .store()
                            .export_next(&mut export, &mut out, PIECE)
                            .map_err(io::Error::other)?;
                        if http11 {
                            end_chunk(&mut out, at);
                            if !more {
                                write_last_chunk(&mut out);
                            }
                        }
                        send(&mut stream, &out).await?;
                        out.clear();
                        if !more {
                            break;
                        }
                    }
                }
                keep_alive && http11
            }
        };
        if !keep_alive {
            close_gently(&mut stream).await;
            return Ok(());
        }
    }
}

async fn serve(listener: TcpListener, app: App) -> io::Error {
    let app = Rc::new(app);
    let open = Rc::new(Cell::new(0usize));
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == io::ErrorKind::ConnectionAborted => continue,
            Err(e) => return e,
        };
        if open.get() >= MAX_CONNECTIONS {
            let response = refusal(503, "ServiceUnavailable", "Too many connections");
            let mut out = Vec::new();
            if let Body::Bytes(body) = &response.body {
                write_whole_response(&mut out, &response, body, false, false, now());
                let _ = stream.try_write(&out);
            }
            continue;
        }
        open.set(open.get() + 1);
        let (app, open) = (app.clone(), open.clone());
        tokio::task::spawn_local(async move {
            let _ = connection(stream, &app).await;
            open.set(open.get() - 1);
        });
    }
}

fn main() {
    // serve <store> --hostname <name> --listen <address:port>
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, store, _, hostname, _, listen] = args.as_slice() else {
        eprintln!("usage: serve <store> --hostname <name> --listen <address:port>");
        std::process::exit(2);
    };
    assert_eq!(command, "serve");
    let mut store = Store::open_existing(Path::new(store)).expect("the store");
    if let Some(kib) = std::env::var("SOLARPDS_CACHE_KIB").ok().and_then(|v| v.parse().ok()) {
        store.set_cache_kib(kib).expect("the cache size");
    }
    let app = App::new(store, Config { hostname: hostname.clone() }).expect("the host name");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("the runtime");
    let local = tokio::task::LocalSet::new();
    let error = local.block_on(&runtime, async move {
        let listener = TcpListener::bind(listen.as_str()).await.expect("the address");
        println!("listening on {}", listener.local_addr().expect("an address"));
        serve(listener, app).await
    });
    eprintln!("the listener stopped: {error}");
    std::process::exit(1);
}
