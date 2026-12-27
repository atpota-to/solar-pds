//! The services that asked to be told of what happens in a space: how many
//! there can be and which goes first, renewals, what they are owed when they
//! have lapsed or the space is deleted, and what is left after a restart.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_store::space::{
    Bound, Listener, MAX_LISTENERS, MAX_LISTENERS_EACH, MAX_LISTENERS_UNNAMED, Outcome, Owed,
    SpaceError,
};
use solarpds_store::{Error, PowerState};
use space_support::{ALICE, BOB, START, uri};
use space_world::{ANYONE, CAROL, HOUR, MANAGED, MEMBERS, MINUTE, READS, World, policy, world};

/// A space with nobody in it that anybody writes to.
fn room(name: &str) -> (World, String) {
    let w = world(name);
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    (w, own)
}

/// What the row of a registration says: when it ends, what it is owed, since
/// when, and how often telling it has failed.
fn row(w: &World, endpoint: &str) -> Option<(u64, i64, Option<u64>, i64)> {
    use rusqlite::OptionalExtension;
    w.conn
        .query_row(
            "SELECT expires, owed, owed_since, tries FROM space_listener WHERE endpoint = ?1",
            [endpoint],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get(1)?,
                    r.get::<_, Option<i64>>(2)?.map(|at| at as u64),
                    r.get(3)?,
                ))
            },
        )
        .optional()
        .unwrap()
}

/// The endpoints that are owed something, and whether it is that the space was
/// deleted.
fn owed(w: &World) -> Vec<(String, bool)> {
    let owed = w.owed().into_iter().filter_map(|owed| match owed {
        Owed::Listener {
            endpoint, deleted, ..
        } => Some((endpoint, deleted)),
        _ => None,
    });
    owed.collect()
}

/// What came of telling the only one that is owed something.
fn outcome(w: &World, outcome: Outcome, now: u64) {
    let owed = w.owed();
    assert_eq!(owed.len(), 1, "{owed:?}");
    w.store.space_outcome(&owed[0], outcome, now).unwrap();
}

fn full(result: Result<Option<solarpds_syntax::Tid>, SpaceError>) -> bool {
    match result {
        Ok(_) => false,
        Err(SpaceError::TooMany(Bound::Listeners)) => true,
        Err(e) => panic!("{e:?}"),
    }
}

/// The same `who` for every four, who is a DID or a network.
fn who(n: usize, named: bool) -> String {
    let n = n / MAX_LISTENERS_EACH;
    if named {
        format!("did:web:n{n}.test")
    } else {
        format!("192.0.2.{n}")
    }
}

#[test]
fn a_service_that_registers_hears_from_the_revision_it_is_answered() {
    let (w, own) = room("listeners-first");
    assert_eq!(w.told(&own, START), [""; 0]);
    let answered = w
        .listen(&own, ("https://a.test/", CAROL), START + HOUR, START)
        .unwrap();
    assert_eq!(answered, None, "nothing has happened in it");
    let step = w.wrote(&own, CAROL, START).unwrap();
    let answered = w
        .listen(&own, ("https://b.test/", CAROL), START + HOUR, START)
        .unwrap();
    assert_eq!(answered, Some(step.rev));
    assert_eq!(
        w.store.space_listeners(&own, START).unwrap(),
        [
            ("https://a.test/".to_owned(), "secret".to_owned()),
            ("https://b.test/".to_owned(), "secret".to_owned())
        ]
    );
    // Until it ends, and not after.
    assert_eq!(w.told(&own, START + HOUR - 1).len(), 2);
    assert_eq!(w.told(&own, START + HOUR).len(), 0);

    // The endpoint and the secret together are one registration.
    let has = |endpoint: &str, token: &str| {
        w.store
            .space_has_listener(&w.hosted(&own), endpoint, token)
            .unwrap()
    };
    assert!(has("https://a.test/", "secret"));
    assert!(!has("https://a.test/", "another"));
    assert!(!has("https://c.test/", "secret"));
    // Nobody is told by an authority that is not active, nor of a space that
    // is not here.
    assert_eq!(w.told(&uri(BOB, "own"), START), [""; 0]);
    w.store.deactivate(ALICE, START).unwrap();
    assert_eq!(w.told(&own, START), [""; 0]);
}

/// The sixty-fifth, in every case there is.
#[test]
fn when_there_are_as_many_as_can_be_a_lapsed_one_goes_or_the_new_one_does() {
    let (w, own) = room("listeners-65");
    let until = START + HOUR;
    let name = |n: usize| format!("https://n{n:02}.test/");
    // Forty-eight of nobody in particular, which is all there can be of those.
    for n in 0..MAX_LISTENERS_UNNAMED {
        w.listen(&own, (&name(n), &who(n, false)), until + n as u64, START)
            .unwrap();
    }
    let stranger = ("https://stranger.test/", "198.51.100.7");
    assert!(full(w.listen(&own, stranger, until, START)));
    // And the rest of those who said who they are.
    for n in MAX_LISTENERS_UNNAMED..MAX_LISTENERS {
        w.listen(&own, (&name(n), &who(n, true)), until + n as u64, START)
            .unwrap();
    }
    let named = ("https://named.test/", CAROL);
    assert!(full(w.listen(&own, stranger, until, START)));
    assert!(full(w.listen(&own, named, until, START)));
    assert_eq!(w.told(&own, START).len(), MAX_LISTENERS);
    // A renewal needs no place.
    w.listen(&own, (&name(3), &who(3, false)), until + 3, START)
        .unwrap();

    // One that said who it was has lapsed: a stranger may not have its place,
    // since the strangers have all of theirs, and somebody with a name may.
    w.conn
        .execute(
            "UPDATE space_listener SET expires = ?1 WHERE endpoint = ?2",
            (START as i64, name(50)),
        )
        .unwrap();
    assert!(full(w.listen(&own, stranger, until, START)));
    w.listen(&own, named, 2 * until, START).unwrap();
    assert_eq!(row(&w, &name(50)), None);
    assert_eq!(w.count("space_listener"), MAX_LISTENERS as i64);

    // Of several that have lapsed the one goes that did so first.
    let now = until + 5;
    w.listen(&own, stranger, 2 * until, now).unwrap();
    assert_eq!(row(&w, &name(0)), None);
    assert!(row(&w, &name(1)).is_some());

    // One that was told so goes before one that was not, however long ago that
    // one lapsed; and of those that were told, the one told longest ago.
    let set = |n: usize, owed: i64, since: u64| {
        w.conn
            .execute(
                "UPDATE space_listener SET owed = ?1, owed_since = ?2 WHERE endpoint = ?3",
                (owed, since as i64, name(n)),
            )
            .unwrap();
    };
    set(1, 1, now - 3);
    set(2, 3, now - 1);
    set(4, 3, now - 2);
    for (n, gone) in [4, 2, 1].into_iter().enumerate() {
        let new = format!("https://new{n}.test/");
        let network = format!("203.0.113.{n}");
        w.listen(&own, (&new, &network), 2 * until, now).unwrap();
        assert_eq!(row(&w, &name(gone)), None, "{gone}");
        assert_eq!(w.count("space_listener"), MAX_LISTENERS as i64);
    }
}

