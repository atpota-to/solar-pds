//! What an account does with the spaces it keeps, asked over real
//! connections by an app it is signed in to: how each is made, changed and
//! ended, who is put on its list of members and taken off, and what is said to
//! an app that may not, for a space that is another's and for one that is not
//! there, in that order.

use super::super::caller::tests::{Here, start};
use super::*;
use crate::oauth_support::{Client, Reply, now, read_reply};
use crate::space_support::{Person, Session, World, by_members};
use serde_json::{Value as Json, json};
use solarpds_store::space::Listener;
use solarpds_store::{PowerState, Store};
use solarpds_syntax::Tid;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;

/// What an app asks for that may do all there is to do with a space of one's
/// own, and read nothing of what is in it.
const KEEPS: &str =
    "atproto space:com.example.room?action=read_self&manage=create&manage=update&manage=delete";

/// The names of the methods, by what they do.
const CREATE: &str = "com.atproto.space.createSpace";
const UPDATE: &str = "com.atproto.space.updateSpace";
const DELETE: &str = "com.atproto.space.deleteSpace";
const REMOVE_WRITER: &str = "com.atproto.space.removeWriter";
const PUT: &str = "com.atproto.memberspace.putMembers";
const REMOVE: &str = "com.atproto.memberspace.removeMembers";

/// A server with Ann on it, who keeps spaces, and Dora, who does too.
struct Home {
    /// The server.
    here: Here,
    /// Who asks.
    ann: Person,
    /// Her neighbour.
    dora: Person,
}

/// Starts it.
fn home() -> Home {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let dora = Person::new("dora", "home.test");
    let here = start(&world, "home.test", &[&ann, &dora]);
    Home { here, ann, dora }
}

impl Home {
    /// Ann, signed in to an app that keeps spaces.
    fn session<'a>(&'a self, app: &'a Client) -> Session<'a> {
        self.here.server.sign_in(&self.ann, app, KEEPS)
    }

    /// A space as the store has it.
    fn hosted(&self, space: &str) -> Hosted {
        let store = self.here.server.store();
        store
            .hosted_space(SpaceRef::new(space).unwrap())
            .unwrap()
            .unwrap()
    }

    /// Has someone elsewhere write in a space of Ann's, as their server says.
    fn wrote(&self, space: &str, did: &str) {
        let store = self.here.server.store();
        let made = now() * 1_000_000;
        let rev = Tid::from_parts(made - 1_000_000, 1).unwrap();
        store
            .space_wrote(
                &self.hosted(space),
                None,
                Did::new(did).unwrap(),
                rev,
                &[1; 32],
                made,
            )
            .unwrap()
            .unwrap();
    }

    /// Who has written in a space, and whether each has been taken out.
    fn writers(&self, space: &str) -> Vec<(String, bool)> {
        let mut all = Vec::new();
        let store = self.here.server.store();
        store
            .space_writers(&self.hosted(space), None, &mut |writer| {
                all.push((writer.did, writer.removed));
                true
            })
            .unwrap();
        all
    }

    /// The paths of what Ann's own repo in a space has in it.
    fn records(&self, space: &str) -> Vec<String> {
        let store = self.here.server.store();
        let (account, space) = (
            self.here.server.account(&self.ann),
            SpaceRef::new(space).unwrap(),
        );
        let mut all = Vec::new();
        if let Some(head) = store.space_head(&account, space).unwrap() {
            store
                .space_records(&head, None, None, false, false, &mut |path, _, _| {
                    all.push(path.to_owned());
                    true
                })
                .unwrap();
        }
        all.sort();
        all
    }
}

/// The policy for the authority alone.
fn personal() -> Json {
    json!({"$type": "com.atproto.personalspace.policy"})
}

/// A space for its members, whose list and policy are for them to see.
fn shown() -> Json {
    let mut policy = by_members(false, false);
    policy["publishPolicy"] = true.into();
    policy["publishMembers"] = true.into();
    policy
}

