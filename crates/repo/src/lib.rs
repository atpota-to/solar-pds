//! atproto repos: signed commits, keys, and CAR files.
//!
//! - [`Commit`] is the signed object at the top of a repo.
//! - [`PublicKey`] and [`SigningKey`] check and make signatures on the two
//!   curves atproto uses.
//! - [`CarReader`], [`write_header`] and [`write_block`] read and write CAR
//!   files, the format repos are exported and synchronised in.
//! - [`apply_writes`] turns a batch of record changes into a change to the
//!   tree, and [`invert`] checks such a change the way a relay does.
//! - [`encode_event`] writes the frames the firehose sends.
//! - [`plc`] makes and checks the operations of a `did:plc`.
//!
//! Like the crates below it, this does no I/O and needs no operating system.
#![no_std]

extern crate alloc;

mod car;
mod commit;
mod frame;
mod keys;
pub mod plc;
mod record;
pub mod token;
mod write;

pub use car::{CarError, CarItem, CarReader, CarStream, CarStreamError, write_block, write_header};
pub use commit::{Commit, CommitError, SIGNATURE_LEN, VERSION};
pub use frame::{CommitEvent, Event, datetime, encode_error, encode_event, encode_info};
pub use keys::{BadSignature, Curve, KeyError, PublicKey, SigningKey, atproto_key, document_key};
pub use record::{BlobRef, DataError, RecordError, blob_refs, check_data, record_type, subject_of};
pub use write::{
    MAX_EVENT_BLOCK_BYTES, MAX_OPS, RepoOp, TreeChange, Write, WriteError, apply_writes,
    empty_tree, invert,
};
