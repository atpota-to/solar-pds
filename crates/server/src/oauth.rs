//! Signing in with OAuth: the endpoints an app uses, and the pages a person
//! sees.
//!
//! An app that wants to act for someone here sends them to a page of this
//! server, where they see what it asks for and give their account's
//! password. The app never sees that. It gets a code, changes it for a
//! token, and brings the token with each request, along with a proof that
//! it holds the key the token is bound to.
//!
//! - [`desk`] answers the app: a request pushed here before the person is
//!   sent, a code or a refresh token exchanged, a session ended.
//! - [`pages`] is what the person sees.
//! - [`clients`], [`sets`] and [`types`] read what is kept elsewhere: the
//!   document an app describes itself in, the lists of permissions others
//!   publish, and what a type of space is for. They reach it through
//!   [`outside`], and [`directory`] says where the document of a DID is.
//! - [`gate`] checks the token and the proof of a request to `/xrpc/`. What
//!   the token then allows is in [`crate::respond`](mod@crate::respond).
//! - [`memory`] is what is remembered between requests, none of which
//!   matters after a restart.
//!
//! What is slow, a request to another server or a body still arriving, is
//! waited for with the store free.

pub(crate) mod clients;
mod desk;
mod directory;
pub(crate) mod gate;
mod memory;
pub(crate) mod outside;
mod pages;
pub(crate) mod sets;
mod types;

pub(crate) use desk::row;
pub(crate) use directory::Directory;
pub(crate) use memory::{EXPOSED, Memory, add};
pub(crate) use outside::Said;
pub use outside::{Ask, MAX_TOLD, Outside, Told, Trouble, Wanted};
pub(crate) use outside::{Errand, HOW_ASKED, Missing, NoTurn, SENDERS};
pub(crate) use pages::{front_door, not_found, own};

use crate::respond::{App, Body, Response};
use pages::Place;
use solarpds_http::Request;
use solarpds_oauth::metadata;
use solarpds_oauth::params::OAuthError;
use solarpds_oauth::session;
use std::borrow::Cow;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

// The rules and the store each say how long a code and an unused session
// last, and neither knows of the other.
const _: () = assert!(session::CODE_LIFE == solarpds_store::CODE_MICROS);
const _: () = assert!(session::KEYED_IDLE == solarpds_store::KEYED_IDLE);

/// The largest body any of these takes. A form with a long list of scopes
/// is a few kilobytes, and a development app's id can be eight.
pub(crate) const MAX_BODY: usize = 32 * 1024;

/// The time by the wall clock, in seconds.
pub(crate) fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The time by the wall clock, in microseconds, as the store counts it.
pub(crate) fn unix_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Random bytes from the system.
pub(crate) fn random<const N: usize>() -> Result<[u8; N], String> {
    solarpds_store::random().map_err(|e| format!("random bytes from the system: {e}"))
}

/// Locks a part of the memory. One whose holder panicked is taken all the
/// same: each is a table that is whole between any two statements.
pub(crate) fn hold<T>(part: &Mutex<T>) -> MutexGuard<'_, T> {
    part.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why something here was refused, in the two parts OAuth answers with. The
/// pages say it in words of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fault {
    /// The status it is answered with.
    pub status: u16,
    /// The code, for a program to read.
    pub code: &'static str,
    /// What is wrong, for whoever writes the client. Printable ASCII.
    pub description: Cow<'static, str>,
}

impl Fault {
    /// A refusal with this status, code and description.
    fn new(status: u16, code: &'static str, description: impl Into<Cow<'static, str>>) -> Fault {
        Fault {
            status,
            code,
            description: description.into(),
        }
    }

    /// Nothing is wrong with the request but its moment.
    fn later(why: &'static str) -> Fault {
        Fault::new(503, "temporarily_unavailable", why)
    }

    /// Something went wrong here. The details go to the log and not to the
    /// client.
    fn ours(what: impl std::fmt::Display) -> Fault {
        crate::respond::log(format_args!("signing in with OAuth: {what}"));
        Fault::new(500, "server_error", "Internal Server Error")
    }
}