/// Makes a space, and gives its reference.
fn made(session: &Session<'_>, skey: &str, policy: &Json) -> String {
    let input = json!({"spaceType": "com.example.room", "skey": skey, "policy": policy});
    let reply = session.post(CREATE, &input);
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()["space"].as_str().unwrap().to_owned()
}

/// Holds an answer to be one that says nothing.
#[track_caller]
fn done(reply: &Reply) {
    assert_eq!(
        (reply.status, reply.text().as_str()),
        (200, ""),
        "{}",
        reply.text()
    );
}

/// Holds an answer to be a refusal of this name.
#[track_caller]
fn refused(reply: &Reply, error: &str) {
    assert_eq!(reply.error(), (400, error.into()), "{}", reply.text());
}

/// Asks for a space's policy.
fn policy_of(session: &Session<'_>, space: &str) -> Json {
    let reply = session.get(&format!("com.atproto.space.getSpace?space={space}"));
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["space"], json!(space));
    reply.json()["policy"].clone()
}

/// Asks for a page of a space's members.
fn members(session: &Session<'_>, space: &str, more: &str) -> Reply {
    session.get(&format!(
        "com.atproto.memberspace.listMembers?space={space}{more}"
    ))
}

/// Members as they come on a list, by DID and what each may do.
fn listed(all: &[(&str, bool, bool)]) -> Json {
    let one =
        |(did, read, write): &(&str, bool, bool)| json!({"did": did, "read": read, "write": write});
    all.iter().map(one).collect()
}

#[test]
fn a_space_is_made_under_a_key_of_ones_own_or_a_new_one_and_only_once() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let input = json!({"spaceType": "com.example.room", "skey": "one", "policy": personal()});
    let reply = ann.post(CREATE, &input);
    assert_eq!(reply.json(), json!({"space": home.ann.space("one")}));
    refused(&ann.post(CREATE, &input), "SpaceAlreadyExists");
    // Another's of the same name is no other.
    let input = json!({"spaceType": "com.example.room", "policy": personal()});
    let two = [ann.post(CREATE, &input), ann.post(CREATE, &input)]
        .map(|reply| reply.json()["space"].as_str().unwrap().to_owned());
    assert_ne!(two[0], two[1]);
    for space in &two {
        let start = home.ann.space("");
        let key = space.strip_prefix(&start).unwrap();
        assert!(Tid::parse(key).is_ok(), "{key}");
        assert_eq!(policy_of(&ann, space), personal());
    }
}

#[test]
fn every_policy_is_kept_as_it_is_given_with_what_it_left_out() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let listed = json!(["https://app.example.com/client.json"]);
    let policies = [
        (personal(), personal()),
        (
            json!({"$type": "com.atproto.memberspace.policy"}),
            by_members(false, false),
        ),
        (
            json!({
                "$type": "com.atproto.memberspace.policy",
                "publicRead": true,
                "allowedApps": listed,
                "colour": "green",
            }),
            {
                let mut policy = by_members(true, false);
                policy["allowedApps"] = listed.clone();
                policy
            },
        ),
        (
            json!({
                "$type": "com.atproto.managedspace.policy",
                "managingApp": "did:web:app.example.com#manager",
            }),
            json!({
                "$type": "com.atproto.managedspace.policy",
                "managingApp": "did:web:app.example.com#manager",
                "publishPolicy": false,
            }),
        ),
    ];
    let changing = made(&ann, "changing", &personal());
    for (at, (given, kept)) in policies.iter().enumerate() {
        let space = made(&ann, &format!("made-{at}"), given);
        assert_eq!(policy_of(&ann, &space), *kept);
        let input = json!({"space": changing, "policy": given});
        done(&ann.post(UPDATE, &input));
        assert_eq!(policy_of(&ann, &changing), *kept);
    }
}

