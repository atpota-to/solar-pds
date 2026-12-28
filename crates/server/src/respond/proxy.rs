//! Requests for other services, passed on as the account: the AppView for
//! `app.bsky.*`, Bluesky's chat service for `chat.bsky.*`, a moderation
//! service for reports.
//!
//! As the reference implementation does it: a client signed in here asks
//! this server for any method it does not answer itself, but for those about an
//! account or its server (see [`own`]), naming the service in an `atproto-proxy`
//! header as `did#service` (or not, and the AppView is meant, or Bluesky's
//! chat service for messages and its moderation service for a report). This
//! server checks the access token, signs a service token with the account's
//! own key for that service and that one method, valid for a minute, and sends
//! the request on with it. The answer comes back as it was given.
//!
//! This server has been told the address of a few services. Any other is looked
//! up in the document of its DID, see [`find`], and is then asked only where
//! anyone could go, since whoever has the DID says where that is.

use super::auth::{self, Auth, Credentials, Needs};
use super::own::{self, GET_RECORD, RESOLVE_HANDLE};
use super::procedure::{self, GET_PREFERENCES, PUT_PREFERENCES};
use super::{App, Failure, Response, field, internal, invalid};
use crate::moving;
use crate::oauth::{Errand, HOW_ASKED, unix_secs};
use crate::space::{Office, Unknown, identity, short};
use solarpds_http::{Request, single};
use solarpds_store::Account;
use solarpds_syntax::{AtIdentifier, Did, Nsid, RecordKey};
use std::borrow::Cow;

/// The largest body a request to another service may have, in bytes: what
/// the reference allows a JSON body that it reads itself. It has no bound on
/// one that it passes on.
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
pub(super) const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
/// Where private messages go when a request names no service.
const CHAT: &str = "did:web:api.bsky.chat#bsky_chat";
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
    /// The `atproto-proxy` header, but for a method that goes to the AppView
    /// whatever that says.
    pub proxy_to: Option<String>,
    /// Who it says it is from.
    pub credentials: Credentials,
    /// The headers to pass on, the body's type and encoding among them.
    pub headers: Vec<(String, String)>,
}

/// A request ready to send once its service token is signed: the token it
/// carries has been checked.
#[derive(Debug)]
pub(crate) struct Prepared {
    /// The method to send it with: `HEAD` goes as `GET`, so that the length
    /// sent back is the body's.
    pub method: &'static str,
    /// Where to send it. If the service has yet to be found, this is what comes
    /// after its address.
    pub url: String,
    /// The service, as `did#service`, if this server does not know its address
    /// and it is to be [found](find).
    pub to_find: Option<String>,
    /// The headers to send, short of the service token.
    pub headers: Vec<(String, String)>,
    /// Who it is from.
    pub auth: Auth,
    /// Whom the service token is for: the DID of the service, or, for a
    /// custom feed, of its feed generator once that is known.
    pub aud: String,
    /// The method the service token is for.
    pub lxm: String,
    /// For a custom feed, where to read the feed generator's record, whose
    /// `did` is whom the token is for.
    pub feed: Option<String>,
    /// Whether it goes with no service token, as anyone could ask it.
    pub unsigned: bool,
}

/// Whether a header's value can be sent on as it is.
fn printable(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
}

/// A custom feed: the token goes to its feed generator, through the AppView.
const GET_FEED: &str = "app.bsky.feed.getFeed";

/// Whether an app someone signed in to with OAuth asks for preferences and
/// names a service to ask. It has them from there, as in the reference, and
/// never those kept here unless the service is the default AppView, whose
/// they are in name. An app is often let ask its own service anything there
/// is, and the person was not told that this would show it what they mute.
///
/// An app password's session has those kept here, whatever it names.
pub(super) fn preferences_elsewhere(
    request: &Request<'_>,
    credentials: &Credentials,
    nsid: &str,
) -> bool {
    matches!(nsid, GET_PREFERENCES | PUT_PREFERENCES)
        && matches!(credentials, Credentials::Proved(_))
        && proxy_named(request).is_some_and(|named| named != APPVIEW)
}

/// The service a request names in its `atproto-proxy` header. One with
/// nothing in it names none, as in the reference.
fn proxy_named<'r>(request: &Request<'r>) -> Option<&'r str> {
    let named = request.header("atproto-proxy")?.trim();
    (!named.is_empty()).then_some(named)
}

