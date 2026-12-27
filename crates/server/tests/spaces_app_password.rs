//! What an app password is of no use for: tokens for the methods of spaces on
//! another server, which are a way into what an account can read there. The
//! same for an app that signed in with OAuth is in `oauth_spaces.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod review8_support;

use review8_support::*;
use solarpds_server::Limits;
use std::sync::Arc;

/// Methods for spaces, as they are written and as another server may read
/// them.
const METHODS: [&str; 7] = [
    "com.atproto.space.notifyRepoUpdate",
    "com.atproto.space.somethingNew",
    "COM.ATPROTO.space.somethingNew",
    "com.atproto.Space.somethingNew",
    "com.atproto.memberspace.somethingNew",
    "com.atproto.managedspace.somethingNew",
    "com.atproto.personalspace.somethingNew",
];

#[test]
fn no_app_password_gets_a_token_for_a_method_of_spaces() {
    let server = start("spaces-tokens-app", Limits::default(), &[]);
    for password in [&server.password, &server.privileged] {
        let auth = format!("Authorization: Bearer {}\r\n", sign_in(&server, password));
        let ask = |lxm: &str| {
            let nsid = "com.atproto.server.getServiceAuth?aud=did:web:pds.example.com";
            call(&server, "GET", &format!("{nsid}&lxm={lxm}"), &auth, "")
        };
        for lxm in METHODS {
            assert_eq!(ask(lxm).error(), (400, "InvalidRequest".into()), "{lxm}");
        }
        // The name of another method may begin nearly the same.
        assert_eq!(ask("com.atproto.spaces.somethingNew").status, 200);
    }
}

#[test]
fn nothing_for_spaces_is_passed_on_for_an_app_password() {
    let elsewhere = Stand::start(Arc::new(echo));
    let limits = Limits::default();
    let server = start("spaces-proxy-app", limits, &[(APPVIEW, elsewhere.url())]);
    for password in [&server.password, &server.privileged] {
        let access = sign_in(&server, password);
        let headers = format!("Authorization: Bearer {access}\r\natproto-proxy: {APPVIEW}\r\n");
        for lxm in METHODS {
            // The first is one of this server's own, and is asked for with
            // POST.
            let verb = if lxm == METHODS[0] { "POST" } else { "GET" };
            let reply = call(&server, verb, lxm, &headers, "");
            assert_eq!(reply.error(), (400, "InvalidToken".into()), "{lxm}");
        }
    }
    assert!(elsewhere.seen().is_empty());
}
