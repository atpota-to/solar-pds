//! What is remembered between requests about spaces.
//!
//! None of it is needed after a restart, and all of it is made of what
//! strangers sent, so every part has an end: a number of entries, a size for
//! each, and a time after which each goes. Whoever fills a part can only make
//! this server do more work, or turn away more of what comes from them.
//!
//! Each part has a lock of its own, held for as long as it takes to look
//! something up, and never while another is taken, the store is waited for
//! or another server is asked. Whoever has the store may take one: that a
//! token is used up is put down with the store in hand, so that nobody else
//! uses it meanwhile. The archives that are being given out are the one
//! exception, and [`Archives`] says what it is. Times in milliseconds are by
//! the clock of [`crate::oauth::Memory::now_ms`], which nobody sets. Times in
//! seconds are the time of day, which is what a token has.

use super::identities::Identities;
use super::moving::Intakes;
use super::whole::Archives;
use crate::oauth::hold;
use solarpds_drisl::sha256;
use solarpds_space::{CLOCK_SKEW_SECS, MAX_DELEGATION_SECS};
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::Mutex;

/// A minute, in milliseconds.
const MINUTE_MS: u64 = 60 * 1000;
/// An hour.
const HOUR_MS: u64 = 60 * MINUTE_MS;
/// A day.
const DAY_MS: u64 = 24 * HOUR_MS;

/// What is remembered between requests about spaces.
pub(crate) struct SpaceMemory {
    /// Who other people are: see [`super::identities`].
    pub(super) identities: Mutex<Identities>,
    /// The credentials shown lately and found good.
    pub(super) uses: Mutex<Uses>,
    /// How often each server had word of a repo.
    pub(super) writes: Mutex<Counts>,
    /// How often each had word of credentials taken back. They are counted
    /// apart, so that no crowd of the others keeps one of these out.
    pub(super) revocations: Mutex<Counts>,
    /// The archives that are being taken in.
    pub(super) intakes: Intakes,
    /// The large archives that are being given out.
    pub(super) archives: Archives,
    /// The tokens that are good once, and were used.
    once: Mutex<Once>,
    /// The credentials taken back that could not be written down.
    revoked: Mutex<Revoked>,
    /// Those taken back for spaces that nobody here has a repo in, by who took
    /// them back and by space and credential. Somebody here may write there
    /// before they end. They are never written down, since anybody can be the
    /// authority of a space by saying so, and so a restart forgets them.
    ahead: Mutex<Vec<Named>>,
    /// The accounts here that were refused something because their spaces are
    /// not on, each as [`short`] has it: the log has a line about each of them.
    /// They are this server's own accounts and no stranger's, and still there
    /// are never more than [`MOST_OFF`].
    off: Mutex<BTreeSet<u64>>,
    /// The time of day a test has set, in seconds, or 0 if none has.
    #[cfg(test)]
    pub(super) clock: std::sync::atomic::AtomicU64,
    /// How many credentials were taken apart and had the signature of their
    /// request checked, for a test to count.
    #[cfg(test)]
    pub(super) checks: std::sync::atomic::AtomicU64,
    /// What tells other servers from this one, for a test to look into.
    #[cfg(test)]
    pub(super) notifier: std::sync::OnceLock<super::Notifier>,
}

impl SpaceMemory {
    /// Nothing remembered.
    pub(crate) fn new() -> SpaceMemory {
        SpaceMemory {
            identities: Mutex::new(Identities::new()),
            uses: Mutex::new(Uses::new()),
            writes: Mutex::new(Counts::new()),
            revocations: Mutex::new(Counts::new()),
            intakes: Intakes::new(),
            archives: Archives::new(),
            once: Mutex::new(Once::new()),
            revoked: Mutex::new(Revoked::new()),
            ahead: Mutex::new(Vec::new()),
            off: Mutex::default(),
            #[cfg(test)]
            clock: std::sync::atomic::AtomicU64::new(0),
            #[cfg(test)]
            checks: std::sync::atomic::AtomicU64::new(0),
            #[cfg(test)]
            notifier: std::sync::OnceLock::new(),
        }
    }

