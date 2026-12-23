//! Permission sets: lists of scopes that someone else keeps, which an app
//! asks for by name.
//!
//! A set is a record in its publisher's repo. Its name leads to it in three
//! steps: the name's domain has a TXT record with the publisher's DID, the
//! DID's document says where their repo is and which key signs it, and
//! their server gives the record with a proof that it is in the repo.
//!
//! What it says decides what an app may do here, so none of those servers
//! is taken at its word. Every block of the proof is hashed, the commit
//! must be signed with the publisher's own key, and the record must be the
//! one their tree has under the set's name. That leaves the first two
//! steps, which are what everyone else in atproto goes by too.
//!
//! Nothing that is asked depends on who wants the set, so what was read for
//! one app is as good for the next.

use super::outside::{Cache, Errand, HOW_ASKED, Missing, NoTurn, Trouble, Wanted};
use super::{Fault, hold};
use solarpds_drisl::{Value, from_json};
use solarpds_mst::MemoryStore;
use solarpds_oauth::include::{PermissionSet, SetError, dns_name, sets_asked};
use solarpds_oauth::scope::{self, ListError};
use solarpds_repo::{CarReader, Commit, PublicKey, atproto_key};
use solarpds_syntax::{Did, Handle};
use std::borrow::Cow;
use std::sync::Arc;

/// The sets read lately, or why they could not be.
pub(super) type Sets = Cache<PermissionSet, Trouble>;

/// How many sets are kept.
const MOST: usize = 16;
/// How many bytes they may come to.
const MOST_BYTES: usize = 256 * 1024;
/// How long one is kept, in milliseconds: an hour. A set hardly ever
/// changes, and each takes three requests to read.
const LASTS_MS: u64 = 60 * 60 * 1000;
/// The longest record a lexicon is read from, in bytes. The longest set seen
/// is seven kilobytes. A record can take forty-eight times its length while it
/// is read, and a proof has room for a quarter of a megabyte.
const MOST_RECORD: usize = 32 * 1024;

/// Where a set is in its publisher's repo, before its name.
const COLLECTION: &str = "com.atproto.lexicon.schema";

/// No sets yet.
pub(super) const fn none() -> Sets {
    Cache::new(MOST, MOST_BYTES, LASTS_MS)
}

/// What a list of scopes comes to.
#[derive(Debug, Clone)]
pub(super) struct Granted {
    /// The scopes the app is to be given: those it asked for that this
    /// server knows, with what each set stands for in the set's place.
    pub scope: String,
    /// The sets asked for, in order and each once, with their names and
    /// what each comes to.
    pub sets: Vec<Granting>,
}

/// One set that was asked for.
#[derive(Debug, Clone)]
pub(super) struct Granting {
    /// Its name.
    pub nsid: String,
    /// The set, with what its publisher calls it.
    pub set: Arc<PermissionSet>,
    /// What it comes to, as a list of scopes, for the service it was asked
    /// for with. Empty if that is nothing.
    pub scopes: String,
}

/// Why a list of scopes could not be made out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NotGranted {
    /// It is too long, or what it comes to is.
    List(ListError),
    /// This set could not be read.
    Set(String, Missing),
}

impl From<ListError> for NotGranted {
    fn from(why: ListError) -> NotGranted {
        NotGranted::List(why)
    }
}

/// What an app is told that asked for it.
impl From<NotGranted> for Fault {
    fn from(why: NotGranted) -> Fault {
        let scope = |description: String| Fault::new(400, "invalid_scope", description);
        match why {
            NotGranted::List(why) => scope(why.to_string()),
            NotGranted::Set(_, Missing::NoTurn(why)) => why.into(),
            NotGranted::Set(nsid, Missing::Theirs(why)) => {
                let why: Cow<'_, str> = match why {
                    // The reason is in the log.
                    Trouble::Unreachable(_) => {
                        format!("a server it is kept on could not be reached: {HOW_ASKED}").into()
                    }
                    Trouble::Status(status) => {
                        format!("a server it is kept on answered {status}").into()
                    }
                    Trouble::Unfit(why) => why.into(),
                };
                scope(format!(
                    "the permission set {nsid} could not be read: {why}"
                ))
            }
        }
    }
}

