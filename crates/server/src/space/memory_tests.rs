//! What is remembered between requests about spaces: that each part keeps
//! what it is for, lets go of it when its time is over, and stays within its
//! bounds whoever fills it.

use super::*;

/// A use of a credential for a space, found good at `exp` minus ten minutes.
fn shown(jti: &str, exp: u64) -> Shown {
    Shown {
        space: "at:space/did:plc:a/com.example.room/one".into(),
        audience: "did:plc:b".into(),
        jti: jti.into(),
        exp,
    }
}

#[test]
fn texts_joined_are_told_apart_by_where_one_ends() {
    let lists: [&[&str]; 7] = [
        &[],
        &[""],
        &["", ""],
        &["ab", "c"],
        &["a", "bc"],
        &["abc"],
        &["abc", ""],
    ];
    for (at, one) in lists.iter().enumerate() {
        assert_eq!(joined(one), joined(one));
        for other in &lists[..at] {
            assert_ne!(joined(one), joined(other), "{one:?} {other:?}");
            assert_ne!(short(one), short(other), "{one:?} {other:?}");
        }
    }
}

#[test]
fn a_use_is_kept_for_ten_minutes_or_until_its_credential_ends() {
    let mut uses = Uses::new();
    uses.keep([1; 32], shown("long", 10_000), 0);
    uses.keep([2; 32], shown("short", 1_000), 0);
    let mut found = |hash: u8, now_ms: u64, now_secs: u64| {
        let found = uses.find(&[hash; 32], now_ms, now_secs);
        found.map(|shown| shown.jti)
    };
    assert_eq!(found(1, 0, 900).as_deref(), Some("long"));
    assert_eq!(found(3, 0, 900), None);
    // Clocks may differ by five seconds.
    assert_eq!(found(2, 1, 1_004).as_deref(), Some("short"));
    assert_eq!(found(2, 1, 1_005), None);
    // To be used is not to be found good: that was ten minutes ago.
    assert!(found(1, USE_LASTS_MS - 1, 900).is_some());
    assert_eq!(found(1, USE_LASTS_MS, 900), None);
}

#[test]
fn the_use_not_seen_for_longest_makes_room() {
    let mut uses = Uses::new();
    let hash = |n: usize| joined(&[&n.to_string()]);
    for n in 0..MOST_USES {
        uses.keep(hash(n), shown("one", 10_000), n as u64);
    }
    // The first was seen just now, so the second goes.
    assert!(uses.find(&hash(0), 500, 0).is_some());
    uses.keep(hash(MOST_USES), shown("new", 10_000), 501);
    assert_eq!(uses.entries.len(), MOST_USES);
    assert!(uses.find(&hash(0), 502, 0).is_some());
    assert!(uses.find(&hash(1), 502, 0).is_none());
    assert!(uses.find(&hash(2), 502, 0).is_some());
    // The same again takes no more room, and one of a great length none.
    uses.keep(hash(2), shown("new", 10_000), 503);
    uses.keep(hash(999), shown(&"x".repeat(MOST_NAMES), 10_000), 504);
    assert_eq!(uses.entries.len(), MOST_USES);
    assert!(uses.find(&hash(999), 505, 0).is_none());
}

#[test]
fn an_issuer_may_send_so_many_in_an_hour_and_so_many_in_a_day() {
    let mut counts = Counts::new();
    let mut now_ms = 0;
    let mut taken = 0;
    // One that never stops, for a day.
    while now_ms < DAY_MS {
        if !counts.is_over("did:plc:a", now_ms) {
            assert!(counts.count("did:plc:a", None, now_ms));
            taken += 1;
        }
        now_ms += 1_000;
        // And one that was quiet is not held up by it.
        assert!(!counts.is_over("did:plc:b", now_ms));
        if taken == ISSUER_HOUR {
            assert!(counts.is_over("did:plc:a", now_ms.min(HOUR_MS - 1)));
        }
    }
    assert_eq!(taken, ISSUER_DAY);
    assert!(!counts.is_over("did:plc:a", now_ms));
}

