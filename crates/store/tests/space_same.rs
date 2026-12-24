//! What is kept of a space that was the same here and at another server: when it
//! is, what it says, and that nothing else writes it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_store::Account;
use solarpds_store::space::{
    CameFrom, ON_ITS_WAY, SameAt, Settings, SpaceError, archive_settings, archive_whole,
    nothing_written,
};
use solarpds_syntax::Tid;
use space_support::{ALICE, BOB, FAR, START, archive, check_whole, record, space, uri};
use space_world::{
    CAROL, HOUR, LISTED, MANAGED, MEMBERS, OPEN, PERSONAL, READS, WRITES, World, world,
};
use std::collections::BTreeMap;

const OLD: &str = "https://old.test";
const NEW: &str = "https://new.test";

fn same(w: &World, uri: &str) -> Option<SameAt> {
    w.store.space_same(&w.alice, space(uri)).unwrap()
}

fn is_there(w: &World) -> bool {
    let sql = "SELECT count(*) FROM sqlite_master WHERE name = 'same_at'";
    w.conn
        .query_row(sql, [], |row| row.get::<_, i64>(0))
        .unwrap()
        == 1
}

/// The digest of what the account wrote, as it is here.
fn written(w: &World, who: &Account, uri: &str) -> [u8; 32] {
    let head = w.store.space_head(who, space(uri)).unwrap().unwrap();
    w.store.space_written_data(&head).unwrap()
}

fn meta(w: &World, uri: &str) -> Vec<u8> {
    let mut out = Vec::new();
    w.store.space_meta_export(&w.hosted(uri), &mut out).unwrap();
    out
}

fn star(w: &World, uri: &str) -> Vec<u8> {
    let mut out = Vec::new();
    w.store
        .space_export_repo(&w.alice, space(uri), &mut out)
        .unwrap()
        .unwrap();
    out
}

fn live(w: &World, uri: &str) -> Settings {
    let there = archive_settings(&mut &meta(w, uri)[..]).unwrap();
    Settings::Live(there)
}

/// Brings both halves of a space from one store to another, as a move does.
fn bring(from: &World, to: &World, uri: &str, server: &str) {
    to.store
        .space_meta_import_from(
            &to.alice,
            space(uri),
            &mut &meta(from, uri)[..],
            CameFrom {
                server,
                repo_follows: true,
                since: None,
                listed: None,
            },
            START,
        )
        .unwrap();
    to.store
        .another()
        .unwrap()
        .space_import_repo_from(
            &to.alice,
            space(uri),
            &mut &star(from, uri)[..],
            server,
            START,
        )
        .unwrap();
}

#[test]
fn a_store_that_never_moved_anybody_has_no_table_of_it() {
    let w = world("same-none");
    let (own, far) = (uri(ALICE, "own"), uri(FAR, "room"));
    let known = |w: &World| {
        let mut all = Vec::new();
        w.store
            .spaces_here(&w.alice, &mut |uri| all.push(uri.to_owned()))
            .unwrap();
        all
    };
    assert_eq!(same(&w, &own), None);
    assert_eq!(known(&w), [""; 0]);
    w.create(&own, LISTED, START);
    w.write(&w.alice, &own, START);
    w.write(&w.alice, &far, START);
    w.store.space_delete(&w.hosted(&own), START + 1).unwrap();
    w.store.deactivate(ALICE, START + 2).unwrap();
    w.store.activate(ALICE, START + 3).unwrap();
    assert_eq!(same(&w, &own), None);
    assert_eq!(known(&w), [own, far]);
    assert!(!is_there(&w));
}

