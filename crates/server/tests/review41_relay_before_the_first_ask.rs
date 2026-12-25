//! Review 41: a relay without a cursor that comes before the server has asked it.
//!
//! A relay that has read nothing here yet is told of what was written before, if it
//! comes while a relay is asked or within a minute after. On a box with a
//! supervisor (`serve --waking`) nothing is asked until the wake checklist has
//! passed. The relay does not wait for that: Bluesky's dials a server it has lost by
//! itself, every few seconds. So after a power cut it can be back before the first
//! ask, and when this was reviewed it was told of what was written next alone. The
//! ask that followed could not mend it. The relay said yes, since it was reading, and
//! did nothing. What it had not read stayed here for good, since it had a cursor from
//! the next event on.
//!
//! Which relay has no cursor and dials by itself: one asked by hand or by `wake
//! --crawl`, to which nothing was written since (`seq` is -1). It is the one of which
//! docs/server.md says to start the server again to have it told of the rest.
//!
//! Without `--waking` there was the same gap between the first connection that is
//! taken and the first ask, for less than a thousandth of a second: of 200 servers
//! that had a reader waiting as they started, 21 told it nothing.
//!
//! Now, with `--crawl`, whoever comes without a cursor before the first ask is over
//! begins with the oldest event that is kept.

#![allow(clippy::unwrap_used)]

mod review41_relay_support;
use review41_relay_support::common::TempDir;
use review41_relay_support::{DID, clock, hears, post, reader};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Crawl, Limits, serve};
use solarpds_store::{PowerState, Store};
use std::net::TcpListener;
use std::sync::mpsc::channel;
use std::time::Duration;

#[test]
fn a_relay_that_is_back_before_writes_are_open_is_told_of_what_was_written() {
    let dir = TempDir::new("review41-before");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
    store.create_account(DID, &key, clock()).unwrap();
    post(&store, "before-the-power-cut", clock());
    store.set_power(PowerState::Waking, None, clock()).unwrap();
    let hostname = "pds.test".into();
    let mut app = App::new(store, Config { hostname }).unwrap();
    let (asked, is_asked) = channel();
    let request = move |_: &str| {
        asked.send(()).unwrap();
        Ok(())
    };
    let relays = vec!["relay.test".into()];
    app.set_crawl(Crawl::new("pds.test", relays, Box::new(request)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener, app, Limits::default()));

    let mut relay = reader(address, None);
    // `solarpds wake`, and the relay is asked. It reads already, and says yes.
    let store = Store::open_existing(&path).unwrap();
    store.set_power(PowerState::Awake, None, clock()).unwrap();
    is_asked.recv_timeout(Duration::from_secs(20)).unwrap();
    post(&store, "after", clock());
    let mut heard = Vec::new();
    while heard.last().is_none_or(|last| last != "after") {
        heard.push(hears(&mut relay));
    }
    assert!(
        heard.iter().any(|post| post == "before-the-power-cut"),
        "it was told of no more than {heard:?}"
    );
}
