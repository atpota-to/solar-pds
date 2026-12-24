//! Fourth review, of the mend 1314376: for how long two people who are known in a
//! space can keep a third from having a turn, while strangers have all that
//! strangers may. The same as `tests/review34_doors_many_networks.rs`, with the
//! time given and not waited for.

use super::*;
use std::net::Ipv4Addr;

/// Somebody who asks at once again whenever a turn of theirs is over, with
/// servers that never answer, from each of their networks for as long as they
/// may there.
struct Busy<'t> {
    /// Who they are, by the networks they ask from.
    from: Vec<Asker>,
    /// The turn they have, and when it is over.
    has: Option<(Turn<'t>, u64)>,
}

/// How long the other server is waited for: `PATIENCE` in `space/sync.rs`.
const HANGS: u64 = 10;

/// Somebody at these networks, by the name of a person if they are known.
fn busy<'t>(known: Option<u64>, networks: std::ops::Range<u8>) -> Busy<'t> {
    let asker = |n| Asker {
        from: Some(Ipv4Addr::new(198, 18, n, 0).into()),
        signed_in: false,
        known,
        app: None,
    };
    Busy {
        from: networks.map(asker).collect(),
        has: None,
    }
}

/// In how many seconds of each five minutes somebody who is known, and has asked
/// for nothing yet, could have a turn, while strangers from twelve networks and
/// two others who are known, from `networks` each, do what they can.
fn free_for_a_third(networks: u8) -> [usize; 3] {
    let turns = Turns::within(FOR_SPACES);
    let mut all: Vec<Busy<'_>> = (0..4).map(|n| busy(None, n * 3..n * 3 + 3)).collect();
    all.push(busy(Some(1), 100..100 + networks));
    all.push(busy(Some(2), 100..100 + networks));
    let third = busy(Some(3), 200..201).from[0];
    let mut free = [0; 3];
    for second in 0..900u64 {
        for one in &mut all {
            if let Some((mut turn, _)) = one.has.take_if(|(_, over)| *over <= second) {
                turn.began -= Duration::from_secs(HANGS);
            }
            if one.has.is_some() {
                continue;
            }
            for asker in &one.from {
                if !hold(&turns.state).has_room(*asker) {
                    continue;
                }
                if let Ok(turn) = turns.take(*asker, second * 1000) {
                    one.has = Some((turn, second + HANGS));
                    break;
                }
            }
        }
        let has_room = hold(&turns.state).has_room(third);
        free[usize::try_from(second / 300).unwrap()] += usize::from(has_room);
    }
    free
}

/// Two are kept back from strangers, and each who is known has one at a time and
/// so many seconds of it. That is for the next who is known, who has done
/// nothing, to be let in.
#[test]
fn two_who_are_known_leave_a_third_something_in_every_five_minutes() {
    let free = free_for_a_third(3);
    assert!(
        free.iter().all(|&seconds| seconds >= 60),
        "free for so many seconds of each 300: {free:?}"
    );
}

/// The control: each of the two at one network, as when whoever is known was
/// counted by who they are.
#[test]
fn two_who_are_known_at_one_network_each_leave_a_third_most_of_every_five_minutes() {
    let free = free_for_a_third(1);
    assert!(free.iter().all(|&seconds| seconds >= 180), "{free:?}");
}
