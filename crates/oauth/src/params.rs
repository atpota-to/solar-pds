//! What a client asks for, read from a form or from JSON.
//!
//! [`Params`] reads the body of a request to any of the three endpoints a
//! client posts to. [`AuthorizationRequest`] is what a client asks for when
//! it wants someone to sign in, checked for everything that can be checked
//! without the client's own document; [`crate::client::Client::check`] does
//! the rest. [`OAuthError`] is how all of this crate's callers are told what
//! to answer when a client got something wrong.

use crate::scope::MAX_LIST_SCOPES;
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{JsonErrorKind, Value, from_json, sha256};
use solarpds_http::pairs;
use solarpds_repo::token::{base64url, from_base64url};
use solarpds_syntax::{Did, Handle};

/// The most parameters a body may hold. The largest request a client has
/// reason to make has about fifteen.
const MAX_PARAMS: usize = 64;
/// The longest name of a parameter, in bytes.
const MAX_NAME: usize = 64;
/// The longest value of a parameter, in bytes. The longest seen is the id of
/// a client under development, which has every scope it may ask for in it:
/// 3,728 bytes for simcluster.net's.
pub(crate) const MAX_VALUE: usize = 8192;
/// The longest `state` taken, in bytes. It goes back in a header, where each
/// byte may take three.
const MAX_STATE: usize = 1024;

/// What a client got wrong, in the two parts OAuth answers with: `error` and
/// `error_description`. Everything in this module and in [`crate::client`]
/// that is refused is refused with status 400.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthError {
    /// The code, for a program to read.
    pub code: &'static str,
    /// What is wrong, for whoever is writing the client. Printable ASCII.
    pub description: Cow<'static, str>,
}

impl OAuthError {
    /// An error with nothing in it of what the client sent.
    pub(crate) const fn new(code: &'static str, description: &'static str) -> OAuthError {
        OAuthError {
            code,
            description: Cow::Borrowed(description),
        }
    }

    /// An error that quotes what the client sent between two pieces of text.
    /// The quoted part is cut short, and holds nothing that could upset a
    /// log or a header.
    pub(crate) fn quoting(code: &'static str, before: &str, sent: &str, after: &str) -> OAuthError {
        /// How much of it is shown: enough to recognise it by.
        const SHOWN: usize = 200;
        let mut text = String::from(before);
        text.extend(sent.chars().take(SHOWN).map(|c| match c {
            '"' | '\\' => '?',
            ' '..='~' => c,
            _ => '?',
        }));
        if sent.chars().nth(SHOWN).is_some() {
            text.push_str("...");
        }
        text.push_str(after);
        OAuthError {
            code,
            description: Cow::Owned(text),
        }
    }

    /// `invalid_request`, which most of what can be wrong comes to.
    const fn request(description: &'static str) -> OAuthError {
        OAuthError::new("invalid_request", description)
    }
}

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code)?;
        f.write_str(": ")?;
        f.write_str(&self.description)
    }
}

impl core::error::Error for OAuthError {}

/// The two ways a body may be written. OAuth says a form, which is what
/// clients send; the reference takes JSON as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// `application/x-www-form-urlencoded`.
    Form,
    /// `application/json`.
    Json,
}

impl BodyKind {
    /// Which of the two a `Content-Type` header names. `None` is for the
    /// caller to answer with 415. What follows a `;` is passed over: a body
    /// that is not UTF-8 is refused whatever the header says of it.
    pub fn of(content_type: &str) -> Option<BodyKind> {
        let kind = content_type.split(';').next().unwrap_or_default().trim();
        if kind.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
            Some(BodyKind::Form)
        } else if kind.eq_ignore_ascii_case("application/json") {
            Some(BodyKind::Json)
        } else {
            None
        }
    }
}

/// The parameters of a request, each given once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Params {
    /// Names and values in the order given. A value of `None` is one that
    /// JSON gave as something other than text.
    given: Vec<(String, Option<String>)>,
}

