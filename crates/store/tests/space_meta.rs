//! A space's own half on the move: its archive out and in, what is left here
//! when its authority goes, and what happens when it comes back.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_space::meta::{self, MetaError};
use solarpds_store::space::{
    Bound, CameFrom, Changed, MAX_MEMBERS, MAX_SPACES, MAX_WRITERS, Outcome, Owed, SameAt,
    Settings, SpaceError, nothing_written,
};
use solarpds_store::{Account, Error, PowerState};
use space_support::{ALICE, BOB, FAR, START, check_whole, space, uri};
use space_world::{
    ANYONE, CAROL, DAVE, DAY, HOUR, LISTED, MANAGED, MEMBERS, MINUTE, OPEN, PERSONAL, READS,
    WRITES, World, did, policy, rev, world,
};
use std::collections::BTreeSet;
use std::io::{Cursor, Read};

fn export(w: &World, uri: &str) -> Vec<u8> {
    let mut out = Vec::new();
    w.store.space_meta_export(&w.hosted(uri), &mut out).unwrap();
    out
}

fn import(w: &World, uri: &str, archive: &[u8], now: u64) -> Result<Changed, SpaceError> {
    w.store
        .space_meta_import(&w.alice, space(uri), &mut Cursor::new(archive), now)
}

/// An archive of a space with these writers, each with the revision of their
/// repo and of the space.
fn archive(uri: &str, json: &str, writers: &[(&str, u64, u64)]) -> Vec<u8> {
    let mut out = Vec::new();
    meta::head(space(uri), &policy(json), &mut out);
    for (who, repo_rev, space_rev) in writers {
        let writer = meta::Writer {
            did: did(who),
            repo_rev: rev(*repo_rev),
            data: [3; 32],
            space_rev: rev(*space_rev),
        };
        meta::writer(&writer, &mut out);
    }
    meta::end(&mut out);
    out
}

/// A reader that gives a few bytes at a time and is interrupted in between.
struct Slow<'a>(&'a [u8], bool);

impl Read for Slow<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.1 = !self.1;
        if self.1 {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = self.0.len().min(out.len()).min(7);
        out[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

/// The authority moves to another server, with its list, and those who write.
#[test]
fn a_space_arrives_as_it_left() {
    let (old, new) = (world("meta-old"), world("meta-new"));
    let own = uri(ALICE, "own");
    old.create(&own, LISTED, START);
    // In an order that is not that of the archive: the port's colon is written
    // plain in the key.
    let (local, longer) = ("did:web:a.test%3A2583", "did:web:a.test-b.test");
    old.put_members(
        &own,
        &[
            (local, WRITES),
            (longer, READS),
            (BOB, WRITES),
            (CAROL, WRITES),
        ],
        START,
    );
    old.write(&old.bob, &own, START + 1);
    old.wrote(&own, CAROL, START + 2).unwrap();
    old.wrote(&own, local, START + 2).unwrap();
    old.store
        .space_writer_remove(&old.hosted(&own), did(CAROL), START + 3)
        .unwrap();
    let archive = export(&old, &own);

    // The new server's clock is a little behind.
    new.store.deactivate(ALICE, START).unwrap();
    let changed = new
        .store
        .space_meta_import(
            &new.alice,
            space(&own),
            &mut Slow(&archive, false),
            START - MINUTE,
        )
        .unwrap();
    let hosted = new.hosted(&own);
    assert_eq!(hosted.policy(), Some(&policy(LISTED)));
    assert_eq!(new.members(&own), old.members(&own));
    // Of one that had been taken out it is taken along that they were.
    let mut writers = old.writers(&own);
    let mut arrived = new.writers(&own);
    let (out, came) = (
        writers.remove(CAROL).unwrap(),
        arrived.remove(CAROL).unwrap(),
    );
    assert!(out.removed.is_some() && came.removed.is_some());
    assert_eq!(
        (out.repo_rev, out.space_rev),
        (came.repo_rev, came.space_rev)
    );
    let authority = arrived.remove(ALICE).unwrap();
    writers.remove(ALICE).unwrap();
    assert_eq!(arrived, writers);

    // Its list and its policy are published here at once, and its revision is
    // later than what those who follow it have seen.
    let done = changed.repo.unwrap();
    assert_eq!(new.paths(ALICE, &own), old.paths(ALICE, &own));
    assert_eq!(
        (authority.repo_rev, &*authority.data),
        (done.rev, &done.data[..])
    );
    let step = done.step.unwrap();
    assert!(step.prev.unwrap() > writers[BOB].space_rev);
    assert!(step.prev.unwrap() > rev(START));
    assert_eq!(hosted.rev, Some(step.rev));

    // And could go on from here to the next, with nothing lost.
    let again = export(&new, &own);
    let third = world("meta-third");
    import(&third, &own, &again, START).unwrap();
    assert_eq!(third.members(&own), old.members(&own));
}

/// The archive is made and read in pieces, and there are more members and
/// writers than one has.
#[test]
fn a_large_space_goes_through_in_pieces() {
    let w = world("meta-large");
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    w.strangers(&own, 1, 3_000);
    w.conn
        .execute(
            "INSERT INTO space_member (space, did, read, write)
             SELECT space, did, 1, 0 FROM space_writer",
            [],
        )
        .unwrap();
    struct Pieces(Vec<usize>, Vec<u8>);
    impl std::io::Write for Pieces {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.push(bytes.len());
            self.1.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut out = Pieces(Vec::new(), Vec::new());
    w.store
        .space_meta_export(&w.hosted(&own), &mut out)
        .unwrap();
    assert!(out.1.len() > 500_000);
    assert!(out.0.iter().all(|size| *size < 20_000), "{:?}", out.0);

    let to = world("meta-large-to");
    import(&to, &own, &out.1, START).unwrap();
    assert_eq!(to.members(&own), w.members(&own));
    assert_eq!(to.writers(&own), w.writers(&own));
    assert_eq!(export(&to, &own), out.1);
}

#[test]
fn an_archive_that_is_refused_changes_nothing() {
    let w = world("meta-refused");
    let own = uri(ALICE, "own");
    // Before there is anything: not even the tables are made.
    let good = archive(&own, MEMBERS, &[(CAROL, START, START)]);
    assert!(matches!(
        import(&w, &own, &good[..good.len() - 1], START),
        Err(SpaceError::Meta(MetaError::Star(_)))
    ));
    assert!(w.store.hosted_space(space(&own)).unwrap().is_none());

    w.create(&own, LISTED, START);
    w.put_members(&own, &[(BOB, WRITES)], START);
    w.write(&w.bob, &own, START);
    let before = (w.hosted(&own), w.members(&own), w.writers(&own));
    let ahead = START + 5 * MINUTE;
    let mut longer = good.clone();
    longer.push(0);
    let mut bare = Vec::new();
    meta::head(space(&own), &policy(PERSONAL), &mut bare);
    meta::member(did(BOB), WRITES, &mut bare);
    meta::end(&mut bare);
    type Is = fn(&SpaceError) -> bool;
    let cases: [(&str, Vec<u8>, Is); 8] = [
        ("cut short", good[..good.len() - 1].to_vec(), |e| {
            matches!(e, SpaceError::Meta(MetaError::Star(_)))
        }),
        ("with something after it", longer, |e| {
            matches!(e, SpaceError::Meta(MetaError::Star(_)))
        }),
        ("nothing", Vec::new(), |e| {
            matches!(e, SpaceError::Meta(MetaError::Star(_)))
        }),
        ("a list the policy has not", bare, |e| {
            matches!(e, SpaceError::Meta(MetaError::State))
        }),
        (
            "another space",
            archive(&uri(ALICE, "other"), MEMBERS, &[]),
            |e| matches!(e, SpaceError::OtherSpace),
        ),
        (
            "a repo from the future",
            archive(&own, MEMBERS, &[(CAROL, ahead + 1, START)]),
            |e| matches!(e, SpaceError::FutureRev),
        ),
        (
            "a space from the future",
            archive(&own, MEMBERS, &[(CAROL, START, ahead + 1)]),
            |e| matches!(e, SpaceError::FutureRev),
        ),
        ("a repo's archive", b"CAR".to_vec(), |e| {
            matches!(e, SpaceError::Meta(MetaError::Star(_)))
        }),
    ];
    for (name, bytes, is) in cases {
        let result = import(&w, &own, &bytes, START);
        assert!(matches!(&result, Err(e) if is(e)), "{name}: {result:?}");
        let after = (w.hosted(&own), w.members(&own), w.writers(&own));
        assert_eq!(after, before, "{name}");
    }
    // A file that cannot be read to its end.
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("gone"))
        }
    }
    let result = w
        .store
        .space_meta_import(&w.alice, space(&own), &mut Broken, START);
    assert!(matches!(result, Err(SpaceError::Store(Error::Io(_)))));
    // Somebody else's space, and closed writes.
    let result = w
        .store
        .space_meta_import(&w.bob, space(&own), &mut Cursor::new(&good), START);
    assert!(matches!(result, Err(SpaceError::NotTheAuthority)));
    w.power(PowerState::WindingDown);
    let result = import(&w, &own, &good, START);
    assert!(matches!(
        result,
        Err(SpaceError::Store(Error::WritesClosed))
    ));
    w.power(PowerState::Awake);

    // Five minutes ahead is what a clock may be.
    let edge = archive(&own, MEMBERS, &[(CAROL, ahead, ahead), (DAVE, START, 1)]);
    import(&w, &own, &edge, START).unwrap();
    assert!(w.hosted(&own).rev.unwrap() > rev(ahead));
}

