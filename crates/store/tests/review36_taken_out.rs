//! What a review of the way that those who were taken out go along with a move found, or
//! tried and did not: who may be in or out wrongly by what an archive or a list says of
//! them, by being asked, and by a renewal of the store. The first, and those of renewals
//! and of what a reader hears, failed once.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use solarpds_space::{Member, Policy, meta};
use solarpds_store::space::{CameFrom, Hosted, OnList, Outcome, Owed, SpaceError};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, Tid};
use space_support::{ALICE, BOB, FAR, START, account, put, record, space, uri};

const MINUTE: u64 = 60 * 1_000_000;
const DAY: u64 = 24 * 60 * MINUTE;
const ANYONE: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
const MEMBERS: &str = r#"{"$type":"com.atproto.memberspace.policy"}"#;

fn policy(json: &str) -> Policy {
    Policy::read(&solarpds_drisl::from_json(json.as_bytes()).unwrap()).unwrap()
}
fn did(d: &str) -> Did<'_> {
    Did::new(d).unwrap()
}
fn rev(at: u64) -> Tid {
    Tid::from_parts(at, 0).unwrap()
}

struct W {
    _dir: TempDir,
    store: Store,
    alice: Account,
    bob: Account,
    own: String,
}

fn world(name: &str) -> W {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, true);
    W {
        _dir: dir,
        store,
        alice,
        bob,
        own: uri(ALICE, "own"),
    }
}

impl W {
    fn hosted(&self) -> Hosted {
        self.store.hosted_space(space(&self.own)).unwrap().unwrap()
    }
    fn is(&self, who: &str) -> bool {
        self.store
            .space_is_writer(&self.hosted(), did(who))
            .unwrap()
    }
    fn write(&self, who: &Account, at: u64) {
        let bytes = record("com.example.note", &format!("{at}"), &[]);
        self.store
            .space_write(
                who,
                space(&self.own),
                &[put("com.example.note/a", &bytes)],
                at,
            )
            .unwrap()
            .unwrap();
    }
    fn settle(&self, now: u64) {
        for _ in 0..3 {
            for owed in self.store.space_owed(100).unwrap() {
                let Owed::Judge {
                    did: who,
                    rev,
                    data,
                    ..
                } = &owed
                else {
                    continue;
                };
                let took = self
                    .store
                    .space_wrote(&self.hosted(), None, did(who), *rev, data, now);
                let outcome = match took {
                    Ok(_) => Outcome::Told,
                    Err(SpaceError::MayNotWrite) => Outcome::Refused,
                    Err(e) => panic!("{e}"),
                };
                self.store.space_outcome(&owed, outcome, now).unwrap();
            }
        }
    }
}

fn archive_out(own: &str, json: &str, out: &[(&str, u64, u64)]) -> Vec<u8> {
    let mut all = meta::AllTakenOut::new();
    for (who, repo_rev, space_rev) in out {
        assert!(all.add(&meta::TakenOut {
            did: did(who),
            repo_rev: rev(*repo_rev),
            space_rev: rev(*space_rev),
            when: *space_rev,
        }));
    }
    let mut bytes = Vec::new();
    meta::head_with(space(own), &policy(json), &all, &mut bytes);
    meta::end(&mut bytes);
    bytes
}

