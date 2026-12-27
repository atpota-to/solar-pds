//! An archive of a repo that is going to be refused is read to its end with
//! the store in hand, so nobody else is answered meanwhile.
//!
//! `import_repo` in `crates/server/src/space/moving.rs` has the store only to
//! look at whether the caller may bring it. But the look is in the head of an
//! `if let`, and what is taken there is let go of only after the block: the
//! block reads the archive a second time, hashing each record, to say first
//! whether it is whole. That is up to 128 MiB, and any app that somebody here
//! signed in to can send it: the one here was given nothing but the sign-in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use solarpds_testkit::run::is_emulated;
use space_support::mover::{ALL, REPO, archive, bring, earlier, hello, named, notes};
use space_support::oauth::Client;
use space_support::{Over, Person, Server, World, start};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long somebody else waited at most for a small answer while `work` was
/// done, and how long that took.
fn beside(server: &Server, ann: &Person, work: impl FnOnce()) -> (Duration, Duration) {
    let over = AtomicBool::new(false);
    let target = format!("com.atproto.repo.describeRepo?repo={}", ann.did);
    std::thread::scope(|scope| {
        let other = scope.spawn(|| {
            let mut longest = Duration::ZERO;
            while !over.load(Ordering::Relaxed) {
                let asked = Instant::now();
                assert_eq!(server.ask("GET", &target, "", "").status, 200);
                longest = longest.max(asked.elapsed());
                std::thread::sleep(Duration::from_millis(5));
            }
            longest
        });
        let now_over = Over(&over);
        let began = Instant::now();
        work();
        let took = began.elapsed();
        drop(now_over);
        (other.join().unwrap(), took)
    })
}

#[test]
fn others_are_answered_while_an_archive_that_is_refused_is_read() {
    let world = World::new();
    let ann = Person::new("ann", "pds.test");
    let server = start(&world, "pds.test", &[&ann]);
    let main = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    // Under emulation the whole of it takes longer than an answer is waited for.
    let many = if is_emulated() { 4_000 } else { 20_000 };
    let whole = archive(&ann.did, main, earlier(), &notes(many, 1));

    // As it should be: one that is taken in keeps nobody waiting for long.
    let mover = Client::public(1);
    let session = server.sign_in(&ann, &mover, ALL);
    hello(&session);
    let (waited, took) = beside(&server, &ann, || {
        assert_eq!(bring(&session, REPO, &whole).status, 200);
    });
    println!("taken in: {took:?}, and somebody else waited {waited:?}");
    assert!(waited * 3 < took, "{waited:?} of {took:?}");

    let stranger = Client::public(2);
    let session = server.sign_in(&ann, &stranger, "atproto");
    hello(&session);
    let (waited, took) = beside(&server, &ann, || {
        let refused = named(&bring(&session, REPO, &whole));
        assert_eq!(refused.0, 403, "{refused:?}");
    });
    println!("refused: {took:?}, and somebody else waited {waited:?}");
    assert!(
        waited * 3 < took,
        "an app that may do nothing had everybody wait {waited:?} of the {took:?} that its \
         archive of {} KB took",
        whole.len() / 1024
    );
}
