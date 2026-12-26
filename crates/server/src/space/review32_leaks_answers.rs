//! What a stranger, a member, a reader, a writer and somebody taken out are
//! told of a space of each kind: one that is here, that was deleted, that never
//! was, and one whose authority is here, away, half moved in or nowhere. The
//! whole of each answer and the questions it cost are held beside those for a
//! space that never was.

use super::caller::tests::{Here, start};
use super::notifier::{is_running, settle};
use super::review32_leaks_forged::{Whole, network, whole};
use super::sync::tests::{app, attested, authorize_from, echo, managed, manager, says, sent};
use crate::oauth_support::{Client, Reply, now};
use crate::space_support::syncer::{Mac, Syncer, base64};
use crate::space_support::{Person, World, by_members};
use serde_json::{Value, json};
use solarpds_repo::Curve;
use solarpds_space::Policy;
use solarpds_store::space::Hosted;
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Where word of a write goes.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";
/// How many have asked, each from a network of its own.
static NETWORKS: AtomicUsize = AtomicUsize::new(1);

/// The next network.
fn next() -> usize {
    NETWORKS.fetch_add(1, Ordering::SeqCst)
}

/// The time, in microseconds.
fn micros() -> u64 {
    now() * 1_000_000
}

/// Everybody there is.
struct Cast {
    world: Arc<World>,
    here: Here,
    /// Whose spaces these are.
    ann: Person,
    /// By what each is to a space with a list: `both`, `reads`, `writes`,
    /// `neither`, `out`, `gone` (wrote without being on a list, and was taken
    /// out), `wrote`, `nobody`, `housemate`.
    people: BTreeMap<&'static str, Person>,
    /// An app that no policy names.
    app: Client,
}

/// What the space is to be.
const SPACES: [&str; 13] = [
    "never",
    "listed",
    "readable",
    "writable",
    "personal",
    "says-no",
    "says-fail",
    "deleted",
    "deleted-personal",
    "deleted-long",
    "again-listed",
    "again-personal",
    "apps",
];

/// Everybody and every kind of space.
fn cast() -> Cast {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let housemate = Person::new("housemate", "home.test");
    let here = start(&world, "home.test", &[&ann, &housemate]);
    let mut people = BTreeMap::from([("housemate", housemate)]);
    for name in [
        "both", "reads", "writes", "neither", "out", "gone", "wrote", "nobody",
    ] {
        let person = Person::new(name, "away.test");
        person.publish(&world);
        people.insert(name, person);
    }
    let app = app(&world, "unnamed.example.com", 5);
    world.does(
        "https://reader.test/xrpc/com.atproto.space.confirmRegistration",
        echo,
    );
    for (host, status) in [("no.test", 200), ("fail.test", 500)] {
        manager(&world, host);
        world.does(
            &format!("https://{host}/xrpc/com.atproto.managedspace.checkAccess"),
            move |_| says(status, json!({"read": false, "write": false})),
        );
    }
    let cast = Cast {
        world,
        here,
        ann,
        people,
        app,
    };
    let listed = by_members(false, false);
    for name in SPACES {
        cast.make(name, &listed);
    }
    cast
}

