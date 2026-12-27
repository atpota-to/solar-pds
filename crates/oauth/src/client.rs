//! A client's id, and the document the id names.
//!
//! atproto has no list of clients to be on. A client's id is the address of
//! a JSON document that says what the client is, and the server fetches it
//! ([`ClientId::parse`], [`DocumentUrl::read`]). The one exception is an app
//! still being written, on its author's own machine, which has no address:
//! its id begins `http://localhost` and says the little there is to say.
//!
//! What a client says decides where a person's browser is sent with a code
//! that opens their account, so the rules on redirect URIs matter most.
//! They are the reference's, a little stricter in how a URL may be written:
//! there is no URL parser here that tidies one up. What is taken needs no
//! tidying, and is compared, stored and sent back exactly as it came.

use crate::assertion::read_keys;
use crate::jwk::Key;
use crate::params::{
    AuthorizationRequest, MAX_VALUE, OAuthError, Prompt, ResponseMode, split_scope,
};
use alloc::string::String;
use alloc::vec::Vec;
use solarpds_drisl::Value;
use solarpds_http::pairs;
use solarpds_syntax::Handle;

/// The longest URL taken, in bytes, wherever one is.
const MAX_URL: usize = 2048;
/// The most scopes a client may say it may ask for. The most seen is 35.
const MAX_SCOPES: usize = 256;
/// What the id of an app under development begins with.
const LOOPBACK: &str = "http://localhost";
/// The code for a document with something wrong in it, or an id that is not
/// one.
const METADATA: &str = "invalid_client_metadata";
/// The code for a redirect URI a client may not have.
const REDIRECT: &str = "invalid_redirect_uri";

/// A client's id, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientId<'a> {
    /// An app on someone's own machine. The id says all there is to know,
    /// so this is the client itself. The page has no name to show for it.
    Loopback(Client),
    /// An app with a document at this address.
    Discoverable(DocumentUrl<'a>),
}

impl<'a> ClientId<'a> {
    /// Reads an id.
    pub fn parse(id: &'a str) -> Result<ClientId<'a>, OAuthError> {
        if let Some(rest) = id.strip_prefix(LOOPBACK) {
            return loopback(id, rest).map(ClientId::Loopback);
        }
        document_url(id).map(ClientId::Discoverable)
    }
}

/// The refusal of an id, saying why.
fn bad_id(id: &str, why: &str) -> OAuthError {
    let mut after = String::from("\": ");
    after.push_str(why);
    OAuthError::quoting(METADATA, "Invalid client ID \"", id, &after)
}

/// The address of a client's document, which is also the client's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentUrl<'a> {
    url: &'a str,
    host: &'a str,
}

impl<'a> DocumentUrl<'a> {
    /// The whole address, as it was sent.
    pub fn url(&self) -> &'a str {
        self.url
    }

    /// The host, which is what the page names the client by: nobody else
    /// can answer for it. Always ASCII and lowercase. A name with other
    /// letters in it is in its `xn--` form, where it cannot be made to look
    /// like another.
    pub fn host(&self) -> &'a str {
        self.host
    }
}

/// Reads the id of a client that has a document. The id is compared with
/// the one in the document byte for byte, and is the client's name in the
/// store, so it is taken only as a URL has to be written.
fn document_url(id: &str) -> Result<DocumentUrl<'_>, OAuthError> {
    if !id.starts_with("https://") {
        return Err(bad_id(
            id,
            "it must be the https: URL of the client's metadata document, or begin with \
             http://localhost for an app under development",
        ));
    }
    let Some(url) = Url::parse(id).filter(|_| is_plain(id)) else {
        return Err(bad_id(
            id,
            "it must be a well-formed URL of at most 2048 characters, percent-encoded where \
             needed, with no fragment",
        ));
    };
    let host = url.host;
    if !Handle::new(host).is_ok_and(|host| host.is_normalized()) {
        return Err(bad_id(
            id,
            "its host must be a domain name in lowercase, with no user name",
        ));
    }
    if is_local(host) {
        return Err(OAuthError::new(
            "invalid_client_id",
            "The client_id's TLD must not be a local hostname",
        ));
    }
    if url.port.is_some() {
        return Err(bad_id(id, "it must have no port"));
    }
    if url.path.ends_with('/') {
        return Err(bad_id(
            id,
            "it must have a path, such as /oauth-client-metadata.json, not ending in a slash",
        ));
    }
    // A URL library would take these out before asking for the document, and
    // it would then be another document's id.
    let dots = |part: &str| {
        [".", "..", "%2e", ".%2e", "%2e.", "%2e%2e"]
            .iter()
            .any(|dots| part.eq_ignore_ascii_case(dots))
    };
    if url.path.split('/').any(dots) {
        return Err(bad_id(id, "its path must have no . or .. in it"));
    }
    Ok(DocumentUrl { url: id, host })
}