impl Params {
    /// Reads a body. A parameter given twice is refused, as OAuth says,
    /// where the reference takes the last: two readers of one request must
    /// not come away with different values. The caller has limited the size
    /// of the body.
    pub fn read(kind: BodyKind, body: &[u8]) -> Result<Params, OAuthError> {
        let given = match kind {
            BodyKind::Form => form(body)?,
            BodyKind::Json => json(body)?,
        };
        Ok(Params { given })
    }

    /// The value of a parameter. One that is empty counts as not given, as
    /// OAuth says, and so does one that is not text.
    pub fn get(&self, name: &str) -> Option<&str> {
        let (_, value) = self.given.iter().find(|(given, _)| given == name)?;
        value.as_deref().filter(|value| !value.is_empty())
    }

    /// Whether a parameter was given at all, as text or not.
    fn has(&self, name: &str) -> bool {
        self.given
            .iter()
            .any(|(given, value)| given == name && value.as_deref() != Some(""))
    }
}

/// Refuses names and values longer than anything a client has to send.
fn check_lengths(name: &str, value: &str) -> Result<(), OAuthError> {
    if name.len() > MAX_NAME {
        return Err(OAuthError::request("a parameter's name is too long"));
    }
    if value.len() > MAX_VALUE {
        return Err(OAuthError::quoting(
            "invalid_request",
            "\"",
            name,
            "\" is longer than 8192 bytes",
        ));
    }
    Ok(())
}

/// The parameters of a form.
fn form(body: &[u8]) -> Result<Vec<(String, Option<String>)>, OAuthError> {
    const BAD: OAuthError = OAuthError::request("the body is not a validly encoded form");
    let text = core::str::from_utf8(body).map_err(|_| BAD)?;
    let mut given: Vec<(String, Option<String>)> = Vec::new();
    for pair in pairs(text) {
        let (name, value) = pair.map_err(|_| BAD)?;
        check_lengths(&name, &value)?;
        if given.iter().any(|(other, _)| *other == name) {
            return Err(OAuthError::quoting(
                "invalid_request",
                "\"",
                &name,
                "\" is given more than once",
            ));
        }
        // This also bounds the search for a name given twice.
        if given.len() == MAX_PARAMS {
            return Err(TOO_MANY);
        }
        given.push((name.into_owned(), Some(value.into_owned())));
    }
    Ok(given)
}

/// The refusal of a body with more parameters than any request has.
const TOO_MANY: OAuthError = OAuthError::request("the request has too many parameters");

/// The parameters of a JSON object. `null` counts as not given.
fn json(body: &[u8]) -> Result<Vec<(String, Option<String>)>, OAuthError> {
    let object = from_json(body).map_err(|error| match error.kind {
        JsonErrorKind::DuplicateKey => {
            OAuthError::request("the body's JSON has the same name twice")
        }
        _ => {
            OAuthError::request("the body is not JSON this server can read: it takes no fractions")
        }
    })?;
    let Value::Map(object) = object else {
        return Err(OAuthError::request("the body is not a JSON object"));
    };
    if object.len() > MAX_PARAMS {
        return Err(TOO_MANY);
    }
    let mut given = Vec::with_capacity(object.len());
    for (name, value) in object {
        let value = match value {
            Value::Text(text) => Some(text),
            Value::Null => Some(String::new()),
            _ => None,
        };
        check_lengths(&name.0, value.as_deref().unwrap_or_default())?;
        given.push((name.0, value));
    }
    Ok(given)
}

/// Where in the redirect URI the answer goes. The reference's third way, a
/// form the browser posts, needs script on a page and is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseMode {
    /// After the `?`, where the client's own server sees it.
    Query,
    /// After the `#`, which stays in the browser.
    Fragment,
}

