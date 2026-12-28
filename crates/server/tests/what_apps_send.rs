//! What apps send that is not quite as it should be, and what comes of it: a like
//! that is made twice, for one. As the reference answers it, but where a test says
//! otherwise.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Reply, Server, request, start};
use serde_json::{Value, json};
use solarpds_drisl::Cid;

const LIKE: &str = "app.bsky.feed.like";
const CREATE: &str = "com.atproto.repo.createRecord";
const PUT: &str = "com.atproto.repo.putRecord";

/// An app that is signed in with an app password.
struct App<'s> {
    server: &'s Server,
    bearer: String,
}

impl App<'_> {
    fn new(server: &Server) -> App<'_> {
        let who = json!({"identifier": HANDLE, "password": server.app_password});
        let target = "/xrpc/com.atproto.server.createSession";
        let json = "Content-Type: application/json\r\n";
        let session = request(server, "POST", target, json, &who.to_string()).json();
        let bearer = format!(
            "Authorization: Bearer {}\r\n",
            session["accessJwt"].as_str().unwrap()
        );
        App { server, bearer }
    }

    fn post(&self, nsid: &str, input: &Value) -> Reply {
        let headers = format!("{}Content-Type: application/json\r\n", self.bearer);
        let target = format!("/xrpc/{nsid}");
        request(self.server, "POST", &target, &headers, &input.to_string())
    }

    /// Makes a record, and gives its key.
    #[track_caller]
    fn make(&self, record: &Value, more: Value) -> String {
        let mut input = json!({"repo": DID, "collection": record["$type"], "record": record});
        for (name, value) in more.as_object().unwrap() {
            input[name] = value.clone();
        }
        let reply = self.post(CREATE, &input);
        assert_eq!(reply.status, 200, "{}", reply.text());
        key_of(&reply.json()["uri"])
    }

    /// The keys of a collection's records, newest first.
    fn keys(&self, collection: &str) -> Vec<String> {
        let target =
            format!("/xrpc/com.atproto.repo.listRecords?repo={DID}&collection={collection}");
        let reply = request(self.server, "GET", &target, "", "").json();
        let records = reply["records"].as_array().unwrap();
        records
            .iter()
            .map(|record| key_of(&record["uri"]))
            .collect()
    }
}

fn key_of(uri: &Value) -> String {
    let uri = uri.as_str().unwrap();
    uri.rsplit('/').next().unwrap().to_owned()
}

/// A like, a repost, a follow or a block.
fn of(collection: &str, subject: Value) -> Value {
    json!({"$type": collection, "subject": subject, "createdAt": "2026-12-22T00:00:00.000Z"})
}

fn like(post: &str) -> Value {
    let uri = format!("at://did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/app.bsky.feed.post/{post}");
    of(
        LIKE,
        json!({"uri": uri, "cid": Cid::of_raw(b"a post").to_string()}),
    )
}

#[test]
fn of_a_like_made_twice_one_is_left() {
    let server = start("sent-twice");
    let app = App::new(&server);
    let follow = |collection: &str| of(collection, json!("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"));
    let mut repost = like("one");
    repost["$type"] = json!("app.bsky.feed.repost");
    for record in [
        like("one"),
        repost,
        follow("app.bsky.graph.follow"),
        follow("app.bsky.graph.block"),
    ] {
        let collection = record["$type"].as_str().unwrap();
        let first = app.make(&record, json!({}));
        // The answer is that of any new record: it has a place of its own.
        let second = app.make(&record, json!({}));
        assert_ne!(first, second);
        let left = app.keys(collection);
        assert_eq!(left, std::slice::from_ref(&second), "{collection}");
        // So taking it back takes it back.
        let gone = json!({"repo": DID, "collection": collection, "rkey": second});
        let reply = app.post("com.atproto.repo.deleteRecord", &gone);
        assert_eq!(reply.status, 200, "{}", reply.text());
        assert!(app.keys(collection).is_empty(), "{collection}");
    }

    // Of another post it is another like. One that is asked for unchecked is made
    // beside the first, and so is one of a batch or one put at a place: only an app
    // that makes one record is likely to not know of the other.
    let one = app.make(&like("one"), json!({}));
    let two = app.make(&like("two"), json!({}));
    let unchecked = app.make(&like("one"), json!({"validate": false}));
    assert_eq!(app.keys(LIKE), [unchecked, two.clone(), one]);
    let write = json!({"$type": "com.atproto.repo.applyWrites#create", "collection": LIKE, "value": like("one")});
    let reply = app.post(
        "com.atproto.repo.applyWrites",
        &json!({"repo": DID, "writes": [write]}),
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    let put =
        json!({"repo": DID, "collection": LIKE, "rkey": "3zzzzzzzzzzzz", "record": like("one")});
    assert_eq!(app.post(PUT, &put).status, 200);
    assert_eq!(app.keys(LIKE).len(), 5);

    // With a commit expected that is not the last any more, all stays as it is.
    let stale = json!({
        "repo": DID,
        "collection": LIKE,
        "record": like("one"),
        "swapCommit": Cid::of_raw(b"a commit").to_string(),
    });
    let refused = app.post(CREATE, &stale);
    assert_eq!(refused.error(), (400, "InvalidSwap".into()));
    assert_eq!(app.keys(LIKE).len(), 5);
    // And all of them give way to the next.
    let last = app.make(&like("one"), json!({}));
    assert_eq!(app.keys(LIKE), [last, two]);
}

/// The person let it make likes, and not take any out. Nothing is lost by this one: the
/// post is liked before and after.
#[test]
fn an_app_that_may_only_make_likes_replaces_one_too() {
    let server = start("sent-twice-by-an-app");
    let app = Client::public(1);
    let access = app
        .sign_in(&server, "atproto repo:app.bsky.feed.like?action=create")
        .access;
    let input = json!({"repo": DID, "collection": LIKE, "record": like("one")});
    let made: Vec<Reply> = (0..2)
        .map(|_| app.procedure(&server, &access, CREATE, &input))
        .collect();
    for reply in &made {
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    // Counted as the one new record that was asked for.
    let left = |reply: &Reply| -> u32 {
        let left = reply.header("ratelimit-remaining").unwrap();
        left.parse().unwrap()
    };
    assert_eq!(left(&made[0]) - left(&made[1]), 3);
    assert_eq!(
        App::new(&server).keys(LIKE),
        [key_of(&made[1].json()["uri"])]
    );
}
