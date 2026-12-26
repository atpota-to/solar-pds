//! How the PLC directory is asked for a move: one question at a time, whichever door it is
//! for, and an answer is good for a minute.
//!
//! Whoever has a pass can have this server ask, as often as they like. The directory
//! is somebody else's, and turns away who asks too much.

use crate::oauth::hold;
use crate::plc_directory;
use crate::respond::Failure;
use crate::space::Office;
use solarpds_drisl::Value;
use std::sync::Mutex;

/// How long an answer is good, in milliseconds.
const GOOD_MS: u64 = 60_000;

/// In how many seconds to come back when the directory did not answer.
const SOON: u64 = 30;

/// What the directory said last. It is held while the next question is asked.
#[derive(Debug)]
pub(super) struct Asked(Mutex<Option<Answer>>);

/// One answer.
#[derive(Debug)]
struct Answer {
    /// The directory's address.
    directory: String,
    /// The DID.
    did: String,
    /// When it came, by the time since the server started.
    came_ms: u64,
    /// The operations.
    log: Vec<Value>,
}

impl Asked {
    /// Nothing yet.
    pub(super) const fn new() -> Asked {
        Asked(Mutex::new(None))
    }
}

/// The operations of a DID, as the directory gives them and not yet checked. With `anew`
/// the directory itself is asked, as it has to be after something was sent to it. It may
/// have to be waited for: the store is not to be held meanwhile.
///
/// Take [`Store::before`](solarpds_store::Store::before) first. What is done on this
/// answer is done with that.
#[cfg_attr(not(test), expect(dead_code, reason = "nothing of a move asks yet"))]
pub(super) fn log(
    office: Office<'_>,
    directory: &str,
    did: &str,
    anew: bool,
) -> Result<Vec<Value>, Failure> {
    let doors = office.app().doors.clone();
    let mut asked = hold(&doors.asked.0);
    let now_ms = office.memory.now_ms();
    if !anew
        && let Some(answer) = asked.as_ref()
        && (answer.directory.as_str(), answer.did.as_str()) == (directory, did)
        && now_ms.saturating_sub(answer.came_ms) < GOOD_MS
    {
        return Ok(answer.log.clone());
    }
    *asked = None;
    let log = plc_directory::log(directory, did)
        .map_err(|why| Failure::new(503, "ServiceUnavailable", why).after(SOON))?;
    *asked = Some(Answer {
        directory: directory.to_owned(),
        did: did.to_owned(),
        came_ms: office.memory.now_ms(),
        log: log.clone(),
    });
    Ok(log)
}