/// What a client says of how the person should be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// Not at all: answer at once or fail.
    None,
    /// For their password again.
    Login,
    /// For their approval again.
    Consent,
    /// Which of their accounts to use.
    SelectAccount,
    /// To make an account. This server makes none from its page, and does
    /// not say it can.
    Create,
}

/// What a client asks for when it wants someone to sign in, checked as far
/// as it can be without the client's document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizationRequest {
    /// Where to send the answer, as given and not to be trusted until
    /// [`crate::client::Client::check`] has passed it.
    pub redirect_uri: String,
    /// The scopes asked for, one space between them, each once. `atproto`
    /// is among them. So are any this server does not know, which whoever
    /// makes the grant leaves out.
    pub scope: String,
    /// The client's own text, which goes back to it with the answer. Any
    /// characters at all.
    pub state: Option<String>,
    /// Where the answer goes in the redirect URI.
    pub response_mode: ResponseMode,
    /// The SHA-256 of a secret the client keeps until it exchanges the code,
    /// in base64url: 43 characters.
    pub code_challenge: String,
    /// The thumbprint of the DPoP key the client means to use, of the same
    /// form. If a proof came too, the caller compares them.
    pub dpop_jkt: Option<String>,
    /// The handle or DID the person typed at the client, in lowercase.
    pub login_hint: Option<String>,
    /// How the client wants the person asked, if it said.
    pub prompt: Option<Prompt>,
}

impl AuthorizationRequest {
    /// Reads the request from a body's parameters.
    ///
    /// Parameters this server does not know are passed over, as OAuth says,
    /// and so are `max_age`, `display` and `ui_locales`, which change
    /// nothing here. The reference refuses odd values of those three.
    pub fn read(params: &Params) -> Result<AuthorizationRequest, OAuthError> {
        // These would each change what the request means, so leaving one out
        // without a word would be wrong.
        for name in [
            "request",
            "request_uri",
            "claims",
            "id_token_hint",
            "nonce",
            "authorization_details",
        ] {
            if params.has(name) {
                return Err(OAuthError::quoting(
                    "invalid_request",
                    "Unsupported \"",
                    name,
                    "\" parameter",
                ));
            }
        }
        // The text of a parameter that must be text if it is there.
        let text = |name: &str| match params.get(name) {
            None if params.has(name) => Err(OAuthError::quoting(
                "invalid_request",
                "\"",
                name,
                "\" must be a string",
            )),
            value => Ok(value),
        };
        match text("response_type")? {
            Some("code") => {}
            Some(other) => {
                return Err(OAuthError::quoting(
                    "unsupported_response_type",
                    "Unsupported response_type \"",
                    other,
                    "\", only \"code\" is supported",
                ));
            }
            None => return Err(OAuthError::request("response_type is required")),
        }
        let response_mode = match text("response_mode")? {
            None | Some("query") => ResponseMode::Query,
            Some("fragment") => ResponseMode::Fragment,
            Some(_) => {
                return Err(OAuthError::request(
                    "response_mode must be \"query\" or \"fragment\"",
                ));
            }
        };
        let method = text("code_challenge_method")?;
        let code_challenge = match text("code_challenge")? {
            Some(challenge) => challenge,
            None if method.is_some() => {
                return Err(OAuthError::request(
                    "code_challenge is required when code_challenge_method is provided",
                ));
            }
            None => return Err(OAuthError::request("Use of PKCE is required")),
        };
        // Left out, the method means "plain", which gives the secret away.
        if method != Some("S256") {
            return Err(OAuthError::request(
                "atproto requires use of \"S256\" code_challenge_method",
            ));
        }
        // One of another shape could never match at the exchange. It is
        // kinder to say so before anyone has typed a password.
        if !is_digest(code_challenge) {
            return Err(OAuthError::request(
                "code_challenge must be a SHA-256 in base64url: 43 characters, no padding",
            ));
        }
        let dpop_jkt = text("dpop_jkt")?;
        if dpop_jkt.is_some_and(|jkt| !is_digest(jkt)) {
            return Err(OAuthError::request(
                "dpop_jkt must be the SHA-256 thumbprint of a key, in base64url",
            ));
        }
        let state = text("state")?;
        if state.is_some_and(|state| state.len() > MAX_STATE) {
            return Err(OAuthError::request("state is longer than 1024 bytes"));
        }
        let prompt = match text("prompt")? {
            None => None,
            Some("none") => Some(Prompt::None),
            Some("login") => Some(Prompt::Login),
            Some("consent") => Some(Prompt::Consent),
            Some("select_account") => Some(Prompt::SelectAccount),
            Some("create") => Some(Prompt::Create),
            Some(other) => {
                return Err(OAuthError::quoting(
                    "invalid_request",
                    "Unsupported prompt \"",
                    other,
                    "\"",
                ));
            }
        };
        let login_hint = match text("login_hint")? {
            Some(hint) => Some(account(hint)?),
            None => None,
        };
        // The reference takes the only one a client has if none is given. The
        // specification wants it given, and every client seen gives it.
        let Some(redirect_uri) = text("redirect_uri")? else {
            return Err(OAuthError::request("redirect_uri is required"));
        };
        Ok(AuthorizationRequest {
            redirect_uri: redirect_uri.into(),
            scope: scope(text("scope")?)?,
            state: state.map(String::from),
            response_mode,
            code_challenge: code_challenge.into(),
            dpop_jkt: dpop_jkt.map(String::from),
            login_hint,
            prompt,
        })
    }
}

