//! The codes, refresh tokens and access tokens this server gives out, and
//! the keys that make them.
//!
//! None of them is kept. Each says which session it belongs to and carries
//! a MAC over what it says, which only this server can make. So reading one
//! tells which row to look for, and a stranger's guess costs a hash and no
//! look at the store.
//!
//! There are two sets of keys. [`Kept`] come from a secret in the store and
//! make what has to outlive a restart. [`Start`] come from a secret made
//! each time the server starts and never written down, so a copy of the
//! store is no help in forging what they make.
//!
//! What keeps one kind from being taken for another is that each has a key
//! of its own.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use solarpds_drisl::{Value, from_json, json_string};
use solarpds_repo::token::{self, base64url, from_base64url};

/// How many bytes a MAC is.
pub(crate) const MAC_LEN: usize = 32;

/// The longest access token read. The longest this server can make names a
/// DID of 2,048 characters and a host of 253, twice, and is under 3,800.
const MAX_ACCESS: usize = 4096;

/// How long the account page's ticket is good for, in seconds. A page that takes
/// an older one reads it with a time that is so much earlier.
pub const TICKET_SECS: u64 = 10 * 60;

/// The type an access token is given in its header, by RFC 9068.
const ACCESS_TYPE: &str = "at+jwt";

/// HMAC-SHA256 with `key`, over nothing yet.
pub(crate) fn keyed(key: &[u8; 32]) -> Hmac<Sha256> {
    // HMAC fills a key this short up with zeros. Doing it here gives a key
    // of the one length that cannot be refused.
    let mut block = [0; 64];
    for (to, from) in block.iter_mut().zip(key) {
        *to = *from;
    }
    Mac::new(&block.into())
}

/// The key `secret` gives for one use, named by `label`.
fn derive(secret: &[u8; 32], label: &str) -> [u8; 32] {
    keyed(secret)
        .chain_update(label.as_bytes())
        .finalize()
        .into_bytes()
        .into()
}

/// The MAC over `parts`. Each goes in behind its length, so no two lists of
/// parts are the same bytes to the hash.
///
/// To check one, use `verify_slice` on what this returns: it takes as long
/// whatever the bytes are.
pub(crate) fn mac_over(key: &[u8; 32], parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut mac = keyed(key);
    for part in parts {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part);
    }
    mac
}

/// `said`, and `mac` after it, in base64url.
pub(crate) fn stamped(said: &[u8], mac: Hmac<Sha256>) -> String {
    base64url(&[said, &mac.finalize().into_bytes()].concat())
}

/// The `N` bytes that a text made by [`stamped`] says, and the MAC after
/// them, which is still to be checked. A text of any other length is
/// refused unread.
fn unstamped<const N: usize>(text: &str) -> Option<([u8; N], [u8; MAC_LEN])> {
    if text.len() != ((N + MAC_LEN) * 4).div_ceil(3) {
        return None;
    }
    let bytes = from_base64url(text)?;
    let (said, mac) = bytes.split_first_chunk::<N>()?;
    Some((*said, mac.try_into().ok()?))
}

/// What a session is known by: 16 random bytes, which the caller makes. It
/// is not a secret: the MAC on a token is what cannot be guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId([u8; 16]);

impl SessionId {
    /// The id with these bytes.
    pub const fn from_bytes(bytes: [u8; 16]) -> SessionId {
        SessionId(bytes)
    }

    /// Its bytes, as the store keeps them.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// Reads an id written with [`fmt::Display`].
    pub fn parse(text: &str) -> Option<SessionId> {
        if text.len() != 22 {
            return None;
        }
        from_base64url(text)?.try_into().ok().map(SessionId)
    }
}

/// In base64url: 22 characters.
impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&base64url(&self.0))
    }
}

