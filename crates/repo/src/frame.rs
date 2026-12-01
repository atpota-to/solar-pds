//! Firehose frames: what `com.atproto.sync.subscribeRepos` sends.
//!
//! A frame is two DRISL objects one after the other: a header saying which
//! kind of message follows, and the message. Each is written here once,
//! when the event happens, and stored; serving the firehose is then reading
//! frames back and sending them.

use crate::write::RepoOp;
use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write as _;
use solarpds_drisl::{Cid, Key, Value};
use solarpds_syntax::Tid;

/// One event on the firehose.
#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    /// A new commit.
    Commit(CommitEvent<'a>),
    /// The account's identity may have changed: its handle, its keys, or
    /// where it is hosted. Readers look the DID up again.
    Identity {
        /// The account.
        did: &'a str,
        /// The handle, if it is known and valid.
        handle: Option<&'a str>,
    },
    /// The account's hosting status changed.
    Account {
        /// The account.
        did: &'a str,
        /// Whether the account is active.
        active: bool,
        /// Why not, if it is not: `takendown`, `suspended`, `deleted`,
        /// `deactivated` and so on.
        status: Option<&'a str>,
    },
    /// The repo's current commit, for a reader to start again from, with no
    /// account of how it got there.
    Sync {
        /// The account.
        did: &'a str,
        /// The commit's revision.
        rev: Tid,
        /// A CAR file holding the signed commit and nothing else.
        blocks: &'a [u8],
    },
}

/// What a commit event carries.
#[derive(Debug, Clone, Copy)]
pub struct CommitEvent<'a> {
    /// The account.
    pub repo: &'a str,
    /// The new commit.
    pub commit: Cid,
    /// Its revision.
    pub rev: Tid,
    /// The revision of the commit before it, if there was one.
    pub since: Option<Tid>,
    /// A CAR file of the blocks a reader needs: the commit, the new tree
    /// nodes, the unchanged nodes that prove the change, and new records.
    pub blocks: &'a [u8],
    /// The operations, each with what it replaced.
    pub ops: &'a [RepoOp],
    /// The tree's root before the commit, if there was one.
    pub prev_data: Option<Cid>,
}

fn text(s: &str) -> Value {
    Value::Text(String::from(s))
}

fn link(cid: &Cid) -> Value {
    Value::Link(Vec::from(cid.as_bytes().as_slice()))
}

fn map<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Map(
        entries
            .into_iter()
            .map(|(k, v)| (Key::from(k), v))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// Appends a frame for `event`, numbered `seq`, that happened at `micros`
/// past the Unix epoch.
pub fn encode_event(seq: i64, micros: u64, event: &Event<'_>, out: &mut Vec<u8>) {
    let time = text(&datetime(micros));
    let (kind, mut body) = match *event {
        Event::Commit(c) => {
            let ops = c
                .ops
                .iter()
                .map(|op| {
                    let (action, cid, prev) = match op {
                        RepoOp::Create { cid, .. } => ("create", Some(cid), None),
                        RepoOp::Update { cid, prev, .. } => ("update", Some(cid), Some(prev)),
                        RepoOp::Delete { prev, .. } => ("delete", None, Some(prev)),
                    };
                    let mut entries = BTreeMap::new();
                    entries.insert(Key::from("action"), text(action));
                    entries.insert(Key::from("path"), text(op.path()));
                    entries.insert(Key::from("cid"), cid.map_or(Value::Null, link));
                    if let Some(prev) = prev {
                        entries.insert(Key::from("prev"), link(prev));
                    }
                    Value::Map(entries)
                })
                .collect();
            let mut body = map([
                ("repo", text(c.repo)),
                ("commit", link(&c.commit)),
                ("rev", Value::Text(c.rev.to_string())),
                (
                    "since",
                    c.since
                        .map_or(Value::Null, |since| Value::Text(since.to_string())),
                ),
                ("blocks", Value::Bytes(Vec::from(c.blocks))),
                ("ops", Value::Array(ops)),
                // Both are kept by the schema and no longer mean anything.
                ("rebase", Value::Bool(false)),
                ("tooBig", Value::Bool(false)),
                // Blobs are no longer listed here.
                ("blobs", Value::Array(Vec::new())),
            ]);
            if let (Some(prev), Value::Map(entries)) = (c.prev_data, &mut body) {
                entries.insert(Key::from("prevData"), link(&prev));
            }
            ("#commit", body)
        }
        Event::Identity { did, handle } => {
            let mut body = map([("did", text(did))]);
            if let (Some(handle), Value::Map(entries)) = (handle, &mut body) {
                entries.insert(Key::from("handle"), text(handle));
            }
            ("#identity", body)
        }
        Event::Account {
            did,
            active,
            status,
        } => {
            let mut body = map([("did", text(did)), ("active", Value::Bool(active))]);
            if let (Some(status), Value::Map(entries)) = (status, &mut body) {
                entries.insert(Key::from("status"), text(status));
            }
            ("#account", body)
        }
        Event::Sync { did, rev, blocks } => (
            "#sync",
            map([
                ("did", text(did)),
                ("rev", Value::Text(rev.to_string())),
                ("blocks", Value::Bytes(Vec::from(blocks))),
            ]),
        ),
    };
    if let Value::Map(entries) = &mut body {
        entries.insert(Key::from("seq"), Value::Int(seq));
        entries.insert(Key::from("time"), time);
    }
    // Nothing here is a link that is not a CID, so encoding cannot fail.
    map([("op", Value::Int(1)), ("t", text(kind))]).encode(out);
    body.encode(out);
}

/// Appends an error frame, which ends the stream: `FutureCursor` or
/// `ConsumerTooSlow`, say.
pub fn encode_error(error: &str, message: &str, out: &mut Vec<u8>) {
    map([("op", Value::Int(-1))]).encode(out);
    map([("error", text(error)), ("message", text(message))]).encode(out);
}

/// Appends an informational frame, such as `OutdatedCursor`.
pub fn encode_info(name: &str, message: &str, out: &mut Vec<u8>) {
    map([("op", Value::Int(1)), ("t", text("#info"))]).encode(out);
    map([("name", text(name)), ("message", text(message))]).encode(out);
}

/// A time the way atproto writes one: `2026-12-01T01:02:03.456Z`, to the
/// millisecond.
pub fn datetime(micros: u64) -> String {
    let millis = micros / 1000;
    let seconds = millis / 1000;
    let days = seconds / 86_400;
    let in_day = seconds % 86_400;
    // Days since 1970 to a date, after Howard Hinnant's `civil_from_days`.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let mut out = String::new();
    let _ = write!(
        out,
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        in_day / 3600,
        in_day % 3600 / 60,
        in_day % 60,
        millis % 1000
    );
    out
}
