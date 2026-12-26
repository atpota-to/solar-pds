//! What the PLC directory said last, for a server that others can have ask it: one question
//! at a time, whichever door it is for, and an answer is good for a minute.
//!
//! Whoever has a pass can have this server ask, as often as they like. The directory
//! is somebody else's, and turns away who asks too much.
//!
//! An answer from before is no worse than one of a directory that is a little late. The store
//! knows it by the operations that are missing in it, and then it is asked anew.

use crate::oauth::hold;
use crate::plc_directory;
use solarpds_drisl::Value;
use std::sync::Mutex;
use std::time::Instant;

/// How long an answer is good, in microseconds.
const GOOD: u64 = 60_000_000;

/// The last answer. It is held while the next question is asked.
#[derive(Debug, Default)]
pub struct Answers(Mutex<Option<Answer>>);

/// One answer.
#[derive(Debug)]
struct Answer {
    /// The directory's address.
    directory: String,
    /// The DID.
    did: String,
    /// When it was asked for, in microseconds since 1970.
    asked: u64,
    /// The operations.
    log: Vec<Value>,
}

impl Answers {
    /// Nothing yet.
    pub const fn new() -> Answers {
        Answers(Mutex::new(None))
    }

    /// Has the directory itself asked next.
    pub(super) fn forget(&self) {
        *hold(&self.0) = None;
    }

    /// The operations of a DID, as the directory gives them and not yet checked. It may have
    /// to be waited for.
    pub(super) fn log(
        &self,
        directory: &str,
        did: &str,
        until: Option<Instant>,
        now: u64,
    ) -> Result<Vec<Value>, String> {
        let mut last = hold(&self.0);
        if let Some(answer) = last.as_ref()
            && (answer.directory.as_str(), answer.did.as_str()) == (directory, did)
            && now.abs_diff(answer.asked) < GOOD
        {
            return Ok(answer.log.clone());
        }
        *last = None;
        let log = plc_directory::log_by(directory, did, until)?;
        *last = Some(Answer {
            directory: directory.to_owned(),
            did: did.to_owned(),
            asked: now,
            log: log.clone(),
        });
        Ok(log)
    }
}