#[test]
fn what_came_from_a_server_is_the_same_there_until_it_is_another_here() {
    let (old, w) = (world("same-old"), world("same-came"));
    let own = uri(ALICE, "own");
    old.create(&own, LISTED, START);
    old.put_members(&own, &[(BOB, WRITES), (CAROL, READS)], START);
    old.write(&old.alice, &own, START + 1);
    w.store.deactivate(ALICE, START).unwrap();

    // The settings first, and the repo is still to come.
    w.store
        .space_meta_import_from(
            &w.alice,
            space(&own),
            &mut &meta(&old, &own)[..],
            CameFrom {
                server: OLD,
                repo_follows: true,
                since: None,
                listed: None,
            },
            START,
        )
        .unwrap();
    let half = SameAt {
        server: OLD.into(),
        went: false,
        settings: live(&old, &own),
        here: nothing_written(),
        there: None,
    };
    assert_eq!(same(&w, &own), Some(half.clone()));

    bring(&old, &w, &own, OLD);
    let there = old
        .store
        .space_head(&old.alice, space(&own))
        .unwrap()
        .unwrap();
    // What each server writes of the settings itself is not among it, and is in
    // the digest that the other gives.
    let whole = SameAt {
        here: archive_whole(&mut &star(&old, &own)[..]).unwrap(),
        there: Some((there.rev, there.data)),
        ..half
    };
    assert_ne!(whole.here, there.data);
    assert_eq!(same(&w, &own), Some(whole.clone()));
    assert_eq!(written(&w, &w.alice, &own), whole.here);

    // Nothing that happens here touches it. It says by itself that something has
    // been written.
    w.store.activate(ALICE, START + 1).unwrap();
    w.store.space_renew(START + HOUR).unwrap();
    assert_eq!(written(&w, &w.alice, &own), whole.here);
    w.put_members(&own, &[(CAROL, WRITES)], START + HOUR);
    assert_eq!(written(&w, &w.alice, &own), whole.here);
    let settings = w.store.space_settings(&w.alice, space(&own)).unwrap();
    assert_ne!(settings, whole.settings);
    w.write(&w.alice, &own, START + 2 * HOUR);
    w.store.deactivate(ALICE, START + 2 * HOUR).unwrap();
    assert_ne!(written(&w, &w.alice, &own), whole.here);
    assert_eq!(same(&w, &own), Some(whole));
    check_whole(&w.conn);
}

#[test]
fn a_repo_that_is_here_as_it_was_there_has_not_to_come_again() {
    let (old, w) = (world("same-again-old"), world("same-again"));
    let own = uri(ALICE, "own");
    old.create(&own, MEMBERS, START);
    old.write(&old.alice, &own, START + 1);
    w.store.deactivate(ALICE, START).unwrap();
    bring(&old, &w, &own, OLD);
    let before = same(&w, &own).unwrap();
    assert!(before.there.is_some());

    // Somebody has been let in meanwhile, and nothing was written.
    let import = |repo_follows: bool| {
        let bytes = meta(&old, &own);
        let own = space(&own);
        w.store
            .space_meta_import_from(
                &w.alice,
                own,
                &mut &bytes[..],
                CameFrom {
                    server: OLD,
                    repo_follows,
                    since: None,
                    listed: None,
                },
                START,
            )
            .unwrap();
        same(&w, own.as_str()).unwrap()
    };
    old.put_members(&own, &[(BOB, WRITES)], START + 2);
    let settings = live(&old, &own);
    assert_ne!(before.settings, settings);
    // That says nothing of the repo, so nothing is known by it.
    assert_eq!(import(false), before);

    // What was written here since is not at the other server, and what was is still
    // known. Unless it is to go, when what is here has nothing to say.
    w.store.activate(ALICE, START + 3).unwrap();
    w.write(&w.alice, &own, START + 3);
    w.store.deactivate(ALICE, START + 4).unwrap();
    assert_eq!(import(false), before);
    let head = w.store.space_head(&w.alice, space(&own)).unwrap().unwrap();
    let here = w.store.space_written_data(&head).unwrap();
    assert_ne!(here, before.here);
    let to_go = SameAt {
        settings,
        here,
        there: None,
        ..before
    };
    assert_eq!(import(true), to_go);
}

