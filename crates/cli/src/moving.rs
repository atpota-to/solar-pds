//! Moving an account between servers: in from another PDS, and out to one.
//!
//! As the account migration the reference describes, done by this program
//! on both ends that are its own. Moving in (`into`): sign in to the old server
//! with the account's password; copy the repo, its blobs, the preferences and
//! what the account has in spaces (`arriving`) into the store, the account
//! deactivated; have the old server email a code, and with it sign the
//! `did:plc` operation that names this server, this store's rotation key and
//! the account's keys here; check that operation, send it to the PLC directory,
//! activate the account here and deactivate it there. Moving out (`out`) is the
//! same the other way, and needs no code: the store's own rotation key signs
//! the operation. What the account has in spaces goes along (`leaving`).
//!
//! This file has what both ways do with the DID's state and with the store.

mod arriving;
mod into;
mod leaving;
mod listed;
mod out;
mod remote;

pub use into::move_in;
pub use out::move_out;

use crate::now_micros;
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_store::Store;

/// A state put in the order its operation reads back in, so that two can
/// be compared: the directory gives its maps in canonical order.
fn canonical(state: &State) -> State {
    plc::state_of(&state.operation(None)).unwrap_or_else(|_| state.clone())
}

/// What went wrong, for a sentence of our own to follow it: another server's
/// words may have a full stop of their own.
fn unended(why: &str) -> &str {
    why.trim_end_matches(['.', ' '])
}

/// What a DID is now, from the directory, checked; refused if tombstoned.
fn current(directory: &str, did: &str) -> Result<(State, Vec<Value>), String> {
    let (state, log) = plc_directory::state(directory, did)?;
    let state = state.ok_or_else(|| format!("{did} has been tombstoned"))?;
    Ok((state, log))
}

/// Sends an operation that follows `log` to the directory, after checking
/// that it does, and that it makes the DID `wanted`; then checks that the
/// directory gives it back so.
fn send_operation(
    directory: &str,
    did: &str,
    log: &[Value],
    op: Value,
    wanted: &State,
) -> Result<State, Stop> {
    let mut chain = log.to_vec();
    chain.push(op.clone());
    let made = plc::check_log(did, &chain)
        .map_err(|e| format!("the operation for {did} does not follow its chain: {e}"))?;
    if made.as_ref().map(canonical) != Some(canonical(wanted)) {
        return Err(format!("the operation for {did} does not say what was asked of it").into());
    }
    plc_directory::submit(directory, did, &op).map_err(|e| Stop {
        sent: match e {
            SubmitError::NotSent(_) | SubmitError::Refused(_) => Sent::No,
            SubmitError::Unknown(_) => Sent::Maybe,
        },
        why: e.to_string(),
    })?;
    // Taken: whatever reading it back finds, the directory said yes.
    let taken = |why: String| Stop {
        why,
        sent: Sent::Yes,
    };
    let (kept, _) = current(directory, did).map_err(taken)?;
    if canonical(&kept) != canonical(wanted) {
        return Err(taken(format!(
            "the PLC directory took {did}'s operation, and gives back something else"
        )));
    }
    Ok(kept)
}

/// Whether the PLC directory may have taken an operation, when sending it
/// stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// It did not: the operation never reached it, or it said no.
    No,
    /// It may have: there was no answer to say.
    Maybe,
    /// It did.
    Yes,
}

/// Why a move stopped, and whether the directory may have taken its
/// operation by then.
#[derive(Debug)]
struct Stop {
    why: String,
    sent: Sent,
}

/// A failure before the operation is sent: only for those, since it says
/// the directory cannot have taken it.
impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop {
            why,
            sent: Sent::No,
        }
    }
}

impl From<&str> for Stop {
    fn from(why: &str) -> Stop {
        why.to_owned().into()
    }
}

impl From<Stop> for String {
    fn from(stop: Stop) -> String {
        stop.why
    }
}

/// A password given as `-`: the first line of standard input, so that it
/// is not left in the shell's history or shown to other users in the list
/// of processes.
fn password_from_stdin() -> Result<String, String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("reading the password from standard input: {e}"))?;
    let password = line.trim_end_matches(['\n', '\r']);
    if password.is_empty() {
        return Err("--password - found no password on standard input".into());
    }
    Ok(password.to_owned())
}

/// Refuses to go on while writes are closed, as the store would refuse what
/// a move or a new account keeps once its operation is in the PLC
/// directory, too late to take it back.
pub(crate) fn writes_open(store: &Store) -> Result<(), String> {
    let power = store.power().map_err(|e| e.to_string())?;
    if power.state.writes_open() {
        Ok(())
    } else {
        Err(format!(
            "the server is {}, and writes are closed: run `solarpds wake` first",
            power.state.name()
        ))
    }
}

/// Refuses a handle another account here has, before anything is sent to
/// the PLC directory: found out after, it would leave a new account or a
/// move half done, with the operation published for good.
pub(crate) fn handle_free(store: &Store, handle: Option<&str>, did: &str) -> Result<(), String> {
    let Some(handle) = handle else {
        return Ok(());
    };
    match store.account_by_handle(handle).map_err(|e| e.to_string())? {
        Some(other) if other.did != did => Err(format!(
            "another account here, {}, has the handle {handle}",
            other.did
        )),
        _ => Ok(()),
    }
}

/// Keeps a DID's document and handle in the store, as `state` makes them.
fn keep_identity(store: &Store, did: &str, state: &State) -> Result<(), String> {
    let mut doc = Vec::new();
    if !plc::document(did, state).encode(&mut doc) {
        return Err("the DID document could not be written".into());
    }
    store
        .set_identity(did, state.handle(), &doc, now_micros()?)
        .map_err(|e| e.to_string())
}
