//! One answer that did not come, from a server that is there again a moment
//! later: a proxy that was started anew, a connection that was cut. How long
//! is it then until what people write next is heard of?

use super::round::tests::{READER, asked_at, settle, two, updates, writers};
use crate::space_support::Ill;

/// Ben chats, a line every five seconds. The second line meets one bad
/// moment of Ann's server, and by the third it is well.
#[test]
fn the_next_line_after_one_lost_answer_is_heard_when_it_is_written() {
    let two = two();
    two.ben_writes("one");
    settle(&two.away);
    two.world.make("home.test", Ill::Says(502, None));
    two.ben_writes("two");
    settle(&two.away);
    two.world.heal("home.test");
    let mut waited = 0;
    for n in 0..24 {
        for here in [&two.home, &two.away] {
            here.memory.skip_ms(5000);
        }
        waited += 5;
        let rev = two.ben_writes(&format!("line {n}"));
        settle(&two.away);
        if writers(&two.home, &two.space) == [(two.ben.did.clone(), rev)] {
            break;
        }
    }
    assert_eq!(waited, 5, "seconds until a line was heard again");
}

/// Somebody writes every five seconds in a space that an app listens to. The
/// app misses one, and answers again by the next.
#[test]
fn a_listener_that_missed_one_step_is_told_of_the_next() {
    let two = two();
    two.listen("secret");
    two.world.put(READER, "");
    two.hears_of("did:web:far.test", 1);
    settle(&two.home);
    two.world.make("reader.test", Ill::Says(502, None));
    two.home.memory.skip_ms(5000);
    two.hears_of("did:web:far.test", 2);
    settle(&two.home);
    two.world.heal("reader.test");
    assert_eq!(asked_at(&two.world, READER).len(), 2);
    let mut waited = 0;
    for n in 0..150 {
        two.home.memory.skip_ms(5000);
        waited += 5;
        two.hears_of("did:web:far.test", 3 + n);
        settle(&two.home);
        if !updates(&asked_at(&two.world, READER)).is_empty() {
            break;
        }
    }
    assert_eq!(waited, 5, "seconds until it was told anything again");
}
