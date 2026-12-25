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
//! the operation. What the account has in spaces goes along (`leaving`). What the
//! server it goes to has of its public posts and preferences from before is looked at
//! first, and can be fetched (`posts`).
//!
//! This file has what both ways do with the DID's state and with the store.

mod arriving;
mod asked;
mod into;
mod leaving;
mod listed;
mod out;
mod posts;
mod remote;
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod review33_record_table;
mod same;

pub(crate) use arriving::without_their_space;
pub use into::move_in;
pub use out::move_out;
pub use posts::bring_posts;

use crate::now_micros;
use remote::{Failed, Remote, text_of};
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, PDS_SERVICE, State};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_store::{Account, Store};
use solarpds_syntax::SpaceRef;
use std::cell::Cell;
use std::fmt;
use std::time::Duration;

/// A state put in the order its operation reads back in, so that two can
/// be compared: the directory gives its maps in canonical order.
fn canonical(state: &State) -> State {
    plc::state_of(&state.operation(None)).unwrap_or_else(|_| state.clone())
}

/// What went wrong, for a sentence of our own to follow it: another server's
/// words may have a full stop of their own.
pub(crate) fn unended(why: &str) -> &str {
    why.trim_end_matches(['.', ' '])
}

/// What a DID is now, from the directory, checked; refused if tombstoned.
fn current(directory: &str, did: &str) -> Result<(State, Vec<Value>), String> {
    let (state, log) = plc_directory::state(directory, did)?;
    let state = state.ok_or_else(|| format!("{did} has been tombstoned"))?;
    Ok((state, log))
}

/// A server's address, written as every other way to write it is.
fn address(url: &str) -> String {
    url.trim_end_matches('/').to_ascii_lowercase()
}

/// Whether two addresses are the same server's, however each is written.
fn same_address(one: &str, other: &str) -> bool {
    address(one) == address(other)
}

/// Whether a DID's state names the server at this address as the account's.
fn names(state: &State, address: &str) -> bool {
    state.pds().is_some_and(|pds| same_address(pds, address))
}

/// What a server would have the account's identity say, to the session there is:
/// where it is, and the key it signs the account's repo with.
fn recommended(server: &Remote) -> Result<State, Failed> {
    let said = server.get("com.atproto.identity.getRecommendedDidCredentials", &[])?;
    plc::state_of(&said).map_err(|e| Failed {
        status: Some(200),
        error: None,
        words: format!("{}'s recommended credentials: {e}", server.base),
    })
}

/// Whether two states name the same key for an account's repo, which only the
/// server that the account is at has.
fn same_key(one: &State, other: &State) -> bool {
    one.signing_key().is_some() && one.signing_key() == other.signing_key()
}

/// Whether a server is the one that a DID's state names as the account's, though
/// it is asked at another address than it goes by. It is if what it would have
/// the identity say is what the identity says.
fn is_named(state: &State, server: &Remote) -> Result<bool, Failed> {
    let its = recommended(server)?;
    Ok(its.pds().is_some_and(|pds| names(state, pds)) && same_key(&its, state))
}

/// The address by which a server is known here when what is here was the same there: the
/// one that the account's identity names it by, though it may be asked at another. Nothing
/// if the identity names another server: that one is where the account is, and whatever is
/// at this one may be from long before.
fn known_as(state: &State, server: &Remote) -> Result<String, Failed> {
    let is = names(state, &server.base)
        || match recommended(server) {
            Ok(its) => same_key(&its, state),
            // It cannot say, or not in words that are known here.
            Err(e) if e.no_such_method() || e.status == Some(200) => false,
            Err(e) => return Err(e),
        };
    let named = state.pds().filter(|_| is);
    Ok(named.map(address).unwrap_or_default())
}

/// Whether this store has the key that a DID's state names for the account's repo.
fn has_its_key(store: &Store, account: &Account, state: &State) -> Result<bool, String> {
    let key = store
        .signing_key_public(account)
        .map_err(|e| e.to_string())?
        .map(|key| key.to_did_key());
    Ok(key.is_some() && key.as_deref() == state.signing_key())
}

/// Whether a DID's state names another server than the document that is kept here,
/// if one is.
fn is_news(store: &Store, account: &Account, state: &State) -> Result<bool, String> {
    let kept = store.did_doc(account).map_err(|e| e.to_string())?;
    let kept = kept.and_then(|kept| Value::decode(&kept).ok());
    // Its other services are no matter.
    let Some(Value::Array(services)) = kept.as_ref().and_then(|kept| kept.get("service")) else {
        return Ok(true);
    };
    let pds = services.iter().find(|service| {
        text_of(service, "id").is_some_and(|id| id.rsplit('#').next() == Some(PDS_SERVICE))
    });
    let kept = pds.and_then(|pds| text_of(pds, "serviceEndpoint"));
    Ok(!kept.is_some_and(|kept| names(state, kept)))
}