/// Fewer of nobody in particular than there may be, and the rest full: then a
/// stranger takes the place of any that has lapsed.
#[test]
fn a_stranger_can_have_a_lapsed_ones_place_while_strangers_have_not_all_of_theirs() {
    let (w, own) = room("listeners-stranger");
    for n in 0..MAX_LISTENERS {
        let until = START + if n == 9 { MINUTE } else { HOUR };
        w.listen(
            &own,
            (&format!("https://n{n}.test/"), &who(n, true)),
            until,
            START,
        )
        .unwrap();
    }
    let stranger = ("https://stranger.test/", "198.51.100.7");
    assert!(full(w.listen(&own, stranger, START + HOUR, START)));
    w.listen(&own, stranger, START + HOUR, START + MINUTE)
        .unwrap();
    assert_eq!(row(&w, "https://n9.test/"), None);
}

#[test]
fn one_account_has_so_many_that_have_not_lapsed() {
    let (w, own) = room("listeners-each");
    for who in [CAROL, "192.0.2.1"] {
        let name = |n: usize| format!("https://{n}.{}.test/", who.len());
        for n in 0..MAX_LISTENERS_EACH {
            let until = START + if n == 0 { MINUTE } else { HOUR };
            w.listen(&own, (&name(n), who), until, START).unwrap();
        }
        let extra = name(MAX_LISTENERS_EACH);
        assert!(full(w.listen(&own, (&extra, who), START + HOUR, START)));
        // One of them has lapsed, which leaves room for a new one.
        let now = START + MINUTE;
        w.listen(&own, (&extra, who), START + HOUR, now).unwrap();
        assert!(row(&w, &name(0)).is_some());
        // And no more for the lapsed one to come back into, also once it was
        // told.
        assert!(full(w.listen(&own, (&name(0), who), START + HOUR, now)));
        w.conn
            .execute(
                "UPDATE space_listener SET owed = 3 WHERE endpoint = ?1",
                [name(0)],
            )
            .unwrap();
        assert!(full(w.listen(&own, (&name(0), who), START + HOUR, now)));
        // Whoever registered first is who it counts as, whoever renews it.
        w.listen(&own, (&name(1), BOB), START + HOUR, now).unwrap();
        assert_eq!(answers(&w, &name(1)), who);
        // But for one that has lapsed and has no place among theirs: another
        // for whom it is renewed is not refused for that, and it is theirs.
        let other = "did:web:other.test";
        w.listen(&own, (&name(0), other), START + HOUR, now)
            .unwrap();
        assert_eq!(answers(&w, &name(0)), other);
        assert!(w.told(&own, now).contains(&name(0)));
    }
}

/// Who answers for a registration.
fn answers(w: &World, endpoint: &str) -> String {
    let who = "SELECT who FROM space_listener WHERE endpoint = ?1";
    w.conn.query_row(who, [endpoint], |row| row.get(0)).unwrap()
}

/// A registration that is live, or that has lapsed and has its place among those
/// of whoever it counts as, stays theirs whoever renews it, and nothing is
/// written for that.
#[test]
fn whoever_renews_a_registration_it_counts_as_whoever_made_it() {
    let (w, own) = room("listeners-stays");
    let app = "https://app.test/";
    w.listen(&own, (app, CAROL), START + MINUTE, START).unwrap();
    let version = || -> i64 {
        let read = "PRAGMA data_version";
        w.conn.query_row(read, [], |row| row.get(0)).unwrap()
    };
    let before = version();
    // Alice, whose space it is, and Bob, who has an account here, are known in
    // it, and Carol is not. The first time it is live, and then it has lapsed.
    for (n, now) in [START, START + 2 * MINUTE].into_iter().enumerate() {
        let until = START + (n as u64 + 1) * MINUTE + MINUTE;
        for who in [ALICE, BOB, "did:web:other.test", "192.0.2.1"] {
            w.listen(&own, (app, who), until, now).unwrap();
            assert_eq!(answers(&w, app), CAROL, "{who}");
        }
    }
    assert_eq!(version(), before);
}

