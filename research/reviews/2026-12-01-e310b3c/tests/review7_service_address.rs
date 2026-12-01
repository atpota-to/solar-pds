//! `App::set_service` (and so `serve --service`) checks the address it is
//! given with `check_service`, whose comment says: "`https://`, or
//! `http://` for one on this machine or a test's, a host, perhaps a port,
//! and nothing more". The code takes `http://` for any host, so a typo or a
//! copied example sends every service token, and every request body and
//! answer, in clear over the internet. It also takes ports that do not
//! parse and hosts with more than one colon, which `solarpds_fetch` then
//! refuses on every request (502 "the request could not be sent on as it
//! is") instead of the server refusing to start.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod review7_support;

use review7_support::*;
use solarpds_server::{App, Config};
use solarpds_store::Store;

#[test]
fn addresses_that_cannot_be_right_are_refused_at_start() {
    let dir = TempDir::new("review7-service-address");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let mut app = App::new(
        store,
        Config {
            hostname: HOST.into(),
        },
    )
    .unwrap();
    // Fine: TLS to a public host, and plain HTTP on this machine.
    app.set_service(APPVIEW, "https://api.bsky.app").unwrap();
    app.set_service(APPVIEW, "http://127.0.0.1:2584").unwrap();
    // Not fine.
    let taken: Vec<&str> = [
        "http://api.bsky.app",
        "http://appview.example.com:8080",
        "https://api.bsky.app:99999",
        "https://api.bsky.app:",
        "https://a:b:c",
    ]
    .into_iter()
    .filter(|url| app.set_service(APPVIEW, url).is_ok())
    .collect();
    assert!(
        taken.is_empty(),
        "taken as a service's address: {taken:?}"
    );
}
