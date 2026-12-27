//! What an authority does with a space of its own: making it, changing its
//! policy and its members, and deleting it, with what of that is published in
//! its repo.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_space::{MEMBER_COLLECTION, Member};
use solarpds_store::WriteError;
use solarpds_store::space::{
    Bound, Changed, MAX_MEMBERS, MAX_SPACES, SpaceError, SpaceStep, Standing, TELL_DELETED_MICROS,
};
use solarpds_syntax::Did;
use space_support::{ALICE, BOB, FAR, START, number, on_disk, space, uri};
use space_world::{
    ANYONE, CAROL, DAVE, HOUR, LISTED, MANAGED, MEMBERS, OPEN, PERSONAL, READS, WRITES, World, did,
    policy, world,
};

const POLICY_PATH: &str = "com.atproto.space.policy/self";
const LISTED_ONLY: &str =
    r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true,"publishMembers":true}"#;
const POLICY_ONLY: &str = r#"{"$type":"com.atproto.memberspace.policy","publishPolicy":true}"#;
const MANAGED_SHOWN: &str = r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space","publishPolicy":true}"#;

fn member_path(did: &str) -> String {
    format!("{MEMBER_COLLECTION}/{did}")
}

/// A published record as JSON, off the disk.
fn published(w: &World, uri: &str, path: &str) -> String {
    let disk = on_disk(&w.conn, ALICE, uri).unwrap();
    let mut json = Vec::new();
    solarpds_drisl::to_json(&disk.records[path].1, &mut json).unwrap();
    String::from_utf8(json).unwrap()
}

/// Checks that a change's steps follow one another from where the space was,
/// and end where it is.
fn check_steps(w: &World, uri: &str, before: Option<solarpds_syntax::Tid>, changed: &Changed) {
    let commit = changed.repo.as_ref().and_then(|done| done.step);
    let steps = changed.removed.iter().map(|(_, step)| *step).chain(commit);
    let mut at = before;
    for SpaceStep { rev, prev } in steps {
        assert_eq!(prev, at);
        assert!(Some(rev) > at);
        at = Some(rev);
    }
    assert_eq!(w.hosted(uri).rev, at);
}

#[test]
fn a_space_is_made_by_its_authority_alone_and_once() {
    let w = world("authority-make");
    let own = uri(ALICE, "own");
    assert!(w.store.hosted_space(space(&own)).unwrap().is_none());
    let make = |account, uri: &str, json: &str| {
        w.store
            .space_create(account, space(uri), &policy(json), START)
    };
    assert!(matches!(
        make(&w.bob, &own, MEMBERS),
        Err(SpaceError::NotTheAuthority)
    ));
    // Nothing is published, so its repo is not touched, and nobody has
    // written.
    assert_eq!(make(&w.alice, &own, MEMBERS).unwrap(), Changed::default());
    let hosted = w.hosted(&own);
    assert_eq!(hosted.policy(), Some(&policy(MEMBERS)));
    assert_eq!((hosted.rev, hosted.account.did.as_str()), (None, ALICE));
    assert_eq!(w.paths(ALICE, &own), [""; 0]);
    assert!(matches!(
        make(&w.alice, &own, PERSONAL),
        Err(SpaceError::SpaceExists)
    ));
    assert_eq!(w.hosted(&own).policy(), Some(&policy(MEMBERS)));

    w.store.deactivate(ALICE, START).unwrap();
    assert!(matches!(
        make(&w.alice, &uri(ALICE, "other"), MEMBERS),
        Err(SpaceError::Write(WriteError::Deactivated))
    ));
}

