//! What the reference does with a method it does not answer itself and no
//! `atproto-proxy` header: xrpc-server's catchall hands every such request
//! to `proxyHandler`, and `defaultService` sends anything that is not a
//! moderation tool or a report to the AppView (pipethrough.js, the
//! `default:` branch). Not only `app.bsky.*` and `chat.bsky.*`: also
//! `com.atproto.*` methods a PDS does not implement, such as
//! `com.atproto.label.queryLabels`. Here those are 501.
//!
//! `com.atproto.identity.resolveHandle` is the one that matters most: the
//! reference answers it itself, from the AppView for a handle not its own,
//! and the reference's client library calls it for every @-mention when a
//! post is made (RichText.detectFacets), dropping the mention's DID when the
//! call fails. Not answering it here predates this commit; passing it on
//! by default, as the reference's catchall does, would have covered it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod review8_support;

use review8_support::*;
use solarpds_server::Limits;
use std::sync::Arc;

#[test]
fn methods_not_answered_here_go_to_the_appview_by_default() {
    let appview = Stand::start(Arc::new(echo));
    let server = start(
        "review7-unknown-default",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    let access = sign_in(&server, &server.password);
    let auth = format!("Authorization: Bearer {access}\r\n");
    for target in [
        "com.atproto.identity.resolveHandle?handle=someone.else.test",
        "com.atproto.label.queryLabels?uriPatterns=at://did:plc:x",
    ] {
        let reply = call(&server, "GET", target, &auth, "");
        assert_eq!(
            reply.status,
            200,
            "{target}: {}",
            String::from_utf8_lossy(&reply.body)
        );
    }
    assert_eq!(appview.seen().len(), 2);
}
