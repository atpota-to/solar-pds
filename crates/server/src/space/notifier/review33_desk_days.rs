//! Days of a server that has hosts of every kind to tell: how often each is told
//! what, how often that wakes the server, and whether it ends. It is woken by its
//! own timers and by nothing else.

use super::hosts::MINUTE_MS;
use super::round::tests::{HOUR_MS, REPO_UPDATE, note, owed, says, settle, two, writers};
use crate::oauth::{Told, hold};
use crate::oauth_support::now;
use crate::space::caller::tests::{Here, start};
use crate::space_support::{Ill, Person, World, until};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

/// Where every record of these tests is.
const PATH: &str = "com.example.note/one";
/// A day.
const DAY_MS: u64 = 24 * HOUR_MS;

/// Time that goes by for a server, by both of its clocks.
#[derive(Default)]
struct Days {
    /// How far the wall clock has been put forward, in milliseconds.
    ahead_ms: u64,
}

impl Days {
    /// Has so much go by at once.
    fn skip(&mut self, here: &Here, ms: u64) {
        self.ahead_ms += ms;
        here.memory.skip_ms(ms);
        here.set_clock(now() + self.ahead_ms / 1000);
    }

    /// Has so much go by, in which the server looks whenever it has a time to look
    /// at. Gives how often that was.
    fn go_by(&mut self, here: &Here, ms: u64) -> usize {
        let until = here.memory.now_ms() + ms;
        let mut wakes = 0;
        loop {
            let next = next_look(here);
            let at = here.memory.now_ms();
            let Some(next) = next.filter(|next| *next <= until) else {
                self.skip(here, until.saturating_sub(at));
                return wakes;
            };
            self.skip(here, next.saturating_sub(at));
            settle(here);
            wakes += 1;
        }
    }
}

/// When the server looks next, or `None` if it does not. In the middle of a look it
/// has no such time yet, and it begins one by itself when what it waits for is due
/// just after the last. So this is asked with the store in hand, as no look is under
/// way then, and with nobody at anything.
fn next_look(here: &Here) -> Option<u64> {
    let notifier = here.notifier();
    let next = std::cell::Cell::new(None);
    until("it is never done", || {
        let _store = hold(&notifier.0.app);
        let state = notifier.state();
        next.set(state.desk.next_ms());
        state.desk.going() == 0
            && !state.desk.has_work()
            && (next.get().is_some() || !state.running)
    });
    next.get()
}

/// What sixty repos that are owed to one server come to in six hours, once the
/// first waits are over, if it answers all of them like this, or is not there at
/// all: how often this server is woken, how often that one is told, and how often
/// the directory is asked.
fn six_hours_of(answers: Option<(u16, &str)>) -> (usize, usize, usize) {
    let two = two();
    match answers {
        None => two.world.make("home.test", Ill::Down),
        Some((status, name)) => {
            let told = says(status, error(name));
            let at = format!("https://home.test/xrpc/{REPO_UPDATE}");
            two.world.does(&at, move |_| told.clone());
        }
    }
    for n in 0..60 {
        let space = two.ann.space(&format!("s{n}"));
        two.away
            .server
            .write(&two.ben, &space, PATH, &note("hello"));
    }
    settle(&two.away);
    let mut days = Days::default();
    days.go_by(&two.away, 3 * HOUR_MS);
    two.world.asked();
    let wakes = days.go_by(&two.away, 6 * HOUR_MS);
    let told = two.world.count_asked("https://home.test/");
    let looked_up = two.world.count_asked("https://plc.directory/");
    (wakes, told, looked_up)
}

/// Ben writes in sixty spaces of a server that believes nobody: its clock is wrong,
/// or it reads the token of a notice in another way. It is there, so it is not left
/// alone as a whole like one that is gone, which is tried about once an hour. Each
/// write that it would not take waits by itself, for half an hour at the least once
/// the first waits are over.
#[test]
fn a_host_that_believes_nobody_is_told_of_each_repo_no_more_than_twice_an_hour() {
    let most = 60 * 2 * 6;
    let (woken, told, looked_up) = six_hours_of(Some((401, "BadJwtSignature")));
    assert!(
        woken <= most && told <= most && looked_up <= most,
        "in six hours this server was woken {woken} times, told that one {told} times, and asked \
         the directory {looked_up} times"
    );
    let gone = six_hours_of(None);
    assert!(
        gone.1 <= 2 * 6,
        "one that is gone was tried {} times",
        gone.1
    );
}

