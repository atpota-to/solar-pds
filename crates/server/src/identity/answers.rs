//! What the PLC directory said last, for a server that others can have ask it: one question
//! at a time, whichever door it is for, and an answer is good for a minute.
//!
//! Whoever has a pass can have this server ask, as often as they like. The directory
//! is somebody else's, and turns away who asks too much.
//!
//! An answer from before is no worse than one of a directory that is a little late. The store
//! knows it by the operations that are missing in it, and then it is asked anew.
//!
//! Some calls of a move have it asked anew each time, since a tool may just have sent
//! something to it. So all that goes to it is counted besides, for each DID.

use crate::oauth::hold;
use crate::plc_directory;
use solarpds_drisl::Value;
use std::sync::Mutex;
use std::time::Instant;

/// How long an answer is good, in microseconds.
const GOOD: u64 = 60_000_000;

/// How often the directory hears from this server of one DID in a minute at the most. A move
/// that goes well takes four such questions, and one that a tool begins again as many more.
const MOST: u32 = 30;

/// What was asked, and the last answer.
#[derive(Debug, Default)]
pub struct Answers {
    /// The answer. It is held while the next question is asked.
    last: Mutex<Option<Answer>>,
    /// The DIDs that the directory heard of in the last minute, since when, and how often.
    asked: Mutex<Vec<(String, u64, u32)>>,
}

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
        Answers {
            last: Mutex::new(None),
            asked: Mutex::new(Vec::new()),
        }
    }

    /// Has the directory itself asked next.
    pub(super) fn forget(&self) {
        *hold(&self.last) = None;
    }

    /// Counts something that is about to go to the directory about a DID, or says that there
    /// was too much of it.
    pub(super) fn count(&self, did: &str, now: u64) -> Result<(), String> {
        let mut asked = hold(&self.asked);
        asked.retain(|(_, since, _)| now.abs_diff(*since) < GOOD);
        match asked.iter_mut().find(|(one, ..)| one == did) {
            Some((.., MOST..)) => Err("The PLC directory was asked about this account more \
                                       often than it should be in a minute: try again in \
                                       another"
                .into()),
            Some((.., count)) => {
                *count += 1;
                Ok(())
            }
            None => {
                asked.push((did.to_owned(), now, 1));
                Ok(())
            }
        }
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
        let mut last = hold(&self.last);
        if let Some(answer) = last.as_ref()
            && (answer.directory.as_str(), answer.did.as_str()) == (directory, did)
            && now.abs_diff(answer.asked) < GOOD
        {
            return Ok(answer.log.clone());
        }
        *last = None;
        self.count(did, now)?;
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
