//! What was written elsewhere while this server slept. Whoever sent word
//! then got what stands in front of a server that is gone, 530 at one large
//! tunnel, and the reference takes that for the last word. So this server
//! asks once it is awake.

use super::round::tests::{LATEST, after, is_at, rests, settle, two, writers};
use crate::oauth_support::now;
use crate::space_support::{Ill, by_members};
use solarpds_store::PowerState;
use solarpds_syntax::Tid;

/// Ben is on the list of a space of Ann's, and writes in it for the first
/// time while her server sleeps. His own server has given up on telling her.
#[test]
fn a_member_who_first_wrote_while_it_slept_is_found_when_it_wakes() {
    let mut two = two();
    let list = two.ann.space("list");
    two.home.server.keep_space(
        &two.ann,
        &list,
        &by_members(false, false),
        &[(&two.ben, true, true)],
    );
    settle(&two.home);
    two.space = list;
    let store = two.home.server.store();
    let at = now() * 1_000_000;
    store.set_power(PowerState::Asleep, None, at).unwrap();
    settle(&two.home);
    rests(&two.home);
    let rev = Tid::from_parts(at, 0).unwrap();
    is_at(&two, rev);
    two.home.restart();
    store.set_power(PowerState::Awake, None, at).unwrap();
    settle(&two.home);
    rests(&two.home);
    let asked = two.world.count_asked(LATEST);
    let known = writers(&two.home, &two.space);
    assert_eq!(
        known,
        [(two.ben.did.clone(), rev.to_string())],
        "his server was asked {asked} times"
    );
}

/// It is asked at most once an hour. A server that naps twice in one hour has
/// missed what was said in the second nap, and no timer makes up for it.
#[test]
fn what_was_missed_in_a_second_nap_within_the_hour_is_found_in_the_end() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    settle(&two.home);
    is_at(&two, known);
    // The first nap was over just now.
    two.home.restart();
    settle(&two.home);
    rests(&two.home);
    assert_eq!(two.world.count_asked(LATEST), 1);
    let store = two.home.server.store();
    let at = now() * 1_000_000;
    store.set_power(PowerState::Asleep, None, at).unwrap();
    settle(&two.home);
    rests(&two.home);
    let missed = Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap();
    is_at(&two, missed);
    store.set_power(PowerState::Awake, None, at).unwrap();
    settle(&two.home);
    rests(&two.home);
    // Hours go by, and nobody writes.
    two.home.set_clock(now() + 5 * 3600);
    two.home.memory.skip_ms(5 * 3600 * 1000);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(
        writers(&two.home, &two.space),
        [(two.ben.did.clone(), missed.to_string())]
    );
}

/// The power of the house was gone. The box is there before the router is, so
/// at first nobody can be reached, for two minutes. Then hours go by with all
/// as it should be, in which there is always something else to tell.
#[test]
fn what_was_missed_is_asked_for_if_the_network_comes_after_the_server() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    settle(&two.home);
    let missed = Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap();
    is_at(&two, missed);
    let everybody = ["away.test", "plc.directory"];
    for host in everybody {
        two.world.make(host, Ill::Down);
    }
    two.home.restart();
    settle(&two.home);
    rests(&two.home);
    for host in everybody {
        two.world.heal(host);
    }
    let start = now();
    let mut minutes = 0;
    while minutes < 12 * 60 {
        minutes += 10;
        two.home.set_clock(start + minutes * 60);
        after(&two.home, 10 * 60 * 1000);
    }
    rests(&two.home);
    let asked = two.world.count_asked(LATEST);
    assert_eq!(
        writers(&two.home, &two.space),
        [(two.ben.did.clone(), missed.to_string())],
        "his server was asked {asked} times in {minutes} minutes"
    );
}

/// A board with no clock of its own that keeps time comes up with the time at
/// which it went down, and is told the right one a moment after it has begun
/// to ask. What it hears then seems to be from hours ahead.
#[test]
fn what_was_missed_is_asked_for_if_the_right_time_comes_after_the_server() {
    let two = two();
    let slept = now() * 1_000_000;
    two.hears_of(&two.ben.did, 1);
    settle(&two.home);
    let store = two.home.server.store();
    store.set_power(PowerState::Asleep, None, slept).unwrap();
    settle(&two.home);
    rests(&two.home);
    // He wrote just now, and by the board's clock it is eight hours ago.
    let missed = Tid::from_parts(slept, 0).unwrap();
    is_at(&two, missed);
    two.home.set_clock(now() - 8 * 3600);
    store.set_power(PowerState::Awake, None, slept).unwrap();
    settle(&two.home);
    rests(&two.home);
    let asked = two.world.count_asked(LATEST);
    assert_eq!(asked, 1);
    let start = now();
    for minutes in 1..=12 * 6 {
        two.home.set_clock(start + minutes * 600);
        after(&two.home, 10 * 60 * 1000);
    }
    let asked = two.world.count_asked(LATEST);
    assert_eq!(
        writers(&two.home, &two.space),
        [(two.ben.did.clone(), missed.to_string())],
        "his server was asked {asked} times in twelve hours"
    );
}
