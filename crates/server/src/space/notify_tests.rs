//! What other servers say here, over real connections: what is taken, what is
//! refused and in which words, and what a stranger can find out by it. Who
//! somebody is, and in which order that is looked at, is held by the tests of
//! `caller`.

use super::super::caller::tests::{Here, start};
use crate::oauth::{Told, hold};
use crate::oauth_support::{Reply, now};
use crate::space_support::syncer::Syncer;
use crate::space_support::{Ill, Person, World, by_members, until};
use serde_json::{Value as Json, json};
use solarpds_repo::Curve;
use solarpds_space::Policy;
use solarpds_store::space::{Hosted, Listener};
use solarpds_store::{PowerState, Store};
use solarpds_syntax::{SpaceRef, Tid};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Word that a repo has changed.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";
/// Word that credentials were taken back.
const REVOKED: &str = "com.atproto.space.notifyCredentialsRevoked";
/// A digest, as JSON has one.
const DATA: &str = "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk";
/// Where the app is asked that manages a space.
const CHECK: &str = "https://manager.test/xrpc/com.atproto.managedspace.checkAccess";

/// Ann, who keeps spaces, on a server of her own, and two others elsewhere.
struct Cast {
    /// The internet.
    world: Arc<World>,
    /// Ann's server.
    home: Here,
    /// Who keeps the spaces.
    ann: Person,
    /// Who may write where there is a list.
    ben: Person,
    /// Who is nobody to Ann.
    cat: Person,
}

/// Starts it all.
fn cast() -> Cast {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let (ben, cat) = (
        Person::new("ben", "away.test"),
        Person::new("cat", "away.test"),
    );
    ben.publish(&world);
    cat.publish(&world);
    Cast {
        world,
        home,
        ann,
        ben,
        cat,
    }
}

/// The revision a repo would have so many seconds from now.
fn rev(from_now: i64) -> Tid {
    let micros = (now() as i64 + from_now) * 1_000_000;
    Tid::from_parts(micros as u64, 1).unwrap()
}

/// The policy that leaves it to an app.
fn managed() -> Json {
    json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    })
}

impl Cast {
    /// A space of Ann's under a policy, with Ben on its list if it has one.
    fn space(&self, skey: &str, policy: &Json) -> String {
        let space = self.ann.space(skey);
        let members: &[_] = match policy["$type"].as_str() {
            Some("com.atproto.memberspace.policy") => &[(&self.ben, false, true)],
            _ => &[],
        };
        let server = &self.home.server;
        server.keep_space(&self.ann, &space, policy, members);
        space
    }

    /// Publishes where the app is, and has it say this.
    fn manager_says(&self, says: impl Fn() -> Told + Send + Sync + 'static) {
        let document = json!({
            "id": "did:web:manager.test",
            "service": [{
                "id": "#access",
                "type": "SpaceManager",
                "serviceEndpoint": "https://manager.test",
            }],
        });
        let at = "https://manager.test/.well-known/did.json";
        self.world.put(at, document.to_string());
        self.world.does(CHECK, move |_| says());
    }

    /// Sends a body to a method with an `Authorization` line.
    fn send(&self, method: &str, authorization: &str, body: &str) -> Reply {
        let headers = format!("Content-Type: application/json\r\n{authorization}");
        self.home.server.ask("POST", method, &headers, body)
    }

    /// Someone's server says that their repo in a space is at a revision.
    fn tell(&self, who: &Person, space: &str, rev: Tid) -> Reply {
        let aud = format!("{}#atproto_pds", self.ann.did);
        let token = who.service_token(&aud, UPDATE, json!({}));
        let body = word(space, &who.did, rev);
        self.send(UPDATE, &token, &body.to_string())
    }

    /// Someone's server says that credentials for a space are no good any
    /// more.
    fn take_back(&self, who: &Person, space: &str, jtis: &[&str]) -> Reply {
        let token = who.service_token(&self.ann.did, REVOKED, json!({}));
        let body = json!({"space": space, "credentials": jtis});
        self.send(REVOKED, &token, &body.to_string())
    }

