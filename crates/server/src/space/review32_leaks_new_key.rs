//! Somebody's signing key is changed, or taken out, while this server knows
//! the old one: what is made with the new one and with the old one, at every
//! age of what is known, with the directory well, down, busy with others or
//! used up by whoever asks.

use super::caller::tests::{Here, start};
use super::review32_leaks_forged::{network, use_up};
use super::sync::tests::{authorize_from, sent};
use crate::oauth_support::Reply;
use crate::space_support::syncer::{Mac, Syncer};
use crate::space_support::{Ill, Person, World, by_members, until};
use serde_json::{Value, json};
use solarpds_repo::Curve;
use std::sync::Arc;
use std::time::Duration;

/// What the key that somebody signs with is good for, by who asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// It is theirs.
    Good,
    /// It is not, and that is the last word.
    No,
    /// To come back.
    Later,
    /// To come back, for too much was asked.
    TooMuch,
}

/// What an answer says.
fn said(reply: &Reply) -> Said {
    let later = || {
        let after = reply.header("retry-after").expect("no word of when");
        assert!(after.parse::<u64>().unwrap() > 0);
    };
    match reply.status {
        200 => Said::Good,
        400 if reply.text().contains("RepoNotFound") => Said::Good,
        400 | 401 => Said::No,
        429 => {
            later();
            Said::TooMuch
        }
        503 => {
            later();
            Said::Later
        }
        other => panic!("{other}: {}", reply.text()),
    }
}

/// How this server comes to look somebody up.
type Way = fn(&Here, usize, &Person, &Person, &str) -> Reply;

/// A credential of theirs, or their word that somebody may be let in.
const WAYS: [(&str, Way); 2] = [
    ("a credential", |here, from, ann, who, _| {
        let space = who.space("theirs");
        let mut syncer = Syncer::new(1);
        syncer.forge(who, &space, json!({}));
        let headers = format!(
            "{}{}{}",
            network(from),
            syncer.headers(&ann.did),
            syncer.accept(Mac::Commit)
        );
        let target = format!(
            "com.atproto.space.getLatestCommit?space={space}&repo={}",
            ann.did
        );
        here.server.ask("GET", &target, &headers, "")
    }),
    ("a member's word", |here, from, _, who, space| {
        let token = sent(who, space, json!({}));
        authorize_from(here, from, space, json!({"delegationToken": token}))
    }),
];

/// How the directory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Directory {
    Well,
    Down,
    Busy,
    UsedUp,
}

/// Runs `then` while strangers have every turn at the directory.
fn while_busy<T>(world: &Arc<World>, here: &Here, then: impl FnOnce() -> T) -> T {
    use crate::oauth::{Errand, Wanted};
    world.asked();
    std::thread::scope(|scope| {
        for n in 0..4 {
            let memory = &here.memory;
            let name = format!("did:plc:busy{n:0>20}");
            world.does(&format!("https://plc.directory/{name}"), {
                move |_| {
                    // Longer than anybody waits for a turn.
                    std::thread::sleep(Duration::from_millis(6_500));
                    super::sync::tests::says(404, "")
                }
            });
            scope.spawn(move || {
                let from = format!("30.0.{n}.1").parse().unwrap();
                let mut errand = Errand::for_spaces(memory, Some(from));
                let _ = errand.get(&format!("https://plc.directory/{name}"), Wanted::Identity);
            });
        }
        until("the turns are not taken", || {
            world.count_asked("https://plc.directory/did:plc:busy") == 4
        });
        then()
    })
}

/// One who is a member of Ann's space, known here since `age`, or not at all.
struct Case {
    world: Arc<World>,
    here: Here,
    ann: Person,
    ben: Person,
    space: String,
}

impl Case {
    /// Starts it, and has Ben known by his first key for so long.
    fn new(way: Way, age: Option<u64>) -> Case {
        let world = World::new();
        let ann = Person::new("ann", "home.test");
        let ben = Person::new("ben", "away.test");
        ben.publish(&world);
        let here = start(&world, "home.test", &[&ann]);
        let space = ann.space("room");
        here.server.keep_space(
            &ann,
            &space,
            &by_members(false, false),
            &[(&ben, true, true)],
        );
        if let Some(minutes) = age {
            assert_eq!(said(&way(&here, 900, &ann, &ben, &space)), Said::Good);
            here.memory.skip_ms(minutes * 60_000);
        }
        Case {
            world,
            here,
            ann,
            ben,
            space,
        }
    }

    /// What is said to each of these, one after another.
    fn ask(&self, way: Way, directory: Directory, signers: &[&Person]) -> Vec<Said> {
        let all = || {
            signers
                .iter()
                .map(|who| said(&way(&self.here, 1, &self.ann, who, &self.space)))
                .collect()
        };
        match directory {
            Directory::Well => all(),
            Directory::Down => {
                self.world.make("plc.directory", Ill::Down);
                let said = all();
                self.world.heal("plc.directory");
                said
            }
            Directory::UsedUp => {
                use_up(&self.here, 1);
                all()
            }
            Directory::Busy => while_busy(&self.world, &self.here, all),
        }
    }
}

/// The ages of what is known, in minutes, or that nothing is.
const AGES: [Option<u64>; 7] = [
    None,
    Some(0),
    Some(9),
    Some(11),
    Some(59),
    Some(61),
    Some(25 * 60),
];