#[test]
fn an_archive_can_have_as_much_as_a_space_can() {
    let w = world("meta-bounds");
    let own = uri(ALICE, "own");
    let build = |members: i64, writers: i64| {
        let mut out = Vec::new();
        meta::head(space(&own), &policy(MEMBERS), &mut out);
        for n in 0..members {
            meta::member(did(&format!("did:web:n{n:05}.test")), READS, &mut out);
        }
        for n in 0..writers {
            let who = format!("did:web:n{n:05}.test");
            let writer = meta::Writer {
                did: did(&who),
                repo_rev: rev(START),
                data: [3; 32],
                space_rev: rev(START),
            };
            meta::writer(&writer, &mut out);
        }
        meta::end(&mut out);
        out
    };
    assert!(matches!(
        import(&w, &own, &build(MAX_MEMBERS + 1, 0), START),
        Err(SpaceError::TooMany(Bound::Members))
    ));
    assert!(matches!(
        import(&w, &own, &build(0, MAX_WRITERS + 1), START),
        Err(SpaceError::TooMany(Bound::Writers))
    ));
    import(&w, &own, &build(MAX_MEMBERS, MAX_WRITERS), START).unwrap();
    assert_eq!(w.count("space_member"), MAX_MEMBERS);
    assert_eq!(w.count("space_writer"), MAX_WRITERS);

    // As many spaces as an account can have, too.
    for n in 1..MAX_SPACES {
        w.create(&uri(ALICE, &format!("s{n}")), PERSONAL, START);
    }
    let extra = uri(ALICE, "extra");
    assert!(matches!(
        import(&w, &extra, &archive(&extra, PERSONAL, &[]), START),
        Err(SpaceError::TooMany(Bound::Spaces))
    ));
    import(&w, &own, &archive(&own, PERSONAL, &[]), START).unwrap();
}

/// An archive for a space that is here takes the place of what it had, and
/// those who listen stay.
#[test]
fn an_archive_takes_the_place_of_what_is_here() {
    let w = world("meta-over");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.put_members(&own, &[(BOB, WRITES)], START);
    w.write(&w.bob, &own, START + DAY);
    w.listen(&own, ("https://a.test/", FAR), START + 2 * DAY, START)
        .unwrap();
    let last = w.hosted(&own).rev;
    let mut out = Vec::new();
    let listed = r#"{"$type":"com.atproto.memberspace.policy","publishMembers":true}"#;
    meta::head(space(&own), &policy(listed), &mut out);
    meta::member(did(CAROL), READS, &mut out);
    meta::writer(
        &meta::Writer {
            did: did(DAVE),
            repo_rev: rev(START),
            data: [3; 32],
            space_rev: rev(START),
        },
        &mut out,
    );
    meta::end(&mut out);
    import(&w, &own, &out, START).unwrap();
    assert_eq!(w.members(&own), [(CAROL.to_owned(), READS)].into());
    assert_eq!(w.live(&own), [ALICE, DAVE]);
    assert_eq!(
        w.paths(ALICE, &own),
        [format!("com.atproto.memberspace.member/{CAROL}")]
    );
    assert!(w.hosted(&own).rev > last);
    assert_eq!(w.told(&own, START), ["https://a.test/"]);

    // Of one that was deleted too, and then nobody is told of the deletion.
    let to_tell = || {
        let owed = w.owed().into_iter();
        owed.filter(|owed| matches!(owed, Owed::Listener { .. }))
            .count()
    };
    w.store.space_delete(&w.hosted(&own), START).unwrap();
    assert_eq!(to_tell(), 1);
    import(&w, &own, &archive(&own, OPEN, &[]), START).unwrap();
    assert_eq!(w.hosted(&own).policy(), Some(&policy(OPEN)));
    assert_eq!(to_tell(), 0);
    assert_eq!(w.told(&own, START), ["https://a.test/"]);
}

/// A move is made in two runs, and between them somebody compares the repo with
/// the one it came from: it is not to be another by the second alone.
#[test]
fn an_archive_that_comes_again_writes_nothing_to_the_authoritys_repo() {
    let (old, w) = (world("meta-twice-old"), world("meta-twice"));
    let own = uri(ALICE, "own");
    old.create(&own, LISTED, START);
    old.put_members(&own, &[(BOB, WRITES)], START);
    let archive = export(&old, &own);
    assert!(import(&w, &own, &archive, START).unwrap().repo.is_some());
    // In between somebody here writes, which the archive does not know of.
    let done = w.write(&w.bob, &own, START + 1);
    assert_eq!((w.live(&own), w.owed()), (names(&[ALICE, BOB]), vec![]));
    let (before, last) = (w.writers(&own), w.hosted(&own).rev);
    let changed = import(&w, &own, &archive, START + 2).unwrap();
    assert_eq!(changed, Changed::default());
    assert_eq!(w.paths(ALICE, &own), old.paths(ALICE, &own));
    assert!(w.hosted(&own).rev > last);
    // The authority stands where its repo here does, and not where the one it
    // came from did.
    let after = w.writers(&own);
    assert_eq!(after[ALICE].repo_rev, before[ALICE].repo_rev);
    assert_ne!(after[ALICE].repo_rev, old.writers(&own)[ALICE].repo_rev);
    // And what was written meanwhile is judged once more.
    let owed = w.owed();
    assert!(matches!(&owed[..], [Owed::Judge { did, rev, .. }] if did == BOB && *rev == done.rev));
    w.store
        .space_wrote(
            &w.hosted(&own),
            None,
            did(BOB),
            done.rev,
            &done.data,
            START + 3,
        )
        .unwrap()
        .unwrap();
    w.store
        .space_outcome(&owed[0], Outcome::Told, START + 3)
        .unwrap();
    assert_eq!((w.live(&own), w.owed()), (names(&[ALICE, BOB]), vec![]));

    // One who was taken out is not let in again by what was judged before.
    w.store
        .space_writer_remove(&w.hosted(&own), did(BOB), START + 4)
        .unwrap();
    import(&w, &own, &archive, START + 5).unwrap();
    assert_eq!((w.live(&own), w.owed()), (names(&[ALICE]), vec![]));
}