impl Cast {
    /// Makes one kind of space.
    fn make(&self, name: &str, listed: &Value) {
        let space = self.ann.space(name);
        let personal = json!({"$type": "com.atproto.personalspace.policy"});
        let mut apps = listed.clone();
        apps["allowedApps"] = json!(["https://other.example.com/client.json"]);
        let policy = match name {
            "never" => return,
            "readable" => by_members(true, false),
            "writable" => by_members(false, true),
            "personal" | "deleted-personal" => personal.clone(),
            "says-no" => managed("did:web:no.test#access"),
            "says-fail" => managed("did:web:fail.test#access"),
            "apps" => apps,
            _ => listed.clone(),
        };
        let has_list = policy["$type"] == listed["$type"];
        let of = |name: &str| &self.people[name];
        let members = [
            (of("both"), true, true),
            (of("reads"), true, false),
            (of("writes"), false, true),
            (of("neither"), false, false),
            (of("out"), true, true),
        ];
        let members = if has_list { &members[..] } else { &[] };
        let server = &self.here.server;
        server.keep_space(&self.ann, &space, &policy, members);
        let store = server.store();
        if has_list {
            // Some have written, before they were taken out or shut out.
            let db = rusqlite::Connection::open(&server.path).unwrap();
            for who in ["gone", "wrote"] {
                let policy = |json: &Value| {
                    db.execute(
                        "UPDATE space SET policy = ?2 WHERE uri = ?1",
                        (&space, json.to_string()),
                    )
                    .unwrap()
                };
                policy(&by_members(false, true));
                let rev = Tid::from_parts(micros() - 5_000_000, 1).unwrap();
                let did = Did::new(&of(who).did).unwrap();
                store
                    .space_wrote(&self.hosted(&space), None, did, rev, &[7; 32], micros())
                    .unwrap();
                policy(&by_members(false, false));
            }
            db.execute(
                "UPDATE space SET policy = ?2 WHERE uri = ?1",
                (&space, hosted_policy(&policy)),
            )
            .unwrap();
            let did = Did::new(&of("gone").did).unwrap();
            store
                .space_writer_remove(&self.hosted(&space), did, micros())
                .unwrap();
            let did = Did::new(&of("out").did).unwrap();
            store
                .space_members_remove(&self.hosted(&space), &[did], micros())
                .unwrap();
        }
        if name.starts_with("deleted") || name.starts_with("again") {
            const MONTH: u64 = 31 * 24 * 3600 * 1_000_000;
            let ago = if name == "deleted-long" { MONTH } else { 0 };
            store
                .space_delete(&self.hosted(&space), micros() - ago)
                .unwrap();
        }
        if name.starts_with("again") {
            let policy = if name == "again-listed" {
                listed
            } else {
                &personal
            };
            let read = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
            let policy = Policy::read(&read).unwrap();
            let account = server.account(&self.ann);
            let space = SpaceRef::new(&space).unwrap();
            store
                .space_create(&account, space, &policy, micros())
                .unwrap();
        }
    }

    /// A space as the store has it.
    fn hosted(&self, space: &str) -> Hosted {
        let store = self.here.server.store();
        let space = SpaceRef::new(space).unwrap();
        store.hosted_space(space).unwrap().unwrap()
    }

    /// Has somebody looked up, if they were not lately, by word of theirs that
    /// is good and of no matter.
    fn is_looked_up(&self, who: &Person) {
        const REVOKED: &str = "com.atproto.space.notifyCredentialsRevoked";
        let token = who.service_token(&self.people["housemate"].did, REVOKED, json!({}));
        let body = json!({"space": who.space("theirs"), "credentials": ["one"]});
        let headers = format!(
            "Content-Type: application/json\r\n{}{token}",
            network(next())
        );
        let server = &self.here.server;
        let reply = server.ask("POST", REVOKED, &headers, &body.to_string());
        assert_eq!(reply.status, 200, "{}", reply.text());
    }

    /// Waits until the server has told those who listen to a space, and whoever
    /// else is to be told something of its own accord, all that there is to tell.
    /// It does so once an answer is on its way, and however much later on a busy
    /// machine.
    fn has_told_all(&self) {
        if is_running(&self.here) {
            settle(&self.here);
        }
    }

    /// Asks one thing of one space, and gives the answer with the space's name
    /// taken out and the questions it cost. What the server tells others because of
    /// this answer is among them, and nothing that it tells because of the one
    /// before, which was about another space.
    fn ask(&self, ask: Way, who: Option<&Person>, space: &str) -> (Whole, usize) {
        self.has_told_all();
        self.world.asked();
        let reply = ask(self, who, space);
        self.has_told_all();
        let nobody = &self.people["nobody"];
        let (status, headers, text) = whole(&reply, who.unwrap_or(nobody));
        let text = text.replace(space, "a space");
        ((status, headers, text), self.world.asked().len())
    }
}

/// A policy as the store has it.
fn hosted_policy(policy: &Value) -> String {
    policy.to_string()
}

/// One thing that somebody asks of a space.
type Way = fn(&Cast, Option<&Person>, &str) -> Reply;