/// What an access token says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    /// The session it belongs to.
    pub session: SessionId,
    /// The generation the session was at when it was made.
    pub generation: u32,
    /// The server that made it: this one's origin.
    pub issuer: String,
    /// The server it is for, as a DID: this one's.
    pub audience: String,
    /// The account.
    pub did: String,
    /// The thumbprint of the key every proof sent with it must be signed by.
    pub jkt: String,
    /// When it was made, in seconds since 1970.
    pub issued: u64,
    /// When it stops being good, in seconds since 1970.
    pub expires: u64,
}

/// Why an access token this server signed is not good here and now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessError {
    /// It was made by or for a server of another name: this one's, before
    /// its name was changed.
    Elsewhere,
    /// Its time is up.
    Expired,
}

impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AccessError::Elsewhere => "the token is for another server",
            AccessError::Expired => "the token has expired",
        })
    }
}

impl core::error::Error for AccessError {}

impl Access {
    /// Whether it is for this server and still in time. Apart from reading
    /// it, because a token that has expired still says which session to end.
    pub fn check(&self, issuer: &str, audience: &str, now_secs: u64) -> Result<(), AccessError> {
        if self.issuer != issuer || self.audience != audience {
            return Err(AccessError::Elsewhere);
        }
        if self.expires <= now_secs {
            return Err(AccessError::Expired);
        }
        Ok(())
    }

    /// The claims, as JSON.
    fn claims(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(512);
        for (before, text) in [
            (&b"{\"iss\":"[..], &self.issuer),
            (b",\"aud\":", &self.audience),
            (b",\"sub\":", &self.did),
            (b",\"cnf\":{\"jkt\":", &self.jkt),
        ] {
            out.extend_from_slice(before);
            json_string(text, &mut out);
        }
        // The id and the numbers have nothing in them to escape.
        let rest = format!(
            "}},\"iat\":{},\"exp\":{},\"jti\":\"{}.{}\"}}",
            self.issued, self.expires, self.session, self.generation
        );
        out.extend_from_slice(rest.as_bytes());
        out
    }

    /// Reads the claims back. `None` if any is missing or not of its kind.
    fn from_claims(claims: &[u8]) -> Option<Access> {
        let claims = from_json(claims).ok()?;
        let text = |value: Option<&Value>| match value {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        };
        let number = |name: &str| match claims.get(name) {
            Some(Value::Int(number)) => u64::try_from(*number).ok(),
            _ => None,
        };
        let name = text(claims.get("jti"))?;
        let (session, generation) = name.split_once('.')?;
        Some(Access {
            session: SessionId::parse(session)?,
            generation: generation.parse().ok()?,
            issuer: text(claims.get("iss"))?,
            audience: text(claims.get("aud"))?,
            did: text(claims.get("sub"))?,
            jkt: text(claims.get("cnf")?.get("jkt"))?,
            issued: number("iat")?,
            expires: number("exp")?,
        })
    }
}

/// The keys that come from the secret in the store. What they make is good
/// after a restart, and until the session it belongs to is over.
pub struct Kept {
    code: [u8; 32],
    refresh: [u8; 32],
    access: [u8; 32],
}

impl Kept {
    /// The keys `secret` gives. It must not be the secret that signs the
    /// sessions of app passwords, though even then neither kind of token
    /// would pass for the other.
    pub fn new(secret: &[u8; 32]) -> Kept {
        Kept {
            code: derive(secret, "code"),
            refresh: derive(secret, "refresh"),
            access: derive(secret, "access"),
        }
    }

    /// The code a client exchanges for its first tokens: 64 characters. A
    /// session has one, the same however often it is asked for.
    pub fn code(&self, session: &SessionId) -> String {
        stamped(&session.0, mac_over(&self.code, &[&session.0]))
    }

    /// The session a code belongs to, if this server made it.
    pub fn read_code(&self, code: &str) -> Option<SessionId> {
        let (said, mac) = unstamped::<16>(code)?;
        mac_over(&self.code, &[&said]).verify_slice(&mac).ok()?;
        Some(SessionId(said))
    }