/// Others check what they read with a key in the authority's document. Without
/// it a space can only be for the authority.
#[test]
fn only_a_personal_space_can_be_had_while_spaces_are_not_on() {
    let w = world("authority-off");
    let own = uri(ALICE, "own");
    w.create(&own, PERSONAL, START);
    w.store.set_kem_key(&w.alice, &[5; 32]).unwrap();
    assert!(!w.store.spaces_on(&w.alice).unwrap());
    w.create(&uri(ALICE, "diary"), PERSONAL, START);
    for json in [MEMBERS, MANAGED] {
        let other = uri(ALICE, "other");
        let refused = w
            .store
            .space_create(&w.alice, space(&other), &policy(json), START);
        assert!(matches!(refused, Err(SpaceError::SpacesOff)), "{json}");
        assert!(w.store.hosted_space(space(&other)).unwrap().is_none());
        let refused = w.store.space_update(&w.hosted(&own), &policy(json), START);
        assert!(matches!(refused, Err(SpaceError::SpacesOff)), "{json}");
        assert_eq!(w.hosted(&own).policy(), Some(&policy(PERSONAL)));
    }
}

#[test]
fn an_account_has_so_many_spaces_and_deleted_ones_do_not_count() {
    let w = world("authority-many");
    let name = |n: i64| uri(ALICE, &format!("s{n}"));
    for n in 0..MAX_SPACES {
        w.create(&name(n), PERSONAL, START);
    }
    let one_more = |uri: &str| {
        w.store
            .space_create(&w.alice, space(uri), &policy(PERSONAL), START)
    };
    let extra = name(MAX_SPACES);
    assert!(matches!(
        one_more(&extra),
        Err(SpaceError::TooMany(Bound::Spaces))
    ));
    w.store.space_delete(&w.hosted(&name(3)), START).unwrap();
    one_more(&extra).unwrap();
    // One that was deleted takes a place again when it is made again.
    assert!(matches!(
        one_more(&name(3)),
        Err(SpaceError::TooMany(Bound::Spaces))
    ));
    // Another account's are not counted with them.
    w.store
        .space_create(&w.bob, space(&uri(BOB, "own")), &policy(PERSONAL), START)
        .unwrap();
}

#[test]
fn a_policy_that_is_published_is_a_record_from_the_moment_it_is_the_policy() {
    let w = world("authority-policy");
    let own = uri(ALICE, "own");
    let made = w
        .store
        .space_create(&w.alice, space(&own), &policy(POLICY_ONLY), START)
        .unwrap();
    let done = made.repo.clone().unwrap();
    assert!(done.first && done.told);
    check_steps(&w, &own, None, &made);
    assert_eq!(w.paths(ALICE, &own), [POLICY_PATH]);
    assert_eq!(
        published(&w, &own, POLICY_PATH),
        r#"{"$type":"com.atproto.space.policy","policy":{"$type":"com.atproto.memberspace.policy","publicRead":false,"publicWrite":false,"publishPolicy":true,"publishMembers":false}}"#
    );
    // The authority is a writer by it.
    let writers = w.writers(&own);
    assert_eq!(w.live(&own), [ALICE]);
    assert_eq!(writers[ALICE].repo_rev, done.rev);
    assert_eq!(writers[ALICE].data, done.data);

    // Another policy is another record.
    let before = w.hosted(&own).rev;
    let changed = w
        .store
        .space_update(&w.hosted(&own), &policy(MANAGED_SHOWN), START + 1)
        .unwrap();
    check_steps(&w, &own, before, &changed);
    assert!(!changed.repo.unwrap().first);
    assert!(published(&w, &own, POLICY_PATH).contains("did:web:app.test#space"));

    // And one that is not published leaves none, which is a commit too.
    let before = w.hosted(&own).rev;
    let changed = w
        .store
        .space_update(&w.hosted(&own), &policy(MANAGED), START + 2)
        .unwrap();
    check_steps(&w, &own, before, &changed);
    assert!(changed.repo.is_some());
    assert_eq!(w.paths(ALICE, &own), [""; 0]);

    // From there on nothing of a change is seen in the repo.
    let changed = w
        .store
        .space_update(&w.hosted(&own), &policy(PERSONAL), START + 3)
        .unwrap();
    assert_eq!(changed, Changed::default());
    assert_eq!(w.hosted(&own).policy(), Some(&policy(PERSONAL)));
}