#[test]
fn an_hour_that_is_over_begins_a_new_count() {
    let mut counts = Counts::new();
    for _ in 0..ISSUER_HOUR {
        counts.count("did:plc:a", None, 5);
    }
    assert!(counts.is_over("did:plc:a", HOUR_MS + 4));
    assert!(!counts.is_over("did:plc:a", HOUR_MS + 5));
    counts.count("did:plc:a", None, HOUR_MS + 5);
    assert!(!counts.is_over("did:plc:a", HOUR_MS + 6));
}

#[test]
fn strangers_have_so_many_for_a_space_and_members_have_their_own() {
    let mut counts = Counts::new();
    let mut strangers = 0;
    let mut stranger = |counts: &mut Counts, space: &str| {
        strangers += 1;
        counts.count(&format!("did:plc:s{strangers}"), Some(space), 0)
    };
    for n in 0..SPACE_HOUR {
        assert!(stranger(&mut counts, "one"), "{n}");
    }
    assert!(!stranger(&mut counts, "one"));
    // However many of them are full, the next has all of its room.
    for space in ["two", "three", "four", "five", "six", "seven"] {
        for n in 0..SPACE_HOUR {
            assert!(stranger(&mut counts, space), "{space} {n}");
        }
    }
    // Someone who belongs there is heard all the same.
    assert!(counts.count("did:plc:member", None, 0));
    // And strangers again when the hour is over.
    assert!(counts.count("did:plc:late", Some("one"), HOUR_MS));
}

/// How long it takes is told to the second, and never that it is over when it
/// is not: whoever comes back a moment too soon is counted on.
#[test]
fn whoever_has_sent_too_many_is_told_how_long_it_is_until_they_may_send_more() {
    let mut counts = Counts::new();
    for _ in 0..ISSUER_HOUR {
        assert_eq!(counts.wait("did:plc:a", 5), None);
        counts.count("did:plc:a", None, 5);
    }
    for (now_ms, wait) in [
        (5, Some(3600)),
        (6, Some(3600)),
        (1_005, Some(3599)),
        (HOUR_MS + 4, Some(1)),
        (HOUR_MS + 5, None),
    ] {
        assert_eq!(counts.wait("did:plc:a", now_ms), wait, "{now_ms}");
    }
    // Over the day it is an hour, until there is less than one left of it.
    for _ in 0..ISSUER_DAY {
        counts.count("did:plc:b", None, 0);
    }
    for (now_ms, wait) in [
        (0, Some(3600)),
        (2 * HOUR_MS, Some(3600)),
        (DAY_MS - 60_000, Some(60)),
        (DAY_MS, None),
    ] {
        assert_eq!(counts.wait("did:plc:b", now_ms), wait, "{now_ms}");
    }
    // Strangers go by the space they name.
    for _ in 0..SPACE_HOUR {
        assert!(counts.count("did:plc:c", Some("one"), 600_000));
    }
    assert_eq!(counts.wait_of_strangers("other", 600_000), None);
    assert_eq!(counts.wait_of_strangers("one", 600_000), Some(3600));
    assert_eq!(counts.wait_of_strangers("one", HOUR_MS), Some(600));
    assert_eq!(counts.wait_of_strangers("one", HOUR_MS + 600_000), None);
}

/// Network number `n`.
fn network(n: u32) -> Option<IpAddr> {
    let [_, _, high, low] = n.to_be_bytes();
    Some(std::net::Ipv4Addr::new(198, 18 + high, low, 0).into())
}

/// Word of a write by a stranger, or by someone who writes there.
fn sent<'n>(issuer: &'n str, space: &'n str, writes: bool, from: Option<IpAddr>) -> Unlisted<'n> {
    Unlisted {
        issuer,
        space,
        writes,
        from,
    }
}

