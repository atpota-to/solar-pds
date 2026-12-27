//! Finding out about an app from its id.
//!
//! No app is registered here. An app's id is the address of a document that
//! says where answers to it may be sent, what it may ask for and which keys
//! it signs with, and whoever controls that address is the app. One under
//! development says as much in the id itself.

use super::outside::{Cache, Errand, HOW_ASKED, Missing, NoTurn, Trouble, Wanted};
use super::{Fault, hold};
use solarpds_drisl::{Value, from_json};
use solarpds_oauth::assertion::read_keys;
use solarpds_oauth::client::{Client, ClientAuth, ClientId, DocumentUrl};
use solarpds_oauth::jwk::Key;
use std::sync::Arc;

/// What the documents read lately said, or what was wrong with them: a
/// client that asks again and again is told without its document being read
/// each time. Each is kept under the whole of its id, letter for letter, and
/// has that id in it, so an id that leads to the same place but is written
/// another way is another client, and does not touch this one.
pub(super) type Documents = Cache<App, Fault>;

/// How many documents are kept.
const MOST: usize = 32;
/// How many bytes they may come to, as they are kept: a document itself is
/// not. What an ordinary one leaves is a kilobyte or two, and what one of the
/// largest size leaves is up to 160 KiB.
const MOST_BYTES: usize = 256 * 1024;
/// How long one is kept, in milliseconds: ten minutes, as the reference
/// keeps them.
const LASTS_MS: u64 = 10 * 60 * 1000;

/// A request is refused only on the word of a copy no older than this, in
/// milliseconds. An older one is read again first: whoever runs the app may
/// have put right what was wrong with it.
pub(crate) const SURE_MS: u64 = 60_000;

/// An app, as its document has it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct App {
    /// Where it may be answered, and what it may ask for.
    pub client: Client,
    /// The keys it says who it is with, by their ids, if that is how it
    /// does. There may be none that is of use here.
    pub keys: Option<Vec<(String, Key)>>,
    /// The keys in the document of an app that signs in without one, if it
    /// lists any. They are for what the app says to whoever keeps a space, and
    /// for nothing else: whoever signs in to it shows no such key.
    pub attests_with: Vec<(String, Key)>,
}

impl App {
    /// About how many bytes it takes. A text costs more than its length, and
    /// a document can have four thousand short ones.
    fn size(&self) -> usize {
        /// What a text takes besides its bytes, with what is lost where each
        /// piece of memory is rounded up.
        const TEXT: usize = size_of::<String>() + 16;
        let uris = self.client.redirect_uris.iter().map(|uri| uri.len() + TEXT);
        let keys = self.keys.iter().flatten().chain(&self.attests_with);
        let keys = keys.map(|(id, key)| id.len() + TEXT + size_of_val(key));
        let keys_at = match &self.client.auth {
            ClientAuth::KeysAt(url) => url.len(),
            _ => 0,
        };
        size_of::<App>() + self.client.scope.len() + keys_at + uris.chain(keys).sum::<usize>()
    }
}

/// An app that was found.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    /// The app.
    pub app: Arc<App>,
    /// How long ago its document was read, in milliseconds.
    pub age_ms: u64,
}

/// No documents yet.
pub(super) const fn documents() -> Documents {
    Cache::new(MOST, MOST_BYTES, LASTS_MS)
}

/// Finds the app called `id`, from a copy of its document no older than
/// `at_most_ms` or from the document itself.
///
/// A document that is wrong or cannot be had is `invalid_client_metadata`.
/// That is a refusal of this one request: a client does not take it to mean
/// that it is signed out.
pub(crate) fn find(errand: &mut Errand<'_>, id: &str, at_most_ms: u64) -> Result<Found, Fault> {
    let document = match ClientId::parse(id)? {
        ClientId::Loopback(client) => {
            return Ok(Found {
                app: Arc::new(App {
                    client,
                    keys: None,
                    attests_with: Vec::new(),
                }),
                age_ms: 0,
            });
        }
        ClientId::Discoverable(document) => document,
    };
    if let Some(kept) = kept(errand, id, at_most_ms) {
        return kept;
    }
    errand.begin()?;
    // Someone else may have read it while this one waited for its turn.
    if let Some(kept) = kept(errand, id, at_most_ms) {
        return kept;
    }
    // What did not come because the time had gone to somebody else's server is
    // held neither against the app nor against whoever comes with it.
    let fair = errand.has_time();
    let app = read(errand, &document).map(Arc::new);
    if app.is_err() && !fair {
        return Err(NoTurn::Busy.into());
    }
    let size = app
        .as_ref()
        .map_or_else(|why| why.description.len(), |app| app.size());
    hold(&errand.memory().documents).keep(id, app.clone(), size, errand.began_ms());
    app.map(|app| Found { app, age_ms: 0 })
}