#[test]
fn a_policy_of_another_type_ends_the_list_of_members_and_nothing_else() {
    let w = world("authority-type");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.put_members(&own, &[(BOB, WRITES), (CAROL, READS)], START);
    w.write(&w.bob, &own, START + 1);
    w.listen(&own, ("https://app.test/", FAR), START + HOUR, START)
        .unwrap();

    // The same type with other words keeps the list.
    w.store
        .space_update(&w.hosted(&own), &policy(ANYONE), START + 2)
        .unwrap();
    assert_eq!(w.members(&own).len(), 2);
    assert_eq!(w.paths(ALICE, &own), [""; 0]);
    w.store
        .space_update(&w.hosted(&own), &policy(LISTED), START + 3)
        .unwrap();
    assert_eq!(
        w.paths(ALICE, &own),
        [member_path(BOB), member_path(CAROL), POLICY_PATH.to_owned()]
    );

    w.store
        .space_update(&w.hosted(&own), &policy(MANAGED), START + 4)
        .unwrap();
    assert!(w.members(&own).is_empty());
    assert_eq!(w.paths(ALICE, &own), [""; 0]);
    assert_eq!(w.live(&own), [ALICE, BOB]);
    assert_eq!(w.told(&own, START + 5), ["https://app.test/"]);
    // It does not come back with its type.
    w.store
        .space_update(&w.hosted(&own), &policy(LISTED), START + 6)
        .unwrap();
    assert!(w.members(&own).is_empty());
    assert_eq!(w.paths(ALICE, &own), [POLICY_PATH]);
}

/// More members than go into one commit are published in several, which are one
/// step of the space.
#[test]
fn a_long_list_is_published_and_taken_back_as_a_whole() {
    let w = world("authority-long");
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    let names: Vec<String> = (0..450).map(|n| format!("did:web:m{n:03}.test")).collect();
    let members: Vec<(&str, Member)> = names.iter().map(|name| (&**name, WRITES)).collect();
    w.put_members(&own, &members, START);
    assert_eq!(w.hosted(&own).rev, None);

    let changed = w
        .store
        .space_update(&w.hosted(&own), &policy(LISTED), START + 1)
        .unwrap();
    check_steps(&w, &own, None, &changed);
    let done = changed.repo.unwrap();
    assert!(done.first);
    let paths: Vec<String> = names.iter().map(|name| member_path(name)).collect();
    assert_eq!(w.paths(ALICE, &own).len(), 451);
    assert_eq!(w.paths(ALICE, &own)[..450], paths[..]);
    let disk = on_disk(&w.conn, ALICE, &own).unwrap();
    assert_eq!((disk.rev, disk.ops.len()), (number(done.rev), 451));

    let before = w.hosted(&own).rev;
    let changed = w
        .store
        .space_update(&w.hosted(&own), &policy(POLICY_ONLY), START + 2)
        .unwrap();
    check_steps(&w, &own, before, &changed);
    assert_eq!(w.paths(ALICE, &own), [POLICY_PATH]);
    assert_eq!(w.members(&own).len(), 450);
}

