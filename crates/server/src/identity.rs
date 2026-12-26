//! What a DID is now, and what is done to change it: read, compared with what is here,
//! sent and read back.
//!
//! The commands that move an account and the server need the same of all this,
//! so nothing here is printed, and nothing here decides how to wait. Whoever asks
//! gives the words a place to go, and waits out each pause in its own way: a
//! command sleeps, and a server has requests to answer meanwhile.
//!
//! An operation for a DID that has an account here is kept before it is sent, and goes on
//! until it is known what became of it: that is [`Settling`]. What a DID has to say for an
//! account to be at a server is [`Part`], what an operation that has it back is to follow
//! is [`to_follow`], and [`Settling::look`] says whether all is as it should be. What is
//! in this file is from before all that, for the commands that send one and keep nothing.
//!
//! How the directory is asked is in [`plc_directory`]. What its answers may say
//! is in [`plc`].

mod activating;
mod answers;
mod follow;
mod look;
mod round;
mod settling;
mod standing;
mod wanted;

pub use activating::{is_at, keys_before, left_to_do};
pub use answers::Answers;
pub use follow::{Follow, to_follow};
pub use look::{Look, changed_by_others, finding, has_other_keys};
pub use round::{EACH, everybody, is_asked, say_standing};
pub use settling::{End, Ending, Halt, Place, Present, Settling, key_of_ours, told};
pub use standing::standing;
pub use wanted::{Part, SPACES_METHOD};

use crate::oauth::outside::Network;
use crate::oauth::{Outside, Trouble, Wanted, sets};
use crate::plc_directory::{self, SubmitError};
use solarpds_drisl::{Value, from_json};
use solarpds_repo::plc::{self, State};
use solarpds_store::{Account, Seen, Store};
use solarpds_syntax::Handle;
use std::cell::Cell;
use std::fmt::Display;
use std::time::{Duration, Instant};

/// A state put in the order its operation reads back in, so that two can
/// be compared: the directory gives its maps in canonical order.
pub fn canonical(state: &State) -> State {
    plc::state_of(&state.operation(None)).unwrap_or_else(|_| state.clone())
}

/// What went wrong, for a sentence of our own to follow it: another server's
/// words may have a full stop of their own.
pub fn unended(why: &str) -> &str {
    why.trim_end_matches(['.', ' '])
}

/// What a DID is now, from the directory, checked; refused if tombstoned. Also gives
/// the operations, for the next to follow.
pub fn current(directory: &str, did: &str) -> Result<(State, Vec<Value>), String> {
    let (state, log) = plc_directory::state(directory, did)?;
    let state = state.ok_or_else(|| format!("{did} has been tombstoned"))?;
    Ok((state, log))
}

/// A server's address, written as every other way to write it is.
pub fn address(url: &str) -> String {
    url.trim_end_matches('/').to_ascii_lowercase()
}

/// Whether two addresses are the same server's, however each is written.
pub fn same_address(one: &str, other: &str) -> bool {
    address(one) == address(other)
}

/// Whether a DID's state names the server at this address as the account's.
pub fn names(state: &State, address: &str) -> bool {
    state.pds().is_some_and(|pds| same_address(pds, address))
}

/// Whether this store has the key that a DID's state names for the account's repo.
pub fn has_its_key(store: &Store, account: &Account, state: &State) -> Result<bool, String> {
    let key = store
        .signing_key_public(account)
        .map_err(|e| e.to_string())?
        .map(|key| key.to_did_key());
    Ok(key.is_some() && key.as_deref() == state.signing_key())
}

/// Where a `did:web` has its document. Only for one that is a domain and nothing more, as
/// atproto has it.
pub fn web_address(did: &str) -> Option<String> {
    let host = did.strip_prefix("did:web:")?;
    Handle::new(host)
        .is_ok()
        .then(|| format!("https://{host}/.well-known/did.json"))
}

/// Reads the document of a `did:web`, for a command: as anything is read that a stranger
/// names, over HTTPS at a public address, and not waited for longer than ten seconds.
pub fn at_its_host(url: &str) -> Result<Vec<u8>, String> {
    read_by(&Network, url, Instant::now() + Duration::from_secs(10))
}

/// The same by whatever a server has for strangers' hosts.
pub(crate) fn read_by(outside: &dyn Outside, url: &str, until: Instant) -> Result<Vec<u8>, String> {
    outside
        .get(url, Wanted::Identity, until)
        .map_err(|trouble| match trouble {
            Trouble::Unreachable(why) => why,
            Trouble::Status(status) => format!("the answer is {status}"),
            Trouble::Unfit(why) => why.to_owned(),
        })
}