#[test]
fn what_is_wrong_with_a_request_is_said_in_one_order_and_changes_nothing() {
    let home = home();
    let (app, other) = (Client::public(1), Client::public(2));
    let ann = home.session(&app);
    let reader = home.here.server.sign_in(
        &home.ann,
        &other,
        "atproto space:com.example.room?action=read_self",
    );
    let space = made(&ann, "one", &personal());
    let club = made(&ann, "club", &by_members(false, false));
    let (never, theirs) = (home.ann.space("never"), home.dora.space("one"));
    let unknown = json!({"$type": "com.example.policy"});
    let ben = json!([{"did": "did:web:ben.test", "read": true, "write": true}]);
    // Each method, with what it takes besides the space.
    let methods = [
        (UPDATE, "manage=update", json!({"policy": personal()})),
        (DELETE, "manage=delete", json!({})),
        (
            REMOVE_WRITER,
            "manage=update",
            json!({"repo": "did:web:ben.test"}),
        ),
        (PUT, "manage=update", json!({"members": ben})),
        (
            REMOVE,
            "manage=update",
            json!({"dids": ["did:web:ben.test"]}),
        ),
    ];
    let with = |space: &str, more: &Json| {
        let mut input = more.clone();
        input["space"] = space.into();
        input
    };
    for (method, needs, more) in &methods {
        // What does not keep to the lexicon, whoever asks it of whom.
        for space in ["nonsense", "at://did:web:a.test/com.example.room/one"] {
            refused(&reader.post(method, &with(space, more)), "InvalidRequest");
        }
        refused(&reader.post(method, more), "InvalidRequest");
        // What the person has not agreed to, for any space.
        for space in [&space, &never, &theirs] {
            let reply = reader.post(method, &with(space, more));
            assert_eq!(reply.error(), (403, "ScopeMissingError".into()), "{method}");
            let message = reply.json()["message"].as_str().unwrap().to_owned();
            assert!(message.contains(needs), "{method}: {message}");
        }
        refused(&ann.post(method, &with(&never, more)), "SpaceNotFound");
    }
    // What is another's is so before it is known whether it is there. The app
    // needs leave for theirs too, or that is what is said.
    let wide = Client::public(3);
    let anyones = "atproto space:com.example.room?authority=*&action=read_self\
                   &manage=create&manage=update&manage=delete";
    let wide = home.here.server.sign_in(&home.ann, &wide, anyones);
    for (method, _, more) in &methods {
        refused(&wide.post(method, &with(&theirs, more)), "NotAuthorized");
    }
    refused(
        &wide.get(&format!("com.atproto.space.getSpace?space={theirs}")),
        "NotAuthorized",
    );
    refused(&members(&wide, &theirs, ""), "NotAuthorized");
    refused(&members(&wide, &theirs, "&cursor=x"), "NotAuthorized");

    // A policy that nobody here knows is said to be one only to whoever may
    // give it, and then before it is said whether there is such a space.
    let policy = |space: &str| json!({"space": space, "policy": unknown});
    let reply = reader.post(UPDATE, &policy(&space));
    assert_eq!(reply.error(), (403, "ScopeMissingError".into()));
    refused(&wide.post(UPDATE, &policy(&theirs)), "NotAuthorized");
    for space in [&space, &never] {
        refused(&ann.post(UPDATE, &policy(space)), "UnsupportedPolicy");
    }
    let making = |skey: &str, policy: &Json| {
        let input = json!({"spaceType": "com.example.room", "skey": skey, "policy": policy});
        ann.post(CREATE, &input)
    };
    refused(&making("one", &unknown), "UnsupportedPolicy");
    refused(&making("two", &unknown), "UnsupportedPolicy");
    let reply = reader.post(
        CREATE,
        &json!({"spaceType": "com.example.room", "policy": unknown}),
    );
    assert_eq!(reply.error(), (403, "ScopeMissingError".into()));

    // What each lexicon asks for.
    let good = json!({"spaceType": "com.example.room", "skey": "two", "policy": personal()});
    for (name, wrong) in [
        ("spaceType", json!(null)),
        ("spaceType", json!("room")),
        ("spaceType", json!(1)),
        ("skey", json!("no/key")),
        ("skey", json!("")),
        ("skey", json!(1)),
        ("policy", json!(null)),
        ("policy", json!({})),
        ("policy", json!("personal")),
        (
            "policy",
            json!({"$type": "com.atproto.memberspace.policy", "publicRead": "yes"}),
        ),
        (
            "policy",
            json!({"$type": "com.atproto.managedspace.policy"}),
        ),
    ] {
        let mut input = good.clone();
        input[name] = wrong.clone();
        refused(&ann.post(CREATE, &input), "InvalidRequest");
        if name == "policy" {
            let input = json!({"space": space, "policy": wrong});
            refused(&ann.post(UPDATE, &input), "InvalidRequest");
        }
    }
    let one = |more: Json| {
        let mut one = json!({"did": "did:web:ben.test", "read": true, "write": true});
        for (name, value) in more.as_object().unwrap() {
            one[name] = value.clone();
        }
        json!([one])
    };
    for wrong in [
        json!(null),
        json!("did:web:ben.test"),
        json!(["did:web:ben.test"]),
        one(json!({"did": "ben.test"})),
        one(json!({"did": 1})),
        one(json!({"read": null})),
        one(json!({"write": "yes"})),
        // One too many.
        vec![ben[0].clone(); 101].into(),
    ] {
        let input = json!({"space": club, "members": wrong});
        refused(&ann.post(PUT, &input), "InvalidRequest");
    }
    for wrong in [
        json!(null),
        json!([1]),
        json!(["ben.test"]),
        vec!["did:web:ben.test"; 101].into(),
    ] {
        let input = json!({"space": club, "dids": wrong});
        refused(&ann.post(REMOVE, &input), "InvalidRequest");
    }
    let input = json!({"space": club, "repo": "ben.test"});
    refused(&ann.post(REMOVE_WRITER, &input), "InvalidRequest");

    assert_eq!(policy_of(&ann, &space), personal());
    assert_eq!(members(&ann, &club, "").json(), json!({"members": []}));
    let store = home.here.server.store();
    let two = home.ann.space("two");
    let two = store.hosted_space(SpaceRef::new(&two).unwrap()).unwrap();
    assert!(two.is_none());
}

