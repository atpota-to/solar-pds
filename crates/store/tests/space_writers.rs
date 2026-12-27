//! A space's set of writers as word comes in from elsewhere: who is let in
//! under which policy, what has changed meanwhile, how many there can be, and
//! whom to ask for news after a sleep.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_space::{Access, Decision, Policy};
use solarpds_store::PowerState;
use solarpds_store::space::{
    Bound, FarWriter, MAX_UNLISTED_WRITERS, MAX_WRITERS, Outcome, Owed, SpaceError, Writer,
};
use space_support::{ALICE, BOB, FAR, START, account, host, number, space, uri};
use space_world::{
    ANYONE, CAROL, DAVE, DAY, HOUR, LISTED, MANAGED, MANAGED_ELSEWHERE, MEMBERS, MINUTE, OPEN,
    PERSONAL, READS, WRITES, World, did, policy, rev, world,
};

const DATA: [u8; 32] = [7; 32];

/// What word of a writer elsewhere comes to, without an app having been asked.
fn wrote(w: &World, uri: &str, who: &str) -> Result<bool, SpaceError> {
    w.store
        .space_wrote(&w.hosted(uri), None, did(who), rev(START), &DATA, START)
        .map(|step| step.is_some())
}

/// Every kind of policy with everybody there is: the authority, a member who
/// writes, one who reads, and a stranger.
#[test]
fn the_policy_says_who_reads_and_whose_word_is_taken() {
    use Decision::{AskManagingApp as Ask, No, Yes};
    let w = world("writers-policy");
    let who = [ALICE, BOB, CAROL, DAVE];
    for (n, (json, write, read)) in [
        (PERSONAL, [Yes, No, No, No], [Yes, No, No, No]),
        (MEMBERS, [Yes, Yes, No, No], [Yes, Yes, Yes, No]),
        (ANYONE, [Yes, Yes, No, Yes], [Yes, Yes, Yes, No]),
        (OPEN, [Yes, Yes, No, No], [Yes, Yes, Yes, Yes]),
        (MANAGED, [Yes, Ask, Ask, Ask], [Yes, Ask, Ask, Ask]),
    ]
    .into_iter()
    .enumerate()
    {
        let own = uri(ALICE, &format!("s{n}"));
        w.create(&own, json, START);
        if matches!(policy(json), Policy::Member { .. }) {
            w.put_members(&own, &[(BOB, WRITES), (CAROL, READS)], START);
        }
        let hosted = w.hosted(&own);
        for ((who, write), read) in who.iter().zip(write).zip(read) {
            let member = w.store.space_member(&hosted, did(who)).unwrap();
            let may = hosted.policy().unwrap().may(
                space(&own).authority(),
                Some(did(who)),
                member,
                Access::Read,
            );
            assert_eq!(may, read, "{who} reads under {json}");
            let taken = wrote(&w, &own, who);
            match write {
                Yes => assert!(matches!(taken, Ok(true)), "{who} under {json}: {taken:?}"),
                No => assert!(
                    matches!(taken, Err(SpaceError::MayNotWrite)),
                    "{who} under {json}: {taken:?}"
                ),
                Ask => assert!(
                    matches!(taken, Err(SpaceError::NotJudged)),
                    "{who} under {json}: {taken:?}"
                ),
            }
            assert_eq!(w.live(&own).contains(&(*who).to_owned()), write == Yes);
        }
    }
}