    /// The refresh token of one generation of a session: 70 characters, the
    /// same however often it is asked for.
    pub fn refresh(&self, session: &SessionId, generation: u32) -> String {
        let said = [session.0.as_slice(), &generation.to_be_bytes()].concat();
        stamped(&said, mac_over(&self.refresh, &[&said]))
    }

    /// The session and the generation a refresh token belongs to, if this
    /// server made it.
    pub fn read_refresh(&self, token: &str) -> Option<(SessionId, u32)> {
        let (said, mac) = unstamped::<20>(token)?;
        mac_over(&self.refresh, &[&said]).verify_slice(&mac).ok()?;
        let (session, generation) = said.split_first_chunk::<16>()?;
        let generation = u32::from_be_bytes(generation.try_into().ok()?);
        Some((SessionId(*session), generation))
    }

    /// The access token that says `access`. `None` only if HMAC refused the
    /// key, which it does not.
    pub fn access(&self, access: &Access) -> Option<String> {
        token::sign(ACCESS_TYPE, &access.claims(), &self.access)
    }

    /// What an access token says, if this server signed it. Whether it is
    /// for this server and in time is for [`Access::check`], and whether its
    /// session is still there is for the caller.
    pub fn read_access(&self, token: &str) -> Option<Access> {
        if token.len() > MAX_ACCESS {
            return None;
        }
        let (typ, claims) = token::verify(token, &self.access).ok()?;
        if typ != ACCESS_TYPE {
            return None;
        }
        Access::from_claims(&claims)
    }
}

/// The keys that come from the secret made when the server started. What
/// they make is good until it stops.
pub struct Start {
    nonce: [u8; 32],
    pub(crate) request: [u8; 32],
    shown: [u8; 32],
    ticket: [u8; 32],
    proposed: [u8; 32],
    used: [u8; 32],
}

impl Start {
    /// The keys `secret` gives. It must be made anew at each start and never
    /// written down.
    pub fn new(secret: &[u8; 32]) -> Start {
        Start {
            nonce: derive(secret, "nonce"),
            request: derive(secret, "request"),
            shown: derive(secret, "shown"),
            ticket: derive(secret, "ticket"),
            proposed: derive(secret, "proposed"),
            used: derive(secret, "used"),
        }
    }

    /// The key the nonces of proofs are made from.
    pub fn nonce_key(&self) -> &[u8; 32] {
        &self.nonce
    }

    /// The key for [`Replays`](crate::dpop::Replays).
    pub fn used_key(&self) -> &[u8; 32] {
        &self.used
    }

    /// What the page puts in its form to say which scopes it listed for
    /// which request: 43 characters. A permission set can change between
    /// the page and the press of Allow, and nobody approves what they were
    /// not shown.
    pub fn shown(&self, request_uri: &str, scope: &str) -> String {
        stamped(&[], self.listed(request_uri, scope))
    }

    /// The MAC that says a page listed `scope` for this request.
    fn listed(&self, request_uri: &str, scope: &str) -> Hmac<Sha256> {
        mac_over(&self.shown, &[request_uri.as_bytes(), scope.as_bytes()])
    }

    /// Whether `shown` came from a page that listed `scope` for this
    /// request.
    pub fn was_shown(&self, shown: &str, request_uri: &str, scope: &str) -> bool {
        unstamped::<0>(shown)
            .is_some_and(|([], mac)| self.listed(request_uri, scope).verify_slice(&mac).is_ok())
    }

    /// A ticket for the page that lists an account's sessions, to stand for
    /// the password in what is pressed there: 64 characters, good for ten
    /// minutes and until the password is changed.
    ///
    /// `account` is the store's number for the account, and `password_hash`
    /// the hash of its password that the store has now.
    pub fn ticket(&self, account: i64, password_hash: &[u8; 32], now_secs: u64) -> String {
        let until = now_secs.saturating_add(TICKET_SECS);
        let said = [account.to_be_bytes(), until.to_be_bytes()].concat();
        stamped(&said, mac_over(&self.ticket, &[&said, password_hash]))
    }