/// What goes with a request to be let in as somebody.
fn token(who: Option<&Person>, space: &str) -> Value {
    match who {
        Some(who) => json!({"delegationToken": sent(who, space, json!({}))}),
        None => json!({}),
    }
}

/// Every way in, with good tokens and with forged ones.
const WAYS: [(&str, Way); 11] = [
    ("asks", |cast, who, space| {
        authorize_from(&cast.here, next(), space, token(who, space))
    }),
    ("asks as an app", |cast, who, space| {
        let mut input = token(who, space);
        input["clientAttestation"] = attested(&cast.app, space, json!({})).into();
        authorize_from(&cast.here, next(), space, input)
    }),
    ("asks as an app that forges", |cast, who, space| {
        let mut input = token(who, space);
        let mut forger = Client::keyed(77);
        forger.id = cast.app.id.clone();
        input["clientAttestation"] = attested(&forger, space, json!({})).into();
        authorize_from(&cast.here, next(), space, input)
    }),
    ("asks, and to be told", |cast, who, space| {
        let mut input = token(who, space);
        input["notify"] = json!({"endpoint": "https://reader.test", "token": "secret"});
        authorize_from(&cast.here, next(), space, input)
    }),
    ("asks with another's signature", |cast, who, space| {
        let forger = who.map(|who| who.with_key(Curve::K256, 9));
        authorize_from(&cast.here, next(), space, token(forger.as_ref(), space))
    }),
    ("asks with a token for another space", |cast, who, space| {
        let other = cast.ann.space("other");
        authorize_from(&cast.here, next(), space, token(who, &other))
    }),
    ("tells of a write", |cast, who, space| {
        tell(cast, who, space)
    }),
    (
        "tells of a write with another's signature",
        |cast, who, space| {
            let forger = who.map(|who| who.with_key(Curve::K256, 9));
            tell(cast, forger.as_ref(), space)
        },
    ),
    (
        "reads the writers with a forged credential",
        |cast, _, space| read(cast, space, "com.atproto.space.listWriters"),
    ),
    ("reads a repo with a forged credential", |cast, _, space| {
        read(cast, space, "com.atproto.space.getLatestCommit")
    }),
    ("reads the space with nothing", |cast, _, space| {
        let target = format!("com.atproto.space.listWriters?space={space}");
        cast.here.server.ask("GET", &target, "", "")
    }),
];

/// Tells of a write in a space.
fn tell(cast: &Cast, who: Option<&Person>, space: &str) -> Reply {
    let nobody = &cast.people["nobody"];
    let who = who.unwrap_or(nobody);
    let token = who.service_token(space.split('/').nth(1).unwrap(), UPDATE, json!({}));
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": Tid::from_parts(micros(), 1).unwrap().to_string(),
        "data": {"$bytes": base64(&[7; 32]).trim_end_matches('=')},
    });
    let headers = format!(
        "Content-Type: application/json\r\n{}{token}",
        network(next())
    );
    cast.here
        .server
        .ask("POST", UPDATE, &headers, &body.to_string())
}

/// Shows a credential that somebody else signed in Ann's name.
fn read(cast: &Cast, space: &str, method: &str) -> Reply {
    let mut syncer = Syncer::new(1);
    let forger = cast.ann.with_key(Curve::K256, 9);
    syncer.forge(&forger, space, json!({}));
    let headers = format!(
        "{}{}{}",
        network(next()),
        syncer.headers(&cast.ann.did),
        syncer.accept(Mac::Commit)
    );
    let target = format!("{method}?space={space}&repo={}", cast.ann.did);
    cast.here.server.ask("GET", &target, &headers, "")
}