    /// The time of day, in seconds, for the times in a token of someone
    /// else's. No such token is looked at while this may be hours behind.
    pub(crate) fn now_secs(&self) -> u64 {
        #[cfg(test)]
        {
            let set = self.clock.load(std::sync::atomic::Ordering::SeqCst);
            if set > 0 {
                return set;
            }
        }
        crate::oauth::unix_secs()
    }

    /// The same in microseconds, for what is written down.
    pub(super) fn now_micros(&self) -> u64 {
        #[cfg(test)]
        if self.clock.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            return self.now_secs().saturating_mul(1_000_000);
        }
        crate::oauth::unix_micros()
    }

    /// Says why a token which is good once is not to be used, if it is not.
    /// `up_ms` is how long this server has been up. It is asked when the token
    /// is known to be good: until then anyone could have made it. `known` says
    /// whether it was shown for somebody who is known in the space.
    pub(super) fn is_unused(
        &self,
        used: &Used<'_>,
        known: bool,
        up_ms: u64,
    ) -> Result<(), NotOnce> {
        let now_secs = self.now_secs();
        hold(&self.once).is_unused(used, known, up_ms, now_secs)
    }

    /// Remembers that a token was used. Whoever does so has the store, and
    /// has had it since they asked whether it was.
    pub(super) fn use_up(&self, used: &Used<'_>, known: bool) {
        hold(&self.once).keep(used, known);
    }

    /// Remembers that credentials for a space were taken back, for when that
    /// cannot be written down. They are refused from now on. Returns whether
    /// there was room for all of them.
    pub(crate) fn revoke(&self, space: &str, jtis: &[&str], now_ms: u64) -> bool {
        let mut revoked = hold(&self.revoked);
        // Every one that fits is kept, also when not all do.
        let left_out = jtis
            .iter()
            .filter(|jti| !revoked.put(space, jti, now_ms))
            .count();
        left_out == 0
    }

    /// Notes that something was refused to an account here because its spaces
    /// are not on. Returns whether it is the first time since the start, which
    /// is when the log says so: an app that tries again and again does not fill
    /// it.
    pub(super) fn first_off(&self, did: &str) -> bool {
        let mut off = hold(&self.off);
        off.len() < MOST_OFF && off.insert(short(&[did]))
    }

    /// Remembers that the authority of a space that nobody here has a repo in
    /// has taken credentials back. Returns whether there was room for all of
    /// them. Those that fit are kept, and none that it took back before goes to
    /// make room.
    ///
    /// When there are as many as can be the oldest goes of another authority
    /// that has more, though it was told that this one is remembered. Else five
    /// of them could keep all others from being heard for an hour.
    pub(super) fn revoke_ahead(&self, by: &str, space: &str, jtis: &[&str], now_ms: u64) -> bool {
        let by = short(&[by]);
        let mut ahead = hold(&self.ahead);
        ahead.retain(|(.., until)| *until > now_ms);
        let mut all = true;
        for jti in jtis {
            let what = short(&[space, jti]);
            ahead.retain(|(who, there, _)| (*who, *there) != (by, what));
            let own = ahead.iter().filter(|(who, ..)| *who == by).count();
            if own < MOST_AHEAD_OF_ONE && (ahead.len() < MOST_AHEAD || make_way(&mut ahead, own)) {
                ahead.push((by, what, now_ms.saturating_add(REVOKED_LASTS_MS)));
            } else {
                all = false;
            }
        }
        all
    }

    /// Whether a credential is one of either.
    pub(super) fn is_revoked(&self, space: &str, jti: &str, now_ms: u64) -> bool {
        if hold(&self.revoked).has(space, jti, now_ms) {
            return true;
        }
        let ahead = hold(&self.ahead);
        if ahead.is_empty() {
            return false;
        }
        let what = short(&[space, jti]);
        let mut all = ahead.iter();
        all.any(|(_, there, until)| *there == what && *until > now_ms)
    }
}

