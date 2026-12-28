//! Taking a repo and a space in from another server, and giving a space to
//! one, over real connections: who may, in which order what is wrong is said,
//! and what becomes of everyone else while an archive comes in slowly, is cut
//! off, is too large, or is one of too many.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_server::Limits;
use solarpds_space::Policy;
use solarpds_store::PowerState;
use solarpds_syntax::{SpaceRef, Tid};
use solarpds_testkit::run::patience;
use space_support::mover::{
    ALL, META, NOTE, REPO, archive, assert_taken, begin, beside, bring, bytes, earlier, give,
    hello, kept, named, notes, records, staged,
};
use space_support::oauth::{Client, now, read_reply};
use space_support::{Over, Person, Server, Session, World, by_members, start, start_with, until};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A server with one person on it, who has an app.
fn alone(limits: Limits) -> (Arc<World>, Server, Person) {
    let world = World::new();
    let ann = Person::new("ann", "pds.test");
    let server = start_with(&world, "pds.test", &[&ann], limits, &[]);
    (world, server, ann)
}

#[test]
fn a_space_and_its_repo_come_in_and_the_space_goes_out_as_it_came() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let (main, then) = (ann.space("main"), earlier());
    // Nothing is known of it before.
    assert_eq!(named(&give(&session, &main)), (400, "SpaceNotFound".into()));
    let repo = archive(&ann.did, &main, then, &notes(5, 10));
    let early = bring(&session, REPO, &repo);
    assert_eq!(named(&early), (400, "SpaceNotFound".into()));

    let (bob, cat) = ("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb", "did:web:cat.example");
    let policy = by_members(false, true);
    let writers = [(cat, then)];
    let meta = kept(&main, &policy, &[bob, cat], &writers);
    assert_taken(&bring(&session, META, &meta), "the space");
    let given = give(&session, &main);
    assert_eq!((given.status, &given.body), (200, &meta));
    assert_eq!(
        given.header("content-type"),
        Some("application/vnd.dasl.star")
    );
    assert_eq!(given.header("access-control-allow-origin"), Some("*"));

    assert_taken(&bring(&session, REPO, &repo), "the repo");
    assert_eq!(records(&server, &ann, &main), Some(notes(5, 10)));
    let store = server.store();
    let head = store
        .space_head(&server.account(&ann), SpaceRef::new(&main).unwrap())
        .unwrap()
        .unwrap();
    assert!(head.rev > then);
    // The authority is one of the space's writers from then on.
    let with_ann = give(&session, &main).body;
    assert!(with_ann.len() > meta.len());

    // Again, with less in both: what was there is replaced and not added to.
    let one = [(cat, then)];
    assert_taken(
        &bring(&session, META, &kept(&main, &policy, &[cat], &one)),
        "again",
    );
    let repo = archive(&ann.did, &main, then, &notes(2, 3));
    assert_taken(&bring(&session, REPO, &repo), "again");
    assert_eq!(records(&server, &ann, &main), Some(notes(2, 3)));
    assert!(give(&session, &main).body.len() < with_ann.len());
    // A repo in somebody else's space needs nothing here.
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let repo = archive(&ann.did, far, then, &notes(3, 3));
    assert_taken(&bring(&session, REPO, &repo), "elsewhere");
    assert_eq!(records(&server, &ann, far), Some(notes(3, 3)));

    // Of a space that its authority has deleted there is nothing to give, and
    // its repo does not come back without it.
    let hosted = store.hosted_space(SpaceRef::new(&main).unwrap());
    let hosted = hosted.unwrap().unwrap();
    store.space_delete(&hosted, now() * 1_000_000).unwrap();
    assert_eq!(named(&give(&session, &main)), (400, "SpaceNotFound".into()));
    let repo = archive(&ann.did, &main, then, &notes(2, 3));
    let gone = bring(&session, REPO, &repo);
    assert_eq!(named(&gone), (400, "SpaceNotFound".into()));
    assert_eq!(records(&server, &ann, &main), None);
    // Nor is anything of it there once the space is made again.
    let (account, space) = (server.account(&ann), SpaceRef::new(&main).unwrap());
    store
        .space_create(&account, space, &Policy::Personal, now() * 1_000_000)
        .unwrap();
    assert_eq!(records(&server, &ann, &main), Some(notes(0, 0)));
    assert_eq!(beside(&server), ["s.db"]);
}

