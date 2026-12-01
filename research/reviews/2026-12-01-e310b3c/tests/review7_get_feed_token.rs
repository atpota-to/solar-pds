//! A custom feed, as the Bluesky app asks for it: `app.bsky.feed.getFeed`.
//! The reference does not pass this one on like the rest (api/app/bsky/feed/
//! getFeed.js): it reads the feed's generator record from the AppView to
//! find the feed generator's DID, then sends `getFeed` to the AppView with a
//! service token whose `aud` is the feed generator's DID and whose `lxm` is
//! `app.bsky.feed.getFeedSkeleton`. The AppView accepts that token (it skips
//! the audience check for getFeed) and hands it on to the feed generator,
//! which checks that the token is for it. Here the token is for the
//! AppView and for `getFeed`, so a feed generator that checks the token
//! cannot tell who is asking.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod review7_support;

use review7_support::*;
use serde_json::json;
use solarpds_server::Limits;
use std::sync::Arc;

const FEED: &str = "at://did:plc:zzzzzzzzzzzzzzzzzzzzzzzz/app.bsky.feed.generator/whats-hot";
const FEED_DID: &str = "did:web:feeds.test";

fn appview(seen: &Seen) -> Vec<u8> {
    if seen.target.starts_with("/xrpc/com.atproto.repo.getRecord") {
        let body = json!({
            "uri": FEED,
            "cid": "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm",
            "value": {
                "$type": "app.bsky.feed.generator",
                "did": FEED_DID,
                "displayName": "Discover",
                "createdAt": "2023-05-01T00:00:00.000Z"
            }
        });
        return json_answer(200, body.to_string().as_bytes());
    }
    if seen.target.starts_with("/xrpc/app.bsky.feed.getFeed") {
        return json_answer(200, br#"{"feed":[]}"#);
    }
    echo(seen)
}

#[test]
fn a_custom_feed_carries_a_token_for_its_feed_generator() {
    let stand = Stand::start(Arc::new(appview));
    let server = start(
        "review7-getfeed",
        Limits::default(),
        &[(APPVIEW, stand.url())],
    );
    let access = sign_in(&server, &server.password);
    let reply = call(
        &server,
        "GET",
        &format!("app.bsky.feed.getFeed?feed={FEED}&limit=30"),
        &format!("Authorization: Bearer {access}\r\n"),
        "",
    );
    assert_eq!(reply.status, 200);
    let seen = stand.seen();
    let get_feed = seen
        .iter()
        .find(|s| s.target.starts_with("/xrpc/app.bsky.feed.getFeed"))
        .expect("getFeed reached the AppView");
    let claims = get_feed.claims();
    assert_eq!(
        (claims["aud"].as_str(), claims["lxm"].as_str()),
        (Some(FEED_DID), Some("app.bsky.feed.getFeedSkeleton")),
        "the feed generator is handed a token that is not for it"
    );
}
