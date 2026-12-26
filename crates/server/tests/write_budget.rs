//! How much one account may write in an hour, over a real connection: as much
//! as at the reference, by the same count of points, and no more bytes than a
//! disk can take. What the points are and when they come back is tried in
//! `src/respond/budget.rs`, with a clock that can be moved.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use space_support::oauth::{Client, Reply, now};
use space_support::{Person, Server, World, by_members, start};

const HOST: &str = "one.test";

/// Leave to write notes, and everything in any space.
const SCOPE: &str = "atproto repo:com.example.note space:*?authority=*&collection=*&manage=update";

/// Two people and the server they live on.
fn two(world: &std::sync::Arc<World>) -> (Person, Person, Server) {
    let (ann, ben) = (Person::new("ann", HOST), Person::new("ben", HOST));
    let server = start(world, HOST, &[&ann, &ben]);
    (ann, ben, server)
}

/// Asks a procedure with a session's `Authorization` line.
fn post(server: &Server, auth: &str, nsid: &str, body: &Value) -> Reply {
    let headers = format!("{auth}Content-Type: application/json\r\n");
    server.ask("POST", nsid, &headers, &body.to_string())
}

/// What an answer says is left, and that it says the rest as it should.
fn left(reply: &Reply) -> u64 {
    let says = |name: &str| reply.header(name).unwrap_or_else(|| panic!("no {name}"));
    assert_eq!(says("ratelimit-limit"), "5000");
    assert_eq!(says("ratelimit-policy"), "5000;w=3600");
    let ends: u64 = says("ratelimit-reset").parse().unwrap();
    assert!((now()..=now() + 3600).contains(&ends), "{ends}");
    // A page's script may read them.
    let exposed = says("access-control-expose-headers").to_ascii_lowercase();
    for name in ["limit", "reset", "remaining", "policy"] {
        let name = format!("ratelimit-{name}");
        assert!(exposed.split(", ").any(|one| one == name), "{exposed}");
    }
    says("ratelimit-remaining").parse().unwrap()
}

/// So many new posts in one batch.
fn batch(did: &str, count: usize) -> Value {
    let write = json!({
        "$type": "com.atproto.repo.applyWrites#create",
        "collection": "com.example.note",
        "value": {"text": "one of many"},
    });
    json!({"repo": did, "writes": vec![write; count]})
}

#[test]
fn each_write_costs_what_it_costs_at_the_reference() {
    let world = World::new();
    let (ann, _, server) = two(&world);
    let auth = server.app_password(&ann);
    let (did, collection) = (&ann.did, "com.example.note");
    let record = json!({"text": "hello"});
    let at = json!({"repo": did, "collection": collection, "rkey": "one"});
    let with = |more: Value| {
        let mut all = at.clone();
        space_support::put_over(&mut all, more);
        all
    };
    let ask = |method: &str, body: Value| {
        let reply = post(&server, &auth, &format!("com.atproto.repo.{method}"), &body);
        (reply.status, left(&reply))
    };
    let new = with(json!({"record": record}));
    assert_eq!(ask("createRecord", new.clone()), (200, 4997));
    assert_eq!(ask("putRecord", new.clone()), (200, 4995));
    assert_eq!(ask("deleteRecord", at.clone()), (200, 4994));
    // One that is not there costs as much, and so does what is refused.
    assert_eq!(ask("deleteRecord", at.clone()), (200, 4993));
    assert_eq!(ask("createRecord", at.clone()), (400, 4990));
    let write = |what: &str, more: Value| {
        let mut all = json!({
            "$type": format!("com.atproto.repo.applyWrites#{what}"),
            "collection": collection,
            "rkey": "two",
        });
        space_support::put_over(&mut all, more);
        all
    };
    let made = json!({"repo": did, "writes": [
        write("create", json!({"value": record})),
        write("create", json!({"value": record, "rkey": "three"})),
    ]});
    assert_eq!(ask("applyWrites", made), (200, 4984));
    let changed = json!({"repo": did, "writes": [
        write("update", json!({"value": {"text": "other"}})),
        write("delete", json!({"rkey": "three"})),
    ]});
    assert_eq!(ask("applyWrites", changed), (200, 4981));
    // Nothing else is counted.
    let kept = json!({"preferences": []});
    let reply = post(&server, &auth, "app.bsky.actor.putPreferences", &kept);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("ratelimit-limit"), None);
}