/// Somebody elsewhere, on the list, wrote; this server slept and did not hear of the
/// second time; then they were taken out; then it is asked after a sleep.
#[test]
fn who_was_taken_out_is_not_back_by_being_asked_for_what_they_wrote_before() {
    let w = world("review36-asked");
    w.store
        .space_create(&w.alice, space(&w.own), &policy(MEMBERS), START)
        .unwrap();
    let may = Member {
        read: true,
        write: true,
    };
    w.store
        .space_members_put(&w.hosted(), &[(did(FAR), may)], START + 1)
        .unwrap();
    w.store
        .space_wrote(
            &w.hosted(),
            None,
            did(FAR),
            rev(START + MINUTE),
            &[1; 32],
            START + MINUTE,
        )
        .unwrap()
        .unwrap();
    // What they wrote at 60 minutes was never heard here.
    let second = START + 60 * MINUTE;
    let out = START + 10 * 60 * MINUTE;
    w.store
        .space_writer_remove(&w.hosted(), did(FAR), out)
        .unwrap()
        .unwrap();
    assert!(!w.is(FAR));
    let later = out + DAY;
    for one in w.store.space_members_unheard(1, 10).unwrap() {
        assert_eq!(one.did, FAR);
        // As `notifier/asking.rs` does with the answer.
        if Some(rev(second)) > one.repo_rev {
            w.store
                .space_wrote(&w.hosted(), None, did(FAR), rev(second), &[2; 32], later)
                .unwrap();
        }
    }
    assert!(
        !w.is(FAR),
        "let in by what they wrote nine hours before they were taken out"
    );
}

/// The authority named among those taken out, with a time to come.
#[test]
fn the_authority_named_as_taken_out() {
    for has_repo in [false, true] {
        for active in [false, true] {
            let w = world(&format!("review36-own-{has_repo}-{active}"));
            if has_repo {
                w.store
                    .space_create(&w.alice, space(&w.own), &policy(ANYONE), START)
                    .unwrap();
                w.write(&w.alice, START + 1);
            }
            if !active {
                w.store.deactivate(ALICE, START + 2).unwrap();
            }
            let copy = archive_out(&w.own, ANYONE, &[(ALICE, START + DAY, START + DAY)]);
            w.store
                .space_meta_import(&w.alice, space(&w.own), &mut &copy[..], START + 10)
                .unwrap();
            assert_eq!(w.is(ALICE), has_repo, "{has_repo} {active}");
            if !active {
                w.store.activate(ALICE, START + 11).unwrap();
            }
            w.write(&w.alice, START + 12);
            assert!(w.is(ALICE), "{has_repo} {active}");
            let mut faults = Vec::new();
            w.store
                .space_check(&mut |_, f| faults.push(f.to_string()))
                .unwrap();
            assert_eq!(faults, Vec::<String>::new());
        }
    }
}

/// An entry for somebody who was never there, whose first note comes just after.
#[test]
fn never_there_and_out_in_the_future() {
    let w = world("review36-never");
    w.store.deactivate(ALICE, START).unwrap();
    let copy = archive_out(&w.own, ANYONE, &[(BOB, START + 90 * DAY, START + 90 * DAY)]);
    w.store
        .space_meta_import(&w.alice, space(&w.own), &mut &copy[..], START + 10)
        .unwrap();
    w.store.activate(ALICE, START + 11).unwrap();
    w.write(&w.bob, START + MINUTE);
    w.settle(START + MINUTE);
    w.write(&w.bob, START + 6 * MINUTE);
    w.settle(START + 6 * MINUTE);
    assert!(w.is(BOB));
}

/// The old server's list says who is out; its archive nothing. A name that is in the
/// archive is in, whatever the list says.
#[test]
fn listed_entries_are_bounded_and_do_not_fill_the_space() {
    let w = world("review36-full");
    w.store.deactivate(ALICE, START).unwrap();
    let listed: Vec<OnList> = (0..20_000)
        .map(|n| OnList {
            did: format!("did:web:x{n}.example.com"),
            repo_rev: None,
            space_rev: rev(START + n),
        })
        .collect();
    let copy = archive_out(&w.own, ANYONE, &[]);
    let from = CameFrom {
        server: "https://old.example.com",
        repo_follows: false,
        since: Some(rev(START)),
        listed: Some((START, &listed)),
    };
    w.store
        .space_meta_import_from(&w.alice, space(&w.own), &mut &copy[..], from, START + DAY)
        .unwrap();
    w.store.activate(ALICE, START + DAY + 1).unwrap();
    // They may be as many as there is room for, and go by themselves in three days.
    w.write(&w.bob, START + 4 * DAY);
    w.settle(START + 4 * DAY);
    assert!(w.is(BOB));
}

