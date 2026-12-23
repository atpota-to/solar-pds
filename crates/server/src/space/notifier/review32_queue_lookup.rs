//! The directory of DIDs does not answer once. That is remembered for a
//! minute, also of what this server looks up of its own accord to tell a
//! space's host something.

use super::round::tests::{HOUR_MS, note, owed, rests, settle, two, writers};
use crate::space_support::{Ill, by_members};

/// Ben writes a line every five seconds. The first finds nobody at the
/// directory, and by the second it answers. The same for a server that does
/// not answer once is five seconds: see `review31_notifier_hiccup.rs`.
#[test]
fn the_next_line_after_one_lost_look_up_is_heard_when_it_is_written() {
    let two = two();
    two.world.make("plc.directory", Ill::Down);
    two.ben_writes("one");
    settle(&two.away);
    assert_eq!(owed(&two.away), [1]);
    two.world.heal("plc.directory");
    two.world.asked();
    let mut waited = 0;
    let mut looked_up = Vec::new();
    for n in 0..60 {
        for here in [&two.home, &two.away] {
            here.memory.skip_ms(5000);
        }
        waited += 5;
        let rev = two.ben_writes(&format!("line {n}"));
        settle(&two.away);
        looked_up.push(two.world.count_asked(&two.ann.at()));
        if writers(&two.home, &two.space) == [(two.ben.did.clone(), rev)] {
            break;
        }
    }
    assert_eq!(
        waited, 5,
        "seconds until a line was heard, and the look-ups by then: {looked_up:?}"
    );
}

/// The box is there before the router is, with something to say to Ann's
/// server. A moment later the router is there too, and Ann writes in a space
/// that is kept here.
#[test]
fn whoever_could_not_be_looked_up_to_be_told_is_not_kept_out_for_it() {
    let mut two = two();
    let bens = two.ben.space("bens");
    let policy = by_members(true, true);
    two.away.server.keep_space(&two.ben, &bens, &policy, &[]);
    two.world.make("home.test", Ill::Down);
    two.ben_writes("evening");
    settle(&two.away);
    // A night goes by, in which nothing is remembered.
    two.world.make("plc.directory", Ill::Down);
    two.home.memory.skip_ms(8 * HOUR_MS);
    two.away.restart();
    settle(&two.away);
    two.world.heal("home.test");
    two.world.heal("plc.directory");
    let path = "com.example.note/one";
    let rev = two
        .home
        .server
        .write(&two.ann, &bens, path, &note("morning"));
    settle(&two.home);
    assert_eq!(
        writers(&two.away, &bens),
        [(two.ann.did.clone(), rev)],
        "it was refused, and is owed after so many tries: {:?}",
        owed(&two.home)
    );
    rests(&two.home);
}