/// What a space is by its own archive does not change by that archive, so one
/// that is kept as a copy can be compared with another. Those who follow the
/// space are only told of its authority again if something of it is another.
#[test]
fn an_archive_that_is_given_twice_makes_the_same_space() {
    let w = world("meta-same");
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    w.put_members(&own, &[(BOB, WRITES), (CAROL, WRITES)], START);
    w.write(&w.alice, &own, START + 1);
    w.write(&w.bob, &own, START + 1);
    w.wrote(&own, CAROL, START + 2).unwrap();
    let good = export(&w, &own);
    for n in 1..4 {
        let last = w.hosted(&own).rev;
        assert_eq!(import(&w, &own, &good, START + n).unwrap().repo, None);
        assert_eq!(export(&w, &own), good, "the {n}. time");
        // Whoever follows it sees all the same that something was done.
        assert!(w.hosted(&own).rev > last);
    }

    // One that says nothing of the authority's repo, which is here, or that it
    // is somewhere else, does not move it. After both the first is as good as
    // it was.
    let before = w.writers(&own);
    for others in [&[][..], &[(ALICE, START + DAY, START + DAY)]] {
        import(&w, &own, &archive(&own, OPEN, others), START + DAY).unwrap();
        assert_eq!(w.live(&own), [ALICE]);
        assert_eq!(w.writers(&own)[ALICE], before[ALICE]);
    }
    import(&w, &own, &good, START + DAY).unwrap();
    assert_eq!(export(&w, &own), good);

    // If the authority was taken out of the set meanwhile, one from before has
    // it in again, and that is news to those who have heard that it was out.
    let step = w
        .store
        .space_writer_remove(&w.hosted(&own), did(ALICE), START + DAY)
        .unwrap()
        .unwrap();
    import(&w, &own, &good, START + DAY).unwrap();
    assert_eq!(w.live(&own), [ALICE, BOB, CAROL]);
    assert!(w.writers(&own)[ALICE].space_rev > step.rev);
}

fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|name| (*name).to_owned()).collect()
}

/// A space nobody has written in has no revision, and an archive of it brings
/// none.
#[test]
fn an_archive_without_writers_makes_no_step() {
    let w = world("meta-quiet");
    let own = uri(ALICE, "own");
    let changed = import(&w, &own, &archive(&own, MEMBERS, &[]), START).unwrap();
    assert_eq!((changed, w.hosted(&own).rev), (Changed::default(), None));
}

#[test]
fn nothing_is_exported_of_a_space_that_is_not_there_any_more() {
    let w = world("meta-gone");
    let own = uri(ALICE, "own");
    let read = w.create(&own, MEMBERS, START);
    w.store.space_delete(&read, START).unwrap();
    let mut out = Vec::new();
    let result = w.store.space_meta_export(&read, &mut out);
    assert!(matches!(result, Err(SpaceError::NoSpace)));
    assert_eq!(out, b"");
    // One whose authority is not active can still be moved away.
    let own = uri(ALICE, "other");
    w.create(&own, MEMBERS, START);
    w.store.deactivate(ALICE, START).unwrap();
    assert!(!export(&w, &own).is_empty());
}

/// Whoever writes here in a space whose authority leaves: its new host has
/// heard nothing of them. Of somebody who was refused here it does not hear.
#[test]
fn when_an_authority_leaves_its_spaces_new_host_is_told_of_whoever_writes_here() {
    let w = world("meta-leaves");
    let (own, app, diary, gone) = (
        uri(ALICE, "own"),
        uri(ALICE, "app"),
        uri(ALICE, "diary"),
        uri(ALICE, "gone"),
    );
    let far = uri(FAR, "one");
    w.create(&own, ANYONE, START);
    w.put_members(&own, &[(CAROL, WRITES)], START);
    w.create(&app, MANAGED, START);
    w.create(&diary, PERSONAL, START);
    w.create(&gone, ANYONE, START);
    for uri in [&own, &app, &diary, &gone, &far] {
        w.write(&w.bob, uri, START);
    }
    w.write(&w.alice, &own, START);
    w.listen(&own, ("https://a.test/", FAR), START + HOUR, START)
        .unwrap();
    w.store.space_delete(&w.hosted(&gone), START).unwrap();
    // The host of the space elsewhere has heard, and has only just said so.
    for owed in w.owed() {
        if matches!(&owed, Owed::Repo { .. }) {
            w.store.space_outcome(&owed, Outcome::Told, START).unwrap();
        }
    }
    let revision = w.hosted(&own).rev.unwrap();
    let away = |uri: &str| w.store.space_authority_away(space(uri)).unwrap();
    assert!(!away(&own) && !away(&far));

    // It has moved, and is not active here any more. Until its spaces are let
    // go, they are still here.
    w.store.deactivate(ALICE, START).unwrap();
    assert!(!away(&own));
    assert!(away(&uri(ALICE, "never")));
    w.store.spaces_left(&w.alice).unwrap();
    for uri in [&own, &app, &diary, &gone] {
        assert!(w.store.hosted_space(space(uri)).unwrap().is_none(), "{uri}");
        assert!(away(uri), "{uri}");
    }
    for table in ["space_member", "space_writer", "space_listener"] {
        assert_eq!(w.count(table), 0, "{table}");
    }
    // Bob's repos in them are owed to wherever they are; but not in the diary, where he
    // was refused, nor in the one that was deleted.
    let mut owed: Vec<String> = Vec::new();
    for one in w.owed() {
        let Owed::Repo {
            space, did, tries, ..
        } = one
        else {
            panic!("{one:?}");
        };
        assert_eq!((&*did, tries), (BOB, 0));
        owed.push(space);
    }
    assert_eq!(owed, [own.clone(), app]);
    assert_eq!(w.paths(BOB, &own), ["com.example.note/a"]);
    // What he writes from here on is for the new host too.
    assert!(!w.write(&w.bob, &own, START + 1).told);
    // Once more is nothing.
    w.store.spaces_left(&w.alice).unwrap();

    // It comes back, by an archive from there, where nothing happened.
    let back = archive(&own, ANYONE, &[(CAROL, START, START + 1)]);
    import(&w, &own, &back, START + 2).unwrap();
    assert!(!away(&own));
    assert!(w.hosted(&own).rev.unwrap() > revision);
    w.store.activate(ALICE, START).unwrap();
    // Bob is judged here again.
    let judge = w.owed().into_iter().find_map(|owed| match owed {
        Owed::Judge {
            space, rev, data, ..
        } if space == own => Some((rev, data)),
        _ => None,
    });
    let (head, data) = judge.unwrap();
    w.store
        .space_wrote(&w.hosted(&own), None, did(BOB), head, &data, START + 3)
        .unwrap()
        .unwrap();
    // The authority is a writer by its own repo, which had stayed here.
    assert_eq!(w.live(&own), [ALICE, BOB, CAROL]);
}

/// The only thing that is owed, which is Bob's.
fn only(w: &World) -> Option<Owed> {
    let mut owed = w.owed();
    assert!(owed.len() <= 1, "{owed:?}");
    owed.pop()
}

