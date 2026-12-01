//! Requests for other services, passed on as the account: the AppView for
//! `app.bsky.*`, Bluesky's chat service for `chat.bsky.*`, a moderation
//! service for reports.
//!
//! As the reference implementation does it: a client signed in here asks
//! this server, naming the service in an `atproto-proxy` header as
//! `did#service` (or not, and the AppView is meant). This server checks the
//! access token, signs a service token with the account's own key for that
//! service and that one method, valid for a minute, and sends the request
//! on with it. The answer comes back as it was given.
//!
//! Only services this server has been told the address of are reached. The
//! reference also resolves any other DID to find its service; that is not
//! done here yet, and such a request is refused with a reason.

use super::procedure::{self, Auth, Needs, PROTECTED_METHODS};
use super::{App, Failure, Response, field, internal, invalid};
use solarpds_http::Request;
use solarpds_syntax::{Did, Nsid};
use std::borrow::Cow;

/// The largest body a request to another service may have, in bytes: what
/// the reference allows a JSON body.
pub(crate) const MAX_PROXY_BODY: usize = 150 * 1024;

/// The largest answer taken from another service, in bytes, head and body
/// together. It is held whole until it is sent on. A timeline of a hundred
/// posts is a few hundred kilobytes, less when it comes compressed, as it
/// does to any client that asks for that.
pub(crate) const MAX_PROXY_ANSWER: usize = 2 * 1024 * 1024;

/// How long a service token for a passed-on request lasts, in seconds, as
/// the reference makes them.
const SERVICE_TOKEN_SECS: u64 = 60;

/// The services reached without being configured: Bluesky's AppView and
/// notification service, its chat service and its moderation service, at
/// the addresses their DID documents give.
pub(crate) const KNOWN_SERVICES: [(&str, &str); 4] = [
    ("did:web:api.bsky.app#bsky_appview", "https://api.bsky.app"),
    ("did:web:api.bsky.app#bsky_notif", "https://api.bsky.app"),
    ("did:web:api.bsky.chat#bsky_chat", "https://api.bsky.chat"),
    (
        "did:plc:ar7c4by46qjdydhdevvrndac#atproto_labeler",
        "https://mod.bsky.app",
    ),
];

/// Where a request goes when it names no service, as the reference has it.
const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
/// Where a report goes when it names no service.
const REPORTS: &str = "did:plc:ar7c4by46qjdydhdevvrndac#atproto_labeler";

/// The request headers passed on, besides the token and those starting
/// `x-atproto-`.
const PASSED_ON: [&str; 4] = [
    "accept-encoding",
    "accept-language",
    "atproto-accept-labelers",
    "x-bsky-topics",
];

/// The answer's headers passed back, besides the type, encoding and
/// language of the body.
const PASSED_BACK: [&str; 6] = [
    "content-type",
    "content-encoding",
    "content-language",
    "atproto-repo-rev",
    "atproto-content-labelers",
    "retry-after",
];

/// What of a request to pass on is needed, copied out of its head so that
/// its body can be read after.
#[derive(Debug, Clone)]
pub(crate) struct ProxyCall {
    /// The method's name.
    pub nsid: String,
    /// `GET`, `HEAD` or `POST`, or something else, which is refused.
    pub method: String,
    /// What follows the `?`, as sent.
    pub query: Option<String>,
    /// The `atproto-proxy` header.
    pub proxy_to: Option<String>,
    /// The `Authorization` header.
    pub authorization: Option<String>,
    /// The headers to pass on, the body's type and encoding among them.
    pub headers: Vec<(String, String)>,
}

/// A request ready to send: the token checked and the service token made.
#[derive(Debug)]
pub(crate) struct Prepared {
    /// The method to send it with: `HEAD` goes as `GET`, so that the length
    /// sent back is the body's.
    pub method: &'static str,
    /// Where to send it.
    pub url: String,
    /// The headers to send, the service token's among them.
    pub headers: Vec<(String, String)>,
}

/// Whether a header's value can be sent on as it is.
fn printable(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
}

/// Whether a request is for another service: an XRPC method this server
/// does not answer itself, that names a service or is one of those the
/// reference sends somewhere by default. Any other method this server does
/// not know is answered as not implemented.
pub(crate) fn proxy_call(request: &Request<'_>) -> Option<ProxyCall> {
    let nsid = request.path.strip_prefix("/xrpc/")?;
    if super::answered_here(nsid) || Nsid::new(nsid).is_err() {
        return None;
    }
    let proxy_to = request.header("atproto-proxy");
    let by_default = nsid.starts_with("app.bsky.")
        || nsid.starts_with("chat.bsky.")
        || nsid.starts_with("tools.ozone.")
        || nsid == "com.atproto.moderation.createReport";
    if proxy_to.is_none() && !by_default {
        return None;
    }
    let mut headers = Vec::new();
    for (name, value) in request.headers() {
        let lower = name.to_ascii_lowercase();
        let wanted = PASSED_ON.contains(&lower.as_str())
            || lower.starts_with("x-atproto-")
            || (request.method == "POST"
                && (lower == "content-type" || lower == "content-encoding"));
        // A value that could not be sent on safely is left out.
        if wanted && printable(value) && !headers.iter().any(|(n, _)| *n == lower) {
            headers.push((lower, value.to_owned()));
        }
    }
    Some(ProxyCall {
        nsid: nsid.to_owned(),
        method: request.method.to_owned(),
        query: request.query.map(str::to_owned),
        proxy_to: proxy_to.map(str::to_owned),
        authorization: request.header("authorization").map(str::to_owned),
        headers,
    })
}

