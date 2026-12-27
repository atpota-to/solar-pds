//! What another program writes to the store of a server that runs, as `solarpds
//! spaces import` does. The server hears of that, and starts its thread only if
//! there is something to tell now. What cannot be told yet, or has no room yet, has
//! to be told all the same, with nobody writing anything more.

use super::News;
use super::round::tests::{HOME, HOUR_MS, Two, note, owed, rests, says, settle, two, writers};
use crate::oauth_support::now;
use crate::space_support::{Ill, Over, by_members, until};
use solarpds_store::space::Listener as Registered;
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Long enough for a server to hear what was written to its store.
const HEARS: Duration = Duration::from_millis(300);

/// Ben brings what he wrote in one of Ann's spaces, by a command.
fn brings(two: &Two, n: usize) {
    let space = two.ann.space(&format!("s{n}"));
    let path = "com.example.note/one";
    two.away.server.write(&two.ben, &space, path, &note("old"));
}

/// Ben's server starts and owes Ann's word of sixteen repos, which is as many as
/// the desk has room for. Hers takes its time over the first. Ben brings what he
/// wrote in more of her spaces meanwhile, each with a command of its own.
#[test]
fn what_commands_bring_is_told_though_there_is_no_room_for_it_at_first() {
    let mut two = two();
    two.world.make("home.test", Ill::Down);
    (0..16).for_each(|n| brings(&two, n));
    settle(&two.away);
    assert_eq!(owed(&two.away).len(), 16);
    two.away.restart();
    two.world.heal("home.test");
    let over = Arc::new(AtomicBool::new(false));
    let _over = Over(&over);
    let flag = over.clone();
    two.world.does(HOME, move |_| {
        while !flag.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        says(200, "{}")
    });
    two.world.asked();
    // Nobody sends it word of what is in its store after this restart.
    let hears = || two.away.notifier().heard(&two.away.server.store());
    hears();
    until("nobody is told", || two.world.count_asked(HOME) == 1);
    for n in 16..40 {
        brings(&two, n);
        hears();
    }
    over.store(true, Ordering::SeqCst);
    rests(&two.away);
    let next_ms = two.away.notifier().state().desk.next_ms();
    assert_eq!(
        (owed(&two.away).len(), next_ms),
        (0, None),
        "so many are owed still, and this is when it looks again"
    );
}

/// Ben keeps a space that somebody at Ann's server listens to. That cannot be
/// reached for a moment, for which nothing is owed to it. In that moment Ben brings
/// what he wrote in Ann's space. Her server is back a second later.
#[test]
fn what_a_command_brings_is_told_though_its_host_was_away_for_a_moment() {
    let two = two();
    // It is known where she is.
    two.ben_writes("before");
    settle(&two.away);
    let own = two.ben.space("own");
    let policy = by_members(true, true);
    two.away.server.keep_space(&two.ben, &own, &policy, &[]);
    let at = now() * 1_000_000;
    let store = two.away.server.store();
    let hosted = store.hosted_space(SpaceRef::new(&own).unwrap());
    let hosted = hosted.unwrap().unwrap();
    let listener = Registered {
        endpoint: "https://home.test",
        token: "secret",
        who: "did:web:reader.test",
        expires_micros: at + 3_600_000_000,
    };
    store.space_listen(&hosted, listener, at).unwrap();
    settle(&two.away);
    two.world.make("home.test", Ill::Down);
    let (carl, rev) = ("did:web:carl.test", Tid::from_parts(at, 0).unwrap());
    let who = Did::new(carl).unwrap();
    let step = store.space_wrote(&hosted, None, who, rev, &[7; 32], at);
    let news = News::Wrote {
        did: carl.into(),
        rev,
        data: [7; 32],
    };
    let step = step.unwrap().unwrap();
    two.away.notifier().changed(&own, news, step);
    rests(&two.away);
    let rev = two.ben_writes("brought by a command");
    std::thread::sleep(HEARS);
    two.world.heal("home.test");
    let next_ms = two.away.notifier().state().desk.next_ms();
    assert!(
        next_ms.is_some(),
        "{} is owed, and there is no time at which it looks again",
        owed(&two.away).len()
    );
    two.away.memory.skip_ms(HOUR_MS);
    settle(&two.away);
    assert_eq!(writers(&two.home, &two.space), [(two.ben.did.clone(), rev)]);
}
