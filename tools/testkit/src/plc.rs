//! A PLC directory for tests, which judges what it is sent as the reference directory
//! does.
//!
//! [`Ledger`] keeps the operations and does the judging. [`Directory`] is one on this
//! machine that answers over HTTP. A test that has a server of its own, to be late or to
//! lose an answer, gives what it is asked to [`Ledger::answer`].
//!
//! The rules are those of `@did-plc/server` 0.0.1 as it is installed in
//! `tests/oracles`, with the older `@did-plc/lib` that it brings along, and so are the
//! statuses and the words:
//!
//! - an operation has the shape of one, and each of its keys is a P-256 or K-256
//!   `did:key`, of which one to five are rotation keys;
//! - the first is signed by a rotation key of its own, follows nothing, and has the hash
//!   that is in the DID;
//! - each later one follows an operation that stands and is no tombstone, and is signed
//!   by a rotation key of that one;
//! - if others follow that one already, it undoes them. Then it is signed by a key that
//!   ranks above the one that signed the first of them, which came no more than 72 hours
//!   before.
//!
//! Undone operations are no longer in `/log`, and are never judged by again. They stay in
//! `/log/audit`. In this it is as the directory with its real database, and not as the
//! one in memory that the reference's own tests use: that one judges by them as well.
//!
//! An operation that the directory has is refused for one of those reasons and not for
//! being there: it would undo itself, which takes a higher key than the one it has.
//!
//! What is not as there: the words for a body that is not JSON, and for a key that says
//! it is one of the two kinds and is not; the keys in a DID document, which are written as
//! is usual today; `/export`; and a signature with a `=` at its end, which that directory
//! takes and `@did-plc/lib` 1.0.0 refuses, as it is refused here. That library is newer
//! than what the directory brings along. It also writes "occurred" where the directory has
//! "occured", and gives no more than the DID in place of its longer hash. The directory at
//! `plc.directory` may be newer still, and take more rotation keys: see
//! [`Ledger::most_keys`].
//!
//! `tools/compare-plc.sh` puts some two thousand requests to both and holds that they
//! answer the same.

use solarpds_drisl::{Cid, Value, from_plain_json, sha256, to_json};
use solarpds_repo::plc::{self, PlcError, State};
use solarpds_repo::{PublicKey, token::from_base64url};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long after an operation came it can be undone, in milliseconds.
pub const WINDOW_MS: u64 = 72 * 60 * 60 * 1000;

/// The largest body that is read, in bytes.
const MAX_BODY: usize = 100 * 1024;

/// One operation that was taken.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    /// Whose it is.
    pub did: String,
    /// The operation.
    pub op: Value,
    /// Its CID.
    pub cid: Cid,
    /// Whether another has undone it.
    pub nullified: bool,
    /// When it came, in milliseconds since 1970.
    pub came_ms: u64,
}

impl Taken {
    /// What it says the DID is. `None` if it ends it.
    fn state(&self) -> Option<State> {
        match shape(&self.op) {
            Some(Shape::Operation(state, _)) => Some(state),
            Some(Shape::Tombstone(_)) => None,
            // One from the first days, which is always the first of its DID.
            None => plc::check_log(&self.did, std::slice::from_ref(&self.op)).unwrap(),
        }
    }
}

/// Why an operation was not taken: the status and the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The status.
    pub status: u16,
    /// What is said with it.
    pub message: String,
}

impl Refusal {
    fn new(message: impl Into<String>) -> Refusal {
        Refusal {
            status: 400,
            message: message.into(),
        }
    }

    fn misordered() -> Refusal {
        Refusal::new("Operations not correctly ordered")
    }

    fn signature(said: &str) -> Refusal {
        Refusal::new(format!("Invalid signature on op: {said}"))
    }

    fn improper(why: &str) -> Refusal {
        // The reference puts the operation into its words as JavaScript does an object.
        Refusal::new(format!(
            "Improperly formatted operation, {why}: [object Object]"
        ))
    }

    /// What the reference says to whatever it has no words for.
    fn internal() -> Refusal {
        Refusal {
            status: 500,
            message: "Internal Server Error".into(),
        }
    }
}

/// What is answered to one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The status.
    pub status: u16,
    /// The content type.
    pub kind: &'static str,
    /// The body.
    pub body: Vec<u8>,
}