/// One stranger alone leaves the room of a space to others, and so do any
/// number from one network. Each hears of the wait that is over last.
#[test]
fn of_what_strangers_have_for_a_space_one_of_them_has_a_tenth_and_one_network_half() {
    let mut counts = Counts::new();
    for n in 0..STRANGER_HOUR {
        let one = sent("did:plc:one", "room", false, network(1));
        assert_eq!(counts.count_unlisted(&one, 0), None, "{n}");
    }
    let one = |space, from| sent("did:plc:one", space, false, network(from));
    assert_eq!(counts.count_unlisted(&one("room", 1), 0), Some(3600));
    // Whatever they name, and wherever they send it from.
    assert_eq!(counts.count_unlisted(&one("other", 2), 60_000), Some(3540));
    // Others from the same network have what is left of its share.
    for n in STRANGER_HOUR..NETWORK_HOUR {
        let who = format!("did:plc:{n}");
        let other = sent(&who, "room", false, network(1));
        assert_eq!(counts.count_unlisted(&other, 600_000), None, "{n}");
    }
    let late = |space, from| sent("did:plc:late", space, false, from);
    let mut come = |space, from, now_ms| counts.count_unlisted(&late(space, from), now_ms);
    assert_eq!(come("room", network(1), 600_000), Some(3000));
    // From elsewhere, or from nobody knows where, there is room to the end of
    // what the space has.
    assert_eq!(come("room", None, 1_200_000), None);
    for n in NETWORK_HOUR + 1..SPACE_HOUR {
        let who = format!("did:plc:{n}");
        let other = sent(&who, "room", false, network(3));
        assert_eq!(counts.count_unlisted(&other, 1_200_000), None, "{n}");
    }
    let mut come = |space, from, now_ms| counts.count_unlisted(&late(space, from), now_ms);
    assert_eq!(come("room", network(4), 1_200_000), Some(2400));
    assert_eq!(come("room", None, 1_200_000), Some(2400));
    // What was refused went into none of the three.
    assert!(there(&counts.networks, short(&["198.18.4.0", "room"])).is_none());
}

/// What a network sends about one space takes nothing from what may be sent
/// about another, by that network or by anyone, however many it names. And of
/// all the waits there are it is the longest that is told.
#[test]
fn what_is_sent_about_one_space_takes_nothing_from_the_next() {
    let mut counts = Counts::new();
    let crowd = |counts: &mut Counts, space: &str, now_ms| {
        for n in 0..NETWORK_HOUR {
            let who = format!("did:plc:{n}");
            let word = sent(&who, space, false, network(1));
            assert_eq!(counts.count_unlisted(&word, now_ms), None, "{space} {n}");
        }
        let late = sent("did:plc:late", space, false, network(1));
        assert_eq!(counts.count_unlisted(&late, now_ms), Some(3600), "{space}");
    };
    crowd(&mut counts, "never", 0);
    // Another network's half of the same begins the space's hour early.
    for n in 0..NETWORK_HOUR {
        let who = format!("did:web:{n}");
        let word = sent(&who, "here", false, network(2));
        assert_eq!(counts.count_unlisted(&word, 0), None, "{n}");
    }
    crowd(&mut counts, "here", 1_800_000);
    // Naming hundreds more does not have it forgotten.
    for n in 0..2 * MOST_COUNTED {
        let (who, space) = (format!("did:key:{}", n / 50), format!("no space {n}"));
        let word = sent(&who, &space, false, network(1));
        assert_eq!(counts.count_unlisted(&word, 1_800_000), None, "{n}");
    }
    let late = |from| sent("did:plc:late", "here", false, network(from));
    assert_eq!(counts.count_unlisted(&late(1), 1_800_000), Some(3600));
    assert_eq!(counts.count_unlisted(&late(3), 1_800_000), Some(1800));
}