/// What a `did:web` is now, by the document that `read` gives.
fn own_host(did: &str, read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Seen, String> {
    let url = web_address(did).ok_or_else(|| format!("{did} is not a DID that can be read"))?;
    let bad = |why: &dyn Display| format!("the document of {did}, at {url}: {why}");
    let document = from_json(&read(&url).map_err(|e| bad(&e))?).map_err(|e| bad(&e))?;
    if document.get("id") != Some(&Value::Text(did.to_owned())) {
        return Err(bad(&"it is another DID's"));
    }
    let handle = handle(&document);
    let server = sets::host(&document, did).map(|host| format!("https://{host}"));
    Seen::of_document(&document, server.as_deref(), handle).ok_or_else(|| bad(&"it cannot be kept"))
}

/// The handle that a DID's document has, if it has any.
fn handle(document: &Value) -> Option<&str> {
    let Some(Value::Array(names)) = document.get("alsoKnownAs") else {
        return None;
    };
    names.iter().find_map(|name| match name {
        Value::Text(name) => name.strip_prefix("at://"),
        _ => None,
    })
}

/// A DID's document as the store keeps it.
pub fn document(did: &str, state: &State) -> Result<Vec<u8>, String> {
    let mut doc = Vec::new();
    if !plc::document(did, state).encode(&mut doc) {
        return Err("the DID document could not be written".into());
    }
    Ok(doc)
}

/// How long is waited before the directory is asked for a DID once more, each time
/// that it does not show what was sent.
pub const PAUSES: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// What the directory has for a DID after an operation was sent that makes it `wanted`. It
/// can be a little late to show it, so it is asked until it does, at once and then after
/// each of [`PAUSES`], which `pause` waits out. What it said last is given. `ask` asks it
/// once, and how long an answer may take is up to that. `say` gets one line, without its
/// end, if there is anything to wait for.
pub fn read_back(
    ask: &dyn Fn() -> Result<Option<State>, String>,
    did: &str,
    wanted: &State,
    say: &dyn Fn(&str),
    pause: &dyn Fn(Duration),
) -> Result<Option<State>, String> {
    let wanted = canonical(wanted);
    let mut found = ask();
    for (n, wait) in PAUSES.into_iter().enumerate() {
        if matches!(&found, Ok(Some(state)) if canonical(state) == wanted) {
            break;
        }
        if n == 0 {
            say(&format!(
                "waiting for the PLC directory to show what was sent for {did}"
            ));
        }
        pause(wait);
        found = ask();
    }
    found
}

/// Sends an operation that follows `log` to the directory, after checking
/// that it does, and that it makes the DID `wanted`; then checks that the
/// directory gives it back so. A refusal is not believed before that:
/// something in between may have sent it twice, and pass on what came of the
/// second.
///
/// `log` is the whole chain that the caller saw, as [`current`] gives it, and not
/// only its last operation: what the directory gives back is held against it, to
/// tell an answer that is late from a DID that was changed since. `say` and `pause`
/// are for [`read_back`].
pub fn send_operation(
    directory: &str,
    did: &str,
    log: &[Value],
    op: Value,
    wanted: &State,
    say: &dyn Fn(&str),
    pause: &dyn Fn(Duration),
) -> Result<State, Stop> {
    let mut chain = log.to_vec();
    chain.push(op.clone());
    let made = plc::check_log(did, &chain)
        .map_err(|e| format!("the operation for {did} does not follow its chain: {e}"))?;
    if made.as_ref().map(canonical) != Some(canonical(wanted)) {
        return Err(format!("the operation for {did} does not say what was asked of it").into());
    }
    let refused = match plc_directory::submit(directory, did, &op) {
        Ok(()) => None,
        Err(SubmitError::Refused(why)) => Some(why),
        Err(SubmitError::NotSent(why)) => return Err(why.into()),
        Err(SubmitError::Unknown(why)) => {
            return Err(Stop {
                why,
                sent: Sent::Maybe,
            });
        }
    };
    // As patiently as a move asks for the rest, since it cannot go back from here.
    // One that has only the operations from before, or not even all of those, is late. What
    // it says is not taken for an answer: an account that goes back to where it was before
    // has had the very state that is wanted now.
    let is_late = Cell::new(false);
    let ask = || {
        let (state, ops) = plc_directory::state(directory, did)?;
        is_late.set(log.starts_with(&ops));
        Ok(state.filter(|_| !is_late.get()))
    };
    let found = read_back(&ask, did, wanted, say, pause);
    let (sent, why) = match (found, refused) {
        (Ok(Some(kept)), _) if canonical(&kept) == canonical(wanted) => return Ok(kept),
        (Ok(_), Some(why)) => (Sent::No, why),
        (Err(e), Some(why)) => (Sent::Maybe, format!("{}. And {e}", unended(&why))),
        (Err(e), None) => (Sent::Yes, e),
        (Ok(_), None) if is_late.get() => (
            Sent::Yes,
            format!("the PLC directory took {did}'s operation, and does not show it yet"),
        ),
        (Ok(other), None) => (
            Sent::Changed,
            format!(
                "the PLC directory took {did}'s operation, and gives back something else: it was \
                 changed since, or the directory is late. It names {}",
                other.as_ref().and_then(State::pds).unwrap_or("no server")
            ),
        ),
    };
    Err(Stop { why, sent })
}

/// Whether the PLC directory may have taken an operation, when sending it
/// stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// It did not: the operation never reached it, or it said no and does not show it.
    No,
    /// It may have: there was no answer to say, or a no that could not be made sure of.
    Maybe,
    /// It did, and does not show it yet or cannot be asked.
    Yes,
    /// It did, and the DID is something else since.
    Changed,
}

/// Why a change of a DID stopped, and whether the directory may have taken its
/// operation by then.
#[derive(Debug)]
pub struct Stop {
    /// What went wrong, in words for whoever asked for the change.
    pub why: String,
    /// Whether the directory may have the operation.
    pub sent: Sent,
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
