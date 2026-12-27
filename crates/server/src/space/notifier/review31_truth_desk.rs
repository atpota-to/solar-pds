//! What no other test holds of who is told and of how much is remembered:
//! each of these passes, and fails if the one line it is about is taken out.

use super::*;

/// Whatever keeps something from being told, a refusal, a registration that
/// ends or a fault of this server's own, no more of them are remembered than
/// there is room for.
#[test]
fn whatever_it_is_that_waits_by_itself_it_takes_no_more_room_than_there_is() {
    for end in [End::Refused, End::Held(None), End::Ours] {
        let mut desk = Desk::default();
        // Not of one server alone, or the first refusal would end it.
        let all: Vec<Owed> = (0..MOST_HELD as i64 + 100)
            .map(|n| owed(n, &format!("s{n}"), 1, 0))
            .collect();
        loop {
            desk.looks(&all, NOW);
            if desk.goes(end, NOW).is_empty() {
                break;
            }
        }
        assert_eq!(desk.held.len(), MOST_HELD, "{end:?}");
    }
}

/// A server that is known to be down is not sent what happens in a space
/// either, though it was something else that it did not answer.
#[test]
fn who_listens_at_a_server_that_is_down_is_not_told_until_its_wait_is_over() {
    let mut desk = Desk::default();
    desk.looks(&[ended(1, "one", true)], NOW);
    assert_eq!(desk.goes(End::Failed(None), NOW), [-1]);
    let all = [listener("a", "one"), listener("a", "two")];
    happens(&mut desk, "a", 1, NOW);
    desk.spread("a", &all, NOW);
    assert_eq!(numbers(&desk.starts()), [1000]);
}