/// What is wrong is said in the order the reference says it in: first of the
/// archive, then whose it is, then what the app may do, and last of the space.
#[test]
fn what_is_wrong_is_said_in_one_order() {
    let (_world, server, ann) = alone(Limits::default());
    let main = ann.space("main");
    let other = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
    let theirs = format!("at:space/{other}/com.example.room/main");
    let few = notes(3, 5);
    let spoiled = |mut whole: Vec<u8>| {
        let at = whole.len() - 12;
        whole[at] ^= 1;
        whole
    };
    let scope = |more: &str| format!("atproto space:com.example.room?authority=*{more}");
    let missing = |more: &str| {
        let own = format!(
            "space:com.example.room?authority={}&skey=main{more}",
            ann.did
        );
        format!("Missing required scope \"{own}\"")
    };
    let ask = |session: &Session<'_>, method: &str, body: &[u8]| {
        let reply = bring(session, method, body);
        let (status, name) = named(&reply);
        let message = reply.json()["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        (status, name, message)
    };
    let nobody = Client::public(2);
    let session = server.sign_in(&ann, &nobody, "atproto");

    // Of a repo, for an app that may do nothing.
    let refused = |body: &[u8]| ask(&session, REPO, body);
    assert_eq!(refused(b"nonsense").1, "InvalidRepoFile");
    let his = archive(other, &main, earlier(), &few);
    assert_eq!(refused(&spoiled(his.clone())).1, "InvalidRepoFile");
    assert_eq!(refused(&his[..his.len() - 1]).1, "InvalidRepoFile");
    assert_eq!(refused(&his).1, "RepoMismatch");
    let hers = archive(&ann.did, &main, earlier(), &few);
    assert_eq!(refused(&spoiled(hers.clone())).1, "InvalidRepoFile");
    let lacks = refused(&hers);
    let want = missing("&action=read");
    assert_eq!(lacks, (403, "ScopeMissingError".into(), want));

    // It takes all of these, in this order.
    let steps = [
        ("&action=read", "&collection=*&action=create"),
        (
            "&collection=*&action=read&action=create",
            "&collection=*&action=update",
        ),
        (
            "&collection=*&action=read&action=create&action=update",
            "&collection=*&action=delete",
        ),
    ];
    for (n, (has, lacks)) in (10..).zip(steps) {
        let app = Client::public(n);
        let session = server.sign_in(&ann, &app, &scope(has));
        let want = (403, "ScopeMissingError".into(), missing(lacks));
        assert_eq!(ask(&session, REPO, &hers), want, "{has}");
    }
    // Leave for one collection is not leave for all of them.
    let app = Client::public(3);
    let all = "&action=read&action=create&action=update&action=delete";
    let some = format!("&collection={NOTE}{all}");
    let session = server.sign_in(&ann, &app, &scope(&some));
    assert_eq!(ask(&session, REPO, &hers).1, "ScopeMissingError");
    // And with all of it, the space is not there.
    let app = Client::public(4);
    let every = format!("&collection=*{all}");
    let session = server.sign_in(&ann, &app, &scope(&every));
    let gone = ask(&session, REPO, &hers);
    assert_eq!((gone.0, gone.1.as_str()), (400, "SpaceNotFound"));
    assert_eq!(
        ask(&session, REPO, &spoiled(hers.clone())).1,
        "InvalidRepoFile"
    );

    // Of a space.
    let policy = by_members(true, true);
    let hers = kept(&main, &policy, &[other], &[]);
    let his = kept(&theirs, &policy, &[other], &[]);
    let unknown = |mut whole: Vec<u8>| {
        // Another letter in the name of the policy's type.
        let name = b"com.atproto.memberspace.policy";
        let at = whole.windows(name.len()).position(|w| w == name).unwrap();
        whole[at + 12] ^= 1;
        whole
    };
    let nobody = Client::public(2);
    let session = server.sign_in(&ann, &nobody, "atproto");
    assert_eq!(ask(&session, META, b"nonsense").1, "InvalidSpaceMeta");
    let short = &his[..his.len() - 1];
    assert_eq!(ask(&session, META, short).1, "InvalidSpaceMeta");
    let lacks = ask(&session, META, &unknown(hers.clone()));
    // The least that would do, and an app that manages may look as well.
    let want = missing("&action=read_self&manage=create");
    assert_eq!(lacks, (403, "ScopeMissingError".into(), want));
    let app = Client::public(5);
    let session = server.sign_in(&ann, &app, &scope("&manage=create"));
    let not = ask(&session, META, &unknown(his.clone()));
    assert_eq!((not.0, not.1.as_str()), (400, "NotAuthorized"));
    let want = missing("&action=read_self&manage=update");
    let lacks = ask(&session, META, &unknown(hers.clone()));
    assert_eq!(lacks, (403, "ScopeMissingError".into(), want));
    let app = Client::public(6);
    let session = server.sign_in(&ann, &app, &scope("&manage=create&manage=update"));
    let not = ask(&session, META, &unknown(hers.clone()));
    assert_eq!((not.0, not.1.as_str()), (400, "UnsupportedPolicy"));
    // One whose rest is no good is not a matter of its policy.
    let bad = unknown(hers.clone());
    let bad = ask(&session, META, &bad[..bad.len() - 1]);
    assert_eq!(bad.1, "InvalidSpaceMeta");
    assert_eq!(ask(&session, META, &his).1, "NotAuthorized");

    // Of what is given out.
    let nobody = Client::public(2);
    let session = server.sign_in(&ann, &nobody, "atproto");
    let give = |session: &Session<'_>, space: &str| named(&give(session, space));
    assert_eq!(give(&session, "main"), (400, "InvalidRequest".into()));
    assert_eq!(give(&session, &main), (403, "ScopeMissingError".into()));
    assert_eq!(give(&session, &theirs), (403, "ScopeMissingError".into()));
    let app = Client::public(7);
    let session = server.sign_in(&ann, &app, &scope("&action=read_self"));
    assert_eq!(give(&session, &theirs), (400, "NotAuthorized".into()));
    assert_eq!(give(&session, &main), (400, "SpaceNotFound".into()));
    // Nothing of all this was kept.
    assert_eq!(records(&server, &ann, &main), None);
    assert_eq!(beside(&server), ["s.db"]);
}