    /// A space as the store has it.
    fn hosted(&self, space: &str) -> Hosted {
        let store = self.home.server.store();
        let space = SpaceRef::new(space).unwrap();
        store.hosted_space(space).unwrap().unwrap()
    }

    /// Who writes in a space, with where they are.
    fn writers(&self, space: &str) -> Vec<(String, String)> {
        let mut all = Vec::new();
        self.home
            .server
            .store()
            .space_writers(&self.hosted(space), None, &mut |writer| {
                all.push((writer.did, writer.repo_rev.to_string()));
                true
            })
            .unwrap();
        all
    }
}

/// The body of a notice.
fn word(space: &str, did: &str, rev: Tid) -> Json {
    json!({
        "space": space,
        "repo": did,
        "repoRev": rev.to_string(),
        "data": {"$bytes": DATA},
    })
}

/// An answer.
fn says(status: u16, body: impl ToString) -> Told {
    Told {
        status,
        retry_after: None,
        body: body.to_string().into_bytes(),
    }
}

/// The app's answer.
fn may(write: bool) -> Told {
    says(200, json!({"read": true, "write": write}))
}

/// Everything in an answer that whoever gets it can go by.
fn whole(reply: &Reply) -> (u16, Vec<(String, String)>, String) {
    let mut headers = reply.headers.clone();
    headers.retain(|(name, _)| name != "date");
    (reply.status, headers, reply.text())
}

#[test]
fn a_writer_who_may_write_is_taken_and_word_that_is_known_changes_nothing() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let first = rev(-10);
    let taken = cast.tell(&cast.ben, &space, first);
    assert_eq!((taken.status, taken.text().as_str()), (200, ""));
    assert_eq!(
        cast.writers(&space),
        [(cast.ben.did.clone(), first.to_string())]
    );
    let at = cast.hosted(&space).rev;
    // The same once more, and what was said before it and came late.
    for known in [first, rev(-20)] {
        let again = cast.tell(&cast.ben, &space, known);
        assert_eq!((again.status, again.text().as_str()), (200, ""));
        assert_eq!(cast.hosted(&space).rev, at);
    }
    let newer = rev(0);
    assert_eq!(cast.tell(&cast.ben, &space, newer).status, 200);
    assert_eq!(
        cast.writers(&space),
        [(cast.ben.did.clone(), newer.to_string())]
    );
    // Where anybody may write a stranger is taken too.
    let open = cast.space("open", &by_members(false, true));
    assert_eq!(cast.tell(&cast.cat, &open, newer).status, 200);
    assert_eq!(cast.writers(&open).len(), 1);
}

#[test]
fn whoever_listens_hears_of_what_was_taken_and_of_nothing_else() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let reader = "https://reader.test/xrpc/com.atproto.space.notifySpaceUpdate";
    cast.world.put(reader, "");
    let listener = Listener {
        endpoint: "https://reader.test",
        token: "secret",
        who: "did:web:reader.test",
        expires_micros: (now() + 3600) * 1_000_000,
    };
    let store = cast.home.server.store();
    store
        .space_listen(&cast.hosted(&space), listener, now() * 1_000_000)
        .unwrap();
    let first = rev(-10);
    for (who, rev) in [
        (&cast.cat, first),
        (&cast.ben, rev(600)),
        (&cast.ben, first),
        (&cast.ben, first),
    ] {
        cast.tell(who, &space, rev);
    }
    let heard = cast.world.first_asked(reader);
    assert_eq!(heard.json["update"]["repo"], cast.ben.did);
    assert_eq!(heard.json["update"]["repoRev"], first.to_string());
    assert_eq!(heard.json["update"]["data"]["$bytes"], DATA);
    cast.home.memory.skip_ms(5000);
    let last = rev(-5);
    cast.tell(&cast.ben, &space, last);
    let heard = cast.world.first_asked(reader);
    assert_eq!(heard.json["update"]["repoRev"], last.to_string());
}