impl Answer {
    /// An answer in JSON.
    pub fn json(status: u16, body: impl Into<Vec<u8>>) -> Answer {
        Answer {
            status,
            kind: "application/json; charset=utf-8",
            body: body.into(),
        }
    }

    /// What is answered to an operation that was taken.
    pub fn ok() -> Answer {
        Answer {
            status: 200,
            kind: "text/plain; charset=utf-8",
            body: b"OK".to_vec(),
        }
    }

    /// What a proxy in front of the directory says when it has waited for long enough. The
    /// directory may still do what it was asked.
    pub fn timeout() -> Answer {
        Answer {
            status: 504,
            kind: "text/html",
            body: b"<h1>504 Gateway Time-out</h1>".to_vec(),
        }
    }

    /// A refusal, in the words that the directory puts around its message.
    pub fn refusal(status: u16, message: &str) -> Answer {
        let body = serde_json::json!({ "message": message });
        Answer::json(status, body.to_string())
    }
}

impl Answer {
    /// Sends it, as the last of a connection. Whoever asked may be gone by now.
    pub fn send(&self, stream: &mut TcpStream) {
        self.send_with("", stream);
    }

    /// The same with these headers besides, each with its end of line.
    fn send_with(&self, more: &str, stream: &mut TcpStream) {
        let (status, kind, length) = (self.status, self.kind, self.body.len());
        let _ = write!(
            stream,
            "HTTP/1.1 {status} So\r\ncontent-type: {kind}\r\ncontent-length: {length}\r\n\
             {more}connection: close\r\n\r\n"
        );
        let _ = stream.write_all(&self.body);
    }
}

impl From<Refusal> for Answer {
    fn from(refusal: Refusal) -> Answer {
        Answer::refusal(refusal.status, &refusal.message)
    }
}

/// Everything that a directory has taken.
#[derive(Debug, Clone)]
pub struct Ledger {
    /// The operations of every DID, in the order they came.
    taken: Vec<Taken>,
    /// How far its clock is ahead of the real one.
    ahead: Duration,
    /// How many rotation keys an operation may have. Five, as in the reference that is
    /// installed. A test of what another directory would take can say more.
    pub most_keys: usize,
}

impl Default for Ledger {
    fn default() -> Ledger {
        Ledger {
            taken: Vec::new(),
            ahead: Duration::ZERO,
            most_keys: 5,
        }
    }
}

impl Ledger {
    /// The time by its clock, in milliseconds since 1970.
    pub fn now_ms(&self) -> u64 {
        let real = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        u64::try_from((real + self.ahead).as_millis()).unwrap()
    }

    /// Lets this much time go by at once: what came before is so much older to all that
    /// comes from here on.
    pub fn go_on(&mut self, by: Duration) {
        self.ahead += by;
    }

    /// Takes an operation as one that comes now, or says why not.
    pub fn take(&mut self, did: &str, op: &Value) -> Result<(), Refusal> {
        self.take_at(did, op, self.now_ms())
    }

    /// The same for one that has to be good. If it is not, the test ends here, or wherever
    /// it next looks at the directory if this is in a thread of its own: whoever holds the
    /// lock on this holds it still, and so nobody gets it any more.
    pub fn take_good(&mut self, did: &str, op: &Value) {
        if let Err(why) = self.take(did, op) {
            panic!("{did}: {}: {}", why.status, why.message);
        }
    }

    /// Takes an operation as one that came at this time, in milliseconds since 1970. No
    /// operation of a DID comes before one that is there: the directory's own order is
    /// that of the times.
    pub fn take_at(&mut self, did: &str, op: &Value, came_ms: u64) -> Result<(), Refusal> {
        let said = String::from_utf8(json(op)).unwrap();
        self.take_as_said(did, op, &said, came_ms)
    }

    /// The same for one that was sent in these words.
    fn take_as_said(
        &mut self,
        did: &str,
        op: &Value,
        said: &str,
        came_ms: u64,
    ) -> Result<(), Refusal> {
        let undone = self.judge(did, op, said, came_ms)?;
        if let Some(last) = self.audit(did).last() {
            assert!(last.came_ms <= came_ms, "one that is there came later");
        }
        for old in &mut self.taken {
            old.nullified |= old.did == did && undone.contains(&old.cid);
        }
        self.taken.push(Taken {
            did: did.to_owned(),
            op: op.clone(),
            cid: plc::cid(op).unwrap(),
            nullified: false,
            came_ms,
        });
        Ok(())
    }