/// What the old key is still good for, once another is in its place.
fn old_is(directory: Directory, age: Option<u64>) -> Said {
    match (directory, age) {
        // What was read in the last ten minutes is gone by.
        (_, Some(0..=10)) => Said::Good,
        (Directory::Well, _) => Said::No,
        (Directory::UsedUp, _) => Said::TooMuch,
        (Directory::Busy, Some(11..60)) => Said::Good,
        (Directory::Down, Some(11..1440)) => Said::Good,
        _ => Said::Later,
    }
}

/// What the old key is told, and then what the new one is, each by a server
/// that has known the old one for so long. Panics if it is not what it is to
/// be.
fn both(name: &str, way: Way, directory: Directory, age: Option<u64>) {
    let case = format!("{name}, {directory:?}, {age:?}");
    let old = || {
        let here = Case::new(way, age);
        here.ben.with_key(Curve::P256, 3).publish(&here.world);
        let got = here.ask(way, directory, &[&here.ben]);
        assert_eq!(got, [old_is(directory, age)], "the old one: {case}");
    };
    let new = || {
        let new_is = match directory {
            Directory::Well => Said::Good,
            Directory::UsedUp => Said::TooMuch,
            _ => Said::Later,
        };
        let here = Case::new(way, age);
        let new = here.ben.with_key(Curve::P256, 3);
        new.publish(&here.world);
        // Each waits for a turn, so there is time for one alone.
        let times = if directory == Directory::Busy { 1 } else { 2 };
        let got = here.ask(way, directory, &[&new, &new][..times]);
        assert_eq!(got, vec![new_is; times], "the new one: {case}");
        // Once all is well and what was noted is over, each is what it is.
        here.here.memory.skip_ms(11 * 60_000);
        let last = here.ask(way, Directory::Well, &[&new, &here.ben]);
        assert_eq!(last, [Said::Good, Said::No], "at last: {case}");
    };
    if directory == Directory::Busy {
        std::thread::scope(|scope| {
            scope.spawn(old);
            new();
        });
    } else {
        old();
        new();
    }
}

/// The new key is good at once wherever it can be known, and is never told no
/// where it cannot; the old one is good for as long as is said and no longer.
#[test]
fn a_new_key_is_never_told_no_and_the_old_one_is_good_no_longer_than_is_said() {
    for (name, way) in WAYS {
        for directory in [Directory::Well, Directory::Down, Directory::UsedUp] {
            for age in AGES {
                both(name, way, directory, age);
            }
        }
    }
}

/// The same while strangers have all the turns. Whoever has to wait for one
/// waits for seconds, so all of these wait at the same time.
#[test]
fn a_new_key_is_never_told_no_while_the_directory_is_busy() {
    std::thread::scope(|scope| {
        for (name, way) in WAYS {
            for age in [None, Some(0), Some(11), Some(59), Some(61)] {
                scope.spawn(move || both(name, way, Directory::Busy, age));
            }
        }
    });
}

/// A forged signature came just before the key was changed, and has used up
/// the look of this minute. Whoever signs with the new key is told to come
/// back, and is let in a minute later though forged ones go on coming.
#[test]
fn forged_ones_hold_up_a_new_key_for_a_minute_and_no_longer() {
    for (name, way) in WAYS {
        for age in AGES {
            let case = Case::new(way, age);
            let forger = case.ben.with_key(Curve::K256, 9);
            assert_eq!(case.ask(way, Directory::Well, &[&forger]), [Said::No]);
            let new = case.ben.with_key(Curve::P256, 3);
            new.publish(&case.world);
            let first = case.ask(way, Directory::Well, &[&new]);
            assert_eq!(first, [Said::Later], "{name} {age:?}");
            for n in 0..6 {
                case.here.memory.skip_ms(10_100);
                let forged = case.ask(way, Directory::Well, &[&forger]);
                assert_ne!(forged, [Said::Good], "{name} {age:?} {n}");
            }
            let last = case.ask(way, Directory::Well, &[&new]);
            assert_eq!(last, [Said::Good], "{name} {age:?}");
        }
    }
}

/// A key that is taken out of the document, with none in its place, is no
/// key any more, and a credential that was used just before is not good for
/// longer than twenty minutes.
#[test]
fn a_key_that_was_taken_out_opens_nothing_after_twenty_minutes() {
    let case = Case::new(WAYS[0].1, Some(9));
    let space = case.ben.space("theirs");
    let mut syncer = Syncer::new(1);
    syncer.forge(&case.ben, &space, json!({}));
    let headers = format!(
        "{}{}{}",
        network(1),
        syncer.headers(&case.ann.did),
        syncer.accept(Mac::Commit)
    );
    let target = format!(
        "com.atproto.space.getLatestCommit?space={space}&repo={}",
        case.ann.did
    );
    let show = || said(&case.here.server.ask("GET", &target, &headers, ""));
    assert_eq!(show(), Said::Good);
    let mut document: Value = case.ben.document();
    document["verificationMethod"] = json!([]);
    case.world.put(&case.ben.at(), document.to_string());
    for _ in 0..9 {
        case.here.memory.skip_ms(60_000);
        assert_eq!(show(), Said::Good);
    }
    case.here.memory.skip_ms(61_000);
    assert_eq!(show(), Said::No);
    for (_, way) in WAYS {
        case.here.memory.skip_ms(61_000);
        assert_eq!(case.ask(way, Directory::Well, &[&case.ben]), [Said::No]);
    }
}