/// A moving account is not active and its identity names another server's key,
/// so that its spaces cannot be on.
#[test]
fn an_account_that_is_not_active_and_whose_spaces_are_not_on_moves_all_the_same() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    server.deactivate(&ann);
    let account = server.account(&ann);
    let elsewhere = ann.with_key(ann.key.curve(), 9).document();
    let mut elsewhere = elsewhere.to_string();
    elsewhere = elsewhere.replace("#atproto_kem", "#other_kem");
    let document = solarpds_drisl::from_json(elsewhere.as_bytes()).unwrap();
    let mut encoded = Vec::new();
    assert!(document.encode(&mut encoded));
    let store = server.store();
    store
        .set_identity(&ann.did, Some(&ann.handle), &encoded, now() * 1_000_000)
        .unwrap();
    assert!(!store.spaces_on(&account).unwrap());

    let main = ann.space("main");
    let meta = kept(&main, &by_members(true, false), &[], &[]);
    assert_taken(&bring(&session, META, &meta), "the space");
    let repo = archive(&ann.did, &main, earlier(), &notes(4, 4));
    assert_taken(&bring(&session, REPO, &repo), "the repo");
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let repo = archive(&ann.did, far, earlier(), &notes(1, 4));
    assert_taken(&bring(&session, REPO, &repo), "elsewhere");
    assert_eq!(give(&session, &main).status, 200);
    // The far space's host hears of it once the account is active, and not
    // before.
    assert_eq!(store.space_owed(9).unwrap().len(), 0);
    store.activate(&ann.did, now() * 1_000_000).unwrap();
    assert_eq!(store.space_owed(9).unwrap().len(), 1);
}