#[test]
fn an_account_may_make_as_many_records_in_an_hour_as_at_the_reference_and_no_more() {
    let world = World::new();
    let (ann, ben, server) = two(&world);
    let auth = server.app_password(&ann);
    let apply = "com.atproto.repo.applyWrites";
    for n in 1..=8 {
        let reply = post(&server, &auth, apply, &batch(&ann.did, 200));
        assert_eq!((reply.status, left(&reply)), (200, 5000 - 600 * n));
    }
    // 1,600 records are made and there is room for 66 more. A batch that is
    // more than that is refused whole.
    let reply = post(&server, &auth, apply, &batch(&ann.did, 200));
    assert_eq!(reply.error(), (429, "RateLimitExceeded".into()));
    assert_eq!(left(&reply), 200);
    let wait: u64 = reply.header("retry-after").unwrap().parse().unwrap();
    assert!((3500..=3600).contains(&wait), "{wait}");
    let reply = post(&server, &auth, apply, &batch(&ann.did, 66));
    assert_eq!((reply.status, left(&reply)), (200, 2));
    let reply = post(&server, &auth, apply, &batch(&ann.did, 1));
    assert_eq!(reply.status, 429);
    // Another of the account's sessions has no more than this one, and
    // another account has all of its own.
    let second = server.app_password(&ann);
    let reply = post(&server, &second, apply, &batch(&ann.did, 1));
    assert_eq!(reply.status, 429);
    let bens = server.app_password(&ben);
    let reply = post(&server, &bens, apply, &batch(&ben.did, 1));
    assert_eq!((reply.status, left(&reply)), (200, 4997));
}

#[test]
fn an_account_may_not_send_more_than_64_megabytes_of_writes_in_an_hour() {
    let world = World::new();
    let (ann, _, server) = two(&world);
    let auth = server.app_password(&ann);
    // Nothing comes of these, so that the disk of whoever runs this is spared.
    let body = json!({
        "repo": ann.did,
        "collection": "com.example.note",
        "rkey": "none",
        "more": "a".repeat(2_000_000),
    });
    let delete = "com.atproto.repo.deleteRecord";
    let fit = 64 * 1024 * 1024 / body.to_string().len();
    for _ in 0..fit {
        assert_eq!(post(&server, &auth, delete, &body).status, 200);
    }
    let reply = post(&server, &auth, delete, &body);
    assert_eq!(reply.error(), (429, "RateLimitExceeded".into()));
    // It says which of the two it was, since points are left.
    assert_eq!(reply.header("ratelimit-limit"), Some("67108864"));
    assert_eq!(reply.header("ratelimit-policy"), Some("67108864;w=3600"));
    assert!(reply.text().contains("bytes"), "{}", reply.text());
    // A post still has room.
    let post_of = json!({"repo": ann.did, "collection": "com.example.note", "record": {"n": 1}});
    let reply = post(&server, &auth, "com.atproto.repo.createRecord", &post_of);
    assert_eq!(reply.status, 200);
}

#[test]
fn records_in_spaces_are_counted_apart_and_cost_the_same() {
    let world = World::new();
    let (ann, ben, server) = two(&world);
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, SCOPE);
    let space = ann.space("den");
    server.keep_space(&ann, &space, &by_members(false, false), &[]);
    let at =
        json!({"repo": ann.did, "space": space, "collection": "com.example.note", "rkey": "a"});
    let with = |more: Value| {
        let mut all = at.clone();
        space_support::put_over(&mut all, more);
        all
    };
    let ask = |method: &str, body: Value| {
        let reply = session.post(method, &body);
        (reply.status, left(&reply), reply.text())
    };
    let record = json!({"record": {"text": "hello"}});
    let mut has = 5000;
    let mut costs = |method: &str, body: Value, points: u64| {
        let (status, left, text) = ask(method, body);
        assert_eq!(status, 200, "{method}: {text}");
        has -= points;
        assert_eq!(left, has, "{method}");
    };
    costs("com.atproto.space.createRecord", with(record.clone()), 3);
    costs("com.atproto.space.putRecord", with(record.clone()), 2);
    costs("com.atproto.space.deleteRecord", at.clone(), 1);
    let writes = json!([
        {"$type": "com.atproto.space.applyWrites#create", "collection": "com.example.note", "rkey": "b", "value": {"n": 1}},
        {"$type": "com.atproto.space.applyWrites#create", "collection": "com.example.note", "rkey": "c", "value": {"n": 2}},
    ]);
    let all = json!({"repo": ann.did, "space": space, "writes": writes});
    costs("com.atproto.space.applyWrites", all, 6);
    let clear = json!({"repo": ann.did, "space": space});
    costs("com.atproto.space.clearRecords", clear, 1);
    // Who is a member is counted with them.
    let members =
        json!({"space": space, "members": [{"did": ben.did, "read": true, "write": true}]});
    costs("com.atproto.memberspace.putMembers", members, 2);
    let gone = json!({"space": space, "dids": [ben.did]});
    costs("com.atproto.memberspace.removeMembers", gone, 1);
    // None of it is off what there is for public records.
    let public = json!({"repo": ann.did, "collection": "com.example.note", "record": {"n": 1}});
    let reply = session.post("com.atproto.repo.createRecord", &public);
    assert_eq!((reply.status, left(&reply)), (200, 4997));
}