/// Makes out what `asked`, a list that [`scope::check_list`] has passed,
/// comes to. Every set in it is read, or none of it is given: a person must
/// not be asked to agree to less than the app will believe it has.
pub(super) fn grant(errand: &mut Errand<'_>, asked: &str) -> Result<Granted, NotGranted> {
    let mut sets = Vec::new();
    for include in sets_asked(asked)? {
        let nsid = include.nsid.into_owned();
        let trouble = |why| NotGranted::Set(nsid.clone(), why);
        let set = find(errand, &nsid).map_err(trouble)?;
        let scopes = set
            .expand(include.aud.as_deref())
            .map_err(|why| trouble(Missing::Theirs(unfit(why))))?;
        sets.push(Granting { nsid, set, scopes });
    }
    let scopes: Vec<String> = sets.iter().map(|set| set.scopes.clone()).collect();
    Ok(Granted {
        scope: scope::grant(asked, &scopes)?,
        sets,
    })
}

/// What is wrong with a set's document.
fn unfit(why: SetError) -> Trouble {
    Trouble::Unfit(match why {
        SetError::WrongDocument => "its record is not its document",
        SetError::NotASet => "it is not a permission set",
        SetError::TooLong => "it is too long",
    })
}

/// Finds the set called `nsid`, from memory or from where it is kept.
fn find(errand: &mut Errand<'_>, nsid: &str) -> Result<Arc<PermissionSet>, Missing> {
    let memory = errand.memory();
    let now_ms = errand.began_ms();
    let kept = || {
        let kept = hold(&memory.sets).find(nsid, u64::MAX, now_ms)?;
        Some(kept.map(|kept| kept.value).map_err(Missing::Theirs))
    };
    if let Some(kept) = kept() {
        return kept;
    }
    errand.begin()?;
    // Someone else may have read it while this one waited for its turn.
    if let Some(kept) = kept() {
        return kept;
    }
    let has_time = errand.has_time();
    let set = match read(errand, nsid) {
        Ok(set) => Ok(Arc::new(set)),
        Err(Missing::Theirs(why)) => {
            if let Trouble::Unreachable(why) = &why {
                errand.unreachable(nsid, why);
                if !has_time {
                    return Err(NoTurn::Busy.into());
                }
            }
            Err(why)
        }
        Err(why) => return Err(why),
    };
    let size = set.as_ref().map_or(0, |set| set.size());
    hold(&memory.sets).keep(nsid, set.clone(), size, now_ms);
    set.map_err(Missing::Theirs)
}

/// Reads a set from where it is kept, checking all of it.
fn read(errand: &mut Errand<'_>, nsid: &str) -> Result<PermissionSet, Missing> {
    let record = published(errand, nsid)?;
    let _parsing = hold(&errand.memory().parsing);
    let record = Value::decode(&record)
        .map_err(|_| Missing::Theirs(Trouble::Unfit("its record cannot be read")))?;
    PermissionSet::read(nsid, &record).map_err(|why| Missing::Theirs(unfit(why)))
}

/// The record of the lexicon called `nsid`, a set or any other, from its
/// publisher's repo, with the proof that it is there checked. What it says
/// is for the caller to read, holding [`Memory::parsing`]: a stranger wrote
/// it.
///
/// [`Memory::parsing`]: crate::oauth::Memory::parsing
pub(crate) fn published(errand: &mut Errand<'_>, nsid: &str) -> Result<Vec<u8>, Missing> {
    let unfit = |why| Missing::Theirs(Trouble::Unfit(why));
    let name = dns_name(nsid).ok_or(unfit("its name has no domain"))?;
    let did = publisher(&errand.texts(&name)?).map_err(unfit)?;
    let document = document_url(&did).ok_or(unfit(
        "its publisher's DID is not one that can be looked up",
    ))?;
    let document = errand.get(&document, Wanted::Identity)?;
    let (key, host) = identity(errand, &document, &did).map_err(unfit)?;
    let proof = errand.get(
        &format!(
            "https://{host}/xrpc/com.atproto.sync.getRecord?did={did}&collection={COLLECTION}&rkey={nsid}"
        ),
        Wanted::Record,
    )?;
    let record = proven(&proof, &did, &key, &format!("{COLLECTION}/{nsid}")).map_err(unfit)?;
    if record.len() > MOST_RECORD {
        return Err(unfit("it is too long"));
    }
    Ok(record)
}