#[test]
fn members_are_put_changed_and_taken_off_with_their_records() {
    let w = world("authority-members");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED_ONLY, START);
    let local = "did:web:localhost%3A2583";
    let nothing = Member {
        read: false,
        write: false,
    };
    // What is said last of somebody counts.
    let changed = w
        .store
        .space_members_put(
            &w.hosted(&own),
            &[
                (did(BOB), nothing),
                (did(local), READS),
                (did(CAROL), WRITES),
                (did(BOB), WRITES),
            ],
            START,
        )
        .unwrap();
    check_steps(&w, &own, None, &changed);
    let listed = [(BOB, WRITES), (CAROL, WRITES), (local, READS)];
    assert_eq!(
        w.members(&own),
        listed.map(|(did, may)| (did.to_owned(), may)).into()
    );
    assert_eq!(
        w.paths(ALICE, &own),
        [BOB, CAROL, "did:web:localhost:2583"].map(member_path)
    );
    assert_eq!(
        published(&w, &own, &member_path("did:web:localhost:2583")),
        r#"{"read":true,"$type":"com.atproto.memberspace.member","write":false}"#
    );

    // As they are read back, all or from one of them on.
    let list = |after: Option<&str>, most: usize| {
        let mut found = Vec::new();
        w.store
            .space_members(&w.hosted(&own), after, &mut |did, may| {
                found.push((did.to_owned(), may));
                found.len() < most
            })
            .unwrap();
        found
    };
    assert_eq!(
        list(None, 9),
        listed.map(|(did, may)| (did.to_owned(), may))
    );
    assert_eq!(list(None, 1).len(), 1);
    assert_eq!(list(Some(BOB), 1), [(CAROL.to_owned(), WRITES)]);
    assert_eq!(list(Some(local), 9), []);

    w.put_members(&own, &[(CAROL, READS)], START + 1);
    assert_eq!(w.members(&own)[CAROL], READS);
    assert!(published(&w, &own, &member_path(CAROL)).contains(r#""write":false"#));

    // Somebody who is not on it is passed over.
    let before = w.hosted(&own).rev;
    let changed = w
        .store
        .space_members_remove(&w.hosted(&own), &[did(DAVE), did(local)], START + 2)
        .unwrap();
    check_steps(&w, &own, before, &changed);
    assert_eq!(w.members(&own).len(), 2);
    assert_eq!(w.paths(ALICE, &own), [BOB, CAROL].map(member_path));
    let changed = w
        .store
        .space_members_remove(&w.hosted(&own), &[did(DAVE), did(local)], START + 3)
        .unwrap();
    assert_eq!(changed, Changed::default());
}

/// Whoever reads the log of the authority's repo, or listens, sees what was done
/// in the order in which it was asked for, and not in that of the DIDs.
#[test]
fn members_are_put_and_taken_off_in_the_order_they_are_named() {
    let w = world("authority-order");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED_ONLY, START);
    for who in [CAROL, DAVE] {
        w.wrote(&own, who, START).unwrap();
    }
    w.write(&w.bob, &own, START);
    let of_the_last = |w: &World| -> Vec<String> {
        let disk = on_disk(&w.conn, ALICE, &own).unwrap();
        let last = disk.ops.iter().filter(|op| op.0 == disk.rev);
        last.map(|op| op.2.clone()).collect()
    };
    let out = |changed: &Changed| -> Vec<String> {
        changed.removed.iter().map(|(did, _)| did.clone()).collect()
    };

    // Dave is where he is named first, with what is said of him last.
    let before = w.hosted(&own).rev;
    let changed = w
        .store
        .space_members_put(
            &w.hosted(&own),
            &[
                (did(DAVE), WRITES),
                (did(ALICE), WRITES),
                (did(CAROL), READS),
                (did(DAVE), READS),
                (did(BOB), WRITES),
            ],
            START + 1,
        )
        .unwrap();
    check_steps(&w, &own, before, &changed);
    assert_eq!(out(&changed), [DAVE, CAROL]);
    assert_eq!(of_the_last(&w), [DAVE, ALICE, CAROL, BOB].map(member_path));
    assert_eq!(w.members(&own)[DAVE], READS);

    let changed = w
        .store
        .space_members_remove(
            &w.hosted(&own),
            &[did(DAVE), did(BOB), did(ALICE), did(BOB)],
            START + 2,
        )
        .unwrap();
    assert_eq!(out(&changed), [BOB]);
    assert_eq!(of_the_last(&w), [DAVE, BOB, ALICE].map(member_path));
}

#[test]
fn only_a_space_with_a_list_has_members() {
    let w = world("authority-mismatch");
    for (n, json) in [PERSONAL, MANAGED].iter().enumerate() {
        let hosted = w.create(&uri(ALICE, &format!("s{n}")), json, START);
        let put = w
            .store
            .space_members_put(&hosted, &[(did(BOB), WRITES)], START);
        assert!(matches!(put, Err(SpaceError::PolicyMismatch)), "{json}");
        let removed = w.store.space_members_remove(&hosted, &[did(BOB)], START);
        assert!(matches!(removed, Err(SpaceError::PolicyMismatch)), "{json}");
    }
    assert_eq!(w.count("space_member"), 0);

    // What counts is the policy the space has, not the one it was read with.
    let own = uri(ALICE, "own");
    let stale = w.create(&own, MEMBERS, START);
    w.store
        .space_update(&stale, &policy(MANAGED), START)
        .unwrap();
    let put = w
        .store
        .space_members_put(&stale, &[(did(BOB), WRITES)], START);
    assert!(matches!(put, Err(SpaceError::PolicyMismatch)));
}

