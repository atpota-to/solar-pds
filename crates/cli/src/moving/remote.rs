//! Another PDS, asked as a client: the requests both ways of moving make, what
//! came of them, and what an answer in JSON holds.

use solarpds_drisl::{Key, Map, Value, from_json, to_json};
use solarpds_repo::SigningKey;
use solarpds_space::credential_headers;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{Read, Seek};
use std::time::{Duration, Instant};

/// The largest repo taken in or sent out, and the largest blob.
pub(super) const MAX_TRANSFER: usize = if (usize::MAX as u64) < (4 << 30) {
    // A 32-bit system can count to one byte short of it.
    usize::MAX
} else {
    4 << 30
};
/// The largest JSON answer read from another server.
const MAX_JSON: usize = 4 * 1024 * 1024;

/// How long another server may take over what it was sent before it says
/// anything: it writes a whole repo to its disk in that time. No small answer may take
/// longer than this from the question to its last byte.
const TAKING_IN: Duration = Duration::from_secs(300);

/// How long it may take over each [`PACE`](solarpds_fetch::PACE) of a large answer. What
/// reads that writes it to a disk of its own meanwhile.
const COMING_IN: Duration = Duration::from_secs(120);

/// The most of an answer that is read where hardly more than its status is wanted.
const MOST_SAID: usize = 64 * 1024;

/// How long one run waits in all because a server says that it is asked too much.
const MOST_WAITED: u64 = 60 * 60;

/// Another PDS, asked as a client.
pub(super) struct Remote {
    /// Its address, with no slash at the end.
    pub(super) base: String,
    /// The session there, once there is one.
    session: RefCell<Option<Session>>,
    /// For how many seconds it has been waited for because it was asked too much.
    waited: Cell<u64>,
}

/// A session at another server, with what it takes to begin it again: many
/// pictures can take longer than one lasts. It is held in memory alone, and
/// nothing of it is ever shown.
struct Session {
    /// Who signed in.
    identifier: String,
    /// With which password.
    password: String,
    /// The access token.
    access: String,
    /// Whether it was begun again, and nothing has been had with it since. Then it
    /// is no use to begin it once more.
    again: bool,
}

/// Why another server did not do what it was asked.
#[derive(Debug)]
pub(super) struct Failed {
    /// The status it answered with, or `None` if there was no answer that could
    /// be read.
    pub(super) status: Option<u16>,
    /// The error's name in the answer, if it had one.
    pub(super) error: Option<String>,
    /// All of it in words, made safe to show.
    pub(super) words: String,
    /// In how many seconds it may be asked again, where it was asked too much and says so.
    wait: Option<u64>,
}

impl Failed {
    /// There was no answer that could be read.
    pub(super) fn unanswered(words: String) -> Failed {
        Failed {
            status: None,
            error: None,
            words,
            wait: None,
        }
    }

    /// There was an answer that says yes, and not what it has to.
    pub(super) fn odd(words: String) -> Failed {
        Failed {
            status: Some(200),
            ..Failed::unanswered(words)
        }
    }

    /// Whether the server was asked too much. That says nothing of what it was asked for.
    pub(super) fn is_too_much(&self) -> bool {
        self.status == Some(429)
    }

    /// Whether the answer's error has this name.
    pub(super) fn is(&self, name: &str) -> bool {
        self.error.as_deref() == Some(name)
    }

    /// Whether the answer says that the session it was asked with is no good any
    /// more, or may do.
    fn is_expired(&self) -> bool {
        self.status == Some(401) || (self.status == Some(400) && self.is("ExpiredToken"))
    }

    /// Whether that server is there and says no. Of a sign-in that is so if it does not
    /// know the account, or not with that password.
    pub(super) fn is_refusal(&self) -> bool {
        matches!(self.status, Some(400..=499)) && self.error.is_some() && !self.no_such_method()
    }

    /// Whether the server may say something else in a moment: it is busy, or ill.
    pub(super) fn may_pass(&self) -> bool {
        matches!(self.status, Some(408 | 429 | 500..=599)) && !self.no_such_method()
    }

