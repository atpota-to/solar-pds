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
//! This file has what both ways do with the old and the new server and with the store.
//! What they do with the DID's state and with the PLC directory is in the library's
//! `identity`, since the server does the same.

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
/// A word as it is typed.
pub(crate) use solarpds_server::quoted as typed;

use crate::letting::{server_given, shown};
use crate::{note, now_micros};
use remote::{Failed, Remote, text_of};
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, PDS_KIND, PDS_SERVICE, PlcError, Service, State};
use solarpds_server::identity::{Present, address, names};
use solarpds_server::plc_directory;
use solarpds_store::{Account, Seen, Store};
use solarpds_syntax::{Did, SpaceRef};
use std::fmt;
use std::io::IsTerminal;

/// Says something to whoever runs the command: where the library's words go.
pub(crate) fn say(line: &str) {
    println!("{line}");
}

/// What a server would have the account's identity say, to the session there is:
/// where it is, and the key it signs the account's repo with.
fn recommended(server: &Remote) -> Result<State, Failed> {
    let said = server.get("com.atproto.identity.getRecommendedDidCredentials", &[])?;
    recommends(said)
        .map_err(|e| Failed::odd(format!("{}'s recommended credentials: {e}", server.base)))
}

/// The same as it was said. Of an account whose DID is a `did:web` no server says a word of
/// rotation keys, since that has none. The server of this program that an account leaves says
/// only what of the DID is its own, and the names are not.
fn recommends(mut said: Value) -> Result<State, PlcError> {
    if let Value::Map(said) = &mut said {
        for list in ["rotationKeys", "alsoKnownAs"] {
            if said.get(list).is_none() {
                said.insert(list.into(), Value::Array(Vec::new()));
            }
        }
    }
    plc::state_of(&said)
}

/// The DID that the server at an address says is its own.
pub(crate) fn server_did(address: &str) -> Result<String, String> {
    let said = Remote::new(address).get("com.atproto.server.describeServer", &[])?;
    let did = text_of(&said, "did").filter(|did| Did::new(did).is_ok());
    did.map(str::to_owned)
        .ok_or_else(|| format!("{address} does not say which server it is"))
}

/// The address of a server that was given to a flag, as [`server_given`] takes it. One that is
/// asked without TLS may be anywhere if `allow_http`.
fn address_given(flag: &str, url: &str, allow_http: bool) -> Result<String, String> {
    match server_given(flag, url) {
        Err(_) if allow_http && is_address(url) => Ok(url.trim_end_matches('/').to_owned()),
        Err(why) if is_address(url) => {
            Err(format!("{why}. --allow-http has it asked all the same"))
        }
        given => given,
    }
}

/// The words that have `bring-posts` ask the server at this address, as they are typed.
fn from_there(address: &str) -> String {
    let allow = match server_given("", address) {
        Ok(_) => "",
        Err(_) => " --allow-http",
    };
    format!("--from {}{allow}", typed(address))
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

/// The flag that names a PLC directory to another command, if it is not the one that
/// everybody goes by.
pub(crate) fn plc_flag(directory: &str) -> String {
    if directory == plc_directory::DEFAULT {
        return String::new();
    }
    format!(" --plc {}", typed(directory))
}

/// The command that has an account active here again.
fn activates(path: &str, did: &str, directory: &str) -> String {
    let path = typed(path);
    format!("solarpds activate {path} {did}{}", plc_flag(directory))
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

/// A password given as `-`: the first line of standard input, so that it
/// is not left in the shell's history or shown to other users in the list
/// of processes.
fn password_from_stdin() -> Result<String, String> {
    let mut line = String::new();
    // Whoever sees nothing at all takes it for a command that hangs.
    if std::io::stdin().is_terminal() {
        note(format_args!(
            "type the password at the other server. It is shown as it is typed"
        ));
    }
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

/// Refuses a handle another account here has, or has asked for by an operation
/// that is still on its way, before anything is sent to the PLC directory:
/// found out after, it would leave a new account or a move half done, with the
/// operation published for good.
pub(crate) fn handle_free(store: &Store, handle: Option<&str>, did: &str) -> Result<(), String> {
    let Some(handle) = handle else {
        return Ok(());
    };
    match store.account_by_handle(handle).map_err(|e| e.to_string())? {
        Some(other) if other.did != did => Err(format!(
            "another account here, {}, has the handle {handle}",
            other.did
        )),
        Some(_) => Ok(()),
        None => {
            for (whose, operation) in store.operations().map_err(|e| e.to_string())? {
                let Some(operation) = operation.filter(|_| whose != did) else {
                    continue;
                };
                let name = operation.signed.state().handle();
                if name.is_some_and(|name| name.eq_ignore_ascii_case(handle)) {
                    return Err(format!(
                        "another account here, {whose}, has asked for the handle {handle}, by an \
                         operation that is still on its way. If nothing comes of that, `solarpds \
                         {}` with `--close` takes it back",
                        operation.maker.closed_by()
                    ));
                }
            }
            Ok(())
        }
    }
}

/// Keeps a DID's document and handle in the store, as they were read.
fn keep_identity(store: &Store, did: &str, seen: &Seen) -> Result<(), String> {
    let handle = seen.handle.as_deref();
    store
        .set_identity(did, handle, &seen.document, now_micros()?)
        .map_err(|e| e.to_string())
}

/// What a DID says, whether the directory has it or its own host.
fn said_by(now: &Present) -> State {
    now.state.clone().unwrap_or_else(|| {
        let chain = &now.seen.chain;
        let key = chain
            .signing_key()
            .map(|key| ("atproto".to_owned(), key.to_owned()));
        let mut state = State {
            rotation_keys: Vec::new(),
            verification_methods: key.into_iter().collect(),
            also_known_as: Vec::new(),
            services: Vec::new(),
        };
        if let Some(handle) = &now.seen.handle {
            state.also_known_as.push(format!("at://{handle}"));
        }
        if let Some(server) = chain.server() {
            let service = Service {
                kind: PDS_KIND.to_owned(),
                endpoint: server.to_owned(),
            };
            state.services.push((PDS_SERVICE.to_owned(), service));
        }
        state
    })
}

/// Refuses a DID that names as its server what is no server's address. It is shown and asked.
fn plain_address(state: &State, did: &str) -> Result<(), String> {
    match state.pds() {
        Some(pds) if !is_address(pds) => Err(format!(
            "{did} names {}, which is not a server's address",
            shown(Some(pds), "")
        )),
        _ => Ok(()),
    }
}

/// Whether this is the address of a server and nothing else, with TLS or without.
fn is_address(url: &str) -> bool {
    server_given("", &url.replacen("http:", "https:", 1)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::recommends;
    use solarpds_drisl::from_json;

    /// As both this server and the reference answer for a `did:web`.
    #[test]
    fn a_server_that_names_no_rotation_keys_names_none() {
        let said = br##"{"alsoKnownAs":["at://me.test"],
            "verificationMethods":{"atproto":"did:key:zQ3shKey"},
            "services":{"atproto_pds":{"type":"AtprotoPersonalDataServer",
                "endpoint":"https://new.test"}}}"##;
        let state = from_json(said).ok().and_then(|said| recommends(said).ok());
        let state = state.as_ref();
        assert_eq!(state.and_then(|it| it.pds()), Some("https://new.test"));
        assert_eq!(state.map(|it| it.rotation_keys.len()), Some(0));
    }
}