#[test]
fn from_before_a_space_is_sent_again_what_was_here_is_not_known_to_be_there() {
    let (old, w) = (world("same-going-old"), world("same-going"));
    let (own, other) = (uri(ALICE, "own"), uri(ALICE, "other"));
    for uri in [&own, &other] {
        old.create(uri, MEMBERS, START);
        old.write(&old.alice, uri, START + 1);
    }
    let going = |uri: &str| w.store.space_same_going(&w.alice, space(uri));
    // Of what nothing is known nothing is kept.
    going(&own).unwrap();
    assert!(!is_there(&w));
    w.store.deactivate(ALICE, START).unwrap();
    bring(&old, &w, &own, OLD);
    bring(&old, &w, &other, OLD);
    let (before, others) = (same(&w, &own).unwrap(), same(&w, &other));
    going(&own).unwrap();
    let marked = SameAt {
        here: ON_ITS_WAY,
        ..before.clone()
    };
    assert_eq!(same(&w, &own), Some(marked));
    assert_eq!(same(&w, &other), others);
    // It is there now.
    w.store
        .space_same_keep(&w.alice, space(&own), &before)
        .unwrap();
    assert_eq!(same(&w, &own), Some(before));
}

#[test]
fn what_was_to_give_way_to_a_repo_that_never_came_does_not_once_the_account_is_active() {
    let (old, w) = (world("same-half-old"), world("same-half"));
    let (whole, half) = (uri(ALICE, "whole"), uri(ALICE, "half"));
    for uri in [&whole, &half] {
        old.create(uri, MEMBERS, START);
        old.write(&old.alice, uri, START + 1);
        w.create(uri, MEMBERS, START);
        w.write(&w.alice, uri, START + 1);
    }
    w.store.deactivate(ALICE, START + 2).unwrap();
    bring(&old, &w, &whole, OLD);
    let from = CameFrom {
        server: OLD,
        repo_follows: true,
        since: None,
        listed: None,
    };
    let archive = &mut &meta(&old, &half)[..];
    w.store
        .space_meta_import_from(&w.alice, space(&half), archive, from, START + 3)
        .unwrap();
    let (other, to_come) = (same(&w, &whole), same(&w, &half).unwrap());
    assert_eq!(to_come.here, written(&w, &w.alice, &half));
    assert_eq!(to_come.there, None);

    w.store.activate(ALICE, START + 4).unwrap();
    let here = ON_ITS_WAY;
    assert_eq!(same(&w, &half), Some(SameAt { here, ..to_come }));
    assert_eq!(same(&w, &whole), other);
}

#[test]
fn an_archive_from_nobody_knows_where_says_so_and_one_for_an_active_account_nothing() {
    let (old, w) = (world("same-nobody-old"), world("same-nobody"));
    let own = uri(ALICE, "own");
    old.create(&own, OPEN, START);
    old.write(&old.alice, &own, START + 1);
    let far = uri(FAR, "room");
    let one = BTreeMap::from([(
        "com.example.note/a".to_owned(),
        record("com.example.note", "a", &[]),
    )]);
    let one = archive(ALICE, &far, START, &one);
    let take = || {
        let mut store = w.store.another().unwrap();
        store
            .space_meta_import(&w.alice, space(&own), &mut &meta(&old, &own)[..], START)
            .unwrap();
        store
            .space_import_repo(&w.alice, space(&own), &mut &star(&old, &own)[..], START)
            .unwrap();
        store
            .space_import_repo(&w.alice, space(&far), &mut &one[..], START)
            .unwrap();
    };
    take();
    assert!(!is_there(&w));
    w.store.deactivate(ALICE, START).unwrap();
    take();
    let (of_own, of_far) = (same(&w, &own).unwrap(), same(&w, &far).unwrap());
    assert_eq!((of_own.server.as_str(), of_far.server.as_str()), ("", ""));
    assert_eq!(of_own.settings, live(&old, &own));
    assert_eq!(of_far.settings, Settings::Not);
    assert!(of_own.there.is_some() && of_far.there.is_some());
}

#[test]
fn an_archive_that_is_no_good_changes_nothing_that_is_known() {
    let (old, w) = (world("same-bad-old"), world("same-bad"));
    let own = uri(ALICE, "own");
    old.create(&own, LISTED, START);
    old.write(&old.alice, &own, START + 1);
    w.store.deactivate(ALICE, START).unwrap();
    bring(&old, &w, &own, OLD);
    let before = same(&w, &own);
    let (meta, star) = (meta(&old, &own), star(&old, &own));
    w.store
        .space_meta_import_from(
            &w.alice,
            space(&own),
            &mut &meta[..meta.len() - 1],
            CameFrom {
                server: NEW,
                repo_follows: true,
                since: None,
                listed: None,
            },
            START,
        )
        .unwrap_err();
    w.store
        .another()
        .unwrap()
        .space_import_repo_from(
            &w.alice,
            space(&own),
            &mut &star[..star.len() - 1],
            NEW,
            START,
        )
        .unwrap_err();
    assert_eq!(same(&w, &own), before);
}