/// The DID that the TXT records of a set's domain name: there must be one
/// record that names one, as for a handle.
fn publisher(records: &[String]) -> Result<String, &'static str> {
    let mut named = records
        .iter()
        .filter_map(|record| record.strip_prefix("did="));
    match (named.next(), named.next()) {
        (Some(did), None) if Did::new(did).is_ok() => Ok(did.to_owned()),
        (Some(_), None) => Err("its domain names a publisher by something other than a DID"),
        (Some(_), Some(_)) => Err("its domain names more than one publisher"),
        (None, _) => Err("its domain does not say who publishes it"),
    }
}

/// Where a DID's document is. Only the two kinds atproto has, and of the
/// second only those that are a domain and nothing more, as atproto has it.
pub(crate) fn document_url(did: &str) -> Option<String> {
    if let Some(host) = did.strip_prefix("did:web:") {
        return Handle::new(host)
            .is_ok()
            .then(|| format!("https://{host}/.well-known/did.json"));
    }
    let did = crate::plc_directory::checked(did).ok()?;
    Some(format!("{}/{did}", crate::plc_directory::DEFAULT))
}

/// Text in a map, by its name.
fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    match value.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// What the document of `did` says that is needed here: the key that signs
/// their repo, and the host it is on.
pub(crate) fn identity(
    errand: &Errand<'_>,
    document: &[u8],
    did: &str,
) -> Result<(PublicKey, String), &'static str> {
    // One at a time: see where a client's document is read.
    let _parsing = hold(&errand.memory().parsing);
    let document =
        from_json(document).map_err(|_| "its publisher's DID document cannot be read")?;
    if text(&document, "id") != Some(did) {
        return Err("its publisher's DID document is another's");
    }
    let key = atproto_key(&document).ok_or("its publisher's DID document has no signing key")?;
    let host = host(&document, did)
        .ok_or("its publisher's DID document does not say where their repo is")?;
    Ok((key, host.to_owned()))
}

/// The host the repo of `did` is on, by its document. The address has to be
/// `https://` and a name, and nothing more but a slash.
pub(crate) fn host<'v>(document: &'v Value, did: &str) -> Option<&'v str> {
    let Some(Value::Array(services)) = document.get("service") else {
        return None;
    };
    let service = services.iter().find(|service| {
        text(service, "id").is_some_and(|id| id.strip_prefix(did).unwrap_or(id) == "#atproto_pds")
    })?;
    if text(service, "type") != Some("AtprotoPersonalDataServer") {
        return None;
    }
    let host = text(service, "serviceEndpoint")?.strip_prefix("https://")?;
    let host = host.strip_suffix('/').unwrap_or(host);
    Handle::new(host).is_ok().then_some(host)
}

/// The record at `path` in the repo of `did`, out of a CAR file that proves
/// it is there: a commit signed with `key`, the parts of the repo's tree on
/// the way to it, and it. Each block is what its name says, by its hash, so
/// whoever sent them could have left some out and not changed any.
pub(crate) fn proven(
    car: &[u8],
    did: &str,
    key: &PublicKey,
    path: &str,
) -> Result<Vec<u8>, &'static str> {
    const BROKEN: &str = "the proof of its record is not well formed";
    let car = CarReader::new(car).map_err(|_| BROKEN)?;
    let &[root] = car.roots() else {
        return Err(BROKEN);
    };
    let mut blocks = MemoryStore::new();
    for block in car {
        let (cid, data) = block.map_err(|_| BROKEN)?;
        if !cid.matches(data) {
            return Err(BROKEN);
        }
        blocks.put(cid, data.to_vec());
    }
    let commit = blocks.bytes(&root).ok_or(BROKEN)?;
    let commit = Commit::decode(commit).map_err(|_| BROKEN)?;
    if commit.did != did {
        return Err("the proof of its record is from another repo");
    }
    if commit.verify(key).is_err() {
        return Err("the proof of its record is not signed by its publisher");
    }
    let record = solarpds_mst::get(&mut blocks, &commit.data, path.as_bytes())
        .map_err(|_| BROKEN)?
        .ok_or("its publisher's repo has no record of it")?;
    blocks.remove(&record).ok_or(BROKEN)
}