impl From<OAuthError> for Fault {
    fn from(error: OAuthError) -> Fault {
        Fault::new(400, error.code, error.description)
    }
}

impl From<NoTurn> for Fault {
    fn from(why: NoTurn) -> Fault {
        match why {
            NoTurn::Busy => {
                Fault::later("too much is being asked of other servers: try again soon")
            }
            NoTurn::TooOften => Fault::new(
                429,
                "temporarily_unavailable",
                "too much has been asked from your network: try again in a few minutes",
            ),
        }
    }
}

impl From<solarpds_store::Error> for Fault {
    fn from(error: solarpds_store::Error) -> Fault {
        if error.is_busy() {
            // Another program has it, such as an import from the command
            // line, which ends.
            return Fault::later("the store is busy: try again soon");
        }
        let is_full = error.is_full();
        let ours = Fault::ours(error);
        if is_full {
            // The owner can make some, and nothing is wrong with the request.
            return Fault::later("this server has no room left on its disk");
        }
        ours
    }
}

/// What is asked for, by its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// Which authorization server this server's tokens come from: itself.
    Resource,
    /// What the authorization server can do, and where.
    Server,
    /// The keys its tokens are signed with, of which none are public.
    Keys,
    /// A request pushed here before the person is sent.
    Push,
    /// A code or a refresh token exchanged.
    Token,
    /// A session ended by its app.
    Revoke,
    /// The page that asks the person.
    Authorize,
    /// The page of their account.
    Account,
    /// The page that lists the apps they are signed in to.
    Apps,
    /// The page of their app passwords.
    Passwords,
    /// The page where they change what there is to change of it.
    Settings,
    /// The page where the owner of the box sees its battery and its panel.
    Power,
    /// The page where they see how the machine and the server are.
    TheBox,
}

impl Route {
    /// The route a path names.
    fn of(path: &str) -> Option<Route> {
        Some(match path {
            "/.well-known/oauth-protected-resource" => Route::Resource,
            "/.well-known/oauth-authorization-server" => Route::Server,
            "/oauth/jwks" => Route::Keys,
            "/oauth/par" => Route::Push,
            "/oauth/token" => Route::Token,
            "/oauth/revoke" => Route::Revoke,
            "/oauth/authorize" => Route::Authorize,
            "/account" => Route::Account,
            "/account/apps" => Route::Apps,
            "/account/passwords" => Route::Passwords,
            "/account/settings" => Route::Settings,
            "/power" => Route::Power,
            "/box" => Route::TheBox,
            _ => return None,
        })
    }

    /// The methods it answers.
    fn allows(self) -> &'static str {
        match self {
            Route::Resource | Route::Server | Route::Keys => "GET, HEAD, OPTIONS",
            Route::Push | Route::Token | Route::Revoke => "POST, OPTIONS",
            Route::Authorize
            | Route::Account
            | Route::Apps
            | Route::Passwords
            | Route::Settings
            | Route::Power
            | Route::TheBox => "GET, HEAD, POST",
        }
    }

    /// Whether it is a page for a person, which no other site's script may
    /// read or send to.
    fn is_page(self) -> bool {
        matches!(
            self,
            Route::Authorize
                | Route::Account
                | Route::Apps
                | Route::Passwords
                | Route::Settings
                | Route::Power
                | Route::TheBox
        )
    }
}

/// How something is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    /// `GET`, or `HEAD`, whose answer the listener sends without its body.
    Get,
    /// `POST`.
    Post,
    /// Anything else, which is refused.
    Other,
}

/// The `DPoP` headers of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Proofs {
    /// None.
    None,
    /// One, as there should be.
    One(String),
    /// More than one, which is refused.
    Several,
}