/// A list can have names on it that are as long as a record's key can be, under
/// which each member is kept. A page of it is in memory until the last of it has
/// gone, so it ends when it is long, and the next goes on from there.
#[test]
fn a_page_of_members_with_long_names_ends_before_it_has_all_that_were_asked_for() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "long", &by_members(false, false));
    let name = |n: usize| format!("did:key:{n:04}{}", "z".repeat(500));
    let all: Vec<String> = (0..1_000).map(name).collect();
    for some in all.chunks(100) {
        let some: Vec<_> = some.iter().map(|did| (did.as_str(), true, true)).collect();
        done(&ann.post(PUT, &json!({"space": space, "members": listed(&some)})));
    }
    let (mut names, mut sizes, mut cursor) = (Vec::new(), Vec::new(), String::new());
    loop {
        let reply = members(&ann, &space, &format!("&limit=1000{cursor}"));
        let page = reply.json();
        let Some(next) = page["cursor"].as_str() else {
            assert_eq!(page, json!({"members": []}));
            break;
        };
        let here = page["members"].as_array().unwrap().iter();
        names.extend(here.map(|one| one["did"].as_str().unwrap().to_owned()));
        assert_eq!(names.last().map(String::as_str), Some(next));
        sizes.push(reply.text().len());
        cursor = format!("&cursor={next}");
    }
    assert_eq!(names, all);
    assert_eq!(sizes.len(), 3, "{sizes:?}");
    // One entry over, and the cursor.
    assert!(
        sizes.iter().all(|size| *size < PAGE_BYTES + 1_200),
        "{sizes:?}"
    );
}

