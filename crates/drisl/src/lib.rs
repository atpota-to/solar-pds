//! DRISL, the deterministic CBOR profile atproto uses, and the content
//! identifiers that go with it.
//!
//! [DRISL](https://dasl.ing/drisl.html) is the successor to DAG-CBOR. Every
//! piece of data has exactly one valid encoding, so hashing the bytes gives a
//! stable name for the data: its [`Cid`].
//!
//! This crate follows the atproto data model, which is DRISL without
//! floating-point numbers. It has three parts:
//!
//! - [`Cid`]: the one form of content identifier atproto blesses.
//! - [`Decoder`]: a strict pull decoder that borrows from the input and
//!   never allocates. Anything it accepts is canonical.
//! - [`Encoder`] and [`Value`]: writing, and an owned tree for convenience.
//! - [`to_json`]: the JSON form atproto's HTTP API uses, written straight
//!   from the encoded bytes, and [`from_json`] to read it back.
//!   [`from_plain_json`] reads JSON of others, in which that form means nothing.
//!
//! Nothing here needs an operating system. The only dependency is `sha2`.
#![no_std]

extern crate alloc;

mod cid;
mod decode;
mod encode;
mod from_json;
mod json;
mod value;
pub mod varint;

pub use cid::{Cid, CidError, CidHasher, Codec, sha256};
pub use decode::{Decoder, Error, ErrorKind, Item, Link, MAX_DEPTH, MAX_LINK_LEN, validate};
pub use encode::Encoder;
pub use from_json::{JsonError, JsonErrorKind, from_json, from_plain_json};
pub use json::{json_string, to_json};
pub use value::{Key, Map, Value};
