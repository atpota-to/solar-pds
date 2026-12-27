//! Proofs that a request comes from whoever holds a key (DPoP, RFC 9449),
//! and the nonces that say a proof is fresh.
//!
//! A client makes a key for each session and sends a token signed with it
//! along with every request, in the `DPoP` header. The access token names
//! the key, so a token that leaks is of no use without it.
//!
//! - [`Nonces`] makes the nonces. A proof must carry one this server gave
//!   out in the last few minutes, so it cannot have been made long ago.
//! - [`check`] checks one proof against the request it came with.
//! - [`Replays`] remembers the proofs seen, so that none is used twice.
//!
//! What is checked, and what is said when it fails, follow the reference,
//! `@atproto/oauth-provider`, but for two things. The signature is checked
//! last and not first, since it costs more than all the rest: a proof with
//! an old nonce, which every client sends after a pause, is sent back for
//! next to nothing. And the times in a proof are not held against a clock. A
//! board's clock can be wrong, and the nonce already says when it was made.

use crate::jwk::{JwkError, Key, Verify};
use crate::jwt::{Jwt, JwtError};
use crate::tokens::keyed;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use solarpds_drisl::{Value, sha256};
use solarpds_repo::token::{base64url, from_base64url};

/// How long one count of the nonces lasts, in milliseconds.
const COUNT_MS: u64 = 60_000;

/// The longest name (`jti`) a proof may have, in bytes. Those that clients
/// make are about ten to about forty long.
const MAX_JTI: usize = 256;

/// The minutes counted `now_ms` milliseconds after the server started. Each
/// nonce belongs to one minute, and is known by its number.
pub fn counter(now_ms: u64) -> u64 {
    now_ms / COUNT_MS
}

/// What is said of a nonce that is not one of the three that are taken.
const OLD_NONCE: &str = "DPoP \"nonce\" mismatch";

/// The nonces a server gives out and takes back.
///
/// Each is worked out from a secret and the number of a minute, so none is
/// kept. The time they go by is that since the server started, which never
/// jumps. Since it begins again at nothing, the secret has to be a new one
/// at each start, or a nonce from before a restart would be good again.
#[derive(Clone)]
pub struct Nonces(Hmac<Sha256>);

impl Nonces {
    /// Nonces made from `secret`.
    pub fn new(secret: &[u8; 32]) -> Nonces {
        Nonces(keyed(secret))
    }

    /// The code whose base64url is the nonce of one minute.
    fn mac(&self, counter: u64) -> Hmac<Sha256> {
        self.0.clone().chain_update(counter.to_be_bytes())
    }

    /// The nonce to give out: the next minute's, which is good for longest,
    /// two minutes at the least and three at the most.
    pub fn current(&self, now_ms: u64) -> String {
        base64url(&self.mac(counter(now_ms) + 1).finalize().into_bytes())
    }

    /// The number of the minute `nonce` belongs to, if that is the last one,
    /// this one or the next.
    pub fn accepts(&self, now_ms: u64, nonce: &str) -> Option<u64> {
        let given = from_base64url(nonce)?;
        let now = counter(now_ms);
        // `verify_slice` takes as long whatever the bytes are.
        [Some(now + 1), Some(now), now.checked_sub(1)]
            .into_iter()
            .flatten()
            .find(|counter| self.mac(*counter).verify_slice(&given).is_ok())
    }
}

/// A proof that was good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    /// The thumbprint of the key that signed it.
    pub jkt: String,
    /// What the client named this proof, so that it can be used only once:
    /// 1 to 256 bytes.
    pub jti: String,
    /// When the client says it made it, in seconds since 1970. That is not
    /// held against anything here, but `assertion::check` can tell by it
    /// whose clock is wrong.
    pub iat: i64,
    /// The number of the minute its nonce belongs to, for
    /// [`Replays::first_use`].
    pub counter: u64,
}