/// How many accounts the log can say are not on. A server has a handful.
const MOST_OFF: usize = 1024;

/// A name as the tables here keep it: the first eight bytes of the hash of
/// its parts, each with its length before it.
pub(super) fn short(parts: &[&str]) -> u64 {
    let [a, b, c, d, e, f, g, h, ..] = joined(parts);
    u64::from_be_bytes([a, b, c, d, e, f, g, h])
}

/// The hash of several texts. Each goes with its length before it, so that no
/// two lists of texts come to the same bytes.
pub(super) fn joined(parts: &[&str]) -> [u8; 32] {
    let mut bytes = Vec::with_capacity(parts.iter().map(|part| part.len() + 8).sum());
    for part in parts {
        bytes.extend_from_slice(&(part.len() as u64).to_be_bytes());
        bytes.extend_from_slice(part.as_bytes());
    }
    sha256(&bytes)
}

/// How many uses of a credential are remembered.
const MOST_USES: usize = 128;
/// How long one is, in milliseconds. After that its issuer's key is looked at
/// again, which may have changed.
const USE_LASTS_MS: u64 = 10 * MINUTE_MS;
/// The most bytes of names one may have. A longer one is good and is checked
/// anew each time.
const MOST_NAMES: usize = 512;

/// What a credential that was shown says, as far as it is asked again each
/// time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shown {
    /// The space it is for.
    pub space: String,
    /// Whom it was shown to, as whoever holds it signed.
    pub audience: String,
    /// What it is taken back by.
    pub jti: String,
    /// When it ends, in seconds.
    pub exp: u64,
}

/// The uses of credentials found good lately, by the hash of the headers that
/// make one. A client signs once for each repo and sends the same headers for
/// as long as the credential lasts, so nearly every request of someone who
/// keeps a copy of a space is one of these, and costs a hash where the first
/// took two checks of a signature.
pub(super) struct Uses {
    /// Each with its hash, when it was found good and when it was last seen.
    entries: Vec<([u8; 32], Shown, u64, u64)>,
}

impl Uses {
    /// None.
    const fn new() -> Uses {
        Uses {
            entries: Vec::new(),
        }
    }

    /// What was found of the use with this hash, if it is still to be gone by.
    pub(super) fn find(&mut self, hash: &[u8; 32], now_ms: u64, now_secs: u64) -> Option<Shown> {
        self.entries.retain(|(_, shown, since, _)| {
            now_ms.saturating_sub(*since) < USE_LASTS_MS
                && now_secs.saturating_sub(CLOCK_SKEW_SECS) < shown.exp
        });
        let found = self.entries.iter_mut().find(|(there, ..)| there == hash)?;
        found.3 = now_ms;
        Some(found.1.clone())
    }

    /// Remembers a use that was found good at `now_ms`. The one not seen for
    /// longest makes room.
    pub(super) fn keep(&mut self, hash: [u8; 32], shown: Shown, now_ms: u64) {
        if shown.space.len() + shown.audience.len() + shown.jti.len() > MOST_NAMES {
            return;
        }
        self.entries.retain(|(there, ..)| *there != hash);
        if self.entries.len() >= MOST_USES
            && let Some(at) = least(&self.entries, |(.., seen)| *seen)
        {
            self.entries.swap_remove(at);
        }
        self.entries.push((hash, shown, now_ms, now_ms));
    }
}

/// Where the entry is that `by` gives the least for.
fn least<T, K: Ord>(entries: &[T], by: impl Fn(&T) -> K) -> Option<usize> {
    let all = entries.iter().enumerate();
    all.min_by_key(|(_, entry)| by(entry)).map(|(at, _)| at)
}