/// The service a request names, as `did#service`, checked as the reference
/// checks it.
fn named_service(proxy_to: &str) -> Result<(&str, &str), Failure> {
    let Some((did, service)) = proxy_to.split_once('#') else {
        return Err(invalid("no service id specified in proxy header"));
    };
    if did.is_empty() {
        return Err(invalid("no did specified in proxy header"));
    }
    if service.is_empty() {
        return Err(invalid("no service id specified in proxy header"));
    }
    if service.contains('#') {
        return Err(invalid("invalid proxy header format"));
    }
    if proxy_to.contains(' ') {
        return Err(invalid("proxy header cannot contain spaces"));
    }
    if Did::new(did).is_err() {
        return Err(invalid("could not resolve proxy did"));
    }
    Ok((did, service))
}

/// Checks a request for another service and makes what it is sent with.
pub(crate) fn prepare(app: &App, call: &ProxyCall) -> Result<Prepared, Failure> {
    let method = match call.method.as_str() {
        "GET" | "HEAD" => "GET",
        "POST" => "POST",
        _ => return Err(invalid("XRPC requests only supports GET and POST")),
    };
    let lxm = call.nsid.as_str();
    if PROTECTED_METHODS.contains(&lxm) {
        return Err(Failure {
            status: 400,
            error: "InvalidToken",
            message: "Bad token method".into(),
        });
    }
    let target: Cow<'_, str> = match &call.proxy_to {
        Some(named) => named.trim().into(),
        None if lxm.starts_with("tools.ozone.") => {
            return Err(invalid(format!("No service configured for {lxm}")));
        }
        None if lxm == "com.atproto.moderation.createReport" => REPORTS.into(),
        None => APPVIEW.into(),
    };
    let (did, _) = named_service(&target)?;
    let auth = procedure::authenticate(app, call.authorization.as_deref(), Needs::Access)?
        .ok_or_else(|| internal("a token was checked and gave no one"))?;
    if procedure::privileged_method(lxm) && !auth.privileged {
        return Err(Failure {
            status: 400,
            error: "InvalidToken",
            message: "Bad token method".into(),
        });
    }
    let base = app.service(&target).ok_or_else(|| {
        invalid(format!(
            "{target} is not a service this server knows the address of: it reaches only \
             those it is configured with"
        ))
    })?;
    let mut url = format!("{}/xrpc/{lxm}", base.trim_end_matches('/'));
    if let Some(query) = &call.query {
        url.push('?');
        url.push_str(query);
    }
    let token = service_token(app, &auth, did, lxm)?;
    let mut headers = call.headers.clone();
    if !headers.iter().any(|(name, _)| name == "accept-encoding") {
        headers.push(("accept-encoding".into(), "identity".into()));
    }
    headers.push(("authorization".into(), format!("Bearer {token}")));
    Ok(Prepared {
        method,
        url,
        headers,
    })
}

/// A service token for one method of one service, signed with the account's
/// key: the audience is the service's DID alone, as the reference makes it.
fn service_token(app: &App, auth: &Auth, aud: &str, lxm: &str) -> Result<String, Failure> {
    let now = procedure::now_secs();
    let jti: String = procedure::new_token_id()?.chars().take(32).collect();
    let mut claims = format!("{{\"iat\":{now},").into_bytes();
    field(&mut claims, "iss", &auth.account.did);
    claims.push(b',');
    field(&mut claims, "aud", aud);
    claims.extend_from_slice(format!(",\"exp\":{}", now + SERVICE_TOKEN_SECS).as_bytes());
    claims.push(b',');
    field(&mut claims, "lxm", lxm);
    claims.push(b',');
    field(&mut claims, "jti", &jti);
    claims.push(b'}');
    app.store
        .sign_service_token(&auth.account, &claims)?
        .ok_or_else(|| internal("the store holds no key for a signed-in account"))
}

/// The answer a service gave, to send back as it is.
pub(crate) fn passed_back(answer: solarpds_fetch::Answer) -> Response {
    // A status no client could make sense of is the service failing.
    if !(200..=599).contains(&answer.status) {
        return super::refusal(
            502,
            "UpstreamFailure",
            "the service gave an answer that could not be passed on",
        );
    }
    let mut headers: Vec<(&'static str, Cow<'static, str>)> =
        vec![("access-control-allow-origin", "*".into())];
    for name in PASSED_BACK {
        if let Some(value) = answer.header(name).filter(|v| printable(v)) {
            headers.push((name, value.to_owned().into()));
        }
    }
    Response {
        status: answer.status,
        headers,
        body: super::Body::Bytes(answer.body),
    }
}

/// The answer when a service could not be asked, or its answer not read.
pub(crate) fn not_passed_back(e: &solarpds_fetch::Error) -> Response {
    use solarpds_fetch::Error;
    match e {
        Error::Io(io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) =>
        {
            super::refusal(
                504,
                "UpstreamTimeout",
                "the service took too long to answer",
            )
        }
        Error::TooLarge => super::refusal(
            502,
            "UpstreamFailure",
            &format!("the service's answer was larger than {MAX_PROXY_ANSWER} bytes"),
        ),
        Error::Url => super::refusal(
            502,
            "UpstreamFailure",
            "the request could not be sent on as it is",
        ),
        _ => super::refusal(502, "UpstreamFailure", "the service could not be reached"),
    }
}

/// Checks the address given for a service: `https://`, or `http://` for one
/// on this machine or a test's, a host, perhaps a port, and nothing more.
pub(crate) fn check_service(target: &str, url: &str) -> Result<(), String> {
    named_service(target).map_err(|f| format!("{target:?}: {}", f.message))?;
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| format!("{url:?}: a service's address starts https:// or http://"))?;
    let host = rest.trim_end_matches('/');
    let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
    if host.is_empty() || !host.chars().all(fine) {
        return Err(format!(
            "{url:?}: a service's address is a host and perhaps a port, with no path"
        ));
    }
    Ok(())
}