/// Why a proof was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofError {
    /// The nonce is missing or too old, and nothing checked before it is
    /// wrong. The client should try once more with the nonce that goes with
    /// the answer.
    UseNonce(&'static str),
    /// The token does not hold up.
    Token(JwtError),
    /// The key in its header is not one this server takes.
    Key(JwkError),
    /// It is a good token, and not a proof for this request.
    Unfit(&'static str),
}

impl ProofError {
    /// The error's name, as clients know it.
    pub fn code(&self) -> &'static str {
        match self {
            ProofError::UseNonce(_) => "use_dpop_nonce",
            _ => "invalid_dpop_proof",
        }
    }
}

impl fmt::Display for ProofError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProofError::UseNonce(why) | ProofError::Unfit(why) => f.write_str(why),
            ProofError::Token(why) => write!(f, "Failed to verify DPoP proof: {why}"),
            ProofError::Key(why) => write!(f, "Failed to verify DPoP proof: {why}"),
        }
    }
}

impl core::error::Error for ProofError {}

impl From<JwtError> for ProofError {
    fn from(e: JwtError) -> ProofError {
        ProofError::Token(e)
    }
}

impl From<JwkError> for ProofError {
    fn from(e: JwkError) -> ProofError {
        ProofError::Key(e)
    }
}

/// Checks the proof in a request's `DPoP` header.
///
/// `url` is where the request went: this server's own origin, from its
/// settings and never from the `Host` header, and the path. A query may be
/// left on. `access_token` is the one that came with the request, and `None`
/// where none is asked for, as at the token endpoint. `now_ms` is the time
/// since the server started, for the nonce.
///
/// A request with two `DPoP` headers is for the caller to refuse, and so is
/// a second use of the same proof, which [`Replays`] knows.
pub fn check(
    header: &str,
    method: &str,
    url: &str,
    nonces: &Nonces,
    now_ms: u64,
    access_token: Option<&str>,
    verify: Verify,
) -> Result<Proof, ProofError> {
    if header.is_empty() {
        return Err(ProofError::Unfit("DPoP header cannot be empty"));
    }
    let jwt = Jwt::parse(header)?;
    match jwt.header.get("typ") {
        Some(Value::Text(typ))
            if typ.eq_ignore_ascii_case("dpop+jwt")
                || typ.eq_ignore_ascii_case("application/dpop+jwt") => {}
        _ => return Err(JwtError::Type.into()),
    }
    let jti = jwt.text("jti").unwrap_or_default();
    if jti.is_empty() {
        return Err(ProofError::Unfit("DPoP \"jti\" missing"));
    }
    if jti.len() > MAX_JTI {
        return Err(ProofError::Unfit("DPoP \"jti\" is over 256 bytes"));
    }
    let iat = jwt.issued_at()?;
    if jwt.text("htm") != Some(method) {
        return Err(ProofError::Unfit("DPoP \"htm\" mismatch"));
    }
    check_htu(jwt.text("htu").unwrap_or_default(), url)?;
    let nonce = match jwt.claims.get("nonce") {
        None => "",
        Some(Value::Text(nonce)) => nonce.as_str(),
        Some(_) => return Err(ProofError::Unfit("Invalid DPoP \"nonce\" type")),
    };
    if nonce.is_empty() {
        return Err(ProofError::UseNonce(
            "Authorization server requires nonce in DPoP proof",
        ));
    }
    let Some(counter) = nonces.accepts(now_ms, nonce) else {
        return Err(ProofError::UseNonce(OLD_NONCE));
    };
    match (access_token, jwt.claims.get("ath")) {
        (None, None) => {}
        (None, Some(_)) => return Err(ProofError::Unfit("DPoP \"ath\" claim not allowed")),
        (Some(token), Some(Value::Text(ath))) if *ath == base64url(&sha256(token.as_bytes())) => {}
        (Some(_), _) => return Err(ProofError::Unfit("DPoP \"ath\" mismatch")),
    }
    let Some(jwk @ Value::Map(_)) = jwt.header.get("jwk") else {
        return Err(ProofError::Unfit(
            "Failed to verify DPoP proof: \"jwk\" (JSON Web Key) Header Parameter must be a JSON object",
        ));
    };
    let key = Key::from_jwk(jwk)?;
    jwt.signed_by(&key, verify)?;
    Ok(Proof {
        jkt: key.thumbprint(),
        jti: jti.into(),
        iat,
        counter,
    })
}