/// The notices of one issuer taken in an hour.
const ISSUER_HOUR: u32 = 1500;
/// Those taken in a day.
const ISSUER_DAY: u32 = 10_000;
/// The notices of one space taken in an hour from strangers: people of whom
/// nothing here knows that they belong there.
const SPACE_HOUR: u32 = 600;
/// How much of that may come from one issuer, so that it takes a crowd to
/// leave a space no room for newcomers.
const STRANGER_HOUR: u32 = 60;
/// How much of it from one network, so that a crowd behind one address is not
/// enough either. A large server is one network, with all who live there, and
/// what it sends about one space is not held against it at the next.
const NETWORK_HOUR: u32 = 300;
/// The notices of one space taken in an hour from those who write there and
/// are on no list. Over that only those are heard who sent less than
/// [`STRANGER_HOUR`].
const WRITERS_HOUR: u32 = 6000;
/// How many issuers are counted at once, how many spaces, and how many networks
/// at one space each.
const MOST_COUNTED: usize = 256;

/// How many there were since a count began.
#[derive(Debug, Clone, Copy, Default)]
struct Window {
    /// When it began.
    began_ms: u64,
    /// How many since.
    n: u32,
}

impl Window {
    /// Whether there have been as many as there may be in `lasts_ms`.
    fn full(&self, most: u32, lasts_ms: u64, now_ms: u64) -> bool {
        self.n >= most && now_ms.saturating_sub(self.began_ms) < lasts_ms
    }

    /// The same, as how many milliseconds it is until there may be more.
    fn wait(&self, most: u32, lasts_ms: u64, now_ms: u64) -> Option<u64> {
        let since = now_ms.saturating_sub(self.began_ms);
        self.full(most, lasts_ms, now_ms)
            .then(|| lasts_ms.saturating_sub(since))
    }

    /// Counts one more, from the beginning if the last count is over.
    fn count(&mut self, lasts_ms: u64, now_ms: u64) {
        self.add(1, lasts_ms, now_ms);
    }

    /// Counts `n` more.
    fn add(&mut self, n: u32, lasts_ms: u64, now_ms: u64) {
        if self.n == 0 || now_ms.saturating_sub(self.began_ms) >= lasts_ms {
            *self = Window {
                began_ms: now_ms,
                n: 0,
            };
        }
        self.n = self.n.saturating_add(n);
    }
}

/// What was counted for one issuer, for one space or for one network there.
#[derive(Default)]
struct Count {
    /// Which, by [`short`].
    who: u64,
    /// In the hour. Of a space and a network it is only what strangers sent.
    hour: Window,
    /// In the day, of an issuer.
    day: Window,
    /// In the hour, of those who are on no list: of an issuer, what it sent
    /// as a stranger, and of a space, what came from those who write there.
    unlisted: Window,
}

/// Someone who sent word of a write in a space whose list they are not on, or
/// in one that is not here.
#[derive(Debug, Clone, Copy)]
pub(super) struct Unlisted<'n> {
    /// Their DID.
    pub issuer: &'n str,
    /// The space, there or not.
    pub space: &'n str,
    /// Whether they are known to write there.
    pub writes: bool,
    /// The network it came from, if that is known.
    pub from: Option<IpAddr>,
}

/// How many notices came, and from whom. Only those are counted whose
/// signature is good, so nobody can use up what someone else may send.
///
/// What is sent about a space takes room from nobody but that space and whoever
/// sent it. Any count that all spaces share, or that all those share which are
/// not here, could be filled by naming some that never were: it would keep
/// strangers out of every space here, or tell which are. The three there are for
/// each notice go by what the notice says and by nothing else, and so say nothing
/// of whether the space is here.
pub(super) struct Counts {
    /// By issuer.
    issuers: Vec<Count>,
    /// By space, of the notices of those who are on no list.
    spaces: Vec<Count>,
    /// By network and space, of the notices of strangers. Each has a table of
    /// its own, so that no notice pushes out by one name what it is counted with
    /// by another.
    networks: Vec<Count>,
}

