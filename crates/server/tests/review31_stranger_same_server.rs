//! Review of 5e56bf4. In a space that is left to an app, the app is asked
//! about every writer whose server says that they have written. That takes a
//! turn, and each network has thirty of those in five minutes, one at a time.
//! A server is one network, however many live there. (For looking up who they
//! are that has been thought of: a network may do that three hundred times,
//! "because a large server is one network and sends notices for all who live
//! there".)
//!
//! So whoever has an account on the same server as the members of such a space
//! can keep them out of it. They need no leave: they write in the space from
//! their own account, which their server lets them and tells this one of, and
//! the app says no each time. Thirty of those in five minutes, one in ten
//! seconds, and no member on that server is heard, nor any reader's app that
//! asks from there. It need not even be meant: members of one server who write
//! more than six times a minute between them use it up themselves, and what
//! is over is told ever later.
//!
//! The control: the member is heard after twenty-nine.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_server::Told;
use solarpds_syntax::Tid;
use space_support::oauth::{Reply, now};
use space_support::{Person, World, start};

/// Word that a repo has changed.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";

/// What a member's server is answered for them, after it has said this often
/// that a stranger wrote, who has an account there as well.
fn member_after(notices: i64) -> Reply {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "large.test");
    let cat = Person::new("cat", "large.test");
    let home = start(&world, "home.test", &[&ann]);
    ben.publish(&world);
    cat.publish(&world);
    let document = json!({
        "id": "did:web:manager.test",
        "service": [{
            "id": "#access",
            "type": "SpaceManager",
            "serviceEndpoint": "https://manager.test",
        }],
    });
    world.put(
        "https://manager.test/.well-known/did.json",
        document.to_string(),
    );
    let him = ben.did.replace(':', "%3A");
    world.does(
        "https://manager.test/xrpc/com.atproto.managedspace.checkAccess",
        move |asked| {
            let may = asked.at.contains(&him);
            Told {
                status: 200,
                retry_after: None,
                body: json!({"read": may, "write": may}).to_string().into_bytes(),
            }
        },
    );
    let space = ann.space("managed");
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    home.keep_space(&ann, &space, &policy, &[]);

    let tell = |who: &Person, from_now: i64| {
        let micros = (now() as i64 + from_now) * 1_000_000;
        let token = who.service_token(&format!("{}#atproto_pds", ann.did), UPDATE, json!({}));
        let body = json!({
            "space": space,
            "repo": who.did,
            "repoRev": Tid::from_parts(micros as u64, 1).unwrap().to_string(),
            "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
        });
        let headers =
            format!("Content-Type: application/json\r\nX-Forwarded-For: 198.51.100.7\r\n{token}");
        home.ask("POST", UPDATE, &headers, &body.to_string())
    };
    for n in 0..notices {
        let reply = tell(&cat, n - 100);
        assert_eq!(reply.error(), (400, "SpaceNotFound".into()), "{n}");
    }
    tell(&ben, 0)
}

#[test]
fn a_member_is_heard_after_a_stranger_on_the_same_server_wrote_thirty_times() {
    let reply = member_after(30);
    let again = reply.header("retry-after").unwrap_or("none");
    let status = reply.status;
    assert_eq!(status, 200, "come back in {again} s: {}", reply.text());
}

/// The control.
#[test]
fn a_member_is_heard_after_a_stranger_on_the_same_server_wrote_a_little_less() {
    let reply = member_after(29);
    assert_eq!(reply.status, 200, "{}", reply.text());
}