    /// Whether the answer says that the server has no method of this name, as
    /// one from before it was thought of has not. A server that is ill, or slow,
    /// or refuses this request alone does not say so.
    pub(super) fn no_such_method(&self) -> bool {
        match self.status {
            Some(501) => true,
            // Of an account or a space that is not there, only a server that
            // has the method speaks.
            Some(404) => !["AccountNotFound", "RepoNotFound", "SpaceNotFound"]
                .iter()
                .any(|name| self.is(name)),
            Some(400..=499) => {
                self.is("MethodNotImplemented")
                    || self.is("XRPCNotSupported")
                    // The reference passes a method it does not know on to its
                    // AppView, and says this if it was given none.
                    || (self.is("InvalidRequest")
                        && self.words.contains("No service configured for "))
            }
            _ => false,
        }
    }
}

impl From<Failed> for String {
    fn from(failed: Failed) -> String {
        failed.words
    }
}

/// Percent-encodes a query value: anything but the unreserved characters.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~:".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A value as JSON.
pub(super) fn json(value: &Value) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    if !value.encode(&mut bytes) {
        return Err("a value could not be written".into());
    }
    let mut out = Vec::new();
    to_json(&bytes, &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A map value from fixed keys.
pub(super) fn object(entries: Vec<(&str, Value)>) -> Value {
    let entries = entries
        .into_iter()
        .map(|(k, v)| (Key(k.to_owned()), v))
        .collect();
    Value::Map(Map::from_entries(entries).unwrap_or_default())
}

/// The text a map has by a name, if it has any.
pub(super) fn text_of<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    match value.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

impl Remote {
    /// The server at an address, with no session yet.
    pub(super) fn new(base: &str) -> Remote {
        Remote {
            base: base.trim_end_matches('/').to_owned(),
            session: RefCell::new(None),
            waited: Cell::new(0),
        }
    }

    /// Where a method is, with its parameters.
    fn url(&self, nsid: &str, query: &[(&str, &str)]) -> String {
        let mut url = format!("{}/xrpc/{nsid}", self.base);
        for (i, (name, value)) in query.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(name);
            url.push('=');
            url.push_str(&encode(value));
        }
        url
    }

    /// Asks, and again for as long as the server says that it is asked too much and when it
    /// may be asked again, an hour in all.
    fn patiently<T>(&self, ask: &mut dyn FnMut() -> Result<T, Failed>) -> Result<T, Failed> {
        loop {
            let mut why = match ask() {
                Err(why) => why,
                answer => return answer,
            };
            let Some(wait) = why.wait else {
                return Err(why);
            };
            let waited = self.waited.get().saturating_add(wait);
            if waited > MOST_WAITED {
                why.words.push_str(&format!(
                    ". It says to ask again in {wait} seconds, which is longer than this waits: \
                     run this same command again then"
                ));
                return Err(why);
            }
            self.waited.set(waited);
            println!(
                "{}: it is asked again in {wait} seconds, as it says",
                why.words
            );
            std::thread::sleep(Duration::from_secs(wait));
        }
    }

    /// Asks with the header of the session, if there is one, and once more if that
    /// has expired and can be begun again.
    fn with_session<T>(
        &self,
        ask: &mut dyn FnMut(Option<&str>) -> Result<T, Failed>,
    ) -> Result<T, Failed> {
        let auth = || {
            let session = self.session.borrow();
            session.as_ref().map(|one| format!("Bearer {}", one.access))
        };
        let first = auth();
        let mut answer = self.patiently(&mut || ask(first.as_deref()));
        if let (Some(_), Err(why)) = (&first, &answer)
            && why.is_expired()
            && self.begin_again()
        {
            answer = self.patiently(&mut || ask(auth().as_deref()));
        }
        if let (Ok(_), Some(session)) = (&answer, self.session.borrow_mut().as_mut()) {
            session.again = false;
        }
        answer
    }

    /// Begins the session again as it was begun; says whether there is a new one.
    fn begin_again(&self) -> bool {
        let with = match &mut *self.session.borrow_mut() {
            Some(session) if !session.again => {
                session.again = true;
                (session.identifier.clone(), session.password.clone())
            }
            _ => return false,
        };
        let Ok((_, access)) = self.session_for(&with.0, &with.1) else {
            return false;
        };
        if let Some(session) = self.session.borrow_mut().as_mut() {
            session.access = access;
        }
        true
    }

    /// Asks for a session; gives the answer, and the access token that is in it.
    fn session_for(&self, identifier: &str, password: &str) -> Result<(Value, String), Failed> {
        let nsid = "com.atproto.server.createSession";
        let with = json(&object(vec![
            ("identifier", Value::Text(identifier.to_owned())),
            ("password", Value::Text(password.to_owned())),
        ]))
        .map_err(Failed::unanswered)?;
        let with = Some(("application/json", &with[..]));
        let session = self.patiently(&mut || self.ask("POST", nsid, &[], with, None))?;
        let access = text_of(&session, "accessJwt")
            .ok_or_else(|| Failed::odd("the session has no access token".into()))?
            .to_owned();
        Ok((session, access))
    }

    /// What the server said when it refused, made safe to show. `after` is its
    /// `Retry-After`.
    fn refused(&self, nsid: &str, status: u16, after: Option<&str>, body: &[u8]) -> Failed {
        let said = from_json(body).ok();
        let shown = |text: &str| solarpds_fetch::printable(text.as_bytes(), 300);
        let error = said.as_ref().and_then(|v| text_of(v, "error")).map(shown);
        let message = said.as_ref().and_then(|v| text_of(v, "message")).map(shown);
        let words = match (&error, message) {
            (Some(e), Some(m)) => format!("{} refused {nsid}: {status} {e}: {m}", self.base),
            (Some(e), None) => format!("{} refused {nsid}: {status} {e}", self.base),
            _ => {
                let text = solarpds_fetch::printable(body, 200);
                format!("{} refused {nsid}: {status} {text}", self.base)
            }
        };
        let wait = after.filter(|_| status == 429);
        Failed {
            status: Some(status),
            error,
            words,
            wait: wait.and_then(|wait| Some(wait.trim().parse::<u64>().ok()?.max(1))),
        }
    }

    /// Makes one request with a small body, or none, and gives the answer's
    /// JSON: null if it has none. With `auth` for its authorization, if with any.
    fn ask(
        &self,
        method: &str,
        nsid: &str,
        query: &[(&str, &str)],
        body: Option<(&str, &[u8])>,
        auth: Option<&str>,
    ) -> Result<Value, Failed> {
        let auth: Vec<(&str, &str)> = auth.iter().map(|a| ("authorization", *a)).collect();
        self.ask_with(method, nsid, query, body, auth)
    }

    /// The same, with all the headers that say who asks.
    fn ask_with<'h>(
        &self,
        method: &str,
        nsid: &str,
        query: &[(&str, &str)],
        body: Option<(&'h str, &[u8])>,
        mut headers: Vec<(&'h str, &'h str)>,
    ) -> Result<Value, Failed> {
        if let Some((kind, _)) = body {
            headers.push(("content-type", kind));
        }
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_JSON,
            deadline: Instant::now().checked_add(TAKING_IN),
            ..solarpds_fetch::Limits::default()
        };
        let answer = solarpds_fetch::request(
            method,
            &self.url(nsid, query),
            &headers,
            body.map_or(&[][..], |(_, b)| b),
            &limits,
        )
        .map_err(|e| Failed::unanswered(format!("asking {} for {nsid}: {e}", self.base)))?;
        if answer.status != 200 {
            let after = answer.header("retry-after");
            return Err(self.refused(nsid, answer.status, after, &answer.body));
        }
        self.read(nsid, &answer.body)
    }

    /// The JSON of an answer: null if there is none.
    fn read(&self, nsid: &str, body: &[u8]) -> Result<Value, Failed> {
        if body.is_empty() {
            return Ok(Value::Null);
        }
        from_json(body).map_err(|e| {
            Failed::unanswered(format!(
                "{} answered {nsid} with JSON that could not be read: {e}",
                self.base
            ))
        })
    }

    /// Asks a query.
    pub(super) fn get(&self, nsid: &str, query: &[(&str, &str)]) -> Result<Value, Failed> {
        self.with_session(&mut |auth| self.ask("GET", nsid, query, None, auth))
    }

    /// Asks a query, up to three times if the answer may be another in a moment. For what
    /// is not asked again by the next run.
    pub(super) fn get_with_patience(
        &self,
        nsid: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, Failed> {
        Remote::with_patience(&mut || self.get(nsid, query))
    }

    /// The same with whatever asks.
    pub(super) fn with_patience(
        ask: &mut dyn FnMut() -> Result<Value, Failed>,
    ) -> Result<Value, Failed> {
        let mut waits = [1, 2].into_iter();
        loop {
            let why = match ask() {
                Err(why) if why.may_pass() => why,
                answer => return answer,
            };
            let Some(wait) = waits.next() else {
                return Err(why);
            };
            std::thread::sleep(Duration::from_secs(wait));
        }
    }

    /// The same with a credential for a space, and not with the session. `key` is the
    /// one that it is made out to.
    pub(super) fn get_in_space(
        &self,
        nsid: &str,
        query: &[(&str, &str)],
        (credential, key): (&str, &SigningKey),
        audience: &str,
    ) -> Result<Value, Failed> {
        let auth = format!("Atproto-Space-Credential {credential}");
        let shown = credential_headers(key, &auth, audience);
        let mut headers = vec![("authorization", auth.as_str())];
        headers.extend(shown.iter().map(|(name, value)| (*name, value.as_str())));
        self.patiently(&mut || self.ask_with("GET", nsid, query, None, headers.clone()))
    }

    /// A procedure that takes no input, sent with no body.
    pub(super) fn post_empty(&self, nsid: &str) -> Result<Value, Failed> {
        self.with_session(&mut |auth| self.ask("POST", nsid, &[], None, auth))
    }

    /// A procedure with its input in JSON.
    pub(super) fn post(&self, nsid: &str, body: &Value) -> Result<Value, Failed> {
        let bytes = json(body).map_err(Failed::unanswered)?;
        let body = Some(("application/json", &bytes[..]));
        self.with_session(&mut |auth| self.ask("POST", nsid, &[], body, auth))
    }

    /// The same with a token that is for this alone, and not with the session.
    pub(super) fn post_with(&self, nsid: &str, body: &Value, token: &str) -> Result<Value, Failed> {
        let bytes = json(body).map_err(Failed::unanswered)?;
        let body = Some(("application/json", &bytes[..]));
        let auth = format!("Bearer {token}");
        self.patiently(&mut || self.ask("POST", nsid, &[], body, Some(&auth)))
    }

    /// Opens a GET whose answer is large, to be read as it comes.
    pub(super) fn open(
        &self,
        nsid: &str,
        query: &[(&str, &str)],
    ) -> Result<solarpds_fetch::Opened, Failed> {
        self.with_session(&mut |auth| self.open_with(nsid, query, auth))
    }

    /// The same, with this for its authorization.
    fn open_with(
        &self,
        nsid: &str,
        query: &[(&str, &str)],
        auth: Option<&str>,
    ) -> Result<solarpds_fetch::Opened, Failed> {
        let headers: Vec<(&str, &str)> = auth.iter().map(|a| ("authorization", *a)).collect();
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_TRANSFER,
            io: COMING_IN,
            paced: true,
            ..solarpds_fetch::Limits::default()
        };
        let mut opened =
            solarpds_fetch::open("GET", &self.url(nsid, query), &headers, None, &limits)
                .map_err(|e| Failed::unanswered(format!("asking {} for {nsid}: {e}", self.base)))?;
        if opened.status != 200 {
            return Err(self.why_not(nsid, &mut opened));
        }
        Ok(opened)
    }

    /// Reads why it was refused, as far as that comes.
    fn why_not(&self, nsid: &str, opened: &mut solarpds_fetch::Opened) -> Failed {
        let mut body = Vec::new();
        let _ = (&mut opened.body)
            .take(MOST_SAID as u64)
            .read_to_end(&mut body);
        self.refused(nsid, opened.status, opened.header("retry-after"), &body)
    }

    /// Sends a large body from a file, from its beginning, as it is read.
    pub(super) fn send_file(
        &self,
        nsid: &str,
        kind: &str,
        file: &mut File,
        length: u64,
    ) -> Result<Value, Failed> {
        self.with_session(&mut |auth| {
            file.rewind()
                .map_err(|e| Failed::unanswered(format!("reading what {nsid} sends: {e}")))?;
            self.send_with(nsid, kind, file, length, auth)
        })
    }

    /// The same from where the file is at, with this for its authorization.
    fn send_with(
        &self,
        nsid: &str,
        kind: &str,
        file: &mut File,
        length: u64,
        auth: Option<&str>,
    ) -> Result<Value, Failed> {
        let mut headers: Vec<(&str, &str)> = vec![("content-type", kind)];
        if let Some(auth) = auth {
            headers.push(("authorization", auth));
        }
        // The other server may work for long before it answers. Once it does, all there is to
        // come is a few words.
        let limits = solarpds_fetch::Limits {
            max_answer: MOST_SAID,
            io: TAKING_IN,
            paced: true,
            ..solarpds_fetch::Limits::default()
        };
        let mut opened = solarpds_fetch::open(
            "POST",
            &self.url(nsid, &[]),
            &headers,
            Some((file as &mut dyn Read, length)),
            &limits,
        )
        .map_err(|e| Failed::unanswered(format!("sending {nsid} to {}: {e}", self.base)))?;
        if opened.status != 200 {
            return Err(self.why_not(nsid, &mut opened));
        }
        let mut bytes = Vec::new();
        opened.body.read_to_end(&mut bytes).map_err(|e| {
            Failed::unanswered(format!("reading {}'s answer to {nsid}: {e}", self.base))
        })?;
        self.read(nsid, &bytes)
    }

    /// Signs in with a password, and keeps the session.
    pub(super) fn sign_in(&mut self, identifier: &str, password: &str) -> Result<Value, Failed> {
        let (session, access) = self.session_for(identifier, password)?;
        self.keep_session(identifier, password, access);
        Ok(session)
    }

    /// Keeps a session that this is the access token of, and that a password begins
    /// again.
    pub(super) fn keep_session(&mut self, identifier: &str, password: &str, access: String) {
        *self.session.get_mut() = Some(Session {
            identifier: identifier.to_owned(),
            password: password.to_owned(),
            access,
            again: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a server at this address says with a status and a body.
    fn said(status: u16, body: &str) -> Failed {
        Remote::new("https://pds.test/").refused(
            "com.atproto.space.listSpaces",
            status,
            None,
            body.as_bytes(),
        )
    }

    #[test]
    fn a_server_that_has_no_such_method_is_told_from_one_that_is_ill() {
        let none = [
            (501, r#"{"error":"MethodNotImplemented"}"#),
            (501, ""),
            (404, ""),
            (404, "<html>Not Found</html>"),
            (404, r#"{"error":"MethodNotImplemented"}"#),
            (400, r#"{"error":"MethodNotImplemented","message":"No."}"#),
            (400, r#"{"error":"XRPCNotSupported"}"#),
            (
                400,
                r#"{"error":"InvalidRequest","message":"No service configured for com.atproto.space.listSpaces"}"#,
            ),
        ];
        for (status, body) in none {
            assert!(said(status, body).no_such_method(), "{status} {body}");
        }
        let ill = [
            (500, r#"{"error":"MethodNotImplemented"}"#),
            (500, r#"{"error":"InternalServerError"}"#),
            (502, r#"{"error":"UpstreamFailure"}"#),
            (503, ""),
            (504, ""),
            (429, r#"{"error":"RateLimitExceeded"}"#),
            (
                400,
                r#"{"error":"InvalidToken","message":"Bad token scope"}"#,
            ),
            (400, r#"{"error":"InvalidRequest","message":"No."}"#),
            (401, r#"{"error":"AuthMissing"}"#),
            (403, ""),
            (404, r#"{"error":"RepoNotFound"}"#),
            (404, r#"{"error":"AccountNotFound"}"#),
            (302, ""),
        ];
        for (status, body) in ill {
            assert!(!said(status, body).no_such_method(), "{status} {body}");
        }
        assert!(!Failed::unanswered("timed out".into()).no_such_method());
    }
}
