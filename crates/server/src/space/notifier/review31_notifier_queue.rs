//! Servers that answer, but take their time, and what everybody else waits
//! for meanwhile. Two may be told something at once, and one while there is
//! little power, so what goes next is what counts here: the tests count what
//! was sent before the word that somebody waits for, and not the time.

use super::round::tests::{HOME, REPO_UPDATE, Two, note, owed, rests, says, settle, two, writers};
use crate::oauth_support::now;
use crate::space_support::{Ill, Person, until};
use solarpds_store::PowerState;
use solarpds_testkit::run::is_emulated;
use std::time::Duration;

/// Where the word is sent that a server is told.
fn at(host: &str) -> String {
    format!("https://{host}/xrpc/{REPO_UPDATE}")
}

/// Ben and Bea are in four spaces at each of these servers, which take their
/// time from now on, and in Ann's. Both write in all of the slow ones, and
/// then Ben writes in Ann's. Gives how many notices the slow ones were sent
/// before Ann's server, which answers at once, was sent its one.
fn sent_before(two: &Two, slow: &[&str]) -> usize {
    let mut spaces = Vec::new();
    for host in slow {
        let keeper = Person::new(host.split('.').next().unwrap(), host);
        keeper.publish(&two.world);
        two.world.does(&at(host), |_| says(200, ""));
        spaces.extend((0..4).map(|n| keeper.space(&format!("s{n}"))));
    }
    let write = |text: &str| {
        for space in &spaces {
            for who in [&two.ben, &two.bea] {
                let path = "com.example.note/one";
                two.away.server.write(who, space, path, &note(text));
            }
        }
    };
    // Everything is known everywhere once, so nobody waits for a first word.
    write("before");
    two.ben_writes("before");
    until("it is not told", || owed(&two.away).is_empty());
    rests(&two.away);
    two.world.asked();
    for host in slow {
        // Longer than it takes to write all of the rest, which is slow under
        // emulation: neither may have answered by the time Ben writes.
        let long = if is_emulated() { 8000 } else { 400 };
        two.world.make(host, Ill::Slow(Duration::from_millis(long)));
    }
    write("a");
    let rev = two.ben_writes("b");
    until("Ann's server is not told", || {
        writers(&two.home, &two.space).contains(&(two.ben.did.clone(), rev.clone()))
    });
    let asked = two.world.asked();
    let first = asked.iter().position(|asked| asked.at == HOME).unwrap();
    let count = asked[..first].iter();
    count.filter(|a| a.at.ends_with(REPO_UPDATE)).count()
}

#[test]
fn word_for_a_server_that_is_quick_does_not_wait_for_all_that_two_slow_ones_are_owed() {
    let two = two();
    let sent = sent_before(&two, &["slow.test", "slower.test"]);
    // The two that were on their way when it was written, and no more. Under emulation
    // the first to answer took so long that it counts as slow by then, and one that is
    // has a turn beside what is quick.
    let most = if is_emulated() { 3 } else { 2 };
    assert!(sent <= most, "{sent} of 16 went first");
}

#[test]
fn nor_for_all_that_one_slow_one_is_owed_while_there_is_little_power() {
    let two = two();
    let store = two.away.server.store();
    let at = now() * 1_000_000;
    store.set_power(PowerState::Thrifty, None, at).unwrap();
    settle(&two.away);
    let sent = sent_before(&two, &["slow.test"]);
    assert!(sent <= 1, "{sent} of 8 went first");
}