impl Counts {
    /// None.
    const fn new() -> Counts {
        Counts {
            issuers: Vec::new(),
            spaces: Vec::new(),
            networks: Vec::new(),
        }
    }

    /// Whether an issuer has sent as many as it may for now.
    #[cfg(test)]
    pub(super) fn is_over(&self, issuer: &str, now_ms: u64) -> bool {
        self.wait(issuer, now_ms).is_some()
    }

    /// In how many seconds an issuer that has sent as many as it may is to
    /// come back, an hour at the most. `None` if it may send more now.
    pub(super) fn wait(&self, issuer: &str, now_ms: u64) -> Option<u64> {
        let count = there(&self.issuers, short(&[issuer]))?;
        all_over(&[
            count.hour.wait(ISSUER_HOUR, HOUR_MS, now_ms),
            count.day.wait(ISSUER_DAY, DAY_MS, now_ms),
        ])
    }

    /// The same for anyone of whom nothing is known but that they name this
    /// space, there or not.
    pub(super) fn wait_of_strangers(&self, space: &str, now_ms: u64) -> Option<u64> {
        all_over(&[self.space_full(space, now_ms)])
    }

    /// The same in milliseconds.
    fn space_full(&self, space: &str, now_ms: u64) -> Option<u64> {
        let count = there(&self.spaces, short(&[space]))?;
        count.hour.wait(SPACE_HOUR, HOUR_MS, now_ms)
    }

    /// Counts a notice whose signature is good. For one of a stranger, of
    /// whom nothing here knows that they belong in the space, `stranger_in`
    /// is that space, there or not. Returns whether it may go on: strangers
    /// have less room than those who are known.
    pub(super) fn count(&mut self, issuer: &str, stranger_in: Option<&str>, now_ms: u64) -> bool {
        if let Some(issuer) = entry(&mut self.issuers, short(&[issuer]), now_ms) {
            issuer.hour.count(HOUR_MS, now_ms);
            issuer.day.count(DAY_MS, now_ms);
        }
        let Some(space) = stranger_in else {
            return true;
        };
        if self.space_full(space, now_ms).is_some() {
            return false;
        }
        if let Some(space) = entry(&mut self.spaces, short(&[space]), now_ms) {
            space.hour.count(HOUR_MS, now_ms);
        }
        true
    }

    /// Counts word of a write by someone who is on no list, once its signature
    /// was found good. If it may not go on, returns in how many seconds they
    /// are to come back.
    pub(super) fn count_unlisted(&mut self, sent: &Unlisted<'_>, now_ms: u64) -> Option<u64> {
        if sent.writes {
            return self.count_writer(sent, now_ms);
        }
        let who = short(&[sent.issuer]);
        let network = sent.from;
        let network = network.map(|from| short(&[&from.to_string(), sent.space]));
        let wait = all_over(&[
            self.space_full(sent.space, now_ms),
            there(&self.issuers, who)
                .and_then(|count| count.unlisted.wait(STRANGER_HOUR, HOUR_MS, now_ms)),
            network
                .and_then(|network| there(&self.networks, network))
                .and_then(|count| count.hour.wait(NETWORK_HOUR, HOUR_MS, now_ms)),
        ]);
        if wait.is_some() {
            self.count(sent.issuer, None, now_ms);
            return wait;
        }
        self.count(sent.issuer, Some(sent.space), now_ms);
        if let Some(issuer) = entry(&mut self.issuers, who, now_ms) {
            issuer.unlisted.count(HOUR_MS, now_ms);
        }
        if let Some(network) = network.and_then(|who| entry(&mut self.networks, who, now_ms)) {
            network.hour.count(HOUR_MS, now_ms);
        }
        None
    }

