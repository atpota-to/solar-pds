//! The identity of an account while this machine's clock is known to be ahead: it is left as
//! it is, whatever the directory has by then, and gone on with once the clock is right.
//!
//! What was heard is one thing for the whole program, so this is one test.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod identity_support;

use identity_support::{Home, did};
use solarpds_server::identity::{Halt, Present, Settling};
use solarpds_store::By;
use std::time::{SystemTime, UNIX_EPOCH};

/// An answer with this date comes: so many seconds from what the clock says.
fn heard(from_now: i64) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let mut date = Vec::new();
    let seconds = now.as_secs().checked_add_signed(from_now).unwrap();
    solarpds_http::http_date(seconds, &mut date);
    solarpds_fetch::clock::hear("plc.example", std::str::from_utf8(&date).unwrap());
}

#[test]
fn an_identity_is_left_as_it_is_while_the_clock_is_ahead() {
    let home = Home::new("settling-ahead");
    let next = home.store.next_keys_or_new(&home.did).unwrap();
    // The DID names the key that waits here, so a commit is to be signed with it.
    home.by_others(&home.owner, |state| {
        did::name_key(state, &next.signing.public());
    });
    let (head, events) = (home.account(), home.events());
    // Half a minute more than the 20 that are looked for: how long the machine has run is
    // counted in whole seconds, and one more of them may be up by the time it is asked.
    heard(-1230);
    let is_refused = |act: &dyn Fn(&Settling<'_>) -> Result<(), Halt>| {
        let Err(Halt::Unread(why)) = home.with(act) else {
            panic!("it was not refused");
        };
        let said = "clock is 20 minutes ahead, by what plc.example says";
        assert!(why.contains(said), "{why}");
        assert_eq!((home.account(), home.events()), (head.clone(), events));
        assert!(!home.plc.asked().iter().any(|asked| asked == "POST"));
        assert!(!home.is_out());
    };
    is_refused(&|s| s.look(&home.did, did::HERE).map(|_| ()));
    is_refused(&|s| s.settle(&home.did).map(|_| ()));
    // What a command makes is not even kept, or it would be on its way.
    is_refused(&|s| {
        let make = &mut |_: &Present| -> _ { panic!("an operation was made") };
        s.carry_out(&home.did, By::PlcChange, make).map(|_| ())
    });
    // One that is behind does no harm, and one that is right is what was waited for.
    heard(1200);
    home.with(|s| s.look(&home.did, did::HERE)).unwrap();
    assert_ne!(home.account().rev, head.rev);
    assert_eq!(home.events(), events + 2);
}