    /// Has a DID begin with an operation in the form that there was before
    /// `plc_operation`, `create`. The directory has some from its first days and takes
    /// none any more, so this one has been there for a year.
    pub fn begin_as_in_the_first_days(&mut self, did: &str, op: &Value) {
        plc::check_log(did, std::slice::from_ref(op)).unwrap();
        assert!(self.audit(did).next().is_none(), "{did} is there already");
        self.taken.push(Taken {
            did: did.to_owned(),
            op: op.clone(),
            cid: plc::cid(op).unwrap(),
            nullified: false,
            came_ms: self.now_ms() - 365 * 24 * 60 * 60 * 1000,
        });
    }

    /// Whether an operation is to be taken, and which it undoes. In the order in which the
    /// reference looks, since what it finds first is what it says.
    fn judge(&self, did: &str, op: &Value, said: &str, came_ms: u64) -> Result<Vec<Cid>, Refusal> {
        let shape =
            shape(op).ok_or_else(|| Refusal::new(format!("Not a valid operation: {said}")))?;
        if let Shape::Operation(state, _) = &shape {
            self.check_keys(state)?;
        }
        let standing: Vec<&Taken> = self.standing(did).collect();
        if standing.is_empty() {
            check_first(did, op, &shape, said)?;
            return Ok(Vec::new());
        }

        let prev = match &shape {
            Shape::Operation(_, prev) => prev.unwrap_or_default(),
            Shape::Tombstone(prev) => prev,
        };
        // CIDs are compared, and not how they are written. What is none at all the reference
        // trips over.
        let prev = match op {
            Value::Map(op) if !prev.is_empty() => plc::prev_of(op),
            _ => Ok(None),
        };
        let prev = prev.map_err(|_| Refusal::internal())?;
        let followed = standing.iter().position(|there| Some(there.cid) == prev);
        let followed = followed.ok_or_else(Refusal::misordered)?;
        let (before, undone) = standing.split_at(followed + 1);
        let Some(state) = before.last().and_then(|there| there.state()) else {
            return Err(Refusal::misordered());
        };
        let keys = state.rotation_keys;
        let Some(first) = undone.first() else {
            signer(&keys, op, said)?;
            return Ok(Vec::new());
        };
        let disputed = signer(&keys, &first.op, said)?;
        let rank = keys.iter().position(|key| *key == disputed).unwrap();
        signer(&keys[..rank], op, said)?;
        let lapsed = came_ms.saturating_sub(first.came_ms);
        if lapsed > WINDOW_MS {
            return Err(Refusal::new(format!(
                "Recovery operation occured outside of the allowed 72 hr recovery window. Time \
                 lapsed: {lapsed}"
            )));
        }
        Ok(undone.iter().map(|there| there.cid).collect())
    }

    /// Checks the keys that an operation names.
    fn check_keys(&self, state: &State) -> Result<(), Refusal> {
        let methods = state.verification_methods.iter().map(|(_, key)| key);
        for key in methods.chain(&state.rotation_keys) {
            if PublicKey::from_did_key(key).is_err() {
                let why = match key.starts_with("did:key:z") {
                    true => "Unsupported key type".to_owned(),
                    false => format!("Incorrect prefix for did:key: {key}"),
                };
                return Err(Refusal::new(format!(
                    "Unsupported key type {key}: Error: {why}"
                )));
            }
        }
        match state.rotation_keys.len() {
            0 => Err(Refusal::improper("need at least one rotation key")),
            n if n > self.most_keys => Err(Refusal::improper("too many rotation keys")),
            _ => Ok(()),
        }
    }

    /// The operations of a DID that stand.
    fn standing(&self, did: &str) -> impl Iterator<Item = &Taken> {
        self.audit(did).filter(|there| !there.nullified)
    }

    /// The operations of a DID that stand, as `/log` gives them.
    pub fn log(&self, did: &str) -> Vec<Value> {
        self.standing(did).map(|there| there.op.clone()).collect()
    }

    /// Every operation of a DID that was taken, the undone ones too, as `/log/audit` has
    /// them.
    pub fn audit(&self, did: &str) -> impl Iterator<Item = &Taken> {
        self.taken.iter().filter(move |there| there.did == did)
    }

    /// Every operation of every DID that was taken, in the order they came.
    pub fn all(&self) -> &[Taken] {
        &self.taken
    }

