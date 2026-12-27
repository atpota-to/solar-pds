//! Third review, of the mend f8bb5f6. Whoever is known in a space is one asker
//! by their DID, wherever they ask from. So all that asks for one person has
//! one share between it: each of the apps they are signed in to, and their own
//! server when it brings word of what they wrote.
//!
//! With that mend an app which asked often kept the person's next app from being
//! let in, and had their own server told to wait with word of what they wrote.
//! Nothing had to be wrong for it either: of two apps that followed sixteen
//! spaces each, the second was not let in to all. So what one person has had is
//! counted for each network they are asked for from.
//!
//! What they have at one moment is still one person's, or two known people with
//! two apps each could have all there is. So one app whose own address hangs has
//! the next told to come again, until it has had its share.
//!
//! Each has a control: with the first app of somebody else, all is well.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use solarpds_repo::token::base64url;
use solarpds_server::Told;
use solarpds_syntax::Tid;
use space_support::oauth::{Reply, now, unique};
use space_support::syncer::Syncer;
use space_support::{Ill, Person, Server, World, alg, by_members, start, until};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// Where an app that manages spaces is asked, after its name.
const CHECK: &str = "xrpc/com.atproto.managedspace.checkAccess";
/// Where an address is asked whether it wants to be told.
const CONFIRM: &str = "xrpc/com.atproto.space.confirmRegistration";

/// The network of the first app, and that of the second and of the server that
/// Ben and Bea live on.
const FIRST: &str = "20.0.0.1";
const SECOND: &str = "203.0.113.9";

/// Says that something is over, also when a test fails before its end.
struct Ends<'a>(&'a AtomicBool);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Ann's server, and Ben and Bea, who live elsewhere.
fn cast() -> (Arc<World>, Server, Person, [Person; 2]) {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let people = ["ben", "bea"].map(|name| Person::new(name, "away.test"));
    for person in &people {
        person.publish(&world);
    }
    (world, home, ann, people)
}

/// Four spaces of Ann's that both may read.
fn rooms(home: &Server, ann: &Person, both: &[Person; 2]) -> [String; 4] {
    ["one", "two", "three", "four"].map(|name| {
        let space = ann.space(name);
        let members = [(&both[0], true, true), (&both[1], true, true)];
        home.keep_space(ann, &space, &by_members(false, false), &members);
        space
    })
}

/// A delegation token of `who` for a space, as their server gives an app one.
/// It is dated a little ahead, since the server under test has only just
/// started and takes none from before that.
fn sent(who: &Person, space: &str) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": who.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 302,
        "jti": unique(),
    });
    let header =
        json!({"typ": "atproto-space-delegation+jwt", "alg": alg(&who.key), "kid": "#atproto"});
    let text = format!(
        "{}.{}",
        base64url(header.to_string().as_bytes()),
        base64url(claims.to_string().as_bytes())
    );
    format!("{text}.{}", base64url(&who.key.sign(text.as_bytes())))
}

/// An app asks from its network to be let in for `who`, and to be told of
/// changes at `listener` if there is one.
fn authorize(
    home: &Server,
    from: &str,
    who: &Person,
    space: &str,
    listener: Option<&str>,
) -> Reply {
    let mut input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "delegationToken": sent(who, space),
    });
    if let Some(host) = listener {
        input["notify"] = json!({"endpoint": format!("https://{host}"), "token": "a secret"});
    }
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {from}\r\n");
    let method = "com.atproto.space.authorizeSpaceSync";
    home.ask("POST", method, &headers, &input.to_string())
}

/// The server that `who` lives on brings word that they wrote.
fn tell(home: &Server, who: &Person, space: &str) -> Reply {
    const METHOD: &str = "com.atproto.space.notifyRepoUpdate";
    static CLOCK: AtomicUsize = AtomicUsize::new(1);
    let authority = space.split('/').nth(1).unwrap();
    let token = who.service_token(authority, METHOD, json!({}));
    let micros = now() * 1_000_000 + CLOCK.fetch_add(1, Ordering::SeqCst) as u64;
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": Tid::from_parts(micros, 1).unwrap().to_string(),
        "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
    });
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {SECOND}\r\n{token}");
    home.ask("POST", METHOD, &headers, &body.to_string())
}

/// An address that says it wants to be told.
fn willing(world: &World, host: &str) {
    world.does(&format!("https://{host}/{CONFIRM}"), |asked| Told {
        status: 200,
        retry_after: None,
        body: json!({"challenge": asked.json["challenge"]})
            .to_string()
            .into_bytes(),
    });
}

/// What an answer says, in short.
fn short(reply: &Reply) -> String {
    match reply.status {
        200 => "200".into(),
        status => format!("{status} {}", reply.json()["message"].as_str().unwrap()),
    }
}