#[test]
fn what_an_app_said_counts_only_under_the_policy_it_was_asked_under() {
    let w = world("writers-app");
    let own = uri(ALICE, "own");
    let read = w.create(&own, MANAGED, START);
    let wrote = |judged: &str| {
        w.store.space_wrote(
            &read,
            Some(&policy(judged)),
            did(CAROL),
            rev(START),
            &DATA,
            START,
        )
    };
    let to = |json: &str| {
        w.store
            .space_update(&w.hosted(&own), &policy(json), START)
            .unwrap();
    };
    // Another app was asked, or the space has another one by now.
    assert!(matches!(
        wrote(MANAGED_ELSEWHERE),
        Err(SpaceError::NotJudged)
    ));
    to(MANAGED_ELSEWHERE);
    assert!(matches!(wrote(MANAGED), Err(SpaceError::NotJudged)));
    // It has a list by now, and the app has no say.
    to(MEMBERS);
    assert!(matches!(wrote(MANAGED), Err(SpaceError::MayNotWrite)));
    assert_eq!(w.count("space_writer"), 0);
    w.put_members(&own, &[(CAROL, WRITES)], START);
    assert!(wrote(MANAGED).unwrap().is_some());

    // It went away and came back: nothing has changed that counts.
    let other = uri(ALICE, "other");
    let read = w.create(&other, MANAGED, START);
    for json in [PERSONAL, MANAGED] {
        w.store
            .space_update(&w.hosted(&other), &policy(json), START)
            .unwrap();
    }
    let step = w
        .store
        .space_wrote(
            &read,
            Some(&policy(MANAGED)),
            did(CAROL),
            rev(START),
            &DATA,
            START,
        )
        .unwrap()
        .unwrap();
    assert_eq!(step.prev, None);
    assert_eq!(w.hosted(&other).rev, Some(step.rev));
}

/// A space that had a list when the word came, and leaves it to an app by the
/// time it is taken.
#[test]
fn a_policy_that_changes_to_an_apps_has_the_app_asked() {
    let w = world("writers-to-app");
    let own = uri(ALICE, "own");
    let read = w.create(&own, ANYONE, START);
    w.store
        .space_update(&read, &policy(MANAGED), START)
        .unwrap();
    let taken = w
        .store
        .space_wrote(&read, None, did(CAROL), rev(START), &DATA, START);
    assert!(matches!(taken, Err(SpaceError::NotJudged)), "{taken:?}");
}

#[test]
fn word_of_a_space_that_has_gone_meanwhile_is_not_taken() {
    let w = world("writers-gone");
    let own = uri(ALICE, "own");
    let read = w.create(&own, ANYONE, START);
    let wrote = || {
        w.store
            .space_wrote(&read, None, did(CAROL), rev(START), &DATA, START)
    };
    w.store.space_delete(&read, START).unwrap();
    assert!(matches!(wrote(), Err(SpaceError::NoSpace)));
    w.create(&own, ANYONE, START);
    assert!(wrote().unwrap().is_some());
    w.store.spaces_left(&w.alice).unwrap();
    assert!(matches!(wrote(), Err(SpaceError::NoSpace)));
    assert_eq!(w.count("space_writer"), 0);
}

/// The word was on its way when the authority took the writer out: what it
/// says had been written by then.
#[test]
fn word_that_was_judged_before_its_writer_was_taken_out_does_not_bring_it_back() {
    let w = world("writers-meanwhile");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.wrote(&own, CAROL, START).unwrap();
    let read = w.hosted(&own);
    let step = w
        .store
        .space_writer_remove(&read, did(CAROL), START + 1)
        .unwrap()
        .unwrap();
    assert_eq!(step.prev, read.rev);

    let late = |rev_at: u64, data: &[u8; 32]| {
        w.store
            .space_wrote(&read, None, did(CAROL), rev(rev_at), data, START + 9)
            .unwrap()
    };
    assert_eq!(late(START + 2, &[8; 32]), None);
    assert_eq!(w.live(&own), [""; 0]);
    assert_eq!(w.hosted(&own).rev, Some(step.rev));
    // It is known from then on, so that it does not come back by itself later.
    let row = &w.writers(&own)[CAROL];
    assert_eq!((row.repo_rev, &*row.data), (rev(START + 2), &[8; 32][..]));
    assert_eq!(w.wrote(&own, CAROL, START + 2), None);
    // And an older one changes nothing of that.
    assert_eq!(late(START + 1, &[9; 32]), None);
    assert_eq!(w.writers(&own)[CAROL].data, [8; 32]);

    // What is written afterwards does bring it back.
    let step = w.wrote(&own, CAROL, START + 3).unwrap();
    assert_eq!(w.live(&own), [CAROL]);
    assert_eq!(w.writers(&own)[CAROL].space_rev, step.rev);
}