#[test]
fn members_are_put_changed_taken_off_and_listed_by_their_dids() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "club", &by_members(false, false));
    let put = |members: &Json| ann.post(PUT, &json!({"space": space, "members": members}));
    let (a, b, c) = ("did:web:a.test", "did:web:b.test", "did:web:c.test");
    done(&put(&json!([])));
    done(&put(&listed(&[
        (c, true, true),
        (a, true, false),
        (b, false, true),
    ])));
    let all = listed(&[(a, true, false), (b, false, true), (c, true, true)]);
    assert_eq!(
        members(&ann, &space, "").json(),
        json!({"members": all, "cursor": c})
    );
    assert_eq!(
        members(&ann, &space, "&limit=2").json(),
        json!({"members": listed(&[(a, true, false), (b, false, true)]), "cursor": b})
    );
    assert_eq!(
        members(&ann, &space, &format!("&limit=2&cursor={b}")).json(),
        json!({"members": listed(&[(c, true, true)]), "cursor": c})
    );
    let end = members(&ann, &space, &format!("&cursor={c}"));
    assert_eq!(end.json(), json!({"members": []}));
    // A cursor is a DID, whether it is a member's or not, and an empty one is
    // none.
    assert_eq!(
        members(&ann, &space, "&cursor=did:web:bb.test").json()["members"],
        listed(&[(c, true, true)])
    );
    assert_eq!(members(&ann, &space, "&cursor=").json()["members"], all);
    refused(&members(&ann, &space, "&cursor=nonsense"), "InvalidCursor");
    for wrong in ["&limit=0", "&limit=1001"] {
        refused(&members(&ann, &space, wrong), "InvalidRequest");
    }

    // The last word on somebody counts.
    done(&put(&listed(&[(a, true, true), (a, false, false)])));
    // Nobody has to have been on it to be taken off.
    let dids = json!({"space": space, "dids": [b, "did:web:nobody.test"]});
    done(&ann.post(REMOVE, &dids));
    assert_eq!(
        members(&ann, &space, "").json()["members"],
        listed(&[(a, false, false), (c, true, true)])
    );

    // Another policy of the same kind keeps them, and one of another does not.
    let update = |policy: &Json| {
        done(&ann.post(UPDATE, &json!({"space": space, "policy": policy})));
    };
    update(&by_members(true, true));
    assert_eq!(
        members(&ann, &space, "").json()["members"],
        listed(&[(a, false, false), (c, true, true)])
    );
    update(&personal());
    refused(&members(&ann, &space, ""), "PolicyMismatch");
    refused(&members(&ann, &space, "&cursor=nonsense"), "PolicyMismatch");
    refused(&put(&listed(&[(a, true, true)])), "PolicyMismatch");
    refused(&ann.post(REMOVE, &dids), "PolicyMismatch");
    update(&by_members(false, false));
    assert_eq!(members(&ann, &space, "").json(), json!({"members": []}));

    refused(
        &members(&ann, &home.ann.space("never"), "&cursor=x"),
        "SpaceNotFound",
    );
    let long = format!("did:web:{}.test", "a".repeat(600));
    refused(&put(&listed(&[(&long, true, true)])), "InvalidRequest");
}

#[test]
fn a_space_has_so_many_members_and_an_account_so_many_spaces() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "club", &by_members(false, false));
    let db = rusqlite::Connection::open(&home.here.server.path).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 9999)
         INSERT INTO space_member (space, did, read, write)
         SELECT (SELECT id FROM space), 'did:web:m' || i || '.test', 1, 1 FROM n;
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 254)
         INSERT INTO space (uri, host, policy)
         SELECT uri || '-' || i, host, policy FROM space, n;",
    )
    .unwrap();
    let one = |did: &str| {
        let members = listed(&[(did, true, true)]);
        ann.post(PUT, &json!({"space": space, "members": members}))
    };
    done(&one("did:web:last.test"));
    refused(&one("did:web:more.test"), "InvalidRequest");
    // Whoever is on it can be changed all the same.
    done(&one("did:web:last.test"));
    made(&ann, "last", &personal());
    let input = json!({"spaceType": "com.example.room", "skey": "more", "policy": personal()});
    let reply = ann.post(CREATE, &input);
    refused(&reply, "InvalidRequest");
    let said = reply.json()["message"].as_str().unwrap().to_owned();
    assert!(said.contains("as many spaces as it can have"), "{said}");
    done(&ann.post(DELETE, &json!({"space": space})));
    assert_eq!(ann.post(CREATE, &input).status, 200);
}