/// A word as it is typed into a shell: as it is, unless there is something in it
/// that a shell takes for more than itself.
pub(crate) fn typed(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:@%+=,~".contains(c);
    if !word.is_empty() && !word.starts_with(['~', '=']) && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// A space that was named to a command.
fn space_given(flag: &str, space: &str) -> Result<String, String> {
    match SpaceRef::new(space) {
        Ok(space) => Ok(space.as_str().to_owned()),
        Err(_) => Err(format!(
            "{flag} is given {space:?}, which is not the name of a space: one is named like \
             at:space/did:web:forum.example.com/com.example.group/general"
        )),
    }
}

/// Refuses a space that is given to this flag and to `--leave-space`.
fn either_goes_or_stays(goes: &[String], flag: &str, stays: &[String]) -> Result<(), String> {
    match goes.iter().find(|space| stays.contains(space)) {
        Some(space) => Err(format!(
            "{space} is given to both {flag} and --leave-space: what is here of it either goes or \
             stays"
        )),
        None => Ok(()),
    }
}

/// The space of a name that was read from the store, or looked at before.
fn space_of(name: &str) -> Result<SpaceRef<'_>, String> {
    SpaceRef::new(name).map_err(|e| e.to_string())
}

/// How many spaces are named when more than one has the same said of it.
const NAMED: usize = 3;

/// Spaces that have the same said of them: how many, and the first few.
#[derive(Debug, Default)]
struct Few {
    /// How many there are.
    all: usize,
    /// The first of them.
    named: Vec<String>,
}

impl Few {
    /// So many of these.
    fn of(spaces: &[String]) -> Few {
        let mut few = Few::default();
        for space in spaces {
            few.add(space);
        }
        few
    }

    /// Takes one more.
    fn add(&mut self, space: &str) {
        self.all += 1;
        if self.named.len() < NAMED {
            self.named.push(space.to_owned());
        }
    }
}

impl fmt::Display for Few {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.named.join(", "))?;
        match self.all.saturating_sub(self.named.len()) {
            0 => Ok(()),
            more => write!(f, " and {more} more"),
        }
    }
}

/// Who was taken off the list here of those who write in a space that is kept here.
fn taken_out(store: &Store, space: SpaceRef<'_>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    if let Some(hosted) = store.hosted_space(space).map_err(|e| e.to_string())? {
        let told = store.space_taken_out(&hosted, &mut |did| out.push(did.to_owned()));
        told.map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// How long is waited before the directory is asked for a DID once more, each time
/// that it does not show what was sent.
pub(crate) const PAUSES: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// What the directory has for a DID after an operation was sent that makes it `wanted`. It
/// can be a little late to show it, so it is asked until it does, at once and then after
/// each of [`PAUSES`], which `pause` waits out. What it said last is given. `ask` asks it
/// once, and how long an answer may take is up to that.
pub(crate) fn read_back(
    ask: &dyn Fn() -> Result<Option<State>, String>,
    did: &str,
    wanted: &State,
    pause: &dyn Fn(Duration),
) -> Result<Option<State>, String> {
    let wanted = canonical(wanted);
    let mut found = ask();
    for (n, wait) in PAUSES.into_iter().enumerate() {
        if matches!(&found, Ok(Some(state)) if canonical(state) == wanted) {
            break;
        }
        if n == 0 {
            println!("waiting for the PLC directory to show what was sent for {did}");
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
    let found = read_back(&ask, did, wanted, &std::thread::sleep);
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
enum Sent {
    /// It did not: the operation never reached it, or it said no and does not show it.
    No,
    /// It may have: there was no answer to say, or a no that could not be made sure of.
    Maybe,
    /// It did, and does not show it yet or cannot be asked.
    Yes,
    /// It did, and the DID is something else since.
    Changed,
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
/// directory, too late to take it back. `path` is where the store is, for the
/// command that opens them.
pub(crate) fn writes_open(store: &Store, path: &str) -> Result<(), String> {
    let power = store.power().map_err(|e| e.to_string())?;
    if power.state.writes_open() {
        Ok(())
    } else {
        Err(format!(
            "the server is {}, and writes are closed: run `solarpds wake {}` first",
            power.state.name(),
            typed(path)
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
    store
        .set_identity(did, state.handle(), &document(did, state)?, now_micros()?)
        .map_err(|e| e.to_string())
}

/// A DID's document as the store keeps it.
pub(crate) fn document(did: &str, state: &State) -> Result<Vec<u8>, String> {
    let mut doc = Vec::new();
    if !plc::document(did, state).encode(&mut doc) {
        return Err("the DID document could not be written".into());
    }
    Ok(doc)
}
