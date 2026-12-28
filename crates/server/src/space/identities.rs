//! Who other people are: the key that what someone signs is checked with, and
//! where their servers are, by their DID.
//!
//! An account that is active here is read from the store, which knows it
//! better than anyone. Every other is looked up by its document, one that
//! has been deactivated here too, since it may have moved away. What was
//! looked up is good for ten minutes, or for one if it is of an account that is
//! here and is not active: that comes and goes, and its document changes when it
//! does. When it cannot be had again just then, the last there was may still
//! serve, and for how long goes by why that is:
//!
//! - A directory or a server that is down does not stop those who came before:
//!   up to a day.
//! - A crowd that has taken every turn: up to an hour. Whoever is judged by
//!   it can be one of the crowd.
//! - Whoever asks has used up what their own network may ask: not at all. Else
//!   they would say themselves by how old a key they are judged.
//!
//! A signature that a kept key does not check has the document read once
//! more, since the key may have been changed: see [`signed`]. That is done
//! once a minute for each DID and no more, as anyone can send a signature
//! that is no good. A document that was read just now, for that very
//! signature, counts as the one of that minute. So whoever sends such
//! signatures in somebody's name gets the same answers, after the same
//! look-ups, whether that somebody was known here a moment ago or not.
//!
//! Nothing here says no for good unless it knows. While a document cannot be
//! had, whoever asks is told to come back.

use super::memory::short;
use super::{Failure, Office, passing};
use crate::oauth::outside::Cache;
use crate::oauth::{Errand, Memory, Missing, NoTurn, Trouble, hold};
use crate::respond::internal;
use solarpds_drisl::{Value, from_json};
use solarpds_repo::{PublicKey, atproto_key};
use solarpds_space::CLOCK_SKEW_SECS;
use solarpds_syntax::{Did, Handle};
use std::sync::Arc;

/// How many are kept. A large space has that many who write in it.
const MOST: usize = 512;
/// How many bytes they may come to. One of the usual kind is about 400.
const MOST_BYTES: usize = 256 * 1024;
/// How long one is gone by without asking again, in milliseconds.
const FRESH_MS: u64 = 10 * 60 * 1000;
/// How long one serves when it cannot be asked for again because everyone's
/// turns are taken.
const CROWDED_MS: u64 = 60 * 60 * 1000;
/// The same when it does not come though it was asked for.
const LASTS_MS: u64 = 24 * 60 * 60 * 1000;
/// How long after a document was read because a signature was no good by it
/// that is done again.
const AGAIN_MS: u64 = 60 * 1000;
/// The most services kept of one document.
const MOST_SERVICES: usize = 16;
/// The longest name of a service kept, in bytes.
const MAX_SERVICE_ID: usize = 128;
/// The longest address of one.
const MAX_ENDPOINT: usize = 512;

/// Where an account's repo is, and the spaces that are its own.
const PDS: &str = "#atproto_pds";

/// What someone's DID document says that is needed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    /// The key what they sign is checked with, `#atproto`. A document need
    /// not have one: that of an app which looks after spaces has only its
    /// address.
    pub key: Option<PublicKey>,
    /// Their services.
    pub services: Vec<Service>,
}

/// One of the services in a DID document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Service {
    /// Its name, from the `#` on.
    pub id: String,
    /// Its address, as it stands there. See [`Identity::origin`].
    pub endpoint: String,
}

impl Identity {
    /// Where to ask the service called `id`, which begins with `#`. `None`
    /// if there is none, or it is at no address this server asks.
    pub(crate) fn origin(&self, id: &str) -> Option<String> {
        let mut services = self.services.iter();
        origin(&services.find(|service| service.id == id)?.endpoint)
    }

    /// The server their account is on, which is the host of their spaces.
    pub(crate) fn pds(&self) -> Option<String> {
        self.origin(PDS)
    }

    /// About how many bytes it takes.
    fn size(&self) -> usize {
        let text = |service: &Service| service.id.len() + service.endpoint.len();
        let services = self.services.iter().map(|s| text(s) + size_of::<Service>());
        size_of::<Identity>() + services.sum::<usize>()
    }
}