    /// What a page has in its form that shows somebody a new secret, such as a password in the
    /// place of the one they have: 64 characters. `what` is what the secret is for, and `once`
    /// 16 bytes that are random for each page. Without them two pages made in one second would
    /// show the same, and whoever has the old password could look at one each second.
    pub fn offer(&self, what: &str, ticket: &str, once: &[u8; 16]) -> String {
        stamped(once, self.offered(what, ticket, once))
    }

    /// The bits of the secret that the page with this offer showed, or `None` if there was no
    /// such page for this ticket. Nothing is kept of them before somebody has typed something
    /// back that shows that they have them, and the page alone says nothing of them.
    pub fn read_offer(&self, what: &str, ticket: &str, offer: &str) -> Option<[u8; 32]> {
        let (once, mac) = unstamped::<16>(offer)?;
        let offered = self.offered(what, ticket, &once);
        offered.verify_slice(&mac).ok()?;
        let parts = [&b"bits"[..], what.as_bytes(), ticket.as_bytes(), &once];
        let bits = mac_over(&self.proposed, &parts);
        Some(bits.finalize().into_bytes().into())
    }

    /// The MAC that says a page made this offer.
    fn offered(&self, what: &str, ticket: &str, once: &[u8]) -> Hmac<Sha256> {
        let parts = [&b"offer"[..], what.as_bytes(), ticket.as_bytes(), once];
        mac_over(&self.proposed, &parts)
    }

    /// What tells one form that was sent from another without being either.
    pub fn sent(&self, form: &str) -> [u8; 32] {
        let mac = mac_over(&self.shown, &[b"sent", form.as_bytes(), b""]);
        mac.finalize().into_bytes().into()
    }