/// One that has lapsed, of somebody who has four others, passes to the first who
/// renews it and has not as many. Nobody comes to more than four by that, and
/// those who did not say who they are to no more places than they may have.
#[test]
fn a_lapsed_registration_passes_on_only_to_who_has_room_for_it() {
    let (w, own) = room("listeners-passes-on");
    let (app, now) = ("https://app.test/", START + 2 * MINUTE);
    w.listen(&own, (app, CAROL), START + MINUTE, START).unwrap();
    let fill = |who: &str| {
        for n in 0..MAX_LISTENERS_EACH {
            let at = format!("https://{n}.{}.test/", who.len());
            w.listen(&own, (&at, who), START + HOUR, now).unwrap();
        }
    };
    let ask = |who: &str| w.listen(&own, (app, who), START + HOUR, now);
    fill(CAROL);
    fill("did:web:busy.test");
    for who in [CAROL, "did:web:busy.test"] {
        assert!(full(ask(who)), "{who}");
    }
    // While nothing is written it can pass to nobody.
    w.power(PowerState::WindingDown);
    assert!(full(ask(BOB)));
    w.power(PowerState::Awake);
    // Those without a name have all of theirs, until one is gone.
    for n in 0..MAX_LISTENERS_UNNAMED {
        let at = format!("https://u{n}.test/");
        w.listen(&own, (&at, &format!("203.0.113.{n}")), START + HOUR, now)
            .unwrap();
    }
    assert!(full(ask("198.51.100.1")));
    assert_eq!(answers(&w, app), CAROL);
    let hosted = w.hosted(&own);
    w.store
        .space_unlisten(&hosted, "https://u0.test/", "secret", "203.0.113.0")
        .unwrap();
    ask("198.51.100.1").unwrap();
    assert_eq!(answers(&w, app), "198.51.100.1");
    // It is live, and so it stays theirs.
    ask(BOB).unwrap();
    assert_eq!(answers(&w, app), "198.51.100.1");
}

/// Gives all the places there are to strangers, who have four each.
fn fill(w: &World, own: &str, until: impl Fn(usize) -> u64) {
    for n in 0..MAX_LISTENERS {
        let endpoint = format!("https://n{n:02}.test/");
        w.listen(own, (&endpoint, &who(n, true)), until(n), START)
            .unwrap();
    }
}

/// While strangers have all the places, whoever is known in the space has one
/// of theirs, and as many as anybody may have.
#[test]
fn somebody_who_is_known_has_the_place_of_a_stranger() {
    for (case, json) in [("members", ANYONE), ("managed", MANAGED)] {
        let w = world(&format!("listeners-known-{case}"));
        let own = uri(ALICE, "own");
        w.create(&own, json, START);
        let until = START + HOUR;
        // One of the last four has lapsed, so those are three. One of the
        // three ends before all others.
        fill(&w, &own, |n| match n {
            62 => START + MINUTE,
            63 => START + 1,
            5 => until - MINUTE,
            _ => until + n as u64,
        });
        let after = START + 2;
        w.listen(
            &own,
            ("https://last.test/", "did:web:last.test"),
            until,
            after,
        )
        .unwrap();
        assert_eq!(row(&w, "https://n63.test/"), None, "it had lapsed");
        let mal = ("https://mal.test/", "did:web:mal.test");
        assert!(full(w.listen(&own, mal, until, after)));
        // Carol is on the list and may read it. Where an app says who may, she
        // writes there.
        if json == ANYONE {
            assert!(full(w.listen(
                &own,
                ("https://c0.test/", CAROL),
                until,
                after
            )));
            w.put_members(&own, &[(CAROL, READS)], START);
        } else {
            assert!(full(w.listen(
                &own,
                ("https://c0.test/", CAROL),
                until,
                after
            )));
            w.strangers(&own, 900, 900);
            w.conn
                .execute("UPDATE space_writer SET did = ?1", [CAROL])
                .unwrap();
        }
        // Of those who have four it is the one that ends first, and not the
        // one that ends before that and is of one who has fewer.
        w.listen(&own, ("https://c0.test/", CAROL), until, after)
            .unwrap();
        assert_eq!(row(&w, "https://n05.test/"), None);
        assert!(row(&w, "https://n62.test/").is_some());
        for n in 1..MAX_LISTENERS_EACH {
            w.listen(&own, (&format!("https://c{n}.test/"), CAROL), until, after)
                .unwrap();
        }
        assert!(full(w.listen(
            &own,
            ("https://c9.test/", CAROL),
            until,
            after
        )));
        // Whoever has an account here is known too, and they are not pushed
        // out by one another.
        w.listen(&own, ("https://alice.test/", ALICE), until, after)
            .unwrap();
        w.listen(&own, ("https://bob.test/", BOB), until, after)
            .unwrap();
        assert_eq!(w.count("space_listener"), MAX_LISTENERS as i64);
        for n in 0..MAX_LISTENERS_EACH {
            assert!(row(&w, &format!("https://c{n}.test/")).is_some());
        }
        assert!(full(w.listen(&own, mal, until, after)));
    }
}

/// Whoever is known pushes out nobody who is. In a space that anybody may
/// write in it makes nobody known to have written there.
#[test]
fn nobody_who_is_known_is_pushed_out_and_a_writer_of_an_open_space_is_not() {
    let (w, own) = room("listeners-all-known");
    let until = START + HOUR;
    fill(&w, &own, |_| until);
    w.wrote(&own, CAROL, START).unwrap();
    assert!(full(w.listen(
        &own,
        ("https://c.test/", CAROL),
        until,
        START
    )));
    let all: Vec<String> = (0..MAX_LISTENERS).map(|n| who(n, true)).collect();
    let mut members: Vec<_> = all.iter().map(|who| (&**who, READS)).collect();
    members.dedup();
    w.put_members(&own, &members, START);
    for (name, who) in [("https://b.test/", BOB), ("https://a.test/", ALICE)] {
        assert!(full(w.listen(&own, (name, who), until, START)));
    }
    // One of them may not read it any more, which is not to be known in it.
    let blocked = solarpds_space::Member {
        read: false,
        write: true,
    };
    w.put_members(&own, &[(&who(20, true), blocked)], START);
    w.listen(&own, ("https://b.test/", BOB), until, START)
        .unwrap();
    assert_eq!(row(&w, "https://n20.test/"), None);
}