/// While an authority is on its way here it lives elsewhere, and what others
/// write in its spaces is for the server there. That may never have taken it,
/// or have taken it after the space was copied: either way nobody but this one
/// can say it once the account is active, and it is the one to say it to.
#[test]
fn what_is_written_while_an_authority_is_on_its_way_here_is_judged_once_it_is_active() {
    for (n, outcome) in [
        None,
        Some(Outcome::Again),
        Some(Outcome::GivenUp),
        Some(Outcome::Told),
    ]
    .into_iter()
    .enumerate()
    {
        let w = world(&format!("meta-on-the-way-{n}"));
        let own = uri(ALICE, "own");
        w.store.deactivate(ALICE, START).unwrap();
        // The copy knows of what Bob wrote before it.
        let first = w.write(&w.bob, &own, START);
        w.store
            .space_outcome(&only(&w).unwrap(), Outcome::Told, START)
            .unwrap();
        let copy = archive(&own, ANYONE, &[(BOB, START, START + 1)]);
        import(&w, &own, &copy, START + 2).unwrap();
        assert_eq!(first.rev, w.writers(&own)[BOB].repo_rev);
        assert_eq!(only(&w), None);

        let done = w.write(&w.bob, &own, START + 3);
        assert!(!done.told && done.step.is_none());
        let there = only(&w).unwrap();
        assert!(matches!(&there, Owed::Repo { rev, .. } if *rev == done.rev));
        if let Some(outcome) = outcome {
            w.store.space_outcome(&there, outcome, START + 4).unwrap();
        }
        w.store.activate(ALICE, START + 5).unwrap();
        let here = only(&w).unwrap();
        assert!(
            matches!(&here, Owed::Judge { rev, tries: 0, owed_since: None, .. }
                if *rev == done.rev),
            "after {outcome:?}: {here:?}"
        );
        // What the server there says only now is no word of this one.
        w.store
            .space_outcome(&there, Outcome::Told, START + 5)
            .unwrap();
        assert_eq!(only(&w), Some(here.clone()));
        let Owed::Judge { rev, data, .. } = &here else {
            panic!("{here:?}");
        };
        w.store
            .space_wrote(&w.hosted(&own), None, did(BOB), *rev, data, START + 6)
            .unwrap()
            .unwrap();
        w.store
            .space_outcome(&here, Outcome::Told, START + 6)
            .unwrap();
        assert_eq!((w.live(&own), only(&w)), (names(&[BOB]), None));
        assert_eq!(w.writers(&own)[BOB].repo_rev, done.rev);
        // A sleep of the account, with nothing written, owes nothing.
        w.store.deactivate(ALICE, START + 7).unwrap();
        w.store.activate(ALICE, START + 8).unwrap();
        assert_eq!(only(&w), None);
    }
}

/// Whoever the server there had refused, or taken out, before the space was
/// copied is not in the copy, and is not brought back by what they had written
/// by then.
#[test]
fn whoever_is_not_in_the_copy_is_not_judged_for_what_they_wrote_before_it() {
    let w = world("meta-not-in-it");
    let own = uri(ALICE, "own");
    w.store.deactivate(ALICE, START).unwrap();
    w.write(&w.bob, &own, START);
    w.store
        .space_outcome(&only(&w).unwrap(), Outcome::Told, START)
        .unwrap();
    assert_eq!(w.owed(), []);
    let copy = archive(&own, ANYONE, &[(CAROL, START, START + 1)]);
    import(&w, &own, &copy, START + 2).unwrap();
    w.store.activate(ALICE, START + 3).unwrap();
    assert_eq!((w.live(&own), only(&w)), (names(&[CAROL]), None));
}

/// From when on word may not be in a copy is before it is asked for, and before
/// anything that its host may take at any time.
#[test]
fn a_copy_may_lack_what_is_owed_when_it_is_asked_for() {
    let w = world("meta-since");
    let own = uri(ALICE, "own");
    let since = |now| w.store.space_copy_since(space(&own), now).unwrap();
    assert_eq!(since(START), rev(START), "there are no tables yet");
    w.store.deactivate(ALICE, START).unwrap();
    let done = w.write(&w.bob, &own, START);
    let other = w.write(&w.bob, &uri(ALICE, "other"), START - MINUTE);
    assert_eq!((since(START + 9), other.told), (done.rev, false));
    for (outcome, then) in [
        (Outcome::Again, done.rev),
        // Nobody tells it any more until there is another.
        (Outcome::GivenUp, rev(START + 9)),
    ] {
        for owed in w.owed() {
            w.store.space_outcome(&owed, outcome, START).unwrap();
        }
        assert_eq!(since(START + 9), then, "after {outcome:?}");
    }
    let done = w.write(&w.bob, &own, START + 1);
    assert_eq!(since(START + 9), done.rev);
    // Nor is anybody told of the repo of an account that is not active.
    w.store.deactivate(BOB, START).unwrap();
    assert_eq!(since(START + 9), rev(START + 9));
    w.store.activate(BOB, START).unwrap();
    for owed in w.owed() {
        w.store.space_outcome(&owed, Outcome::Told, START).unwrap();
    }
    assert_eq!(since(START + 9), rev(START + 9));
}

/// As when an app moves the space, and nobody can say when it asked for the copy.
/// What is still owed when it comes can be taken by the server there after that.
#[test]
fn what_is_owed_when_a_copy_comes_may_not_be_in_it() {
    let w = world("meta-owed-by-then");
    let own = uri(ALICE, "own");
    w.store.deactivate(ALICE, START).unwrap();
    let done = w.write(&w.bob, &own, START);
    let copy = archive(&own, ANYONE, &[(CAROL, START + 4, START + 5)]);
    import(&w, &own, &copy, START + 6).unwrap();
    w.store
        .space_outcome(&only(&w).unwrap(), Outcome::Told, START + 7)
        .unwrap();
    w.store.activate(ALICE, START + 8).unwrap();
    assert!(matches!(only(&w), Some(Owed::Judge { rev, .. }) if rev == done.rev));
}

/// A move copies a space more than once. Whoever the server it comes from took
/// out between two copies stays out, though the first had them.
#[test]
fn who_was_in_one_copy_and_not_in_the_next_is_not_let_back_in() {
    let w = world("meta-two-copies");
    let own = uri(ALICE, "own");
    w.store.deactivate(ALICE, START).unwrap();
    let done = w.write(&w.bob, &own, START);
    w.store
        .space_outcome(&only(&w).unwrap(), Outcome::Told, START)
        .unwrap();
    for (n, writers) in [(1, &[(BOB, START, START + 1)][..]), (3, &[])] {
        let since = w.store.space_copy_since(space(&own), START + n).unwrap();
        assert!(since > done.rev);
        let copy = archive(&own, ANYONE, writers);
        let mut copy = Cursor::new(copy);
        w.store
            .space_meta_import_from(
                &w.alice,
                space(&own),
                &mut copy,
                CameFrom {
                    server: "https://old.example.com",
                    repo_follows: false,
                    since: Some(since),
                    listed: None,
                },
                START + n + 1,
            )
            .unwrap();
        assert_eq!((w.live(&own).len(), only(&w)), (writers.len(), None));
    }
    w.store.activate(ALICE, START + 5).unwrap();
    assert_eq!((w.live(&own), only(&w)), (names(&[]), None));
    // What this server judged itself since then is judged again if another copy
    // comes, as it is when a space comes back.
    w.write(&w.bob, &own, START + 6);
    assert_eq!(w.live(&own), names(&[BOB]));
    w.store.deactivate(ALICE, START + 7).unwrap();
    import(&w, &own, &archive(&own, ANYONE, &[]), START + 8).unwrap();
    assert!(matches!(only(&w), Some(Owed::Repo { .. })));
}

/// Who an archive says was taken out, with the revision that their repo was at.
fn taken_out(archive: &[u8]) -> Vec<(String, solarpds_syntax::Tid)> {
    let mut reader = meta::Reader::new();
    reader.feed(archive);
    let mut found = Vec::new();
    while let Some(entry) = reader.next().unwrap() {
        if let meta::Entry::TakenOut { did, repo_rev, .. } = entry {
            found.push((did, repo_rev));
        }
    }
    reader.finish().unwrap();
    found
}

/// Whoever was taken out here stays out whatever archive comes, unless they are a
/// writer in it. Wherever the space goes next is told of them.
#[test]
fn who_was_taken_out_here_is_remembered_past_an_archive_and_goes_along() {
    let w = world("meta-out-here");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.write(&w.bob, &own, START + 1);
    w.wrote(&own, CAROL, START + 2).unwrap();
    for out in [BOB, CAROL] {
        let step = w
            .store
            .space_writer_remove(&w.hosted(&own), did(out), START + 3);
        step.unwrap().unwrap();
    }
    w.store.deactivate(ALICE, START + 4).unwrap();
    let there = archive(&own, ANYONE, &[(DAVE, START + 5, START + 5)]);
    for n in 0..2 {
        import(&w, &own, &there, START + DAY + n).unwrap();
        assert_eq!(
            names(&[BOB, CAROL, DAVE]),
            w.writers(&own).into_keys().collect::<Vec<_>>()
        );
        assert_eq!(w.live(&own), [DAVE]);
        let out = taken_out(&export(&w, &own));
        let who: Vec<_> = out.iter().map(|(did, _)| did.as_str()).collect();
        assert_eq!(who, [BOB, CAROL]);
    }
    // Whoever the archive says is in it is.
    let bob = w.store.space_head(&w.bob, space(&own)).unwrap().unwrap();
    let mut there = Vec::new();
    meta::head(space(&own), &policy(ANYONE), &mut there);
    let writer = meta::Writer {
        did: did(BOB),
        repo_rev: bob.rev,
        data: bob.data,
        space_rev: rev(START + 6),
    };
    meta::writer(&writer, &mut there);
    meta::end(&mut there);
    import(&w, &own, &there, START + 2 * DAY).unwrap();
    assert_eq!(w.live(&own), [BOB]);
    let out = [(CAROL.to_owned(), rev(START + 2))];
    assert_eq!(taken_out(&export(&w, &own)), out);
}