/// Reads the id of an app under development. `rest` is what follows
/// `http://localhost`: nothing, or a query with the scopes it may ask for
/// and where it may be answered.
fn loopback(id: &str, rest: &str) -> Result<Client, OAuthError> {
    let bad = |why| Err(bad_id(id, why));
    if id.len() > MAX_VALUE {
        return bad("it is longer than 8192 bytes");
    }
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let query = match rest.strip_prefix('?') {
        Some(query) => query,
        None if rest.is_empty() => rest,
        None => return bad("after http://localhost there may be only a query, no port or path"),
    };
    if query.contains('#') {
        return bad("it must have no fragment");
    }
    let mut scope: Option<String> = None;
    let mut redirect_uris: Vec<String> = Vec::new();
    for pair in pairs(query) {
        let Ok((name, value)) = pair else {
            return bad("its query is not validly encoded");
        };
        match &*name {
            "scope" if scope.is_none() => scope = Some(value.into_owned()),
            "scope" => return bad("it has more than one scope parameter"),
            "redirect_uri" if loopback_url(&value).is_some() => {
                redirect_uris.push(value.into_owned());
            }
            "redirect_uri" => {
                return bad("each redirect_uri must be on http://127.0.0.1 or http://[::1]");
            }
            _ => return bad("its query may hold only scope and redirect_uri"),
        }
    }
    let scope = scope.unwrap_or_else(|| "atproto".into());
    check_declared_scope(&scope)?;
    if redirect_uris.is_empty() {
        redirect_uris = ["http://127.0.0.1/", "http://[::1]/"]
            .map(String::from)
            .into();
    }
    Ok(Client {
        redirect_uris,
        scope,
        refresh: true,
        native: true,
        auth: ClientAuth::None,
    })
}

/// How a client says who it is when it asks for tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientAuth {
    /// It does not: anyone can give its id. An app people install, or one
    /// that is only a page, can keep no secret.
    None,
    /// It signs a token with one of these keys, each with its id (`kid`),
    /// which its document lists. At least one. Keys this server could not
    /// use are not among them.
    Keys(Vec<(String, Key)>),
    /// The same, with the key set at this address: an https: URL on a
    /// public domain name, with no port.
    KeysAt(String),
}

/// What the server needs to know of a client. That its tokens are bound to
/// a DPoP key is not among it, since a client that does not say so is
/// refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    /// Where answers may be sent. At least one.
    pub redirect_uris: Vec<String>,
    /// Every scope it may ask for, one space between them, each once.
    /// `atproto` is among them.
    pub scope: String,
    /// Whether it may stay signed in with refresh tokens.
    pub refresh: bool,
    /// Whether it is an app installed on a device, and not a site.
    pub native: bool,
    /// How it says who it is.
    pub auth: ClientAuth,
}

