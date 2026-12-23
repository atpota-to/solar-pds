//! Someone here takes part in a space that is kept somewhere else, and in
//! some of their own: they write, the space's host is to hear of it, an app
//! of theirs is let in by it, and a syncer keeps up with what they wrote.
//! The host is a stand-in that says what a test has it say.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{EVERYTHING, Mirror, NOTE, Own, Visit, commit_header, note, pages, target};
use serde_json::{Value, json};
use solarpds_space::{Kind, Token};
use solarpds_store::space::Owed;
use solarpds_syntax::SpaceRef;
use space_support::oauth::{Client, claims, now};
use space_support::syncer::{Mac, Syncer};
use space_support::{Person, Server, World, by_members, start, until};
use std::sync::Arc;

/// Where Kay's host is told of what changed in a space of hers.
const HOST: &str = "https://far.test/xrpc/com.atproto.space.notifyRepoUpdate";

/// Ann on a server, and Kay whose host is a stand-in.
fn scene() -> (Arc<World>, Server, Person, Person) {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let kay = Person::new("kay", "far.test");
    kay.publish(&world);
    world.say(HOST, 200, None, "{}");
    let server = start(&world, "home.test", &[&ann]);
    (world, server, ann, kay)
}

/// Waits until the space's host was told of this commit, or it is written
/// down that it has yet to be.
fn told_or_owed(world: &World, server: &Server, commit: &Value) {
    let rev = commit["rev"].as_str().unwrap();
    let owed =
        || {
            server.store().space_owed(9).unwrap().iter().any(
                |owed| matches!(owed, Owed::Repo { rev: there, .. } if there.to_string() == rev),
            )
        };
    let told = || {
        let asked = world.asked();
        asked.iter().any(|one| {
            let said = |name: &str| one.json[name].as_str() == commit[name].as_str();
            one.at == HOST && said("space") && said("repo") && one.json["repoRev"] == rev
        })
    };
    until("nobody is to hear of a write", || owed() || told());
}

/// Someone's app that has signed in already, on the server as it stands.
fn still_in<'a>(
    server: &'a Server,
    (ann, app): (&Person, &'a Client),
    (space, access): (&str, &str),
) -> Own<'a> {
    Own {
        session: space_support::Session {
            server,
            app,
            access: access.into(),
        },
        did: ann.did.clone(),
        space: space.into(),
    }
}