#[test]
fn what_a_policy_shows_is_in_the_authoritys_own_repo_for_as_long_as_it_says_so() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "open", &shown());
    let policy = "com.atproto.space.policy/self".to_owned();
    let member = |did: &str| format!("com.atproto.memberspace.member/{did}");
    let (a, b) = ("did:web:a.test", "did:web:b.test");
    assert_eq!(home.records(&space), [policy.as_str()]);
    assert_eq!(home.writers(&space), [(home.ann.did.clone(), false)]);
    let members = listed(&[(a, true, true), (b, true, false)]);
    done(&ann.post(PUT, &json!({"space": space, "members": members})));
    let mut all = vec![member(a), member(b), policy];
    all.sort();
    assert_eq!(home.records(&space), all);
    done(&ann.post(REMOVE, &json!({"space": space, "dids": [a]})));
    all.retain(|path| *path != member(a));
    assert_eq!(home.records(&space), all);
    let input = json!({"space": space, "policy": by_members(false, false)});
    done(&ann.post(UPDATE, &input));
    assert_eq!(home.records(&space), Vec::<String>::new());
}

#[test]
fn a_space_that_is_ended_is_gone_for_its_authority_and_can_be_made_again() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "club", &shown());
    let members_of = listed(&[("did:web:a.test", true, true)]);
    done(&ann.post(PUT, &json!({"space": space, "members": members_of})));
    home.wrote(&space, "did:web:a.test");
    let store = home.here.server.store();
    let made_at = now() * 1_000_000;
    let listener = Listener {
        endpoint: "https://reader.test",
        token: "secret",
        who: "did:web:a.test",
        expires_micros: made_at + 600_000_000,
    };
    let rev = store
        .space_listen(&home.hosted(&space), listener, made_at)
        .unwrap()
        .unwrap();

    done(&ann.post(DELETE, &json!({"space": space})));
    done(&ann.post(DELETE, &json!({"space": space})));
    // Whoever listened is owed word of it, once.
    let owed = store.space_owed(10).unwrap();
    assert_eq!(owed.len(), 1, "{owed:?}");
    assert!(format!("{owed:?}").contains("https://reader.test"));
    for (method, more) in [
        (UPDATE, json!({"policy": personal()})),
        (REMOVE_WRITER, json!({"repo": home.ann.did})),
        (PUT, json!({"members": members_of})),
        (REMOVE, json!({"dids": ["did:web:a.test"]})),
    ] {
        let mut input = more;
        input["space"] = space.as_str().into();
        refused(&ann.post(method, &input), "SpaceNotFound");
    }
    let get = format!("com.atproto.space.getSpace?space={space}");
    refused(&ann.get(&get), "SpaceNotFound");
    refused(&members(&ann, &space, ""), "SpaceNotFound");
    assert_eq!(home.records(&space), Vec::<String>::new());

    // Made again it has nothing of what it had, and goes on from where it was.
    assert_eq!(made(&ann, "club", &by_members(true, false)), space);
    assert_eq!(policy_of(&ann, &space), by_members(true, false));
    assert_eq!(members(&ann, &space, "").json(), json!({"members": []}));
    assert_eq!(home.writers(&space), []);
    assert!(home.hosted(&space).rev.unwrap() > rev);
    assert!(store.space_owed(10).unwrap().is_empty());
}

#[test]
fn a_writer_is_taken_out_whatever_the_policy_says_of_them() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "open", &by_members(true, true));
    home.wrote(&space, "did:web:a.test");
    let out = |did: &str| ann.post(REMOVE_WRITER, &json!({"space": space, "repo": did}));
    done(&out("did:web:nobody.test"));
    assert_eq!(home.writers(&space), [("did:web:a.test".into(), false)]);
    done(&out("did:web:a.test"));
    done(&out("did:web:a.test"));
    assert_eq!(home.writers(&space), [("did:web:a.test".into(), true)]);
    // Taking someone off the list takes them out of the writers as well.
    done(&ann.post(
        UPDATE,
        &json!({"space": space, "policy": by_members(false, false)}),
    ));
    let members = listed(&[("did:web:b.test", true, true)]);
    done(&ann.post(PUT, &json!({"space": space, "members": members})));
    home.wrote(&space, "did:web:b.test");
    done(&ann.post(REMOVE, &json!({"space": space, "dids": ["did:web:b.test"]})));
    assert!(
        home.writers(&space)
            .contains(&("did:web:b.test".into(), true))
    );
}