/// A new registration may get the number of the one that made way, and is not
/// taken to have been renewed because that one was.
#[test]
fn what_was_remembered_of_the_one_that_made_way_is_not_the_new_ones() {
    let (w, own) = room("listeners-number");
    let until = START + HOUR;
    fill(&w, &own, |n| until + n as u64);
    // The newest is renewed for a day, which is not written yet, and is the
    // only one that is a stranger's.
    let renewed = ("https://n63.test/", &*who(63, true));
    w.listen(&own, renewed, START + 24 * HOUR, START).unwrap();
    let id = |endpoint: &str| -> i64 {
        let sql = "SELECT id FROM space_listener WHERE endpoint = ?1";
        w.conn.query_row(sql, [endpoint], |r| r.get(0)).unwrap()
    };
    let number = id("https://n63.test/");
    w.conn
        .execute(
            "UPDATE space_listener SET who = ?1 WHERE id != ?2",
            (ALICE, number),
        )
        .unwrap();
    let new = "https://bob.test/";
    w.listen(&own, (new, BOB), START + MINUTE, START).unwrap();
    assert_eq!(row(&w, "https://n63.test/"), None);
    assert_eq!(id(new), number);
    let told = w.told(&own, START + MINUTE);
    assert!(!told.contains(&new.to_owned()), "{told:?}");
}

#[test]
fn a_lapsed_registration_is_told_so_once_at_the_next_step() {
    let (w, own) = room("listeners-lapse");
    let service = ("https://a.test/", CAROL);
    w.listen(&own, service, START + MINUTE, START).unwrap();
    w.wrote(&own, CAROL, START + MINUTE - 1).unwrap();
    // It has lapsed, and nothing has happened that it would have been told.
    assert_eq!(w.told(&own, START + MINUTE), [""; 0]);
    assert_eq!(owed(&w), []);
    let now = START + 2 * MINUTE;
    let step = w.wrote(&own, CAROL, now).unwrap();
    assert_eq!(
        w.owed(),
        [Owed::Listener {
            row: 1,
            space: own.clone(),
            authority: ALICE.to_owned(),
            endpoint: "https://a.test/".to_owned(),
            token: "secret".to_owned(),
            deleted: false,
            space_rev: Some(step.rev),
            owed_since: Some(now),
            tries: 0,
        }]
    );
    // It is owed after a restart too, and more steps change nothing of it.
    let w = w.restart();
    w.wrote(&own, CAROL, now + 1).unwrap();
    assert_eq!(
        row(&w, "https://a.test/"),
        Some((START + MINUTE, 1, Some(now), 0))
    );
    outcome(&w, Outcome::Told, now + 2);
    assert_eq!(owed(&w), []);
    w.wrote(&own, CAROL, now + 3).unwrap();
    assert_eq!(owed(&w), []);
    assert_eq!(w.told(&own, now + 3), [""; 0]);

    // It still hears that the space is deleted, and then no more.
    w.store.space_delete(&w.hosted(&own), now + 4).unwrap();
    assert_eq!(owed(&w), [("https://a.test/".to_owned(), true)]);
    outcome(&w, Outcome::Told, now + 5);
    assert_eq!((owed(&w), w.count("space_listener")), (vec![], 0));
}

/// Every kind of step tells those who have lapsed: a member taken out, a
/// published list, an archive that comes in.
#[test]
fn whatever_moves_the_space_on_tells_those_who_have_lapsed() {
    type Step = fn(&World, &str, u64);
    let steps: [(&str, Step); 3] = [
        ("commit", |w, own, now| {
            w.write(&w.alice, own, now);
        }),
        ("removal", |w, own, now| {
            w.store
                .space_writer_remove(&w.hosted(own), space_world::did(CAROL), now)
                .unwrap()
                .unwrap();
        }),
        ("import", |w, own, now| {
            let mut archive = Vec::new();
            w.store
                .space_meta_export(&w.hosted(own), &mut archive)
                .unwrap();
            w.store
                .space_meta_import(&w.alice, space_support::space(own), &mut &archive[..], now)
                .unwrap();
        }),
    ];
    for (name, step) in steps {
        let (w, own) = room(&format!("listeners-step-{name}"));
        w.wrote(&own, CAROL, START).unwrap();
        w.listen(&own, ("https://a.test/", CAROL), START + 1, START)
            .unwrap();
        step(&w, &own, START + 2);
        assert_eq!(owed(&w), [("https://a.test/".to_owned(), false)], "{name}");
    }
}

#[test]
fn a_renewal_is_remembered_and_written_once_something_goes_by_it() {
    let (w, own) = room("listeners-renew");
    let service = ("https://a.test/", CAROL);
    w.listen(&own, service, START + HOUR, START).unwrap();
    let until = START + HOUR + 50 * MINUTE;
    w.listen(&own, service, until, START + 50 * MINUTE).unwrap();
    // The row is as it was. A step before it says that it has lapsed leaves it
    // so, and one after writes down that it has not.
    assert_eq!(row(&w, service.0), Some((START + HOUR, 0, None, 0)));
    w.wrote(&own, CAROL, START + HOUR - 1).unwrap();
    assert_eq!(row(&w, service.0), Some((START + HOUR, 0, None, 0)));
    assert_eq!(w.told(&own, START + HOUR), [service.0]);
    w.wrote(&own, CAROL, START + HOUR).unwrap();
    assert_eq!(row(&w, service.0), Some((until, 0, None, 0)));
    assert_eq!(owed(&w), []);
    let w = w.restart();
    assert_eq!(w.told(&own, until - 1), [service.0]);

    // One that would end sooner than it does changes nothing.
    w.listen(&own, service, until - MINUTE, until - HOUR)
        .unwrap();
    assert_eq!(w.told(&own, until - 1), [service.0]);
    assert_eq!(w.told(&own, until), [""; 0]);
    // It lapses by when it was renewed to, and not by the row.
    w.listen(&own, service, until + HOUR, until - 1).unwrap();
    w.wrote(&own, CAROL, until + HOUR).unwrap();
    assert_eq!(
        row(&w, service.0),
        Some((until + HOUR, 1, Some(until + HOUR), 0))
    );
}