#[test]
fn what_is_gone_there_is_the_same_at_both_once_it_is_gone_here() {
    let (old, w) = (world("same-gone-old"), world("same-gone"));
    let (own, taken, far) = (uri(ALICE, "own"), uri(ALICE, "taken"), uri(FAR, "room"));
    for uri in [&own, &taken] {
        old.create(uri, MEMBERS, START);
        old.write(&old.alice, uri, START + 1);
    }
    w.write(&w.alice, &far, START);
    w.store.deactivate(ALICE, START).unwrap();
    bring(&old, &w, &own, OLD);
    bring(&old, &w, &taken, OLD);
    let nothing = |settings| {
        Some(SameAt {
            server: OLD.into(),
            went: false,
            settings,
            here: nothing_written(),
            there: Some((Tid::from_parts(0, 0).unwrap(), nothing_written())),
        })
    };
    let gone = |uri: &str| {
        w.store
            .space_repo_gone(&w.alice, space(uri), OLD, START + 2)
            .unwrap()
    };
    // The repo alone, while the space stays.
    assert!(gone(&own));
    assert_eq!(same(&w, &own), nothing(live(&old, &own)));
    assert!(!gone(&own));
    // The space, with all that is in it.
    w.store
        .space_deleted_meanwhile(&w.hosted(&own), OLD, START + 3)
        .unwrap();
    assert_eq!(same(&w, &own), nothing(Settings::Deleted));
    // One that is not here any more, and what is left of it is.
    w.store.spaces_left(&w.alice).unwrap();
    assert!(gone(&taken));
    assert_eq!(same(&w, &taken), nothing(Settings::Deleted));
    // One of somebody else's.
    assert!(gone(&far));
    assert_eq!(same(&w, &far), nothing(Settings::Not));
    check_whole(&w.conn);
}

#[test]
fn what_went_along_is_kept_as_it_was_looked_at_or_not_at_all() {
    let w = world("same-keep");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    w.write(&w.alice, &own, START + 1);
    let now = SameAt {
        server: NEW.into(),
        went: true,
        settings: w.store.space_settings(&w.alice, space(&own)).unwrap(),
        here: written(&w, &w.alice, &own),
        there: Some((Tid::from_parts(START, 3).unwrap(), [7; 32])),
    };
    let keep = |same: &SameAt| w.store.space_same_keep(&w.alice, space(&own), same);
    keep(&now).unwrap();
    assert_eq!(same(&w, &own).as_ref(), Some(&now));
    // Somebody let in, or something written since: it is not that.
    w.put_members(&own, &[(BOB, WRITES)], START + 2);
    let refused = keep(&now).unwrap_err();
    assert!(matches!(refused, SpaceError::Overtaken), "{refused}");
    let now = SameAt {
        settings: w.store.space_settings(&w.alice, space(&own)).unwrap(),
        ..now
    };
    keep(&now).unwrap();
    w.write(&w.alice, &own, START + 3);
    assert!(matches!(keep(&now), Err(SpaceError::Overtaken)));
    assert_eq!(same(&w, &own), Some(now));
}