/// Those who write in a space already are not held by what strangers send, and
/// by what they all send together only if they send a lot themselves.
#[test]
fn whoever_writes_there_already_is_heard_in_any_crowd_as_long_as_they_send_little() {
    let mut counts = Counts::new();
    for n in 0..SPACE_HOUR {
        assert!(counts.count(&format!("did:plc:{n}"), Some("room"), 0));
    }
    let writer = |who, at| sent(who, "room", true, network(at));
    // One network has all of them, and it does not matter.
    for n in 0..WRITERS_HOUR {
        let who = [
            "did:plc:a",
            "did:plc:b",
            "did:plc:c",
            "did:plc:d",
            "did:plc:e",
        ];
        let word = writer(who[n as usize % 5], 1);
        assert_eq!(counts.count_unlisted(&word, 5), None, "{n}");
    }
    assert_eq!(
        counts.count_unlisted(&writer("did:plc:a", 1), 60_005),
        Some(3540)
    );
    for n in 0..STRANGER_HOUR {
        let quiet = writer("did:plc:quiet", 1);
        assert_eq!(counts.count_unlisted(&quiet, 1_800_005), None, "{n}");
    }
    // The whole space has room again before they are quiet once more.
    let quiet = writer("did:plc:quiet", 1);
    assert_eq!(counts.count_unlisted(&quiet, 1_800_005), Some(1800));
    // It is this space's count, and no other's, and is over in an hour.
    let there = sent("did:plc:a", "other", true, network(1));
    assert_eq!(counts.count_unlisted(&there, 60_005), None);
    assert_eq!(
        counts.count_unlisted(&writer("did:plc:a", 1), HOUR_MS + 5),
        None
    );
    // And nothing of it is kept when nobody has come for a day.
    assert!(counts.count("did:plc:z", None, 2 * DAY_MS));
    assert!(counts.count("did:plc:z", Some("last"), 2 * DAY_MS));
    assert_eq!((counts.issuers.len(), counts.spaces.len()), (1, 1));
}

/// One who names more spaces than are counted at once pushes out what was
/// counted of some of them, and not what holds themselves.
#[test]
fn naming_many_spaces_gives_nobody_more_room() {
    let mut counts = Counts::new();
    // Every table is full of what came more than once.
    for n in 0..MOST_COUNTED as u32 {
        let (who, space) = (format!("did:plc:{n}"), format!("space {n}"));
        for _ in 0..3 {
            let word = sent(&who, &space, false, network(n + 10));
            assert_eq!(counts.count_unlisted(&word, 0), None);
        }
    }
    let mut taken = 0;
    for n in 0..3 * NETWORK_HOUR {
        let space = format!("no space {n}");
        let word = sent("did:web:one", &space, false, network(1 + n % 9));
        taken += u32::from(counts.count_unlisted(&word, 1).is_none());
    }
    assert_eq!(taken, STRANGER_HOUR);
    assert!(counts.spaces.len() <= MOST_COUNTED);
    assert!(counts.networks.len() <= MOST_COUNTED);
}

#[test]
fn a_crowd_of_issuers_does_not_push_out_one_that_has_sent_a_lot() {
    let mut counts = Counts::new();
    for _ in 0..ISSUER_HOUR {
        counts.count("did:plc:busy", None, 0);
    }
    for n in 0..5 * MOST_COUNTED {
        let space = format!("space {n}");
        counts.count(&format!("did:plc:{n}"), Some(&space), 1 + n as u64);
    }
    assert!(counts.is_over("did:plc:busy", 10_000));
    assert_eq!(counts.issuers.len(), MOST_COUNTED);
    assert!(counts.spaces.len() <= MOST_COUNTED);
}

/// A use of a token of this kind.
fn used<'t>(kind: Single, issuer: &'t str, jti: &'t str, exp: u64) -> Used<'t> {
    Used {
        kind,
        issuer,
        jti,
        iat: Some(NOW),
        exp,
    }
}

/// A time of day, in seconds.
const NOW: u64 = 1_800_000_000;
/// How long a server has been up for which no token can have been used before
/// it started, in milliseconds.
const LONG_UP: u64 = (ONCE_LASTS_SECS + CLOCK_SKEW_SECS) * 1000;

impl Once {
    /// Uses a token up, if it can be, for somebody who is known or is not.
    fn uses(&mut self, used: &Used<'_>, known: bool, up_ms: u64, now: u64) -> Result<(), NotOnce> {
        self.is_unused(used, known, up_ms, now)?;
        self.keep(used, known);
        Ok(())
    }

    /// The same for a stranger.
    fn first_use(&mut self, used: &Used<'_>, up_ms: u64, now: u64) -> Result<(), NotOnce> {
        self.uses(used, false, up_ms, now)
    }
}