/// The scheme, host and path of a URL, without the port that `https` means
/// anyway, the query and the fragment. `None` if it has no scheme.
fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = match rest.find('/') {
        Some(slash) => rest.split_at(slash),
        None => (rest, "/"),
    };
    Some((scheme, host.strip_suffix(":443").unwrap_or(host), path))
}

/// Checks that `htu`, where a proof says its request goes, is `url`.
///
/// Only upper and lower case in the scheme and the host, the port 443, and
/// a query or a fragment are made nothing of. Everything else a URL can be
/// written with, such as `%41` for `A`, `/./` or a name before an `@`, makes
/// it another URL. The reference reads URLs as browsers do and lets a little
/// more pass, but what no parser is needed for no parser can get wrong: the
/// text must be ours, letter for letter.
fn check_htu(htu: &str, url: &str) -> Result<(), ProofError> {
    let why = match (split_url(htu), split_url(url)) {
        (Some((scheme, host, path)), Some((our_scheme, our_host, our_path)))
            if scheme.eq_ignore_ascii_case(our_scheme)
                && host.eq_ignore_ascii_case(our_host)
                && path == our_path =>
        {
            return Ok(());
        }
        // The rest is only to say what is wrong as the reference does.
        (None, _) if htu.is_empty() => "Invalid DPoP \"htu\" type",
        (None, _) => "DPoP \"htu\" is not a valid URL",
        (Some((_, host, _)), _) if host.contains('@') => {
            "DPoP \"htu\" must not contain credentials"
        }
        _ => "DPoP \"htu\" mismatch",
    };
    Err(ProofError::Unfit(why))
}

/// Why a proof that was good is not to be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseError {
    /// It was used before.
    Again,
    /// Its nonce has gone out of date since it was checked. What came with
    /// that nonce is forgotten, so there is no telling whether it was used.
    /// The client should try once more with a new nonce.
    Late,
    /// As many are remembered as may be of this session's, or as many as may
    /// be of all, and nobody has more there than whose this is. The client
    /// should slow down: in a minute or two there is room again.
    Full,
}

impl fmt::Display for UseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UseError::Again => "DPoP proof replayed",
            UseError::Late => OLD_NONCE,
            UseError::Full => "too many requests in the last few minutes",
        })
    }
}

impl core::error::Error for UseError {}

/// The part of a session's eight bytes that stands for whose it is: see
/// [`Replays::whose`].
const OWNER: u64 = 0xffff_ffff_0000_0000;

/// The proofs that came with one nonce.
struct Seen {
    /// The number of the nonce's minute.
    counter: u64,
    /// The session of each, as [`Replays::whose`] has it, and its name. They
    /// are in order, so that one can be looked for by halving, and those of a
    /// session or of an owner counted. Adding one moves those after it, at most
    /// 128 KiB with 8,192 in it, which is nothing beside checking the signature
    /// of the proof it stands for. A tree of as many takes 217 KiB.
    uses: Vec<(u64, u64)>,
}

impl Seen {
    /// How many are of the session, or with [`OWNER`] for `part`, of the owner
    /// that this stands for.
    fn of(&self, whose: u64, part: u64) -> usize {
        let whose = whose & part;
        let before = self.uses.partition_point(|one| one.0 & part < whose);
        let to = self.uses.partition_point(|one| one.0 & part <= whose);
        to.saturating_sub(before)
    }
}