/// Two who listen to a space here and say yes each time, but only after nine
/// seconds. That is no fault of a listener's, so they are told of each step.
#[test]
fn word_for_a_server_that_is_quick_does_not_wait_for_two_slow_listeners() {
    let two = two();
    // Ann writes at Ben's server too.
    let far = two.ben.space("far");
    let away = &two.away.server;
    away.keep_space(
        &two.ben,
        &far,
        &crate::space_support::by_members(true, true),
        &[],
    );
    let path = "com.example.note/one";
    let first = two.home.server.write(&two.ann, &far, path, &note("a"));
    let is_heard =
        |rev: &str| writers(&two.away, &far).contains(&(two.ann.did.clone(), rev.into()));
    until("the first is not heard", || is_heard(&first));
    rests(&two.home);
    for host in ["one", "two"] {
        two.listen_at(&format!("https://{host}.test"), host);
        let at = format!("https://{host}.test/xrpc/com.atproto.space.notifySpaceUpdate");
        two.world.put(&at, "");
        let slow = Ill::Slow(Duration::from_secs(9));
        two.world.make(&format!("{host}.test"), slow);
    }
    let mut waited = Vec::new();
    for n in 0..3 {
        // Somebody writes in Ann's space, and she in Ben's.
        two.hears_of("did:web:far.test", n);
        until("they are not told", || {
            let asked = two.world.count_asked("https://one.test/");
            let other = two.world.count_asked("https://two.test/");
            asked > 0 && other > 0
        });
        let began = std::time::Instant::now();
        let rev = two
            .home
            .server
            .write(&two.ann, &far, path, &note(&format!("{n}")));
        until("Ben's server is not told", || is_heard(&rev));
        waited.push(began.elapsed().as_secs());
        rests(&two.home);
        two.world.asked();
        two.home.memory.skip_ms(3000);
    }
    // That the two are slow is known once each has answered: until then both
    // may be told something at once, and the first is waited for.
    assert!(
        waited[1..].iter().all(|s| *s < 2),
        "seconds waited: {waited:?}"
    );
}

/// Four and twenty apps listened to Ann's space, each on a server of its own,
/// and have let that lapse. None of the servers is there any more, which is
/// known of each only once it has not answered: after ten seconds, which are
/// less here. Somebody writes, so each is to be told that it has lapsed, and
/// then Ann writes at Ben's.
#[test]
fn word_for_a_server_that_is_quick_does_not_wait_for_all_who_listened_once_and_are_gone() {
    let two = two();
    let far = two.ben.space("far");
    let policy = crate::space_support::by_members(true, true);
    two.away.server.keep_space(&two.ben, &far, &policy, &[]);
    let path = "com.example.note/one";
    let is_heard =
        |rev: &str| writers(&two.away, &far).contains(&(two.ann.did.clone(), rev.into()));
    let first = two.home.server.write(&two.ann, &far, path, &note("a"));
    until("the first is not heard", || is_heard(&first));
    rests(&two.home);
    for n in 0..24 {
        let listener = solarpds_store::space::Listener {
            endpoint: &format!("https://gone{n}.test"),
            token: "secret",
            who: &format!("did:web:gone{n}.test"),
            expires_micros: (now() + 600) * 1_000_000,
        };
        let store = two.home.server.store();
        let of = super::round::tests::hosted(&two.home, &two.space);
        store
            .space_listen(&of, listener, now() * 1_000_000)
            .unwrap();
        let slow = Ill::Slow(Duration::from_millis(300));
        two.world.make(&format!("gone{n}.test"), slow);
    }
    let db = rusqlite::Connection::open(&two.home.server.path).unwrap();
    let past = i64::try_from((now() - 5) * 1_000_000).unwrap();
    db.execute("UPDATE space_listener SET expires = ?1", [past])
        .unwrap();
    two.world.asked();
    two.hears_of("did:web:far.test", 1);
    let rev = two.home.server.write(&two.ann, &far, path, &note("b"));
    until("Ben's server is not told", || is_heard(&rev));
    let asked = two.world.asked();
    let sent = asked.iter().filter(|a| a.at.contains("//gone")).count();
    // The two that were on their way when she wrote. Two more may have begun
    // by the time her word was seen.
    assert!(sent <= 4, "{sent} of 24 went first");
}