impl DocumentUrl<'_> {
    /// Reads the document found at this address.
    ///
    /// Members that OAuth does not define are passed over, and so is what
    /// the defined ones say where this server has no use for it. The caller
    /// has limited the document's size, and nothing here takes longer than
    /// in proportion to it but the scopes, which are few.
    pub fn read(&self, document: &Value) -> Result<Client, OAuthError> {
        let doc = Document(document);
        match doc.text("client_id")? {
            Some(id) if id == self.url => {}
            Some(_) => {
                return Err(wrong(
                    "client_id does not match: it must be the document's own address, \
                     exactly as the client sends it",
                ));
            }
            None => return Err(wrong("client_id is required for discoverable clients")),
        }
        // What this server cannot do and the client says it relies on.
        for name in [
            "default_max_age",
            "userinfo_signed_response_alg",
            "id_token_signed_response_alg",
            "userinfo_encrypted_response_alg",
            "authorization_encrypted_response_enc",
        ] {
            if document.get(name).is_some() {
                return Err(OAuthError::quoting(
                    METADATA,
                    "Unsupported \"",
                    name,
                    "\" parameter",
                ));
            }
        }
        if !doc.texts("authorization_details_types")?.is_empty() {
            return Err(wrong("authorization_details_types are not supported"));
        }
        if doc.flag("tls_client_certificate_bound_access_tokens")? {
            return Err(wrong("Mutual-TLS bound access tokens are not supported"));
        }
        if !doc.flag("dpop_bound_access_tokens")? {
            return Err(wrong("\"dpop_bound_access_tokens\" must be true"));
        }
        if !matches!(doc.text("subject_type")?, None | Some("public")) {
            return Err(wrong("Only \"public\" subject_type is supported"));
        }
        self.check_links(&doc)?;

        let refresh = doc.grants()?;
        doc.check_response_types()?;
        let scope = doc
            .text("scope")?
            .ok_or_else(|| wrong("Missing scope property"))?;
        check_declared_scope(scope)?;
        let native = match doc.text("application_type")? {
            None | Some("web") => false,
            Some("native") => true,
            Some(_) => return Err(wrong("application_type must be \"web\" or \"native\"")),
        };
        let auth = doc.auth(native)?;
        let redirect_uris = doc.texts("redirect_uris")?;
        if redirect_uris.is_empty() {
            return Err(wrong("At least one redirect_uri is required"));
        }
        for uri in &redirect_uris {
            self.check_redirect_uri(uri, native)?;
        }
        Ok(Client {
            redirect_uris: redirect_uris.into_iter().map(String::from).collect(),
            scope: scope.into(),
            refresh,
            native,
            auth,
        })
    }

    /// Checks the members that are for showing to people. This server shows
    /// none of them and follows none of the links, so it asks no more than
    /// that they are of the right kind. `client_uri` is the exception: it
    /// is a claim to be part of a site, and has to be the client's own.
    fn check_links(&self, doc: &Document<'_>) -> Result<(), OAuthError> {
        doc.text("client_name")?;
        for name in ["logo_uri", "tos_uri", "policy_uri"] {
            let Some(uri) = doc.text(name)? else { continue };
            let local = |url: Url<'_>| url.host == "localhost" || url.is_loopback();
            if !uri.starts_with("https://") && !Url::parse(uri).is_some_and(local) {
                return Err(OAuthError::quoting(
                    METADATA,
                    "\"",
                    name,
                    "\" must be an https: URL",
                ));
            }
        }
        let Some(uri) = doc.text("client_uri")? else {
            return Ok(());
        };
        // A page within the site is no less the client's own.
        let page = uri.split('#').next().unwrap_or_default();
        let own = Url::parse(self.url).zip(Url::parse(page));
        let parent = own.is_some_and(|(id, uri)| {
            // The same path, or one that the id's goes on from after a slash.
            let below = id.path.strip_prefix(uri.path);
            uri.https
                && uri.host.eq_ignore_ascii_case(id.host)
                && uri.port.is_none_or(|port| port == 443)
                && below.is_some_and(|rest| {
                    rest.is_empty() || uri.path.ends_with('/') || rest.starts_with('/')
                })
        });
        if !parent {
            return Err(wrong(
                "client_uri must have the same origin as the client_id and be a parent URL of it",
            ));
        }
        Ok(())
    }

    /// Checks a redirect URI the document lists.
    fn check_redirect_uri(&self, uri: &str, native: bool) -> Result<(), OAuthError> {
        let bad = |why: &str| {
            let mut after = String::from("\": ");
            after.push_str(why);
            Err(OAuthError::quoting(
                REDIRECT,
                "Redirect URI \"",
                uri,
                &after,
            ))
        };
        if !is_printable(uri) {
            return bad(
                "it must be at most 2048 characters of printable ASCII, percent-encoded where \
                 needed, with no fragment",
            );
        }
        if uri.starts_with("https://") || uri.starts_with("http://") {
            let Some(url) = Url::parse(uri) else {
                return bad("it is not a well-formed URL");
            };
            if url.is_loopback() {
                if !native {
                    return bad("Loopback redirect URIs are only allowed for native apps");
                }
                if url.https {
                    return bad("a loopback redirect URI must use http:");
                }
                return Ok(());
            }
            if !url.https {
                return bad(
                    "only 127.0.0.1 and [::1] may be used with http:, and localhost is neither",
                );
            }
            // Browsers go to names with `_` in them, which no handle has.
            let public = Handle::new(&url.host.replace('_', "-")).is_ok() && !is_local(url.host);
            if !public && url.host.parse::<core::net::Ipv4Addr>().is_err() {
                return bad("its host must be a public domain name, with no user name before it");
            }
            return Ok(());
        }
        // What is left is an app's own scheme, which the device opens the
        // app for. Any app can take any scheme, so it has to be made of a
        // name that is the client's.
        let (scheme, path) = uri.split_once(':').unwrap_or_default();
        if !scheme.contains('.') {
            return bad(
                "it must use https:, or for native apps http: on a loopback IP or the client_id's \
                 host in reverse order as a scheme",
            );
        }
        if !native {
            return bad("a scheme of the client's own is only allowed for native apps");
        }
        if !scheme
            .to_ascii_lowercase()
            .split('.')
            .eq(self.host.rsplit('.'))
        {
            let parts: Vec<&str> = self.host.rsplit('.').collect();
            let mut why =
                String::from("its scheme must be the client_id's host in reverse order, ");
            why.push_str(&parts.join("."));
            return bad(&why);
        }
        // The specification wants the one slash. The reference refuses two
        // or three, and takes none.
        if path.starts_with("//") {
            return bad(
                "after its scheme there must be one slash, as in com.example.app:/callback",
            );
        }
        Ok(())
    }
}

/// A document's refusal for something with nothing to quote.
const fn wrong(why: &'static str) -> OAuthError {
    OAuthError::new(METADATA, why)
}

/// A client's document, read by the kind each member has to be. `null` is
/// of no kind, and is refused as the reference refuses it.
struct Document<'a>(&'a Value);