/// What was only remembered is lost when the server stops: the service may
/// hear that it has lapsed, and registers again.
#[test]
fn a_renewal_that_was_not_written_is_made_again_after_a_restart() {
    let (w, own) = room("listeners-lost");
    let service = ("https://a.test/", CAROL);
    w.listen(&own, service, START + MINUTE, START).unwrap();
    w.listen(&own, service, START + HOUR, START + 1).unwrap();
    let w = w.restart();
    let now = START + 2 * MINUTE;
    w.wrote(&own, CAROL, now).unwrap();
    assert_eq!(owed(&w), [(service.0.to_owned(), false)]);
    // That is written at once, since the row says otherwise.
    w.listen(&own, service, START + HOUR, now).unwrap();
    assert_eq!(row(&w, service.0), Some((START + HOUR, 0, None, 0)));
    assert_eq!(owed(&w), []);
    // So is that of one that has been told.
    w.wrote(&own, CAROL, START + HOUR).unwrap();
    outcome(&w, Outcome::Told, START + HOUR);
    assert_eq!(
        row(&w, service.0),
        Some((START + HOUR, 3, Some(START + HOUR), 0))
    );
    w.listen(&own, service, START + 2 * HOUR, START + HOUR + 1)
        .unwrap();
    let w = w.restart();
    assert_eq!(w.told(&own, START + HOUR + 2), [service.0]);
}

/// An answer to word that has been overtaken: the service renewed in between.
#[test]
fn what_comes_of_word_that_is_no_longer_owed_changes_nothing() {
    let (w, own) = room("listeners-late");
    let service = ("https://a.test/", CAROL);
    let lapse = |now: u64| {
        w.listen(&own, service, now, now - 1).unwrap();
        w.wrote(&own, CAROL, now).unwrap();
        w.owed().pop().unwrap()
    };
    let first = lapse(START + 5);
    w.listen(&own, service, START + HOUR, START + 6).unwrap();
    for outcome in [Outcome::Told, Outcome::Refused, Outcome::Again] {
        w.store.space_outcome(&first, outcome, START + 7).unwrap();
        assert_eq!(row(&w, service.0), Some((START + HOUR, 0, None, 0)));
    }
    // It has lapsed again, which is another word.
    let second = lapse(START + HOUR + 1);
    w.store
        .space_outcome(&first, Outcome::Refused, START + HOUR + 2)
        .unwrap();
    assert_eq!(w.owed(), std::slice::from_ref(&second));
    // And then the space was deleted, which is yet another.
    w.store
        .space_delete(&w.hosted(&own), START + HOUR + 3)
        .unwrap();
    w.store
        .space_outcome(&second, Outcome::Told, START + HOUR + 4)
        .unwrap();
    assert_eq!(owed(&w), [(service.0.to_owned(), true)]);
    // One that has gone altogether.
    outcome(&w, Outcome::Refused, START + HOUR + 5);
    w.store
        .space_outcome(&second, Outcome::Told, START + HOUR + 6)
        .unwrap();
    assert_eq!(w.count("space_listener"), 0);
}

#[test]
fn a_service_that_cannot_be_told_is_given_up_on_by_the_clock_and_the_count() {
    let (w, own) = room("listeners-failing");
    let service = ("https://a.test/", CAROL);
    let lapsed = |now: u64| {
        w.listen(&own, service, now, now - 1).unwrap();
        w.wrote(&own, CAROL, now).unwrap();
    };
    // Often, in a short time.
    lapsed(START);
    for n in 1..20 {
        outcome(&w, Outcome::Again, START + n);
        assert_eq!(row(&w, service.0), Some((START, 1, Some(START), n as i64)));
    }
    outcome(&w, Outcome::Again, START + 72 * HOUR - 1);
    assert!(row(&w, service.0).is_some());
    outcome(&w, Outcome::Again, START + 72 * HOUR);
    assert_eq!(row(&w, service.0), None);
    // Long, with a few tries, as after a sleep.
    let start = START + 100 * HOUR;
    lapsed(start);
    for n in 0..7 {
        outcome(&w, Outcome::Again, start + 90 * HOUR + n);
        assert!(row(&w, service.0).is_some(), "{n}");
    }
    // One right after a start may be for want of the server's own way out.
    outcome(&w, Outcome::TooSoon, start + 90 * HOUR + 7);
    assert_eq!(row(&w, service.0), Some((start, 1, Some(start), 8)));
    outcome(&w, Outcome::Again, start + 90 * HOUR + 8);
    assert_eq!(row(&w, service.0), None);
    // Refused, or given up on by whoever tries, goes at once.
    for (n, end) in [Outcome::Refused, Outcome::GivenUp].into_iter().enumerate() {
        lapsed(start + (100 + n as u64) * HOUR);
        outcome(&w, end, start + 200 * HOUR);
        assert_eq!(w.count("space_listener"), 0);
    }
}