#[test]
fn a_member_writes_is_told_of_and_is_read_back_by_someone_the_host_let_in() {
    let (world, mut server, ann, kay) = scene();
    let app = Client::public(1);
    let space = kay.space("main");
    let access = {
        let own = Own::of(&server, &ann, &app, &space);
        own.put("one", "one");
        told_or_owed(&world, &server, &own.commit());
        own.put("two", "two");
        told_or_owed(&world, &server, &own.commit());
        own.session.access
    };

    let (who, what) = ((&ann, &app), (&*space, &*access));

    // Her app asks for a token to be let in with, which the host checks
    // with nothing but what her identity says.
    let ask = || {
        let token = still_in(&server, who, what)
            .session
            .get(&target("getDelegationToken", &[("space", &space)]));
        assert_eq!(token.status, 200, "{}", token.text());
        let token = token.json();
        assert_eq!(token.as_object().unwrap().len(), 1);
        token["token"].as_str().unwrap().to_owned()
    };
    let (first, second) = (ask(), ask());
    let mut ids = Vec::new();
    for jwt in [&first, &second] {
        let token = Token::read(Kind::Delegation, jwt).unwrap();
        token.signed_by(&ann.key.public()).unwrap();
        token.in_time(now()).unwrap();
        let said = claims(jwt);
        assert_eq!(said["iss"], ann.did);
        assert_eq!(said["sub"], space);
        assert_eq!(said["aud"], format!("{}#atproto_pds", kay.did));
        let lasts = said["exp"].as_u64().unwrap() - said["iat"].as_u64().unwrap();
        assert_eq!(lasts, 60);
        let jti = said["jti"].as_str().unwrap().to_owned();
        assert!(jti.len() >= 22, "{jti} could be guessed");
        ids.push(jti);
    }
    assert_ne!(ids[0], ids[1]);

    // The host gives a credential, and with it the whole repo is read once
    // and what changed after that.
    let mut syncer = Syncer::new(3);
    syncer.forge(&kay, &space, json!({}));
    let whole = syncer.read(
        &server,
        &ann,
        &still_in(&server, who, what).target("getRepo", &[]),
        Some(Mac::Commit),
    );
    let over = syncer.check(&whole, &ann, Mac::Commit).unwrap();
    let (mut mirror, _) = Mirror::of_archive(&whole.body);
    let since = still_in(&server, who, what).commit();
    assert_eq!(over, commit_header(&since));
    assert_eq!(mirror.data(), since["data"]);

    still_in(&server, who, what).put("one", "one, again");
    let gone = json!({"collection": NOTE, "rkey": "two"});
    assert_eq!(
        still_in(&server, who, what)
            .post("deleteRecord", gone)
            .status,
        200
    );
    still_in(&server, who, what).put("three", "three");
    let last = still_in(&server, who, what).commit();
    told_or_owed(&world, &server, &last);

    // All of it is there after the server was stopped and started, and so is
    // what its answers are checked by.
    server.restart();
    assert_eq!(still_in(&server, who, what).commit(), last);
    let visit = Visit {
        syncer,
        server: &server,
        author: &ann,
        space: space.clone(),
    };
    let ops = pages(
        "ops",
        |cursor| {
            let mut more = vec![("since", since["rev"].as_str().unwrap()), ("limit", "2")];
            more.extend(cursor.map(|cursor| ("cursor", cursor)));
            let page = visit.get("listRepoOps", &more, Some(Mac::Commit));
            let over = visit.syncer.check(&page, &ann, Mac::Commit).unwrap();
            assert_eq!(over, commit_header(&last));
            page
        },
        |_| {},
    );
    assert_eq!(ops.len(), 3);
    ops.iter().for_each(|op| mirror.apply(op));
    assert_eq!(mirror.data(), last["data"]);
}

#[test]
fn a_member_writes_all_the_same_while_the_host_is_down_or_says_no() {
    let (world, server, ann, kay) = scene();
    for (n, ill) in [
        space_support::Ill::Down,
        space_support::Ill::Says(500, None),
        space_support::Ill::Says(403, None),
        space_support::Ill::Says(200, None),
    ]
    .into_iter()
    .enumerate()
    {
        world.make("far.test", ill);
        let app = Client::public(u8::try_from(n).unwrap() + 1);
        let own = Own::of(&server, &ann, &app, &kay.space(&format!("s{n}")));
        own.put("one", "one");
        own.put("two", "two");
        assert_eq!(own.records().len(), 2);
    }
}