/// The same for longer: that ends with the week, for each of them, and nothing is
/// owed then and no timer kept.
#[test]
fn a_host_that_believes_nobody_is_left_alone_once_the_week_is_over() {
    let two = two();
    two.world.make("home.test", Ill::Says(401, None));
    for n in 0..6 {
        let space = two.ann.space(&format!("s{n}"));
        two.away
            .server
            .write(&two.ben, &space, PATH, &note("hello"));
    }
    settle(&two.away);
    let mut days = Days::default();
    days.go_by(&two.away, 7 * DAY_MS - HOUR_MS);
    assert_eq!(owed(&two.away).len(), 6, "it is tried for all of the week");
    days.go_by(&two.away, 3 * HOUR_MS);
    assert!(owed(&two.away).is_empty());
    assert_eq!(two.away.notifier().state().desk.next_ms(), None);
}

/// Ben has written in Ann's space before. Then a week of dark days comes, and the
/// line to Ann's server goes first. Ben writes, his server tries for five hours,
/// and its box goes out as well. Eight days later it starts, and Ann's line is
/// mended so long after that. Her server has been on all along, so it asks nobody
/// what they have. Gives how much was owed to it when its line was mended, whether
/// it has heard a day later, and whether it hears of what Ben writes then.
fn mended_after(ms: u64) -> (usize, bool, bool) {
    let mut two = two();
    two.ben_writes("before the dark");
    settle(&two.away);
    settle(&two.home);
    two.world.make("home.test", Ill::Down);
    let rev = two.ben_writes("the sun is gone");
    settle(&two.away);
    let mut days = Days::default();
    days.go_by(&two.away, 5 * HOUR_MS);
    // It is off for eight days, so only the time of day has gone on.
    two.away.restart();
    days.ahead_ms += 8 * DAY_MS;
    two.away.set_clock(now() + days.ahead_ms / 1000);
    settle(&two.away);
    days.go_by(&two.away, ms);
    let left = owed(&two.away).len();
    two.world.heal("home.test");
    days.go_by(&two.away, DAY_MS);
    let has = |rev: String| writers(&two.home, &two.space) == [(two.ben.did.clone(), rev)];
    let hears = has(rev);
    let next = two.ben_writes("the sun is back");
    settle(&two.away);
    (left, hears, has(next))
}

/// See there. The days that Ben's server was off count towards the seven, and nobody
/// is given up on in the first hour after it starts. So a line that is mended in that
/// hour is in time. One that is mended later is not, and the next write is told.
#[test]
fn a_friend_who_is_back_within_an_hour_of_this_server_hears_and_a_later_one_with_the_next_write() {
    assert_eq!(mended_after(30 * MINUTE_MS), (1, true, true));
    assert_eq!(mended_after(150 * MINUTE_MS), (0, false, true));
}

/// A server that is gone for good, and sixty repos whose words are for it. It is
/// tried with one of them at a time, and each is tried eight times at the least, so
/// it takes longer than the seven days that a single one takes. It ends all the same.
#[test]
fn a_host_that_is_gone_for_good_is_left_alone_in_the_end_however_much_it_is_owed() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    for n in 0..60 {
        let space = two.ann.space(&format!("s{n}"));
        two.away
            .server
            .write(&two.ben, &space, PATH, &note("hello"));
    }
    settle(&two.away);
    let mut days = Days::default();
    let mut gone_by = 0;
    while !owed(&two.away).is_empty() {
        assert!(gone_by < 20, "{} are owed still", owed(&two.away).len());
        days.go_by(&two.away, DAY_MS);
        gone_by += 1;
    }
    let tried = two.world.count_asked("https://home.test/");
    assert!(tried >= 60 * 8, "it was tried {tried} times");
    // About two weeks, as the docs say.
    assert!((12..=17).contains(&gone_by), "it took {gone_by} days");
    // The last to be given up on leaves a time to look at behind it. Nothing is found
    // then, and that is the end of it.
    days.go_by(&two.away, DAY_MS);
    assert_eq!(two.away.notifier().state().desk.next_ms(), None);
}

/// An answer that is an error.
fn error(name: &str) -> Json {
    json!({"error": name, "message": "no"})
}

