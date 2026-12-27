//! What no other test holds of what waits to be told: this passes, and fails
//! if the one line it is about is changed.

use super::*;

/// Two requests may write in one repo at the same moment, and say so in either
/// order. What the later one made of it is told, whichever is heard of first.
#[test]
fn of_two_steps_of_one_writer_the_later_is_told_whichever_is_heard_of_first() {
    for order in [[1, 2], [2, 1]] {
        let mut queue = Queue::default();
        for n in order {
            queue.add(update("did:web:one.test", n));
        }
        let told = all(queue);
        assert!(unbroken(&told, None), "{order:?}: {told:?}");
        assert_eq!(who(&told).last(), Some(&("did:web:one.test", 2)));
    }
}