#[test]
fn the_spaces_an_account_is_in_go_by_a_page_at_a_time_by_name() {
    let (_, server, ann, kay) = scene();
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, EVERYTHING);
    let ask = |more: &[(&str, &str)]| session.get(&target("listSpaces", more));
    assert_eq!(ask(&[]).text(), r#"{"spaces":[]}"#);

    let mut theirs: Vec<String> = (0..4).map(|n| kay.space(&format!("s{n}"))).collect();
    theirs.push(format!("at:space/{}/com.example.hall/x", kay.did));
    let path = format!("{NOTE}/one");
    let revs: Vec<String> = theirs
        .iter()
        .map(|space| server.write(&ann, space, &path, &note("one")))
        .collect();
    // One of her own with nothing in it, and one she has written in.
    let (empty, own) = (ann.space("empty"), ann.space("own"));
    for space in [&empty, &own] {
        server.keep_space(&ann, space, &by_members(false, false), &[]);
    }
    let rev = server.write(&ann, &own, &path, &note("one"));

    let all = pages(
        "spaces",
        |cursor| {
            let mut more = vec![("limit", "3")];
            more.extend(cursor.map(|cursor| ("cursor", cursor)));
            ask(&more)
        },
        |_| {},
    );
    let names: Vec<&str> = all
        .iter()
        .map(|one| one["space"].as_str().unwrap())
        .collect();
    let mut want: Vec<&str> = theirs.iter().chain([&empty, &own]).map(|s| &**s).collect();
    want.sort_unstable();
    assert_eq!(names, want);
    let of = |space: &str| all.iter().find(|one| one["space"] == space).unwrap();
    // What there is of each, and nothing in the place of what there is not.
    assert_eq!(*of(&empty), json!({"space": empty}));
    let first = of(&theirs[0]).as_object().unwrap();
    assert_eq!(
        first.keys().collect::<Vec<_>>(),
        ["data", "repoRev", "space"]
    );
    assert_eq!(first["repoRev"], revs[0]);
    let mut mirror = Mirror::default();
    let record = session.get(&target(
        "listRecords",
        &[("space", &theirs[0]), ("repo", &ann.did)],
    ));
    let cid = record.json()["records"][0]["cid"]
        .as_str()
        .unwrap()
        .to_owned();
    mirror.records.insert(path.clone(), cid);
    assert_eq!(first["data"], mirror.data());
    let hers = of(&own).as_object().unwrap();
    assert_eq!(hers["repoRev"], rev);
    assert!(hers["spaceRev"].as_str().is_some_and(|rev| rev.len() == 13));

    // Narrowed down by who keeps them, by what they are, and by both.
    let count = |more: &[(&str, &str)]| ask(more).json()["spaces"].as_array().unwrap().len();
    let (hall, room) = ("com.example.hall", "com.example.room");
    assert_eq!(count(&[("spaceDid", &kay.did)]), 5);
    assert_eq!(count(&[("spaceType", hall)]), 1);
    assert_eq!(count(&[("spaceType", room)]), 6);
    assert_eq!(count(&[("spaceType", hall), ("spaceDid", &ann.did)]), 0);
    // A cursor need not be a space there is.
    assert_eq!(
        count(&[(
            "cursor",
            "at:space/did:plc:222222222222222222222222/a.b.c/x"
        )]),
        7
    );
    assert_eq!(count(&[("cursor", "at:space/did:web:zz.test/a.b.c/x")]), 0);
    for (more, name) in [
        (("cursor", "one"), "InvalidCursor"),
        (("cursor", "at://x"), "InvalidCursor"),
        (("limit", "0"), "InvalidRequest"),
        (("limit", "101"), "InvalidRequest"),
        (("spaceDid", "kay"), "InvalidRequest"),
        (("spaceType", "room"), "InvalidRequest"),
    ] {
        assert_eq!(ask(&[more]).error(), (400, name.into()), "{more:?}");
    }

    // An app is let have a list of what it was let see, and no longer one.
    let some = Client::public(2);
    let scope = format!(
        "atproto space:{room}?authority={}&action=read_self",
        kay.did
    );
    let some = server.sign_in(&ann, &some, &scope);
    let list = |more: &[(&str, &str)]| some.get(&target("listSpaces", more));
    assert_eq!(
        list(&[("spaceType", room), ("spaceDid", &kay.did)]).status,
        200
    );
    for more in [
        &[][..],
        &[("spaceType", room)],
        &[("spaceDid", &*kay.did)],
        &[("spaceType", hall), ("spaceDid", &kay.did)],
        &[("cursor", "one")],
    ] {
        let refused = list(more);
        assert_eq!(
            refused.error(),
            (403, "ScopeMissingError".into()),
            "{more:?}"
        );
    }
}