#[test]
fn whoever_has_no_token_is_told_that_before_what_their_body_lacks() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let aud = format!("{}#atproto_pds", cast.ann.did);
    let good = word(&space, &cast.ben.did, rev(0));
    let but = |name: &str, value: Json| {
        let mut body = good.clone();
        body[name] = value;
        body.to_string()
    };
    let wrong = [
        String::new(),
        "{".into(),
        "[]".into(),
        "null".into(),
        "{}".into(),
        but("space", Json::Null),
        but("space", "at://did:web:a.test/b".into()),
        but("space", format!("at://{}/space/a", cast.ann.did).into()),
        but("repo", Json::Null),
        but("repo", "ben.away.test".into()),
        but("repoRev", Json::Null),
        but("repoRev", "abc".into()),
        but("repoRev", 5.into()),
        but("data", Json::Null),
        but("data", DATA.into()),
        but("data", json!({"$bytes": "AAEC"})),
        but("data", json!({"$bytes": "???"})),
        but("data", json!({"$bytes": format!("{DATA}CQkJ")})),
    ];
    for body in &wrong {
        let nobody = cast.send(UPDATE, "", body);
        let want = (401, "MissingJwt".to_owned());
        assert_eq!(nobody.error(), want, "{body}: {}", nobody.text());
        assert_eq!(nobody.json()["message"], "missing jwt", "{body}");
        let late = json!({"iat": now() - 200, "exp": now() - 100});
        let late = cast.ben.service_token(&aud, UPDATE, late);
        let late = cast.send(UPDATE, &late, body);
        assert_eq!(late.error(), (401, "JwtExpired".into()), "{body}");
        let token = cast.ben.service_token(&aud, UPDATE, json!({}));
        let somebody = cast.send(UPDATE, &token, body);
        let want = (400, "InvalidRequest".to_owned());
        assert_eq!(somebody.error(), want, "{body}: {}", somebody.text());
    }
    // What is long is taken apart one at a time, and a body of that kind with
    // a token of that kind is no exception.
    let long = json!({"more": "x".repeat(3000)});
    let token = cast.ben.service_token(&aud, UPDATE, long);
    let body = format!("{{{}", " ".repeat(3000));
    let somebody = cast.send(UPDATE, &token, &body);
    assert_eq!(somebody.error(), (400, "InvalidRequest".into()));
    // Nor is there anything to tell of another kind of body before that.
    let plain = |authorization: &str| {
        let headers = format!("Content-Type: text/plain\r\n{authorization}");
        let server = &cast.home.server;
        server.ask("POST", UPDATE, &headers, "{}").error()
    };
    assert_eq!(plain(""), (401, "MissingJwt".into()));
    let token = cast.ben.service_token(&aud, UPDATE, json!({}));
    assert_eq!(plain(&token), (400, "InvalidRequest".into()));
    // Nobody is asked anything over any of these.
    assert_eq!(cast.world.asked().len(), 0);
    // It is good without them.
    let token = cast.ben.service_token(&aud, UPDATE, json!({}));
    let taken = cast.send(UPDATE, &token, &good.to_string());
    assert_eq!(taken.status, 200, "{}", taken.text());
    // One that is far too large is not read to its end.
    let large = but("more", "x".repeat(200_000).into());
    let token = cast.ben.service_token(&aud, UPDATE, json!({}));
    assert_eq!(cast.send(UPDATE, &token, &large).status, 413);
}