impl<'a> Document<'a> {
    /// A member that is text, if it is there.
    fn text(&self, name: &str) -> Result<Option<&'a str>, OAuthError> {
        match self.0.get(name) {
            None => Ok(None),
            Some(Value::Text(text)) => Ok(Some(text)),
            Some(_) => Err(OAuthError::quoting(
                METADATA,
                "\"",
                name,
                "\" must be a string",
            )),
        }
    }

    /// A member that is true or false, and false if it is not there.
    fn flag(&self, name: &str) -> Result<bool, OAuthError> {
        match self.0.get(name) {
            None => Ok(false),
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(_) => Err(OAuthError::quoting(
                METADATA,
                "\"",
                name,
                "\" must be true or false",
            )),
        }
    }

    /// A member that is a list of text, and empty if it is not there.
    fn texts(&self, name: &str) -> Result<Vec<&'a str>, OAuthError> {
        let text = |item: &'a Value| match item {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        };
        let list = match self.0.get(name) {
            None => Some(Vec::new()),
            Some(Value::Array(items)) => items.iter().map(text).collect(),
            Some(_) => None,
        };
        list.ok_or_else(|| {
            OAuthError::quoting(METADATA, "\"", name, "\" must be an array of strings")
        })
    }

    /// Checks the grant types, and says whether refreshing is one of them.
    fn grants(&self) -> Result<bool, OAuthError> {
        let (mut code, mut refresh) = (self.0.get("grant_types").is_none(), false);
        for grant in self.texts("grant_types")? {
            let seen = match grant {
                "authorization_code" => &mut code,
                "refresh_token" => &mut refresh,
                _ => {
                    return Err(OAuthError::quoting(
                        METADATA,
                        "Grant type \"",
                        grant,
                        "\" is not supported",
                    ));
                }
            };
            if *seen {
                return Err(OAuthError::quoting(
                    METADATA,
                    "Duplicate grant type \"",
                    grant,
                    "\"",
                ));
            }
            *seen = true;
        }
        if !code {
            return Err(wrong("grant_types must include \"authorization_code\""));
        }
        Ok(refresh)
    }

    /// Checks the response types: those OAuth and OpenID define, `code`
    /// among them.
    fn check_response_types(&self) -> Result<(), OAuthError> {
        if self.0.get("response_types").is_none() {
            return Ok(());
        }
        let types = self.texts("response_types")?;
        let known = |name: &&str| {
            matches!(
                *name,
                "code"
                    | "token"
                    | "none"
                    | "id_token"
                    | "code token"
                    | "code id_token"
                    | "id_token token"
                    | "code id_token token"
            )
        };
        if !types.contains(&"code") || !types.iter().all(known) {
            return Err(wrong("response_types must include \"code\""));
        }
        Ok(())
    }

    /// Reads how the client says who it is.
    fn auth(&self, native: bool) -> Result<ClientAuth, OAuthError> {
        let keys = self.0.get("jwks");
        let keys_at = self.text("jwks_uri")?;
        if keys.is_some() && keys_at.is_some() {
            return Err(wrong("jwks_uri and jwks are mutually exclusive"));
        }
        let algorithm = self
            .text("token_endpoint_auth_signing_alg")?
            .is_some_and(|name| !name.is_empty());
        match self.text("token_endpoint_auth_method")? {
            Some("none") if algorithm => {
                return Err(wrong(
                    "token_endpoint_auth_method \"none\" must not have token_endpoint_auth_signing_alg",
                ));
            }
            Some("none") => return Ok(ClientAuth::None),
            Some("private_key_jwt") => {}
            method => {
                // Not saying means this one, by RFC 7591.
                return Err(OAuthError::quoting(
                    METADATA,
                    "Unsupported client authentication method \"",
                    method.unwrap_or("client_secret_basic"),
                    "\". Make sure \"token_endpoint_auth_method\" is set to one of: \"none\", \
                     \"private_key_jwt\"",
                ));
            }
        }
        if native {
            return Err(wrong(
                "Native clients must authenticate using \"none\" method",
            ));
        }
        // Which algorithm it names is not looked at, as the reference does
        // not. The one this server takes is in the server's own metadata,
        // and that is what client libraries go by.
        if !algorithm {
            return Err(wrong(
                "Missing token_endpoint_auth_signing_alg client metadata",
            ));
        }
        if let Some(keys) = keys {
            let Some(keys) = read_keys(keys) else {
                return Err(wrong("jwks must be an object with a \"keys\" array"));
            };
            // The reference passes over keys it cannot use and wants one
            // left. This server can use fewer kinds, so it says which.
            if keys.is_empty() {
                return Err(wrong(
                    "private_key_jwt auth method requires at least one key in jwks that is a \
                     public P-256 key with a \"kid\", for checking ES256 signatures",
                ));
            }
            return Ok(ClientAuth::Keys(keys));
        }
        let Some(uri) = keys_at else {
            return Err(wrong(
                "private_key_jwt auth method requires jwks or jwks_uri",
            ));
        };
        let public = |url: Url<'_>| {
            url.https && url.port.is_none() && Handle::new(url.host).is_ok() && !is_local(url.host)
        };
        if !Url::parse(uri).is_some_and(public) {
            return Err(wrong(
                "jwks_uri must be an https: URL on a public domain name, with no port",
            ));
        }
        Ok(ClientAuth::KeysAt(uri.into()))
    }
}

/// Checks the scopes a client says it may ask for.
fn check_declared_scope(scope: &str) -> Result<(), OAuthError> {
    let scopes = split_scope(scope, MAX_SCOPES).map_err(wrong)?;
    if !scopes.contains(&"atproto") {
        return Err(wrong("Missing \"atproto\" scope"));
    }
    let mut later = scopes.iter();
    while let Some(scope) = later.next() {
        if later.as_slice().contains(scope) {
            return Err(OAuthError::quoting(
                METADATA,
                "Duplicate scope \"",
                scope,
                "\"",
            ));
        }
    }
    Ok(())
}

impl Client {
    /// Checks what a request asks for against what the client's document
    /// says it may. Once this has passed, the answer may go to the request's
    /// redirect URI. Until then there is none to trust, so none of these
    /// refusals may be sent to one.
    pub fn check(&self, request: &AuthorizationRequest) -> Result<(), OAuthError> {
        if !self.lists(&request.redirect_uri) {
            return Err(OAuthError::quoting(
                "invalid_request",
                "Invalid redirect_uri \"",
                &request.redirect_uri,
                "\": it is not one of the client's redirect_uris",
            ));
        }
        // Scopes are compared as they are written. A client that lists a
        // wide scope may not ask for a narrow one it covers, as in the
        // reference. Both lists are bounded.
        let declared: Vec<&str> = self.scope.split(' ').collect();
        for scope in request.scope.split(' ') {
            if !declared.contains(&scope) {
                return Err(OAuthError::quoting(
                    "invalid_scope",
                    "Scope \"",
                    scope,
                    "\" is not declared in the client metadata",
                ));
            }
        }
        // Anyone can give a public client's id, so no answer may go out
        // without a person having seen who asks.
        if self.auth == ClientAuth::None && request.prompt == Some(Prompt::None) {
            return Err(OAuthError::new(
                "invalid_request",
                "Public clients are not allowed to use silent-sign-on",
            ));
        }
        Ok(())
    }