#[test]
fn a_token_to_be_let_in_with_takes_a_scope_for_all_of_the_space() {
    let (_, server, ann, kay) = scene();
    let app = Client::public(1);
    let scope = "atproto space:com.example.room?authority=*&skey=main&action=read";
    let session = server.sign_in(&ann, &app, scope);
    let ask = |space: &str| session.get(&target("getDelegationToken", &[("space", space)]));
    // Nobody here knows whether there is such a space.
    assert_eq!(ask(&kay.space("main")).status, 200);
    let refused = ask(&kay.space("other"));
    assert_eq!(refused.error(), (403, "ScopeMissingError".into()));
    assert_eq!(
        refused.json()["message"],
        format!(
            "Missing required scope \"space:com.example.room?authority={}&skey=other&action=read\"",
            kay.did
        )
    );
    for bad in ["", "main", "at://x", &format!("{}/x", kay.space("main"))] {
        assert_eq!(ask(bad).error(), (400, "InvalidRequest".into()), "{bad}");
    }
}

#[test]
fn what_someone_writes_in_a_space_kept_here_is_in_its_list_by_the_time_it_is_answered() {
    let world = World::new();
    let people = ["ann", "ben", "cat"].map(|name| Person::new(name, "home.test"));
    let [ann, ben, cat] = &people;
    let server = start(&world, "home.test", &[ann, ben, cat]);
    let space = ben.space("club");
    server.keep_space(ben, &space, &by_members(false, false), &[(ann, true, true)]);
    let writers = || {
        let store = server.store();
        let hosted = store.hosted_space(SpaceRef::new(&space).unwrap()).unwrap();
        let mut all = Vec::new();
        store
            .space_writers(&hosted.unwrap(), None, &mut |writer| {
                all.push((writer.did, writer.repo_rev.to_string()));
                true
            })
            .unwrap();
        all
    };
    let apps = [1, 2, 3].map(Client::public);
    let own = |n: usize| Own::of(&server, &people[n], &apps[n], &space);
    let (ann, ben, cat) = (own(0), own(1), own(2));
    let rev = |own: &Own<'_>| own.commit()["rev"].as_str().unwrap().to_owned();
    // A member's first write, and one after it.
    ann.put("one", "one");
    assert_eq!(writers(), [(ann.did.clone(), rev(&ann))]);
    ann.put("two", "two");
    assert_eq!(writers(), [(ann.did.clone(), rev(&ann))]);
    // The one whose space it is.
    ben.put("one", "one");
    assert_eq!(
        writers(),
        [(ann.did.clone(), rev(&ann)), (ben.did.clone(), rev(&ben))]
    );
    // Someone who is no member writes to a repo of their own, as they would
    // if they were on another server, and it does not count.
    cat.put("one", "one");
    assert_eq!(cat.records().len(), 1);
    assert_eq!(writers().len(), 2);
    // Each reads what is theirs, and nothing of anyone else's.
    let theirs = target(
        "listRecords",
        &[("space", space.as_str()), ("repo", &ann.did)],
    );
    for own in [&ben, &cat] {
        let refused = own.session.get(&theirs);
        assert_eq!(refused.error(), (400, "RepoNotFound".into()));
    }
    // What the space itself is at is for the one who keeps it, though it is
    // kept here.
    let listed = |own: &Own<'_>| {
        let list = own.session.get(&target("listSpaces", &[])).json();
        list["spaces"][0].clone()
    };
    assert_eq!(listed(&ben)["spaceRev"].as_str().map(str::len), Some(13));
    for own in [&ann, &cat] {
        assert_eq!(listed(own)["repoRev"], rev(own));
        assert!(listed(own).get("spaceRev").is_none());
    }
    // Nobody elsewhere has to be told of any of it.
    assert!(server.store().space_owed(9).unwrap().is_empty());
    assert_eq!(world.count_asked("https://"), 0);
}