#[test]
fn a_deleted_space_owes_word_to_all_who_ever_registered() {
    let (w, own) = room("listeners-deleted");
    let names = ["https://a.test/", "https://b.test/", "https://c.test/"];
    w.listen(&own, (names[0], CAROL), START + 1, START).unwrap();
    w.wrote(&own, CAROL, START + 1).unwrap();
    outcome(&w, Outcome::Told, START + 1);
    w.listen(&own, (names[1], CAROL), START + 2, START).unwrap();
    w.wrote(&own, CAROL, START + 2).unwrap();
    w.listen(&own, (names[2], CAROL), START + HOUR, START)
        .unwrap();
    // One is renewed in memory alone.
    w.listen(&own, (names[2], CAROL), START + 2 * HOUR, START)
        .unwrap();
    assert_eq!(names.map(|name| row(&w, name).unwrap().1), [3, 1, 0]);

    let hosted = w.hosted(&own);
    w.store.space_delete(&hosted, START + 3).unwrap();
    let all = names.map(|name| (name.to_owned(), true));
    assert_eq!(owed(&w), all);
    assert_eq!(w.told(&own, START + 4), [""; 0]);
    for name in names {
        assert_eq!(row(&w, name).unwrap().2, Some(START + 3));
        // Coming back does not help, nor does being refused a credential.
        let again = w.listen(&own, (name, CAROL), START + HOUR, START + 4);
        assert!(matches!(again, Err(SpaceError::Deleted)), "{again:?}");
        w.store
            .space_unlisten(&hosted, name, "secret", CAROL)
            .unwrap();
    }
    let new = w.listen(&own, ("https://d.test/", CAROL), START + HOUR, START + 4);
    assert!(matches!(new, Err(SpaceError::Deleted)));
    let w = w.restart();
    assert_eq!(owed(&w), all);

    // It is there again: nobody is told that it is not, and those that have
    // not lapsed hear what happens in it.
    w.create(&own, MEMBERS, START + 5);
    assert_eq!(owed(&w), []);
    assert_eq!(w.told(&own, START + 5), [names[2]]);
    w.write(&w.alice, &own, START + 6);
    assert_eq!(
        owed(&w),
        [(names[0].to_owned(), false), (names[1].to_owned(), false)]
    );
}

#[test]
fn a_service_that_is_refused_a_credential_is_dropped() {
    let (w, own) = room("listeners-dropped");
    let service = ("https://a.test/", CAROL);
    let hosted = w.hosted(&own);
    let drop = |token: &str| {
        w.store
            .space_unlisten(&hosted, service.0, token, CAROL)
            .unwrap();
    };
    drop("secret");
    w.listen(&own, service, START + MINUTE, START).unwrap();
    w.listen(&own, service, START + HOUR, START).unwrap();
    drop("another");
    assert_eq!(w.told(&own, START), [service.0]);
    drop("secret");
    assert_eq!(w.count("space_listener"), 0);
    // Whoever has its number next is not taken for it.
    w.listen(&own, ("https://b.test/", CAROL), START + MINUTE, START)
        .unwrap();
    assert_eq!(w.told(&own, START + MINUTE), [""; 0]);
}

/// An app has one registration for all of its people, and any of them may be
/// refused while it has another's.
#[test]
fn a_registration_is_dropped_for_whoever_it_was_made_for_and_for_nobody_else() {
    let (w, own) = room("listeners-whose");
    let hosted = w.hosted(&own);
    let at = "https://a.test/";
    let (here, elsewhere) = ("203.0.113.0", "2001:db8:1::");
    for (made_for, refused, goes) in [
        (CAROL, CAROL, true),
        (CAROL, BOB, false),
        (CAROL, here, false),
        (CAROL, "https://a.test", false),
        (here, CAROL, false),
        // A network is nobody in particular.
        (here, here, true),
        (here, elsewhere, true),
        ("https://a.test", here, true),
    ] {
        w.listen(&own, (at, made_for), START + HOUR, START).unwrap();
        // It stays theirs when it is renewed for somebody else.
        w.listen(&own, (at, BOB), START + 2 * HOUR, START).unwrap();
        w.store
            .space_unlisten(&hosted, at, "secret", refused)
            .unwrap();
        let left: &[&str] = if goes { &[] } else { &[at] };
        assert_eq!(w.told(&own, START), left, "{made_for} {refused}");
        // Nor is it forgotten that it was renewed.
        assert_eq!(w.told(&own, START + HOUR), left, "{made_for} {refused}");
        w.store
            .space_unlisten(&hosted, at, "secret", made_for)
            .unwrap();
        assert_eq!(w.count("space_listener"), 0);
    }
}

/// While the server winds down, or before its clock is known to be right.
#[test]
fn while_writes_are_closed_renewals_are_remembered_and_nobody_new_is_taken() {
    let (w, own) = room("listeners-closed");
    let names = ["https://a.test/", "https://b.test/", "https://c.test/"];
    for (n, name) in names.iter().enumerate() {
        w.listen(&own, (name, CAROL), START + 1 + n as u64, START)
            .unwrap();
    }
    w.wrote(&own, CAROL, START + 1).unwrap();
    let first = w.owed().pop().unwrap();
    w.wrote(&own, CAROL, START + 2).unwrap();
    let second = w.owed().pop().unwrap();
    w.power(PowerState::WindingDown);
    assert_eq!(owed(&w), []);
    let new = w.listen(&own, ("https://d.test/", CAROL), START + HOUR, START + 3);
    assert!(matches!(new, Err(SpaceError::Store(Error::WritesClosed))));

    // The first renews, the second takes the word, the third cannot be told.
    w.listen(&own, (names[0], CAROL), START + HOUR, START + 3)
        .unwrap();
    assert_eq!(row(&w, names[0]).unwrap().1, 1);
    assert_eq!(w.told(&own, START + 3), [names[0]]);
    for owed in [&first, &second] {
        w.store
            .space_outcome(owed, Outcome::Told, START + 3)
            .unwrap();
    }
    assert_eq!(row(&w, names[1]).unwrap().1, 1);
    // One that is dropped meanwhile ends by itself.
    w.listen(&own, (names[2], CAROL), START + HOUR, START + 2)
        .unwrap();
    w.store
        .space_unlisten(&w.hosted(&own), names[2], "secret", CAROL)
        .unwrap();
    assert_eq!(w.told(&own, START + 3), [names[0]]);

    w.power(PowerState::Awake);
    // Nothing of what was heard is said again.
    assert_eq!(owed(&w), []);
    w.store
        .space_outcome(&first, Outcome::Refused, START + 4)
        .unwrap();
    w.wrote(&own, CAROL, START + 5).unwrap();
    assert_eq!(row(&w, names[0]), Some((START + HOUR, 0, None, 0)));
    assert_eq!(owed(&w), [(names[2].to_owned(), false)]);
}