/// Somebody was taken out and wrote again; the space's app could not be asked yet. Then
/// the store is renewed, as after it was put back, and the app is there again.
#[test]
fn who_wrote_again_and_is_not_judged_yet_is_not_forgotten_by_renewing() {
    const MANAGED: &str =
        r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space"}"#;
    for renews in [false, true] {
        let w = world(&format!("review36-renew-{renews}"));
        w.store
            .space_create(&w.alice, space(&w.own), &policy(MANAGED), START)
            .unwrap();
        let judge = |now: u64| {
            for owed in w.store.space_owed(100).unwrap() {
                let Owed::Judge {
                    did: who,
                    rev,
                    data,
                    ..
                } = &owed
                else {
                    continue;
                };
                w.store
                    .space_wrote(
                        &w.hosted(),
                        Some(&policy(MANAGED)),
                        did(who),
                        *rev,
                        data,
                        now,
                    )
                    .unwrap();
                w.store.space_outcome(&owed, Outcome::Told, now).unwrap();
            }
        };
        w.write(&w.bob, START + MINUTE);
        judge(START + MINUTE);
        assert!(w.is(BOB));
        w.store
            .space_writer_remove(&w.hosted(), did(BOB), START + 2 * MINUTE)
            .unwrap()
            .unwrap();
        w.write(&w.bob, START + 3 * MINUTE);
        assert!(!w.is(BOB));
        if renews {
            w.store.space_renew(START + DAY).unwrap();
        }
        judge(START + DAY + 1);
        assert!(w.is(BOB), "renewed: {renews}");
    }
}

/// Bob was taken out of Alice's space here. Alice left, by `move-in` at another server, so
/// what is here of her space stays. Bob wrote again and is on the list there. The store
/// here is put back and renewed: the host there is to hear of his new revision.
#[test]
fn the_host_elsewhere_hears_of_a_renewed_repo_whose_writer_was_out_here_once() {
    for was_out in [false, true] {
        let w = world(&format!("review36-renew-far-{was_out}"));
        w.store
            .space_create(&w.alice, space(&w.own), &policy(ANYONE), START)
            .unwrap();
        w.write(&w.bob, START + MINUTE);
        if was_out {
            w.store
                .space_writer_remove(&w.hosted(), did(BOB), START + 2 * MINUTE)
                .unwrap()
                .unwrap();
        }
        w.store.deactivate(ALICE, START + 3 * MINUTE).unwrap();
        w.write(&w.bob, START + 4 * MINUTE);
        let owed = w.store.space_owed(9).unwrap();
        assert!(matches!(&owed[..], [Owed::Repo { .. }]));
        w.store
            .space_outcome(&owed[0], Outcome::Told, START + 4 * MINUTE)
            .unwrap();
        w.store.space_renew(START + DAY).unwrap();
        let owed = w.store.space_owed(9).unwrap();
        assert_eq!(owed.len(), 1, "was out here once: {was_out}");
    }
}

/// The authority is named as taken out, and then its repo comes, as in a move.
#[test]
fn the_authority_is_in_once_its_repo_has_come() {
    let mut w = world("review36-own-comes");
    w.store.deactivate(ALICE, START).unwrap();
    let copy = archive_out(&w.own, ANYONE, &[(ALICE, START + DAY, START + DAY)]);
    w.store
        .space_meta_import(&w.alice, space(&w.own), &mut &copy[..], START + 10)
        .unwrap();
    let bytes = record("com.example.note", "hers", &[]);
    let records = std::collections::BTreeMap::from([("com.example.note/a".to_owned(), bytes)]);
    let repo = space_support::archive(ALICE, &w.own, START + 5, &records);
    w.store
        .space_import_repo(&w.alice, space(&w.own), &mut &repo[..], START + 11)
        .unwrap();
    assert!(w.is(ALICE));
    w.store.activate(ALICE, START + 12).unwrap();
    assert!(w.is(ALICE));
}