/// Whether a request is for another service: an XRPC method this server
/// does not answer itself, or [`preferences_elsewhere`]. As in the
/// reference, every such method goes to a service, the one an
/// `atproto-proxy` header names or else the AppView, but for those about an
/// account or its server, which are nobody else's to hear: see [`own`].
/// `hosted` says whether an account, by DID or handle, is hosted here:
/// `resolveHandle` and `getRecord` are answered here for those, and for a
/// client with no token. A handle that is not here is asked of the AppView,
/// whatever the header names.
pub(crate) fn proxy_call(
    request: &Request<'_>,
    credentials: &Credentials,
    hosted: &dyn Fn(&str) -> bool,
) -> Option<ProxyCall> {
    let nsid = request.path.strip_prefix("/xrpc/")?;
    // A browser's preflight is answered here, whatever it is for.
    if request.method == "OPTIONS" || Nsid::new(nsid).is_err() {
        return None;
    }
    if nsid == RESOLVE_HANDLE || nsid == GET_RECORD {
        let param = if nsid == RESOLVE_HANDLE {
            "handle"
        } else {
            "repo"
        };
        let named = single(request.query.unwrap_or_default(), param)
            .ok()
            .flatten();
        let ours = named.as_deref().is_none_or(hosted);
        if ours || matches!(credentials, Credentials::None) {
            return None;
        }
    } else if own::stays_here(nsid)
        || (super::answered_here(nsid) && !preferences_elsewhere(request, credentials, nsid))
    {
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
        // The reference has its own AppView resolve a handle, whatever service is named.
        proxy_to: proxy_named(request)
            .filter(|_| nsid != RESOLVE_HANDLE)
            .map(str::to_owned),
        credentials: credentials.clone(),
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

/// Checks a request for another service and makes what it is sent with,
/// short of the service token, which [`sign`] adds.
pub(crate) fn prepare(app: &App, call: &ProxyCall) -> Result<Prepared, Failure> {
    let method = match call.method.as_str() {
        "GET" | "HEAD" => "GET",
        "POST" => "POST",
        _ => return Err(invalid("XRPC requests only supports GET and POST")),
    };
    let lxm = call.nsid.as_str();
    let target: Cow<'_, str> = match &call.proxy_to {
        Some(named) => named.trim().into(),
        None if lxm.starts_with("tools.ozone.") => {
            return Err(invalid(format!("No service configured for {lxm}")));
        }
        None if lxm == "com.atproto.moderation.createReport" => REPORTS.into(),
        // The AppView has no messages.
        None if lxm.starts_with("chat.bsky.") => CHAT.into(),
        None => APPVIEW.into(),
    };
    let (did, _) = named_service(&target)?;
    let auth = auth::authenticate(app, lxm, &call.credentials, Needs::Access)?
        .ok_or_else(|| internal("a token was checked and gave no one"))?;
    // Nothing is passed on for a session of a move, whatever its table says of the name.
    if auth.moving().is_some() {
        return Err(moving::not_for_a_move());
    }
    moving::not_leaving(app, &auth.account)?;
    if auth.lacks_privilege(lxm) {
        // The reference's own words. The Bluesky app, as we remember it, goes
        // by them, and tells the owner that this is not for an app password.
        return Err(Failure::new(400, "InvalidToken", "Bad token method"));
    }
    let base = app.service(&target);
    // Another account's record or handle is anyone's to read. An OAuth app
    // may ask without a scope for it, and then goes as nobody. That holds where
    // this server knows the address. Else an app that was given nothing could
    // have it look up and ask whatever server it named.
    let unsigned = auth.is_oauth() && (lxm == GET_RECORD || lxm == RESOLVE_HANDLE);
    if !unsigned || base.is_none() {
        may_pass_on(&auth, &target, did, lxm)?;
    }
    // All but the last part of a method's name is a domain name, which is
    // the same in capitals. Only its normal form, lowercase, is passed on:
    // a service may well read `CHAT.bsky...` as `chat.bsky...`.
    if lxm
        .rsplit_once('.')
        .is_some_and(|(authority, _)| authority.bytes().any(|b| b.is_ascii_uppercase()))
    {
        return Err(invalid(
            "a method's name is passed on only in its normal form, lowercase but for its last part",
        ));
    }
    let mut url = format!(
        "{}/xrpc/{lxm}",
        base.unwrap_or_default().trim_end_matches('/')
    );
    if let Some(query) = &call.query {
        url.push('?');
        url.push_str(query);
    }
    // A custom feed, as the reference has it: the token is for the feed
    // generator and for the skeleton it serves, and the AppView hands it on.
    // The generator is found in its record, which the AppView is asked for.
    let feed = if lxm == GET_FEED {
        let appview = app
            .service(APPVIEW)
            .ok_or_else(|| invalid(format!("No service configured for {lxm}")))?;
        Some(feed_record_url(appview, call.query.as_deref())?)
    } else {
        None
    };
    let mut headers = call.headers.clone();
    if !headers.iter().any(|(name, _)| name == "accept-encoding") {
        headers.push(("accept-encoding".into(), "identity".into()));
    }
    Ok(Prepared {
        method,
        url,
        to_find: base.is_none().then(|| target.to_string()),
        headers,
        auth,
        aud: did.to_owned(),
        lxm: lxm.to_owned(),
        feed,
        unsigned,
    })
}

/// Where the service `named`, a `did#service`, is, by the document of its DID,
/// for an app of the account `who`: what its URLs begin with. Whatever this
/// server can refuse a request for by itself it has refused before.
///
/// The names in the document are gone by letter for letter, as in the
/// reference. An address there may be this server's own, as it is for the
/// accounts here. That is refused: the request would go out to the router to
/// come back as a stranger's.
pub(super) fn find(office: Office<'_>, who: &str, named: &str) -> Result<String, Failure> {
    let no_did = || invalid("could not resolve proxy did");
    let (did, _) = named_service(named)?;
    let id = named.get(did.len()..).unwrap_or_default();
    let mut errand = Errand::for_a_service(office.memory, short(&[who]), short(&[did]));
    let did = Did::new(did).map_err(|_| no_did())?;
    let found = identity(office, &mut errand, did, false).map_err(|why| match why {
        Unknown::Nobody => no_did(),
        Unknown::NotNow(failure) => failure,
    })?;
    let no_url = "could not resolve proxy did service url";
    match found.origin(id) {
        Some(origin) if origin == office.memory.origin => {
            Err(invalid(format!("{no_url}: it is at this server")))
        }
        Some(origin) => Ok(origin),
        None if found.services.iter().any(|service| service.id == id) => {
            Err(invalid(format!("{no_url}: {HOW_ASKED}")))
        }
        None => Err(invalid(no_url)),
    }
}

/// Checks that whoever `auth` is may have `lxm` passed on to `target`, the
/// service of `did` the request goes to.
fn may_pass_on(auth: &Auth, target: &str, did: &str, lxm: &str) -> Result<(), Failure> {
    // Bluesky's notifications are a service of their own at the same DID,
    // and apps ask for one or the other.
    if matches!(
        lxm,
        "app.bsky.notification.registerPush" | "app.bsky.notification.unregisterPush"
    ) && auth.may_call(&format!("{did}#bsky_notif"), lxm).is_ok()
    {
        return Ok(());
    }
    auth.may_call(target, lxm)?;
    // The app reads the feed, and the token goes to who makes it.
    if lxm == GET_FEED {
        auth.may_call(target, FEED_SKELETON)?;
    }
    Ok(())
}

/// Where the AppView serves a feed generator's record, from the `feed`
/// a request for a custom feed names.
fn feed_record_url(appview: &str, query: Option<&str>) -> Result<String, Failure> {
    let wrong = || invalid("feed must be the at:// URI of a feed generator's record");
    let feed = single(query.unwrap_or_default(), "feed")
        .map_err(|_| wrong())?
        .ok_or_else(wrong)?;
    let mut parts = feed.strip_prefix("at://").ok_or_else(wrong)?.split('/');
    let (Some(repo), Some(collection), Some(rkey), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(wrong());
    };
    if AtIdentifier::new(repo).is_err()
        || Nsid::new(collection).is_err()
        || RecordKey::new(rkey).is_err()
    {
        return Err(wrong());
    }
    Ok(format!(
        "{}/xrpc/com.atproto.repo.getRecord?repo={repo}&collection={collection}&rkey={rkey}",
        appview.trim_end_matches('/')
    ))
}

/// The feed generator's DID, from the AppView's answer for its record; or
/// the answer to send back if there is none.
pub(crate) fn feed_generator(answer: solarpds_fetch::Answer) -> Result<String, Box<Response>> {
    if answer.status != 200 {
        return Err(Box::new(passed_back(answer)));
    }
    let value = solarpds_drisl::from_json(&answer.body).ok();
    let did = value
        .as_ref()
        .and_then(|v| v.get("value"))
        .and_then(|v| v.get("did"))
        .and_then(|did| match did {
            solarpds_drisl::Value::Text(did) => Some(did.clone()),
            _ => None,
        })
        .filter(|did| Did::new(did).is_ok());
    did.ok_or_else(|| {
        Box::new(super::refusal(
            400,
            "UnknownFeed",
            "could not resolve feed did",
        ))
    })
}

/// Adds the service token to a prepared request, now that whom it is for
/// is known. A custom feed's is for its generator and the skeleton.
pub(crate) fn sign(app: &App, prepared: &mut Prepared) -> Result<(), Failure> {
    // The store was let go of while a body came in.
    prepared.auth.still_there(app)?;
    moving::not_leaving(app, &prepared.auth.account)?;
    if prepared.unsigned {
        return Ok(());
    }
    let token = service_token(app, &prepared.auth.account, &prepared.aud, &prepared.lxm)?;
    prepared
        .headers
        .push(("authorization".into(), format!("Bearer {token}")));
    Ok(())
}

/// The method a custom feed's token is for.
pub(crate) const FEED_SKELETON: &str = "app.bsky.feed.getFeedSkeleton";

/// A service token for one method of one service, signed with the account's
/// key. The audience, `aud`, is what the caller gives: the service's DID alone
/// for what is passed on, as the reference makes it, and the DID with the
/// service behind a `#` for what is asked or told about a space.
pub(crate) fn service_token(
    app: &App,
    account: &Account,
    aud: &str,
    lxm: &str,
) -> Result<String, Failure> {
    let now = unix_secs();
    let jti: String = procedure::new_token_id()?.chars().take(32).collect();
    let mut claims = format!("{{\"iat\":{now},").into_bytes();
    field(&mut claims, "iss", &account.did);
    claims.push(b',');
    field(&mut claims, "aud", aud);
    claims.extend_from_slice(format!(",\"exp\":{}", now + SERVICE_TOKEN_SECS).as_bytes());
    claims.push(b',');
    field(&mut claims, "lxm", lxm);
    claims.push(b',');
    field(&mut claims, "jti", &jti);
    claims.push(b'}');
    app.store
        .sign_service_token(account, &claims)?
        .ok_or_else(|| internal("the store holds no key for the account"))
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
    // It comes to a browser from this server's own address, whatever the
    // service says it is. A page among them must be able to do nothing here.
    let mut headers: Vec<(&'static str, Cow<'static, str>)> = vec![
        ("access-control-allow-origin", "*".into()),
        (
            "content-security-policy",
            "default-src 'none'; sandbox".into(),
        ),
    ];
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

/// Checks what is given for a service: how clients name it, and its address.
pub(crate) fn check_service(target: &str, url: &str) -> Result<(), String> {
    named_service(target).map_err(|f| format!("{target:?}: {}", f.message))?;
    check_address("a service", url)
}

/// Checks the address that the owner gives of `what`, such as "a service":
/// `https://` and a host, or `http://` and this machine (`localhost` or
/// 127.x.x.x), as for a test or a service beside this one; perhaps a port;
/// nothing more. Plain HTTP anywhere else would send service tokens in clear,
/// and let whoever is on the way say who has a DID.
pub(crate) fn check_address(what: &str, url: &str) -> Result<(), String> {
    let (tls, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err(format!(
            "{url:?}: {what}'s address starts https://, or http:// on this machine"
        ));
    };
    let authority = rest.trim_end_matches('/');
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    if host.is_empty() || !host.chars().all(fine) {
        return Err(format!(
            "{url:?}: {what}'s address is a host and perhaps a port, with no path"
        ));
    }
    if let Some(port) = port
        && !port.parse::<u16>().is_ok_and(|p| p != 0)
    {
        return Err(format!("{url:?}: the port is not a port"));
    }
    let this_machine = host == "localhost"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|address| address.is_loopback());
    if !tls && !this_machine {
        return Err(format!(
            "{url:?}: plain http:// is only for {what} on this machine; use https://"
        ));
    }
    Ok(())
}
