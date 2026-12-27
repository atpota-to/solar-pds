//! A box that was in the dark for a while, and the first try after that does
//! not come through, since the router takes longer to start than the box.

use super::hosts::MINUTE_MS;
use super::round::tests::{HOUR_MS, after, owed, settle, two, writers};
use crate::oauth_support::now;
use crate::space_support::Ill;

/// Ann's server does not answer for a day, and is told of Ben's line in vain
/// some ten times. Then Ben's own server has no power, for a day and for a week,
/// and tries nothing. What the docs say is that a host is left alone after seven
/// days of trying.
#[test]
fn a_week_without_power_is_not_a_week_of_trying() {
    for days in [1, 8] {
        let mut two = two();
        two.world.make("home.test", Ill::Down);
        let rev = two.ben_writes("before the dark");
        settle(&two.away);
        for _ in 0..12 {
            after(&two.away, 2 * HOUR_MS);
        }
        let tries = owed(&two.away);
        assert!(tries[0] >= 8, "{tries:?}");
        // The box is there first when the power is back, and then the router.
        two.away.restart();
        // What is owed goes by this clock. Tokens are made and judged by the
        // real one, so it is put forward for him alone.
        two.away.set_clock(now() + days * 24 * 3600);
        settle(&two.away);
        two.world.heal("home.test");
        let left = owed(&two.away);
        for _ in 0..12 {
            after(&two.away, 10 * MINUTE_MS);
        }
        assert_eq!(
            writers(&two.home, &two.space),
            [(two.ben.did.clone(), rev)],
            "{days} days without power. It was tried {tries:?} times before that, \
             and this is what was owed after one try more: {left:?}"
        );
    }
}

/// The control: a host that is away for that long while Ben's server is there and
/// tries is given up on, also if his server was started anew in the last hour of
/// it. What he writes after that is tried once more.
#[test]
fn a_host_that_is_gone_for_a_week_of_trying_is_given_up_on() {
    let mut two = two();
    two.world.make("home.test", Ill::Down);
    two.ben_writes("is anybody there?");
    settle(&two.away);
    for _ in 0..12 {
        after(&two.away, 2 * HOUR_MS);
    }
    two.away.restart();
    two.away.set_clock(now() + 8 * 24 * 3600);
    settle(&two.away);
    for _ in 0..5 {
        assert_eq!(owed(&two.away).len(), 1, "it has only just started");
        after(&two.away, 11 * MINUTE_MS);
    }
    after(&two.away, 6 * MINUTE_MS);
    for _ in 0..2 {
        after(&two.away, HOUR_MS);
    }
    assert!(owed(&two.away).is_empty());
    two.ben_writes("nobody?");
    settle(&two.away);
    after(&two.away, HOUR_MS);
    assert!(owed(&two.away).is_empty());
}