#[test]
fn a_space_that_is_not_for_them_is_to_a_stranger_as_one_that_is_not_here() {
    let cast = cast();
    let refused = |who: &Person, space: &str| {
        cast.world.asked();
        let answer = whole(&cast.tell(who, space, rev(0)));
        let asked: Vec<String> = cast.world.asked().into_iter().map(|a| a.at).collect();
        (answer, asked)
    };
    // They are known here from now on.
    cast.tell(&cast.cat, &cast.ann.space("nothing"), rev(0));
    let none = refused(&cast.cat, &cast.ann.space("nothing"));
    assert_eq!((none.0.0, none.1.len()), (400, 0), "{none:?}");
    let body: Json = serde_json::from_str(&none.0.2).unwrap();
    assert_eq!(
        body,
        json!({"error": "SpaceNotFound", "message": "Space not found"})
    );
    let deleted = cast.space("deleted", &by_members(true, true));
    let store = cast.home.server.store();
    store
        .space_delete(&cast.hosted(&deleted), now() * 1_000_000)
        .unwrap();
    let listed = cast.space("listed", &by_members(true, false));
    let db = rusqlite::Connection::open(&cast.home.server.path).unwrap();
    db.execute(
        "INSERT INTO space_member (space, did, read, write)
         VALUES ((SELECT id FROM space WHERE uri = ?1), ?2, 1, 0)",
        (&listed, &cast.cat.did),
    )
    .unwrap();
    let others = [
        ("deleted", deleted),
        (
            "personal",
            cast.space(
                "personal",
                &json!({"$type": "com.atproto.personalspace.policy"}),
            ),
        ),
        ("members", cast.space("members", &by_members(true, false))),
        ("listed to read", listed),
    ];
    for (what, space) in &others {
        assert_eq!(refused(&cast.cat, space), none, "{what}");
    }
    // An app is asked, and says no.
    let managed = cast.space("managed", &managed());
    cast.manager_says(|| may(false));
    let (answer, asked) = refused(&cast.cat, &managed);
    assert_eq!(answer, none.0);
    assert_eq!(asked.iter().filter(|at| at.starts_with(CHECK)).count(), 1);
    // Nobody writes in any of them.
    for (what, space) in &others[1..] {
        assert_eq!(cast.writers(space), [], "{what}");
    }
    // While Ann is away it is another answer, and the same for all of them.
    cast.home.server.deactivate(&cast.ann);
    let away = refused(&cast.cat, &cast.ann.space("nothing"));
    assert_eq!((away.0.0, away.1.len()), (503, 0), "{away:?}");
    for (what, space) in &others {
        assert_eq!(refused(&cast.cat, space).0, away.0, "{what}");
    }
    assert_eq!(refused(&cast.cat, &managed), away, "nor is an app asked");
}

#[test]
fn a_revision_that_is_too_far_ahead_is_refused_and_one_that_is_nearly_so_is_not() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let ahead = cast.tell(&cast.ben, &space, rev(360));
    assert_eq!(ahead.error(), (400, "FutureRev".into()), "{}", ahead.text());
    assert_eq!(ahead.json()["message"], "Repo revision is in the future");
    assert_eq!(cast.writers(&space), []);
    assert_eq!(cast.tell(&cast.ben, &space, rev(240)).status, 200);
}

#[test]
fn an_app_that_gives_no_answer_has_not_said_no() {
    let cast = cast();
    let space = cast.space("managed", &managed());
    let status = Arc::new(AtomicUsize::new(0));
    let own = status.clone();
    cast.manager_says(move || match own.load(Ordering::SeqCst) {
        1 => says(200, "maybe"),
        2 => says(200, json!({"read": true})),
        status => says(u16::try_from(status).unwrap(), ""),
    });
    for says in [1, 2, 302, 400, 401, 403, 404, 429, 500, 503, 530] {
        status.store(says, Ordering::SeqCst);
        let reply = cast.tell(&cast.ben, &space, rev(0));
        // Never one that the server that sends it takes for the last word.
        assert!(
            matches!(reply.status, 503 | 429),
            "{says}: {}",
            reply.text()
        );
        let after = reply.header("retry-after").unwrap_or_default();
        assert!(after.parse::<u64>().unwrap() > 0, "{says}: {after}");
        assert_ne!(reply.error().1, "SpaceNotFound", "{says}");
    }
    cast.world.make("manager.test", Ill::Down);
    assert_eq!(cast.tell(&cast.ben, &space, rev(0)).status, 503);
    cast.world.heal("manager.test");
    assert_eq!(cast.writers(&space), []);
    cast.manager_says(|| may(true));
    let last = rev(0);
    let taken = cast.tell(&cast.ben, &space, last);
    assert_eq!(taken.status, 200, "{}", taken.text());
    assert_eq!(
        cast.writers(&space),
        [(cast.ben.did.clone(), last.to_string())]
    );
    // Whoever is in already is asked about all the same.
    cast.manager_says(|| may(false));
    assert_eq!(cast.tell(&cast.ben, &space, rev(1)).status, 400);
}