#[test]
fn an_account_whose_spaces_are_not_on_keeps_them_for_itself() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let mut document = home.ann.document();
    document["verificationMethod"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    let mut bytes = Vec::new();
    let document = solarpds_drisl::from_json(document.to_string().as_bytes()).unwrap();
    assert!(document.encode(&mut bytes));
    let store = home.here.server.store();
    store
        .set_identity(
            &home.ann.did,
            Some(&home.ann.handle),
            &bytes,
            now() * 1_000_000,
        )
        .unwrap();

    let space = made(&ann, "mine", &personal());
    let off = |reply: &Reply| {
        refused(reply, "InvalidRequest");
        let said = reply.json()["message"].as_str().unwrap().to_owned();
        assert!(said.contains("`solarpds spaces on`"), "{said}");
    };
    let managed = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:app.example.com#manager",
    });
    for policy in [by_members(false, false), managed] {
        let input = json!({"spaceType": "com.example.room", "skey": "two", "policy": policy});
        off(&ann.post(CREATE, &input));
        off(&ann.post(UPDATE, &json!({"space": space, "policy": policy})));
    }
    assert_eq!(policy_of(&ann, &space), personal());
    done(&ann.post(UPDATE, &json!({"space": space, "policy": personal()})));
    done(&ann.post(DELETE, &json!({"space": space})));
    // The log has said so once, and has said it of nobody else.
    let memory = &home.here.memory.spaces;
    assert!(!memory.first_off(&home.ann.did));
    assert!(memory.first_off(&home.dora.did));
}

#[test]
fn an_account_that_is_not_active_looks_and_changes_nothing() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "club", &by_members(false, false));
    home.here.server.deactivate(&home.ann);
    for method in [CREATE, UPDATE, DELETE, REMOVE_WRITER, PUT, REMOVE] {
        // Whatever else is wrong with it.
        let reply = ann.post(method, &json!({"space": space}));
        assert_eq!(reply.error(), (401, "AccountDeactivated".into()));
    }
    assert_eq!(policy_of(&ann, &space), by_members(false, false));
    assert_eq!(members(&ann, &space, "").json(), json!({"members": []}));
}

#[test]
fn a_change_while_writes_are_closed_is_put_off_and_looking_is_not() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "club", &by_members(false, false));
    let store = home.here.server.store();
    store
        .set_power(PowerState::WindingDown, Some(1234), now() * 1_000_000)
        .unwrap();
    let reply = ann.post(DELETE, &json!({"space": space}));
    assert_eq!(reply.error(), (503, "ServiceUnavailable".into()));
    assert_eq!(reply.header("retry-after"), Some("1234"));
    assert_eq!(policy_of(&ann, &space), by_members(false, false));
}

/// The headers of a request to a procedure, for whoever sends it themselves.
fn headers(session: &Session<'_>, method: &str) -> String {
    // The nonce for its proof comes with any answer.
    session.get("com.atproto.space.getSpace");
    let access = &session.access;
    let url = format!("https://{}/xrpc/{method}", session.server.host);
    let proof = session.app.proof("POST", &url, Some(access), json!({}));
    format!("Content-Type: application/json\r\nDPoP: {proof}\r\nAuthorization: DPoP {access}\r\n")
}

/// Asks a procedure, and does something once the server has let the request in
/// and waits for the rest of it.
fn post_slowly(
    session: &Session<'_>,
    method: &str,
    input: &Json,
    meanwhile: impl FnOnce(&Store),
) -> Reply {
    let (headers, body) = (headers(session, method), input.to_string());
    let mut stream = TcpStream::connect(session.server.address).unwrap();
    write!(
        stream,
        "POST /xrpc/{method} HTTP/1.1\r\nHost: {}\r\n{headers}Content-Length: {}\r\n\
         Expect: 100-continue\r\n\r\n",
        session.server.host,
        body.len()
    )
    .unwrap();
    let mut go_on = [0; 25];
    stream.read_exact(&mut go_on).unwrap();
    assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");
    meanwhile(&session.server.store());
    stream.write_all(body.as_bytes()).unwrap();
    read_reply(&mut stream, false)
}

