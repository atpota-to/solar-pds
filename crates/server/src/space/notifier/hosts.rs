//! How long each server that could not be told anything is left alone.
//!
//! There is one wait for each server, whatever it was to be told and by
//! whom, so that a server that is down is asked once in a while and not once
//! for every repo it should hear of. The wait grows from a minute to an
//! hour, and a server that says how long to wait is given that long, up to
//! six hours. When it is over one thing is sent, and if that is taken the
//! rest follows.
//!
//! What somebody writes after the server failed does not wait that long: it
//! may have come back long before the hour is over, and whoever writes now has
//! people there who would read it now. After one failure it goes within
//! seconds, for that is mostly a connection that was cut or a server that was
//! started anew. If that fails too it goes within a minute of the last
//! failure. Either way it waits as long as the server asked for. So a server
//! that does not come back is tried about once a minute for that at most, and
//! only while people here go on writing to it. It does not make the longer wait
//! any longer, but for that minute, so what was written before is not put off
//! by it.
//!
//! A server that answers is not down, whatever it says. It is told everything
//! else, and what it would not take now waits by itself: see the desk.
//!
//! Before it is known which server an account is on, the account stands for
//! it. None of this is kept when the server stops.

use solarpds_syntax::Tid;
use std::collections::BTreeMap;

/// A minute, in milliseconds.
pub(super) const MINUTE_MS: u64 = 60 * 1000;
/// An hour.
pub(super) const HOUR_MS: u64 = 60 * MINUTE_MS;

/// How long after the first failure what is newer waits, in milliseconds.
const SOON_MS: u64 = 2_000;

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
    /// Until when it is with word that is newer than `newest`.
    soon_ms: u64,
    /// The newest revision it should have heard of when it last failed, if
    /// that was about a repo at all.
    newest: Option<Tid>,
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
        self.until_with(place, None, now_ms)
    }

    /// The same with word of a repo that is at `rev`, which waits for seconds,
    /// or a minute, if it is of later than the last failure.
    pub(super) fn until_with(&self, place: &str, rev: Option<Tid>, now_ms: u64) -> Option<u64> {
        let host = self.failed.get(place)?;
        let until_ms = if rev > host.newest {
            host.soon_ms
        } else {
            host.until_ms
        };
        (until_ms > now_ms).then_some(until_ms)
    }

    /// The same with a question to it, and whether that is over in seconds. One
    /// failure is mostly a connection that was cut, and no reason to pass over
    /// everybody else who is there. That is so unless it asked for longer, or
    /// failed once more since.
    pub(super) fn until_asked(&self, place: &str, now_ms: u64) -> Option<(u64, bool)> {
        let host = self.failed.get(place)?;
        let is_brief = host.fails == 1 && host.soon_ms <= now_ms.saturating_add(SOON_MS);
        let until_ms = if is_brief {
            host.soon_ms
        } else {
            host.until_ms
        };
        (until_ms > now_ms).then_some((until_ms, is_brief))
    }

    /// The same with what has only just happened and is owed to nobody.
    pub(super) fn until_newer(&self, place: &str, now_ms: u64) -> Option<u64> {
        let soon_ms = self.failed.get(place)?.soon_ms;
        (soon_ms > now_ms).then_some(soon_ms)
    }

    /// Notes that a place could not be told something. `asked` is for how
    /// many seconds it wants to be left alone, if it said so, and `luck`
    /// spreads what would otherwise come all at once.
    pub(super) fn failed(&mut self, place: &str, asked: Option<u64>, now_ms: u64, luck: u16) {
        let before = self.failed.get(place).copied();
        let after = |wait_ms: u64| now_ms.saturating_add(wait_ms);
        let host = match before {
            // It was tried before its time, with something newer.
            Some(host) if host.until_ms > now_ms => {
                let soon_ms = after(pause(1, asked, luck));
                Host {
                    until_ms: host.until_ms.max(soon_ms),
                    soon_ms,
                    ..host
                }
            }
            _ => {
                let fails = before
                    .filter(|host| now_ms.saturating_sub(host.until_ms) < FORGOTTEN_MS)
                    .map_or(0, |host| host.fails)
                    .saturating_add(1);
                let soon = match fails {
                    1 => SOON_MS.max(given(asked)),
                    _ => pause(1, asked, luck),
                };
                Host {
                    fails,
                    until_ms: after(pause(fails, asked, luck)),
                    soon_ms: after(soon),
                    newest: before.and_then(|host| host.newest),
                }
            }
        };
        if before.is_none() {
            make_room(&mut self.failed, MOST, |host| host.until_ms);
        }
        self.failed.insert(place.into(), host);
    }

    /// Notes the newest revision that a place which has just failed should have
    /// heard of. Only word that is newer is of later.
    pub(super) fn missed(&mut self, place: &str, rev: Option<Tid>) {
        if let Some(host) = self.failed.get_mut(place) {
            host.newest = host.newest.max(rev);
        }
    }

    /// Notes that a place has answered, and gives whether it had failed: then
    /// there may be more for it that waits.
    pub(super) fn passed(&mut self, place: &str) -> bool {
        self.failed.remove(place).is_some()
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

/// How long to wait, in milliseconds, after so many failures in a row, if
/// whoever is waited for wants to be left alone for `asked` seconds.
pub(super) fn pause(fails: u32, asked: Option<u64>, luck: u16) -> u64 {
    spread(growing(MINUTE_MS, fails), luck).max(given(asked))
}

/// How long somebody is given who wants to be left alone for `asked` seconds,
/// in milliseconds.
pub(super) fn given(asked: Option<u64>) -> u64 {
    asked
        .unwrap_or(0)
        .saturating_mul(1000)
        .min(LONGEST_ASKED_MS)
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