/// Whether an answer other than the one for a space that never was is as the
/// documents have it: the asker is let in, or may read the space and not with
/// this app, or an app decides, or the space was deleted a short time ago.
fn as_told(name: &str, way: &str, kind: &str, reply: &Whole) -> bool {
    let (status, _, text) = reply;
    let forged = way.contains("another");
    let name = if forged { "-" } else { name };
    let has_list = matches!(kind, "listed" | "readable" | "writable" | "apps");
    let lives = !kind.starts_with("deleted") && kind != "never";
    let reads = (name == "ann" && lives)
        || kind == "readable"
        || (has_list && matches!(name, "both" | "reads"));
    let writes = (name == "ann" && lives)
        || kind == "writable"
        || (has_list && matches!(name, "both" | "writes"));
    // A token that is no good is refused before the space is looked at, and
    // somebody who has none asks for nobody.
    let refused_before = forged && !text.contains("credential");
    if way.starts_with("tells") {
        return match status {
            200 => writes,
            503 => kind == "says-fail" && !writes,
            400 => kind == "says-no" && text.contains("SpaceNotFound"),
            _ => false,
        };
    }
    if !way.starts_with("asks") {
        return false;
    }
    match status {
        200 => reads && kind != "apps" && !refused_before,
        502 => kind == "says-fail" && !reads,
        400 if text.contains("SpaceDeleted") => {
            kind == "deleted" || (kind == "deleted-personal" && name == "ann")
        }
        400 if text.contains("AppNotAuthorized") => kind == "apps" && reads,
        400 => kind == "says-no" && text.contains("SpaceNotFound"),
        _ => false,
    }
}

/// Holds every answer for every space beside that for one that never was, and
/// gives those that differ and that `as_told` does not know of.
fn differing(cast: &Cast, as_told: fn(&str, &str, &str, &Whole) -> bool) -> Vec<String> {
    let mut all = Vec::new();
    let mut looked = 0;
    // So that the app is known.
    cast.ask(WAYS[1].1, None, &cast.ann.space("never"));
    let everybody = [None, Some(&cast.ann)]
        .into_iter()
        .chain(cast.people.values().map(Some));
    for who in everybody {
        let name = who.map_or("-", |who| {
            let named = cast.people.iter().find(|(_, person)| person.did == who.did);
            named.map_or("ann", |(name, _)| *name)
        });
        for (way, ask) in WAYS {
            if way.starts_with("reads") && who.is_some() {
                // Nobody is named in it.
                continue;
            }
            let of = |kind: &str| {
                // The minute is over in which a forged one has nobody looked
                // up, and whatever is looked up for a good one is known.
                cast.here.memory.skip_ms(61_000);
                for who in [who, Some(&cast.people["nobody"])] {
                    cast.is_looked_up(who.unwrap_or(&cast.ann));
                }
                cast.ask(WAYS[1].1, None, &cast.ann.space("never"));
                cast.ask(ask, who, &cast.ann.space(kind))
            };
            let never = of("never");
            for kind in SPACES {
                looked += 1;
                let answer = of(kind);
                if answer != never && !as_told(name, way, kind, &answer.0) {
                    let ((status, _, text), cost) = answer;
                    let text: String = text.chars().take(90).collect();
                    all.push(format!(
                        "{name} | {way} | {kind} | {status} {text} | {cost}, not {} {} and {}",
                        never.0.0, never.0.2, never.1
                    ));
                }
            }
        }
    }
    println!("{looked} answers were held beside another");
    all
}