    /// Whether an answer may go to `asked`. It must be one of the client's
    /// redirect URIs, character for character, but for one thing: an app
    /// that listens on its own machine gets whatever port is free, so the
    /// port of a loopback URI is not compared. The reference compares it if
    /// one was registered; the specification and RFC 8252 say never to.
    fn lists(&self, asked: &str) -> bool {
        // Read once, since both it and the list may be long.
        let local = loopback_url(asked);
        self.redirect_uris.iter().any(|uri| {
            let but_for_the_port = |asked: &Url<'_>| {
                loopback_url(uri).is_some_and(|uri| {
                    (uri.host, uri.path, uri.query) == (asked.host, asked.path, asked.query)
                })
            };
            uri == asked || local.as_ref().is_some_and(but_for_the_port)
        })
    }
}

/// Reads a redirect URI for an app that listens on its own machine.
fn loopback_url(uri: &str) -> Option<Url<'_>> {
    Url::parse(uri).filter(|url| !url.https && url.is_loopback())
}

/// Whether text can stand in a header and in a log as it is: printable
/// ASCII with no space, and not too long. A `#` is not among what is taken,
/// since no URL that is read here may have a fragment.
fn is_printable(text: &str) -> bool {
    text.len() <= MAX_URL && text.bytes().all(|b| matches!(b, b'!'..=b'~') && b != b'#')
}

/// Whether text has none of the characters that a URL has to have encoded,
/// and each `%` has its two digits, so that every reader finds the same
/// address in it.
fn is_plain(text: &str) -> bool {
    let mut digits = 0;
    let fine = text.bytes().all(|b| {
        if digits > 0 {
            digits -= 1;
            return b.is_ascii_hexdigit();
        }
        if b == b'%' {
            digits = 2;
        }
        !b"\"<>\\^`{|}".contains(&b)
    });
    fine && digits == 0
}

/// An `https:` or `http:` URL, taken apart as it is written.
struct Url<'a> {
    https: bool,
    /// Whatever stands where the host does, for the caller to check.
    host: &'a str,
    /// The port, if one is written.
    port: Option<u16>,
    /// The path, `/` if there is none.
    path: &'a str,
    /// What follows the `?`, empty if there is none.
    query: &'a str,
}

impl<'a> Url<'a> {
    /// Takes a URL apart, if it is [printable](is_printable) and begins
    /// with one of the two schemes in lowercase. A user name is left in the
    /// host, where nothing that checks a host will take it, and so is a
    /// backslash, which browsers read as a slash.
    fn parse(text: &'a str) -> Option<Url<'a>> {
        if !is_printable(text) {
            return None;
        }
        let (https, rest) = match text.strip_prefix("https://") {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix("http://")?),
        };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, rest) = rest.split_at_checked(end)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        // An IPv6 address has colons of its own, inside its brackets.
        let end = match authority.find(']') {
            Some(bracket) => bracket + 1,
            None => authority.find(':').unwrap_or(authority.len()),
        };
        let (host, port) = authority.split_at_checked(end)?;
        let port = match port.strip_prefix(':') {
            // Rust would also read `+80`.
            Some(digits) if digits.bytes().all(|b| b.is_ascii_digit()) => {
                Some(digits.parse().ok()?)
            }
            None if port.is_empty() => None,
            _ => return None,
        };
        Some(Url {
            https,
            host,
            port,
            path: if path.is_empty() { "/" } else { path },
            query,
        })
    }

    /// Whether the host is the machine the browser runs on, by address. The
    /// name `localhost` is not taken for it: what that leads to is for the
    /// machine to say.
    fn is_loopback(&self) -> bool {
        self.host == "127.0.0.1" || self.host == "[::1]"
    }
}

/// Whether a domain name is under one of the endings that are never on the
/// public internet.
fn is_local(host: &str) -> bool {
    let last = host.rsplit('.').next().unwrap_or_default();
    ["test", "local", "localhost", "invalid", "example"]
        .iter()
        .any(|local| last.eq_ignore_ascii_case(local))
}

/// The address a browser is sent to with an answer: `redirect_uri`, which
/// [`Client::check`] has passed, with `answer` added to its query or as its
/// fragment.
///
/// Names and values are encoded as browsers encode a form, which is how
/// clients read them. A query the redirect URI has already is kept as it
/// was, but for parameters named as those of the answer: a client must not
/// find two of them. `None` if the redirect URI is not one that has been
/// checked. What comes back is printable ASCII and can go in a `Location`
/// header.
pub fn answer_url(
    redirect_uri: &str,
    mode: ResponseMode,
    answer: &[(&str, &str)],
) -> Option<String> {
    if !is_printable(redirect_uri) {
        return None;
    }
    let mut url = String::with_capacity(redirect_uri.len() + 512);
    let mut between = match mode {
        ResponseMode::Fragment => {
            url.push_str(redirect_uri);
            '#'
        }
        ResponseMode::Query => {
            let (before, query) = redirect_uri.split_once('?').unwrap_or((redirect_uri, ""));
            url.push_str(before);
            let mut between = '?';
            for kept in query.split('&').filter(|pair| !pair.is_empty()) {
                // By its name alone: the value may be no valid encoding.
                let name = kept.split('=').next().unwrap_or_default();
                let ours = pairs(name)
                    .flatten()
                    .any(|(name, _)| answer.iter().any(|(ours, _)| *ours == name));
                if !ours {
                    url.push(between);
                    url.push_str(kept);
                    between = '&';
                }
            }
            between
        }
    };
    for (name, value) in answer {
        url.push(between);
        form_encode(name, &mut url);
        url.push('=');
        form_encode(value, &mut url);
        between = '&';
    }
    Some(url)
}