#[test]
fn what_happens_while_a_request_is_on_its_way_counts() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "club", &by_members(false, false));
    let input = json!({"space": space});
    let power = |state| {
        move |store: &Store| {
            store
                .set_power(state, Some(1234), now() * 1_000_000)
                .unwrap();
        }
    };
    let reply = post_slowly(&ann, DELETE, &input, power(PowerState::WindingDown));
    assert_eq!(reply.error(), (503, "ServiceUnavailable".into()));
    assert_eq!(reply.header("retry-after"), Some("1234"));
    power(PowerState::Awake)(&home.here.server.store());
    assert_eq!(policy_of(&ann, &space), by_members(false, false));

    // An app that has been signed out ends nothing after that.
    let reply = post_slowly(&ann, DELETE, &input, |store| {
        let account = store.account(&home.ann.did).unwrap().unwrap();
        assert_eq!(store.end_oauth_sessions(&account).unwrap().len(), 1);
    });
    assert_eq!(reply.status, 401, "{}", reply.text());
    assert!(home.hosted(&space).policy().is_some());
}

#[test]
fn of_many_who_make_one_space_at_the_same_moment_one_does() {
    let home = home();
    let apps: Vec<_> = (1..=6).map(Client::public).collect();
    let sessions: Vec<_> = apps.iter().map(|app| home.session(app)).collect();
    let input = json!({"spaceType": "com.example.room", "skey": "one", "policy": shown()});
    // A session is for one thread, so what each sends is made before.
    let ready = std::sync::Barrier::new(sessions.len());
    let statuses: Vec<u16> = std::thread::scope(|scope| {
        let all: Vec<_> = sessions
            .into_iter()
            .map(|session| {
                let (server, headers) = (session.server, headers(&session, CREATE));
                let (ready, body) = (&ready, input.to_string());
                scope.spawn(move || {
                    ready.wait();
                    server.ask("POST", CREATE, &headers, &body).status
                })
            })
            .collect();
        all.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let mut sorted = statuses;
    sorted.sort_unstable();
    assert_eq!(sorted, [200, 400, 400, 400, 400, 400]);
    let space = home.ann.space("one");
    assert_eq!(home.records(&space).len(), 1);
}

#[test]
fn a_change_that_cannot_be_written_down_whole_leaves_everything_as_it_was() {
    let home = home();
    let app = Client::public(1);
    let ann = home.session(&app);
    let space = made(&ann, "club", &by_members(false, false));
    let members_of = listed(&[("did:web:a.test", true, true)]);
    done(&ann.post(PUT, &json!({"space": space, "members": members_of})));
    // Each change goes well up to the last thing that it writes, which is what
    // the policy shows in the authority's own repo.
    let db = rusqlite::Connection::open(&home.here.server.path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON space_record
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;",
    )
    .unwrap();
    let making = json!({"spaceType": "com.example.room", "skey": "new", "policy": shown()});
    let changing = json!({"space": space, "policy": shown()});
    for (method, input) in [(CREATE, &making), (UPDATE, &changing)] {
        let reply = ann.post(method, input);
        assert_eq!(reply.error(), (500, "InternalServerError".into()));
        // What went wrong here is not for others to read.
        assert!(!reply.text().contains("disk"), "{}", reply.text());
    }
    db.execute_batch("DROP TRIGGER full").unwrap();
    assert_eq!(policy_of(&ann, &space), by_members(false, false));
    assert_eq!(members(&ann, &space, "").json()["members"], members_of);
    assert_eq!(home.records(&space), Vec::<String>::new());
    assert_eq!(made(&ann, "new", &shown()), home.ann.space("new"));
    done(&ann.post(UPDATE, &changing));
}
