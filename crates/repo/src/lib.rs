//! atproto repos: signed commits, keys, and CAR files.
//!
//! - [`Commit`] is the signed object at the top of a repo.
//! - [`PublicKey`] and [`SigningKey`] check and make signatures on the two
//!   curves atproto uses.
//! - [`CarReader`], [`write_header`] and [`write_block`] read and write CAR
//!   files, the format repos are exported and synchronised in.
//!
//! Like the crates below it, this does no I/O and needs no operating system.
#![no_std]

extern crate alloc;

mod car;
mod commit;
mod keys;

pub use car::{CarError, CarReader, write_block, write_header};
pub use commit::{Commit, CommitError, VERSION};
pub use keys::{BadSignature, Curve, KeyError, PublicKey, SigningKey};
