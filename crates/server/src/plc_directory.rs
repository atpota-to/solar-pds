//! The PLC directory, which keeps every `did:plc`'s operations, asked over
//! HTTPS: a DID's operations read and checked, and a new one sent.
//!
//! Nothing read from the directory is believed until it has been checked:
//! a chain of operations is checked whole, as [`plc::check_log`] checks it,
//! so a directory that lied could only withhold, not forge.

use solarpds_drisl::{Value, from_json};
use solarpds_repo::plc::{self, State};
use std::time::{Duration, Instant};

/// Where the directory is unless told otherwise.
pub const DEFAULT: &str = "https://plc.directory";

/// The largest chain of operations read, in bytes. Each is about a kilobyte.
const MAX_LOG: usize = 1024 * 1024;

/// How long the directory is waited for each time that a DID is looked for.
const FIND: Duration = Duration::from_secs(10);

/// Whether `did` is a `did:plc` as the directory makes them: 24 letters of
/// lowercase base32. Nothing else is put in a URL.
pub fn checked(did: &str) -> Result<&str, String> {
    let fine = did.strip_prefix("did:plc:").is_some_and(|id| {
        id.len() == 24
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    });
    if fine {
        Ok(did)
    } else {
        Err(format!("{did:?} is not a did:plc"))
    }
}

fn url(base: &str, did: &str, path: &str) -> Result<String, String> {
    Ok(format!(
        "{}/{}{path}",
        base.trim_end_matches('/'),
        checked(did)?
    ))
}

fn limits() -> solarpds_fetch::Limits {
    solarpds_fetch::Limits {
        max_answer: MAX_LOG,
        ..solarpds_fetch::Limits::default()
    }
}

fn said(answer: &solarpds_fetch::Answer) -> String {
    let text = solarpds_fetch::printable(&answer.body, 300);
    format!("{} {}", answer.status, text.trim())
}

/// What the directory answers at `/<did>/log`, whatever it says.
fn ask_log(
    base: &str,
    did: &str,
    limits: &solarpds_fetch::Limits,
) -> Result<solarpds_fetch::Answer, String> {
    solarpds_fetch::request("GET", &url(base, did, "/log")?, &[], &[], limits)
        .map_err(|e| format!("asking the PLC directory for {did}: {e}"))
}

/// The operations in such an answer.
fn operations(did: &str, answer: &solarpds_fetch::Answer) -> Result<Vec<Value>, String> {
    if answer.status != 200 {
        return Err(format!(
            "the PLC directory, asked for {did}: {}",
            said(answer)
        ));
    }
    match from_json(&answer.body) {
        Ok(Value::Array(ops)) => Ok(ops),
        _ => Err(format!(
            "the PLC directory, asked for {did}, did not give a list of operations"
        )),
    }
}

/// A DID's operations, as the directory gives them at `/<did>/log`, not
/// yet checked.
pub fn log(base: &str, did: &str) -> Result<Vec<Value>, String> {
    operations(did, &ask_log(base, did, &limits())?)
}

/// What a DID is now, if the directory has it, for one that it may not have yet.
/// `None` if it says that it does not, with a 404 or a list with nothing in it. What
/// it has is checked, and one that has been ended is an error.
///
/// All of it is over in [`FIND`], as this is for asking several times.
pub fn find(base: &str, did: &str) -> Result<Option<State>, String> {
    let limits = solarpds_fetch::Limits {
        deadline: Some(Instant::now() + FIND),
        ..limits()
    };
    let answer = ask_log(base, did, &limits)?;
    if answer.status == 404 {
        return Ok(None);
    }
    let ops = operations(did, &answer)?;
    if ops.is_empty() {
        return Ok(None);
    }
    let state = plc::check_log(did, &ops).map_err(|e| format!("{did}: {e}"))?;
    state
        .map(Some)
        .ok_or_else(|| format!("{did} has been tombstoned"))
}

/// What a DID is now, from its operations, checked: `None` if it has been
/// tombstoned. Also gives the operations, for the next to follow.
pub fn state(base: &str, did: &str) -> Result<(Option<State>, Vec<Value>), String> {
    let ops = log(base, did)?;
    let state = plc::check_log(did, &ops).map_err(|e| format!("{did}: {e}"))?;
    Ok((state, ops))
}

/// Sends a signed operation for `did` to the directory, which checks it
/// and keeps it, or says why not.
pub fn submit(base: &str, did: &str, op: &Value) -> Result<(), SubmitError> {
    let mut bytes = Vec::new();
    if !op.encode(&mut bytes) {
        return Err(SubmitError::NotSent(
            "the operation could not be written".into(),
        ));
    }
    let mut json = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut json).map_err(|e| SubmitError::NotSent(e.to_string()))?;
    let url = url(base, did, "").map_err(SubmitError::NotSent)?;
    let answer = solarpds_fetch::request(
        "POST",
        &url,
        &[("content-type", "application/json")],
        &json,
        &limits(),
    )
    .map_err(|e| {
        let why = format!("sending {did}'s operation to the PLC directory: {e}");
        match e {
            // Nothing reached the directory.
            solarpds_fetch::Error::Url | solarpds_fetch::Error::Connect(_) => {
                SubmitError::NotSent(why)
            }
            _ => SubmitError::Unknown(why),
        }
    })?;
    match answer.status {
        200..=299 => Ok(()),
        // Refused. A 5xx is not taken as a refusal, 503 included: a proxy
        // in front of the directory may answer one after passing the
        // operation on, when the directory is slow to answer.
        400..=499 => Err(SubmitError::Refused(format!(
            "the PLC directory refused {did}'s operation: {}",
            said(&answer)
        ))),
        _ => Err(SubmitError::Unknown(format!(
            "the PLC directory, sent {did}'s operation, answered {}",
            said(&answer)
        ))),
    }
}

/// Why an operation sent to the directory did not go in, as far as can be
/// told: a move that has taken an account away from where it was must know
/// whether the directory may have taken it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitError {
    /// It never reached the directory.
    NotSent(String),
    /// The directory, or what stands in front of it, said no: a 4xx.
    Refused(String),
    /// It was sent, and no answer says whether it was taken: the
    /// connection failed or timed out after it went, or something in
    /// front of the directory answered for it.
    Unknown(String),
}

impl core::fmt::Display for SubmitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            SubmitError::NotSent(why) | SubmitError::Refused(why) | SubmitError::Unknown(why) => {
                f.write_str(why)
            }
        }
    }
}

impl From<SubmitError> for String {
    fn from(e: SubmitError) -> String {
        e.to_string()
    }
}