/// A member has a key of their own to be published and archived under. A DID
/// that has none would be lost on the way.
#[test]
fn a_did_that_cannot_be_published_cannot_be_a_members() {
    let w = world("authority-key");
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    let long = format!("did:web:{}", "a".repeat(505));
    for bad in [&*long, "did:web:a.test%3A1:path", "did:web:a.test:80"] {
        let put = w.store.space_members_put(
            &w.hosted(&own),
            &[(did(BOB), WRITES), (did(bad), WRITES)],
            START,
        );
        assert!(
            matches!(&put, Err(SpaceError::BadMember(named)) if named == bad),
            "{put:?}"
        );
    }
    assert!(w.members(&own).is_empty());
    w.put_members(&own, &[(&long[..512], WRITES)], START);
}

#[test]
fn a_list_of_members_has_an_end() {
    let w = world("authority-full");
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    w.conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?2)
             INSERT INTO space_member (space, did, read, write)
             SELECT ?1, 'did:web:n' || i || '.test', 1, 1 FROM n",
            (w.id(&own), MAX_MEMBERS - 1),
        )
        .unwrap();
    w.put_members(&own, &[(BOB, WRITES)], START);
    let one_more = w
        .store
        .space_members_put(&w.hosted(&own), &[(did(CAROL), WRITES)], START);
    assert!(matches!(one_more, Err(SpaceError::TooMany(Bound::Members))));
    assert_eq!(w.count("space_member"), MAX_MEMBERS);
    // One that is on it can still be changed.
    w.put_members(&own, &[(BOB, READS)], START);
}

#[test]
fn a_member_who_may_not_write_any_more_is_no_writer() {
    let w = world("authority-out");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.put_members(
        &own,
        &[
            (ALICE, WRITES),
            (BOB, WRITES),
            (CAROL, WRITES),
            (DAVE, WRITES),
        ],
        START,
    );
    w.write(&w.bob, &own, START + 1);
    w.wrote(&own, CAROL, START + 2).unwrap();
    assert_eq!(w.live(&own), [ALICE, BOB, CAROL]);

    // Bob wrote, and Dave did not. The authority stays, whatever it says of
    // itself.
    let before = w.hosted(&own).rev;
    let changed = w
        .store
        .space_members_remove(
            &w.hosted(&own),
            &[did(ALICE), did(DAVE), did(BOB)],
            START + 3,
        )
        .unwrap();
    check_steps(&w, &own, before, &changed);
    let out: Vec<&str> = changed.removed.iter().map(|(did, _)| &**did).collect();
    assert_eq!(out, [BOB]);
    assert_eq!(w.live(&own), [ALICE, CAROL]);
    let row = &w.writers(&own)[BOB];
    assert_eq!(row.space_rev, changed.removed[0].1.rev);
    assert_eq!(row.removed, Some(START as i64 + 3));
    assert_eq!(w.members(&own).into_keys().collect::<Vec<_>>(), [CAROL]);

    // The same for one who stays on the list and may only read.
    let before = w.hosted(&own).rev;
    let changed = w
        .store
        .space_members_put(
            &w.hosted(&own),
            &[(did(ALICE), READS), (did(CAROL), READS)],
            START + 4,
        )
        .unwrap();
    check_steps(&w, &own, before, &changed);
    assert_eq!(changed.removed.len(), 1);
    assert_eq!(changed.removed[0].0, CAROL);
    assert_eq!(w.live(&own), [ALICE]);
    // Once out, they are not taken out again.
    let changed = w
        .store
        .space_members_put(&w.hosted(&own), &[(did(CAROL), READS)], START + 5)
        .unwrap();
    assert_eq!(changed.removed, []);
}