/// Every kind of host there is, each with two repos to be told of. A day later all
/// of them are well. Everybody has heard then but those who had said no for good
/// and those that do not know what a notice is, nobody was asked before the time
/// they had named, and after that there is silence.
#[test]
fn of_hosts_of_every_kind_each_hears_what_it_did_not_refuse() {
    let world = World::new();
    let people = [
        Person::new("ben", "away.test"),
        Person::new("bea", "away.test"),
    ];
    let mut away = start(&world, "away.test", &people.each_ref());
    /// What becomes of what a host is owed.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Then {
        /// It hears of it.
        Hears,
        /// It has refused it.
        Refused,
        /// It is told with what is written next.
        Next,
    }
    use Then::{Hears, Next, Refused};
    let none = json!("");
    let kinds = [
        ("well", 200, None, none.clone(), Hears),
        ("moved", 302, None, none.clone(), Next),
        ("bad", 400, None, error("InvalidRequest"), Refused),
        ("future", 400, None, error("FutureRev"), Hears),
        ("who", 401, None, error("BadJwtSignature"), Hears),
        ("no", 403, None, error("Forbidden"), Refused),
        ("nothere", 404, None, none.clone(), Refused),
        (
            "often",
            429,
            Some(20_000),
            error("RateLimitExceeded"),
            Hears,
        ),
        ("oftenbare", 429, Some(20_000), none.clone(), Hears),
        (
            "forever",
            429,
            Some(u64::MAX),
            error("RateLimitExceeded"),
            Hears,
        ),
        ("ill", 500, None, error("InternalServerError"), Hears),
        ("illbare", 500, None, none.clone(), Hears),
        ("unknown", 501, None, error("MethodNotImplemented"), Next),
        ("gateway", 502, None, none.clone(), Hears),
        ("strange", 999, None, none.clone(), Hears),
        ("down", 0, None, none, Hears),
    ];
    for (name, status, after, body, _) in &kinds {
        let host = format!("{name}.test");
        let keeper = Person::new(name, &host);
        keeper.publish(&world);
        if *status == 0 {
            world.make(&host, Ill::Down);
        }
        let told = Told {
            retry_after: *after,
            ..says(*status, body)
        };
        world.does(&format!("https://{host}/xrpc/{REPO_UPDATE}"), move |_| {
            told.clone()
        });
        for who in &people {
            away.server
                .write(who, &keeper.space("a"), PATH, &note("hello"));
        }
    }
    settle(&away);
    let mut days = Days::default();
    let mut last: BTreeMap<String, u64> = BTreeMap::new();
    let mut wakes = 0;
    while days.ahead_ms < DAY_MS {
        wakes += days.go_by(&away, 10 * MINUTE_MS);
        for asked in world.asked() {
            let (_, _, after, ..) = kinds
                .iter()
                .find(|(name, ..)| asked.at.starts_with(&format!("https://{name}.test/")))
                .unwrap_or(&kinds[0]);
            let Some(after) = after else { continue };
            // Who says it of one repo says nothing of the other.
            let about = format!("{} {}", asked.at, asked.json["repo"]);
            if let Some(before) = last.insert(about, days.ahead_ms) {
                let least = (after.min(&21_600) * 1000).saturating_sub(11 * MINUTE_MS);
                assert!(days.ahead_ms - before >= least, "too soon: {}", asked.at);
            }
        }
    }
    for (name, ..) in &kinds {
        world.heal(&format!("{name}.test"));
        world.does(&format!("https://{name}.test/xrpc/{REPO_UPDATE}"), |_| {
            says(200, "{}")
        });
    }
    days.go_by(&away, 7 * HOUR_MS);
    let told = world.asked();
    let mut wrong = Vec::new();
    for (name, .., then) in &kinds {
        let at = format!("https://{name}.test/");
        let heard = told
            .iter()
            .filter(|asked| asked.at.starts_with(&at))
            .count();
        if heard
            != if *then == Hears && *name != "well" {
                2
            } else {
                0
            }
        {
            wrong.push((name, then, heard));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    let left = kinds.iter().filter(|(.., then)| *then == Next).count();
    assert_eq!(owed(&away).len(), 2 * left);
    assert_eq!(away.notifier().state().desk.next_ms(), None);
    // Fourteen hosts with two repos each, and a try an hour for each at the most
    // once the first waits are over.
    assert!(wakes < 900, "{wakes} wakes in the first day");
    // Those that were to be told with what is written next are told when this
    // server starts again, too.
    away.restart();
    settle(&away);
    assert!(owed(&away).is_empty());
}

/// Ann's server believes nobody any more, for she has left it. Hours later her
/// document says where she is, and what Ben wrote is told there and not at the old
/// one.
#[test]
fn a_host_that_believes_nobody_and_has_been_left_is_not_told_for_her() {
    let two = two();
    two.world.make("home.test", Ill::Says(401, None));
    let rev = two.ben_writes("are you there?");
    settle(&two.away);
    let mut days = Days::default();
    days.go_by(&two.away, 5 * HOUR_MS);
    let moved = Person::new("ann", "new.test");
    assert_eq!(moved.did, two.ann.did);
    moved.publish(&two.world);
    let new = format!("https://new.test/xrpc/{REPO_UPDATE}");
    two.world.does(&new, |_| says(200, "{}"));
    two.world.asked();
    days.go_by(&two.away, 2 * HOUR_MS);
    let told: Vec<Json> = two
        .world
        .asked()
        .into_iter()
        .filter(|asked| asked.at == new)
        .map(|asked| asked.json)
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["repoRev"], json!(rev));
    assert!(owed(&two.away).is_empty());
    assert_eq!(two.away.notifier().state().desk.next_ms(), None);
}
