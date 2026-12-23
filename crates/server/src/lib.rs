//! The server.
//!
//! Two halves. `respond` turns one request into one response by asking the
//! store; it touches no socket, so it can be tested with plain values and
//! driven by anything. `serve` is the listener that drives it on an
//! operating system: one thread for each connection, blocking reads and
//! writes, and no timers of its own.
//!
//! Anyone may read what is public: the repo as a CAR file, single records
//! and listings as JSON, proofs, blobs, and the stream of changes. An app
//! someone is signed in to, with an app password or with OAuth,
//! may write for them, and have its other requests passed on to the
//! services that answer those.

mod oauth;
pub mod plc_directory;
mod respond;
mod serve;
mod space;

pub use oauth::{Ask, MAX_TOLD, Outside, Told, Trouble, Wanted};
pub use respond::{
    App, Body, Config, Events, Response, refusal, respond, write_response_head,
    write_whole_response,
};
pub use serve::{Limits, serve};
