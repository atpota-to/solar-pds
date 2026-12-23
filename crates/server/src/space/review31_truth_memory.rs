//! Bounds on what is remembered that no other test holds. The others are
//! written with the constants themselves, so that they pass whatever those
//! are. Each of these passes, and fails if a constant is changed for the worse.

use super::*;
use solarpds_space::MAX_CREDENTIAL_SECS;

/// A credential that was taken back while writes were closed is refused until
/// the last second in which it could be good, whoever's clock is ahead.
#[test]
fn what_is_taken_back_is_remembered_for_as_long_as_a_credential_can_live() {
    let longest_ms = (MAX_CREDENTIAL_SECS + 2 * CLOCK_SKEW_SECS) * 1000;
    let memory = SpaceMemory::new();
    assert!(memory.revoke("one", &["a"], 0));
    assert!(memory.is_revoked("one", "a", longest_ms));
}

/// All that strangers can have a server remember about spaces, but for who
/// people are, comes to less than half a megabyte. Whoever means to raise it
/// has to say so here.
#[test]
fn what_strangers_can_have_remembered_comes_to_less_than_half_a_megabyte() {
    fn each<T>(_: &[T]) -> usize {
        size_of::<T>()
    }
    let uses = MOST_USES * (each(&Uses::new().entries) + MOST_NAMES);
    let counts = Counts::new();
    let counted =
        MOST_COUNTED * (each(&counts.issuers) + each(&counts.spaces) + each(&counts.networks));
    let once = MOST_ONCE * each(&Once::new().others);
    let revoked = MOST_REVOKED * each(&Revoked::new().entries);
    let ahead = MOST_AHEAD * size_of::<Named>();
    let off = MOST_OFF * size_of::<u64>();
    let all = uses + 2 * counted + once + revoked + ahead + off;
    assert!(all < 512 * 1024, "{all}");
}
