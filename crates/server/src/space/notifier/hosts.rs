//! How long each server that could not be told anything is left alone.
//!
//! There is one wait for each server, whatever it was to be told and by
//! whom, so that a server that is down is asked once in a while and not once
//! for every repo it should hear of. The wait grows from a minute to an
//! hour, and a server that says how long to wait is given that long, up to
//! six hours. Nothing that happens here shortens it. When it is over one
//! thing is sent, and if that is taken the rest follows.
//!
//! Before it is known which server an account is on, the account stands for
//! it. None of this is kept when the server stops.

use std::collections::BTreeMap;

/// A minute, in milliseconds.
pub(super) const MINUTE_MS: u64 = 60 * 1000;
/// An hour.
pub(super) const HOUR_MS: u64 = 60 * MINUTE_MS;

/// The longest a server is waited for because it said so.
const LONGEST_ASKED_MS: u64 = 6 * HOUR_MS;

/// How long after its last wait a server's failures are forgotten.
const FORGOTTEN_MS: u64 = 24 * HOUR_MS;

/// How many servers are remembered, and how many names for them. The one
/// whose wait ends first makes room: it is asked a little sooner than it
/// would have been.
const MOST: usize = 1024;

/// A server that could not be told something.
#[derive(Debug, Clone, Copy)]
struct Host {
    /// How often in a row.
    fails: u32,
    /// Until when it is left alone.
    until_ms: u64,
}

/// The servers that could not be told something, and where accounts are.
#[derive(Debug, Default)]
pub(super) struct Hosts {
    /// By the address of the server, or by what stands for it.
    failed: BTreeMap<String, Host>,
    /// Where something is that stands for a server: the DID of a space's
    /// authority, or the space itself where an app has to be asked about it.
    known: BTreeMap<String, String>,
}

impl Hosts {
    /// Until when a place is left alone, if it is.
    pub(super) fn until(&self, place: &str, now_ms: u64) -> Option<u64> {
        let host = self.failed.get(place)?;
        (host.until_ms > now_ms).then_some(host.until_ms)
    }

    /// Notes that a place could not be told something. `asked` is for how
    /// many seconds it wants to be left alone, if it said so, and `luck`
    /// spreads what would otherwise come all at once.
    pub(super) fn failed(&mut self, place: &str, asked: Option<u64>, now_ms: u64, luck: u16) {
        let before = self.failed.get(place);
        let fails = before
            .filter(|host| now_ms.saturating_sub(host.until_ms) < FORGOTTEN_MS)
            .map_or(0, |host| host.fails)
            .saturating_add(1);
        let asked_ms = asked
            .unwrap_or(0)
            .saturating_mul(1000)
            .min(LONGEST_ASKED_MS);
        let until_ms = now_ms.saturating_add(spread(growing(MINUTE_MS, fails), luck).max(asked_ms));
        if before.is_none() {
            make_room(&mut self.failed, MOST, |host| host.until_ms);
        }
        self.failed.insert(place.into(), Host { fails, until_ms });
    }

    /// Notes that a place has answered.
    pub(super) fn passed(&mut self, place: &str) {
        self.failed.remove(place);
    }

    /// Notes which server something stands for.
    pub(super) fn is_at(&mut self, name: &str, place: &str) {
        if self.place_of(name) == place {
            return;
        }
        if !self.known.contains_key(name) {
            make_room(&mut self.known, MOST, |_| 0);
        }
        self.known.insert(name.into(), place.into());
    }

    /// Forgets which server it was: it may be another by now.
    pub(super) fn may_have_moved(&mut self, name: &str) {
        self.known.remove(name);
    }

    /// The server something stands for, or itself if that is not known.
    pub(super) fn place_of<'n>(&'n self, name: &'n str) -> &'n str {
        self.known.get(name).map_or(name, String::as_str)
    }

    /// Leaves nobody alone any more, as after a sleep: what was down then may
    /// have come back long ago.
    pub(super) fn begin_anew(&mut self) {
        self.failed.clear();
    }
}

/// A wait that doubles with every failure, from `first_ms` to an hour.
pub(super) fn growing(first_ms: u64, fails: u32) -> u64 {
    let doubled = 1u64
        .checked_shl(fails.saturating_sub(1))
        .unwrap_or(u64::MAX);
    first_ms.saturating_mul(doubled).min(HOUR_MS)
}

/// From half of a wait to all of it.
fn spread(wait_ms: u64, luck: u16) -> u64 {
    let half = wait_ms / 2;
    half + half * u64::from(luck) / u64::from(u16::MAX)
}

/// Lets go of the entry that `by` gives the least for, if there are as many as
/// there may be.
pub(super) fn make_room<K: Ord + Clone, V>(
    entries: &mut BTreeMap<K, V>,
    most: usize,
    by: impl Fn(&V) -> u64,
) {
    if entries.len() < most {
        return;
    }
    let least = entries.iter().min_by_key(|(_, value)| by(value));
    if let Some(key) = least.map(|(key, _)| key.clone()) {
        entries.remove(&key);
    }
}

#[cfg(test)]
#[path = "hosts_tests.rs"]
mod tests;