#[test]
fn who_may_write_is_judged_by_the_policy_there_is_and_not_by_one_that_was() {
    let cast = cast();
    let space = cast.space("managed", &managed());
    let changes = |policy: Policy| {
        let (path, uri) = (cast.home.server.path.clone(), space.clone());
        move || {
            let store = Store::open(&path).unwrap();
            let hosted = store.hosted_space(SpaceRef::new(&uri).unwrap());
            let hosted = hosted.unwrap().unwrap();
            store
                .space_update(&hosted, &policy, now() * 1_000_000)
                .unwrap();
            may(true)
        }
    };
    // The space is Ann's alone by the time the app says yes.
    cast.manager_says(changes(Policy::Personal));
    let refused = cast.tell(&cast.ben, &space, rev(0));
    assert_eq!(refused.error(), (400, "SpaceNotFound".into()));
    assert_eq!(cast.writers(&space), []);
    // It is another app's: that one is asked too.
    let other = Policy::Managed {
        app: "did:web:manager.test#other".into(),
        publish_policy: false,
    };
    let to_managed = changes(Policy::Managed {
        app: "did:web:manager.test#access".into(),
        publish_policy: false,
    });
    to_managed();
    cast.world.asked();
    cast.manager_says(changes(other));
    let reply = cast.tell(&cast.ben, &space, rev(0));
    assert_eq!(reply.status, 503, "that one is nowhere: {}", reply.text());
    assert_eq!(cast.writers(&space), []);
    // One that never stops changing ends as something to say again later.
    let turns = Arc::new(AtomicUsize::new(0));
    let own = turns.clone();
    to_managed();
    let [a, b] = [true, false].map(|publish_policy| {
        changes(Policy::Managed {
            app: "did:web:manager.test#access".into(),
            publish_policy,
        })
    });
    cast.manager_says(move || {
        if own.fetch_add(1, Ordering::SeqCst).is_multiple_of(2) {
            a()
        } else {
            b()
        }
    });
    let reply = cast.tell(&cast.ben, &space, rev(0));
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert_eq!(turns.load(Ordering::SeqCst), 3);
    // Ann is there by now, whose policy is published in it.
    let writers = cast.writers(&space);
    assert!(writers.iter().all(|(did, _)| *did == cast.ann.did));
}

/// The command that turns an account off is another program, and may do so
/// while an app is asked. The space may be sent on its way by then.
#[test]
fn word_is_not_taken_for_somebody_who_left_while_the_app_was_asked() {
    let cast = cast();
    let space = cast.space("managed", &managed());
    let (path, did) = (cast.home.server.path.clone(), cast.ann.did.clone());
    cast.manager_says(move || {
        let store = Store::open(&path).unwrap();
        store.deactivate(&did, now() * 1_000_000).unwrap();
        may(true)
    });
    let reply = cast.tell(&cast.ben, &space, rev(0));
    assert_eq!(reply.error(), (503, "ServiceUnavailable".into()));
    assert_eq!(reply.header("retry-after"), Some("60"));
    assert_eq!(cast.writers(&space), []);
}

