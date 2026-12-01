//! The PLC directory, which keeps every `did:plc`'s operations, asked over
//! HTTPS: a DID's operations read and checked, and a new one sent.
//!
//! Nothing read from the directory is believed until it has been checked:
//! a chain of operations is checked whole, as [`plc::check_log`] checks it,
//! so a directory that lied could only withhold, not forge.

use solarpds_drisl::{Value, from_json};
use solarpds_repo::plc::{self, State};

/// Where the directory is unless told otherwise.
pub const DEFAULT: &str = "https://plc.directory";

/// The largest chain of operations read, in bytes. Each is about a kilobyte.
const MAX_LOG: usize = 1024 * 1024;

/// Whether `did` is a `did:plc` as the directory makes them: 24 letters of
/// lowercase base32. Nothing else is put in a URL.
fn checked(did: &str) -> Result<&str, String> {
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
    let text = String::from_utf8_lossy(&answer.body);
    let text: String = text.chars().take(300).collect();
    format!("{} {}", answer.status, text.trim())
}

/// A DID's operations, as the directory gives them at `/<did>/log`, not
/// yet checked.
pub fn log(base: &str, did: &str) -> Result<Vec<Value>, String> {
    let answer = solarpds_fetch::request("GET", &url(base, did, "/log")?, &[], &[], &limits())
        .map_err(|e| format!("asking the PLC directory for {did}: {e}"))?;
    if answer.status != 200 {
        return Err(format!(
            "the PLC directory, asked for {did}: {}",
            said(&answer)
        ));
    }
    match from_json(&answer.body) {
        Ok(Value::Array(ops)) => Ok(ops),
        _ => Err(format!(
            "the PLC directory, asked for {did}, did not give a list of operations"
        )),
    }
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
pub fn submit(base: &str, did: &str, op: &Value) -> Result<(), String> {
    let mut bytes = Vec::new();
    if !op.encode(&mut bytes) {
        return Err("the operation could not be written".into());
    }
    let mut json = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut json).map_err(|e| e.to_string())?;
    let answer = solarpds_fetch::request(
        "POST",
        &url(base, did, "")?,
        &[("content-type", "application/json")],
        &json,
        &limits(),
    )
    .map_err(|e| format!("sending {did}'s operation to the PLC directory: {e}"))?;
    if answer.status != 200 {
        return Err(format!(
            "the PLC directory refused {did}'s operation: {}",
            said(&answer)
        ));
    }
    Ok(())
}