    /// The account a ticket is for, if it is good.
    ///
    /// `password_hash` is asked for the hash the store has for an account.
    /// The number it is given has not been checked yet: a stranger can write
    /// a ticket with any. An account that has no password has no tickets.
    pub fn read_ticket<E>(
        &self,
        ticket: &str,
        now_secs: u64,
        password_hash: impl FnOnce(i64) -> Result<Option<[u8; 32]>, E>,
    ) -> Result<Option<i64>, E> {
        let read = || {
            let (said, mac) = unstamped::<16>(ticket)?;
            let (account, until) = said.split_first_chunk::<8>()?;
            let until = u64::from_be_bytes(until.try_into().ok()?);
            (now_secs < until).then_some((said, mac, i64::from_be_bytes(*account)))
        };
        let Some((said, mac, account)) = read() else {
            return Ok(None);
        };
        let Some(hash) = password_hash(account)? else {
            return Ok(None);
        };
        let good = mac_over(&self.ticket, &[&said, &hash]).verify_slice(&mac);
        Ok(good.is_ok().then_some(account))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const NOW: u64 = 1_798_000_000;
    const ID: SessionId = SessionId([7; 16]);

    fn kept() -> Kept {
        Kept::new(&[1; 32])
    }

    fn start() -> Start {
        Start::new(&[2; 32])
    }

    fn access() -> Access {
        Access {
            session: ID,
            generation: 3,
            issuer: "https://pds.example".into(),
            audience: "did:web:pds.example".into(),
            did: "did:plc:ewvi7nxzyoun6zhxrhs64oiz".into(),
            jkt: "0ZcOCORZNYy-DWpqq30jZyJGHTN0d2HglBV3uiguA4I".into(),
            issued: NOW,
            expires: NOW + 1500,
        }
    }

    /// `text` with the character at `at` changed to another of base64url.
    fn changed(text: &str, at: usize) -> String {
        let mut bytes = text.as_bytes().to_vec();
        bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn hmac_and_the_keys_made_with_it_are_what_openssl_makes() {
        // printf '%s' label | openssl dgst -sha256 -mac HMAC -macopt hexkey:0101…
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        assert_eq!(
            hex(&kept().code),
            "5db6ad57aedb86e1a7b072019393b87950b71c28c52b6424d4a7163b39b9cb3b"
        );
        assert_eq!(
            hex(&kept().refresh),
            "6a1affa716b7556babde5ad9c5cd83eeb74c52359955ff3fa8ffad23f4393a4b"
        );
        assert_eq!(
            hex(&kept().access),
            "72157c1a3a879cc916541930f2df6a9ca44f53193863880a8f7106c2948b112c"
        );
        assert_eq!(
            hex(start().nonce_key()),
            "6cb9fc9321caaa8ca49e897b3d685530e623ca370095d77027c3c0f098a68a61"
        );
    }

    #[test]
    fn every_key_is_its_own_even_when_the_secrets_are_not() {
        let secret = [1; 32];
        let (kept, start) = (Kept::new(&secret), Start::new(&secret));
        let keys = [
            secret,
            kept.code,
            kept.refresh,
            kept.access,
            start.nonce,
            start.request,
            start.shown,
            start.ticket,
            start.proposed,
        ];
        for (at, key) in keys.iter().enumerate() {
            assert!(!keys[..at].contains(key), "{at}");
        }
    }

    #[test]
    fn a_session_id_reads_back_and_nothing_else_does() {
        let text = format!("{ID}");
        assert_eq!(text, "BwcHBwcHBwcHBwcHBwcHBw");
        assert_eq!(SessionId::parse(&text), Some(ID));
        // The last is an id whose spare bits are not zero: a second spelling.
        for bad in [
            "",
            "BwcHBwcHBwcHBwcHBwcHB",
            "BwcHBwcHBwcHBwcHBwcHBwc",
            "BwcHBwcHBwcHBwcHBwcHB=",
            "BwcHBwcHBwcHBwcHBwcHBx",
        ] {
            assert_eq!(SessionId::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_code_is_64_characters_and_names_its_session() {
        let code = kept().code(&ID);
        assert_eq!(code.len(), 64);
        assert_eq!(kept().read_code(&code), Some(ID));
        assert_eq!(kept().code(&ID), code, "a second press of Allow");
        assert_ne!(kept().code(&SessionId([8; 16])), code);
    }

    #[test]
    fn a_refresh_token_is_70_characters_and_names_its_session_and_generation() {
        for generation in [1, 2, 255, 65_536, u32::MAX] {
            let token = kept().refresh(&ID, generation);
            assert_eq!(token.len(), 70);
            assert_eq!(kept().read_refresh(&token), Some((ID, generation)));
        }
        assert_ne!(kept().refresh(&ID, 1), kept().refresh(&ID, 2));
    }

    #[test]
    fn an_access_token_says_what_it_was_made_to_say() {
        let token = kept().access(&access()).unwrap();
        assert_eq!(kept().read_access(&token), Some(access()));
        let (typ, claims) = token::verify(&token, &kept().access).unwrap();
        assert_eq!(typ, "at+jwt");
        let claims: serde_json::Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(
            claims,
            serde_json::json!({
                "iss": "https://pds.example",
                "aud": "did:web:pds.example",
                "sub": "did:plc:ewvi7nxzyoun6zhxrhs64oiz",
                "iat": NOW,
                "exp": NOW + 1500,
                "jti": "BwcHBwcHBwcHBwcHBwcHBw.3",
                "cnf": {"jkt": "0ZcOCORZNYy-DWpqq30jZyJGHTN0d2HglBV3uiguA4I"},
            })
        );
    }

    #[test]
    fn text_in_an_access_token_cannot_add_claims() {
        let odd = Access {
            did: "did:web:x\",\"exp\":9999999999,\"a\":\"\\\u{7}é".into(),
            ..access()
        };
        let token = kept().access(&odd).unwrap();
        assert_eq!(kept().read_access(&token), Some(odd));
    }

    #[test]
    fn the_longest_access_token_there_can_be_is_read() {
        let host = "h".repeat(253);
        let longest = Access {
            generation: u32::MAX,
            issuer: format!("https://{host}"),
            audience: format!("did:web:{host}"),
            did: format!("did:web:{}", "d".repeat(2040)),
            issued: u64::from(u32::MAX),
            expires: u64::from(u32::MAX),
            ..access()
        };
        let token = kept().access(&longest).unwrap();
        assert!(token.len() < 3800, "{}", token.len());
        assert_eq!(kept().read_access(&token), Some(longest));
        // One past the limit is refused, though the signature is good.
        let long = Access {
            did: "d".repeat(4096),
            ..access()
        };
        let token = kept().access(&long).unwrap();
        assert_eq!(kept().read_access(&token), None);
    }

    #[test]
    fn an_access_token_is_checked_apart_from_being_read() {
        let access = access();
        let (issuer, audience) = ("https://pds.example", "did:web:pds.example");
        assert_eq!(access.check(issuer, audience, NOW), Ok(()));
        assert_eq!(access.check(issuer, audience, NOW + 1499), Ok(()));
        assert_eq!(
            access.check(issuer, audience, NOW + 1500),
            Err(AccessError::Expired)
        );
        for (issuer, audience) in [
            ("https://pds.example/", audience),
            ("https://pds.example.org", audience),
            (issuer, "did:web:pds.example.org"),
            (issuer, "https://pds.example"),
        ] {
            // Said before anything of its age.
            assert_eq!(
                access.check(issuer, audience, NOW + 9999),
                Err(AccessError::Elsewhere)
            );
        }
    }

    #[test]
    fn a_claim_that_is_missing_or_of_another_kind_makes_no_access_token() {
        use serde_json::{Value as Json, json};
        let whole: Json = serde_json::from_slice(&access().claims()).unwrap();
        let read = |claims: &Json| Access::from_claims(format!("{claims}").as_bytes());
        assert_eq!(read(&whole), Some(access()));
        let mut wrong = vec![];
        for name in ["iss", "aud", "sub", "iat", "exp", "jti", "cnf"] {
            wrong.push((name, Json::Null));
            wrong.push((name, json!(-1)));
            wrong.push((name, json!([])));
        }
        for text in [
            "",
            ".",
            "x.1",
            "BwcHBwcHBwcHBwcHBwcHBw",
            "BwcHBwcHBwcHBwcHBwcHBw.",
        ] {
            wrong.push(("jti", json!(text)));
        }
        wrong.push(("jti", json!("BwcHBwcHBwcHBwcHBwcHBw.4294967296")));
        wrong.push(("iat", json!("5")));
        wrong.push(("cnf", json!({"jkt": 5})));
        for (name, value) in wrong {
            let mut claims = whole.clone();
            claims[name] = value;
            assert_eq!(read(&claims), None, "{claims}");
            claims.as_object_mut().unwrap().remove(name);
            assert_eq!(read(&claims), None, "{claims}");
        }
        for junk in [&b""[..], b"[]", b"{}", b"{\"iss\":", b"\xff"] {
            assert_eq!(Access::from_claims(junk), None);
        }
    }

    #[test]
    fn a_token_with_any_character_changed_is_refused() {
        let kept = kept();
        let (code, refresh) = (kept.code(&ID), kept.refresh(&ID, 1));
        let access = kept.access(&access()).unwrap();
        let start = start();
        let ticket = start.ticket(5, &[9; 32], NOW);
        let shown = start.shown("urn:x", "atproto");
        for at in 0..code.len() {
            assert_eq!(kept.read_code(&changed(&code, at)), None);
        }
        for at in 0..refresh.len() {
            assert_eq!(kept.read_refresh(&changed(&refresh, at)), None);
        }
        for at in (0..access.len()).filter(|at| access.as_bytes()[*at] != b'.') {
            assert_eq!(kept.read_access(&changed(&access, at)), None);
        }
        for at in 0..ticket.len() {
            assert_eq!(read(&start, &changed(&ticket, at), NOW), None);
        }
        for at in 0..shown.len() {
            assert!(!start.was_shown(&changed(&shown, at), "urn:x", "atproto"));
        }
    }

    /// A ticket read where every account's hash is nines.
    fn read(start: &Start, ticket: &str, now: u64) -> Option<i64> {
        start
            .read_ticket(ticket, now, |_| Ok::<_, ()>(Some([9; 32])))
            .unwrap()
    }

    #[test]
    fn no_kind_of_token_is_read_as_another() {
        // The worst case: every secret there is happens to be the same one.
        let secret = [1; 32];
        let (kept, start) = (Kept::new(&secret), Start::new(&secret));
        let app_password = |typ| token::sign(typ, &access().claims(), &secret).unwrap();
        let mut made = vec![
            ("code", kept.code(&ID)),
            ("refresh", kept.refresh(&ID, 1)),
            ("access", kept.access(&access()).unwrap()),
            ("ticket", start.ticket(5, &[9; 32], NOW)),
            ("shown", start.shown("urn:x", "atproto")),
            // The sessions of app passwords, whose access tokens are of the
            // same type as OAuth's. These even carry the same claims.
            ("app password access", app_password("at+jwt")),
            ("app password refresh", app_password("refresh+jwt")),
        ];
        // The same bytes under each key: only the key tells them apart.
        for key in [&start.nonce, &start.request] {
            made.push(("16 bytes", stamped(&ID.0, mac_over(key, &[&ID.0]))));
            made.push(("20 bytes", stamped(&[7; 20], mac_over(key, &[&[7; 20]]))));
            made.push((
                "signed",
                token::sign("at+jwt", &access().claims(), key).unwrap(),
            ));
        }
        for (kind, text) in &made {
            let read_as = [
                ("code", kept.read_code(text).is_some()),
                ("refresh", kept.read_refresh(text).is_some()),
                ("access", kept.read_access(text).is_some()),
                ("ticket", read(&start, text, NOW).is_some()),
                ("shown", start.was_shown(text, "urn:x", "atproto")),
            ];
            for (as_kind, good) in read_as {
                assert_eq!(good, *kind == as_kind, "{kind} read as {as_kind}");
            }
            // And as the token of an app password's session, which the
            // server checks like this: only its own are.
            let good = token::verify(text, &secret).is_ok();
            assert_eq!(good, kind.starts_with("app password"), "{kind}");
        }
    }

    #[test]
    fn an_access_token_of_another_type_is_refused_whatever_signed_it() {
        for typ in ["refresh+jwt", "JWT", "dpop+jwt", "AT+JWT", ""] {
            let token = token::sign(typ, &access().claims(), &kept().access).unwrap();
            assert_eq!(kept().read_access(&token), None, "{typ}");
        }
    }

    #[test]
    fn another_secret_reads_nothing() {
        let (kept, other) = (kept(), Kept::new(&[3; 32]));
        assert_eq!(other.read_code(&kept.code(&ID)), None);
        assert_eq!(other.read_refresh(&kept.refresh(&ID, 1)), None);
        assert_eq!(other.read_access(&kept.access(&access()).unwrap()), None);
        let (start, restarted) = (start(), Start::new(&[4; 32]));
        assert_eq!(read(&restarted, &start.ticket(5, &[9; 32], NOW), NOW), None);
        let shown = start.shown("urn:x", "atproto");
        assert!(!restarted.was_shown(&shown, "urn:x", "atproto"));
    }

    #[test]
    fn what_is_too_long_or_not_base64url_is_no_token() {
        let long = "A".repeat(1 << 20);
        for bad in [
            "",
            "=",
            "é",
            " ",
            "..",
            &long[..63],
            &long[..64],
            &long[..70],
            &long,
        ] {
            assert_eq!(kept().read_code(bad), None);
            assert_eq!(kept().read_refresh(bad), None);
            assert_eq!(kept().read_access(bad), None);
            assert_eq!(read(&start(), bad, NOW), None);
            assert!(!start().was_shown(bad, "", ""));
        }
    }

    #[test]
    fn what_was_shown_is_the_request_and_the_scope_and_where_one_ends() {
        let start = start();
        let shown = start.shown("urn:abc", "atproto repo:*");
        assert_eq!(shown.len(), 43);
        assert!(start.was_shown(&shown, "urn:abc", "atproto repo:*"));
        for (uri, scope) in [
            ("urn:abc", "atproto repo:* "),
            ("urn:abca", "tproto repo:*"),
            ("urn:ab", "catproto repo:*"),
            ("urn:abcatproto repo:*", ""),
            ("atproto repo:*", "urn:abc"),
        ] {
            assert!(!start.was_shown(&shown, uri, scope), "{uri} {scope}");
        }
    }

    #[test]
    fn a_ticket_lasts_ten_minutes_and_not_past_a_new_password() {
        let start = start();
        let ticket = start.ticket(5, &[9; 32], NOW);
        assert_eq!(ticket.len(), 64);
        assert_eq!(read(&start, &ticket, NOW), Some(5));
        assert_eq!(read(&start, &ticket, NOW + 599), Some(5));
        assert_eq!(read(&start, &ticket, NOW + 600), None);
        let with = |hash: Option<[u8; 32]>| {
            start.read_ticket(&ticket, NOW, |account| {
                assert_eq!(account, 5);
                Ok::<_, ()>(hash)
            })
        };
        assert_eq!(with(Some([9; 32])), Ok(Some(5)));
        assert_eq!(with(Some([8; 32])), Ok(None), "a new password");
        assert_eq!(with(None), Ok(None), "no password any more");
        assert_eq!(
            start.read_ticket(&ticket, NOW, |_| Err("the store is busy")),
            Err("the store is busy")
        );
    }

    #[test]
    fn an_offer_gives_the_same_bits_each_time_and_none_for_anything_else() {
        let start = start();
        let ticket = start.ticket(5, &[9; 32], NOW);
        let offer = start.offer("count", &ticket, &[1; 16]);
        assert_eq!(offer.len(), 64);
        let bits = start.read_offer("count", &ticket, &offer).unwrap();
        assert_eq!(start.read_offer("count", &ticket, &offer), Some(bits));
        // Another page of the same second.
        let other = start.offer("count", &ticket, &[2; 16]);
        assert_ne!(start.read_offer("count", &ticket, &other), Some(bits));
        // The bits are not to be read in the page.
        assert!(!offer.contains(&base64url(&bits)));
        assert!(!offer.contains(&base64url(&bits)[..20]));

        let later = start.ticket(5, &[9; 32], NOW + 1);
        for (what, ticket, offer) in [
            ("codes", &ticket, &offer),
            ("count", &later, &offer),
            ("count", &ticket, &String::new()),
            ("count", &ticket, &ticket),
            ("count", &ticket, &changed(&offer, 0)),
            ("count", &ticket, &changed(&offer, 60)),
        ] {
            assert_eq!(start.read_offer(what, ticket, offer), None, "{offer}");
        }
        assert_eq!(
            Start::new(&[3; 32]).read_offer("count", &ticket, &offer),
            None
        );
    }

    #[test]
    fn a_form_that_was_sent_is_known_again() {
        let start = start();
        assert_eq!(start.sent("a=1&b=2"), start.sent("a=1&b=2"));
        assert_ne!(start.sent("a=1&b=2"), start.sent("a=1&b=3"));
    }

    #[test]
    fn a_ticket_is_for_one_account() {
        // Two accounts with one hash cannot be, since it covers the DID, but
        // nothing here rests on that.
        let start = start();
        let (five, six) = (
            start.ticket(5, &[9; 32], NOW),
            start.ticket(6, &[9; 32], NOW),
        );
        assert_ne!(five, six);
        assert_eq!(
            read(&start, &start.ticket(-1, &[9; 32], NOW), NOW),
            Some(-1)
        );
        // The number and the time of one with the MAC of the other.
        let swapped = [&five[..22], &six[22..]].concat();
        assert_eq!(read(&start, &swapped, NOW), None);
    }
}