/// Remembers which proofs were used, for as long as the nonce they came with
/// is taken. After that the nonce is what refuses them.
///
/// 8,192 of them take 128 KiB if they came with the same nonce, and 224 KiB
/// at the most however they are spread over the three nonces that are taken
/// at a time. Few take little: it grows as they come, by moving to twice the
/// room, so for a moment it has both, 288 KiB at the very worst. What one
/// nonce's took is given back at the first use after that nonce has gone out
/// of date.
///
/// When there is no room for another, the oldest use is forgotten of whoever
/// has the most there, and could be used again until its nonce is too old. It
/// is never the use of anybody who has fewer. So whoever fills the list on
/// purpose loses what is their own and keeps nobody out, and whoever has as
/// many as anybody has to wait. That is why each use is counted for its owner,
/// the account that a session is of: one owner can have many sessions, and
/// would otherwise have few in each of them and be the last to lose any.
///
/// It serves for client assertions as well, with the client's id for the
/// session, and for the owner too where no account is known. They have no
/// nonce, so the minute to give for each is the one after now. It is then
/// remembered for at least two minutes, and is good for a minute and a half at
/// most.
pub struct Replays {
    key: Hmac<Sha256>,
    most: usize,
    share: usize,
    /// The latest minute heard of.
    now: u64,
    seen: Vec<Seen>,
}

impl Replays {
    /// Remembers at most `most` proofs at a time, and at most `share` of any
    /// one session. `key` has to be made anew at each start, as for
    /// [`Nonces::new`].
    pub fn new(key: &[u8; 32], most: usize, share: usize) -> Replays {
        Replays {
            key: keyed(key),
            most,
            share,
            now: 0,
            seen: Vec::new(),
        }
    }

    /// Eight bytes that stand for a name of any kind. Two that are the same will
    /// not come up by chance, and as they are made with the key, nobody can look
    /// for two either.
    fn short(&self, bytes: &[u8]) -> u64 {
        let mac = self.key.clone().chain_update(bytes).finalize().into_bytes();
        mac.first_chunk()
            .map_or(0, |first| u64::from_be_bytes(*first))
    }

    /// Eight bytes that stand for a session: four for whose it is, which is what
    /// they are put in order by, and four for the session itself. Two owners
    /// with the same four are counted as one, so that one of them could use up
    /// the other's share. Four bytes of a plain hash can be had in minutes by
    /// trying names. These can only be tried on the server.
    fn whose(&self, owner: &[u8], session: &[u8]) -> u64 {
        self.short(owner) & OWNER | self.short(session) & !OWNER
    }

    /// Forgets one use of whoever has the most, out of the oldest minute that
    /// they have one in, if they have more than `own`. Returns whether they
    /// did.
    fn make_room(&mut self, own: usize) -> bool {
        let mut owners: Vec<(u64, usize)> = Vec::new();
        for seen in &self.seen {
            for run in seen.uses.chunk_by(|a, b| a.0 & OWNER == b.0 & OWNER) {
                let owner = run.first().map_or(0, |one| one.0 & OWNER);
                match owners.iter_mut().find(|(one, _)| *one == owner) {
                    Some((_, uses)) => *uses += run.len(),
                    None => owners.push((owner, run.len())),
                }
            }
        }
        let largest = owners.into_iter().max_by_key(|(_, uses)| *uses);
        let Some((owner, _)) = largest.filter(|(_, uses)| *uses > own) else {
            return false;
        };
        let has_theirs = |seen: &&mut Seen| seen.of(owner, OWNER) > 0;
        let oldest = self.seen.iter_mut().filter(has_theirs);
        if let Some(Seen { uses, .. }) = oldest.min_by_key(|seen| seen.counter) {
            uses.remove(uses.partition_point(|(whose, _)| *whose < owner));
            // Or a minute that was full once would keep its room while the
            // next one fills.
            if uses.len() <= uses.capacity() / 2 {
                uses.shrink_to_fit();
            }
        }
        true
    }