/// A disk that takes no writes must not have the same service told for ever.
#[test]
fn word_that_was_taken_is_not_said_again_when_that_cannot_be_written() {
    let (w, own) = room("listeners-locked");
    w.listen(&own, ("https://a.test/", CAROL), START + 1, START)
        .unwrap();
    w.wrote(&own, CAROL, START + 1).unwrap();
    let word = w.owed().pop().unwrap();
    w.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let written = w.store.space_outcome(&word, Outcome::Told, START + 2);
    assert!(written.is_err());
    w.conn.execute_batch("ROLLBACK").unwrap();
    assert_eq!(owed(&w), []);
    // The deletion is another word, and is said.
    w.store.space_delete(&w.hosted(&own), START + 3).unwrap();
    assert_eq!(owed(&w), [("https://a.test/".to_owned(), true)]);
}

/// There are more services than renewals are remembered of: then all are
/// written.
#[test]
fn many_renewals_are_written_down_together() {
    let w = world("listeners-many");
    let spaces: Vec<String> = (0..16).map(|n| uri(ALICE, &format!("s{n}"))).collect();
    let each = |until: u64, from: usize, to: usize| {
        let all = spaces
            .iter()
            .flat_map(|uri| (0..MAX_LISTENERS).map(move |n| (uri, n)));
        for (uri, n) in all.take(to).skip(from) {
            let listener = Listener {
                endpoint: &format!("https://n{n}.test/"),
                token: "secret",
                who: &who(n, true),
                expires_micros: until,
            };
            w.store
                .space_listen(&w.hosted(uri), listener, START)
                .unwrap();
        }
    };
    for uri in &spaces {
        w.create(uri, MEMBERS, START);
    }
    let renewed = || -> i64 {
        w.conn
            .query_row(
                "SELECT count(*) FROM space_listener WHERE expires = ?1",
                [(START + 2 * HOUR) as i64],
                |r| r.get(0),
            )
            .unwrap()
    };
    let all = spaces.len() * MAX_LISTENERS;
    assert_eq!(all, 1_024);
    each(START + HOUR, 0, all);
    each(START + 2 * HOUR, 0, all - 1);
    assert_eq!(renewed(), 0);
    // What has been written meanwhile is not written over: one space was
    // deleted, and in another a registration was renewed by somebody else.
    w.store
        .space_delete(&w.hosted(&spaces[0]), START + 1)
        .unwrap();
    w.conn
        .execute(
            "UPDATE space_listener SET expires = ?1 WHERE space = ?2 AND endpoint = ?3",
            (
                (START + 3 * HOUR) as i64,
                w.id(&spaces[1]),
                "https://n0.test/",
            ),
        )
        .unwrap();
    each(START + 2 * HOUR, all - 1, all);
    assert_eq!(renewed(), (all - MAX_LISTENERS - 1) as i64);
    assert_eq!(owed(&w).len(), MAX_LISTENERS);
}

/// What is owed to those who listen is the authority's to say.
#[test]
fn an_authority_that_is_not_active_tells_nobody_anything() {
    let (w, own) = room("listeners-inactive");
    w.listen(&own, ("https://a.test/", CAROL), START + 1, START)
        .unwrap();
    w.wrote(&own, CAROL, START + 1).unwrap();
    w.store.deactivate(ALICE, START).unwrap();
    assert_eq!(owed(&w), []);
    w.store.activate(ALICE, START).unwrap();
    assert_eq!(owed(&w).len(), 1);
    // A change of its policy is nothing to those who listen.
    w.store
        .space_update(&w.hosted(&own), &policy(MEMBERS), START + 2)
        .unwrap();
    assert_eq!(owed(&w).len(), 1);
}

/// Whoever left a service alone goes by this to see that it is there again.
#[test]
fn when_a_registration_ends_says_whether_it_has_been_renewed() {
    let (w, own) = room("listeners-ends");
    let ends = || -> Vec<u64> {
        let listening = w.store.space_listening(&own, START).unwrap();
        listening.iter().map(|one| one.expires_micros).collect()
    };
    let one = ("https://a.test/", CAROL);
    w.listen(&own, one, START + HOUR, START).unwrap();
    assert_eq!(ends(), [START + HOUR]);
    // It shows before it is written down.
    w.listen(&own, one, START + 2 * HOUR, START).unwrap();
    assert_eq!(row(&w, "https://a.test/").unwrap().0, START + HOUR);
    assert_eq!(ends(), [START + 2 * HOUR]);
}