/// Somebody is taken out between the old server's list and its archive, which says nothing
/// of it, as the reference's does. Whoever follows the space from where they were is to
/// hear of it from the new host.
#[test]
fn a_reader_hears_of_who_was_taken_out_between_the_list_and_the_archive() {
    let w = world("review36-between");
    w.store.deactivate(ALICE, START).unwrap();
    let wrote = START + MINUTE;
    let listed = [OnList {
        did: FAR.to_owned(),
        repo_rev: Some(rev(wrote)),
        space_rev: rev(wrote),
    }];
    // The archive was made after they were taken out, and has nobody.
    let copy = archive_out(&w.own, ANYONE, &[]);
    let from = CameFrom {
        server: "https://old.example.com",
        repo_follows: false,
        since: Some(rev(START + 2 * MINUTE)),
        listed: Some((START + 2 * MINUTE, &listed)),
    };
    w.store
        .space_meta_import_from(
            &w.alice,
            space(&w.own),
            &mut &copy[..],
            from,
            START + 3 * MINUTE,
        )
        .unwrap();
    w.store.activate(ALICE, START + 4 * MINUTE).unwrap();
    assert!(!w.is(FAR));
    // The reader had heard of what they wrote, and goes on from there.
    let mut heard = Vec::new();
    w.store
        .space_writers(&w.hosted(), Some(rev(wrote)), &mut |one| {
            heard.push((one.did, one.removed));
            true
        })
        .unwrap();
    assert_eq!(heard, [(FAR.to_owned(), true)]);
}

/// As in [`who_wrote_again_and_is_not_judged_yet_is_not_forgotten_by_renewing`], and then
/// the keeper leaves: the new host is to hear of what Bob wrote after being taken out,
/// which nobody has judged.
#[test]
fn the_next_host_hears_of_who_wrote_again_and_was_not_judged() {
    const MANAGED: &str =
        r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space"}"#;
    for renews in [false, true] {
        let w = world(&format!("review36-next-{renews}"));
        w.store
            .space_create(&w.alice, space(&w.own), &policy(MANAGED), START)
            .unwrap();
        w.write(&w.bob, START + MINUTE);
        let owed = w.store.space_owed(9).unwrap().remove(0);
        let Owed::Judge { rev, data, .. } = &owed else {
            panic!()
        };
        w.store
            .space_wrote(
                &w.hosted(),
                Some(&policy(MANAGED)),
                did(BOB),
                *rev,
                data,
                START + MINUTE,
            )
            .unwrap();
        w.store
            .space_outcome(&owed, Outcome::Told, START + MINUTE)
            .unwrap();
        w.store
            .space_writer_remove(&w.hosted(), did(BOB), START + 2 * MINUTE)
            .unwrap()
            .unwrap();
        w.write(&w.bob, START + 3 * MINUTE);
        if renews {
            w.store.space_renew(START + DAY).unwrap();
        }
        w.store.deactivate(ALICE, START + DAY + 1).unwrap();
        w.store.spaces_left(&w.alice).unwrap();
        let owed = w.store.space_owed(9).unwrap().len();
        assert_eq!(owed, 1, "renewed: {renews}");
    }
}

/// Bob was taken out of Alice's space and wrote nothing since. Alice is not active here
/// while the store is renewed, and is again afterwards.
#[test]
fn who_was_taken_out_is_not_back_once_its_keeper_is_active_again() {
    let w = world("review36-keeper-away");
    w.store
        .space_create(&w.alice, space(&w.own), &policy(ANYONE), START)
        .unwrap();
    w.write(&w.bob, START + 1);
    w.settle(START + 1);
    w.store
        .space_writer_remove(&w.hosted(), did(BOB), START + MINUTE)
        .unwrap()
        .unwrap();
    w.store.deactivate(ALICE, START + 2 * MINUTE).unwrap();
    w.store.space_renew(START + 3 * MINUTE).unwrap();
    w.store.activate(ALICE, START + 4 * MINUTE).unwrap();
    w.settle(START + 5 * MINUTE);
    assert!(!w.is(BOB), "Bob is back, and wrote nothing");
}