/// What a request's head says that these need, copied out of it so that a
/// body can be read after.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    /// What is asked for.
    pub route: Route,
    /// How.
    pub method: Method,
    /// What follows the `?`, as sent.
    pub query: Option<String>,
    /// The `Content-Type` header.
    pub content_type: Option<String>,
    /// The `DPoP` headers.
    pub proofs: Proofs,
    /// The `Origin` header: the site a form or a script was on.
    pub origin: Option<String>,
    /// The `Sec-Fetch-Site` header: how that site stands to this one.
    pub fetch_site: Option<String>,
    /// The network the request came from, as far as can be told, which the
    /// listener fills in.
    pub from: Option<IpAddr>,
}

impl Call {
    /// Whether there is a body to read before it can be answered.
    pub(crate) fn takes_body(&self) -> bool {
        self.method == Method::Post
            && !matches!(self.route, Route::Resource | Route::Server | Route::Keys)
    }

    /// Whether answering it with this body may write to the store. On some pages nothing can be
    /// changed. But a sign-in code is kept as used wherever it is typed.
    pub(crate) fn writes(&self, body: &[u8]) -> bool {
        let only_looks = matches!(self.route, Route::Account | Route::Power | Route::TheBox);
        let code = std::str::from_utf8(body).map(|form| solarpds_http::single(form, "code"));
        !only_looks || matches!(code, Ok(Ok(Some(code))) if !code.trim().is_empty())
    }
}

/// The `DPoP` headers of a request.
fn proofs(request: &Request<'_>) -> Proofs {
    let mut found = request
        .headers()
        .filter(|(name, _)| name.eq_ignore_ascii_case("dpop"))
        .map(|(_, value)| value);
    match (found.next(), found.next()) {
        (None, _) => Proofs::None,
        (Some(one), None) => Proofs::One(one.to_owned()),
        _ => Proofs::Several,
    }
}

/// Whether a request is for one of these. A browser's question before a
/// script's request is not, but where the answer is no.
pub(crate) fn call(request: &Request<'_>) -> Option<Call> {
    let route = Route::of(request.path)?;
    if request.method == "OPTIONS" && !route.is_page() {
        return None;
    }
    Some(Call {
        route,
        method: match request.method {
            "GET" | "HEAD" => Method::Get,
            "POST" => Method::Post,
            _ => Method::Other,
        },
        query: request.query.map(str::to_owned),
        content_type: request.header("content-type").map(str::to_owned),
        proofs: proofs(request),
        origin: request.header("origin").map(str::to_owned),
        fetch_site: request.header("sec-fetch-site").map(str::to_owned),
        from: None,
    })
}

/// What answers with: the store, taken for a moment at a time, and the
/// memory.
#[derive(Clone, Copy)]
pub(crate) struct Office<'a> {
    /// The server, with the store.
    app: &'a Mutex<App>,
    /// What is remembered between requests.
    memory: &'a Memory,
}

impl<'a> Office<'a> {
    /// An office over this server.
    pub(crate) fn new(app: &'a Mutex<App>, memory: &'a Memory) -> Office<'a> {
        Office { app, memory }
    }

    /// Takes the store. Nobody else is answered until it is let go, so
    /// nothing that waits on another machine is done with it in hand.
    fn app(&self) -> MutexGuard<'a, App> {
        hold(self.app)
    }
}

/// Answers a request for one of these, whose body, if [`Call::takes_body`]
/// says it has one, has been read.
pub(crate) fn answer(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let origin = &office.memory.origin;
    match (call.route, call.method) {
        (Route::Resource, Method::Get) => fixed(metadata::protected_resource(origin)),
        (Route::Server, Method::Get) => fixed(metadata::authorization_server(origin)),
        (Route::Keys, Method::Get) => fixed("{\"keys\":[]}".into()),
        (Route::Push, Method::Post) => desk::push(office, call, body),
        (Route::Token, Method::Post) => desk::token(office, call, body),
        (Route::Revoke, Method::Post) => desk::revoke(office, call, body),
        (Route::Authorize, Method::Get) => pages::ask(office, call),
        (Route::Authorize, Method::Post) => pages::decide(office, call, body),
        (Route::Account, Method::Get) => pages::ask_who(office, Place::Account),
        (Route::Account, Method::Post) => pages::account(office, call, body),
        (Route::Apps, Method::Get) => pages::ask_who(office, Place::Apps),
        (Route::Apps, Method::Post) => pages::sessions(office, call, body),
        (Route::Passwords, Method::Get) => pages::ask_who(office, Place::Passwords),
        (Route::Passwords, Method::Post) => pages::passwords(office, call, body),
        (Route::Settings, Method::Get) => pages::ask_who(office, Place::Settings),
        (Route::Settings, Method::Post) => pages::settings(office, call, body),
        (Route::Power, Method::Get) => pages::ask_who(office, Place::Power),
        (Route::Power, Method::Post) => pages::power(office, call, body),
        (Route::TheBox, Method::Get) => pages::ask_who(office, Place::TheBox),
        (Route::TheBox, Method::Post) => pages::the_box(office, call, body),
        _ => not_that_way(call.route),
    }
}