/// The part of an address that this server goes by: `https://` and a name,
/// for whatever is on port 443 there. `None` for an address of any other
/// kind, and for one that has a user's name, a query or a fragment in it.
/// What path it has is left out.
pub(crate) fn origin(address: &str) -> Option<String> {
    const SCHEME: &str = "https://";
    let scheme = address.get(..SCHEME.len())?;
    let rest = address.get(SCHEME.len()..)?;
    let unfit = |c: char| matches!(c, '@' | '?' | '#' | '\\') || c.is_whitespace();
    if !scheme.eq_ignore_ascii_case(SCHEME) || rest.contains(unfit) {
        return None;
    }
    let host = rest.split('/').next()?;
    let host = host.strip_suffix(":443").unwrap_or(host);
    // The rules for a handle are those for a name anyone can look up. So this
    // is never a number, nor a name of one part.
    Handle::new(host).ok()?;
    Some(format!("{SCHEME}{}", host.to_ascii_lowercase()))
}

/// The people looked up lately.
pub(super) struct Identities {
    /// What their documents said, or why they could not be read.
    known: Cache<Identity, Trouble>,
    /// Whose document was read because a signature was no good by it, by a
    /// short hash of their DID, and when. The oldest is first.
    again: Vec<(u64, u64)>,
}

impl Identities {
    /// Nobody.
    pub(super) const fn new() -> Identities {
        Identities {
            known: Cache::new(MOST, MOST_BYTES, LASTS_MS),
            again: Vec::new(),
        }
    }

    /// Whether a document may be read again because a signature was no good.
    /// If so that is noted, before it is done: of many who come at once with
    /// such a signature only one has it read.
    fn may_look_again(&mut self, did: &str, now_ms: u64) -> bool {
        self.again
            .retain(|(_, since)| now_ms.saturating_sub(*since) < AGAIN_MS);
        let did = short(&[did]);
        if self.again.iter().any(|(there, _)| *there == did) {
            return false;
        }
        if self.again.len() >= MOST {
            self.again.remove(0);
        }
        self.again.push((did, now_ms));
        true
    }

    /// Forgets that note: it came to nothing.
    fn did_not_look(&mut self, did: &str) {
        let did = short(&[did]);
        self.again.retain(|(there, _)| *there != did);
    }
}

/// Why it cannot be said who someone is.
#[derive(Debug, Clone)]
pub(crate) enum Unknown {
    /// Their DID has no document that says it, or there is no such DID. What
    /// that means for the request is for whoever asked to say.
    Nobody,
    /// It could not be found out just now. This is what to answer, whatever
    /// was asked: never 400 or 401, which a server that has word for this one
    /// takes for the last word, and for which someone who reads a space throws
    /// away their credential.
    NotNow(Failure),
}

/// Why a signature is no good.
#[derive(Debug, Clone)]
pub(crate) enum Unsigned {
    /// Nobody is there who could have made it, or they have no key.
    Nobody,
    /// It is not theirs.
    Not,
    /// It could not be found out just now. See [`Unknown::NotNow`].
    NotNow(Failure),
}

impl From<Unknown> for Unsigned {
    fn from(why: Unknown) -> Unsigned {
        match why {
            Unknown::Nobody => Unsigned::Nobody,
            Unknown::NotNow(failure) => Unsigned::NotNow(failure),
        }
    }
}

/// Someone, and how that is known.
struct Known {
    /// What is known of them.
    identity: Arc<Identity>,
    /// Since when, by the memory's clock, or `None` for an account here.
    read_ms: Option<u64>,
    /// Why it could not be read afresh, if it is older than it should be.
    late: Option<Failure>,
}

/// Who `did` is. With `fresh`, what was read more than a minute ago is not
/// gone by, for someone who found that what it said is no longer so.
///
/// It is called with the store free: this takes it for a moment, and then may
/// wait for a turn.
pub(crate) fn identity(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    did: Did<'_>,
    fresh: bool,
) -> Result<Arc<Identity>, Unknown> {
    let at_most_ms = if fresh { AGAIN_MS } else { FRESH_MS };
    known(office, errand, did, at_most_ms).map(|known| known.identity)
}

/// Forgets that `did` could not be looked up, for one who asked of this
/// server's own accord. That is remembered for a minute, and whoever comes
/// meanwhile is told to come back. After a power cut the box is there before the
/// router is, and nobody is to be kept out for longer than the router is away.
pub(super) fn forget_failure(memory: &Memory, did: Did<'_>) {
    let mut identities = hold(&memory.spaces.identities);
    identities.known.forget_failure(did.as_str());
}