    /// The same for someone who writes in the space already. What they all
    /// may send is a lot, and whoever sends little is heard over that too.
    fn count_writer(&mut self, sent: &Unlisted<'_>, now_ms: u64) -> Option<u64> {
        let theirs = there(&self.issuers, short(&[sent.issuer]))
            .and_then(|count| count.hour.wait(STRANGER_HOUR, HOUR_MS, now_ms));
        let all = there(&self.spaces, short(&[sent.space]))
            .and_then(|count| count.unlisted.wait(WRITERS_HOUR, HOUR_MS, now_ms));
        self.count(sent.issuer, None, now_ms);
        if let (Some(theirs), Some(all)) = (theirs, all) {
            return all_over(&[Some(theirs.min(all))]);
        }
        if let Some(space) = entry(&mut self.spaces, short(&[sent.space]), now_ms) {
            space.unlisted.count(HOUR_MS, now_ms);
        }
        None
    }
}

/// How many MiB of large archives are written in an hour for one network. Those
/// that are being made when that is reached are still finished, however large they
/// are, since how large is known only then. There are no more of them at once than
/// places for long answers.
const ARCHIVES_HOUR: u32 = 1024;

/// What a network is called in a table of counts. All those are one of which it
/// is not known which they are.
pub(super) fn network(from: Option<IpAddr>) -> u64 {
    short(&[&from.map_or_else(String::new, |from| from.to_string())])
}

/// How much was written to the disk for each network, in archives that are too
/// large to be put together in memory. Whoever asks for one has a credential,
/// which says nothing of who they are, and so this is by network alone.
pub(super) struct Written(Vec<Count>);

impl Written {
    /// Nothing.
    pub(super) const fn new() -> Written {
        Written(Vec::new())
    }

    /// In how many seconds a network that has had as much written as it may is
    /// to come back. `None` if there may be more now.
    pub(super) fn wait(&self, network: u64, now_ms: u64) -> Option<u64> {
        let count = there(&self.0, network)?;
        all_over(&[count.hour.wait(ARCHIVES_HOUR, HOUR_MS, now_ms)])
    }

    /// Counts what was written for a network.
    pub(super) fn count(&mut self, network: u64, bytes: u64, now_ms: u64) {
        let mib = u32::try_from(bytes.div_ceil(1024 * 1024)).unwrap_or(u32::MAX);
        if let Some(network) = entry(&mut self.0, network, now_ms) {
            network.hour.add(mib, HOUR_MS, now_ms);
        }
    }
}

/// The count of this name, if there is one.
fn there(counts: &[Count], who: u64) -> Option<&Count> {
    counts.iter().find(|count| count.who == who)
}

/// When all of these waits are over, in whole seconds and never none, or an
/// hour if that is longer: by then somebody who is told to come back tomorrow
/// may have been forgotten here.
fn all_over(waits: &[Option<u64>]) -> Option<u64> {
    let longest = waits.iter().flatten().max()?;
    Some(longest.div_ceil(1000).clamp(1, HOUR_MS / 1000))
}

/// The count of this name, which is a new one if there is none. When there are
/// too many the one that has counted least that day goes, so that a crowd of
/// names that each came once does not push out one that has come a lot.
fn entry(counts: &mut Vec<Count>, who: u64, now_ms: u64) -> Option<&mut Count> {
    counts.retain(|count| {
        let lasts = |window: &Window, lasts_ms: u64| {
            window.n > 0 && now_ms.saturating_sub(window.began_ms) < lasts_ms
        };
        lasts(&count.hour, HOUR_MS) || lasts(&count.unlisted, HOUR_MS) || lasts(&count.day, DAY_MS)
    });
    let at = match counts.iter().position(|count| count.who == who) {
        Some(at) => at,
        None => {
            let came = |c: &Count| c.day.n.max(c.hour.n).max(c.unlisted.n);
            let since = |c: &Count| c.hour.began_ms.max(c.unlisted.began_ms);
            if counts.len() >= MOST_COUNTED
                && let Some(at) = least(counts, |c| (came(c), since(c)))
            {
                counts.swap_remove(at);
            }
            counts.push(Count {
                who,
                ..Count::default()
            });
            counts.len() - 1
        }
    };
    counts.get_mut(at)
}