/// Answers a request whose body was too large to read.
pub(crate) fn too_large(office: Office<'_>, call: &Call) -> Response {
    if call.route.is_page() {
        pages::too_large(office)
    } else {
        desk::too_large(office)
    }
}

/// Answers a request that the store could not be had for.
pub(crate) fn no_store(office: Office<'_>, call: &Call, why: solarpds_store::Error) -> Response {
    if call.route.is_page() {
        pages::no_store(office, why)
    } else {
        desk::no_store(office, why)
    }
}

/// A document that says how this server is set up. Anyone may read it, and
/// may keep it for five minutes.
fn fixed(json: String) -> Response {
    Response {
        status: 200,
        headers: vec![
            // Exactly this: indigo, and other clients, take nothing else.
            ("content-type", "application/json".into()),
            ("access-control-allow-origin", "*".into()),
            ("cache-control", "max-age=300".into()),
        ],
        body: Body::Bytes(json.into_bytes()),
    }
}

/// The refusal of a method a route does not answer.
fn not_that_way(route: Route) -> Response {
    let mut headers: Vec<(&'static str, Cow<'static, str>)> = vec![
        ("content-type", "text/plain; charset=utf-8".into()),
        ("allow", route.allows().into()),
    ];
    if !route.is_page() {
        headers.push(("access-control-allow-origin", "*".into()));
    }
    Response {
        status: 405,
        headers,
        body: Body::Bytes(b"Method Not Allowed\n".to_vec()),
    }
}

/// How many seconds to wait before trying again, when an answer of `status`
/// asks for that. After too much from one network it is until the count
/// begins again, and after too much at once it is not long.
fn wait(status: u16) -> Option<&'static str> {
    match status {
        429 => Some("300"),
        503 => Some("60"),
        _ => None,
    }
}

/// The header that tells a client what is wrong with its token or its
/// proof. Clients look in it for the error's name to the letter, and make a
/// new proof or refresh by what they find. A quotation mark in the
/// description would end it early, and becomes an apostrophe.
pub(crate) fn challenge(error: &str, description: &str) -> String {
    let description: String = description
        .chars()
        .map(|c| match c {
            '"' => '\'',
            ' '..='~' if c != '\\' => c,
            _ => '?',
        })
        .collect();
    format!("DPoP algs=\"ES256\", error=\"{error}\", error_description=\"{description}\"")
}

/// Whether a request is from a client that uses DPoP, and is to be told the
/// nonce for its next proof.
pub(crate) fn brings_proof(request: &Request<'_>) -> bool {
    request.header("dpop").is_some()
        || request
            .header("authorization")
            .and_then(|header| header.split(' ').next())
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("dpop"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn an_app_is_told_to_come_back_when_the_disk_is_full() {
        // As any other write is answered then, with the code that OAuth has for it.
        let fault = |kind| Fault::from(solarpds_store::Error::Io(Error::from(kind)));
        let full = fault(ErrorKind::StorageFull);
        assert_eq!((full.status, full.code), (503, "temporarily_unavailable"));
        let other = fault(ErrorKind::PermissionDenied);
        assert_eq!((other.status, other.code), (500, "server_error"));
    }
}
