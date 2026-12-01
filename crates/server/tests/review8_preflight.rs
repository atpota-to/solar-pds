//! A web page's preflight for a method that is passed on. A browser asks
//! `OPTIONS` before any request that carries an `Authorization` header, as
//! every request of the Bluesky web app to its PDS does, and sends the real
//! request only if the preflight is answered 2xx with the right
//! `Access-Control-*` headers. The reference answers every preflight with
//! the `cors` middleware before any route. Here the preflight for
//! `app.bsky.*`, `chat.bsky.*` and `createReport` is taken for a request to
//! pass on, and refused 400 "XRPC requests only supports GET and POST".

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod review8_support;

use review8_support::*;
use solarpds_server::Limits;
use std::sync::Arc;

fn preflight(server: &Server, nsid: &str) -> Reply {
    call(
        server,
        "OPTIONS",
        nsid,
        "Origin: https://bsky.app\r\nAccess-Control-Request-Method: GET\r\n\
         Access-Control-Request-Headers: authorization,atproto-accept-labelers\r\n",
        "",
    )
}

#[test]
fn a_preflight_for_a_passed_on_method_is_allowed() {
    let appview = Stand::start(Arc::new(echo));
    let server = start(
        "review7-preflight",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    // A method answered here: the preflight is allowed, as it should be.
    let here = preflight(&server, "com.atproto.repo.getRecord");
    assert_eq!(here.status, 204);
    assert_eq!(here.header("access-control-allow-origin"), Some("*"));

    // The methods the web app asks most: the timeline, a profile, the
    // notification count, direct messages, a report.
    for nsid in [
        "app.bsky.feed.getTimeline",
        "app.bsky.actor.getProfile",
        "app.bsky.notification.getUnreadCount",
        "chat.bsky.convo.getLog",
        "com.atproto.moderation.createReport",
    ] {
        let reply = preflight(&server, nsid);
        assert!(
            (200..300).contains(&reply.status),
            "{nsid}: the preflight was answered {} {}",
            reply.status,
            String::from_utf8_lossy(&reply.body)
        );
        assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
        assert!(
            reply
                .header("access-control-allow-headers")
                .is_some_and(|h| h.contains("authorization")),
            "{nsid}: the page may not send its token"
        );
    }
    // Nothing was passed on for a preflight.
    assert!(appview.seen().is_empty());
}
