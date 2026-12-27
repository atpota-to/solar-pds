//! Review 41: readers without a cursor that come while relays are asked, with
//! everything going on at once.
//!
//! One relay hangs, one says no and one says yes, and somebody writes all the
//! while. Readers without a cursor come at any moment of that, some of them slow
//! to read. Each has to be told of every event that is kept, from the oldest on, in
//! order and none twice, and of what is written after it came. What was trimmed
//! before is not mentioned, since none of them asked for it. One with a cursor hears
//! of what came after that and of nothing before.
//!
//! It held when it was written, and nothing else holds what is so with more than
//! one reader and while somebody writes.

#![allow(clippy::unwrap_used)]

mod review41_relay_support;
use review41_relay_support::common::TempDir;
use review41_relay_support::{DAY, DID, clock, hears, post, reader};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Crawl, Failed, Limits, serve};
use solarpds_store::Store;
use std::net::TcpListener;
use std::time::Duration;

/// How many posts are written, and how many readers come meanwhile.
const POSTS: usize = 240;
const READERS: usize = 12;

#[test]
fn readers_without_a_cursor_miss_nothing_and_hear_nothing_twice() {
    let dir = TempDir::new("review41-minute");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
    // The account and its first posts are older than events are kept, and go with
    // the first post of today.
    let days_ago = clock() - 4 * DAY;
    store.create_account(DID, &key, days_ago).unwrap();
    for old in ["old-1", "old-2"] {
        post(&store, old, days_ago);
    }
    post(&store, "p0", clock());
    let hostname = "pds.test".into();
    let mut app = App::new(store, Config { hostname }).unwrap();
    let request = |relay: &str| {
        let (why, answered) = (format!("{relay}: no"), relay == "says-no");
        if relay == "hangs" {
            std::thread::sleep(Duration::from_secs(2));
        }
        (relay == "says-yes")
            .then_some(())
            .ok_or(Failed { why, answered })
    };
    let relays = ["hangs", "says-no", "says-yes"].map(str::to_owned);
    app.set_crawl(Crawl::new("pds.test", relays.into(), Box::new(request)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let limits = Limits {
        max_subscribers: 32,
        subscribers_per_address: 32,
        subscribers_per_group: 32,
        ..Limits::default()
    };
    std::thread::spawn(move || serve(listener, app, limits));
    std::thread::sleep(Duration::from_millis(100));

    let writer = std::thread::spawn(move || {
        let store = Store::open_existing(&path).unwrap();
        for n in 1..=POSTS {
            post(&store, &format!("p{n}"), clock());
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let mut readers = Vec::new();
    for n in 0..READERS {
        std::thread::sleep(Duration::from_millis(100));
        let mut reader = reader(address, None);
        readers.push(std::thread::spawn(move || {
            for expected in 0..=POSTS {
                if n % 3 == 0 && expected % 40 == 0 {
                    std::thread::sleep(Duration::from_millis(100));
                }
                assert_eq!(hears(&mut reader), format!("p{expected}"), "reader {n}");
            }
        }));
    }
    let now = clock();
    let mut other = reader(address, Some(now));
    let first = hears(&mut other);
    let first: usize = first.strip_prefix('p').unwrap().parse().unwrap();
    assert!(
        first > READERS,
        "it was told of what came before its cursor"
    );
    for expected in first + 1..=POSTS {
        assert_eq!(hears(&mut other), format!("p{expected}"));
    }
    writer.join().unwrap();
    for reader in readers {
        reader.join().unwrap();
    }
}