/// Three apps of the owner's that may write nowhere, and what each asks for in
/// vain. One was only told who the owner is, one may read in spaces, and the
/// scope of one names no collection to write to.
#[test]
fn an_app_that_may_write_nothing_uses_nothing_up() {
    let world = World::new();
    let (ann, _, server) = two(&world);
    let own = server.app_password(&ann);
    let space = ann.space("den");
    let much = json!({
        "repo": ann.did,
        "space": space,
        "collection": "com.example.note",
        "record": {"text": "a".repeat(2_000_000)},
    });
    let scopes = [
        "atproto",
        "atproto space:*?authority=*&action=read",
        "atproto space:*?authority=*",
    ];
    for (n, scope) in (1..).zip(scopes) {
        let app = Client::public(n);
        let session = server.sign_in(&ann, &app, scope);
        // More than there is for an hour, by the bytes.
        for _ in 0..40 {
            let reply = session.post("com.atproto.space.createRecord", &much);
            assert_eq!(reply.error(), (403, "ScopeMissingError".into()), "{scope}");
        }
        let reply = session.post("com.atproto.repo.createRecord", &much);
        assert_eq!(reply.error(), (403, "ScopeMissingError".into()), "{scope}");
    }
    let note = json!({"repo": ann.did, "collection": "com.example.note", "record": {"n": 1}});
    let reply = post(&server, &own, "com.atproto.repo.createRecord", &note);
    assert_eq!((reply.status, left(&reply)), (200, 4997));
    // Nor is anything gone of what there is for spaces.
    let app = Client::public(9);
    let session = server.sign_in(&ann, &app, SCOPE);
    let note =
        json!({"space": space, "repo": ann.did, "collection": "com.example.note", "rkey": "a"});
    let reply = session.post("com.atproto.space.deleteRecord", &note);
    assert_eq!((reply.status, left(&reply)), (200, 4999));
}

/// An app that may write in spaces and nowhere else can use up what there is for
/// those. Public posts have as much of their own, in bytes as in points.
#[test]
fn an_app_let_into_spaces_cannot_keep_its_person_from_posting() {
    let world = World::new();
    let (ann, _, server) = two(&world);
    let own = server.app_password(&ann);
    let scope = "atproto space:*?authority=*&collection=*";
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, scope);
    // As large as a write may be, which 32 times is all there is. Refused for
    // what is in it, so that the disk of whoever runs this is spared.
    let with = |record: String| {
        json!({
            "repo": ann.did,
            "space": ann.space("den"),
            "collection": "com.example.note",
            "record": record,
        })
    };
    let most = 2 * 1024 * 1024;
    let much = with("a".repeat(most - with(String::new()).to_string().len()));
    let ask = || session.post("com.atproto.space.createRecord", &much);
    for _ in 0..32 {
        assert_eq!(ask().status, 400);
    }
    let reply = ask();
    assert_eq!(reply.error(), (429, "RateLimitExceeded".into()));
    assert_eq!(reply.header("ratelimit-limit"), Some("67108864"));
    let note = json!({"repo": ann.did, "collection": "com.example.note", "record": {"n": 1}});
    let reply = post(&server, &own, "com.atproto.repo.createRecord", &note);
    assert_eq!((reply.status, left(&reply)), (200, 4997));
}