/// An authority that moved away took its space along, and left what it had written
/// in it. Whoever brings the space back with other members has it empty, unless the
/// repo is brought as well.
#[test]
fn a_space_that_comes_without_its_repo_has_nothing_from_before_in_it() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let (main, account) = (ann.space("main"), server.account(&ann));
    let (bob, cat) = ("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb", "did:web:cat.example");
    let policy = by_members(false, true);
    assert_taken(
        &bring(&session, META, &kept(&main, &policy, &[bob], &[])),
        "the space",
    );
    let repo = archive(&ann.did, &main, earlier(), &notes(4, 4));
    assert_taken(&bring(&session, REPO, &repo), "the repo");
    server.deactivate(&ann);
    let store = server.store();
    store.spaces_left(&account).unwrap();
    let space = SpaceRef::new(&main).unwrap();
    assert!(store.hosted_space(space).unwrap().is_none());
    assert_eq!(records(&server, &ann, &main), Some(notes(4, 4)));

    let meta = kept(&main, &policy, &[cat], &[]);
    assert_taken(&bring(&session, META, &meta), "with another in it");
    store.activate(&ann.did, now() * 1_000_000).unwrap();
    assert_eq!(records(&server, &ann, &main), Some(notes(0, 0)));
    // Brought again it is as it was, and stays so when only the members come.
    assert_taken(&bring(&session, REPO, &repo), "the repo");
    assert_taken(&bring(&session, META, &meta), "again");
    assert_eq!(records(&server, &ann, &main), Some(notes(4, 4)));
}

#[test]
fn an_archive_that_is_cut_off_or_no_good_leaves_nothing_behind() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let before = notes(2, 2);
    let small = archive(&ann.did, far, earlier(), &before);
    assert_taken(&bring(&session, REPO, &small), "the first");
    // Enough for several batches.
    let whole = archive(&ann.did, far, earlier(), &notes(2_000, 400));
    let same = |what: &str| {
        assert_eq!(records(&server, &ann, far), Some(before.clone()), "{what}");
        assert_eq!(staged(&server), 0, "{what}");
        assert_eq!(beside(&server), ["s.db"], "{what}");
    };

    // Not all of it, though the request says that this is all.
    for len in [0, 1, 40, 400, whole.len() / 2, whole.len() - 1] {
        let refused = bring(&session, REPO, &whole[..len]);
        assert_eq!(refused.status, 400, "{len}");
        same(&format!("cut at {len}"));
    }
    // Every so many bytes one that is another.
    for at in (0..whole.len()).step_by(whole.len() / 23) {
        let mut spoiled = whole.clone();
        spoiled[at] ^= 0x10;
        let refused = bring(&session, REPO, &spoiled);
        let name = named(&refused);
        assert!(
            name == (400, "InvalidRepoFile".into()) || name == (400, "RepoMismatch".into()),
            "{at}: {name:?}"
        );
        same(&format!("another byte at {at}"));
    }
    // The connection ends in the middle, and there is nobody to answer.
    // Also where the archive is whole and more was to come: whoever sent it did
    // not finish, and does not hear that it was taken.
    let all = whole.len();
    for (part, said) in [(0, all), (all / 3, all), (all - 1, all), (all, all + 9)] {
        let mut stream = begin(&session, REPO, Some(said as u64));
        stream.write_all(&whole[..part]).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        assert_eq!(String::from_utf8_lossy(&answer), "", "{part}");
        same(&format!("ended at {part}"));
    }
    // Each of those had one of the places, and has given it back.
    assert_taken(&bring(&session, REPO, &whole), "all of it");
    assert_eq!(records(&server, &ann, far), Some(notes(2_000, 400)));
    assert_eq!(staged(&server), 0);
}