#[test]
fn word_that_is_known_or_older_makes_no_step() {
    let w = world("writers-known");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    let first = w.wrote(&own, CAROL, START + 5).unwrap();
    let before = w.writers(&own);
    for at in [START + 5, START + 4] {
        let again = w
            .store
            .space_wrote(
                &w.hosted(&own),
                None,
                did(CAROL),
                rev(at),
                &[1; 32],
                START + 9,
            )
            .unwrap();
        assert_eq!(again, None);
    }
    assert_eq!(w.writers(&own), before);
    assert_eq!(w.hosted(&own).rev, Some(first.rev));
    let next = w.wrote(&own, CAROL, START + 6).unwrap();
    assert_eq!(next.prev, Some(first.rev));
}

#[test]
fn a_revision_more_than_five_minutes_ahead_is_not_taken() {
    let w = world("writers-ahead");
    let own = uri(ALICE, "own");
    let hosted = w.create(&own, ANYONE, START);
    let wrote = |at: u64| {
        w.store
            .space_wrote(&hosted, None, did(CAROL), rev(at), &DATA, START)
    };
    assert!(matches!(
        wrote(START + 5 * MINUTE + 1),
        Err(SpaceError::FutureRev)
    ));
    assert!(wrote(START + 5 * MINUTE).unwrap().is_some());
    // The space's own revision goes by the clock here.
    assert!(w.hosted(&own).rev.unwrap() < rev(START + MINUTE));
}

#[test]
fn writers_are_listed_by_when_they_were_last_heard_of() {
    let w = world("writers-list");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.wrote(&own, CAROL, START).unwrap();
    let dave = w.wrote(&own, DAVE, START + 1).unwrap();
    let bob = w.write(&w.bob, &own, START + 2);
    let carol = w.wrote(&own, CAROL, START + 3).unwrap();
    let removed = w
        .store
        .space_writer_remove(&w.hosted(&own), did(BOB), START + 4)
        .unwrap()
        .unwrap();
    let list = |after, most: usize| {
        let mut found: Vec<Writer> = Vec::new();
        w.store
            .space_writers(&w.hosted(&own), after, &mut |writer| {
                found.push(writer);
                found.len() < most
            })
            .unwrap();
        found
    };
    let expected = [
        Writer {
            did: DAVE.to_owned(),
            repo_rev: rev(START + 1),
            data: DATA,
            space_rev: dave.rev,
            removed: false,
        },
        Writer {
            did: CAROL.to_owned(),
            repo_rev: rev(START + 3),
            data: DATA,
            space_rev: carol.rev,
            removed: false,
        },
        Writer {
            did: BOB.to_owned(),
            repo_rev: bob.rev,
            data: bob.data,
            space_rev: removed.rev,
            removed: true,
        },
    ];
    assert_eq!(list(None, 9), expected);
    assert_eq!(list(None, 1), expected[..1]);
    assert_eq!(list(Some(dave.rev), 9), expected[1..]);
    assert_eq!(list(Some(removed.rev), 9), []);
    assert_eq!(
        list(solarpds_syntax::Tid::parse("jzzzzzzzzzzzz").ok(), 9),
        []
    );
}

#[test]
fn a_writer_is_taken_out_once_and_comes_back_by_what_it_writes_next() {
    let w = world("writers-out");
    let own = uri(ALICE, "own");
    let hosted = w.create(&own, ANYONE, START);
    let out = |who: &str| {
        w.store
            .space_writer_remove(&hosted, did(who), START + 1)
            .unwrap()
    };
    assert_eq!(out(CAROL), None);
    assert_eq!(w.hosted(&own).rev, None);
    w.wrote(&own, CAROL, START).unwrap();
    assert!(out(CAROL).is_some());
    assert_eq!(out(CAROL), None);
    assert_eq!(w.wrote(&own, CAROL, START), None);
    assert!(w.wrote(&own, CAROL, START + 2).is_some());
    assert_eq!(w.live(&own), [CAROL]);
}