/// Somebody was taken out, and their server had tried in vain until then to tell of what
/// they wrote before that. What they write after it lets them in.
#[test]
fn word_that_comes_late_of_what_was_written_before_brings_nobody_back() {
    let w = world("review36-late");
    w.store
        .space_create(&w.alice, space(&w.own), &policy(ANYONE), START)
        .unwrap();
    let says = |wrote: u64, now: u64| {
        let took = w
            .store
            .space_wrote(&w.hosted(), None, did(FAR), rev(wrote), &[1; 32], now);
        took.unwrap().is_some()
    };
    assert!(says(START + MINUTE, START + MINUTE));
    w.store
        .space_writer_remove(&w.hosted(), did(FAR), START + DAY)
        .unwrap()
        .unwrap();
    assert!(!says(START + DAY / 2, START + DAY + MINUTE));
    assert!(!w.is(FAR));
    assert!(says(START + DAY + 1, START + DAY + 2 * MINUTE));
    assert!(w.is(FAR));
}

/// Somebody wrote once more, and the old server, which had only just got the space, heard
/// nothing of it. They were taken out there between its list and its archive, so after
/// that. Being asked about it does not bring them back, and what they write since does.
#[test]
fn what_was_never_heard_there_brings_nobody_back_who_was_taken_out_after_it() {
    let w = world("review36-unheard");
    w.store.deactivate(ALICE, START).unwrap();
    let asked = START + 10 * MINUTE;
    let listed = [OnList {
        did: FAR.to_owned(),
        repo_rev: Some(rev(START + MINUTE)),
        space_rev: rev(START + MINUTE),
    }];
    let copy = archive_out(&w.own, ANYONE, &[]);
    let from = CameFrom {
        server: "https://old.example.com",
        repo_follows: false,
        since: Some(rev(START + 2)),
        listed: Some((asked, &listed)),
    };
    let now = asked + MINUTE;
    w.store
        .space_meta_import_from(&w.alice, space(&w.own), &mut &copy[..], from, now)
        .unwrap();
    w.store.activate(ALICE, now + 1).unwrap();
    let says = |at: u64| {
        let took =
            w.store
                .space_wrote(&w.hosted(), None, did(FAR), rev(at), &[7; 32], now + MINUTE);
        took.unwrap().is_some()
    };
    assert!(!says(START + 5 * MINUTE));
    assert!(!w.is(FAR));
    // Before the copy was taken in here, and after they were taken out.
    assert!(says(asked + 1));
    assert!(w.is(FAR));
}

/// Somebody was taken out here when the old server had its last copy already, so there
/// they are still in, by its list and by its archive. They stay out, whoever followed the
/// space there hears so, and what they have written since being taken out counts, though
/// that was before the list was asked for. It does at the server that the space goes to
/// next as well: that is told when they were taken out, and not only when that was said.
#[test]
fn who_is_out_only_here_is_out_since_then_and_not_since_the_list() {
    for asks in [false, true] {
        let w = world(&format!("review36-only-here-{asks}"));
        w.store
            .space_create(&w.alice, space(&w.own), &policy(ANYONE), START)
            .unwrap();
        let says = |w: &W, at: u64, now: u64| {
            let took = w
                .store
                .space_wrote(&w.hosted(), None, did(FAR), rev(at), &[7; 32], now);
            took.unwrap().is_some()
        };
        assert!(says(&w, START + MINUTE, START + MINUTE));
        w.store
            .space_writer_remove(&w.hosted(), did(FAR), START + 3 * MINUTE)
            .unwrap()
            .unwrap();
        w.store.deactivate(ALICE, START + 4 * MINUTE).unwrap();
        let mut copy = Vec::new();
        meta::head_with(
            space(&w.own),
            &policy(ANYONE),
            &meta::AllTakenOut::new(),
            &mut copy,
        );
        let still_in = meta::Writer {
            did: did(FAR),
            repo_rev: rev(START + MINUTE),
            data: [7; 32],
            space_rev: rev(START + 2 * MINUTE),
        };
        meta::writer(&still_in, &mut copy);
        meta::end(&mut copy);
        let listed = [OnList {
            did: FAR.to_owned(),
            repo_rev: Some(still_in.repo_rev),
            space_rev: still_in.space_rev,
        }];
        let from = CameFrom {
            server: "https://old.example.com",
            repo_follows: false,
            since: Some(rev(START + 10 * MINUTE)),
            listed: asks.then_some((START + 10 * MINUTE, &listed[..])),
        };
        let now = START + 11 * MINUTE;
        w.store
            .space_meta_import_from(&w.alice, space(&w.own), &mut &copy[..], from, now)
            .unwrap();
        w.store.activate(ALICE, now + 1).unwrap();
        assert!(!w.is(FAR));
        let mut heard = Vec::new();
        let last = Some(rev(START + 9 * MINUTE));
        w.store
            .space_writers(&w.hosted(), last, &mut |one| {
                heard.push((one.did, one.removed));
                true
            })
            .unwrap();
        assert!(heard.contains(&(FAR.to_owned(), true)), "{asks}: {heard:?}");
        let next = world(&format!("review36-only-here-next-{asks}"));
        next.store.deactivate(ALICE, START).unwrap();
        let mut copy = Vec::new();
        w.store.space_meta_export(&w.hosted(), &mut copy).unwrap();
        next.store
            .space_meta_import(&next.alice, space(&w.own), &mut &copy[..], now + 2)
            .unwrap();
        next.store.activate(ALICE, now + 3).unwrap();
        for w in [&w, &next] {
            assert!(!says(w, START + 2 * MINUTE, now + MINUTE));
            assert!(!w.is(FAR));
            assert!(says(w, START + 5 * MINUTE, now + MINUTE), "{asks}");
            assert!(w.is(FAR));
        }
    }
}