/// Finds the app called `id` and judges something by it. An app that is
/// refused by an old copy of its document is judged once more by a new one.
pub(super) fn judged<T>(
    errand: &mut Errand<'_>,
    id: &str,
    judge: impl Fn(&App) -> Result<T, Fault>,
) -> Result<(Arc<App>, T), Fault> {
    let found = find(errand, id, u64::MAX)?;
    let judged = match judge(&found.app) {
        Err(_) if found.age_ms > SURE_MS => {
            let found = find(errand, id, SURE_MS)?;
            let judged = judge(&found.app)?;
            return Ok((found.app, judged));
        }
        judged => judged?,
    };
    Ok((found.app, judged))
}

/// What is remembered of the app called `id`, if that is new enough.
fn kept(errand: &Errand<'_>, id: &str, at_most_ms: u64) -> Option<Result<Found, Fault>> {
    let mut documents = hold(&errand.memory().documents);
    let kept = documents.find(id, at_most_ms, errand.began_ms())?;
    Some(kept.map(|kept| Found {
        app: kept.value,
        age_ms: kept.age_ms,
    }))
}

/// Reads an app's document, and its keys if they are kept apart from it.
fn read(errand: &mut Errand<'_>, document: &DocumentUrl<'_>) -> Result<App, Fault> {
    let body = errand
        .get(document.url(), Wanted::Document)
        .map_err(|why| {
            unread(
                errand,
                "the client's metadata document",
                document.url(),
                why,
            )
        })?;
    // One is taken apart at a time, as with the bodies of requests: a
    // stranger's thirty-two kilobytes can come to a megabyte.
    let parsing = hold(&errand.memory().parsing);
    let said = json(&body, "the client's metadata document")?;
    let mut client = document.read(&said)?;
    // A key set with something wrong in it is no reason to keep anybody from
    // signing in to an app that signs in without one.
    let attests_with = match (&client.auth, said.get("jwks")) {
        (ClientAuth::None, Some(set)) => read_keys(set).unwrap_or_default(),
        _ => Vec::new(),
    };
    drop(said);
    drop(parsing);
    let keys = match &mut client.auth {
        ClientAuth::None => None,
        // They are kept once.
        ClientAuth::Keys(keys) => Some(std::mem::take(keys)),
        ClientAuth::KeysAt(url) => {
            let body = errand
                .get(url, Wanted::Keys)
                .map_err(|why| unread(errand, "the client's keys", url, why))?;
            let _parsing = hold(&errand.memory().parsing);
            let keys = read_keys(&json(&body, "the client's key set")?);
            Some(keys.ok_or_else(|| wrong("the client's key set has no list of keys"))?)
        }
    };
    Ok(App {
        client,
        keys,
        attests_with,
    })
}

/// What a client is told is wrong with what it says of itself.
fn wrong(description: impl Into<std::borrow::Cow<'static, str>>) -> Fault {
    Fault::new(400, "invalid_client_metadata", description)
}

/// Reads JSON. Fractions and names given twice are refused with the rest of
/// what is not well formed.
fn json(body: &[u8], what: &str) -> Result<Value, Fault> {
    from_json(body).map_err(|_| {
        wrong(format!(
            "{what} is not JSON this server can read: it takes no fractions, and no name twice"
        ))
    })
}

/// What a client is told when `what`, at an address it gave, could not be
/// read. The address has been checked and has nothing in it but printable
/// ASCII. Why it could not be reached goes to the log alone: a stranger
/// could learn from it what there is on the network this server is on.
fn unread(errand: &Errand<'_>, what: &str, url: &str, why: Missing) -> Fault {
    match why {
        Missing::NoTurn(why) => why.into(),
        Missing::Theirs(Trouble::Status(status)) => {
            let more = if (300..400).contains(&status) {
                ", and redirects are not followed"
            } else {
                ""
            };
            wrong(format!(
                "{what} could not be read: its server answered {status}{more}"
            ))
        }
        Missing::Theirs(Trouble::Unfit(why)) => wrong(format!("{what} could not be read: {why}")),
        Missing::Theirs(Trouble::Unreachable(why)) => {
            errand.unreachable(url, &why);
            wrong(format!("{what} could not be reached: {HOW_ASKED}"))
        }
    }
}