#[test]
fn a_token_is_good_once_for_each_kind_and_issuer() {
    use Single::{Attestation, Delegation};
    let mut once = Once::new();
    let mut take =
        |kind, issuer, jti, now| once.first_use(&used(kind, issuer, jti, NOW + 60), LONG_UP, now);
    assert_eq!(take(Delegation, "a", "1", NOW), Ok(()));
    assert_eq!(take(Delegation, "a", "1", NOW), Err(NotOnce::Again));
    assert_eq!(take(Delegation, "a", "2", NOW), Ok(()));
    assert_eq!(take(Delegation, "b", "1", NOW), Ok(()));
    assert_eq!(take(Attestation, "a", "1", NOW), Ok(()));
    // It is remembered for as long as anyone would take it.
    assert_eq!(take(Delegation, "a", "1", NOW + 65), Err(NotOnce::Again));
}

#[test]
fn a_token_that_would_outlast_what_is_remembered_is_refused() {
    let mut once = Once::new();
    let mut take =
        |jti, exp| once.first_use(&used(Single::Delegation, "a", jti, exp), LONG_UP, NOW);
    assert_eq!(take("1", NOW + 605), Ok(()));
    assert_eq!(take("2", NOW + 606), Err(NotOnce::TooLong));
    assert_eq!(take("3", u64::MAX), Err(NotOnce::TooLong));
}

#[test]
fn what_may_have_been_used_before_the_start_is_refused_until_it_cannot_have_been() {
    let mut once = Once::new();
    let mut take = |jti: &str, iat: Option<u64>, up_ms: u64| {
        let used = Used {
            iat,
            ..used(Single::Delegation, "a", jti, NOW + 60)
        };
        once.first_use(&used, up_ms, NOW)
    };
    // Up for a hundred seconds.
    assert_eq!(take("1", Some(NOW - 99), 100_000), Ok(()));
    for iat in [Some(NOW - 100), Some(NOW - 101), Some(0), None] {
        assert_eq!(take("2", iat, 100_000), Err(NotOnce::Perhaps), "{iat:?}");
    }
    assert_eq!(take("2", None, LONG_UP - 1), Err(NotOnce::Perhaps));
    assert_eq!(take("2", None, LONG_UP), Ok(()));
}

#[test]
fn whoever_uses_many_tokens_is_refused_and_nobody_else_is() {
    let mut once = Once::new();
    let mut take = |kind, issuer: &str, n: usize, now| {
        once.first_use(&used(kind, issuer, &n.to_string(), now + 60), LONG_UP, now)
    };
    for n in 0..MOST_OF_ACCOUNT {
        assert_eq!(take(Single::Delegation, "greedy", n, NOW), Ok(()), "{n}");
    }
    let more = take(Single::Delegation, "greedy", 999, NOW);
    assert_eq!(more, Err(NotOnce::TooMany));
    assert_eq!(take(Single::Delegation, "other", 1, NOW), Ok(()));
    // An app has more, since it is for everyone who uses it.
    for n in 0..MOST_OF_APP {
        assert_eq!(take(Single::Attestation, "app", n, NOW), Ok(()), "{n}");
    }
    let more = take(Single::Attestation, "app", 9999, NOW);
    assert_eq!(more, Err(NotOnce::TooMany));
    // They are let go when nobody would take them any more.
    assert_eq!(take(Single::Delegation, "greedy", 0, NOW + 66), Ok(()));
}