    /// What a DID is by the last operation that stands. `None` if it is not there or has
    /// been ended.
    pub fn state(&self, did: &str) -> Option<State> {
        let log = self.log(did);
        if log.is_empty() {
            return None;
        }
        plc::check_log(did, &log).unwrap()
    }

    /// Answers one request: `GET` of `/<did>`, `/<did>/data`, `/<did>/log`,
    /// `/<did>/log/audit` and `/<did>/log/last`, and `POST` of an operation to `/<did>`.
    pub fn answer(&mut self, method: &str, path: &str, body: &[u8]) -> Answer {
        let path = path.trim_start_matches('/').replace("%3A", ":");
        let (did, what) = path.split_once('/').unwrap_or((&path, ""));
        if method == "POST" && what.is_empty() {
            return self.sent(did, body);
        }
        if method != "GET" {
            return nothing_there();
        }
        let log = self.log(did);
        let Some(last) = log.last() else {
            return Answer::refusal(404, &format!("DID not registered: {did}"));
        };
        match what {
            "log" => Answer::json(200, json(&Value::Array(log))),
            "log/last" => Answer::json(200, json(last)),
            "log/audit" => Answer::json(200, self.audit_json(did)),
            "" | "data" => match self.state(did) {
                None => Answer::refusal(404, &format!("DID not available: {did}")),
                Some(state) if what == "data" => Answer::json(200, data(did, last, &state)),
                Some(state) => Answer {
                    status: 200,
                    kind: "application/did+ld+json; charset=utf-8",
                    body: json(&plc::document(did, &state)),
                },
            },
            _ => nothing_there(),
        }
    }

    /// What is answered to an operation.
    fn sent(&mut self, did: &str, body: &[u8]) -> Answer {
        if body.len() > MAX_BODY {
            return Answer::refusal(413, "request entity too large");
        }
        let (Ok(op), Ok(said)) = (from_plain_json(body), std::str::from_utf8(body)) else {
            return Answer::refusal(400, "the body is not JSON");
        };
        match self.take_as_said(did, &op, said, self.now_ms()) {
            Ok(()) => Answer::ok(),
            Err(refusal) => refusal.into(),
        }
    }

    fn audit_json(&self, did: &str) -> String {
        let all: Vec<serde_json::Value> = self
            .audit(did)
            .map(|taken| {
                let op: serde_json::Value = serde_json::from_slice(&json(&taken.op)).unwrap();
                serde_json::json!({
                    "did": did,
                    "operation": op,
                    "cid": taken.cid.to_string(),
                    "nullified": taken.nullified,
                    "createdAt": written(taken.came_ms),
                })
            })
            .collect();
        serde_json::Value::Array(all).to_string()
    }
}

/// An operation taken apart as far as the directory looks into it.
enum Shape<'a> {
    /// One that says what the DID is, and what it names as the one before.
    Operation(State, Option<&'a str>),
    /// The end of the DID.
    Tombstone(&'a str),
}

/// `None` if it has the shape of neither. The kind that some early DIDs began with is
/// not taken any more.
fn shape(op: &Value) -> Option<Shape<'_>> {
    let text = |name: &str| match op.get(name) {
        Some(Value::Text(text)) => Some(text.as_str()),
        _ => None,
    };
    text("sig")?;
    match text("type")? {
        "plc_operation" => {
            let prev = match op.get("prev") {
                Some(Value::Null) => None,
                _ => Some(text("prev")?),
            };
            Some(Shape::Operation(plc::state_of(op).ok()?, prev))
        }
        "plc_tombstone" => Some(Shape::Tombstone(text("prev")?)),
        _ => None,
    }
}

/// Checks the first operation of a DID.
fn check_first(did: &str, op: &Value, shape: &Shape<'_>, said: &str) -> Result<(), Refusal> {
    let Shape::Operation(state, prev) = shape else {
        return Err(Refusal::misordered());
    };
    signer(&state.rotation_keys, op, said)?;
    if did.len() < 32 {
        return Err(Refusal::new("Improperly formatted did: too short"));
    }
    let made = format!("did:plc:{}", base32(&sha256(&encoded(op))));
    if !made.starts_with(did) {
        return Err(Refusal::new(format!(
            "Hash of genesis operation does not match DID identifier: {made}"
        )));
    }
    if prev.is_some() {
        return Err(Refusal::improper("expected null prev on create"));
    }
    Ok(())
}