#[test]
fn whoever_says_too_much_is_told_when_there_is_room_again() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let open = cast.space("open", &by_members(false, true));
    let memory = &cast.home.memory;
    let count = |who: &Person, stranger_in: Option<&str>, times: usize| {
        for _ in 0..times {
            hold(&memory.spaces.writes).count(&who.did, stranger_in, memory.now_ms());
        }
    };
    let waits = |reply: &Reply, near: u64| {
        assert_eq!(reply.error(), (429, "RateLimitExceeded".into()));
        let after: u64 = reply.header("retry-after").unwrap().parse().unwrap();
        assert!((near - 30..=near).contains(&after), "{after}");
    };
    // An hour's worth but one, and 40 minutes of the hour are over.
    count(&cast.ben, None, 1499);
    memory.skip_ms(40 * 60 * 1000);
    assert_eq!(cast.tell(&cast.ben, &space, rev(-9)).status, 200);
    let over = cast.tell(&cast.ben, &space, rev(-8));
    waits(&over, 20 * 60);
    memory.skip_ms(20 * 60 * 1000);
    assert_eq!(cast.tell(&cast.ben, &space, rev(-7)).status, 200);
    // Strangers in one space, whether that is here or not.
    for (at, space) in [&open, &cast.ann.space("nothing")].into_iter().enumerate() {
        for n in 0..600 {
            let who = Person::new(&format!("{at}-{}", n % 6), "crowd.test");
            count(&who, Some(space), 1);
        }
        memory.skip_ms(10 * 60 * 1000);
        waits(&cast.tell(&cast.cat, space, rev(0)), 50 * 60);
    }
    // Those on a list come in all the same.
    assert_eq!(cast.tell(&cast.ben, &space, rev(-6)).status, 200);
    // Over the day it is an hour at a time, which is as long as anyone is
    // remembered here.
    count(&cast.ben, None, 10_000);
    memory.skip_ms(61 * 60 * 1000);
    waits(&cast.tell(&cast.ben, &space, rev(-5)), 3600);
}

#[test]
fn of_a_crowd_of_forged_and_of_true_notices_the_true_ones_are_taken() {
    let cast = cast();
    let space = cast.space("open", &by_members(false, true));
    let forger = cast.ben.with_key(Curve::K256, 9);
    let first = rev(-1000).timestamp_micros();
    // He is known before they come.
    let known = Tid::from_parts(first - 1, 0).unwrap();
    assert_eq!(cast.tell(&cast.ben, &space, known).status, 200);
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let (cast, space, forger) = (&cast, &space, &forger);
            scope.spawn(move || {
                for n in 0..40 {
                    let at = Tid::from_parts(first + n * 8 + thread, 0).unwrap();
                    let forged = cast.tell(forger, space, rev(200));
                    assert!(
                        matches!(forged.status, 401 | 503),
                        "{}: {}",
                        forged.status,
                        forged.text()
                    );
                    let reply = cast.tell(&cast.ben, space, at);
                    assert_eq!(reply.status, 200, "{}", reply.text());
                }
            });
        }
    });
    // The newest of the true ones is where he is.
    let last = Tid::from_parts(first + 39 * 8 + 7, 0).unwrap();
    assert_eq!(
        cast.writers(&space),
        [(cast.ben.did.clone(), last.to_string())]
    );
    // His document was read once, and once more for all the signatures that
    // were not his.
    assert_eq!(cast.world.count_asked(&cast.ben.at()), 2);
    // None of the forged ones was held against him: 321 were true.
    let memory = &cast.home.memory;
    let mut counts = hold(&memory.spaces.writes);
    for _ in 0..1500 - 321 - 1 {
        counts.count(&cast.ben.did, None, memory.now_ms());
    }
    assert!(!counts.is_over(&cast.ben.did, memory.now_ms()));
    counts.count(&cast.ben.did, None, memory.now_ms());
    assert!(counts.is_over(&cast.ben.did, memory.now_ms()));
}

