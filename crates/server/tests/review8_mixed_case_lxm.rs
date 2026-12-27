//! The checks on which methods a service token may be made for are
//! case-sensitive here and case-insensitive in the reference (`LxmSet` and
//! `LxmPrefix` in pipethrough.js lowercase the method first). Services built
//! on the reference's xrpc-server route `/xrpc/CHAT.bsky.convo.sendMessage`
//! to `chat.bsky.convo.sendMessage` (Express paths are case-insensitive) and
//! check the token's `lxm` against the path as sent, so a token for
//! `CHAT.bsky.convo.sendMessage` is accepted there. With the check
//! case-sensitive, an ordinary app password, which the reference keeps away
//! from direct messages, has the server sign tokens for them, and tokens for
//! the account-management methods no service token may be made for.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod review8_support;

use review8_support::*;
use serde_json::json;
use solarpds_server::Limits;
use std::sync::Arc;

#[test]
fn direct_messages_in_another_case_still_need_a_privileged_password() {
    let chat = Stand::start(Arc::new(echo));
    let server = start(
        "review7-case-chat",
        Limits::default(),
        &[(CHAT, chat.url())],
    );
    // An ordinary app password, as given to a third-party client.
    let access = sign_in(&server, &server.password);
    let message = json!({"convoId": "c1", "message": {"text": "hello"}}).to_string();
    for nsid in [
        "chat.bsky.convo.sendMessage",
        "CHAT.bsky.convo.sendMessage",
        "chat.BSKY.convo.sendMessage",
        "Chat.Bsky.convo.sendMessage",
    ] {
        let reply = call(
            &server,
            "POST",
            nsid,
            &format!(
                "Authorization: Bearer {access}\r\natproto-proxy: {CHAT}\r\nContent-Type: application/json\r\n"
            ),
            &message,
        );
        let seen = chat.seen();
        assert_eq!(
            reply.error(),
            (400, "InvalidToken".into()),
            "{nsid} was passed on with a token for {}",
            seen.last()
                .map(|s| s.claims()["lxm"].to_string())
                .unwrap_or_default()
        );
    }
    assert!(chat.seen().is_empty());
}

/// The same lists are used by `getServiceAuth` (added in 3c25299), which
/// hands the token to the client itself.
#[test]
fn get_service_auth_in_another_case_is_refused_too() {
    let server = start("review7-case-getserviceauth", Limits::default(), &[]);
    let access = sign_in(&server, &server.password);
    let auth = format!("Authorization: Bearer {access}\r\n");
    for lxm in [
        "chat.bsky.convo.sendMessage",
        "CHAT.bsky.convo.sendMessage",
        "com.atproto.server.createAppPassword",
        "COM.atproto.server.createAppPassword",
    ] {
        let reply = call(
            &server,
            "GET",
            &format!("com.atproto.server.getServiceAuth?aud=did:web:api.bsky.chat&lxm={lxm}"),
            &auth,
            "",
        );
        assert_eq!(
            reply.error(),
            (400, "InvalidRequest".into()),
            "a token for {lxm} was given to an ordinary app password"
        );
    }
}

/// Refused as every method about an account is that this server has not, since
/// that became the rule. It was 400 `InvalidToken`, as in the reference, when
/// only the methods on its list were refused.
#[test]
fn protected_methods_in_another_case_are_still_refused() {
    let appview = Stand::start(Arc::new(echo));
    let server = start(
        "review7-case-protected",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    let access = sign_in(&server, &server.privileged);
    for nsid in [
        "com.atproto.server.createAppPassword",
        "COM.ATPROTO.server.createAppPassword",
        "com.atproto.identity.SignPlcOperation",
        "com.atproto.server.GetSession",
    ] {
        let reply = call(
            &server,
            "GET",
            nsid,
            &format!("Authorization: Bearer {access}\r\natproto-proxy: {APPVIEW}\r\n"),
            "",
        );
        let seen = appview.seen();
        assert_eq!(
            reply.error(),
            (501, "MethodNotImplemented".into()),
            "{nsid} was passed on with a token for {}",
            seen.last()
                .map(|s| s.claims()["lxm"].to_string())
                .unwrap_or_default()
        );
    }
    assert!(appview.seen().is_empty());
}