/// Whoever is not let in hears the same words, with the same headers and after
/// the same questions to others, but for what the documents say.
#[test]
fn whoever_is_not_let_in_is_told_the_same_of_every_kind_of_space() {
    let wrong = differing(&cast(), as_told);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same while the account whose spaces they are is not active here, as
/// one that is on its way in or has gone: nothing tells which there are.
#[test]
fn nobody_is_told_which_spaces_an_account_has_that_is_not_active() {
    let cast = cast();
    cast.here.server.deactivate(&cast.ann);
    let wrong = differing(&cast, |_, _, _, _| false);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let who = Some(&cast.people["both"]);
    let space = cast.ann.space("listed");
    let ((status, headers, _), _) = cast.ask(tell, who, &space);
    assert_eq!(status, 503);
    assert!(
        headers.contains(&"retry-after: 60".to_owned()),
        "{headers:?}"
    );
    // And whoever is back is judged as before.
    let store = cast.here.server.store();
    store.activate(&cast.ann.did, micros()).unwrap();
    assert_eq!(cast.ask(tell, who, &space).0.0, 200);
}

/// What somebody is told who shows a credential for a space of an authority
/// elsewhere: whether an account here has a repo in it is told to whoever was
/// let in, and to nobody who forged the authority's signature, took another
/// audience or asks with a credential that was taken back.
#[test]
fn whose_repo_is_in_a_space_is_told_to_nobody_who_was_not_let_in() {
    let world = World::new();
    let people = ["has", "has-not", "had"].map(|name| Person::new(name, "home.test"));
    let [has, has_not, had] = &people;
    let away = Person::new("away", "away.test");
    away.publish(&world);
    let here = start(&world, "home.test", &[has, has_not, had]);
    let space = away.space("room");
    let note = json!({"$type": "com.example.note", "text": "private"});
    for who in [has, had] {
        here.server.write(who, &space, "com.example.note/a", &note);
    }
    let account = here.server.account(had);
    here.server
        .store()
        .space_clear(
            &account,
            SpaceRef::new(&space).unwrap(),
            &|_| true,
            micros(),
        )
        .unwrap();
    let methods = [
        "com.atproto.space.getRecord",
        "com.atproto.space.listRecords",
        "com.atproto.space.getLatestCommit",
        "com.atproto.space.listRepoOps",
        "com.atproto.space.getRepo",
        "com.atproto.space.listBlobs",
        "com.atproto.space.getBlob",
    ];
    let cid = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
    let ask = |method: &str, syncer: &Syncer, audience: &str, who: &Person| {
        here.memory.skip_ms(61_000);
        let mac = match method {
            "com.atproto.space.getRecord" => Mac::Record,
            _ => Mac::Commit,
        };
        let headers = format!(
            "{}{}{}",
            network(next()),
            syncer.headers(audience),
            syncer.accept(mac)
        );
        let more = match method.rsplit('.').next().unwrap() {
            "getRecord" => "&collection=com.example.note&rkey=a".to_owned(),
            "getBlob" => format!("&cid={cid}"),
            _ => String::new(),
        };
        let target = format!("{method}?space={space}&repo={}{more}", who.did);
        // Whoever made it is looked up before, so that this costs the same.
        world.asked();
        let reply = here.server.ask("GET", &target, &headers, "");
        // What the server tells the space's host of its own accord comes when it
        // comes, and is no part of this.
        let mut asked = world.asked();
        asked.retain(|one| !one.at.ends_with(".notifyRepoUpdate"));
        (whole(&reply, who), asked.len())
    };
    let mut forged = Syncer::new(1);
    forged.forge(&away.with_key(Curve::K256, 9), &space, json!({}));
    let mut other = Syncer::new(1);
    other.forge(&away, &away.space("other"), json!({}));
    let mut good = Syncer::new(1);
    good.forge(&away, &space, json!({}));
    let mut back = Syncer::new(1);
    back.forge(&away, &space, json!({"jti": "back"}));
    let store = here.server.store();
    store.space_revoke(&space, &["back"], micros()).unwrap();
    for method in methods {
        for (kind, syncer) in [("forged", &forged), ("other", &other), ("back", &back)] {
            let all = people
                .each_ref()
                .map(|who| ask(method, syncer, &who.did, who));
            assert_eq!(all[0].0, all[1].0, "{method} {kind}");
            assert_eq!(all[0].0, all[2].0, "{method} {kind}");
            assert!([400, 401].contains(&all[0].0.0), "{method} {kind}");
        }
        // Shown to somebody else than whose repo it is.
        let all = people
            .each_ref()
            .map(|who| ask(method, &good, &away.did, who));
        assert_eq!((&all[0], &all[0]), (&all[1], &all[2]), "{method}");
        assert_eq!(all[0].0.0, 401);
        let [of_has, of_not, _] = people
            .each_ref()
            .map(|who| ask(method, &good, &who.did, who));
        // What the others are not told is there to be told. Neither has a file,
        // so of those there is nothing.
        let same = method.ends_with("getBlob") || method.ends_with("listBlobs");
        assert_eq!(of_has.0 == of_not.0, same, "{method}");
    }
}
