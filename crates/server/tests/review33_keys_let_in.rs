//! Third review, of the mend for crowd-5, asked over real connections: somebody
//! known in a space took over the registration of an app that they renewed from
//! somebody who is not. Here is what that person was answered afterwards.
//!
//! They may have four, and those they had taken over counted for as long as
//! anybody else went on with the app. And taking one over had to be written
//! down, where a renewal had not: while the disk took nothing, a stranger was
//! let in and whoever is on the list was not. So nothing that is live is taken
//! over any more, and nobody is answered worse for having looked.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_server::Told;
use space_support::oauth::{Reply, now, sign, unique};
use space_support::syncer::Syncer;
use space_support::{Person, Server, World, alg, by_members, start};
use std::sync::Arc;

/// Ann, who keeps a space that anybody may read, on a server of her own; Ben,
/// who is on its list, and Cat and Dan, who are strangers, on another.
struct Cast {
    world: Arc<World>,
    server: Server,
    ben: Person,
    cat: Person,
    dan: Person,
    space: String,
}

fn cast() -> Cast {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let [ben, cat, dan] = ["ben", "cat", "dan"].map(|name| Person::new(name, "away.test"));
    for person in [&ben, &cat, &dan] {
        person.publish(&world);
    }
    let server = start(&world, "home.test", &[&ann]);
    let space = ann.space("open");
    server.keep_space(
        &ann,
        &space,
        &by_members(true, false),
        &[(&ben, true, true)],
    );
    Cast {
        world,
        server,
        ben,
        cat,
        dan,
        space,
    }
}

impl Cast {
    /// An app asks to be let in for somebody and to be told of changes. It has
    /// one address and one secret for the space, whomever it asks for.
    fn opens(&self, who: &Person, app: usize) -> Reply {
        let host = format!("app{app}.test");
        let at = format!("https://{host}/xrpc/com.atproto.space.confirmRegistration");
        self.world.does(&at, |asked| Told {
            status: 200,
            retry_after: None,
            body: json!({"challenge": asked.json["challenge"]})
                .to_string()
                .into_bytes(),
        });
        // Made in two seconds' time, since one from the second a server started
        // in may have been used before.
        let claims = json!({
            "iss": who.did,
            "sub": self.space,
            "aud": format!("{}#atproto_pds", self.space.split('/').nth(1).unwrap()),
            "iat": now() + 2,
            "exp": now() + 62,
            "jti": unique(),
        });
        let header = json!({
            "typ": "atproto-space-delegation+jwt",
            "alg": alg(&who.key),
            "kid": "#atproto",
        });
        let input = json!({
            "space": self.space,
            "credentialKey": Syncer::new(7).credential_key(),
            "delegationToken": sign(&who.key, &header, &claims),
            "notify": {"endpoint": format!("https://{host}"), "token": format!("of app {app}")},
        });
        let headers = "Content-Type: application/json\r\nX-Forwarded-For: 203.0.113.9\r\n";
        let method = "com.atproto.space.authorizeSpaceSync";
        self.server.ask("POST", method, headers, &input.to_string())
    }
}

/// Cat has the space open in four apps. Ben has looked at it in each of them,
/// or not, and comes with a fifth.
fn ben_with_a_fifth(has_looked: bool) -> Reply {
    let cast = cast();
    for app in 0..4 {
        let reply = cast.opens(&cast.cat, app);
        assert_eq!(reply.status, 200, "{}", reply.text());
        if has_looked {
            let reply = cast.opens(&cast.ben, app);
            assert_eq!(reply.status, 200, "{}", reply.text());
        }
    }
    // Cat goes on with them, and Ben does not.
    for app in 0..4 {
        let reply = cast.opens(&cast.cat, app);
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    cast.opens(&cast.ben, 5)
}

#[test]
fn a_member_who_has_looked_at_a_space_in_four_apps_of_others_is_let_in_with_a_fifth() {
    let reply = ben_with_a_fifth(true);
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// The control.
#[test]
fn a_member_who_has_looked_at_it_in_none_is_let_in_with_a_fifth() {
    let reply = ben_with_a_fifth(false);
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// Cat has the space open in four apps, and Dan in a fifth. Ben has looked at it
/// in Cat's. The first of them lapses, as it does ten minutes after it was last
/// asked with, and Ben looks at Dan's. Then Cat opens the first again.
#[test]
fn an_app_is_let_in_for_a_stranger_however_many_a_member_has_taken_over() {
    let cast = cast();
    for app in 0..4 {
        for who in [&cast.cat, &cast.ben] {
            assert_eq!(cast.opens(who, app).status, 200);
        }
    }
    assert_eq!(cast.opens(&cast.dan, 4).status, 200);
    let db = rusqlite::Connection::open(&cast.server.path).unwrap();
    let lapses = "UPDATE space_listener SET expires = 1 WHERE endpoint = 'https://app0.test'";
    assert_eq!(db.execute(lapses, []).unwrap(), 1);
    let ben = cast.opens(&cast.ben, 4);
    assert_eq!(ben.status, 200, "{}", ben.text());
    let cat = cast.opens(&cast.cat, 0);
    assert_eq!(cat.status, 200, "{}", cat.text());
}

/// An app of Cat's is told of changes, and the disk takes nothing any more. It
/// asks again for Cat, and then for Ben.
#[test]
fn a_member_is_let_in_as_a_stranger_is_while_the_disk_is_full() {
    let cast = cast();
    assert_eq!(cast.opens(&cast.cat, 1).status, 200);
    let db = rusqlite::Connection::open(&cast.server.path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE UPDATE ON space_listener
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;",
    )
    .unwrap();
    let cat = cast.opens(&cast.cat, 1);
    assert_eq!(cat.status, 200, "{}", cat.text());
    let ben = cast.opens(&cast.ben, 1);
    assert_eq!(ben.status, 200, "{}", ben.text());
}
