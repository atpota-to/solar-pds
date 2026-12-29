//! The rules of atproto's OAuth, apart from any server: what makes a proof,
//! a client, a request or a scope good, and what each comes to.
//!
//! - [`jwk`] and [`jwt`] read public keys and signed tokens.
//! - [`dpop`] checks the proof that comes with each request, and makes the
//!   nonces that say a proof is fresh.
//! - [`assertion`] checks how a client that has a key says who it is.
//! - [`client`] reads a client's id and the document it names.
//! - [`params`] reads what a client asks for, and [`request`] seals it.
//! - [`tokens`] makes and reads codes and tokens, and [`session`] says what
//!   becomes of a session when one is brought.
//! - [`codes`] reads the codes of an authenticator app.
//! - [`metadata`] writes what this server says of itself.
//! - [`scope`] reads scopes and says what they allow, and
//!   [`include`](mod@include) turns a permission set into the scopes it
//!   stands for. [`space_type`] reads what may be written in a type of
//!   space, for the scopes that leave it to the type.
//!
//! Nothing here does I/O or reads a clock: the time is always given. Like
//! the crates below it, it needs no operating system.
#![no_std]

extern crate alloc;

pub mod assertion;
pub mod client;
pub mod codes;
pub mod dpop;
pub mod include;
pub mod jwk;
pub mod jwt;
pub mod metadata;
pub mod params;
pub mod request;
pub mod scope;
pub mod session;
pub mod space_type;
pub mod tokens;