#[test]
fn a_notice_that_comes_while_writes_are_closed_is_to_come_again() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let store = cast.home.server.store();
    let at = now() * 1_000_000;
    store.set_power(PowerState::Asleep, Some(600), at).unwrap();
    let reply = cast.tell(&cast.ben, &space, rev(0));
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert!(reply.header("retry-after").is_some());
    // Nobody is looked up for it either.
    assert_eq!(cast.world.asked().len(), 0);
    store.set_power(PowerState::Awake, None, at).unwrap();
    assert_eq!(cast.tell(&cast.ben, &space, rev(0)).status, 200);
}

/// A credential that Ben gave for a space of his, called `jti`, and whether it
/// opens Ann's repo there.
fn opens(cast: &Cast, space: &str, jti: &str) -> bool {
    let mut syncer = Syncer::new(1);
    syncer.forge(&cast.ben, space, json!({"jti": jti}));
    let reply = cast.home.show(&syncer, space, &cast.ann);
    if reply.status == 200 {
        return true;
    }
    assert_eq!(reply.error(), (401, "CredentialRevoked".into()));
    false
}

/// A space of Ben's in which Ann has written.
fn bens(cast: &Cast) -> String {
    let space = cast.ben.space("his");
    let note = json!({"$type": "com.example.note"});
    cast.home
        .server
        .write(&cast.ann, &space, "com.example.note/a", &note);
    // His server is told of that, and is not there.
    cast.world.first_asked("https://away.test/");
    space
}

#[test]
fn a_credential_that_is_taken_back_opens_nothing_from_then_on() {
    let cast = cast();
    let space = bens(&cast);
    assert!(opens(&cast, &space, "a") && opens(&cast, &space, "b"));
    let hundred: Vec<String> = (0..100).map(|n| format!("n{n}")).collect();
    let hundred: Vec<&str> = hundred.iter().map(String::as_str).collect();
    for jtis in [
        &["a"][..],
        &["a"],
        &["never seen", "a"],
        &["c", "c"],
        &hundred,
    ] {
        let reply = cast.take_back(&cast.ben, &space, jtis);
        assert_eq!((reply.status, reply.text().as_str()), (200, ""));
    }
    for (jti, open) in [("a", false), ("b", true), ("c", false), ("n99", false)] {
        assert_eq!(opens(&cast, &space, jti), open, "{jti}");
    }
    // It is no such credential for another space.
    let other = cast.ben.space("other");
    assert!(opens(&cast, &other, "a"));
    // For one that nobody here writes in it is no good either, since somebody
    // may before it ends. That is remembered and not written down.
    let reply = cast.take_back(&cast.ben, &other, &["b"]);
    assert_eq!((reply.status, reply.text().as_str()), (200, ""));
    assert!(!opens(&cast, &other, "b"));
    assert!(opens(&cast, &other, "a"));
    let store = cast.home.server.store();
    assert!(!store.space_is_revoked(&other, "b").unwrap());
}

#[test]
fn what_takes_credentials_back_has_to_be_well_formed_and_from_the_authority() {
    let cast = cast();
    let space = bens(&cast);
    let token = || cast.ben.service_token(&cast.ann.did, REVOKED, json!({}));
    let many: Vec<String> = (0..101).map(|n| format!("{n}")).collect();
    for credentials in [
        json!(null),
        json!([]),
        json!([""]),
        json!(["a", ""]),
        json!(["a", 5]),
        json!("a"),
        json!(many),
    ] {
        let body = json!({"space": space, "credentials": credentials}).to_string();
        let reply = cast.send(REVOKED, &token(), &body);
        assert_eq!(reply.error(), (400, "InvalidRequest".into()), "{body}");
        let nobody = cast.send(REVOKED, "", &body);
        assert_eq!(nobody.error(), (401, "MissingJwt".into()), "{body}");
    }
    let forged = cast.ben.with_key(Curve::K256, 9);
    let refused = cast.take_back(&forged, &space, &["a"]);
    assert_eq!(refused.status, 401, "{}", refused.text());
    let refused = cast.take_back(&cast.cat, &space, &["a"]);
    assert_eq!(refused.error(), (403, "Forbidden".into()));
    assert_eq!(
        refused.json()["message"],
        "Revocation issuer is not the space authority"
    );
    let elsewhere = cast
        .ben
        .service_token("did:web:else.test", REVOKED, json!({}));
    let body = json!({"space": space, "credentials": ["a"]}).to_string();
    let refused = cast.send(REVOKED, &elsewhere, &body);
    assert_eq!(
        refused.json()["message"],
        "Revocation audience does not match a repo hosted here"
    );
    assert_eq!(refused.status, 403);
    assert!(opens(&cast, &space, "a"));
}

