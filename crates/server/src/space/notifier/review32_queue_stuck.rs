//! Word that is on the disk and that nobody goes for. The desk takes sixteen
//! things for one server at a time, and looks for more when the last of them
//! is done, unless something else for that server is waiting just then. If it
//! is, nobody looks again: the thread ends, and what is owed lies there until
//! somebody happens to write something.

use super::round::tests::{HOME, HOUR_MS, Two, note, owed, refuses, rests, settle, two};
use crate::oauth_support::now;
use crate::space_support::{Ill, Person, by_members, until};
use solarpds_store::PowerState;

/// Where Ann's server is asked where the repos of its people are.
const LATEST: &str = "https://home.test/xrpc/com.atproto.space.getLatestCommit";

/// Ben's server sleeps for a moment. It hears of that by itself, and nobody
/// pokes it.
fn naps(two: &Two) {
    let store = two.away.server.store();
    let at = now() * 1_000_000;
    let sees = |state: PowerState| {
        store.set_power(state, None, at).unwrap();
        let seen = || two.away.notifier().state().power == Some(state);
        until("it does not hear of that", seen);
    };
    sees(PowerState::Asleep);
    rests(&two.away);
    sees(PowerState::Awake);
}

/// Two servers whose people know each other: Ben writes in forty of Ann's
/// spaces, and forty people of Ann's server may write in one of Ben's and have
/// not yet. Ann's server is away for an evening, and Ben's has a nap. When it
/// wakes everybody is there, and nobody writes anything more.
#[test]
fn all_that_is_owed_to_a_server_is_told_after_a_nap_though_it_is_asked_things_too() {
    let two = two();
    let bens = two.ben.space("bens");
    let people: Vec<Person> = (0..40)
        .map(|n| Person::new(&format!("p{n}"), "home.test"))
        .collect();
    people.iter().for_each(|person| person.publish(&two.world));
    let list: Vec<(&Person, bool, bool)> = people.iter().map(|one| (one, true, true)).collect();
    let policy = by_members(false, false);
    two.away.server.keep_space(&two.ben, &bens, &policy, &list);
    two.world.does(LATEST, |_| refuses(400, "RepoNotFound"));
    let all_are_asked = || {
        until("not everybody is asked", || {
            two.world.count_asked(LATEST) == people.len()
        });
    };
    // They have been asked once before, so it is known where they are.
    naps(&two);
    all_are_asked();
    rests(&two.away);
    // By both clocks.
    two.away.memory.skip_ms(2 * HOUR_MS);
    two.away.set_clock(now() + 2 * 3600);
    two.world.make("home.test", Ill::Down);
    for n in 0..40 {
        let space = two.ann.space(&format!("s{n}"));
        let policy = by_members(true, true);
        two.home.server.keep_space(&two.ann, &space, &policy, &[]);
        let path = "com.example.note/one";
        let evening = note("evening");
        two.away.server.write(&two.ben, &space, path, &evening);
    }
    settle(&two.away);
    assert_eq!(owed(&two.away).len(), 40);
    two.world.heal("home.test");
    two.world.asked();
    naps(&two);
    all_are_asked();
    // It goes on until there is nothing that it still means to do.
    rests(&two.away);
    let left = owed(&two.away).len();
    let told = two.world.count_asked(HOME);
    let next_ms = two.away.notifier().state().desk.next_ms();
    // One poke, and it does the rest.
    settle(&two.away);
    rests(&two.away);
    let after_a_poke = owed(&two.away).len();
    assert_eq!(
        (left, told),
        (0, 40),
        "still owed, and told. The thread has ended with no time to look again ({next_ms:?}). \
         After a poke this many are owed: {after_a_poke}"
    );
}