/// What is owed to a listener is found again by its number, as it stands.
#[test]
fn word_that_is_owed_to_a_service_is_found_again_until_it_is_settled() {
    let (w, own) = room("listeners-still");
    for endpoint in ["https://a.test/", "https://b.test/"] {
        w.listen(&own, (endpoint, CAROL), START + MINUTE, START)
            .unwrap();
    }
    w.wrote(&own, CAROL, START + HOUR).unwrap();
    let found = w.owed();
    assert_eq!(found.len(), 2);
    for one in &found {
        assert_eq!(w.store.space_still_owed(one).unwrap().as_ref(), Some(one));
    }
    // It asks to go on hearing, so there is nothing to tell it.
    w.listen(
        &own,
        ("https://a.test/", CAROL),
        START + 3 * HOUR,
        START + HOUR,
    )
    .unwrap();
    assert_eq!(w.store.space_still_owed(&found[0]).unwrap(), None);
    // The other does so at night, which is not written down.
    let power = |state| w.store.set_power(state, None, START + HOUR).unwrap();
    power(PowerState::Asleep);
    w.listen(
        &own,
        ("https://b.test/", CAROL),
        START + 3 * HOUR,
        START + HOUR,
    )
    .unwrap();
    power(PowerState::Awake);
    assert_eq!(row(&w, "https://b.test/").unwrap().0, START + MINUTE);
    assert_eq!(w.store.space_still_owed(&found[1]).unwrap(), None);
    // Both are told of something else by now.
    w.store.space_delete(&w.hosted(&own), START + HOUR).unwrap();
    for one in &found {
        let now = w.store.space_still_owed(one).unwrap().unwrap();
        assert!(
            matches!(now, Owed::Listener { deleted: true, .. }),
            "{now:?}"
        );
        w.store
            .space_outcome(&now, Outcome::Told, START + HOUR)
            .unwrap();
        assert_eq!(w.store.space_still_owed(one).unwrap(), None);
    }
}

/// Whoever tells them goes by this, so that nobody waits for strangers.
#[test]
fn who_listens_comes_with_whether_they_are_there_for_somebody_who_is_known() {
    let mal = "did:web:mal.test";
    let known = |w: &World, own: &str| -> Vec<String> {
        let all = w.store.space_listening(own, START).unwrap();
        assert_eq!(all.len(), 5);
        let known = all.into_iter().filter(|one| one.is_known);
        known.map(|one| one.token).collect()
    };
    for (case, json) in [("members", ANYONE), ("managed", MANAGED)] {
        let w = world(&format!("listeners-whom-for-{case}"));
        let own = uri(ALICE, "own");
        w.create(&own, json, START);
        for who in [ALICE, BOB, CAROL, mal, "203.0.113.0"] {
            let listener = Listener {
                endpoint: "https://app.test/",
                token: who,
                who,
                expires_micros: START + HOUR,
            };
            let hosted = w.hosted(&own);
            w.store.space_listen(&hosted, listener, START).unwrap();
        }
        // Who has an account here is, and who is on the list for as long as
        // they are.
        assert_eq!(known(&w, &own), [ALICE, BOB]);
        if json == ANYONE {
            w.put_members(&own, &[(CAROL, READS)], START);
            assert_eq!(known(&w, &own), [ALICE, BOB, CAROL]);
            let carol = solarpds_syntax::Did::new(CAROL).unwrap();
            w.store
                .space_members_remove(&w.hosted(&own), &[carol], START)
                .unwrap();
            assert_eq!(known(&w, &own), [ALICE, BOB]);
        }
        // Who writes there is where an app lets them, and is nobody for that
        // where anybody may.
        w.strangers(&own, 1, 1);
        w.conn
            .execute("UPDATE space_writer SET did = ?1", [mal])
            .unwrap();
        let writers: &[&str] = if json == MANAGED {
            &[ALICE, BOB, mal]
        } else {
            &[ALICE, BOB]
        };
        assert_eq!(known(&w, &own), writers);
        // Nobody listens to a space that is gone.
        w.store.space_delete(&w.hosted(&own), START + 1).unwrap();
        assert_eq!(w.store.space_listening(&own, START).unwrap(), []);
    }
}

/// An app has one registration for all of its people. It counts as whoever's it
/// was made for, and is told with those who are known for as long as it was
/// renewed for any of them.
#[test]
fn an_app_is_there_for_somebody_who_is_known_as_long_as_it_asked_for_them() {
    let (w, own) = room("listeners-for-known");
    let at = "https://app.test/";
    let (mal, minute) = ("203.0.113.0", |n: u64| START + n * MINUTE);
    let known = |w: &World, now: u64| -> Vec<bool> {
        let all = w.store.space_listening(&own, now).unwrap();
        all.iter().map(|one| one.is_known).collect()
    };
    let asks = |w: &World, who: &str, until: u64, now: u64| {
        w.listen(&own, (at, who), until, now).unwrap();
    };
    asks(&w, mal, minute(10), START);
    asks(&w, "did:web:mal.test", minute(10), START);
    assert_eq!(known(&w, START), [false]);
    // Somebody known asks, whose own ends before that of the stranger does, and
    // it is theirs until then, whoever else asks meanwhile.
    asks(&w, BOB, minute(5), minute(1));
    asks(&w, BOB, minute(4), minute(1));
    asks(&w, mal, minute(12), minute(2));
    assert_eq!(answers(&w, at), mal);
    assert_eq!(known(&w, minute(5) - 1), [true]);
    assert_eq!(known(&w, minute(5)), [false]);
    // So it is while nothing can be written down.
    w.power(PowerState::WindingDown);
    asks(&w, BOB, minute(15), minute(6));
    w.power(PowerState::Awake);
    assert_eq!(known(&w, minute(14)), [true]);
    // And when it had lapsed and was told so, which is written at once.
    w.wrote(&own, CAROL, minute(20)).unwrap();
    outcome(&w, Outcome::Told, minute(20));
    asks(&w, BOB, minute(30), minute(21));
    assert_eq!(answers(&w, at), mal);
    assert_eq!(known(&w, minute(21)), [true]);
    // It is not written down that it was, so after a restart it is a
    // stranger's until somebody known asks again.
    let w = w.restart();
    assert_eq!(known(&w, minute(21)), [false]);
    asks(&w, BOB, minute(31), minute(22));
    assert_eq!(known(&w, minute(22)), [true]);
    // The next one has the number of one that is gone, and nothing else of it.
    let hosted = w.hosted(&own);
    w.store.space_unlisten(&hosted, at, "secret", mal).unwrap();
    asks(&w, mal, minute(31), minute(22));
    assert_eq!(known(&w, minute(22)), [false]);
}