/// Whether `did` signed something, as `good` says of the key it is given.
/// `made` is when they say they made it, in seconds, if they say.
///
/// If the key that is kept does not check it, their document is read again
/// and it is tried once more. Where that may not be done yet, a signature
/// that is no good is only said to be so if it is said to be older than the
/// key it was tried with. A newer one can be the first with a new key.
pub(crate) fn signed(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    did: Did<'_>,
    made: Option<u64>,
    good: &dyn Fn(&PublicKey) -> bool,
) -> Result<(), Unsigned> {
    let judge = |known: &Known| match &known.identity.key {
        Some(key) if good(key) => Ok(()),
        Some(_) => Err(Unsigned::Not),
        None => Err(Unsigned::Nobody),
    };
    let first = known(office, errand, did, FRESH_MS)?;
    let Err(why) = judge(&first) else {
        return Ok(());
    };
    if let Some(late) = first.late {
        return Err(Unsigned::NotNow(late));
    }
    let Some(read_ms) = first.read_ms else {
        // It is the store's own.
        return Err(why);
    };
    let memory = errand.memory();
    let identities = &memory.spaces.identities;
    let may = hold(identities).may_look_again(did.as_str(), memory.now_ms());
    if read_ms >= errand.began_ms() {
        // It was read just now, and that was the look of this minute.
        return Err(why);
    }
    if !may {
        // Where that look found nothing, nobody who asks about somebody that
        // was never known here is told more.
        if let Some(Err(trouble)) = kept(memory, did.as_str(), read_ms.saturating_add(1)) {
            return Err(unknown(&Missing::Theirs(trouble)).into());
        }
        let age_secs = memory.now_ms().saturating_sub(read_ms) / 1000;
        let read = memory.spaces.now_secs().saturating_sub(age_secs);
        let older = |made: u64| made.saturating_add(CLOCK_SKEW_SECS) < read;
        return Err(if made.is_some_and(older) {
            why
        } else {
            Unsigned::NotNow(not_yet())
        });
    }
    let second = match look_up(errand, did, read_ms.saturating_add(1)) {
        Ok(second) => second,
        Err(missing) => {
            if matches!(missing, Missing::NoTurn(_)) {
                hold(identities).did_not_look(did.as_str());
            }
            return Err(unknown(&missing).into());
        }
    };
    judge(&second)
}

/// The refusal of a signature that may be good by a key that is not known
/// here yet.
fn not_yet() -> Failure {
    Failure::new(
        503,
        "ServiceUnavailable",
        "the signature is not made with the key that is known here, and whether that has been \
         changed was looked up a moment ago: try again in a minute",
    )
}

/// What not having a document comes to.
fn unknown(why: &Missing) -> Unknown {
    passing(why).map_or(Unknown::Nobody, Unknown::NotNow)
}

/// Who `did` is, by what was read no longer than `at_most_ms` ago, or by what
/// is older if nothing newer can be had just now and that is not the doing of
/// whoever asks.
fn known(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    did: Did<'_>,
    at_most_ms: u64,
) -> Result<Known, Unknown> {
    let at_most_ms = match own(office, did).map_err(Unknown::NotNow)? {
        Own::Active(own) => {
            return Ok(Known {
                identity: Arc::new(own),
                read_ms: None,
                late: None,
            });
        }
        // What was read may be from before it came here and went on to somewhere
        // else. The server it names then may still take word for the spaces of the
        // account, and nobody at the right one hears of it.
        Own::Away => at_most_ms.min(AGAIN_MS),
        Own::Not => at_most_ms,
    };
    let since = errand.began_ms().saturating_sub(at_most_ms);
    let missing = match look_up(errand, did, since) {
        Ok(known) => return Ok(known),
        Err(missing) => missing,
    };
    let why = unknown(&missing);
    let oldest = match missing {
        Missing::NoTurn(NoTurn::TooOften) => return Err(why),
        Missing::NoTurn(NoTurn::Busy) => errand.began_ms().saturating_sub(CROWDED_MS),
        // It goes by itself when it is a day old.
        Missing::Theirs(_) => 0,
    };
    match (&why, kept(errand.memory(), did.as_str(), oldest)) {
        (Unknown::NotNow(late), Some(Ok((identity, read_ms)))) => Ok(Known {
            identity,
            read_ms: Some(read_ms),
            late: Some(late.clone()),
        }),
        _ => Err(why),
    }
}

/// What this server has of somebody.
enum Own {
    /// An account that is active, and this is who they are.
    Active(Identity),
    /// An account that is not.
    Away,
    /// No account.
    Not,
}