#[test]
fn a_writer_who_is_not_on_the_list_is_not_taken_out_with_a_member() {
    let w = world("authority-stranger");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.write(&w.bob, &own, START);
    let changed = w
        .store
        .space_members_remove(&w.hosted(&own), &[did(BOB)], START + 1)
        .unwrap();
    assert_eq!(changed, Changed::default());
    assert_eq!(w.live(&own), [BOB]);
}

#[test]
fn a_deleted_space_leaves_its_revision_and_what_others_wrote() {
    let w = world("authority-delete");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.put_members(&own, &[(BOB, WRITES)], START);
    w.write(&w.alice, &own, START + 1);
    w.write(&w.bob, &own, START + 1);
    let before = w.hosted(&own);
    let repo = on_disk(&w.conn, ALICE, &own).unwrap().rev;

    w.store.space_delete(&before, START + 2).unwrap();
    let hosted = w.hosted(&own);
    assert_eq!(
        hosted.standing,
        Standing::Deleted {
            at_micros: START + 2,
            personal: false
        }
    );
    assert_eq!((w.count("space_member"), w.count("space_writer")), (0, 0));
    assert_eq!(w.paths(ALICE, &own), [""; 0]);
    assert!(on_disk(&w.conn, ALICE, &own).unwrap().rev > repo);
    assert_eq!(w.count("space_spare"), 0);
    assert_eq!(w.paths(BOB, &own), ["com.example.note/a"]);
    // Nobody is owed word of the authority's emptied repo.
    assert_eq!(w.owed(), []);

    // Once more is nothing, also with what was read before.
    w.store.space_delete(&hosted, START + 9).unwrap();
    w.store.space_delete(&before, START + 9).unwrap();
    assert_eq!(w.hosted(&own), hosted);

    // To everything else there is no such space.
    let stale = &before;
    let refused = |result: Result<Changed, SpaceError>| {
        assert!(matches!(result, Err(SpaceError::NoSpace)), "{result:?}");
    };
    refused(w.store.space_update(stale, &policy(OPEN), START + 3));
    refused(
        w.store
            .space_members_put(stale, &[(did(BOB), WRITES)], START + 3),
    );
    refused(w.store.space_members_remove(stale, &[did(BOB)], START + 3));
    assert!(matches!(
        w.store.space_writer_remove(stale, did(BOB), START + 3),
        Err(SpaceError::NoSpace)
    ));

    // Bob still can write in it, and is told nothing.
    let done = w.write(&w.bob, &own, START + 4);
    assert_eq!((done.told, done.step), (true, None));
    assert_eq!(w.count("space_writer"), 0);
}

/// The authority's repo goes with its space, to all who ask for it. What others
/// have written in it is theirs, and stays to be read and to be taken along.
#[test]
fn an_authority_has_no_repo_in_a_space_it_has_deleted() {
    let w = world("authority-headless");
    let (own, far) = (uri(ALICE, "own"), uri(FAR, "far"));
    let head = |who, uri: &str| w.store.space_head(who, space(uri)).unwrap();
    w.create(&own, LISTED, START);
    w.write(&w.bob, &own, START + 1);
    w.write(&w.alice, &far, START + 1);
    let before = head(&w.alice, &own).unwrap().rev;
    let bobs = head(&w.bob, &own);
    assert!(bobs.is_some());

    w.store.space_delete(&w.hosted(&own), START + 2).unwrap();
    assert_eq!(head(&w.alice, &own), None);
    assert_eq!(head(&w.bob, &own), bobs);
    assert!(head(&w.alice, &far).is_some());

    // Made again, it has one with the first thing written in it, and that is at
    // a later revision than any there was.
    w.create(&own, LISTED, START);
    assert!(head(&w.alice, &own).unwrap().rev > before);

    // One that has moved away with its space is still here to be read.
    w.store.deactivate(ALICE, START + 3).unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert!(head(&w.alice, &own).is_some());
}