/// Reads the scopes asked for, and gives them back each once.
fn scope(asked: Option<&str>) -> Result<String, OAuthError> {
    const NEEDED: OAuthError =
        OAuthError::new("invalid_scope", "The \"atproto\" scope is required");
    let asked = asked.ok_or(NEEDED)?;
    let scopes = split_scope(asked, MAX_LIST_SCOPES).map_err(OAuthError::request)?;
    if !scopes.contains(&"atproto") {
        return Err(NEEDED);
    }
    if scopes.contains(&"openid") {
        return Err(OAuthError::new(
            "invalid_scope",
            "OpenID Connect is not compatible with atproto",
        ));
    }
    let mut once: Vec<&str> = Vec::with_capacity(scopes.len());
    for scope in scopes {
        if !once.contains(&scope) {
            once.push(scope);
        }
    }
    Ok(once.join(" "))
}

/// Reads who the client says is signing in: a handle, in lower case as
/// handles are kept, or a DID as it stands, since two may differ in nothing
/// but case.
fn account(hint: &str) -> Result<String, OAuthError> {
    let hinted = if hint.starts_with("did:") {
        hint.into()
    } else {
        hint.to_ascii_lowercase()
    };
    if Did::new(&hinted).is_err() && Handle::new(&hinted).is_err() {
        return Err(OAuthError::quoting(
            "invalid_request",
            "Invalid login_hint \"",
            hint,
            "\", a handle or a DID is wanted",
        ));
    }
    Ok(hinted)
}

/// The scopes in a list of them: separated by single spaces, each of the
/// characters OAuth allows, and no more than `most`, which bounds every
/// search through one list for each of another. If it is not that, what to
/// say of it.
pub(crate) fn split_scope(text: &str, most: usize) -> Result<Vec<&str>, &'static str> {
    let fine = |b: u8| matches!(b, b' '..=b'~') && b != b'"' && b != b'\\';
    if !text.bytes().all(fine) || text.split(' ').any(str::is_empty) {
        return Err(
            "scope must be names with one space between them, in printable ASCII with no \
             quotation mark or backslash",
        );
    }
    let scopes: Vec<&str> = text.split(' ').take(most + 1).collect();
    if scopes.len() > most {
        return Err("scope has more names in it than this server takes");
    }
    Ok(scopes)
}

