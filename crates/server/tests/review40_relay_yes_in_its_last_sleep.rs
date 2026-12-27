//! Review 40: a relay can say yes and give this server up half a minute later,
//! so it is asked once more, or the post it was asked for would wait until
//! something else is written.
//!
//! Bluesky's relay says yes without doing anything if it has a subscription to
//! the host already (indigo, `cmd/relay/relay/crawl.go`, `SubscribeToHost`).
//! It still has one while it sleeps between its tries, and after the sixteenth
//! that failed it sleeps for 30 seconds more and then ends it without another
//! try (`slurper.go`, `subscribeWithRedialer`). If the line comes back in that
//! half minute, and somebody posts at once, the relay is asked, says yes, and
//! goes offline. The post had been asked for as far as this server knew, so
//! nothing asked again until the next one, or until the server was started
//! again. Seen with that relay in a closed network.
//!
//! So a yes to an ask that something had been written for is followed by one
//! more ask twenty minutes later, whether anything is written after it or not.
//! A quiet server has no timer after that one, which
//! `src/crawl_tests.rs` holds with a time of its own.
//!
//! In real time, since the server's rules cannot be given another clock from
//! here: `cargo test -p solarpds-server --test
//! review40_relay_yes_in_its_last_sleep -- --ignored`.

#![allow(clippy::unwrap_used)]

mod review40_relay_support;
use review40_relay_support::start;
use solarpds_server::{Crawl, Failed};
use std::sync::mpsc::channel;
use std::time::Duration;

#[test]
#[ignore = "takes 41 minutes"]
fn a_relay_is_asked_once_more_after_it_said_yes_to_what_was_written() {
    let (asked, is_asked) = channel();
    let request = move |_: &str| {
        asked.send(()).map_err(|e| Failed {
            why: e.to_string(),
            answered: false,
        })
    };
    let crawl = Crawl::new("pds.test", vec!["relay.test".into()], Box::new(request));
    let server = start("review40-last-sleep", Some(crawl));
    is_asked.recv().unwrap();
    server.post("as-the-line-comes-back");
    let twenty = Duration::from_secs(20 * 60 + 30);
    // This is the ask that falls into the relay's last sleep.
    is_asked.recv_timeout(twenty).unwrap();
    // And this one finds that it has gone.
    is_asked.recv_timeout(twenty).unwrap();
}