/// What a token that is good once is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Single {
    /// An account's word that an app acts for it.
    Delegation,
    /// An app's word for who it is.
    Attestation,
}

/// A use of a token that is good once, by what tells it from every other.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Used<'t> {
    /// What it is.
    pub kind: Single,
    /// Who made it: an account's DID, or an app's id.
    pub issuer: &'t str,
    /// What they called it.
    pub jti: &'t str,
    /// When they made it, in seconds, if it says.
    pub iat: Option<u64>,
    /// When it ends, in seconds.
    pub exp: u64,
}

impl Used<'_> {
    /// Whose it is and what it is called, as they are kept.
    fn short(&self) -> (u64, u64) {
        let kind = match self.kind {
            Single::Delegation => "delegation",
            Single::Attestation => "attestation",
        };
        (short(&[kind, self.issuer]), short(&[self.jti]))
    }
}

/// Why a token that is good once is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotOnce {
    /// It was used.
    Again,
    /// It may have been, before this server started: what was used then is
    /// not remembered. One made anew is good.
    Perhaps,
    /// It lasts for longer than it could be remembered.
    TooLong,
    /// Too many have been used, of whoever made it or of people who are known.
    TooMany,
}

/// The longest that a token used once may still have to live, in seconds. The
/// clocks may differ by [`CLOCK_SKEW_SECS`] besides.
const ONCE_LASTS_SECS: u64 = MAX_DELEGATION_SECS;
/// How many tokens used once are remembered.
const MOST_ONCE: usize = 4096;
/// The most of one account's.
const MOST_OF_ACCOUNT: usize = 128;
/// The most of one app's, which has those of all who use it.
const MOST_OF_APP: usize = 1024;

/// The tokens that are good once and were used, each until it would not be
/// good any more. A token is used when its reader is given a credential, and
/// by nothing else. So whoever may not read a space adds nothing here, and one
/// that was refused is looked at anew when it is shown again, which may have
/// the space's app asked again.
///
/// What anybody may add to is filled by somebody sooner or later, as this can
/// be where a space is open to all. So each issuer has a share. And those of
/// people who are known in the space are kept apart: while there is one of
/// anybody else, that one makes way when there is no more room, the oldest of
/// whoever has the most. A stranger could then use it a second time, if more
/// than four thousand were given a credential in the few minutes it is good
/// for. That is less than what it would come to to refuse whoever comes next.
struct Once {
    /// Those of people who are known, and of the apps they came with.
    known: Vec<Named>,
    /// Those of everybody else.
    others: Vec<Named>,
}

/// One of a list that is kept in the order its entries came: whose it is and
/// what it is called, each as [`short`] has it, and when it goes. Of a token
/// that was used it is the kind and the issuer whose it is.
type Named = (u64, u64, u64);

impl Once {
    /// None.
    const fn new() -> Once {
        Once {
            known: Vec::new(),
            others: Vec::new(),
        }
    }

    /// See [`SpaceMemory::is_unused`].
    fn is_unused(
        &mut self,
        used: &Used<'_>,
        known: bool,
        up_ms: u64,
        now_secs: u64,
    ) -> Result<(), NotOnce> {
        let longest = ONCE_LASTS_SECS + CLOCK_SKEW_SECS;
        if used.exp > now_secs.saturating_add(longest) {
            return Err(NotOnce::TooLong);
        }
        if up_ms < longest * 1000 {
            // The second this server started in counts as before it.
            let started = now_secs.saturating_sub(up_ms / 1000);
            if used.iat.is_none_or(|iat| iat <= started) {
                return Err(NotOnce::Perhaps);
            }
        }
        for list in [&mut self.known, &mut self.others] {
            list.retain(|(.., until)| *until >= now_secs);
        }
        let named = used.short();
        let mut all = self.known.iter().chain(&self.others);
        if all.any(|(who, what, _)| (*who, *what) == named) {
            return Err(NotOnce::Again);
        }
        let share = match used.kind {
            Single::Delegation => MOST_OF_ACCOUNT,
            Single::Attestation => MOST_OF_APP,
        };
        let list = if known { &self.known } else { &self.others };
        let theirs = list.iter().filter(|(who, ..)| *who == named.0).count();
        if theirs >= share || !known && self.known.len() >= MOST_ONCE {
            return Err(NotOnce::TooMany);
        }
        Ok(())
    }

