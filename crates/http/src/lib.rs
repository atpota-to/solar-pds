//! HTTP/1.1, as much of it as a small server behind a proxy needs.
//!
//! Nothing here reads or writes a socket. A caller hands in the bytes it has
//! received and gets back a request, or is told to wait for more; it hands in
//! a status and headers and gets back the bytes to send. That keeps this part
//! the same whether it runs under threads, an event loop, or a
//! microcontroller's network stack, and lets every rule be tested with plain
//! byte strings.
//!
//! The rules are stricter than the specification demands. The server sits
//! behind a proxy, and the classic way to attack that arrangement is a
//! request the proxy and the server read differently: two lengths, a length
//! and a chunked body, a line ending one of them does not count. Anything of
//! that kind is refused here, and so is anything unusual enough that
//! refusing it costs no real client anything.

#![no_std]

extern crate alloc;

mod query;
mod request;
mod response;
pub mod websocket;

pub use query::{QueryError, pairs, single};
pub use request::{Body, MAX_HEADERS, Request, RequestError, parse};
pub use response::{
    Head, Length, begin_chunk, end_chunk, http_date, write_chunk, write_head, write_last_chunk,
};