#[test]
fn a_body_larger_than_is_taken_is_refused_before_it_comes_or_where_it_goes_over() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    hello(&session);
    let limits = [(REPO, 128 * 1024 * 1024), (META, 4 * 1024 * 1024u64)];
    for (method, most) in limits {
        // Nothing of it has been sent, and it is refused.
        let mut stream = begin(&session, method, Some(most + 1));
        let refused = session.app.heed(read_reply(&mut stream, false));
        assert_eq!(named(&refused), (413, "PayloadTooLarge".into()));
    }
    // One that does not say how much there is of it.
    let mut stream = begin(&session, META, None);
    let piece = vec![0u8; 1024 * 1024];
    for _ in 0..5 {
        let sent = write!(stream, "{:x}\r\n", piece.len())
            .and_then(|()| stream.write_all(&piece))
            .and_then(|()| stream.write_all(b"\r\n"));
        if sent.is_err() {
            break;
        }
        until("what has come is in a file with a name", || {
            beside(&server) == ["s.db"]
        });
    }
    let refused = read_reply(&mut stream, false);
    assert_eq!(named(&refused), (413, "PayloadTooLarge".into()));
    // One of just the size a space may have is read, and is no archive.
    let most = vec![0u8; 4 * 1024 * 1024];
    let read = bring(&session, META, &most);
    assert_eq!(named(&read), (400, "InvalidSpaceMeta".into()));
}

/// Whoever sends slowly keeps a place and nothing else: not the store, not the
/// other places for archives, and not a file anybody could find.
#[test]
fn slow_senders_keep_no_one_waiting_and_a_third_archive_is_told_to_come_back() {
    let world = World::new();
    let people: Vec<Person> = ["ann", "bea", "cat"]
        .into_iter()
        .map(|name| Person::new(name, "pds.test"))
        .collect();
    let all: Vec<&Person> = people.iter().collect();
    let server = start(&world, "pds.test", &all);
    let apps: Vec<Client> = (1..4).map(Client::public).collect();
    let sessions: Vec<Session<'_>> = all
        .iter()
        .zip(&apps)
        .map(|(person, app)| server.sign_in(person, app, ALL))
        .collect();
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room";
    let whole = |of: usize, n: usize| {
        let space = format!("{far}/s{n}");
        archive(&people[of].did, &space, earlier(), &notes(20, 100))
    };
    // Two each of two people, half sent.
    let half = |of: usize, n: usize| {
        let body = whole(of, n);
        let mut stream = begin(&sessions[of], REPO, Some(body.len() as u64));
        stream.write_all(&body[..body.len() / 2]).unwrap();
        (of, stream, body)
    };
    let mut slow = Vec::new();
    for of in [0, 1] {
        hello(&sessions[of]);
        let mut both = [half(of, 0), half(of, 1)];
        // They are at it once a third of the same person's is refused.
        let began = Instant::now();
        loop {
            let refused = bring(&sessions[of], REPO, &whole(of, 2));
            if refused.status != 200 {
                assert_eq!(named(&refused), (503, "ServiceUnavailable".into()));
                assert!(refused.header("retry-after").is_some());
                break;
            }
            // The third can have come before one of the two and had its place.
            // That one is answered then, and is begun again.
            for (n, one) in both.iter_mut().enumerate() {
                one.1.set_nonblocking(true).unwrap();
                if one.1.peek(&mut [0]).is_ok() {
                    *one = half(of, n);
                }
                one.1.set_nonblocking(false).unwrap();
            }
            assert!(began.elapsed() < patience(), "all are taken");
        }
        slow.extend(both);
    }
    let refused = bring(&sessions[2], REPO, &whole(2, 0));
    assert_eq!(named(&refused), (503, "ServiceUnavailable".into()));
    // Everything else goes on, for them too.
    let began = Instant::now();
    assert_eq!(beside(&server), ["s.db"]);
    server.write(
        &people[0],
        &format!("{far}/other"),
        &format!("{NOTE}/a"),
        &json!({"$type": NOTE}),
    );
    for session in &sessions {
        let answer = give(session, &people[0].space("none"));
        assert_eq!(answer.status, 400);
    }
    assert!(began.elapsed() < Duration::from_secs(5));
    // And each of them is taken once the rest has come.
    for (of, mut stream, body) in slow {
        stream.write_all(&body[body.len() / 2..]).unwrap();
        let taken = sessions[of].app.heed(read_reply(&mut stream, false));
        assert_taken(&taken, "a slow one");
    }
    assert_taken(&bring(&sessions[2], REPO, &whole(2, 0)), "another's");
    for of in [0, 1] {
        for n in [0, 1] {
            let there = records(&server, &people[of], &format!("{far}/s{n}"));
            assert_eq!(there, Some(notes(20, 100)));
        }
    }
}