/// Anybody can write to a space that lets them, from as many accounts as they
/// like. A member's word has a place all the same.
#[test]
fn strangers_who_fill_a_space_do_not_keep_a_member_out() {
    let w = world("writers-full");
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.put_members(&own, &[(BOB, WRITES), (CAROL, WRITES)], START);
    w.strangers(&own, 1, MAX_UNLISTED_WRITERS);
    let full = |who: &str| {
        matches!(
            wrote(&w, &own, who),
            Err(SpaceError::TooMany(Bound::Writers))
        )
    };
    assert!(full(DAVE));
    assert!(
        wrote(&w, &own, "did:web:n1.test").unwrap(),
        "it is in already"
    );
    assert!(wrote(&w, &own, CAROL).unwrap());
    // Still full for strangers, with fewer than there can be of all.
    assert!(full(DAVE));
    // Members who go off the list count as strangers from then on.
    w.store
        .space_members_remove(&w.hosted(&own), &[did(CAROL)], START)
        .unwrap();
    assert!(full(DAVE));

    let packed = uri(ALICE, "packed");
    w.create(&packed, ANYONE, START);
    w.put_members(&packed, &[(CAROL, WRITES)], START);
    w.strangers(&packed, 1, MAX_WRITERS);
    assert!(matches!(
        wrote(&w, &packed, CAROL),
        Err(SpaceError::TooMany(Bound::Writers))
    ));
    assert!(
        wrote(&w, &packed, ALICE).unwrap(),
        "the authority has a place"
    );
    // Those taken out more than three days ago make room, and no others.
    let hosted = w.hosted(&packed);
    let out = |who: &str, at: u64| {
        w.store
            .space_writer_remove(&hosted, did(who), at)
            .unwrap()
            .unwrap();
    };
    out("did:web:n5.test", START - 72 * HOUR);
    out("did:web:n6.test", START - 72 * HOUR - 1);
    // The authority's was one more than there is room for.
    assert!(matches!(
        wrote(&w, &packed, CAROL),
        Err(SpaceError::TooMany(Bound::Writers))
    ));
    assert_eq!(w.writers(&packed).len() as i64, MAX_WRITERS + 1);
    out("did:web:n7.test", START - 72 * HOUR - 1);
    assert!(wrote(&w, &packed, CAROL).unwrap());
    let writers = w.writers(&packed);
    let kept = [5, 6, 7].map(|n| writers.contains_key(&format!("did:web:n{n}.test")));
    assert_eq!(kept, [true, false, false]);
}

/// Who writes in a space of an account here, under an app's policy, and has
/// their repo here too: the app has to be asked, and no commit can.
#[test]
fn an_account_here_waits_for_the_app_and_is_judged_like_anybody_else() {
    let w = world("writers-judge");
    let own = uri(ALICE, "own");
    w.create(&own, MANAGED, START);
    w.write(&w.bob, &own, START);
    let done = w.write(&w.bob, &own, START + 1);
    let expected = Owed::Judge {
        repo: done.repo,
        space: own.clone(),
        did: BOB.to_owned(),
        rev: done.rev,
        data: done.data,
        owed_since: None,
        tries: 0,
    };
    assert_eq!(w.owed(), std::slice::from_ref(&expected));
    let w = w.restart();
    assert_eq!(w.owed(), std::slice::from_ref(&expected));

    // An authority that is not active may be anywhere: it is for the server
    // that its document names to hear of it, and to ask the app.
    w.store.deactivate(ALICE, START).unwrap();
    assert_eq!(
        w.owed(),
        [Owed::Repo {
            repo: done.repo,
            space: own.clone(),
            did: BOB.to_owned(),
            rev: done.rev,
            data: done.data,
            owed_since: None,
            tries: 0,
        }]
    );
    w.store.activate(ALICE, START).unwrap();
    assert_eq!(w.owed(), std::slice::from_ref(&expected));

    // It does not answer.
    w.store
        .space_outcome(&expected, Outcome::Again, START + 2)
        .unwrap();
    assert!(matches!(
        w.owed()[..],
        [Owed::Judge {
            owed_since: Some(since),
            tries: 1,
            ..
        }] if since == START + 2
    ));

    // It says yes.
    let hosted = w.hosted(&own);
    let step = w
        .store
        .space_wrote(
            &hosted,
            hosted.policy(),
            did(BOB),
            done.rev,
            &done.data,
            START + 3,
        )
        .unwrap();
    assert!(step.is_some());
    w.store
        .space_outcome(&expected, Outcome::Told, START + 3)
        .unwrap();
    assert_eq!(w.owed(), []);
    assert_eq!(w.live(&own), [BOB]);
    assert_eq!(w.writers(&own)[BOB].repo_rev, done.rev);

    // Next time it says no: there is nothing to take, and nothing is owed.
    w.write(&w.bob, &own, START + 4);
    w.store
        .space_outcome(&w.owed()[0], Outcome::Refused, START + 4)
        .unwrap();
    assert_eq!(w.owed(), []);
    assert_eq!(w.writers(&own)[BOB].repo_rev, done.rev);
}