/// Two servers have to come to the same, whichever way each of them comes by it.
#[test]
fn settings_have_one_digest_in_an_archive_and_in_the_store() {
    let w = world("same-settings");
    let mut seen = Vec::new();
    for (i, policy) in [PERSONAL, MEMBERS, OPEN, LISTED, MANAGED]
        .iter()
        .enumerate()
    {
        let own = uri(ALICE, &format!("s{i}"));
        w.create(&own, policy, START);
        let mut digest = || {
            let here = w.store.space_settings(&w.alice, space(&own)).unwrap();
            assert_eq!(here, live(&w, &own), "{policy}");
            assert!(!seen.contains(&here), "{policy}");
            seen.push(here);
        };
        digest();
        if ![MEMBERS, OPEN, LISTED].contains(policy) {
            continue;
        }
        // The port's colon is written plain in the archive.
        w.put_members(&own, &[("did:web:a.test%3A2583", WRITES)], START + 1);
        digest();
        w.put_members(&own, &[("did:web:a.test%3A2583", READS)], START + 2);
        digest();
        w.put_members(&own, &[(BOB, WRITES)], START + 3);
        digest();
        // Who has written in it is no setting, and changes all the time.
        let before = w.store.space_settings(&w.alice, space(&own)).unwrap();
        w.write(&w.bob, &own, START + 4);
        assert_eq!(live(&w, &own), before);
    }
    let of = |uri: &str| w.store.space_settings(&w.alice, space(uri)).unwrap();
    w.store
        .space_delete(&w.hosted(&uri(ALICE, "s0")), START + 5)
        .unwrap();
    assert_eq!(of(&uri(ALICE, "s0")), Settings::Deleted);
    assert_eq!(of(&uri(ALICE, "never")), Settings::Not);
    // One that somebody else who is here keeps is not this account's.
    let bobs = uri(BOB, "own");
    w.store
        .space_create(&w.bob, space(&bobs), &space_world::policy(OPEN), START)
        .unwrap();
    assert_eq!(of(&bobs), Settings::Not);
}

#[test]
fn every_space_the_account_has_anything_of_is_found_and_no_neighbours() {
    let w = world("same-here");
    let own = |name: &str| uri(ALICE, name);
    for name in ["live", "gone", "left"] {
        w.create(&own(name), MEMBERS, START);
    }
    w.write(&w.alice, &own("left"), START);
    w.store
        .space_delete(&w.hosted(&own("gone")), START)
        .unwrap();
    let (bobs, both) = (uri(BOB, "bobs"), uri(BOB, "both"));
    for uri in [&bobs, &both] {
        w.store
            .space_create(&w.bob, space(uri), &space_world::policy(OPEN), START)
            .unwrap();
    }
    w.write(&w.bob, &bobs, START);
    w.write(&w.alice, &both, START);
    w.store.deactivate(ALICE, START).unwrap();
    let keep = [own("live"), own("gone")].into();
    w.store.spaces_left_but(&w.alice, &keep).unwrap();
    // One in which nothing is any more, of which something was known once.
    let known = uri(FAR, "known");
    w.store
        .space_same_keep(
            &w.alice,
            space(&known),
            &SameAt {
                server: NEW.into(),
                went: false,
                settings: Settings::Not,
                here: nothing_written(),
                there: None,
            },
        )
        .unwrap();
    let mut found = Vec::new();
    w.store
        .spaces_here(&w.alice, &mut |uri| found.push(uri.to_owned()))
        .unwrap();
    assert_eq!(found, [own("gone"), own("left"), own("live"), both, known]);
}

/// What a space of alice's own has here after she took it along and came back
/// without it.
fn left_behind(w: &World, uri: &str) -> Tid {
    w.write(&w.alice, uri, START + 1);
    w.store.deactivate(ALICE, START + 2).unwrap();
    let went = SameAt {
        server: NEW.into(),
        went: true,
        settings: w.store.space_settings(&w.alice, space(uri)).unwrap(),
        here: written(w, &w.alice, uri),
        there: Some((
            Tid::from_parts(START, 1).unwrap(),
            written(w, &w.alice, uri),
        )),
    };
    w.store
        .space_same_keep(&w.alice, space(uri), &went)
        .unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    w.store
        .space_head(&w.alice, space(uri))
        .unwrap()
        .unwrap()
        .rev
}