/// A large repo is taken in while others read and write. What each of them
/// waits is printed, and is held to what a person would still not notice, with
/// room for a machine that is busy with other tests.
#[test]
fn others_are_served_while_fifty_mebibytes_come_in() {
    let world = World::new();
    let (ann, bea) = (
        Person::new("ann", "pds.test"),
        Person::new("bea", "pds.test"),
    );
    let server = start(&world, "pds.test", &[&ann, &bea]);
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let password = server.app_password(&bea);
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let whole = archive(&ann.did, far, earlier(), &notes(13_000, 4_000));
    assert!(whole.len() > 50 * 1024 * 1024, "{}", whole.len());

    let done = AtomicBool::new(false);
    let (reads, writes, took) = std::thread::scope(|threads| {
        let others = threads.spawn(|| {
            let (mut reads, mut writes) = (Vec::new(), Vec::new());
            let kind = format!("{password}Content-Type: application/json\r\n");
            while !done.load(Ordering::SeqCst) {
                // An account has 1,666 posts for an hour, and a slow machine is at this for long:
                // there is a pause after each, and where that is not enough it goes on reading.
                if writes.len() < 1_500 {
                    let began = Instant::now();
                    let post = json!({"$type": "app.bsky.feed.post", "text": "meanwhile",
                        "createdAt": "2026-12-01T00:00:00.000Z"});
                    let input = json!({"repo": bea.did, "collection": "app.bsky.feed.post",
                        "record": post});
                    let method = "com.atproto.repo.createRecord";
                    let wrote = server.ask("POST", method, &kind, &input.to_string());
                    assert_eq!(wrote.status, 200, "{}", wrote.text());
                    writes.push(began.elapsed());
                }
                let began = Instant::now();
                let list = format!(
                    "com.atproto.repo.listRecords?repo={}&collection=app.bsky.feed.post&limit=5",
                    bea.did
                );
                assert_eq!(server.ask("GET", &list, "", "").status, 200);
                reads.push(began.elapsed());
                std::thread::sleep(Duration::from_millis(20));
            }
            (reads, writes)
        });
        let over = Over(&done);
        let began = Instant::now();
        let taken = bring(&session, REPO, &whole);
        let took = began.elapsed();
        drop(over);
        assert_taken(&taken, "fifty mebibytes");
        let (reads, writes) = others.join().unwrap();
        (reads, writes, took)
    });
    let (read, write) = (reads.iter().max().unwrap(), writes.iter().max().unwrap());
    println!(
        "{} MiB in {took:?}; {} reads, at most {read:?}; {} writes, at most {write:?}",
        whole.len() >> 20,
        reads.len(),
        writes.len()
    );
    assert!(reads.len() > 10, "{}", reads.len());
    assert!(*read < Duration::from_secs(3), "{read:?}");
    assert!(*write < Duration::from_secs(3), "{write:?}");
    let count = records(&server, &ann, far).unwrap().len();
    assert_eq!((count, staged(&server)), (13_000, 0));
}

