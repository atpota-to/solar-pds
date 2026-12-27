//! Which operation of a DID the next one is to follow when somebody has the DID back with a
//! key of their own, whatever was done with it since.
//!
//! An operation can follow the last one, or an earlier one and undo what came after that.
//! The directory takes it if its key is in the list of the one that it follows, and, where
//! something is undone, ranks above the key that signed the first of what is undone, which
//! has to have come within the last 72 hours.

use super::settling::WINDOW;
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc;
use solarpds_store::Link;
use std::time::Duration;

/// What an operation is to follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follow {
    /// Where that one stands in the log, from 0.
    pub after: usize,
    /// How many after it are undone: all there are.
    pub undone: usize,
    /// The keys, as `did:key`s, whose holders can undo it for 72 hours.
    pub above: Vec<String>,
}

/// Finds the operation that one signed by `key`, a `did:key`, is to follow: the last in which
/// it is the first of the rotation keys, so that nobody can undo what it signs, if that one
/// can still be followed, and else the newest that can be. `None` if there is none, and then
/// the key can do nothing.
///
/// `links` are the operations of `log` with the places of their signers, and `ages` says how
/// long ago each came. One without an age is not undone. Where another operation is on its
/// way that this one is to take the place of, `not_after` is the one that it follows:
/// nothing later is followed, or both could land.
pub fn to_follow(
    log: &[Value],
    links: &[Link],
    ages: &[(Cid, Duration)],
    key: &str,
    not_after: Option<&Cid>,
) -> Option<Follow> {
    let is_young = |cid: &Cid| ages.iter().any(|(one, age)| one == cid && *age < WINDOW);
    let mut newest = None;
    let mut is_first_seen = false;
    let mut is_too_late = not_after.is_some();
    for (after, (op, link)) in log.iter().zip(links).enumerate().rev() {
        is_too_late &= Some(&link.cid) != not_after;
        if is_too_late {
            continue;
        }
        let mut above = plc::rotation_keys(op);
        let Some(place) = above.iter().position(|named| named == key) else {
            continue;
        };
        let can_be = links
            .get(after.saturating_add(1))
            .is_none_or(|next| usize::from(next.place) > place && is_young(&next.cid));
        let is_last_first = place == 0 && !is_first_seen;
        is_first_seen |= is_last_first;
        if can_be && (is_last_first || newest.is_none()) {
            above.truncate(place);
            newest = Some(Follow {
                after,
                undone: links.len().saturating_sub(after.saturating_add(1)),
                above,
            });
        }
    }
    newest
}