#[test]
fn a_credential_taken_back_in_the_night_is_no_good_though_it_cannot_be_written_down() {
    let cast = cast();
    let space = bens(&cast);
    assert!(opens(&cast, &space, "a"));
    let store = cast.home.server.store();
    let at = now() * 1_000_000;
    store.set_power(PowerState::WindingDown, None, at).unwrap();
    let reply = cast.take_back(&cast.ben, &space, &["a"]);
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert!(reply.header("retry-after").is_some());
    assert!(!store.space_is_revoked(&space, "a").unwrap());
    store.set_power(PowerState::Awake, None, at).unwrap();
    assert!(!opens(&cast, &space, "a"), "it is remembered");
    assert!(opens(&cast, &space, "b"));
    // Said again, as it was asked to be, it is written down.
    assert_eq!(cast.take_back(&cast.ben, &space, &["a"]).status, 200);
    assert!(store.space_is_revoked(&space, "a").unwrap());
    // The same on a disk that takes nothing.
    let db = rusqlite::Connection::open(&cast.home.server.path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON space_revoked
         BEGIN SELECT RAISE(FAIL, 'the disk is full'); END",
    )
    .unwrap();
    let reply = cast.take_back(&cast.ben, &space, &["b"]);
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert!(!opens(&cast, &space, "b"));
}

#[test]
fn a_space_has_no_more_credentials_taken_back_than_are_kept() {
    let cast = cast();
    let space = bens(&cast);
    let take = |from: usize| {
        let jtis: Vec<String> = (from..from + 100).map(|n| format!("n{n}")).collect();
        let jtis: Vec<&str> = jtis.iter().map(String::as_str).collect();
        cast.take_back(&cast.ben, &space, &jtis)
    };
    for hundred in 0..10 {
        assert_eq!(take(hundred * 100).status, 200, "{hundred}");
    }
    let over = take(1000);
    assert_eq!(over.error(), (429, "RateLimitExceeded".into()));
    assert_eq!(over.header("retry-after"), Some("3600"));
    // None of it was taken, and nothing of what was there has gone for it.
    assert!(opens(&cast, &space, "n1000"));
    assert!(!opens(&cast, &space, "n0") && !opens(&cast, &space, "n999"));
    // What is there already may be said again.
    assert_eq!(take(900).status, 200);
}

#[test]
fn a_slow_app_holds_up_no_notice_but_those_it_is_asked_about() {
    let cast = cast();
    let space = cast.space("managed", &managed());
    let open = cast.space("open", &by_members(false, true));
    cast.tell(&cast.cat, &open, rev(-10));
    cast.manager_says(|| {
        std::thread::sleep(Duration::from_secs(3));
        may(true)
    });
    std::thread::scope(|scope| {
        let slow = scope.spawn(|| cast.tell(&cast.ben, &space, rev(0)).status);
        until("the app is not asked", || cast.world.count_asked(CHECK) > 0);
        let began = std::time::Instant::now();
        assert_eq!(cast.tell(&cast.cat, &open, rev(0)).status, 200);
        assert!(began.elapsed() < Duration::from_secs(2));
        assert_eq!(slow.join().unwrap(), 200);
    });
}

#[path = "review31_truth_notify.rs"]
mod review31_truth_notify;