/// Which of these keys signed an operation. `said` is the one that is being judged.
fn signer(keys: &[String], op: &Value, said: &str) -> Result<String, Refusal> {
    if let Some(Value::Text(sig)) = op.get("sig")
        && from_base64url(sig).is_none()
    {
        // What cannot be read at all the reference trips over.
        return Err(match sig.ends_with('=') {
            true => Refusal::signature(said),
            false => Refusal::internal(),
        });
    }
    match plc::signed_by(keys, op) {
        Ok(key) => Ok(key.to_owned()),
        Err(PlcError::Signature) => Err(Refusal::signature(said)),
        Err(_) => Err(Refusal::internal()),
    }
}

/// What `/data` gives of a DID that is this by its last operation: the fields of that one
/// as they are, or of one of today that would say the same.
fn data(did: &str, last: &Value, state: &State) -> String {
    let op = match shape(last) {
        Some(_) => json(last),
        None => json(&state.operation(None)),
    };
    let op: serde_json::Value = serde_json::from_slice(&op).unwrap();
    serde_json::json!({
        "did": did,
        "verificationMethods": op["verificationMethods"],
        "rotationKeys": op["rotationKeys"],
        "alsoKnownAs": op["alsoKnownAs"],
        "services": op["services"],
    })
    .to_string()
}

fn nothing_there() -> Answer {
    Answer {
        status: 404,
        kind: "text/html; charset=utf-8",
        body: b"<pre>Cannot do that</pre>".to_vec(),
    }
}

fn encoded(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    assert!(value.encode(&mut bytes));
    bytes
}

/// A CID in base58, as hardly anybody writes one and as the directory reads it all the same.
pub fn in_base58(cid: &Cid) -> String {
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut digits: Vec<u32> = Vec::new();
    for byte in cid.as_bytes() {
        let mut carry = u32::from(*byte);
        for digit in &mut digits {
            carry += *digit << 8;
            *digit = carry % 58;
            carry /= 58;
        }
        while carry > 0 {
            digits.push(carry % 58);
            carry /= 58;
        }
    }
    let digits = digits.iter().rev();
    let digits = digits.map(|digit| char::from(ALPHABET[*digit as usize]));
    std::iter::once('z').chain(digits).collect()
}

/// A value as the JSON that goes over the wire.
pub fn json(value: &Value) -> Vec<u8> {
    let mut json = Vec::new();
    to_json(&encoded(value), &mut json).unwrap();
    json
}

/// Lowercase base32 with no padding.
fn base32(bytes: &[u8]) -> String {
    let bit = |at: usize| {
        let byte = bytes.get(at / 8).copied().unwrap_or(0);
        usize::from(byte >> (7 - at % 8) & 1)
    };
    (0..(bytes.len() * 8).div_ceil(5))
        .map(|letter| (0..5).fold(0, |all, at| all * 2 + bit(letter * 5 + at)))
        .map(|letter| char::from(b"abcdefghijklmnopqrstuvwxyz234567"[letter]))
        .collect()
}

/// A time as the directory writes it, such as `2026-12-25T18:30:00.000Z`.
fn written(ms: u64) -> String {
    let (days, rest) = (ms / 86_400_000, ms % 86_400_000);
    // Counted in years that begin in March, so that a leap day is the last of its year.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = era * 400 + year + u64::from(month <= 2);
    let (hour, minute) = (rest / 3_600_000, rest / 60_000 % 60);
    let (second, ms) = (rest / 1000 % 60, rest % 1000);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

/// The same time as a header has it, such as `Fri, 25 Dec 2026 18:30:00 GMT`. The day of the
/// week is not worked out: nobody looks at it.
fn as_header(written: &str) -> String {
    let months = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let month: usize = written[5..7].parse().unwrap();
    let month = &months[month * 3 - 3..month * 3];
    let (year, day, clock) = (&written[..4], &written[8..10], &written[11..19]);
    format!("Mon, {day} {month} {year} {clock} GMT")
}

/// One request that came to a [`Directory`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// `GET` or `POST`.
    pub method: String,
    /// What was asked for, from the `/` on.
    pub path: String,
    /// The body.
    pub body: Vec<u8>,
}