/// What an archive says of who was taken out holds here: what they wrote by then does
/// not let them in, and what they write after it does. One that says less than is
/// known here takes nothing away from that.
#[test]
fn whoever_an_archive_says_was_taken_out_is_let_in_by_nothing_from_before() {
    let w = world("meta-out-there");
    let own = uri(ALICE, "own");
    w.store.deactivate(ALICE, START).unwrap();
    let out_at = |at: &[(&str, u64)]| {
        let mut all = meta::AllTakenOut::new();
        for (who, repo_rev) in at {
            assert!(all.add(&meta::TakenOut {
                did: did(who),
                repo_rev: rev(*repo_rev),
                space_rev: rev(START + 50),
                when: START + 50,
            }));
        }
        let mut out = Vec::new();
        meta::head_with(space(&own), &policy(ANYONE), &all, &mut out);
        meta::end(&mut out);
        out
    };
    import(
        &w,
        &own,
        &out_at(&[(CAROL, START + 10), (DAVE, START + 10)]),
        START + 60,
    )
    .unwrap();
    // The later of the two counts, for each of them.
    import(
        &w,
        &own,
        &out_at(&[(CAROL, START + 5), (DAVE, START + 20)]),
        START + 61,
    )
    .unwrap();
    import(&w, &own, &out_at(&[]), START + 62).unwrap();
    w.store.activate(ALICE, START + 63).unwrap();
    assert_eq!(w.live(&own), names(&[]));
    for (who, wrote, is_in) in [
        (CAROL, START + 10, false),
        (DAVE, START + 11, false),
        (DAVE, START + 20, false),
        (CAROL, START + 11, true),
        (DAVE, START + 21, true),
    ] {
        assert_eq!(w.wrote(&own, who, wrote).is_some(), is_in, "{who} {wrote}");
        assert_eq!(
            w.live(&own).contains(&who.to_owned()),
            is_in,
            "{who} {wrote}"
        );
    }
    // The space's own revision is later than those with which they were taken out.
    assert!(w.hosted(&own).rev.unwrap() > rev(START + 50));
}

/// A server whose clock was ahead when somebody was taken out says so with a time to
/// come. They are out all the same, and not for as long as that.
#[test]
fn nobody_is_taken_out_in_the_future() {
    let ahead = 5 * 60 * 1_000_000;
    for (n, repo_rev, space_rev, until) in
        [(1, DAY, 0, ahead), (2, 0, DAY, 0), (3, DAY, DAY, ahead)]
    {
        let w = world(&format!("meta-out-future-{n}"));
        let own = uri(ALICE, "own");
        let mut all = meta::AllTakenOut::new();
        assert!(all.add(&meta::TakenOut {
            did: did(CAROL),
            repo_rev: rev(START + repo_rev),
            space_rev: rev(START + space_rev),
            when: START + space_rev,
        }));
        let mut out = Vec::new();
        meta::head_with(space(&own), &policy(ANYONE), &all, &mut out);
        meta::end(&mut out);
        import(&w, &own, &out, START).unwrap();
        assert_eq!(w.live(&own), names(&[]), "{n}");
        assert!(w.wrote(&own, CAROL, START + until).is_none(), "{n}");
        assert!(w.wrote(&own, CAROL, START + until + 1).is_some(), "{n}");
        assert_eq!(w.live(&own), names(&[CAROL]), "{n}");
    }
}

/// An account can be hosted elsewhere for a while without anything of it being
/// copied: a move out that was turned back.
#[test]
fn what_another_host_took_meanwhile_is_judged_here_though_no_copy_came_back() {
    let w = world("meta-no-copy");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.write(&w.bob, &own, START);
    w.store.deactivate(ALICE, START + 1).unwrap();
    let done = w.write(&w.bob, &own, START + 2);
    w.store
        .space_outcome(&only(&w).unwrap(), Outcome::Told, START + 3)
        .unwrap();
    assert_eq!(only(&w), None);
    w.store.activate(ALICE, START + 4).unwrap();
    assert!(matches!(only(&w), Some(Owed::Judge { rev, .. }) if rev == done.rev));
}

/// What was known of a copy goes with the set of writers it was a copy of.
#[test]
fn a_space_that_is_made_anew_is_no_copy() {
    let w = world("meta-no-more");
    let (own, other) = (uri(ALICE, "own"), uri(ALICE, "other"));
    let copies = || w.count("space_since");
    w.store.deactivate(ALICE, START).unwrap();
    for uri in [&own, &other] {
        import(&w, uri, &archive(uri, ANYONE, &[]), START).unwrap();
    }
    assert_eq!(copies(), 2);
    let hosted = w.hosted(&own);
    w.store
        .space_deleted_meanwhile(&hosted, OLD, START + 1)
        .unwrap();
    assert_eq!(copies(), 1);
    w.store.activate(ALICE, START + 2).unwrap();
    w.create(&own, ANYONE, START + 3);
    assert_eq!(copies(), 1);
    w.store.deactivate(ALICE, START + 4).unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert_eq!(copies(), 0);
    // Nothing is known of one that is brought to an account that is active.
    w.store.activate(ALICE, START + 5).unwrap();
    import(&w, &own, &archive(&own, ANYONE, &[]), START + 6).unwrap();
    assert_eq!(copies(), 0);
}

/// What an authority brings of its own is in its own list, active or not.
#[test]
fn an_authority_that_is_not_active_yet_is_a_writer_of_its_own_space() {
    let w = world("meta-own-writer");
    let own = uri(ALICE, "own");
    w.store.deactivate(ALICE, START).unwrap();
    // Its policy is published in its repo, which is a write of its own.
    import(&w, &own, &archive(&own, LISTED, &[]), START).unwrap();
    assert_eq!(w.live(&own), [ALICE]);
    w.store.activate(ALICE, START + 1).unwrap();
    assert_eq!(only(&w), None);
}

/// Somebody the authority has taken out would be let in again by word of what
/// they had written before.
#[test]
fn a_writer_who_was_taken_out_is_not_told_of_when_the_authority_leaves() {
    let w = world("meta-taken-out");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.write(&w.bob, &own, START);
    w.store
        .space_writer_remove(&w.hosted(&own), did(BOB), START + 1)
        .unwrap();
    w.store.deactivate(ALICE, START).unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert_eq!(w.owed(), []);
    // By what they write next they are.
    w.write(&w.bob, &own, START + 2);
    assert_eq!(w.owed().len(), 1);
}

