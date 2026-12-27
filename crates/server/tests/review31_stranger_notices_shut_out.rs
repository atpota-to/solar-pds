//! Review of 5e56bf4. Word that a repo elsewhere has changed is counted, and
//! whoever is not on a space's list of members is counted as a stranger: 600
//! an hour for a space, and 3,000 for the whole server. The count is used up
//! by anybody with a DID, before anybody looks whether they may write. A
//! space that is left to an app has no list, so everybody who writes in one is
//! a stranger there, those the app let write yesterday too. The same goes for
//! a space with `publicWrite` and whoever is not on its list.
//!
//! So 600 notices for one space, or 3,000 for five that never were, turn away
//! every writer whose repo is elsewhere for the rest of the hour. Two DIDs
//! are enough for the hour, and eight for the day, and all of it can come from
//! one address. It is enough to do it again as each hour ends. The reference's
//! server tries again no more than once an hour, and for a day: then what was
//! written is told to nobody, and no reader sees it until that writer writes
//! once more. The reference counts for each writer alone.
//!
//! The controls: the same writer is heard while nobody else says anything,
//! and one on a list of members is heard whatever the strangers send.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use solarpds_server::Told;
use solarpds_syntax::Tid;
use space_support::oauth::{Reply, now};
use space_support::{Person, Server, World, by_members, start};
use std::sync::Arc;

/// Word that a repo has changed.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";

/// Ann, who keeps spaces, on her server, and Ben, who writes from another.
struct Cast {
    /// The internet.
    world: Arc<World>,
    /// Ann's server.
    home: Server,
    /// Who keeps the spaces.
    ann: Person,
    /// Who writes in them.
    ben: Person,
}

/// Starts it all.
fn cast() -> Cast {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "away.test");
    let home = start(&world, "home.test", &[&ann]);
    ben.publish(&world);
    // The app that says who may write: Ben may, and nobody else.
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
    let him = ben.did.clone();
    world.does(
        "https://manager.test/xrpc/com.atproto.managedspace.checkAccess",
        move |asked| Told {
            status: 200,
            retry_after: None,
            body: json!({"read": true, "write": asked.at.contains(&him.replace(':', "%3A")) || asked.at.contains(&him)})
                .to_string()
                .into_bytes(),
        },
    );
    Cast {
        world,
        home,
        ann,
        ben,
    }
}

/// The policy that leaves it to an app.
fn managed() -> Value {
    json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    })
}

impl Cast {
    /// Somebody's server says that their repo in a space has changed, so many
    /// seconds from now.
    fn tell(&self, who: &Person, space: &str, from_now: i64, address: &str) -> Reply {
        let micros = (now() as i64 + from_now) * 1_000_000;
        let token = who.service_token(&format!("{}#atproto_pds", self.ann.did), UPDATE, json!({}));
        let body = json!({
            "space": space,
            "repo": who.did,
            "repoRev": Tid::from_parts(micros as u64, 1).unwrap().to_string(),
            "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
        });
        let headers =
            format!("Content-Type: application/json\r\nX-Forwarded-For: {address}\r\n{token}");
        self.home.ask("POST", UPDATE, &headers, &body.to_string())
    }

    /// Strangers send so many notices for each of these spaces, from one
    /// address. None is taken, whether it is that they may not, that the app
    /// is asked too often from there, or that they have sent enough.
    fn crowd(&self, spaces: &[String], each: usize) {
        let strangers: Vec<Person> = (0..2)
            .map(|n| Person::new(&format!("stranger{n}"), "crowd.test"))
            .collect();
        for stranger in &strangers {
            stranger.publish(&self.world);
        }
        let all: Vec<&String> = spaces
            .iter()
            .flat_map(|space| std::iter::repeat_n(space, each))
            .collect();
        let (all, strangers) = (&all, &strangers);
        std::thread::scope(|scope| {
            for part in 0..4 {
                scope.spawn(move || {
                    for n in (part..all.len()).step_by(4) {
                        let reply = self.tell(&strangers[n % 2], all[n], -5, "20.0.0.1");
                        assert_ne!(reply.status, 200, "{n}");
                    }
                });
            }
        });
    }
}

/// Holds an answer to a writer to be that they were heard.
#[track_caller]
fn heard(reply: &Reply) {
    let again = reply.header("retry-after").unwrap_or("none");
    let status = reply.status;
    assert_eq!(status, 200, "come back in {again} s: {}", reply.text());
}

#[test]
fn a_writer_an_app_let_in_is_heard_after_six_hundred_notices_of_a_stranger() {
    let cast = cast();
    let space = cast.ann.space("managed");
    cast.home.keep_space(&cast.ann, &space, &managed(), &[]);
    heard(&cast.tell(&cast.ben, &space, -60, "203.0.113.9"));
    cast.crowd(std::slice::from_ref(&space), 600);
    heard(&cast.tell(&cast.ben, &space, -1, "203.0.113.9"));
}

#[test]
fn a_writer_an_app_let_in_is_heard_after_strangers_spoke_of_spaces_that_never_were() {
    let cast = cast();
    let space = cast.ann.space("managed");
    cast.home.keep_space(&cast.ann, &space, &managed(), &[]);
    heard(&cast.tell(&cast.ben, &space, -60, "203.0.113.9"));
    let nowhere: Vec<String> = (0..5).map(|n| cast.ann.space(&format!("no{n}"))).collect();
    cast.crowd(&nowhere, 600);
    heard(&cast.tell(&cast.ben, &space, -1, "203.0.113.9"));
}

/// The first control.
#[test]
fn a_writer_an_app_let_in_is_heard_while_nobody_else_says_anything() {
    let cast = cast();
    let space = cast.ann.space("managed");
    cast.home.keep_space(&cast.ann, &space, &managed(), &[]);
    heard(&cast.tell(&cast.ben, &space, -60, "203.0.113.9"));
    heard(&cast.tell(&cast.ben, &space, -1, "203.0.113.9"));
}

/// The second.
#[test]
fn a_writer_on_the_list_is_heard_whatever_strangers_send() {
    let cast = cast();
    let space = cast.ann.space("members");
    let policy = by_members(false, false);
    let ben = [(&cast.ben, true, true)];
    cast.home.keep_space(&cast.ann, &space, &policy, &ben);
    heard(&cast.tell(&cast.ben, &space, -60, "203.0.113.9"));
    cast.crowd(std::slice::from_ref(&space), 600);
    heard(&cast.tell(&cast.ben, &space, -1, "203.0.113.9"));
}
