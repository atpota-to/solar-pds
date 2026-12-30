//! What signing in with OAuth remembers between requests.
//!
//! None of it is needed after a restart. What a restart ends is a request
//! not yet approved, a page left open, and every nonce, and a client makes
//! each of those again by itself.
//!
//! Each part has a lock of its own, held for as long as it takes to look
//! something up. None is held while another is taken, while the store is
//! waited for, or while another server is asked.

use super::clients::{self, Documents};
use super::desk;
use super::directory::Directory;
use super::outside::{FOR_SERVICES, Network, Outside, Said, SpaceTurns, Turns};
use super::pages::Tries;
use super::sets::{self, Sets};
use super::types::Types;
use super::{hold, unix_micros};
use crate::respond::{Failure, Proved, Response};
use crate::serve::Keeping;
use crate::space::SpaceMemory;
use solarpds_oauth::dpop::{self, Nonces, Replays, UseError};
use solarpds_oauth::session::{Hour, Recall, Seen};
use solarpds_oauth::tokens::{Kept, SessionId, Start};
use solarpds_store::Store;
use std::borrow::Cow;
use std::sync::Mutex;
use std::time::Instant;

/// The most proofs remembered, each until its nonce is too old to be used
/// again, three minutes at the most. That many come at 45 requests a second.
/// When there are more, the account that has the most there loses its oldest.
const MOST_PROOFS: usize = 8192;
/// The most of one session.
const SESSION_PROOFS: usize = 2048;

/// What is remembered between requests. The parts others use are named
/// here, and what each is for is said where it is made.
pub(crate) struct Memory {
    /// Where this server is, `https://` and its name: what its tokens and
    /// its answers say they are from, and where a proof must say it goes.
    pub(crate) origin: String,
    /// This server's DID, which its access tokens are for.
    pub(super) audience: String,
    /// The keys of codes and tokens, made from a secret in the store. They
    /// have to be good after a restart.
    pub(super) kept: Kept,
    /// The keys of what need not be, made from a secret that is new at each
    /// start and never written down. Whoever has a copy of the store cannot
    /// make these.
    pub(super) start: Start,
    /// The nonces a proof must have one of.
    pub(super) nonces: Nonces,
    /// The proofs used.
    replays: Mutex<Replays>,
    /// How far each session's client is known to have got.
    pub(super) seen: Mutex<Seen>,
    /// The assertions used, by anyone who has a client.
    pub(super) assertions: Mutex<Replays>,
    /// Those that came with a session, which strangers cannot add to, counted
    /// for its account.
    pub(super) session_assertions: Mutex<Replays>,
    /// The documents of clients.
    pub(super) documents: Mutex<Documents>,
    /// The permission sets others publish.
    pub(super) sets: Mutex<Sets>,
    /// What the types of space that others publish are for.
    pub(super) types: Mutex<Types>,
    /// Who is asking other servers at this moment.
    pub(super) turns: Turns,
    /// The same for what spaces need.
    pub(super) space_turns: SpaceTurns,
    /// The same for finding the services that apps name.
    pub(super) service_turns: Turns,
    /// What is remembered about spaces.
    pub(crate) spaces: SpaceMemory,
    /// The codes of authenticator apps that were typed.
    pub(super) codes: Mutex<Tries>,
    /// What the log has been told of servers that could not be reached.
    pub(super) said: Mutex<Said>,
    /// Held while a JSON body is parsed, or a long proof or assertion.
    /// Thirty-two kilobytes of it can come to a megabyte of small pieces, and
    /// a DID document, which may be twice as long, to two. There is room for
    /// that once.
    pub(crate) parsing: Mutex<()>,
    /// The way to other servers.
    pub(crate) outside: Box<dyn Outside>,
    /// The PLC directory, which DIDs are looked up at.
    pub(crate) directory: Directory,
    /// Where copies of the store go, and what became of the last.
    pub(crate) keeping: Keeping,
    /// When this server started, by a clock that is never set.
    began: Instant,
    /// How long a test has had go by at once, in milliseconds.
    #[cfg(test)]
    skipped_ms: std::sync::atomic::AtomicU64,
    /// The newest time the store had written down when it was last found to
    /// be ahead of what this says, and how long the server had been up.
    newest: Mutex<(u64, u64)>,
}

impl Memory {
    /// The memory of a server at `hostname`, with the secret its store keeps
    /// and one that is new.
    pub(crate) fn new(hostname: &str, kept: &[u8; 32], start: &[u8; 32]) -> Memory {
        let start = Start::new(start);
        Memory {
            origin: format!("https://{}", hostname.to_ascii_lowercase()),
            audience: format!("did:web:{hostname}"),
            kept: Kept::new(kept),
            nonces: Nonces::new(start.nonce_key()),
            replays: Mutex::new(Replays::new(start.used_key(), MOST_PROOFS, SESSION_PROOFS)),
            seen: Mutex::new(Seen::new()),
            assertions: Mutex::new(desk::assertions(start.used_key())),
            session_assertions: Mutex::new(desk::assertions(start.used_key())),
            start,
            documents: Mutex::new(clients::documents()),
            sets: Mutex::new(sets::none()),
            types: Mutex::new(sets::none()),
            turns: Turns::new(),
            space_turns: SpaceTurns::new(),
            service_turns: Turns::within(FOR_SERVICES),
            spaces: SpaceMemory::new(),
            codes: Mutex::default(),
            said: Mutex::new(Said::new()),
            parsing: Mutex::new(()),
            outside: Box::new(Network),
            directory: Directory::usual(),
            keeping: Keeping::default(),
            began: Instant::now(),
            #[cfg(test)]
            skipped_ms: std::sync::atomic::AtomicU64::new(0),
            newest: Mutex::new((0, 0)),
        }
    }