impl Asked {
    /// Reads one request, or gives `None` if it does not come whole.
    pub fn read(stream: &mut TcpStream) -> Option<Asked> {
        let mut got = Vec::new();
        let mut piece = [0u8; 4096];
        let end = loop {
            if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                break at;
            }
            let n = stream.read(&mut piece).ok().filter(|n| *n > 0)?;
            got.extend_from_slice(&piece[..n]);
        };
        let head = String::from_utf8(got[..end].to_vec()).ok()?;
        let length = head
            .lines()
            .find_map(|line| {
                let line = line.to_ascii_lowercase();
                line.strip_prefix("content-length:")?.trim().parse().ok()
            })
            .unwrap_or(0);
        let mut body = got[end + 4..].to_vec();
        while body.len() < length {
            let n = stream.read(&mut piece).ok().filter(|n| *n > 0)?;
            body.extend_from_slice(&piece[..n]);
        }
        let mut words = head.split(' ');
        Some(Asked {
            method: words.next()?.to_owned(),
            path: words.next()?.to_owned(),
            body,
        })
    }

    /// Whether an operation was sent.
    pub fn is_post(&self) -> bool {
        self.method == "POST"
    }

    /// The DID that it is about.
    pub fn did(&self) -> &str {
        let path = self.path.trim_start_matches('/');
        path.split('/').next().unwrap()
    }

    /// The operation that was sent.
    pub fn op(&self) -> Value {
        from_plain_json(&self.body).unwrap()
    }
}

/// What a test has a [`Directory`] do with a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// What the reference does.
    Usual,
    /// Answers this, and does nothing.
    Says(Answer),
    /// Does what the reference does, and answers this.
    DoesAndSays(Answer),
    /// Ends the connection without a word.
    HangsUp,
}

/// What a test says of each request.
type Twist = dyn Fn(&Directory, &Asked) -> How + Send + Sync;

/// A directory on this machine that answers over HTTP, one request a connection, until the
/// test ends.
#[derive(Clone)]
pub struct Directory {
    /// Its address, with no `/` at the end.
    pub url: String,
    ledger: Arc<Mutex<Ledger>>,
}

impl Directory {
    /// One that does what the reference does.
    pub fn start() -> Directory {
        Directory::start_with(|_, _| How::Usual)
    }

    /// One that does with each request what `twist` says. Nothing is locked while that is
    /// asked, and it may take its time.
    pub fn start_with(
        twist: impl Fn(&Directory, &Asked) -> How + Send + Sync + 'static,
    ) -> Directory {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let directory = Directory {
            url: format!("http://{}", listener.local_addr().unwrap()),
            ledger: Arc::default(),
        };
        let (there, twist): (_, Arc<Twist>) = (directory.clone(), Arc::new(twist));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (there, twist) = (there.clone(), twist.clone());
                // Whoever asked may be gone by now.
                let _ = stream.map(|stream| {
                    std::thread::spawn(move || there.meet(stream, &*twist));
                });
            }
        });
        directory
    }

    /// What it has taken, held for as long as the test looks at it.
    pub fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap()
    }

    /// Takes an operation, which has to be a good one.
    pub fn take(&self, did: &str, op: &Value) {
        self.ledger().take_good(did, op);
    }

    /// Takes the operation that was sent so much later, and has it be a good one then.
    pub fn take_later(&self, asked: &Asked, after: Duration) {
        let (there, did, op) = (self.clone(), asked.did().to_owned(), asked.op());
        std::thread::spawn(move || {
            std::thread::sleep(after);
            there.take(&did, &op);
        });
    }

    /// The operations of a DID that stand.
    pub fn log(&self, did: &str) -> Vec<Value> {
        self.ledger().log(did)
    }

    /// What a DID is now, which has to be there.
    pub fn state(&self, did: &str) -> State {
        let state = self.ledger().state(did);
        state.unwrap_or_else(|| panic!("{did} is not there"))
    }

    /// Answers whoever has connected.
    fn meet(&self, mut stream: TcpStream, twist: &Twist) {
        let Some(asked) = Asked::read(&mut stream) else {
            return;
        };
        let how = twist(self, &asked);
        let usual = || {
            self.ledger()
                .answer(&asked.method, &asked.path, &asked.body)
        };
        let answer = match how {
            How::Usual => usual(),
            How::Says(answer) => answer,
            How::DoesAndSays(answer) => {
                usual();
                answer
            }
            How::HangsUp => return,
        };
        let now = written(self.ledger().now_ms());
        answer.send_with(&format!("date: {}\r\n", as_header(&now)), &mut stream);
    }
}