/// Somebody was taken out here, and the space goes on to a server that takes in no word
/// of it. When it comes home from there nobody says who was taken out, and all that this
/// server had still to tell that one of others is judged here, as from the first of it.
/// It has kept who was taken out all the while.
#[test]
fn who_was_taken_out_here_is_not_back_when_the_space_comes_home_and_nobody_says_so() {
    for stayed in [false, true] {
        let w = world(&format!("meta-home-{stayed}"));
        let own = uri(ALICE, "own");
        let carol = space_support::account(&w.store, CAROL, true);
        w.create(&own, ANYONE, START);
        // Bob is still to be told of there when it comes home, and wrote before carol.
        w.write(&w.bob, &own, START + 1);
        let last = w.write(&carol, &own, START + 2);
        w.store
            .space_writer_remove(&w.hosted(&own), did(CAROL), START + 3)
            .unwrap()
            .unwrap();
        let mut now = START + DAY;
        for round in 0..2 {
            w.store.deactivate(ALICE, now).unwrap();
            // The second time it goes, what is here of it may be left as it is.
            let keep = BTreeSet::from([own.clone()].map(|own| match round == 1 && stayed {
                true => own,
                false => String::new(),
            }));
            w.store.spaces_left_but(&w.alice, &keep).unwrap();
            let bob = w.store.space_head(&w.bob, space(&own)).unwrap().unwrap();
            assert!(matches!(only(&w), Some(Owed::Repo { rev, .. }) if rev == bob.rev));
            for n in [1, 3] {
                let since = w.store.space_copy_since(space(&own), now + n).unwrap();
                let mut there = Vec::new();
                meta::head(space(&own), &policy(ANYONE), &mut there);
                meta::end(&mut there);
                let came = CameFrom {
                    server: "https://old.example.com",
                    repo_follows: false,
                    since: Some(since),
                    listed: None,
                };
                let (alice, mut there) = (&w.alice, Cursor::new(there));
                w.store
                    .space_meta_import_from(alice, space(&own), &mut there, came, now + n + 1)
                    .unwrap();
            }
            w.store.activate(ALICE, now + 5).unwrap();
            for owed in w.owed() {
                let Owed::Judge {
                    did: who,
                    rev,
                    data,
                    ..
                } = &owed
                else {
                    panic!("{owed:?}");
                };
                w.store
                    .space_wrote(&w.hosted(&own), None, did(who), *rev, data, now + 6)
                    .unwrap();
                w.store
                    .space_outcome(&owed, Outcome::Told, now + 6)
                    .unwrap();
            }
            assert_eq!(w.live(&own), [BOB], "{stayed} {round}");
            now += DAY;
        }
        // By what she writes next she is.
        let next = w.write(&carol, &own, now);
        assert!(next.rev > last.rev);
        assert_eq!(w.live(&own), [BOB, CAROL]);
    }
}

/// Of a space that is made in the place of one that had gone nothing is known from then.
#[test]
fn who_was_taken_out_of_a_space_that_is_gone_is_not_of_a_new_one_of_that_name() {
    let w = world("meta-home-anew");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.wrote(&own, CAROL, START + 1).unwrap();
    w.store
        .space_writer_remove(&w.hosted(&own), did(CAROL), START + 2)
        .unwrap()
        .unwrap();
    w.store.deactivate(ALICE, START + 3).unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert_eq!(w.count("space_writer"), 1);
    check_whole(&w.conn);
    w.store.activate(ALICE, START + 4).unwrap();
    w.create(&own, ANYONE, START + 5);
    assert_eq!(w.count("space_writer"), 0);
    check_whole(&w.conn);
}

/// What is settled here while nothing can be written is judged once more after
/// it, or is for the new host to hear.
#[test]
fn what_is_settled_while_nothing_can_be_written_is_owed_still() {
    let w = world("meta-unwritten");
    let own = uri(ALICE, "own");
    w.create(&own, MANAGED, START);
    w.write(&w.bob, &own, START);
    let owed = w.owed();
    w.power(PowerState::WindingDown);
    w.store
        .space_outcome(&owed[0], Outcome::Told, START)
        .unwrap();
    w.power(PowerState::Awake);
    assert_eq!(w.owed(), owed);
    w.store.deactivate(ALICE, START).unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert!(matches!(w.owed()[..], [Owed::Repo { .. }]));
}

/// Each space is let go by itself. One that cannot be stops the rest, and they
/// go when it is asked for again.
#[test]
fn letting_go_that_is_cut_short_goes_on_when_it_is_asked_for_again() {
    let w = world("meta-cut-short");
    let (one, two) = (uri(ALICE, "one"), uri(ALICE, "two"));
    for uri in [&one, &two] {
        w.create(uri, ANYONE, START);
        w.write(&w.bob, uri, START);
    }
    w.store.deactivate(ALICE, START).unwrap();
    w.conn
        .execute_batch(&format!(
            "CREATE TRIGGER stop BEFORE UPDATE ON space WHEN new.uri = '{two}'
             BEGIN SELECT RAISE(ABORT, 'stop'); END"
        ))
        .unwrap();
    assert!(w.store.spaces_left(&w.alice).is_err());
    assert!(w.store.hosted_space(space(&one)).unwrap().is_none());
    assert_eq!(w.live(&two), [BOB], "all of it is still there");
    assert_eq!(w.owed().len(), 1);
    w.conn.execute_batch("DROP TRIGGER stop").unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert!(w.store.hosted_space(space(&two)).unwrap().is_none());
    assert_eq!(w.owed().len(), 2);
}

/// The spaces of others here are not the leaving account's to let go.
#[test]
fn only_the_spaces_of_the_one_who_leaves_are_let_go() {
    let w = world("meta-others");
    w.store.spaces_left(&w.alice).unwrap();
    let bobs = uri(BOB, "own");
    w.store
        .space_create(&w.bob, space(&bobs), &policy(ANYONE), START)
        .unwrap();
    w.write(&w.alice, &bobs, START);
    w.create(&uri(ALICE, "own"), ANYONE, START);
    w.power(PowerState::WindingDown);
    assert!(matches!(
        w.store.spaces_left(&w.alice),
        Err(SpaceError::Store(Error::WritesClosed))
    ));
    w.power(PowerState::Awake);
    w.store.spaces_left(&w.alice).unwrap();
    assert_eq!(w.live(&bobs), [ALICE]);
    assert_eq!(w.owed(), []);
}

/// Where a repo stood, and its digest.
type Stood = (u64, [u8; 32]);

/// The server that alice's space is known to have been the same at, and where her
/// repo in it stood there.
fn source(w: &World, uri: &str) -> Option<(String, Option<Stood>)> {
    let same = w.store.space_same(&w.alice, space(uri)).unwrap()?;
    let there = same.there.map(|(rev, data)| (rev.as_u64(), data));
    Some((same.server, there))
}

/// The digest of what alice wrote in a space, as it is here.
fn written(w: &World, uri: &str) -> [u8; 32] {
    let head = w.store.space_head(&w.alice, space(uri)).unwrap().unwrap();
    w.store.space_written_data(&head).unwrap()
}

const OLD: &str = "https://old.test";

/// Takes in a space that a move brings from the old server.
fn bring(w: &World, uri: &str, archive: &[u8], now: u64) -> Changed {
    w.store
        .space_meta_import_from(
            &w.alice,
            space(uri),
            &mut &archive[..],
            CameFrom {
                server: OLD,
                repo_follows: true,
                since: None,
                listed: None,
            },
            now,
        )
        .unwrap()
        .0
}

/// The policy and the list are published in the authority's repo as the space
/// arrives. That is no writing of the account's own, and a move that is run
/// again must not take the repo for one that is newer than where it comes from.
#[test]
fn a_space_that_arrives_does_not_make_its_authoritys_repo_a_newer_one() {
    let (old, new) = (world("meta-from-old"), world("meta-from-new"));
    let own = uri(ALICE, "own");
    old.create(&own, LISTED, START);
    old.put_members(&own, &[(BOB, WRITES)], START);
    old.write(&old.alice, &own, START + 1);
    let kept = export(&old, &own);
    new.store.deactivate(ALICE, START).unwrap();

    // With no repo here yet, it is as one that has nothing of it, and the repo is
    // still to come.
    let done = bring(&new, &own, &kept, START).repo.unwrap();
    assert!(done.rev >= rev(START));
    let same = |w: &World| w.store.space_same(&w.alice, space(&own)).unwrap().unwrap();
    assert_eq!(same(&new).here, nothing_written());
    assert_eq!(written(&new, &own), nothing_written());
    assert_eq!(source(&new, &own), Some((OLD.into(), None)));

    // With one that was brought, it is still as it was there: also where the list
    // is another by now, and is written anew.
    let there = old
        .store
        .space_head(&old.alice, space(&own))
        .unwrap()
        .unwrap();
    let mut star = Vec::new();
    old.store
        .space_export_repo(&old.alice, space(&own), &mut star)
        .unwrap();
    let mut store = new.store.another().unwrap();
    store
        .space_import_repo_from(&new.alice, space(&own), &mut &star[..], OLD, START)
        .unwrap();
    let from = Some((OLD.into(), Some((there.rev.as_u64(), there.data))));
    assert_eq!(source(&new, &own), from);
    old.put_members(&own, &[(CAROL, WRITES)], START + 2);
    let again = export(&old, &own);
    let (again, _) = new
        .store
        .space_meta_import_from(
            &new.alice,
            space(&own),
            &mut &again[..],
            CameFrom {
                server: OLD,
                repo_follows: false,
                since: None,
                listed: None,
            },
            START + 3,
        )
        .unwrap();
    assert!(again.repo.is_some());
    assert_eq!(source(&new, &own), from);
    assert_eq!(same(&new).here, written(&new, &own));
}