/// Bob wrote while the rule did not let him, which took him off the list, and may write
/// again when the keeper leaves. The new host is told nothing of what was refused here.
#[test]
fn the_next_host_is_not_told_of_what_was_refused_here() {
    let w = world("review36-refused");
    let lets = |write: bool, at: u64| {
        let may = Member { read: true, write };
        w.store
            .space_members_put(&w.hosted(), &[(did(BOB), may)], at)
            .unwrap();
    };
    w.store
        .space_create(&w.alice, space(&w.own), &policy(MEMBERS), START)
        .unwrap();
    lets(true, START + 1);
    w.write(&w.bob, START + MINUTE);
    assert!(w.is(BOB));
    lets(false, START + 2 * MINUTE);
    w.write(&w.bob, START + 3 * MINUTE);
    lets(true, START + 4 * MINUTE);
    // Bob may write again, and has not since.
    assert!(!w.is(BOB));
    w.store.deactivate(ALICE, START + 6 * MINUTE).unwrap();
    w.store.spaces_left(&w.alice).unwrap();
    assert!(w.store.space_owed(9).unwrap().is_empty());
}

/// Two were taken out between the list and the archive, and a reader asks for one at a
/// time.
#[test]
fn a_reader_with_short_pages_hears_of_everybody_who_was_taken_out() {
    let w = world("review36-pages");
    w.store.deactivate(ALICE, START).unwrap();
    let one = |who: &str, at: u64| OnList {
        did: who.to_owned(),
        repo_rev: Some(rev(at)),
        space_rev: rev(at),
    };
    let listed = [one(BOB, START), one(FAR, START + 1)];
    let copy = archive_out(&w.own, ANYONE, &[]);
    let from = CameFrom {
        server: "https://old.example.com",
        repo_follows: false,
        since: Some(rev(START + MINUTE)),
        listed: Some((START + MINUTE, &listed)),
    };
    let now = START + 2 * MINUTE;
    w.store
        .space_meta_import_from(&w.alice, space(&w.own), &mut &copy[..], from, now)
        .unwrap();
    let (mut last, mut heard) = (rev(START + MINUTE), Vec::new());
    for _ in 0..3 {
        w.store
            .space_writers(&w.hosted(), Some(last), &mut |one| {
                last = one.space_rev;
                heard.push(one.did);
                false
            })
            .unwrap();
    }
    heard.sort();
    assert_eq!(heard, [BOB, FAR]);
}