#[test]
fn when_there_is_no_room_the_oldest_of_whoever_has_most_makes_way() {
    let mut once = Once::new();
    let take = |once: &mut Once, issuer: &str, n: usize| {
        let jti = n.to_string();
        once.first_use(
            &used(Single::Delegation, issuer, &jti, NOW + 60),
            LONG_UP,
            NOW,
        )
    };
    // As many issuers as it takes to fill it, each with its whole share.
    for issuer in 0..MOST_ONCE / MOST_OF_ACCOUNT {
        for n in 0..MOST_OF_ACCOUNT {
            assert_eq!(take(&mut once, &format!("crowd {issuer}"), n), Ok(()));
        }
    }
    assert_eq!(once.others.len(), MOST_ONCE);
    for n in 0..100 {
        assert_eq!(take(&mut once, "someone", n), Ok(()), "{n}");
        assert_eq!(take(&mut once, "someone", n), Err(NotOnce::Again), "{n}");
    }
    assert_eq!(once.others.len(), MOST_ONCE);
    // Also where nobody has many: whoever comes next is not refused.
    let mut once = Once::new();
    for issuer in 0..MOST_ONCE {
        assert_eq!(take(&mut once, &format!("crowd {issuer}"), 0), Ok(()));
    }
    assert_eq!(take(&mut once, "someone", 1), Ok(()));
    assert_eq!(once.others.len(), MOST_ONCE);
    assert_eq!(take(&mut once, "someone", 1), Err(NotOnce::Again));
    assert_eq!(take(&mut once, "crowd 1", 0), Err(NotOnce::Again));
    assert_eq!(take(&mut once, "crowd 0", 0), Ok(()), "it was the oldest");
}

/// What anybody uses makes way for those who are known, and never the other
/// way round. However many of the others there are, no token of theirs is
/// good twice, and what others use of an app leaves them its share.
#[test]
fn no_crowd_pushes_out_the_token_of_somebody_who_is_known() {
    let mut once = Once::new();
    let take = |once: &mut Once, kind, issuer: &str, n: usize, known| {
        let jti = n.to_string();
        once.uses(&used(kind, issuer, &jti, NOW + 60), known, LONG_UP, NOW)
    };
    let (word, app) = (Single::Delegation, Single::Attestation);
    assert_eq!(take(&mut once, word, "member", 1, true), Ok(()));
    for n in 0..MOST_OF_APP {
        assert_eq!(take(&mut once, app, "app", n, false), Ok(()));
    }
    let more = MOST_OF_APP;
    assert_eq!(
        take(&mut once, app, "app", more, false),
        Err(NotOnce::TooMany)
    );
    assert_eq!(take(&mut once, app, "app", more, true), Ok(()));
    for n in 0..2 * MOST_ONCE {
        assert_eq!(take(&mut once, word, &format!("one {n}"), 1, false), Ok(()));
    }
    assert_eq!(once.known.len() + once.others.len(), MOST_ONCE);
    for known in [true, false] {
        let again = Err(NotOnce::Again);
        assert_eq!(take(&mut once, word, "member", 1, known), again);
        assert_eq!(take(&mut once, app, "app", more, known), again);
    }
    // Those who are known can have all the room. Then others have to wait,
    // and among themselves the oldest of whoever has the most goes.
    for n in 2..MOST_ONCE {
        let who = format!("member {}", n / 100);
        assert_eq!(take(&mut once, word, &who, n, true), Ok(()));
    }
    assert_eq!((once.known.len(), once.others.len()), (MOST_ONCE, 0));
    let refused = take(&mut once, word, "stranger", 1, false);
    assert_eq!(refused, Err(NotOnce::TooMany));
    assert_eq!(take(&mut once, word, "last", 1, true), Ok(()));
    assert_eq!(once.known.len(), MOST_ONCE);
    assert_eq!(
        take(&mut once, word, "member", 1, true),
        Err(NotOnce::Again)
    );
}

#[test]
fn a_credential_taken_back_is_remembered_for_as_long_as_any_lives() {
    let memory = SpaceMemory::new();
    assert!(!memory.is_revoked("one", "a", 0));
    assert!(memory.revoke("one", &["a", "b"], 0));
    for (space, jti, want) in [
        ("one", "a", true),
        ("one", "b", true),
        ("one", "c", false),
        ("two", "a", false),
    ] {
        assert_eq!(memory.is_revoked(space, jti, 1), want, "{space} {jti}");
    }
    assert!(memory.is_revoked("one", "a", REVOKED_LASTS_MS - 1));
    assert!(!memory.is_revoked("one", "a", REVOKED_LASTS_MS));
}