/// Somebody who ends a session means what is under way as well.
#[test]
fn a_session_that_is_ended_while_an_archive_comes_brings_nothing_in() {
    let (_world, server, ann) = alone(Limits::default());
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let main = ann.space("main");
    let repo = archive(&ann.did, far, earlier(), &notes(900, 400));
    let meta = kept(&main, &by_members(true, true), &[], &[]);
    for (method, body) in [(REPO, &repo), (META, &meta)] {
        let app = Client::public(1);
        let session = server.sign_in(&ann, &app, ALL);
        hello(&session);
        let mut stream = begin(&session, method, Some(body.len() as u64));
        stream.write_all(&body[..body.len() - 1]).unwrap();
        // It is being read once the server has all but its end.
        std::thread::sleep(Duration::from_millis(100));
        let ended = server.store().end_oauth_sessions(&server.account(&ann));
        assert_eq!(ended.unwrap().len(), 1);
        stream.write_all(&body[body.len() - 1..]).unwrap();
        let refused = read_reply(&mut stream, false);
        assert_eq!(refused.status, 401, "{}", refused.text());
    }
    assert_eq!(records(&server, &ann, far), None);
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    assert_eq!(named(&give(&session, &main)), (400, "SpaceNotFound".into()));
}

/// What is written to a repo while an archive of it is taken in would be lost
/// without a word. One write meanwhile is as good as one before.
#[test]
fn a_repo_that_is_written_to_all_the_time_is_not_replaced() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let note = json!({"$type": NOTE, "text": "meanwhile"});
    server.write(&ann, far, &format!("{NOTE}/a"), &note);
    let whole = archive(&ann.did, far, earlier(), &notes(4_000, 1_000));
    let done = AtomicBool::new(false);
    std::thread::scope(|threads| {
        threads.spawn(|| {
            let store = server.store();
            let account = server.account(&ann);
            let mut n = 0u64;
            while !done.load(Ordering::SeqCst) {
                n += 1;
                let note = bytes(&json!({"$type": NOTE, "text": format!("{n}")}));
                let write = solarpds_store::space::SpaceWrite::Put {
                    path: solarpds_syntax::RepoPath::new("com.example.note/a").unwrap(),
                    record: &note,
                };
                let space = SpaceRef::new(far).unwrap();
                store
                    .space_write(&account, space, &[write], now() * 1_000_000)
                    .unwrap();
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let _over = Over(&done);
        let refused = bring(&session, REPO, &whole);
        assert_eq!(named(&refused), (503, "ServiceUnavailable".into()));
        assert!(refused.header("retry-after").is_some());
    });
    assert_eq!(records(&server, &ann, far).unwrap().len(), 1);
    assert_eq!(staged(&server), 0);
    assert_taken(&bring(&session, REPO, &whole), "once it is quiet");
    assert_eq!(records(&server, &ann, far), Some(notes(4_000, 1_000)));
}

/// One write while the archive is taken in goes with what was there, as one a
/// moment before it would have, and whoever moves in does not hear of it.
#[test]
fn a_repo_that_is_written_to_once_meanwhile_is_replaced_all_the_same() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let whole = archive(&ann.did, far, earlier(), &notes(4_000, 1_000));
    let note = json!({"$type": NOTE, "text": "meanwhile"});
    let path = format!("{NOTE}/a");
    server.write(&ann, far, &path, &note);
    // On a machine that is busy the write may come when all is done.
    let meanwhile = (0..9).any(|_| {
        let done = AtomicBool::new(false);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                until("the archive to be on its way in", || {
                    staged(&server) != 0 || done.load(Ordering::SeqCst)
                });
                server.write(&ann, far, &path, &note);
            });
            let taken = bring(&session, REPO, &whole);
            done.store(true, Ordering::SeqCst);
            assert_taken(&taken, "though it was written to");
        });
        !records(&server, &ann, far).unwrap().contains_key(&path)
    });
    assert!(meanwhile, "no write came in time");
    assert_eq!(records(&server, &ann, far), Some(notes(4_000, 1_000)));
    assert_eq!(staged(&server), 0);
}