/// Whoever is let in to a space that is made a moment ago is not to read what its
/// authority wrote for others in one of the same name.
#[test]
fn a_space_that_is_made_anew_begins_empty_and_knows_of_nothing() {
    for (name, policy) in [
        ("same-anew-listed", LISTED),
        ("same-anew-members", MEMBERS),
        ("same-anew-personal", PERSONAL),
    ] {
        let w = world(name);
        let own = uri(ALICE, "own");
        w.create(&own, policy, START);
        w.write(&w.bob, &own, START + 1);
        let rev = left_behind(&w, &own);
        w.store.activate(ALICE, START + 3).unwrap();
        assert_ne!(written(&w, &w.alice, &own), nothing_written());
        let made = w
            .store
            .space_create(
                &w.alice,
                space(&own),
                &space_world::policy(policy),
                START + 4,
            )
            .unwrap();
        assert_eq!(written(&w, &w.alice, &own), nothing_written(), "{name}");
        assert_eq!(same(&w, &own), None);
        // The revision goes on, and is that of a commit which came after both.
        let head = w.store.space_head(&w.alice, space(&own)).unwrap().unwrap();
        assert!(head.rev > rev, "{name}");
        let commit = made.repo.unwrap();
        assert_eq!((commit.rev, commit.data), (head.rev, head.data), "{name}");
        // What somebody else wrote in it is theirs.
        assert_ne!(written(&w, &w.bob, &own), nothing_written());
        let spare = "SELECT count(*) FROM space_spare";
        let spare: i64 = w.conn.query_row(spare, [], |row| row.get(0)).unwrap();
        assert_eq!(spare, 0);
        check_whole(&w.conn);

        // One that was deleted here has nothing left, and its revision goes on too.
        w.write(&w.alice, &own, START + 5);
        w.store.space_delete(&w.hosted(&own), START + 6).unwrap();
        let rows = "SELECT rev FROM space_repo WHERE account = ?1";
        let rev = |w: &World| -> i64 {
            w.conn
                .query_row(rows, [w.alice.id], |row| row.get(0))
                .unwrap()
        };
        let before = rev(&w);
        w.create(&own, policy, START + 7);
        assert!(rev(&w) >= before, "{name}");
        assert_eq!(written(&w, &w.alice, &own), nothing_written(), "{name}");
        w.write(&w.alice, &own, START + 8);
        assert!(rev(&w) > before);
        check_whole(&w.conn);
    }
}

/// An app that brings the policy and the members of a space, and then no repo, has
/// not said that what was here once is to be read by them. A move says so of itself,
/// and what is here stays until something comes in its place.
#[test]
fn settings_that_nobody_says_more_of_make_a_space_that_is_empty() {
    let (from, w) = (world("same-meta-from"), world("same-meta-anew"));
    let own = uri(ALICE, "own");
    from.create(&own, LISTED, START);
    from.put_members(&own, &[(CAROL, READS)], START);
    let archive = meta(&from, &own);
    w.create(&own, LISTED, START);
    left_behind(&w, &own);
    let wrote = written(&w, &w.alice, &own);
    assert_ne!(wrote, nothing_written());

    // By a move, before the repo has come.
    let mut other = w.store.another().unwrap();
    let import = |archive: &[u8], server: Option<&str>, now| {
        let (who, mut archive) = (&w.alice, archive);
        match server {
            Some(server) => w
                .store
                .space_meta_import_from(
                    who,
                    space(&own),
                    &mut archive,
                    CameFrom {
                        server,
                        repo_follows: true,
                        since: None,
                        listed: None,
                    },
                    now,
                )
                .map(|(changed, _)| changed),
            None => w
                .store
                .space_meta_import(who, space(&own), &mut archive, now),
        }
        .unwrap()
    };
    import(&archive, Some(OLD), START + 3);
    assert_eq!(written(&w, &w.alice, &own), wrote);
    // Of one that is here they say what it has, and nothing of the repo.
    import(&archive, None, START + 4);
    assert_eq!(written(&w, &w.alice, &own), wrote);

    w.store.spaces_left(&w.alice).unwrap();
    let done = import(&archive, None, START + 5);
    assert!(done.repo.is_some());
    assert_eq!(written(&w, &w.alice, &own), nothing_written());
    assert_eq!(w.members(&own).len(), 1);
    let known = same(&w, &own).unwrap();
    assert_eq!((known.here, known.there), (nothing_written(), None));
    check_whole(&w.conn);
    // The repo comes after it, as it does when another server sends both.
    from.write(&from.alice, &own, START + 1);
    let star = star(&from, &own);
    other
        .space_import_repo(&w.alice, space(&own), &mut &star[..], START + 7)
        .unwrap();
    assert_eq!(written(&w, &w.alice, &own), wrote);
    w.store.activate(ALICE, START + 8).unwrap();
    check_whole(&w.conn);
}