/// One that was here before and is left as it is counts as what it was, not as
/// what the settings that came made of it.
#[test]
fn a_repo_that_was_here_before_counts_as_it_was_when_its_space_comes_back() {
    let (old, w) = (world("meta-back-old"), world("meta-back"));
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.write(&w.alice, &own, START + 1);
    old.create(&own, LISTED, START);
    old.put_members(&own, &[(CAROL, WRITES)], START);
    w.store.deactivate(ALICE, START).unwrap();
    let was = w.store.space_head(&w.alice, space(&own)).unwrap().unwrap();
    let wrote = written(&w, &own);
    assert_ne!(wrote, was.data);
    assert_eq!(source(&w, &own), None);
    let changed = bring(&w, &own, &export(&old, &own), START + 2);
    assert!(changed.repo.unwrap().rev > was.rev);
    assert_eq!(written(&w, &own), wrote);
    let same = w.store.space_same(&w.alice, space(&own)).unwrap().unwrap();
    assert_eq!(same.here, wrote);
}

/// For an account that is active here nothing of the kind is kept: it brings
/// back a space it had put by, and goes on.
#[test]
fn an_active_accounts_repo_came_from_nowhere_when_it_brings_a_space() {
    let w = world("meta-active");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.write(&w.alice, &own, START + 1);
    let kept = export(&w, &own);
    w.put_members(&own, &[(CAROL, WRITES)], START + 1);
    assert!(import(&w, &own, &kept, START + 2).unwrap().repo.is_some());
    assert_eq!(source(&w, &own), None);
}

/// A space that is deleted at the old server between two runs of a move is
/// deleted here too, though its authority is not active.
#[test]
fn a_space_deleted_where_it_came_from_is_deleted_here_as_any_other() {
    let w = world("meta-deleted-meanwhile");
    let (own, kept) = (uri(ALICE, "own"), uri(ALICE, "kept"));
    for uri in [&own, &kept] {
        w.create(uri, LISTED, START);
        w.put_members(uri, &[(BOB, WRITES)], START);
        w.write(&w.alice, uri, START + 1);
        w.write(&w.bob, uri, START + 1);
    }
    w.store.deactivate(ALICE, START).unwrap();
    let hosted = w.hosted(&own);
    let refused = w.store.space_delete(&hosted, START + 2);
    assert!(refused.is_err(), "{refused:?}");
    w.store
        .space_deleted_meanwhile(&hosted, "", START + 2)
        .unwrap();
    assert_eq!(w.hosted(&own).policy(), None);
    assert_eq!(w.members(&own).len(), 0);
    assert_eq!(w.paths(ALICE, &own), [""; 0]);
    // What another has written in it is theirs.
    assert_eq!(w.paths(BOB, &own).len(), 1);
    assert_eq!(w.members(&kept).len(), 1);
    assert!(!w.paths(ALICE, &kept).is_empty());
    // Once more changes nothing.
    let rev = w.hosted(&own).rev;
    w.store
        .space_deleted_meanwhile(&hosted, "", START + 9)
        .unwrap();
    assert_eq!(w.hosted(&own).rev, rev);
    check_whole(&w.conn);
}

/// The spaces an account is in, by what the store says of it.
fn spaces_of(w: &World) -> Vec<String> {
    let mut found = Vec::new();
    w.store
        .spaces_of(&w.alice, None, None, None, &mut |uri| {
            found.push(uri.to_owned());
            true
        })
        .unwrap();
    found
}

/// Its repo in it stays here for a while, and is no longer in the list of what
/// it has: not as long as the space has not come back.
#[test]
fn a_space_its_authority_took_along_is_not_among_what_it_has_here() {
    let w = world("meta-taken");
    let (own, far) = (uri(ALICE, "own"), uri(FAR, "room"));
    w.create(&own, LISTED, START);
    w.write(&w.alice, &own, START);
    w.write(&w.alice, &far, START);
    let kept = export(&w, &own);
    assert_eq!(spaces_of(&w), [own.clone(), far.clone()]);
    w.store.deactivate(ALICE, START).unwrap();
    assert_eq!(spaces_of(&w), [own.clone(), far.clone()]);
    w.store.spaces_left(&w.alice).unwrap();
    assert_eq!(spaces_of(&w), std::slice::from_ref(&far));
    import(&w, &own, &kept, START).unwrap();
    assert_eq!(spaces_of(&w), [own, far]);
}

/// When the column that says when a space was deleted says so, off the disk.
fn deleted(w: &World, uri: &str) -> Option<i64> {
    let sql = "SELECT deleted FROM space WHERE uri = ?1";
    w.conn.query_row(sql, [uri], |row| row.get(0)).unwrap()
}

/// A space that is here is none that was deleted, whoever brought it, and also if
/// an older program wrote so to know it by.
#[test]
fn a_space_that_a_move_brought_is_not_said_to_have_been_deleted() {
    let w = world("meta-brought");
    let own = uri(ALICE, "own");
    let kept = archive(&own, ANYONE, &[]);
    w.store.deactivate(ALICE, START).unwrap();
    bring(&w, &own, &kept, START + 1);
    assert_eq!(deleted(&w, &own), None);
    w.conn
        .execute("UPDATE space SET deleted = 5 WHERE uri = ?1", [&own])
        .unwrap();
    let hosted = w.hosted(&own);
    assert!(hosted.policy().is_some());
    assert!(
        !w.store
            .space_tells_deleted(&hosted, None, START + 2)
            .unwrap()
    );
}

/// What is told of a space that was brought and then deleted is when it was
/// deleted.
#[test]
fn a_space_that_was_brought_and_is_deleted_was_deleted_when_it_was() {
    let w = world("meta-brought-deleted");
    let (own, left) = (uri(ALICE, "own"), uri(ALICE, "left"));
    w.store.deactivate(ALICE, START).unwrap();
    for uri in [&own, &left] {
        bring(&w, uri, &archive(uri, ANYONE, &[]), START + 1);
    }
    w.store
        .space_deleted_meanwhile(&w.hosted(&own), "", START + HOUR)
        .unwrap();
    let hosted = w.hosted(&own);
    let tells = |now| w.store.space_tells_deleted(&hosted, None, now).unwrap();
    assert!(tells(START + HOUR + 30 * DAY - 1));
    assert!(!tells(START + HOUR + 30 * DAY));
    // Nothing of it stays with one that is let go of.
    w.store.spaces_left(&w.alice).unwrap();
    assert_eq!(deleted(&w, &left), None);
}