/// Encodes text as a form does: letters, digits and `*-._` stay, a space is
/// a plus, and each other byte is a `%` and two digits.
fn form_encode(text: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                for nibble in [byte >> 4, byte & 15] {
                    out.push(char::from(
                        HEX.get(usize::from(nibble)).copied().unwrap_or(b'0'),
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{BodyKind, Params};
    use alloc::format;
    use alloc::string::ToString;
    use alloc::vec;
    use solarpds_drisl::from_json;

    // The vectors in tests/clients.rs hold each rule to the reference. What
    // is here is what they do not say: what a developer is told, what is
    // kept, and where the bounds are.

    const ID: &str = "https://app.example.org/client.json";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    const KEY: &str = r#"{"kty":"EC","crv":"P-256","kid":"k1",
        "x":"be3Krdp6uQUXfsxzAS-xeTfBRHntB8d4l4T2W2a-dL8",
        "y":"d1VLMZgiGhkRYQQaSZvI1UHYBDX2CxKhJ3U7xOb2WY4"}"#;

    fn parse(id: &str) -> Result<ClientId<'_>, OAuthError> {
        ClientId::parse(id)
    }

    fn host(id: &str) -> &str {
        match parse(id).unwrap() {
            ClientId::Discoverable(at) => at.host(),
            ClientId::Loopback(_) => panic!("{id} is under development"),
        }
    }

    fn under_development(id: &str) -> Client {
        match parse(id).unwrap() {
            ClientId::Loopback(client) => client,
            ClientId::Discoverable(_) => panic!("{id} has a document"),
        }
    }

    /// The least a document can hold, with `more` members after it. One
    /// that is there twice counts as the later says.
    fn document(more: &str) -> Result<Client, OAuthError> {
        let least = format!(
            r#""client_id":"{ID}","redirect_uris":["https://app.example.org/cb"],
               "scope":"atproto","token_endpoint_auth_method":"none",
               "dpop_bound_access_tokens":true"#
        );
        let mut all: serde_json::Map<_, _> = serde_json::from_str(&format!("{{{least}}}")).unwrap();
        let more: serde_json::Map<_, _> = serde_json::from_str(&format!("{{{more}}}")).unwrap();
        all.extend(more);
        let bytes = serde_json::to_vec(&all).unwrap();
        let url = document_url(ID).unwrap();
        url.read(&from_json(&bytes).unwrap())
    }

    /// What is said of a document that is refused.
    fn said(more: &str) -> String {
        document(more).unwrap_err().to_string()
    }

    fn request(redirect_uri: &str, scope: &str, prompt: &str) -> AuthorizationRequest {
        let body = format!(
            "response_type=code&code_challenge={CHALLENGE}&code_challenge_method=S256\
             &redirect_uri={redirect_uri}&scope={scope}&prompt={prompt}"
        );
        let params = Params::read(BodyKind::Form, body.as_bytes()).unwrap();
        AuthorizationRequest::read(&params).unwrap()
    }

    #[test]
    fn an_id_gives_the_host_the_page_shows() {
        assert_eq!(host(ID), "app.example.org");
        assert_eq!(host("https://xn--bcher-kva.org/c"), "xn--bcher-kva.org");
        assert_eq!(host("https://a.org/b?c=https://d.org/@e.org"), "a.org");
    }

    #[test]
    fn a_bad_id_is_told_what_is_wrong_with_it() {
        for (id, why) in [
            ("http://app.example.org/c", "it must be the https: URL"),
            ("app.example.org/c", "it must be the https: URL"),
            ("https://app.example.org/c#d", "with no fragment"),
            ("https://App.example.org/c", "a domain name in lowercase"),
            ("https://me@app.example.org/c", "with no user name"),
            ("https://app.example.org:8443/c", "it must have no port"),
            ("https://app.example.org", "it must have a path"),
            ("https://app.example.org/c/", "not ending in a slash"),
            ("https://app.example.org/a/../c", "no . or .. in it"),
            ("http://localhost:3000", "no port or path"),
            (
                "http://localhost?client_name=a",
                "only scope and redirect_uri",
            ),
            (
                "http://localhost?redirect_uri=http://localhost/",
                "http://127.0.0.1",
            ),
            ("http://localhost?scope=repo:*", "Missing \"atproto\" scope"),
        ] {
            let error = parse(id).unwrap_err();
            assert_eq!(error.code, "invalid_client_metadata", "{id}");
            assert!(error.description.contains(why), "{id}: {error}");
        }
        let error = parse("https://app.test/c").unwrap_err();
        assert_eq!(error.code, "invalid_client_id");
    }

    #[test]
    fn an_app_under_development_is_what_its_id_says() {
        let client = under_development("http://localhost");
        assert_eq!(client.redirect_uris, ["http://127.0.0.1/", "http://[::1]/"]);
        assert_eq!(client.scope, "atproto");
        assert!(client.refresh && client.native);
        assert_eq!(client.auth, ClientAuth::None);
        let client = under_development(
            "http://localhost/?redirect_uri=http%3A%2F%2F127.0.0.1%3A5173%2Foauth%2Fcallback\
             &scope=atproto+blob%3A*%2F*",
        );
        assert_eq!(
            client.redirect_uris,
            ["http://127.0.0.1:5173/oauth/callback"]
        );
        assert_eq!(client.scope, "atproto blob:*/*");
    }

    #[test]
    fn ids_have_a_longest_length() {
        let path = "c".repeat(MAX_URL - "https://app.example.org/".len());
        assert!(parse(&format!("https://app.example.org/{path}")).is_ok());
        assert!(parse(&format!("https://app.example.org/{path}c")).is_err());
        let scope = "s".repeat(MAX_VALUE - "http://localhost?scope=atproto+".len());
        assert!(parse(&format!("http://localhost?scope=atproto+{scope}")).is_ok());
        assert!(parse(&format!("http://localhost?scope=atproto+{scope}s")).is_err());
        let many = vec!["x"; MAX_SCOPES + 1].join("+");
        let error = parse(&format!("http://localhost?scope={many}")).unwrap_err();
        assert!(error.description.contains("more names"), "{error}");
    }

    #[test]
    fn the_least_a_document_can_hold_is_enough() {
        assert_eq!(
            document("").unwrap(),
            Client {
                redirect_uris: vec!["https://app.example.org/cb".into()],
                scope: "atproto".into(),
                refresh: false,
                native: false,
                auth: ClientAuth::None,
            }
        );
    }

    #[test]
    fn a_document_that_is_no_object_is_refused() {
        let url = document_url(ID).unwrap();
        for document in ["null", "[]", "\"a\"", "1", "{}"] {
            let error = url.read(&from_json(document.as_bytes()).unwrap());
            assert_eq!(error.unwrap_err().code, "invalid_client_metadata");
        }
    }

    #[test]
    fn a_refusal_names_the_member_and_says_what_it_should_be() {
        for (more, says) in [
            (
                r#""redirect_uris":["http://localhost:3000/cb"]"#,
                "invalid_redirect_uri: Redirect URI \"http://localhost:3000/cb\": only 127.0.0.1",
            ),
            (
                r#""redirect_uris":["http://127.0.0.1/cb"]"#,
                "only allowed for native apps",
            ),
            (
                r#""application_type":"native","redirect_uris":["org.example:/cb"]"#,
                "reverse order, org.example.app",
            ),
            (
                r#""application_type":"native","redirect_uris":["org.example.app://cb"]"#,
                "one slash, as in com.example.app:/callback",
            ),
            (
                r#""redirect_uris":["https://app.example.org/#cb"]"#,
                "with no fragment",
            ),
            (r#""scope":5"#, "\"scope\" must be a string"),
            (r#""scope":"atproto a a""#, "Duplicate scope \"a\""),
            (
                r#""grant_types":["authorization_code",5]"#,
                "\"grant_types\" must be an array of strings",
            ),
            (
                r#""dpop_bound_access_tokens":"true""#,
                "\"dpop_bound_access_tokens\" must be true or false",
            ),
            (
                r#""logo_uri":"data:,""#,
                "\"logo_uri\" must be an https: URL",
            ),
            (
                r#""token_endpoint_auth_method":"client_secret_basic""#,
                "one of: \"none\", \"private_key_jwt\"",
            ),
        ] {
            let said = said(more);
            assert!(said.contains(says), "{more}: {said}");
            assert!(said.bytes().all(|b| matches!(b, b' '..=b'~')));
        }
    }

    #[test]
    fn a_client_with_a_key_keeps_its_keys_or_where_they_are() {
        let keyed = |more: &str| {
            document(&format!(
                r#""token_endpoint_auth_method":"private_key_jwt",
                   "token_endpoint_auth_signing_alg":"ES256",{more}"#
            ))
            .map(|client| client.auth)
        };
        let key = Key::from_jwk(&from_json(KEY.as_bytes()).unwrap()).unwrap();
        let set = format!(r#"{{"keys":[{KEY}]}}"#);
        assert_eq!(
            keyed(&format!(r#""jwks":{set}"#)),
            Ok(ClientAuth::Keys(vec![("k1".into(), key)]))
        );
        assert_eq!(
            keyed(r#""jwks_uri":"https://keys.example.org/a.json""#),
            Ok(ClientAuth::KeysAt("https://keys.example.org/a.json".into()))
        );
        for bad in [
            "https://keys.example.org:443/a",
            "https://10.0.0.1/a",
            "https://keys.local/a",
            "https://keys.LOCAL/a",
            "https://me@keys.example.org/a",
            "http://keys.example.org/a",
            "file:///etc/passwd",
        ] {
            assert!(keyed(&format!(r#""jwks_uri":"{bad}""#)).is_err(), "{bad}");
        }
        // A key that is not on the curve is no key.
        let off = set.replace("\"y\":\"d1", "\"y\":\"e1");
        assert!(keyed(&format!(r#""jwks":{off}"#)).is_err());
    }

    #[test]
    fn a_private_scheme_is_the_whole_host_in_reverse() {
        let native = |uri: &str| {
            document(&format!(
                r#""application_type":"native","redirect_uris":["{uri}"]"#
            ))
        };
        for good in [
            "org.example.app:/cb",
            "org.example.app:cb",
            "org.example.app:",
        ] {
            assert!(native(good).is_ok(), "{good}");
        }
        for bad in [
            "org.example.app:///cb",
            "org.example.app://cb",
            "org.example.app",
            "org.example.app.:/cb",
            ".org.example.app:/cb",
            "org.example.apps:/cb",
            "app.example.org:/cb",
            "javascript:alert(1)",
        ] {
            assert_eq!(native(bad).unwrap_err().code, REDIRECT, "{bad}");
        }
    }

    #[test]
    fn a_request_may_ask_for_what_the_document_says_and_no_more() {
        let client = document(
            r#""scope":"atproto blob:*/*","application_type":"native",
               "redirect_uris":["https://app.example.org/cb","http://127.0.0.1/cb"]"#,
        )
        .unwrap();
        let check = |uri: &str, scope: &str, prompt: &str| {
            let request = request(uri, scope, prompt);
            client.check(&request).map_err(|e| e.code)
        };
        let web = "https://app.example.org/cb";
        assert_eq!(check(web, "atproto", ""), Ok(()));
        assert_eq!(check(web, "blob:*/*+atproto", "login"), Ok(()));
        assert_eq!(check("http://127.0.0.1:49152/cb", "atproto", ""), Ok(()));
        assert_eq!(check(web, "atproto+blob:a/b", ""), Err("invalid_scope"));
        assert_eq!(check(web, "atproto", "none"), Err("invalid_request"));
        for other in ["https://app.example.org/", "http://127.0.0.1:1/c", "junk"] {
            assert_eq!(check(other, "atproto", ""), Err("invalid_request"));
        }
    }

    #[test]
    fn only_the_port_of_a_loopback_uri_may_differ() {
        let cases = [
            ("http://127.0.0.1/cb", "http://127.0.0.1:1/cb", true),
            ("http://[::1]/", "http://[::1]:65535", true),
            ("http://127.0.0.1:1/cb", "http://127.0.0.1:2/cb", true),
            ("http://127.0.0.1:1/cb", "http://127.0.0.1/cb", true),
            ("http://127.0.0.1/cb", "http://127.0.0.1:65536/cb", false),
            ("http://127.0.0.1/cb", "http://127.0.0.1:+1/cb", false),
            ("http://127.0.0.1/cb", "http://127.0.0.1:1:2/cb", false),
            ("http://127.0.0.1/cb", "http://127.0.0.1:1@a.org/cb", false),
            ("http://127.0.0.1/cb", "http://127.0.0.1:1/cb#a", false),
            ("http://127.0.0.1/cb", "http://127.0.0.1:1/cb?a", false),
            ("http://[::1]/cb", "http://[::1]a:1/cb", false),
            ("http://[::1]/cb", "http://127.0.0.1:1/cb", false),
            ("https://a.org/cb", "https://a.org:1/cb", false),
        ];
        for (registered, asked, good) in cases {
            let mut client = document("").unwrap();
            client.redirect_uris = vec!["https://b.org/".into(), registered.into()];
            assert_eq!(client.lists(asked), good, "{registered} {asked}");
        }
    }

    #[test]
    fn an_answer_cannot_leave_its_place_in_the_url() {
        let hostile = "a&code=b#c?d=%26\r\nSet-Cookie: e\u{2028}";
        for (mode, start) in [(ResponseMode::Query, '?'), (ResponseMode::Fragment, '#')] {
            let answer = [("state", hostile), ("code", "good")];
            let url = answer_url("https://a.org/cb", mode, &answer).unwrap();
            assert!(url.bytes().all(|b| matches!(b, b'!'..=b'~')));
            let rest = url.strip_prefix("https://a.org/cb").unwrap();
            let rest = rest.strip_prefix(start).unwrap();
            assert!(!rest.contains(['?', '#']));
            let read: Vec<_> = pairs(rest).map(Result::unwrap).collect();
            assert_eq!(
                read,
                answer.map(|(name, value)| (name.into(), value.into()))
            );
        }
    }

    #[test]
    fn a_client_finds_each_part_of_an_answer_once() {
        let answer = [("iss", "https://b.org"), ("code", "1")];
        let url = |uri| answer_url(uri, ResponseMode::Query, &answer).unwrap();
        assert_eq!(
            url("https://a.org/cb?code=0&a=%20&c%6fde=2&&iss&code=%zz&%zz={a}"),
            "https://a.org/cb?a=%20&%zz={a}&iss=https%3A%2F%2Fb.org&code=1"
        );
        assert_eq!(
            url("org.a:/cb?iss=x"),
            "org.a:/cb?iss=https%3A%2F%2Fb.org&code=1"
        );
    }

    #[test]
    fn an_answer_goes_only_to_what_a_redirect_uri_can_be() {
        for uri in [
            "https://a.org/\r\nb: c",
            "https://a.org/#b",
            "https://a.org/\u{e9}",
        ] {
            assert_eq!(answer_url(uri, ResponseMode::Query, &[]), None);
        }
        assert!(answer_url(&"a".repeat(MAX_URL + 1), ResponseMode::Query, &[]).is_none());
    }

    #[test]
    fn a_long_redirect_uri_is_refused_where_it_is_listed() {
        let listed = |n: usize| {
            let path = "p".repeat(n - "https://app.example.org/".len());
            document(&format!(
                r#""redirect_uris":["https://app.example.org/{path}"]"#
            ))
        };
        assert!(listed(MAX_URL).is_ok());
        assert_eq!(listed(MAX_URL + 1).unwrap_err().code, REDIRECT);
    }
}
