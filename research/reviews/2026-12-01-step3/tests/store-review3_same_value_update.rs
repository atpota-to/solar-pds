//! Review of step 3: an update to the bytes already there.
//!
//! `Store::write` makes a commit for it, and the event carries an `update`
//! op whose `cid` equals its `prev`, over a tree that did not change.
//! Bluesky's own verifier (indigo `atproto/repo.VerifyCommitMessage`, used
//! by the relay and by `tap`) classifies such an op as neither create,
//! update nor delete (`Operation.IsUpdate` requires `cid != prev`) and fails
//! the commit with "invalid operation": the relay logs "failed to invert
//! commit MST", and `tap` refuses the commit with an error. The reference
//! PDS treats the same write as a no-op and emits nothing (`putRecord`:
//! "no-op" when the CID is the one already there). The core's own `invert`
//! accepts the op, so the store's tests do not see it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_drisl::{Encoder, Value};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{RecordWrite, Store};

const DID: &str = "did:plc:uuuuuuuuuuuuuuuuuuuuuuuu";
const START: u64 = 1_800_000_000_000_000;

fn post(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .map(2)
        .text("text")
        .text(text)
        .text("$type")
        .text("app.bsky.feed.post");
    out
}

fn body(frame: &[u8]) -> Value {
    let split = (1..frame.len().min(64))
        .find(|&n| Value::decode(&frame[..n]).is_ok())
        .unwrap();
    Value::decode(&frame[split..]).unwrap()
}

#[test]
fn an_update_to_the_same_bytes_emits_no_op_a_relay_calls_invalid() {
    let dir = TempDir::new("review3-same-value");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x45; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    let record = post("unchanged");
    store
        .write(
            DID,
            &[RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: "3ksame2222222",
                record: &record,
            }],
            START + 1_000,
        )
        .unwrap();
    let (_, before) = store.event_range().unwrap().unwrap();
    // Refusing it, or accepting it as a no-op, are both fine.
    let _ = store.write(
        DID,
        &[RecordWrite::Update {
            collection: "app.bsky.feed.post",
            rkey: "3ksame2222222",
            record: &record,
        }],
        START + 2_000,
    );
    for (seq, frame) in store.events_after(before, 100).unwrap() {
        let body = body(&frame);
        let Some(Value::Array(ops)) = body.get("ops") else {
            continue;
        };
        for op in ops {
            if op.get("action") == Some(&Value::Text("update".into())) {
                assert_ne!(
                    op.get("cid"),
                    op.get("prev"),
                    "event {seq}: an update op whose cid is its prev; indigo's \
                     VerifyCommitMessage fails it with \"invalid operation\""
                );
            }
        }
    }
}