    /// Remembers the first use of the proof called `jti` by `owner` in the
    /// session `id`, or says why it is not to be used. `counter` is
    /// [`Proof::counter`], and `now_counter` is what [`counter`] gives for
    /// the time it is.
    ///
    /// Time never goes back here, though two requests can come in the other
    /// order than they looked at the clock: what was forgotten because of
    /// the one must not be taken for new because of the other.
    pub fn first_use(
        &mut self,
        counter: u64,
        now_counter: u64,
        (owner, id): (&[u8], &[u8]),
        jti: &str,
    ) -> Result<(), UseError> {
        self.now = self.now.max(now_counter);
        let oldest = self.now.saturating_sub(1);
        self.seen.retain(|seen| seen.counter >= oldest);
        if counter < oldest {
            return Err(UseError::Late);
        }
        let this = (self.whose(owner, id), self.short(jti.as_bytes()));
        if self
            .seen
            .iter()
            .any(|s| s.uses.binary_search(&this).is_ok())
        {
            return Err(UseError::Again);
        }
        let all: usize = self.seen.iter().map(|seen| seen.uses.len()).sum();
        let of = |part| -> usize { self.seen.iter().map(|seen| seen.of(this.0, part)).sum() };
        let (theirs, own) = (of(OWNER), of(u64::MAX));
        if own >= self.share || all >= self.most && !self.make_room(theirs) {
            return Err(UseError::Full);
        }
        match self.seen.iter_mut().find(|seen| seen.counter == counter) {
            Some(Seen { uses, .. }) => uses.insert(uses.partition_point(|one| *one < this), this),
            None => self.seen.push(Seen {
                counter,
                uses: Vec::from([this]),
            }),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn a_url_comes_apart_where_one_should() {
        for (url, want) in [
            ("https://a.example/b", Some(("https", "a.example", "/b"))),
            ("https://a.example", Some(("https", "a.example", "/"))),
            (
                "https://a.example:443/b",
                Some(("https", "a.example", "/b")),
            ),
            (
                "https://a.example:4430/b",
                Some(("https", "a.example:4430", "/b")),
            ),
            ("https://a.example?b/c", Some(("https", "a.example", "/"))),
            ("https://a.example#b?c/d", Some(("https", "a.example", "/"))),
            (
                "https://a.example/b?c#d",
                Some(("https", "a.example", "/b")),
            ),
            (
                "https://a.example//b//",
                Some(("https", "a.example", "//b//")),
            ),
            ("https://", Some(("https", "", "/"))),
            ("://", Some(("", "", "/"))),
            ("https:/a.example/b", None),
            ("/b", None),
            ("", None),
        ] {
            assert_eq!(split_url(url), want, "{url}");
        }
    }

    #[test]
    fn a_server_on_another_port_is_another_server() {
        let ours = "https://pds.example:8443/a";
        assert_eq!(check_htu("HTTPS://PDS.example:8443/a?b", ours), Ok(()));
        for htu in ["https://pds.example/a", "https://pds.example:443/a"] {
            assert!(check_htu(htu, ours).is_err(), "{htu}");
        }
    }

    /// A list for so many, and so many of one session.
    fn list(most: usize, share: usize) -> Replays {
        Replays::new(&[7; 32], most, share)
    }

    /// The second was looked for until its SHA-256 began with the same four
    /// bytes as the first's, which took one processor 22 minutes.
    #[test]
    fn whoever_finds_a_name_that_hashes_like_anothers_has_nothing_from_it() {
        let own = "https://owner.example.com/app.json";
        let twin = "https://s.example.com/6339039248";
        let begins = |name: &str| sha256(name.as_bytes()).first_chunk::<4>().copied();
        assert_eq!(begins(own), begins(twin));
        let mut replays = list(64, 64);
        for n in 0..64 {
            let used = replays.first_use(1, 1, alone(twin.as_bytes()), &format!("{n}"));
            assert_eq!(used, Ok(()));
        }
        assert_eq!(replays.first_use(1, 1, alone(own.as_bytes()), "a"), Ok(()));
    }

    /// Somebody with one session.
    fn alone(id: &[u8]) -> (&[u8], &[u8]) {
        (id, id)
    }

    /// How many are remembered.
    fn held(replays: &Replays) -> usize {
        replays.seen.iter().map(|seen| seen.uses.len()).sum()
    }

    /// How many bytes there is room for uses in.
    fn room(replays: &Replays) -> usize {
        let uses = |seen: &Seen| seen.uses.capacity();
        replays.seen.iter().map(uses).sum::<usize>() * size_of::<(u64, u64)>()
    }

    #[test]
    fn a_proof_is_remembered_until_its_nonce_is_out_of_date() {
        let mut replays = list(100, 100);
        // The one nonce used in the minute before it was due, and after.
        assert_eq!(replays.first_use(5, 4, alone(b"s"), "a"), Ok(()));
        assert_eq!(replays.first_use(5, 5, alone(b"s"), "b"), Ok(()));
        assert_eq!(replays.first_use(5, 6, alone(b"s"), "c"), Ok(()));
        for jti in ["a", "b", "c"] {
            let again = replays.first_use(5, 6, alone(b"s"), jti);
            assert_eq!(again, Err(UseError::Again), "{jti}");
        }
        // A name is used once whatever nonce it comes with, by each session.
        assert_eq!(
            replays.first_use(6, 6, alone(b"s"), "a"),
            Err(UseError::Again)
        );
        assert_eq!(replays.first_use(5, 6, alone(b"t"), "a"), Ok(()));
        assert_eq!(replays.first_use(6, 6, alone(b"s"), "d"), Ok(()));
        // Two minutes on, nothing of it is kept and none of it is let by.
        for jti in ["a", "new"] {
            let late = replays.first_use(5, 7, alone(b"s"), jti);
            assert_eq!(late, Err(UseError::Late), "{jti}");
        }
        assert_eq!(
            replays.first_use(6, 7, alone(b"s"), "d"),
            Err(UseError::Again)
        );
        assert!(replays.seen.iter().all(|seen| seen.counter == 6));
    }

    #[test]
    fn a_request_that_looked_at_the_clock_first_and_came_last_is_no_way_round() {
        let mut replays = list(100, 100);
        assert_eq!(replays.first_use(5, 6, alone(b"s"), "a"), Ok(()));
        assert_eq!(replays.first_use(8, 7, alone(b"s"), "b"), Ok(()));
        // Used at minute 6, and sent again by one who read minute 6 as well
        // but was kept waiting until another request had cleared it away.
        assert_eq!(
            replays.first_use(5, 6, alone(b"s"), "a"),
            Err(UseError::Late)
        );
    }

    #[test]
    fn whoever_filled_it_has_to_wait_and_nothing_of_theirs_is_forgotten_for_it() {
        let mut replays = list(3, 3);
        for (counter, jti) in [(1, "a"), (2, "b"), (2, "c")] {
            assert_eq!(replays.first_use(counter, 1, (b"o", b"s"), jti), Ok(()));
        }
        // In another session of theirs no more than in this one.
        for id in [b"s", b"t"] {
            let more = replays.first_use(1, 1, (b"o", id), "d");
            assert_eq!(more, Err(UseError::Full));
        }
        for (counter, jti) in [(1, "a"), (2, "b"), (2, "c")] {
            let again = replays.first_use(counter, 1, (b"o", b"s"), jti);
            assert_eq!(again, Err(UseError::Again));
        }
        // Room again once the first one's nonce is out of date.
        assert_eq!(replays.first_use(2, 3, (b"o", b"s"), "d"), Ok(()));
        let more = replays.first_use(2, 3, (b"o", b"s"), "e");
        assert_eq!(more, Err(UseError::Full));
        let mut none = list(0, 0);
        assert_eq!(none.first_use(0, 0, alone(b"s"), "a"), Err(UseError::Full));
        let mut none = list(0, 1);
        assert_eq!(none.first_use(0, 0, alone(b"s"), "a"), Err(UseError::Full));
    }

    #[test]
    fn no_session_takes_more_than_its_share() {
        let mut replays = list(8, 3);
        // Its share is of all three nonces together.
        for (counter, jti) in [(1, "a"), (2, "b"), (3, "c")] {
            assert_eq!(replays.first_use(counter, 2, alone(b"s"), jti), Ok(()));
        }
        for counter in 1..=3 {
            let more = replays.first_use(counter, 2, alone(b"s"), "d");
            assert_eq!(more, Err(UseError::Full), "{counter}");
        }
        assert_eq!(
            replays.first_use(3, 2, alone(b"s"), "a"),
            Err(UseError::Again)
        );
        for id in [b"r", b"t"] {
            assert_eq!(replays.first_use(2, 2, alone(id), "d"), Ok(()));
        }
        assert_eq!(replays.first_use(3, 3, alone(b"s"), "d"), Ok(()));
        assert_eq!(
            replays.first_use(3, 3, alone(b"s"), "e"),
            Err(UseError::Full)
        );
    }

    #[test]
    fn whoever_fills_it_keeps_nobody_else_out() {
        let mut replays = list(6, 4);
        for (counter, id, jti) in [
            (1, b"x", "a"),
            (2, b"x", "b"),
            (2, b"x", "c"),
            (1, b"y", "a"),
            (2, b"y", "b"),
            (1, b"z", "a"),
        ] {
            assert_eq!(replays.first_use(counter, 1, alone(id), jti), Ok(()));
        }
        // It is full, and of `x` there is most. The oldest of that goes, and
        // all the rest is remembered.
        assert_eq!(replays.first_use(2, 1, alone(b"w"), "a"), Ok(()));
        for (id, jti) in [
            (b"x", "b"),
            (b"x", "c"),
            (b"y", "a"),
            (b"y", "b"),
            (b"z", "a"),
            (b"w", "a"),
        ] {
            let again = replays.first_use(2, 1, alone(id), jti);
            assert_eq!(again, Err(UseError::Again));
        }
        // Whoever has as much as anybody has to wait, and takes no other's.
        for id in [b"x", b"y"] {
            let more = replays.first_use(2, 1, alone(id), "d");
            assert_eq!(more, Err(UseError::Full));
        }
        assert_eq!(held(&replays), 6);
    }

    #[test]
    fn many_sessions_of_one_owner_count_as_one() {
        let mut replays = list(100, 20);
        // Somebody has fifty sessions, and two uses in each.
        for n in 0..100_u8 {
            let id = (&b"many"[..], &[n % 50][..]);
            assert_eq!(replays.first_use(1, 1, id, &format!("{n}")), Ok(()));
        }
        // Another has twenty, which is more than any of those sessions has.
        // All of them find room, and none is forgotten.
        let used = |replays: &mut Replays, n| {
            let id = (&b"one"[..], &b"s"[..]);
            replays.first_use(1, 1, id, &format!("{n}"))
        };
        for n in 0..20 {
            assert_eq!(used(&mut replays, n), Ok(()), "{n}");
        }
        for n in 0..20 {
            assert_eq!(used(&mut replays, n), Err(UseError::Again), "{n}");
        }
        assert_eq!(held(&replays), 100);
        // A session has its share and no more, whoever else has room.
        assert_eq!(used(&mut replays, 20), Err(UseError::Full));
    }

    #[test]
    fn eight_thousand_proofs_take_at_most_224_kib_and_give_it_back() {
        let fill = |shares: [usize; 3]| {
            let mut replays = list(8192, 2048);
            let mut i = 0;
            for (counter, share) in (9..).zip(shares) {
                for _ in 0..share {
                    // Four sessions, each as busy as one may be.
                    let id = (&b"one"[..], &[i as u8 % 4][..]);
                    let used = replays.first_use(counter, 10, id, &format!("{i}"));
                    assert_eq!(used, Ok(()), "{i}");
                    i += 1;
                }
            }
            replays
        };
        // All with one nonce, and spread so as to waste the most.
        let mut replays = fill([0, 8192, 0]);
        assert_eq!(room(&replays), 128 * 1024);
        assert_eq!(room(&fill([4097, 2049, 2046])), 224 * 1024);
        // Nor do they take more when others make them give way, each nonce's
        // in turn.
        let mut crowded = fill([4097, 2049, 2046]);
        for i in 0..20_000_u32 {
            let who = [b'a' + (i % 5) as u8];
            let used = crowded.first_use(9 + u64::from(i / 7000), 10, alone(&who), &format!("{i}"));
            assert!(matches!(used, Ok(()) | Err(UseError::Full)), "{i}");
            assert!(room(&crowded) <= 224 * 1024, "{i}: {}", room(&crowded));
            assert_eq!(held(&crowded), 8192, "{i}");
        }
        assert_eq!(replays.first_use(12, 12, alone(b"s"), "a"), Ok(()));
        assert!(room(&replays) <= 64, "{}", room(&replays));
    }
}