    /// See [`SpaceMemory::use_up`].
    fn keep(&mut self, used: &Used<'_>, known: bool) {
        if self.known.len() + self.others.len() >= MOST_ONCE {
            let list = if self.others.is_empty() {
                &mut self.known
            } else {
                &mut self.others
            };
            make_way(list, 0);
        }
        let (who, what) = used.short();
        let list = if known {
            &mut self.known
        } else {
            &mut self.others
        };
        list.push((who, what, used.exp.saturating_add(CLOCK_SKEW_SECS)));
    }
}

/// Lets go of the oldest of whoever has the most, or of all of them if they
/// have as many. Returns whether it did, which it does if that is more than
/// `own`.
fn make_way(list: &mut Vec<Named>, own: usize) -> bool {
    let mut all: Vec<u64> = list.iter().map(|(who, ..)| *who).collect();
    all.sort_unstable();
    let has = |who: u64| {
        let upto = all.partition_point(|other| *other <= who);
        upto - all.partition_point(|other| *other < who)
    };
    let runs = all.chunk_by(|one, next| one == next);
    let most = runs.map(<[u64]>::len).max().unwrap_or(0);
    let first = list.iter().position(|(who, ..)| has(*who) == most);
    first
        .filter(|_| most > own)
        .map(|at| list.remove(at))
        .is_some()
}

/// How long a credential that was taken back is remembered, in milliseconds:
/// for as long as the longest lives, and what clocks may differ by.
const REVOKED_LASTS_MS: u64 = 65 * MINUTE_MS;
/// How many of one space are.
const MOST_REVOKED_OF_SPACE: usize = 1000;
/// How many are in all.
const MOST_REVOKED: usize = 4000;
/// How many of spaces that nobody here has a repo in are, of one authority.
const MOST_AHEAD_OF_ONE: usize = 200;
/// How many of those are in all.
const MOST_AHEAD: usize = 1000;

/// The credentials taken back while writes were closed. Whoever said so is
/// asked to say it again, and then it goes into the store.
struct Revoked {
    /// The space of each, what it is called, and since when.
    entries: Vec<(u64, u64, u64)>,
}

impl Revoked {
    /// None.
    const fn new() -> Revoked {
        Revoked {
            entries: Vec::new(),
        }
    }

    /// Remembers one. Returns whether there was room.
    fn put(&mut self, space: &str, jti: &str, now_ms: u64) -> bool {
        self.forget(now_ms);
        let (space, jti) = (short(&[space]), short(&[jti]));
        let of_space = self.entries.iter().filter(|(there, ..)| *there == space);
        if of_space.clone().any(|(_, there, _)| *there == jti) {
            return true;
        }
        if of_space.count() >= MOST_REVOKED_OF_SPACE || self.entries.len() >= MOST_REVOKED {
            return false;
        }
        self.entries.push((space, jti, now_ms));
        true
    }

    /// Whether this one is there.
    fn has(&mut self, space: &str, jti: &str, now_ms: u64) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.forget(now_ms);
        let (space, jti) = (short(&[space]), short(&[jti]));
        let mut entries = self.entries.iter();
        entries.any(|(there, what, _)| (*there, *what) == (space, jti))
    }

    /// Lets go of those whose time is over.
    fn forget(&mut self, now_ms: u64) {
        self.entries
            .retain(|(.., since)| now_ms.saturating_sub(*since) < REVOKED_LASTS_MS);
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
