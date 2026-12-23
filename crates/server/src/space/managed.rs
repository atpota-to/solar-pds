//! Asking the app that manages a space who may read and write in it. Its
//! authority has said in the space's policy which app that is, and keeps no
//! list of members itself.
//!
//! The app is asked each time, and nothing it says is kept: whoever it has
//! just put out is out. What it answers lets somebody in, so only an answer
//! that is right in every part is one. Whatever else comes is no answer, which
//! is never the same as a no: a reader would lose its place, and another
//! server would give up on what it has to tell.

use super::identities::{Identity, Unknown, identity};
use super::memory::short;
use super::{Office, passing};
use crate::oauth::{Ask, Errand, Missing, NoTurn, Trouble, hold};
use crate::respond::service_token;
use solarpds_drisl::{Value, from_json};
use solarpds_store::space::Hosted;
use solarpds_syntax::Did;
use std::sync::Arc;
use std::time::Duration;

/// The method an app is asked with.
const CHECK_ACCESS: &str = "com.atproto.managedspace.checkAccess";

/// How long the app has to answer, as long as the reference gives it.
pub(super) const PATIENCE: Duration = Duration::from_secs(10);

/// What the app says that someone may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Access {
    /// Whether they may read the space.
    pub read: bool,
    /// Whether what they write counts.
    pub write: bool,
}

/// Asks `app`, which the policy of `space` names, what `repo` may do there:
/// the DID of whoever asks or writes, if that is known. `client_id` is the
/// app they ask through, where that is shown. `known` says whether they are
/// known in the space, as they have shown: strangers wait for one another and
/// keep nobody else from being asked about.
///
/// The question is signed by the space's authority, for which the store is
/// taken: it is not to be held. What comes back is a yes or a no from the
/// app, or why there is neither, some of which may pass.
pub(super) fn access(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    space: &Hosted,
    app: &str,
    repo: Option<&str>,
    client_id: Option<&str>,
    known: bool,
) -> Result<Access, Missing> {
    errand.at_app(short(&[app]), known, |errand| {
        asked(office, errand, space, app, repo, client_id)
    })
}

/// The same, once the turns are those for asking apps.
fn asked(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    space: &Hosted,
    app: &str,
    repo: Option<&str>,
    client_id: Option<&str>,
) -> Result<Access, Missing> {
    let place = place(office, errand, app)?;
    // What is waited for next is the app itself, so what is signed is signed
    // once there is a turn for it: a token is good for a minute.
    errand.begin()?;
    let token = {
        let server = office.app();
        // Its audience is the whole of the reference, and not the DID alone.
        service_token(&server, &space.account, app, CHECK_ACCESS)
            .map_err(|_| unfit("the space's authority has no key to ask with"))?
    };
    let at = format!("{place}/xrpc/{CHECK_ACCESS}");
    let mut url = format!("{at}?space={}", in_query(&space.uri));
    for (name, value) in [("repo", repo), ("clientId", client_id)] {
        if let Some(value) = value {
            url.push_str(&format!("&{name}={}", in_query(value)));
        }
    }
    let ask = Ask {
        method: "GET",
        url: &url,
        authorization: Some(&format!("Bearer {token}")),
        headers: &[],
        json: b"",
    };
    let told = errand.ask(&ask, PATIENCE).inspect_err(|missing| {
        // Who was asked about is nobody's business but the app's.
        if let Missing::Theirs(Trouble::Unreachable(why)) = missing {
            errand.unreachable(&at, why);
        }
    })?;
    if told.status != 200 {
        return Err(Missing::Theirs(Trouble::Status(told.status)));
    }
    let _parsing = hold(&errand.memory().parsing);
    read(&told.body).ok_or_else(|| unfit("it does not say whether they may read and write"))
}

/// Where the app is asked: what the document of its DID has for the service
/// that `app` names after the `#`.
pub(super) fn place(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    app: &str,
) -> Result<String, Missing> {
    let did = app.split('#').next().unwrap_or_default();
    let service = app.get(did.len()..).unwrap_or_default();
    let did = Did::new(did).map_err(|_| unfit("the app has no DID"))?;
    if let Some(place) = who(office, errand, did, false)?.origin(service) {
        return Ok(place);
    }
    // Whoever runs the app may have said only now where it is.
    who(office, errand, did, true)?
        .origin(service)
        .ok_or_else(|| unfit("its document names no such service, or none that can be asked"))
}

/// Who the app is, by its DID.
fn who(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    did: Did<'_>,
    fresh: bool,
) -> Result<Arc<Identity>, Missing> {
    identity(office, errand, did, fresh).map_err(|why| match why {
        Unknown::Nobody => unfit("its DID has no document that says where it is"),
        // Want of a turn is this server's own, and is told apart by its words.
        Unknown::NotNow(failure) => [NoTurn::Busy, NoTurn::TooOften]
            .map(Missing::NoTurn)
            .into_iter()
            .find(|missing| {
                passing(missing).is_some_and(|known| {
                    (known.status, &known.message) == (failure.status, &failure.message)
                })
            })
            .unwrap_or_else(|| {
                Missing::Theirs(Trouble::Unreachable("its DID cannot be looked up".into()))
            }),
    })
}

/// That there is no answer, and why.
fn unfit(why: &'static str) -> Missing {
    Missing::Theirs(Trouble::Unfit(why))
}

/// What an answer says. `None` if it does not say both, or says something
/// else than yes or no.
fn read(body: &[u8]) -> Option<Access> {
    let answer = from_json(body).ok()?;
    let says = |name| match answer.get(name) {
        Some(Value::Bool(says)) => Some(*says),
        _ => None,
    };
    Some(Access {
        read: says("read")?,
        write: says("write")?,
    })
}

/// Text as it stands in what follows a `?`. All that could mean anything else
/// there is written as a percent sign and a number.
pub(super) fn in_query(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
