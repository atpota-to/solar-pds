//! What an answer says to whatever is on its way: a cache, a proxy, the
//! browser. What was given to somebody signed in is kept nowhere, what anybody
//! may read can be, and nothing is taken for another type than it says.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod review8_support;

use review8_support::{APPVIEW, DID, Reply, Stand, call, sign_in, start};
use serde_json::json;
use solarpds_server::Limits;
use std::sync::Arc;

const JSON: &str = "Content-Type: application/json\r\n";

/// A service that answers everything with a page, as none should. It would also
/// have its answer kept for a day.
fn page() -> Stand {
    let page = "<script>alert(1)</script>";
    let answer = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: public, max-age=86400\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    Stand::start(Arc::new(move |_| answer.clone().into_bytes()))
}

/// Every value of a header, which should be there once at most.
fn all<'a>(reply: &'a Reply, name: &str) -> Vec<&'a str> {
    let named = reply.headers.iter().filter(|(n, _)| n == name);
    named.map(|(_, value)| value.as_str()).collect()
}

#[test]
fn what_somebody_signed_in_is_given_is_kept_by_nobody_on_the_way() {
    let service = page();
    let services = [(APPVIEW, service.url())];
    let server = start("keep-signed-in", Limits::default(), &services);
    let token = format!(
        "Authorization: Bearer {}\r\n",
        sign_in(&server, &server.password)
    );
    let (get, post) = ("GET", "POST");
    let sign_in = json!({"identifier": DID, "password": server.password}).to_string();
    let record = json!({
        "repo": DID,
        "collection": "com.example.note",
        "record": {"$type": "com.example.note"},
    })
    .to_string();
    let repo = format!("com.atproto.repo.describeRepo?repo={DID}");
    let missing = format!(
        "com.atproto.sync.getBlob?did={DID}&cid=bafkreibme22gw2h7y2h7tg2fhqotaqjucnbc24deqo72b6mkl2egezxhvy"
    );
    for (method, target, headers, body, status) in [
        (
            post,
            "com.atproto.server.createSession",
            JSON,
            &*sign_in,
            200,
        ),
        (get, "com.atproto.server.getSession", &token, "", 200),
        (
            get,
            "com.atproto.server.getServiceAuth?aud=did:web:x.test",
            &token,
            "",
            200,
        ),
        (get, "app.bsky.actor.getPreferences", &token, "", 200),
        (
            post,
            "com.atproto.repo.createRecord",
            &*format!("{token}{JSON}"),
            &*record,
            200,
        ),
        // An owner may read here what nobody else may, so a token counts
        // everywhere.
        (get, &*repo, &token, "", 200),
        // What was refused, as well.
        (get, &*missing, &token, "", 400),
        (
            get,
            "com.atproto.server.getSession",
            "Authorization: Bearer x\r\n",
            "",
            400,
        ),
        (post, "com.atproto.server.createSession", JSON, "{}", 400),
        // Passed on, or not.
        (get, "app.bsky.feed.getTimeline", &token, "", 200),
        (get, "chat.bsky.convo.listConvos", &token, "", 400),
    ] {
        let reply = call(&server, method, target, headers, body);
        assert_eq!(reply.status, status, "{target}: {:?}", reply.headers);
        assert_eq!(
            all(&reply, "cache-control"),
            ["private, no-store"],
            "{target}"
        );
        assert_eq!(all(&reply, "vary"), ["Authorization"], "{target}");
        assert_eq!(
            all(&reply, "x-content-type-options"),
            ["nosniff"],
            "{target}"
        );
    }
}

#[test]
fn what_anybody_may_read_may_be_kept_and_is_taken_for_nothing_else() {
    let server = start("keep-public", Limits::default(), &[]);
    let token = format!(
        "Authorization: Bearer {}\r\n",
        sign_in(&server, &server.password)
    );
    let image = format!("{token}Content-Type: image/png\r\n");
    let blob = call(
        &server,
        "POST",
        "com.atproto.repo.uploadBlob",
        &image,
        "a picture",
    );
    let blob = blob.json()["blob"].clone();
    let record = json!({
        "repo": DID,
        "collection": "com.example.note",
        "record": {"$type": "com.example.note", "picture": blob},
    });
    let headers = format!("{token}{JSON}");
    let made = call(
        &server,
        "POST",
        "com.atproto.repo.createRecord",
        &headers,
        &record.to_string(),
    );
    assert_eq!(made.status, 200);
    let cid = blob["ref"]["$link"].as_str().unwrap();
    for target in [
        "com.atproto.server.describeServer",
        "_health",
        &format!("com.atproto.repo.listRecords?repo={DID}&collection=com.example.note"),
        &format!("com.atproto.sync.getRepo?did={DID}"),
        &format!("com.atproto.sync.getBlob?did={DID}&cid={cid}"),
    ] {
        let reply = call(&server, "GET", target, "", "");
        assert_eq!(reply.status, 200, "{target}");
        assert_eq!(all(&reply, "cache-control"), [""; 0], "{target}");
        assert_eq!(all(&reply, "vary"), [""; 0], "{target}");
        assert_eq!(
            all(&reply, "x-content-type-options"),
            ["nosniff"],
            "{target}"
        );
    }
    // A refusal says it too, whoever made it.
    for target in ["com.example.nothing", "com.atproto.sync.getRepo"] {
        let reply = call(&server, "GET", target, "", "");
        assert_ne!(reply.status, 200, "{target}");
        assert_eq!(
            all(&reply, "x-content-type-options"),
            ["nosniff"],
            "{target}"
        );
    }
}

/// A service chooses what its answers are. A page among them would be one of
/// this server's own to a browser, and could do whatever those can.
#[test]
fn a_page_that_a_service_answers_with_can_do_nothing_here() {
    let service = page();
    let services = [(APPVIEW, service.url())];
    let server = start("keep-passed-on", Limits::default(), &services);
    let token = format!(
        "Authorization: Bearer {}\r\n",
        sign_in(&server, &server.password)
    );
    let reply = call(&server, "GET", "app.bsky.feed.getTimeline", &token, "");
    assert_eq!(reply.header("content-type"), Some("text/html"));
    assert_eq!(
        all(&reply, "content-security-policy"),
        ["default-src 'none'; sandbox"]
    );
    assert_eq!(all(&reply, "x-content-type-options"), ["nosniff"]);
}