    /// The time since this server started, in milliseconds. It goes by a
    /// clock that nobody sets, so what is timed by it is not upset when a
    /// board learns the time of day an hour after it has started.
    pub(crate) fn now_ms(&self) -> u64 {
        let ms = u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX);
        #[cfg(test)]
        let ms = ms + self.skipped_ms.load(std::sync::atomic::Ordering::SeqCst);
        ms
    }

    /// Has so many milliseconds go by at once.
    #[cfg(test)]
    pub(crate) fn skip_ms(&self, ms: u64) {
        self.skipped_ms
            .fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }

    /// The time to judge ages by, in microseconds since 1970: the wall
    /// clock's, or the newest time the store has written down and what has
    /// passed since that was found, if that is later.
    ///
    /// A board with no clock of its own can wake in 1970, and one whose clock
    /// was once ahead has things written down that have yet to happen. Either
    /// way time does not run backwards for a session. It does not stand still
    /// either, waiting for the clock to catch up: nothing would grow old.
    pub(crate) fn time(&self, store: &Store) -> Result<u64, solarpds_store::Error> {
        Ok(self.hour(store)?.now)
    }

    /// The same, and whether the wall clock is behind what is written down.
    pub(crate) fn hour(&self, store: &Store) -> Result<Hour, solarpds_store::Error> {
        let written = store.oauth_newest()?;
        let up = self.now_ms().saturating_mul(1000);
        let mut newest = hold(&self.newest);
        let running = newest.0.saturating_add(up.saturating_sub(newest.1));
        let latest = if written > running {
            *newest = (written, up);
            written
        } else {
            running
        };
        let wall = unix_micros();
        Ok(Hour {
            now: latest.max(wall),
            behind: wall < written,
        })
    }

    /// What is remembered of a session.
    pub(crate) fn recall(&self, session: &SessionId) -> Recall {
        hold(&self.seen).recall(session, self.now_ms())
    }

    /// Lets some time go by, for a test that cannot wait for it.
    #[cfg(test)]
    pub(crate) fn pass(&mut self, time: std::time::Duration) {
        self.began = self.began.checked_sub(time).unwrap_or(self.began);
    }

    /// The nonce for a client's next proof.
    pub(super) fn nonce(&self) -> String {
        self.nonces.current(self.now_ms())
    }

    /// Remembers that `session`, which is of the account `did`, used the proof
    /// called `jti`, whose nonce was of the minute `counter`, or says why it is
    /// not to be used.
    pub(super) fn first_use(
        &self,
        (did, session): (&str, &SessionId),
        jti: &str,
        counter: u64,
    ) -> Result<(), UseError> {
        let now = dpop::counter(self.now_ms());
        hold(&self.replays).first_use(counter, now, (did.as_bytes(), session.as_bytes()), jti)
    }

    /// The same for a request to `/xrpc/`, with the refusal as that writes
    /// one. It says that the proof is no good, and not that the token is:
    /// told that, a client would refresh and send the same write a second
    /// time.
    pub(crate) fn use_proof(&self, proved: &Proved) -> Result<(), Failure> {
        self.first_use((&proved.did, &proved.session), &proved.jti, proved.counter)
            .map_err(|why| {
                let (status, error) = match why {
                    UseError::Again => (401, "invalid_dpop_proof"),
                    UseError::Late => (401, "use_dpop_nonce"),
                    UseError::Full => (429, "RateLimitExceeded"),
                };
                Failure::new(status, error, why.to_string())
            })
    }

    /// Remembers that the client of `session` has used a token of
    /// `generation`, so that it has no more use for an earlier one.
    pub(crate) fn seen(&self, session: &SessionId, generation: u32) {
        hold(&self.seen).note(*session, generation);
    }

    /// Puts on the answer to a client that uses DPoP what it needs from
    /// every one: the nonce for its next proof, leave for a script to read
    /// it, and word to anything on the way that the answer is for whoever
    /// sent that token alone.
    pub(crate) fn mark(&self, response: &mut Response) {
        let headers = &mut response.headers;
        let mut put = |name: &'static str, value: Cow<'static, str>| {
            if !headers.iter().any(|(there, _)| *there == name) {
                headers.push((name, value));
            }
        };
        put("dpop-nonce", self.nonce().into());
        put("cache-control", "private".into());
        add(headers, "access-control-expose-headers", EXPOSED);
        add(headers, "vary", "Authorization");
    }
}

/// Adds `value`, a list, to a header that is one, short of what it has
/// already, or puts the header there. A header sent twice would mean the
/// same, and not every client reads it so.
pub(crate) fn add(
    headers: &mut Vec<(&'static str, Cow<'static, str>)>,
    name: &'static str,
    value: &'static str,
) {
    match headers.iter_mut().find(|(there, _)| *there == name) {
        Some((_, there)) => {
            let has = |word: &str| {
                there
                    .split(',')
                    .any(|given| given.trim().eq_ignore_ascii_case(word.trim()))
            };
            let more: Vec<&str> = value.split(", ").filter(|word| !has(word)).collect();
            if !more.is_empty() {
                *there = format!("{there}, {}", more.join(", ")).into();
            }
        }
        None => headers.push((name, value.into())),
    }
}

/// Only that it is there: what is in it is keys, and what people do.
impl std::fmt::Debug for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Memory").finish_non_exhaustive()
    }
}

/// The headers a script on another site may read, besides the few that any
/// may.
pub(crate) const EXPOSED: &str = "DPoP-Nonce, Retry-After, WWW-Authenticate";