/// Whether this is a SHA-256 in base64url with no padding: 43 characters
/// that give 32 bytes and leave nothing over.
fn is_digest(text: &str) -> bool {
    text.len() == 43 && from_base64url(text).is_some()
}

/// Whether `verifier` is the secret `challenge` was made from, by PKCE's
/// S256: the challenge is the SHA-256 of the verifier's own characters, in
/// base64url. A verifier is 43 to 128 letters, digits, `-`, `.`, `_` or `~`,
/// and one that is not is no match.
///
/// The challenge is no secret, so nothing is given away by how long the
/// comparison takes.
pub fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    let fine = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
    (43..=128).contains(&verifier.len())
        && verifier.bytes().all(fine)
        && base64url(&sha256(verifier.as_bytes())) == challenge
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::string::ToString;

    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    fn read(body: &str) -> Result<Params, OAuthError> {
        Params::read(BodyKind::Form, body.as_bytes())
    }

    fn read_json(body: &str) -> Result<Params, OAuthError> {
        Params::read(BodyKind::Json, body.as_bytes())
    }

    /// A request that is good, with `changes` made to it: a parameter with
    /// an empty value is taken out.
    fn asked(changes: &[(&str, &str)]) -> Result<AuthorizationRequest, OAuthError> {
        let mut all = alloc::vec![
            ("response_type", "code"),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("scope", "atproto"),
            ("redirect_uri", "https://app.example.org/cb"),
        ];
        for change in changes {
            all.retain(|(name, _)| *name != change.0);
            all.push(*change);
        }
        let given = all
            .iter()
            .map(|(name, value)| (name.to_string(), Some(value.to_string())))
            .collect();
        AuthorizationRequest::read(&Params { given })
    }

    fn code(changes: &[(&str, &str)]) -> &'static str {
        asked(changes).unwrap_err().code
    }

    #[test]
    fn the_content_type_says_how_a_body_is_read() {
        for form in [
            "application/x-www-form-urlencoded",
            "Application/X-WWW-Form-Urlencoded ; charset=UTF-8",
        ] {
            assert_eq!(BodyKind::of(form), Some(BodyKind::Form));
        }
        assert_eq!(
            BodyKind::of("application/json;charset=utf-8"),
            Some(BodyKind::Json)
        );
        for other in ["", "text/plain", "application/jsonp", "multipart/form-data"] {
            assert_eq!(BodyKind::of(other), None, "{other}");
        }
    }

    #[test]
    fn a_form_and_json_give_the_same_parameters() {
        let form = read("client_id=https%3A%2F%2Fa.b%2Fc&scope=atproto+x&empty=").unwrap();
        let json =
            read_json(r#"{"client_id":"https://a.b/c","scope":"atproto x","empty":null}"#).unwrap();
        for params in [form, json] {
            assert_eq!(params.get("client_id"), Some("https://a.b/c"));
            assert_eq!(params.get("scope"), Some("atproto x"));
            assert_eq!(params.get("empty"), None);
            assert!(!params.has("empty"));
            assert_eq!(params.get("absent"), None);
        }
    }

    #[test]
    fn a_parameter_given_twice_is_refused_however_it_is_spelt() {
        for body in ["a=1&a=2", "a=1&a=1", "a=&a=1", "a=1&%61=2"] {
            assert_eq!(read(body).unwrap_err().code, "invalid_request", "{body}");
        }
        for body in [r#"{"a":"1","a":"1"}"#, r#"{"a":"1","\u0061":null}"#] {
            assert!(read_json(body).is_err(), "{body}");
        }
    }

    #[test]
    fn bodies_that_are_not_what_they_say_are_refused() {
        for body in [&b"a=%zz"[..], b"a=%f", b"a=%ff", b"a=\xff"] {
            assert!(Params::read(BodyKind::Form, body).is_err(), "{body:?}");
        }
        for body in [
            "",
            "[]",
            "\"a\"",
            "{",
            "{} {}",
            r#"{"a":1.5}"#,
            r#"{"$bytes":"AA"}"#,
        ] {
            assert!(read_json(body).is_err(), "{body}");
        }
        assert_eq!(read("").unwrap().get("a"), None);
        assert_eq!(read_json("{}").unwrap().get("a"), None);
    }

    #[test]
    fn names_values_and_their_number_are_bounded() {
        let long = "n".repeat(MAX_NAME);
        assert!(read(&format!("{long}=1")).is_ok());
        assert!(read(&format!("{long}n=1")).is_err());
        assert!(read_json(&format!(r#"{{"{long}n":1}}"#)).is_err());
        let long = "v".repeat(MAX_VALUE);
        assert!(read(&format!("a={long}")).is_ok());
        assert!(read(&format!("a={long}v")).is_err());
        assert!(read_json(&format!(r#"{{"a":"{long}v"}}"#)).is_err());
        let many = |n: usize| (0..n).map(|i| format!("p{i}=")).collect::<Vec<_>>();
        assert!(read(&many(MAX_PARAMS).join("&")).is_ok());
        assert!(read(&many(MAX_PARAMS + 1).join("&")).is_err());
        let many = |n: usize| {
            let all: Vec<_> = (0..n).map(|i| format!("\"p{i}\":1")).collect();
            format!("{{{}}}", all.join(","))
        };
        assert!(read_json(&many(MAX_PARAMS)).is_ok());
        assert!(read_json(&many(MAX_PARAMS + 1)).is_err());
    }

    #[test]
    fn a_request_is_read_whole() {
        let request = asked(&[
            ("scope", "atproto blob:image/* atproto"),
            ("state", "x \u{e9}\r\n"),
            ("response_mode", "fragment"),
            ("dpop_jkt", CHALLENGE),
            ("login_hint", "Alice.Example.COM"),
            ("prompt", "none"),
            ("max_age", "soon"),
            ("display", "hologram"),
            ("anything", "else"),
        ])
        .unwrap();
        assert_eq!(
            request,
            AuthorizationRequest {
                redirect_uri: "https://app.example.org/cb".into(),
                scope: "atproto blob:image/*".into(),
                state: Some("x \u{e9}\r\n".into()),
                response_mode: ResponseMode::Fragment,
                code_challenge: CHALLENGE.into(),
                dpop_jkt: Some(CHALLENGE.into()),
                login_hint: Some("alice.example.com".into()),
                prompt: Some(Prompt::None),
            }
        );
        let request = asked(&[]).unwrap();
        assert_eq!(request.response_mode, ResponseMode::Query);
        assert_eq!((request.state, request.prompt), (None, None));
    }

    #[test]
    fn what_would_change_a_request_is_refused_and_not_passed_over() {
        for name in [
            "request",
            "request_uri",
            "claims",
            "id_token_hint",
            "nonce",
            "authorization_details",
        ] {
            let error = asked(&[(name, "x")]).unwrap_err();
            assert_eq!(error.code, "invalid_request");
            assert_eq!(
                error.description,
                format!("Unsupported \"{name}\" parameter")
            );
            assert!(asked(&[(name, "")]).is_ok(), "{name} left empty");
        }
        // The two that JSON may give as something other than text.
        let good = format!(
            r#""response_type":"code","code_challenge":"{CHALLENGE}",
               "code_challenge_method":"S256","scope":"atproto",
               "redirect_uri":"https://app.example.org/cb""#
        );
        let json = |more: &str| {
            let params = read_json(&format!("{{{good}{more}}}")).unwrap();
            AuthorizationRequest::read(&params)
        };
        assert!(json("").is_ok());
        assert!(json(r#","max_age":60,"other":[1,{}]"#).is_ok());
        for more in [
            r#","claims":{}"#,
            r#","authorization_details":[]"#,
            r#","state":5"#,
            r#","login_hint":{"a":1}"#,
        ] {
            assert_eq!(json(more).unwrap_err().code, "invalid_request", "{more}");
        }
    }

    #[test]
    fn each_fault_has_the_code_the_reference_gives_it() {
        assert_eq!(code(&[("response_type", "")]), "invalid_request");
        assert_eq!(
            code(&[("response_type", "token")]),
            "unsupported_response_type"
        );
        assert_eq!(code(&[("response_mode", "form_post")]), "invalid_request");
        for changes in [
            &[("redirect_uri", "")][..],
            &[("code_challenge", "")],
            &[("code_challenge", ""), ("code_challenge_method", "")],
            &[("code_challenge_method", "")],
            &[("code_challenge_method", "plain")],
            &[("code_challenge", "abc")],
            // The last character has bits that stand for nothing.
            &[(
                "code_challenge",
                "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cN",
            )],
            &[("dpop_jkt", "abc")],
            &[("prompt", "login consent")],
            &[("login_hint", "a@b.test")],
            &[("login_hint", "alice")],
            &[("scope", "atproto  x")],
            &[("scope", "atproto \"x\"")],
            &[("scope", " atproto")],
            &[("scope", "atproto\tx")],
        ] {
            assert_eq!(code(changes), "invalid_request", "{changes:?}");
        }
        for scope in ["", "x", "atproto:x", "atproto openid"] {
            assert_eq!(code(&[("scope", scope)]), "invalid_scope", "{scope}");
        }
    }

    #[test]
    fn state_and_scopes_are_bounded() {
        let state = "s".repeat(MAX_STATE);
        assert!(asked(&[("state", &state)]).is_ok());
        assert!(asked(&[("state", &format!("{state}s"))]).is_err());
        let scopes = |n: usize| {
            let mut all = String::from("atproto");
            for i in 1..n {
                all.push_str(&format!(" s{i}"));
            }
            all
        };
        assert!(asked(&[("scope", &scopes(MAX_LIST_SCOPES))]).is_ok());
        assert!(asked(&[("scope", &scopes(MAX_LIST_SCOPES + 1))]).is_err());
    }

    #[test]
    fn a_hint_may_be_a_did() {
        for hint in [
            "did:plc:abqp36iodrdpajuied3h3spq",
            "did:web:example.com",
            "did:web:Owner.Example.com",
        ] {
            let request = asked(&[("login_hint", hint)]).unwrap();
            assert_eq!(request.login_hint.as_deref(), Some(hint));
        }
    }

    #[test]
    fn a_description_quotes_little_and_only_plain_characters() {
        let hostile = format!("\"\\\r\n\u{202e}{}", "x".repeat(5000));
        let error = asked(&[("login_hint", &hostile)]).unwrap_err();
        assert!(error.description.len() < 300);
        assert!(error.description.bytes().all(|b| matches!(b, b' '..=b'~')));
        assert!(error.description.contains("\"?????xxx"));
        assert!(error.description.contains("...\""));
        assert_eq!(
            error.to_string(),
            format!("invalid_request: {}", error.description)
        );
    }

    #[test]
    fn pkce_takes_the_verifier_the_challenge_was_made_from_and_no_other() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert!(pkce_matches(verifier, CHALLENGE));
        assert!(!pkce_matches(verifier, verifier), "the plain method");
        assert!(!pkce_matches(&verifier.replace('d', "e"), CHALLENGE));
        assert!(!pkce_matches(verifier, ""));
        // Right by its hash, wrong by its form.
        let hashed = |v: &str| base64url(&sha256(v.as_bytes()));
        for (verifier, good) in [
            ("a".repeat(42), false),
            ("a".repeat(43), true),
            ("-._~".repeat(32), true),
            ("a".repeat(129), false),
            (format!("{}+", "a".repeat(43)), false),
            ("\u{e9}".repeat(43), false),
        ] {
            assert_eq!(
                pkce_matches(&verifier, &hashed(&verifier)),
                good,
                "{verifier}"
            );
        }
    }
}