/// Letting go of some of an account's spaces leaves the others as they are, and
/// the repos in all of them.
#[test]
fn letting_go_of_some_spaces_changes_nothing_of_the_others() {
    let w = world("meta-went");
    let (own, kept, far) = (uri(ALICE, "own"), uri(ALICE, "kept"), uri(FAR, "room"));
    w.create(&own, LISTED, START);
    w.create(&kept, LISTED, START);
    w.put_members(&kept, &[(BOB, WRITES)], START);
    for uri in [&own, &kept, &far] {
        w.write(&w.alice, uri, START + 1);
        w.write(&w.bob, uri, START + 1);
    }
    w.store.deactivate(ALICE, START + 2).unwrap();
    // But for what bob is to have told: it goes to where they are from now on, whether
    // or not they are let go of here. In the first the rule here does not let him write,
    // and where that is it may be another.
    let but_what_is_owed = || {
        let tx = w.conn.unchecked_transaction().unwrap();
        tx.execute(
            "UPDATE space_repo SET told = NULL, owed_since = NULL, tries = 0
             WHERE account = ?1 AND space IN (SELECT id FROM space WHERE uri IN (?2, ?3))",
            (w.bob.id, &own, &kept),
        )
        .unwrap();
        // This is not kept.
        space_support::everything(&tx, true)
    };
    let before = but_what_is_owed();
    assert_ne!(space_support::everything(&w.conn, true), before);
    let all = BTreeSet::from([own.clone(), kept.clone()]);
    w.store.spaces_left_but(&w.alice, &all).unwrap();
    assert_eq!(space_support::everything(&w.conn, true), before);

    let repos = [&own, &kept, &far].map(|uri| written(&w, uri));
    let but = BTreeSet::from([kept.clone()]);
    w.store.spaces_left_but(&w.alice, &but).unwrap();
    assert_eq!([&own, &kept, &far].map(|uri| written(&w, uri)), repos);
    assert_eq!(w.members(&kept).len(), 1);
    assert!(w.hosted(&kept).policy().is_some());
    assert!(w.store.hosted_space(space(&own)).unwrap().is_none());
    assert_eq!(w.paths(BOB, &own), ["com.example.note/a"]);
}

/// A program from before there was a table of it wrote beside a repo that went
/// along the head it had. That it went is still known until somebody writes in it,
/// and what is here is not taken for older than what is there, or for newer.
#[test]
fn what_an_older_program_sent_along_is_still_known_to_have_gone() {
    let w = world("meta-went-older");
    let (went, came) = (uri(FAR, "went"), uri(FAR, "came"));
    w.write(&w.alice, &went, START + 1);
    w.write(&w.alice, &came, START + 1);
    w.store.deactivate(ALICE, START + 2).unwrap();
    let of = |uri: &str| w.store.space_same(&w.alice, space(uri)).unwrap();
    assert_eq!((of(&went), of(&came)), (None, None));
    let mark = |set: &str, uri: &str| {
        let sql = format!(
            "UPDATE space_repo SET {set} WHERE account = {} AND space =
               (SELECT id FROM space WHERE uri = ?1)",
            w.alice.id
        );
        assert_eq!(w.conn.execute(&sql, [uri]).unwrap(), 1);
    };
    mark("source_rev = rev, source_data = data", &went);
    // One that came with a move had the head of what it came in, which says
    // nothing that can be believed any more.
    mark("source_rev = rev - 9, source_data = zeroblob(32)", &came);
    assert_eq!(of(&came), None);
    let known = of(&went).unwrap();
    assert_eq!(
        known,
        SameAt {
            server: String::new(),
            went: true,
            settings: Settings::Not,
            here: written(&w, &went),
            there: None,
        }
    );
    let of_bob = w.store.space_same(&w.bob, space(&went)).unwrap();
    assert_eq!(of_bob, None);
    // What a move writes of it takes the place of that.
    let now = SameAt {
        server: OLD.to_owned(),
        ..known
    };
    w.store
        .space_same_keep(&w.alice, space(&went), &now)
        .unwrap();
    assert_eq!(of(&went), Some(now));
    w.conn.execute("DELETE FROM same_at", []).unwrap();
    assert!(of(&went).is_some());
    w.store.activate(ALICE, START + 3).unwrap();
    w.write(&w.alice, &went, START + 4);
    assert_eq!(of(&went), None);
}

/// What the account has deleted where it was is deleted here when it comes home,
/// and is not to be looked for again.
#[test]
fn a_repo_that_is_gone_where_the_account_comes_from_is_emptied_here() {
    let w = world("meta-repo-gone");
    let (own, taken, far) = (uri(ALICE, "own"), uri(ALICE, "taken"), uri(FAR, "room"));
    for uri in [&own, &taken] {
        w.create(uri, LISTED, START);
    }
    for uri in [&own, &taken, &far] {
        w.write(&w.alice, uri, START + 1);
        w.write(&w.bob, uri, START + 1);
    }
    let written = |uri: &str| written(&w, uri) != nothing_written();
    let gone = |uri: &str, now| {
        w.store
            .space_repo_gone(&w.alice, space(uri), "", now)
            .unwrap()
    };
    // Where a repo stands that is not there.
    let nothing = Some((0, nothing_written()));
    // For one that is active, what is here is what there is.
    assert!(!gone(&far, START + 2));
    assert!(written(&far) && written(&own) && written(&taken));

    w.store.deactivate(ALICE, START + 2).unwrap();
    let but = BTreeSet::from([own.clone()]);
    w.store.spaces_left_but(&w.alice, &but).unwrap();
    for uri in [&own, &taken, &far] {
        assert!(gone(uri, START + 3), "{uri}");
        assert_eq!(source(&w, uri).unwrap().1, nothing, "{uri}");
        assert!(!written(uri), "{uri}");
        assert_eq!(w.paths(BOB, uri), ["com.example.note/a"], "{uri}");
        assert!(!gone(uri, START + 4), "{uri}");
    }
    assert_eq!(w.paths(ALICE, &far), [""; 0]);
    assert_eq!(w.paths(ALICE, &taken), [""; 0]);
    // What the policy is published as is not the account's to have written.
    assert_eq!(w.paths(ALICE, &own).len(), 1);
    // Where there was nothing to delete, it is still not looked for again.
    let empty = std::collections::BTreeMap::new();
    let star = space_support::archive(ALICE, &far, START + 5, &empty);
    let mut store = w.store.another().unwrap();
    store
        .space_import_repo(&w.alice, space(&far), &mut &star[..], START + 5)
        .unwrap();
    assert_ne!(source(&w, &far).unwrap().1, nothing);
    assert!(!gone(&far, START + 6));
    assert_eq!(source(&w, &far).unwrap().1, nothing);

    // Nobody is owed word of a space that is not there, and whoever has the
    // other is.
    w.store.activate(ALICE, START + 7).unwrap();
    let owed: Vec<String> = w
        .owed()
        .into_iter()
        .filter_map(|owed| match owed {
            Owed::Repo { space, did, .. } | Owed::Judge { space, did, .. } => {
                (did == ALICE).then_some(space)
            }
            Owed::Listener { .. } => None,
        })
        .collect();
    assert_eq!(owed, [far]);
}

/// What an account that leaves has deleted here is known until it is let go of,
/// so that it can be deleted where it goes too.
#[test]
fn what_an_account_has_deleted_of_its_own_is_known() {
    let w = world("meta-deleted-own");
    let (gone, kept, left) = (uri(ALICE, "gone"), uri(ALICE, "kept"), uri(ALICE, "left"));
    let deleted = |who: &Account| {
        let mut found = Vec::new();
        w.store
            .spaces_here(who, &mut |uri| found.push(uri.to_owned()))
            .unwrap();
        found.retain(|uri| w.store.space_settings(who, space(uri)).unwrap() == Settings::Deleted);
        found
    };
    assert_eq!(deleted(&w.alice), [""; 0]);
    let bobs = uri(BOB, "gone");
    w.store
        .space_create(&w.bob, space(&bobs), &policy(ANYONE), START)
        .unwrap();
    w.store.space_delete(&w.hosted(&bobs), START).unwrap();
    for uri in [&gone, &kept, &left] {
        w.create(uri, ANYONE, START);
    }
    w.store.space_delete(&w.hosted(&gone), START).unwrap();
    assert_eq!(deleted(&w.alice), std::slice::from_ref(&gone));
    assert_eq!(deleted(&w.bob), [bobs]);
    w.store.deactivate(ALICE, START).unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert_eq!(deleted(&w.alice), [""; 0]);
}