/// Who an account here is, if there is one and it is active.
fn own(office: Office<'_>, did: Did<'_>) -> Result<Own, Failure> {
    let (key, document) = {
        let app = office.app();
        let store = app.store();
        let Some(account) = store.account(did.as_str())? else {
            return Ok(Own::Not);
        };
        if store.account_status(&account)?.is_some() {
            return Ok(Own::Away);
        }
        (store.service_token_key(&account)?, store.did_doc(&account)?)
    };
    let services = match document {
        Some(document) => {
            let document = Value::decode(&document)
                .map_err(|_| internal("a stored DID document is malformed"))?;
            services(&document, did.as_str())
        }
        // One that has never been given its document is here all the same.
        None => vec![Service {
            id: PDS.into(),
            endpoint: office.memory.origin.clone(),
        }],
    };
    Ok(Own::Active(Identity { key, services }))
}

/// Someone who is kept, and when their document was read.
type Kept = (Arc<Identity>, u64);

/// What is kept of `did` that was read at `since_ms` or later, or why it
/// could not be read a moment ago.
fn kept(memory: &Memory, did: &str, since_ms: u64) -> Option<Result<Kept, Trouble>> {
    let now_ms = memory.now_ms();
    let at_most_ms = now_ms.saturating_sub(since_ms);
    let mut identities = hold(&memory.spaces.identities);
    let found = identities.known.find(did, at_most_ms, now_ms)?;
    Some(found.map(|kept| (kept.value, now_ms.saturating_sub(kept.age_ms))))
}

/// Who `did` is by their document, as it was read at `since_ms` or later, or
/// as it is read now.
fn look_up(errand: &mut Errand<'_>, did: Did<'_>, since_ms: u64) -> Result<Known, Missing> {
    let memory = errand.memory();
    let did = did.as_str();
    let look = || {
        kept(memory, did, since_ms).map(|found| match found {
            Ok((identity, read_ms)) => Ok(Known {
                identity,
                read_ms: Some(read_ms),
                late: None,
            }),
            Err(why) => Err(Missing::Theirs(why)),
        })
    };
    if let Some(found) = look() {
        return found;
    }
    let Some(document) = memory.directory.document(did) else {
        return Err(Missing::Theirs(Trouble::Unfit(
            "it is no DID that this server can look up",
        )));
    };
    // Else the turn to ask the PLC directory is taken with the question.
    if errand.has_one_turn() || did.starts_with("did:web:") {
        // Someone else may have read it while this waited for its turn.
        errand.begin()?;
        if let Some(found) = look() {
            return found;
        }
    }
    let fair = errand.has_time();
    let read = match errand.document(&document) {
        Ok(document) => {
            // One at a time: see where a client's document is read.
            let _parsing = hold(&memory.parsing);
            read(&document, did).map_err(Trouble::Unfit)
        }
        Err(Missing::Theirs(why)) => Err(why),
        Err(no_turn) => return Err(no_turn),
    };
    if let Err(Trouble::Unreachable(why)) = &read {
        errand.unreachable(document.url(), why);
    }
    let read = read.map(Arc::new);
    // What did not come because the time was spent on something else says
    // nothing about it.
    if read.is_ok() || fair {
        let size = read.as_ref().map_or(0, |identity| identity.size());
        let mut identities = hold(&memory.spaces.identities);
        let known = &mut identities.known;
        known.keep(did, read.clone(), size, errand.began_ms());
    }
    Ok(Known {
        identity: read.map_err(Missing::Theirs)?,
        read_ms: Some(errand.began_ms()),
        late: None,
    })
}

/// What is needed of the document of `did`.
fn read(document: &[u8], did: &str) -> Result<Identity, &'static str> {
    let document = from_json(document).map_err(|_| "its document cannot be read")?;
    if !matches!(document.get("id"), Some(Value::Text(id)) if id == did) {
        return Err("its document is another's");
    }
    Ok(Identity {
        key: atproto_key(&document),
        services: services(&document, did),
    })
}

/// The services in the document of `did`, those that have a name and an
/// address of the usual length. Of several with one name the first counts.
fn services(document: &Value, did: &str) -> Vec<Service> {
    let Some(Value::Array(all)) = document.get("service") else {
        return Vec::new();
    };
    let service = |service: &Value| {
        let (Some(Value::Text(id)), Some(Value::Text(endpoint))) =
            (service.get("id"), service.get("serviceEndpoint"))
        else {
            return None;
        };
        let id = id.strip_prefix(did).unwrap_or(id);
        let fits = id.starts_with('#') && id.len() <= MAX_SERVICE_ID;
        (fits && endpoint.len() <= MAX_ENDPOINT).then(|| Service {
            id: id.into(),
            endpoint: endpoint.clone(),
        })
    };
    all.iter().filter_map(service).take(MOST_SERVICES).collect()
}

#[cfg(test)]
#[path = "identities_tests.rs"]
mod tests;