#[test]
fn more_than_can_be_kept_or_from_the_future_is_refused_by_a_name_that_is_no_accident() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let main = ann.space("main");
    let tomorrow = Tid::from_parts((now() + 86_400) * 1_000_000, 0).unwrap();
    let cat = "did:web:cat.example";
    let policy = by_members(true, true);
    let meta = kept(&main, &policy, &[], &[(cat, tomorrow)]);
    let refused = bring(&session, META, &meta);
    assert_eq!(named(&refused), (400, "InvalidSpaceMeta".into()));
    assert!(refused.text().contains("five minutes"));

    let many: Vec<String> = (0..10_001)
        .map(|n| format!("did:web:m{n:05}.example"))
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let refused = bring(&session, META, &kept(&main, &policy, &many, &[]));
    assert_eq!(named(&refused), (400, "InvalidRequest".into()));
    assert!(
        refused.text().contains("10000 members"),
        "{}",
        refused.text()
    );
    assert_eq!(named(&give(&session, &main)), (400, "SpaceNotFound".into()));

    // As many as there may be go in, and come out again from a file.
    let most = kept(&main, &policy, &many[..10_000], &[]);
    assert!(most.len() > 512 * 1024);
    assert_taken(&bring(&session, META, &most), "ten thousand");
    let given = give(&session, &main);
    assert!(given.status == 200 && given.body == most);
    assert_eq!(beside(&server), ["s.db"]);

    let repo = archive(&ann.did, &main, tomorrow, &notes(1, 1));
    let refused = bring(&session, REPO, &repo);
    assert_eq!(named(&refused), (400, "InvalidRepoFile".into()));
    assert!(refused.text().contains("five minutes"));
}

/// A server that is winding down while an archive comes does not take it, and
/// says when to come again.
#[test]
fn writes_that_close_while_an_archive_comes_keep_it_out() {
    let (_world, server, ann) = alone(Limits::default());
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let main = ann.space("main");
    let far = "at:space/did:plc:ffffffffffffffffffffffff/com.example.room/main";
    let repo = archive(&ann.did, far, earlier(), &notes(5, 5));
    let meta = kept(&main, &by_members(true, true), &[], &[]);
    let store = server.store();
    for (method, body) in [(REPO, &repo), (META, &meta)] {
        hello(&session);
        let mut stream = begin(&session, method, Some(body.len() as u64));
        stream.write_all(&body[..body.len() - 1]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        store
            .set_power(PowerState::WindingDown, Some(90), now() * 1_000_000)
            .unwrap();
        stream.write_all(&body[body.len() - 1..]).unwrap();
        let refused = session.app.heed(read_reply(&mut stream, false));
        assert_eq!(named(&refused), (503, "ServiceUnavailable".into()));
        assert!(refused.header("retry-after").is_some());
        // What is asked for is still given.
        let there = give(&session, &main);
        assert_eq!(named(&there), (400, "SpaceNotFound".into()));
        store
            .set_power(PowerState::Awake, None, now() * 1_000_000)
            .unwrap();
        assert_taken(&bring(&session, method, body), method);
    }
}