/// An app of `of` asks to be let in from a few connections, and gives an address
/// of its own that never answers. How the next app of Ben's, whose address
/// answers at once, is let in to four spaces meanwhile.
fn beside_an_address_that_hangs(of: usize) -> Vec<String> {
    let (world, home, ann, both) = cast();
    let rooms = rooms(&home, &ann, &both);
    world.make("first.test", Ill::Slow(Duration::from_secs(12)));
    willing(&world, "second.test");
    // Both are looked up before, so that nobody waits for that.
    for who in &both {
        assert_eq!(authorize(&home, SECOND, who, &rooms[0], None).status, 200);
    }
    let over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let _over = Ends(&over);
        for _ in 0..3 {
            let (home, over, room, who) = (&home, &over, &rooms[0], &both[of]);
            scope.spawn(move || {
                while !over.load(Ordering::SeqCst) {
                    let reply = authorize(home, FIRST, who, room, Some("first.test"));
                    assert_ne!(reply.status, 200);
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
        }
        until("the address is not asked", || {
            world.count_asked("https://first.test/") > 0
        });
        std::thread::sleep(Duration::from_millis(500));
        let answers = rooms.each_ref().map(|room| {
            std::thread::sleep(Duration::from_millis(500));
            short(&authorize(
                &home,
                SECOND,
                &both[0],
                room,
                Some("second.test"),
            ))
        });
        answers.to_vec()
    })
}

/// It is told to come again, and not that it was refused, nor that too much was
/// asked for it. How long that can last is held beside the turns themselves, in
/// `outside_space_tests.rs`.
#[test]
fn an_app_whose_address_hangs_has_the_next_of_the_same_person_come_again() {
    for answer in beside_an_address_that_hangs(0) {
        let again = "503 too much is being asked of other servers: try again soon";
        assert!(answer == "200" || answer == again, "{answer}");
    }
}

/// The control: it is somebody else's app.
#[test]
fn an_app_whose_address_hangs_holds_up_nobody_else() {
    assert_eq!(beside_an_address_that_hangs(1), ["200"; 4]);
}

/// An app of `of` asks thirty times within five minutes to be told at an address
/// which says no at once. How Ben's next app is let in then.
fn beside_an_app_that_asks_often(of: usize) -> String {
    let (world, home, ann, both) = cast();
    let rooms = rooms(&home, &ann, &both);
    world.make("first.test", Ill::Says(500, None));
    willing(&world, "second.test");
    for n in 0..30 {
        let reply = authorize(&home, FIRST, &both[of], &rooms[0], Some("first.test"));
        assert_eq!(reply.error().1, "RegistrationNotConfirmed", "{n}");
    }
    let next = Some("second.test");
    short(&authorize(&home, SECOND, &both[0], &rooms[1], next))
}

#[test]
fn an_app_that_asks_often_uses_up_nothing_of_the_next_app_of_the_same_person() {
    assert_eq!(beside_an_app_that_asks_often(0), "200");
}

/// The control.
#[test]
fn an_app_that_asks_often_uses_up_nothing_of_anybody_else() {
    assert_eq!(beside_an_app_that_asks_often(1), "200");
}

/// Two apps that are both well each follow the same sixteen spaces, and ask one
/// after the other to be let in to each and told of it: the first for `of`, the
/// second for Ben. In to how many each is let.
fn two_that_are_well(of: usize) -> [usize; 2] {
    let (world, home, ann, both) = cast();
    let rooms: Vec<String> = (0..16)
        .map(|n| {
            let space = ann.space(&format!("room{n}"));
            let members = [(&both[0], true, true), (&both[1], true, true)];
            home.keep_space(&ann, &space, &by_members(false, false), &members);
            space
        })
        .collect();
    willing(&world, "first.test");
    willing(&world, "second.test");
    let all = |from, who, listener| {
        let one = |room: &&String| authorize(&home, from, who, room, Some(listener)).status == 200;
        rooms.iter().filter(one).count()
    };
    [
        all(FIRST, &both[of], "first.test"),
        all(SECOND, &both[0], "second.test"),
    ]
}

#[test]
fn two_apps_of_one_person_that_are_well_are_let_in_to_sixteen_spaces_each() {
    assert_eq!(two_that_are_well(0), [16, 16]);
}

/// The control.
#[test]
fn an_app_of_each_of_two_people_is_let_in_to_sixteen_spaces() {
    assert_eq!(two_that_are_well(1), [16, 16]);
}

/// Ben and Bea write in a space that an app manages. It cannot be reached for a
/// while, and an app of `of` tries again and again to be let in. Then it is well
/// again, and Ben's own server brings word of what he wrote.
fn word_after_an_app_that_tried_again(of: usize) -> String {
    let (world, home, ann, both) = cast();
    let document = json!({
        "id": "did:web:manager.test",
        "service": [{
            "id": "#access",
            "type": "SpaceManager",
            "serviceEndpoint": "https://manager.test",
        }],
    });
    let at = "https://manager.test/.well-known/did.json";
    world.put(at, document.to_string());
    world.does(&format!("https://manager.test/{CHECK}"), |_| Told {
        status: 200,
        retry_after: None,
        body: br#"{"read":true,"write":true}"#.to_vec(),
    });
    let space = ann.space("managed");
    let policy: Value = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    home.keep_space(&ann, &space, &policy, &[]);
    for who in &both {
        assert_eq!(tell(&home, who, &space).status, 200);
    }
    world.make("manager.test", Ill::Down);
    for n in 0..300 {
        let reply = authorize(&home, FIRST, &both[of], &space, None);
        assert!(matches!(reply.status, 429 | 502), "{n}: {}", reply.text());
    }
    world.heal("manager.test");
    short(&tell(&home, &both[0], &space))
}

#[test]
fn an_app_that_tries_again_and_again_does_not_keep_word_of_what_its_person_writes_out() {
    assert_eq!(word_after_an_app_that_tried_again(0), "200");
}

/// The control.
#[test]
fn an_app_that_tries_again_and_again_does_not_keep_word_of_anybody_else_out() {
    assert_eq!(word_after_an_app_that_tried_again(1), "200");
}