#[test]
fn one_space_cannot_have_so_many_taken_back_that_there_is_no_room_for_others() {
    let memory = SpaceMemory::new();
    let names: Vec<String> = (0..=MOST_REVOKED_OF_SPACE).map(|n| n.to_string()).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    // All that fit are kept, and it is said that not all did.
    assert!(!memory.revoke("one", &names, 0));
    assert!(memory.is_revoked("one", names[MOST_REVOKED_OF_SPACE - 1], 0));
    assert!(!memory.is_revoked("one", names[MOST_REVOKED_OF_SPACE], 0));
    // Those that are there may be said again.
    assert!(memory.revoke("one", &names[..MOST_REVOKED_OF_SPACE], 0));
    for space in ["two", "three", "four"] {
        assert!(memory.revoke(space, &names[..MOST_REVOKED_OF_SPACE], 0));
    }
    assert!(!memory.revoke("five", &["a"], 0));
    assert!(memory.revoke("five", &["a"], REVOKED_LASTS_MS));
}

/// Of spaces that nobody here has a repo in, no authority keeps out what
/// another one takes back, and none has more than its share. It is told when
/// not all was kept, and nothing that was goes to make room for more of it.
#[test]
fn what_is_taken_back_ahead_makes_room_for_whoever_comes_next() {
    let memory = SpaceMemory::new();
    let names: Vec<String> = (0..=MOST_AHEAD_OF_ONE).map(|n| n.to_string()).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (first, last) = (names[0], names[MOST_AHEAD_OF_ONE]);
    let space = |who: &str| format!("space of {who}");
    let has = |who: &str, jti: &str| memory.is_revoked(&space(who), jti, 1);
    let take = |who: &str, jtis: &[&str]| memory.revoke_ahead(who, &space(who), jtis, 0);
    // One has two hundred, whatever it brings at once.
    assert!(!take("one", &names));
    assert!(has("one", first) && !has("one", last));
    let share = &names[..MOST_AHEAD_OF_ONE];
    for who in ["two", "three", "four", "five"] {
        assert!(take(who, share), "{who}");
    }
    assert_eq!(hold(&memory.ahead).len(), MOST_AHEAD);
    // The sixth pushes out the oldest of whoever has the most.
    assert!(take("six", &["a"]));
    assert!(has("six", "a") && !has("one", first) && has("one", names[1]));
    // One more of the second is not kept, in another space of theirs neither,
    // and one that is there may be said again.
    assert!(!take("two", &[last]) && !memory.revoke_ahead("two", "another", &[last], 0));
    assert!(!has("two", last) && !memory.is_revoked("another", last, 1));
    assert!(take("two", share) && share.iter().all(|jti| has("two", jti)));
    assert_eq!(hold(&memory.ahead).len(), MOST_AHEAD);
    // It is another list than that of what could not be written down.
    assert!(memory.revoke("seven", &["a"], 0));
    assert!(!memory.is_revoked("space of six", "a", REVOKED_LASTS_MS));
    assert!(memory.revoke_ahead("six", "space of six", &["b"], REVOKED_LASTS_MS));
    assert_eq!(hold(&memory.ahead).len(), 1);
}

/// Where a crowd of authorities has all the room, each with one, the next is
/// told how it is and loses nothing of its own.
#[test]
fn whoever_takes_back_more_than_a_crowd_leaves_room_for_is_told() {
    let memory = SpaceMemory::new();
    for n in 0..MOST_AHEAD {
        assert!(memory.revoke_ahead(&format!("one {n}"), "its own", &["a"], 0));
    }
    assert!(!memory.revoke_ahead("next", "room", &["a", "b"], 0));
    assert!(memory.is_revoked("room", "a", 1) && !memory.is_revoked("room", "b", 1));
    assert_eq!(hold(&memory.ahead).len(), MOST_AHEAD);
}

#[test]
fn that_an_account_is_not_on_is_said_once_and_of_no_more_than_there_is_room_for() {
    let memory = SpaceMemory::new();
    assert!(memory.first_off("one"));
    assert!(!memory.first_off("one"));
    assert!(memory.first_off("two"));
    let more = (0..2 * MOST_OFF).filter(|n| memory.first_off(&n.to_string()));
    assert_eq!(more.count(), MOST_OFF - 2);
    assert!(!memory.first_off("one"));
}

#[path = "review31_truth_memory.rs"]
mod review31_truth_memory;