/// An app's policy gives way to a list: what waits for the app is still
/// handed out, and the list says.
#[test]
fn what_waits_for_an_app_is_judged_by_the_policy_that_follows() {
    let w = world("writers-judge-list");
    let own = uri(ALICE, "own");
    w.create(&own, MANAGED, START);
    let done = w.write(&w.bob, &own, START);
    w.store
        .space_update(&w.hosted(&own), &policy(ANYONE), START)
        .unwrap();
    let owed = w.owed();
    assert!(matches!(owed[..], [Owed::Judge { .. }]));
    w.store
        .space_wrote(&w.hosted(&own), None, did(BOB), done.rev, &done.data, START)
        .unwrap()
        .unwrap();
    w.store
        .space_outcome(&owed[0], Outcome::Told, START)
        .unwrap();
    assert_eq!((w.owed(), w.live(&own)), (vec![], vec![BOB.to_owned()]));
}

/// One policy that cannot be read, whatever wrote it, does not keep everybody
/// else from hearing what they are owed.
#[test]
fn a_policy_that_cannot_be_read_holds_up_nothing_else() {
    let w = world("writers-corrupt");
    let own = uri(ALICE, "own");
    w.create(&own, MANAGED, START);
    w.write(&w.bob, &own, START);
    w.write(&w.bob, &uri(FAR, "one"), START);
    host(&w.db, &w.alice, &own, r#"{"$type":"com.example.policy"}"#);
    assert_eq!(w.owed().len(), 2);
    w.store.deactivate(ALICE, START).unwrap();
    assert_eq!(w.owed().len(), 2);
}

/// Those that are stuck come first each time, and whoever asks passes over
/// them.
#[test]
fn what_is_owed_is_handed_out_until_enough_has_been() {
    let w = world("writers-each");
    let spaces: Vec<String> = (0..5).map(|n| uri(FAR, &format!("s{n}"))).collect();
    for uri in &spaces {
        w.write(&w.bob, uri, START);
    }
    let mut seen = Vec::new();
    w.store
        .space_each_owed(&mut |owed| {
            if let Owed::Repo { space, .. } = owed {
                seen.push(space);
            }
            seen.len() < 4
        })
        .unwrap();
    assert_eq!(seen, spaces[..4]);
    assert_eq!(w.store.space_owed(2).unwrap().len(), 2);
    assert_eq!(w.store.space_owed(0).unwrap(), []);
}

#[test]
fn those_who_wrote_lately_elsewhere_are_the_ones_to_ask_after_a_sleep() {
    let w = world("writers-elsewhere");
    let now = START + 60 * DAY;
    let (one, two) = (uri(ALICE, "one"), uri(ALICE, "two"));
    for uri in [&one, &two] {
        w.create(uri, ANYONE, START);
        w.wrote(uri, CAROL, now - 30 * DAY).unwrap();
        w.wrote(uri, DAVE, now - 1).unwrap();
        w.write(&w.bob, uri, now - 1);
    }
    let ask = |w: &World, after: Option<&FarWriter>, most: usize| -> Vec<(String, String)> {
        let found = w.store.space_writers_elsewhere(false, after, now, most);
        let found = found.unwrap().into_iter();
        found.map(|one| (one.space, one.did)).collect()
    };
    let all = [
        (one.clone(), CAROL.to_owned()),
        (one.clone(), DAVE.to_owned()),
        (two.clone(), CAROL.to_owned()),
        (two.clone(), DAVE.to_owned()),
    ];
    assert_eq!(ask(&w, None, 9), all);
    // A few at a time come to the same.
    let mut after: Option<FarWriter> = None;
    let mut found = Vec::new();
    while let Some(next) = w
        .store
        .space_writers_elsewhere(false, after.as_ref(), now, 1)
        .unwrap()
        .pop()
    {
        let known = w.writers(&next.space)[&next.did].repo_rev;
        assert_eq!(next.repo_rev, Some(known));
        found.push((next.space.clone(), next.did.clone()));
        after = Some(next);
    }
    assert_eq!(found, all);
    // Who is on the list of a space is asked for by themselves, and only
    // there.
    let listed = |w: &World| -> Vec<(String, String)> {
        let found = w.store.space_writers_elsewhere(true, None, now, 9).unwrap();
        found.into_iter().map(|one| (one.space, one.did)).collect()
    };
    assert_eq!(listed(&w), []);
    w.put_members(&two, &[(BOB, WRITES), (CAROL, WRITES)], START);
    assert_eq!(listed(&w), all[2..3]);
    assert_eq!(
        ask(&w, None, 9),
        [all[0].clone(), all[1].clone(), all[3].clone()]
    );
    w.conn.execute("DELETE FROM space_member", []).unwrap();

    // Not one who has not written for longer, nor one who was taken out.
    let old = "did:web:old.test";
    w.wrote(&one, old, now - 30 * DAY - 1).unwrap();
    w.store
        .space_writer_remove(&w.hosted(&one), did(CAROL), now)
        .unwrap();
    assert_eq!(ask(&w, None, 9), all[1..]);
    // An account that has moved away is elsewhere.
    w.store.deactivate(BOB, now).unwrap();
    assert_eq!(ask(&w, None, 9).len(), 5);
    w.store.activate(BOB, now).unwrap();
    // Nobody for a space that is deleted, nor for one whose authority could
    // not ask, nor while the news could not be kept.
    w.store.space_delete(&w.hosted(&two), now).unwrap();
    assert_eq!(ask(&w, None, 9), all[1..2]);
    w.power(PowerState::Waking);
    assert_eq!(ask(&w, None, 9), []);
    w.power(PowerState::Awake);
    w.store.deactivate(ALICE, now).unwrap();
    assert_eq!(ask(&w, None, 9), []);
}

/// Of those on a list who may write, whoever is not among the writers is the one
/// to ask. Each has a chance, whoever else there is.
#[test]
fn whoever_is_on_a_list_and_is_no_writer_may_have_written_during_a_sleep() {
    let w = world("writers-unheard");
    let (one, two) = (uri(ALICE, "one"), uri(ALICE, "two"));
    let unheard = |luck: u64, most: usize| -> Vec<(String, String)> {
        let found = w.store.space_members_unheard(luck, most).unwrap();
        found.into_iter().map(|one| (one.space, one.did)).collect()
    };
    assert_eq!(unheard(7, 9), [], "there is no list");
    for uri in [&one, &two] {
        w.create(uri, MEMBERS, START);
        let list = [(BOB, WRITES), (CAROL, WRITES), (DAVE, READS)];
        w.put_members(uri, &list, START);
    }
    // Not Bob, who is here, nor Dave, who may only read.
    let carol = |uri: &String| (uri.clone(), CAROL.to_owned());
    for luck in 0..64 {
        let mut found = unheard(luck * 1_234_567, 9);
        found.sort();
        assert_eq!(found, [carol(&one), carol(&two)], "{luck}");
        assert_eq!(unheard(luck, 1).len(), 1);
    }
    let found = w.store.space_members_unheard(7, 9).unwrap();
    assert!(found.iter().all(|one| one.repo_rev.is_none()));
    // Nor one who has written, whenever that was.
    w.wrote(&one, CAROL, START).unwrap();
    assert_eq!(unheard(7, 9), [carol(&two)]);
    w.wrote(&two, CAROL, START).unwrap();
    assert_eq!(unheard(7, 9), []);
    // One who was taken out may have written since. What they had written before that is
    // no news.
    w.store
        .space_writer_remove(&w.hosted(&two), did(CAROL), START + 5)
        .unwrap();
    let found = w.store.space_members_unheard(7, 9).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((&found[0].space, found[0].did.as_str()), (&two, CAROL));
    let out = found[0].repo_rev.unwrap();
    assert_eq!(out.timestamp_micros(), START + 5);
    assert!(out > rev(START + 5));
    // An account that has moved away is elsewhere.
    w.store.deactivate(BOB, START).unwrap();
    assert_eq!(unheard(7, 9).len(), 3);
    // Nobody for a space that is deleted, nor for one whose authority could not
    // ask, nor while the news could not be kept.
    w.store.space_delete(&w.hosted(&two), START).unwrap();
    assert_eq!(unheard(7, 9), [(one.clone(), BOB.to_owned())]);
    w.power(PowerState::Waking);
    assert_eq!(unheard(7, 9), []);
    w.power(PowerState::Awake);
    w.store.deactivate(ALICE, START).unwrap();
    assert_eq!(unheard(7, 9), []);
}

/// A list can be longer than what is looked at, and nearly everybody on it may
/// have written.
#[test]
fn of_a_long_list_each_who_was_never_heard_of_is_found_some_time() {
    let w = world("writers-unheard-many");
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    let id = w.id(&own);
    let tx = w.conn.unchecked_transaction().unwrap();
    let letters = b"abcdefghijklmnopqrstuvwxyz234567";
    let name = |n: usize| {
        let at = |n: usize| char::from(letters[n % 32]);
        format!("did:plc:{}{}{}{n:021}", at(n / 32), at(n), at(n / 1024))
    };
    for n in 0..5_000 {
        tx.execute(
            "INSERT INTO space_member (space, did, read, write) VALUES (?1, ?2, 1, 1)",
            (id, name(n)),
        )
        .unwrap();
        if n % 50 != 0 {
            tx.execute(
                "INSERT INTO space_writer (space, did, repo_rev, data, space_rev)
                 VALUES (?1, ?2, ?3, zeroblob(32), ?3)",
                (id, name(n), number(rev(START))),
            )
            .unwrap();
        }
    }
    tx.commit().unwrap();
    let mut found = std::collections::BTreeSet::new();
    let mut luck = 1_u64;
    for _ in 0..60 {
        luck = luck.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let some = w.store.space_members_unheard(luck >> 8, 64).unwrap();
        assert!((1..=64).contains(&some.len()), "{}", some.len());
        found.extend(some.into_iter().map(|one| one.did));
    }
    assert_eq!(found.len(), 100);
    // Those who may only read are not among them, and take their room in what
    // is looked at.
    w.conn
        .execute("UPDATE space_member SET write = 0", [])
        .unwrap();
    w.conn
        .execute(
            "UPDATE space_member SET write = 1 WHERE did = ?1",
            [name(50)],
        )
        .unwrap();
    let times = (0..60).filter(|_| {
        luck = luck.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let found = w.store.space_members_unheard(luck >> 8, 64).unwrap();
        assert!(found.iter().all(|one| one.did == name(50)));
        found.len() == 1
    });
    assert!((1..60).contains(&times.count()));
    // The rows are made up, and no revision of the space goes with them.
    w.conn.execute("DELETE FROM space_writer", []).unwrap();
}

/// An account here had written in it while it was elsewhere, and its host there
/// never answered.
#[test]
fn a_space_that_comes_here_hears_of_what_was_still_owed_to_its_old_host() {
    let w = world("writers-came");
    let far = uri(FAR, "one");
    let done = w.write(&w.bob, &far, START);
    let owed = w.owed();
    assert!(matches!(owed[..], [Owed::Repo { .. }]));
    // Its host had long been given up on.
    w.store
        .space_outcome(&owed[0], Outcome::GivenUp, START)
        .unwrap();
    assert_eq!(w.owed(), []);

    let far_account = account(&w.store, FAR, true);
    w.store
        .space_create(&far_account, space(&far), &policy(ANYONE), START)
        .unwrap();
    let owed = w.owed();
    assert!(
        matches!(&owed[..], [Owed::Judge { rev, .. }] if *rev == done.rev),
        "{owed:?}"
    );
    // The space moves away again before that is settled: its new host has
    // heard nothing, whatever this one says now.
    w.store.deactivate(FAR, START).unwrap();
    w.store.spaces_left(&far_account).unwrap();
    w.store
        .space_outcome(&owed[0], Outcome::Told, START)
        .unwrap();
    assert!(matches!(w.owed()[..], [Owed::Repo { .. }]));
}

/// The space's own revision goes up through everything that can happen to it,
/// also when the clock goes back.
#[test]
fn a_spaces_revision_never_goes_back() {
    let w = world("writers-revision");
    let own = uri(ALICE, "own");
    let mut last = None;
    let mut check = |w: &World, what: &str| {
        let rev = w.hosted(&own).rev;
        assert!(rev > last, "{what}");
        last = rev;
    };
    w.create(&own, ANYONE, START);
    w.write(&w.alice, &own, START + DAY);
    check(&w, "a write");
    w.wrote(&own, CAROL, START).unwrap();
    check(&w, "word from elsewhere, by a clock that has gone back");
    let hosted = w.hosted(&own);
    w.store
        .space_writer_remove(&hosted, did(CAROL), START)
        .unwrap();
    check(&w, "a writer taken out");
    let mut archive = Vec::new();
    w.store.space_meta_export(&hosted, &mut archive).unwrap();
    w.store.space_delete(&hosted, START).unwrap();
    check(&w, "a deletion");
    w.create(&own, ANYONE, START);
    w.wrote(&own, CAROL, START + 1).unwrap();
    check(&w, "made again");
    w.store
        .space_meta_import(&w.alice, space(&own), &mut &archive[..], START + DAY)
        .unwrap();
    check(&w, "an archive from before");
    w.store.spaces_left(&w.alice).unwrap();
    w.store
        .space_meta_import(&w.alice, space(&own), &mut &archive[..], START + DAY)
        .unwrap();
    check(&w, "gone and come back");
    assert_eq!(
        w.store.space_newest_micros().unwrap(),
        w.hosted(&own).rev.map(|rev| rev.timestamp_micros())
    );
    assert!(number(w.hosted(&own).rev.unwrap()) > 0);
}

/// A write by somebody here is a step of the space at the same moment, and
/// whoever follows it is told both revisions. If they were one and the same it
/// would not be seen when one is taken for the other.
#[test]
fn a_space_is_never_at_the_same_revision_as_a_repo_in_it() {
    let w = world("writers-apart");
    let own = uri(ALICE, "own");
    w.create(&own, LISTED, START);
    let check = |w: &World| {
        let all = w.writers(&own);
        for (who, row) in &all {
            let others = all.values().map(|other| other.space_rev);
            assert!(others.into_iter().all(|rev| rev != row.repo_rev), "{who}");
        }
        assert!(
            all.values()
                .all(|row| Some(row.space_rev) <= w.hosted(&own).rev)
        );
        all
    };
    assert!(check(&w)[ALICE].space_rev > check(&w)[ALICE].repo_rev);
    // All of it at one moment, by a clock that then goes back.
    for now in [START, START, START - DAY, START + DAY, START + DAY] {
        w.put_members(&own, &[(BOB, WRITES)], now);
        w.write(&w.bob, &own, now);
        check(&w);
        w.write(&w.alice, &own, now);
        check(&w);
    }
    assert_eq!(check(&w).len(), 2);
    // Nor once all of them are new after a store has been put back.
    w.store.space_renew(START + DAY).unwrap();
    assert_eq!(check(&w).len(), 2);
}