/// Somebody who follows the space across its deletion finds that they missed
/// something, and does not find revisions they have seen used again.
#[test]
fn a_space_that_is_made_again_goes_on_from_where_it_was() {
    let w = world("authority-again");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.put_members(&own, &[(BOB, WRITES)], START);
    w.write(&w.bob, &own, START + 1);
    let last = w.hosted(&own).rev.unwrap();
    let repo = on_disk(&w.conn, ALICE, &own).unwrap().rev;
    w.store.space_delete(&w.hosted(&own), START + 2).unwrap();

    // By a clock that has gone back meanwhile.
    let made = w
        .store
        .space_create(&w.alice, space(&own), &policy(LISTED), START - 1_000)
        .unwrap();
    let step = made.repo.as_ref().unwrap().step.unwrap();
    assert!(step.prev.unwrap() > last, "the step in between is missed");
    assert!(step.rev > step.prev.unwrap());
    assert!(on_disk(&w.conn, ALICE, &own).unwrap().rev > repo);
    assert_eq!(w.live(&own), [ALICE]);
    assert!(w.members(&own).is_empty());
    assert_eq!(w.paths(ALICE, &own), [POLICY_PATH]);
    assert_eq!(w.hosted(&own).policy(), Some(&policy(LISTED)));
}

/// A space nobody ever wrote in has no revision, and a deletion gives it none.
#[test]
fn a_space_without_writers_is_deleted_without_a_step() {
    let w = world("authority-empty");
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    w.store.space_delete(&w.hosted(&own), START).unwrap();
    assert_eq!(w.hosted(&own).rev, None);
}

#[test]
fn who_is_told_that_a_space_was_deleted() {
    let w = world("authority-tomb");
    let (own, diary) = (uri(ALICE, "own"), uri(ALICE, "diary"));
    let tells = |uri: &str, who: Option<&str>, now: u64| {
        w.store
            .space_tells_deleted(&w.hosted(uri), who.map(|who| Did::new(who).unwrap()), now)
            .unwrap()
    };
    w.create(&own, MEMBERS, START);
    w.create(&diary, PERSONAL, START);
    assert!(!tells(&own, Some(ALICE), START));
    w.listen(&own, ("https://app.test/", FAR), START + HOUR, START)
        .unwrap();
    for uri in [&own, &diary] {
        w.store.space_delete(&w.hosted(uri), START).unwrap();
    }

    for who in [None, Some(BOB), Some(ALICE)] {
        assert!(tells(&own, who, START + 1), "{who:?}");
        // That somebody had a space for themselves alone is theirs to know.
        assert_eq!(tells(&diary, who, START + 1), who == Some(ALICE), "{who:?}");
    }
    let end = START + TELL_DELETED_MICROS;
    assert!(tells(&diary, Some(ALICE), end - 1));
    assert!(!tells(&diary, Some(ALICE), end));

    // A service that has still to be told may ask to make sure.
    assert!(tells(&own, None, end));
    let owed = w.owed();
    assert_eq!(owed.len(), 1);
    w.store
        .space_outcome(&owed[0], solarpds_store::space::Outcome::Told, end)
        .unwrap();
    assert!(tells(&own, None, end - 1));
    assert!(!tells(&own, None, end));
}

/// An account that has moved away takes its spaces with it. Until then they
/// stay as they are, and an account that is not active changes nothing.
#[test]
fn an_account_that_is_not_active_changes_nothing_of_its_spaces() {
    let w = world("authority-inactive");
    let own = uri(ALICE, "own");
    let hosted = w.create(&own, MEMBERS, START);
    w.store.deactivate(ALICE, START).unwrap();
    let refused = |result: Result<(), SpaceError>| {
        assert!(
            matches!(result, Err(SpaceError::Write(WriteError::Deactivated))),
            "{result:?}"
        );
    };
    let now = START + 1;
    refused(
        w.store
            .space_update(&hosted, &policy(OPEN), now)
            .map(|_| ()),
    );
    let members = [(did(BOB), WRITES)];
    refused(
        w.store
            .space_members_put(&hosted, &members, now)
            .map(|_| ()),
    );
    refused(
        w.store
            .space_writer_remove(&hosted, did(BOB), now)
            .map(|_| ()),
    );
    refused(w.store.space_delete(&hosted, now));
    assert_eq!(w.hosted(&own), hosted);
}
