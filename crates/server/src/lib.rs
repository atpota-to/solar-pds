//! The server.
//!
//! Two halves. [`respond`] turns one request into one response by asking the
//! store; it touches no socket, so it can be tested with plain values and
//! driven by anything. [`serve`] is the listener that drives it on an
//! operating system: one thread for each connection, blocking reads and
//! writes, and no timers of its own.
//!
//! What it serves so far is what can be read without signing in: the repo
//! as a CAR file, single records and listings as JSON, proofs, and the few
//! calls relays and indexers use to see what is hosted here.

pub mod plc_directory;
mod respond;
mod serve;

pub use respond::{
    App, Body, Config, Events, Response, refusal, respond, write_response_head,
    write_whole_response,
};
pub use serve::{Limits, serve};
