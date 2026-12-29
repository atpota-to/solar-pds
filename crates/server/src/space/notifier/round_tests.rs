//! What other servers are told and when, over real connections: two servers in
//! one process, with someone who writes on one and who keeps the space on the
//! other, and stand-ins for whoever else there is. Hours go by at once.

use super::super::desk::End;
use super::super::hosts::MINUTE_MS;
use super::*;
use crate::oauth::{Told, hold};
use crate::oauth_support::{claims, now};
use crate::space::caller::tests::{Here, start};
use crate::space_support::{Asked, Ill, Person, World, by_members, until};
use serde_json::{Value as Json, json};
use solarpds_repo::token::{base64url, from_base64url};
use solarpds_space::Policy;
use solarpds_store::space::{Hosted, Listener as Registered};
use solarpds_syntax::{Did, SpaceRef, Tid};
use solarpds_testkit::run::is_emulated;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The method a space's host is told with.
pub(in crate::space) const REPO_UPDATE: &str = "com.atproto.space.notifyRepoUpdate";
/// Where Ann's server is told.
pub(in crate::space) const HOME: &str = "https://home.test/xrpc/com.atproto.space.notifyRepoUpdate";
/// Where a listener is told.
pub(in crate::space) const READER: &str =
    "https://reader.test/xrpc/com.atproto.space.notifySpaceUpdate";
/// An hour, in milliseconds.
pub(in crate::space) const HOUR_MS: u64 = 60 * MINUTE_MS;

/// Ann keeps a space on a server of her own, and Ben and Bea have theirs on
/// another. Everybody may write.
pub(in crate::space) struct Two {
    /// The internet.
    pub(in crate::space) world: Arc<World>,
    /// Ann's server.
    pub(in crate::space) home: Here,
    /// Ben's and Bea's.
    pub(in crate::space) away: Here,
    /// Who keeps the space.
    pub(in crate::space) ann: Person,
    /// Someone who writes in it.
    pub(in crate::space) ben: Person,
    /// Someone else who does.
    pub(in crate::space) bea: Person,
    /// The space.
    pub(in crate::space) space: String,
}

/// Starts it all. Nobody has written yet.
pub(in crate::space) fn two() -> Two {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let (ben, bea) = (
        Person::new("ben", "away.test"),
        Person::new("bea", "away.test"),
    );
    let away = start(&world, "away.test", &[&ben, &bea]);
    let space = ann.space("a");
    home.server
        .keep_space(&ann, &space, &by_members(true, true), &[]);
    // Neither has anything left to do for having just started.
    settle(&home);
    settle(&away);
    Two {
        world,
        home,
        away,
        ann,
        ben,
        bea,
        space,
    }
}

/// A record.
pub(in crate::space) fn note(text: &str) -> Json {
    json!({"$type": "com.example.note", "text": text})
}

/// Has a server do all that it can do now, and waits until it has.
pub(in crate::space) fn settle(here: &Here) {
    let notifier = here.notifier();
    notifier.poke();
    // A server that has just started pokes once by itself. If that comes after this
    // poke, another round follows, and the thread is there until that is over too.
    until("the round does not end", || {
        let state = notifier.state();
        state.seen == state.pokes
    });
}

/// The same after so long.
pub(in crate::space) fn after(here: &Here, ms: u64) {
    here.memory.skip_ms(ms);
    settle(here);
}

/// Whether a server is telling anybody anything, or has a timer for it.
pub(in crate::space) fn is_running(here: &Here) -> bool {
    here.notifier().state().running
}

/// Waits until it is not.
pub(in crate::space) fn rests(here: &Here) {
    until("the thread is still there", || !is_running(here));
}

/// The space as the store has it.
pub(in crate::space) fn hosted(here: &Here, space: &str) -> Hosted {
    let store = here.server.store();
    let space = SpaceRef::new(space).unwrap();
    store.hosted_space(space).unwrap().unwrap()
}

/// Who writes in a space, by what its host knows, with where they are.
pub(in crate::space) fn writers(here: &Here, space: &str) -> Vec<(String, String)> {
    let mut all = Vec::new();
    here.server
        .store()
        .space_writers(&hosted(here, space), None, &mut |writer| {
            if !writer.removed {
                all.push((writer.did, writer.repo_rev.to_string()));
            }
            true
        })
        .unwrap();
    all.sort();
    all
}

/// What is owed by a server, and how often each has failed.
pub(in crate::space) fn owed(here: &Here) -> Vec<u32> {
    let notifier = here.notifier();
    let owed = hold(&notifier.0.app).store().space_owed(1000).unwrap();
    owed.iter()
        .map(|owed| match owed {
            Owed::Repo { tries, .. } | Owed::Judge { tries, .. } | Owed::Listener { tries, .. } => {
                *tries
            }
        })
        .collect()
}

/// An answer.
pub(in crate::space) fn says(status: u16, body: impl ToString) -> Told {
    Told {
        status,
        retry_after: None,
        body: body.to_string().into_bytes(),
    }
}

/// An answer that is an error.
pub(in crate::space) fn refuses(status: u16, error: &str) -> Told {
    says(status, json!({"error": error, "message": "no"}))
}

/// What was asked at an address since this was last called.
pub(in crate::space) fn asked_at(world: &World, at: &str) -> Vec<Asked> {
    let mut asked = world.asked();
    asked.retain(|asked| asked.at.split('?').next() == Some(at));
    asked
}

impl Two {
    /// Ben writes, and this is the revision his repo is at.
    pub(in crate::space) fn ben_writes(&self, text: &str) -> String {
        self.write(&self.ben, text)
    }

    /// Somebody of the other server does.
    pub(in crate::space) fn write(&self, who: &Person, text: &str) -> String {
        let path = "com.example.note/one";
        self.away.server.write(who, &self.space, path, &note(text))
    }

    /// Has somebody at `reader.test` listen to the space, from now on for an
    /// hour.
    pub(in crate::space) fn listen(&self, token: &str) {
        self.listen_at("https://reader.test", token);
    }

    /// The same at another address.
    pub(in crate::space) fn listen_at(&self, endpoint: &str, token: &str) {
        let store = self.home.server.store();
        let listener = Registered {
            endpoint,
            token,
            who: "did:web:reader.test",
            expires_micros: (now() + 3600) * 1_000_000,
        };
        store
            .space_listen(
                &hosted(&self.home, &self.space),
                listener,
                now() * 1_000_000,
            )
            .unwrap();
    }

    /// Ann's server hears of a repo in the space, without anyone telling it.
    pub(in crate::space) fn hears_of(&self, who: &str, n: u64) -> Tid {
        let rev = Tid::from_parts((now() - 1000) * 1_000_000 + n, 0).unwrap();
        self.hears(who, rev);
        rev
    }

    /// The same of one revision.
    pub(in crate::space) fn hears(&self, who: &str, rev: Tid) {
        let did = Did::new(who).unwrap();
        let hosted = hosted(&self.home, &self.space);
        let step = self
            .home
            .server
            .store()
            .space_wrote(&hosted, None, did, rev, &[7; 32], now() * 1_000_000)
            .unwrap()
            .unwrap();
        let news = super::super::News::Wrote {
            did: who.into(),
            rev,
            data: [7; 32],
        };
        self.home.notifier().changed(&self.space, news, step);
    }
}

/// The updates in what was asked of a listener.
pub(in crate::space) fn updates(asked: &[Asked]) -> Vec<Json> {
    asked
        .iter()
        .map(|asked| asked.json["update"].clone())
        .collect()
}

#[test]
fn what_is_written_here_is_told_to_the_host_of_its_space_once() {
    let two = two();
    let rev = two.ben_writes("first");
    until("nobody hears of it", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), rev.clone())]
    });
    rests(&two.away);
    let told = asked_at(&two.world, HOME);
    assert_eq!(told.len(), 1, "{told:?}");
    let notice = &told[0];
    assert_eq!((notice.by.as_str(), notice.method), ("away.test", "POST"));
    assert!(notice.headers.is_empty());
    let head = {
        let store = two.away.server.store();
        let account = two.away.server.account(&two.ben);
        let space = SpaceRef::new(&two.space).unwrap();
        store.space_head(&account, space).unwrap().unwrap()
    };
    let data = base64url(&head.data).replace('-', "+").replace('_', "/");
    let body = json!({
        "space": two.space,
        "repo": two.ben.did,
        "repoRev": rev,
        "data": {"$bytes": data},
    });
    assert_eq!(notice.json, body);
    // It is signed for this and for a minute.
    let token = notice.authorization.as_deref().unwrap();
    let claims = claims(token.strip_prefix("Bearer ").unwrap());
    assert_eq!(claims["iss"], two.ben.did);
    assert_eq!(claims["aud"], format!("{}#atproto_pds", two.ann.did));
    assert_eq!(claims["lxm"], REPO_UPDATE);
    let lasts = claims["exp"].as_u64().unwrap() - claims["iat"].as_u64().unwrap();
    assert_eq!(lasts, 60);
    // Nothing more is said of it, whatever else happens, and each new
    // revision is told by itself.
    settle(&two.away);
    after(&two.away, 48 * HOUR_MS);
    assert_eq!(two.world.asked().len(), 0);
    rests(&two.away);
    let second = two.ben_writes("second");
    until("nobody hears of the second", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), second.clone())]
    });
    assert_eq!(asked_at(&two.world, HOME).len(), 1);
}

#[test]
fn a_host_that_is_away_for_a_night_hears_everything_once_it_is_back() {
    let two = two();
    // What stands before it says that it is not there.
    two.world.make("home.test", Ill::Says(530, None));
    two.ben_writes("evening");
    until("nobody is told", || two.world.count_asked(HOME) == 1);
    settle(&two.away);
    two.write(&two.bea, "evening");
    let last = two.ben_writes("later that evening");
    // What is newer is tried once more within seconds, and neither another
    // repo nor another revision makes the next try any sooner than half a
    // minute after that.
    settle(&two.away);
    for _ in 0..10 {
        after(&two.away, 2_900);
    }
    assert_eq!(asked_at(&two.world, HOME).len(), 2);
    let failed = || owed(&two.away).iter().sum::<u32>() as usize;
    let before = failed();
    let mut tries = 0;
    for minute in 0..10 * 60 {
        if minute == 300 {
            // Now nothing answers at all.
            two.world.make("home.test", Ill::Down);
        }
        after(&two.away, MINUTE_MS);
        // One goes ahead each time to see whether anybody is there.
        let asked = asked_at(&two.world, HOME).len();
        assert!(asked <= 1, "minute {minute}: {asked}");
        tries += asked;
    }
    // Twice an hour at the most, but for the first hour.
    assert!((10..=26).contains(&tries), "{tries}");
    // Each is written down, whether anything was answered or not.
    assert_eq!(failed() - before, tries);
    assert_eq!(writers(&two.home, &two.space), []);
    two.world.heal("home.test");
    let bea = {
        let store = two.away.server.store();
        let account = two.away.server.account(&two.bea);
        let space = SpaceRef::new(&two.space).unwrap();
        store.space_head(&account, space).unwrap().unwrap().rev
    };
    after(&two.away, HOUR_MS);
    let mut want = vec![
        (two.ben.did.clone(), last),
        (two.bea.did.clone(), bea.to_string()),
    ];
    want.sort();
    assert_eq!(writers(&two.home, &two.space), want);
    assert!(owed(&two.away).is_empty());
    rests(&two.away);
}

#[test]
fn a_host_that_says_when_to_come_back_is_not_told_before_that() {
    let two = two();
    two.world.make("home.test", Ill::Says(429, Some(1200)));
    let rev = two.ben_writes("a");
    until("nobody is told", || two.world.count_asked(HOME) == 1);
    settle(&two.away);
    two.world.heal("home.test");
    two.world.asked();
    after(&two.away, 19 * MINUTE_MS);
    assert_eq!(two.world.asked().len(), 0);
    after(&two.away, MINUTE_MS);
    assert_eq!(writers(&two.home, &two.space), [(two.ben.did.clone(), rev)]);
}

#[test]
fn an_account_whose_document_cannot_be_read_is_told_once_it_can_be() {
    let two = two();
    two.world.make("plc.directory", Ill::Down);
    let rev = two.ben_writes("a");
    until("nobody is looked up", || {
        two.world.count_asked(&two.ann.at()) > 0
    });
    settle(&two.away);
    assert_eq!(two.world.count_asked(HOME), 0);
    assert_eq!(owed(&two.away), [1]);
    two.world.heal("plc.directory");
    // What is known of whom is kept apart from who is left alone.
    after(&two.away, HOUR_MS);
    assert_eq!(writers(&two.home, &two.space), [(two.ben.did.clone(), rev)]);
}

#[test]
fn a_host_that_has_moved_is_told_where_it_is_now() {
    let two = two();
    let (last, old) = (
        "https://old.test",
        format!("https://old.test/xrpc/{REPO_UPDATE}"),
    );
    let mut document = two.ann.document();
    document["service"][0]["serviceEndpoint"] = last.into();
    // Where she was they say each of the things that a server says of someone
    // who has left.
    for (n, left) in [
        refuses(400, "SpaceNotFound"),
        refuses(501, "MethodNotImplemented"),
        says(302, ""),
        says(404, "<p>no such page"),
    ]
    .into_iter()
    .enumerate()
    {
        two.world.put(&two.ann.at(), document.to_string());
        two.world.put(&old, "");
        // What was known of her is a day old, and what is known now is that
        // she lives there.
        two.away.memory.skip_ms(25 * HOUR_MS);
        two.ben_writes(&format!("{n} there"));
        settle(&two.away);
        assert_eq!(asked_at(&two.world, &old).len(), 1);
        // Two minutes later she has gone home.
        two.ann.publish(&two.world);
        two.away.memory.skip_ms(2 * MINUTE_MS);
        let answer = left.clone();
        two.world.does(&old, move |_| answer.clone());
        let rev = two.ben_writes(&format!("{n} here"));
        settle(&two.away);
        let want = [(two.ben.did.clone(), rev)];
        assert_eq!(writers(&two.home, &two.space), want, "{left:?}");
        assert_eq!(asked_at(&two.world, &old).len(), 1, "{left:?}");
        assert!(owed(&two.away).is_empty());
        two.world.living.lock().unwrap().remove(&old);
    }
}

#[test]
fn a_no_is_the_last_word_and_a_server_that_knows_no_notices_is_asked_at_the_next_write() {
    let two = two();
    let answers = Arc::new(std::sync::Mutex::new(refuses(400, "SpaceNotFound")));
    let answer = answers.clone();
    two.world
        .does(HOME, move |_| answer.lock().unwrap().clone());
    let mut n = 0;
    let mut told_in_all = |answer: Told| {
        *answers.lock().unwrap() = answer;
        n += 1;
        two.ben_writes(&format!("{n}"));
        settle(&two.away);
        let first = asked_at(&two.world, HOME).len();
        for _ in 0..20 {
            after(&two.away, HOUR_MS);
        }
        rests(&two.away);
        (first, asked_at(&two.world, HOME).len(), owed(&two.away))
    };
    for (status, error) in [
        (400, "SpaceNotFound"),
        (400, "InvalidRequest"),
        (400, ""),
        (404, "NotFound"),
        (410, "Gone"),
        (413, "PayloadTooLarge"),
    ] {
        let told = told_in_all(refuses(status, error));
        assert_eq!(told, (1, 0, vec![]), "{status} {error}");
    }
    // Whoever refuses the signature may have read an old document, and is
    // told once more a minute later.
    let told = told_in_all(refuses(403, "BadJwtSignature"));
    assert_eq!(told, (1, 1, vec![]));
    // Neither of these has heard. It stays owed, and does not go again by
    // itself.
    for status in [301, 307, 501] {
        let told = told_in_all(says(status, ""));
        assert_eq!(told, (1, 0, vec![0]), "{status}");
    }
    assert_eq!(told_in_all(says(200, "")), (1, 0, vec![]));
}

#[test]
fn what_may_pass_goes_again_and_is_written_down_as_a_failure() {
    let two = two();
    for (n, status) in [408, 425, 429, 500, 502, 503, 504, 520, 530, 599]
        .into_iter()
        .enumerate()
    {
        two.world.make("home.test", Ill::Says(status, None));
        let rev = two.ben_writes(&format!("{n}"));
        settle(&two.away);
        assert_eq!(asked_at(&two.world, HOME).len(), 1, "{status}");
        assert_eq!(owed(&two.away), [1], "{status}");
        two.world.heal("home.test");
        after(&two.away, MINUTE_MS);
        let want = [(two.ben.did.clone(), rev)];
        assert_eq!(writers(&two.home, &two.space), want, "{status}");
        assert_eq!(asked_at(&two.world, HOME).len(), 1, "{status}");
    }
}

#[test]
fn a_revision_that_is_too_new_for_the_host_waits_by_itself() {
    let two = two();
    // Ann's server is an hour behind.
    two.home.set_clock(now() - 3600);
    // So it takes nothing that was signed now, either: the tokens are made up
    // here, which only an old one could be good for. A stand-in says what it
    // would say to a sender whose clock runs ahead for its repo alone.
    let late = Arc::new(AtomicUsize::new(0));
    let own = late.clone();
    let ben = two.ben.did.clone();
    two.world.does(HOME, move |asked| {
        if asked.json["repo"] == ben.as_str() && own.fetch_add(1, Ordering::SeqCst) < 3 {
            return refuses(400, "FutureRev");
        }
        says(200, "")
    });
    two.ben_writes("from the future");
    settle(&two.away);
    assert_eq!(owed(&two.away), [1]);
    // The host is there, and hears everything else.
    two.write(&two.bea, "now");
    settle(&two.away);
    let repos = |asked: Vec<Asked>| -> Vec<String> {
        let of = |asked: &Asked| asked.json["repo"].as_str().unwrap().to_owned();
        asked.iter().map(of).collect()
    };
    let told = repos(asked_at(&two.world, HOME));
    assert_eq!(told, [two.ben.did.clone(), two.bea.did.clone()]);
    for (minutes, tries) in [(1, 1), (1, 0), (1, 1), (3, 0), (1, 1), (600, 0)] {
        after(&two.away, minutes * MINUTE_MS);
        let told = asked_at(&two.world, HOME).len();
        assert_eq!(told, tries, "after {minutes} minutes");
    }
    assert_eq!(late.load(Ordering::SeqCst), 4);
    assert!(owed(&two.away).is_empty());
}

/// Six people here write in the spaces of four others, each on a server of its
/// own, which takes its time. Gives how many were told something at once, of
/// four and twenty notices.
fn at_once(power: PowerState) -> usize {
    let world = World::new();
    let people: Vec<Person> = (0..6)
        .map(|n| Person::new(&format!("w{n}"), "away.test"))
        .collect();
    let all: Vec<&Person> = people.iter().collect();
    let away = start(&world, "away.test", &all);
    let store = away.server.store();
    store.set_power(power, None, now() * 1_000_000).unwrap();
    let (at_all, most_at_all) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    for host in ["one", "two", "three", "four"] {
        let keeper = Person::new(host, &format!("{host}.test"));
        keeper.publish(&world);
        let at_one = Arc::new(AtomicUsize::new(0));
        let (at_all, most) = (at_all.clone(), most_at_all.clone());
        world.does(
            &format!("https://{host}.test/xrpc/{REPO_UPDATE}"),
            move |_| {
                assert_eq!(at_one.fetch_add(1, Ordering::SeqCst), 0, "two at once");
                most.fetch_max(at_all.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                // Long enough for another to be told meanwhile, if one is.
                let long = if is_emulated() { 500 } else { 20 };
                std::thread::sleep(Duration::from_millis(long));
                at_all.fetch_sub(1, Ordering::SeqCst);
                at_one.fetch_sub(1, Ordering::SeqCst);
                says(200, "")
            },
        );
        for person in &people {
            let space = keeper.space("a");
            away.server
                .write(person, &space, "com.example.note/a", &note(host));
        }
    }
    until("not everybody is told", || owed(&away).is_empty());
    rests(&away);
    let all = world.asked();
    let told = all.iter().filter(|asked| asked.at.ends_with(REPO_UPDATE));
    assert_eq!(told.count(), 24);
    most_at_all.load(Ordering::SeqCst)
}

/// It has been heard from all along by whoever writes in the first one, and
/// the hour in which nobody is asked twice is not to be spent on that.
#[test]
fn a_server_that_no_space_is_on_yet_has_missed_nothing_by_the_time_one_is() {
    for poked in [false, true] {
        let world = World::new();
        let ann = Person::new("ann", "home.test");
        let home = start(&world, "home.test", &[&ann]);
        let ben = Person::new("ben", "away.test");
        ben.publish(&world);
        let notifier = home.notifier();
        // It hears of something public, or it is told to look.
        until("it has not begun", || notifier.state().settled);
        notifier.state().settled = false;
        if poked {
            settle(&home);
        } else {
            notifier.heard(hold(&notifier.0.app).store());
        }
        assert!(notifier.state().settled, "{poked}");
        assert!(!is_running(&home) || poked);
        let space = ann.space("a");
        home.server
            .keep_space(&ann, &space, &by_members(true, true), &[]);
        let rev = Tid::from_parts(now() * 1_000_000, 0).unwrap();
        let aud = format!("{}#atproto_pds", ann.did);
        let token = ben.service_token(&aud, REPO_UPDATE, json!({}));
        let headers = format!("Content-Type: application/json\r\n{token}");
        let body = json!({
            "space": space,
            "repo": ben.did,
            "repoRev": rev.to_string(),
            "data": {"$bytes": base64url(&[9; 32])},
        });
        let taken = home
            .server
            .ask("POST", REPO_UPDATE, &headers, &body.to_string());
        assert_eq!(taken.status, 200, "{}", taken.text());
        settle(&home);
        rests(&home);
        assert_eq!(world.count_asked("https://away.test/"), 0, "{poked}");
    }
}

#[test]
fn a_host_is_told_one_thing_at_a_time_and_few_hosts_at_once() {
    // The third is kept for whoever waits.
    assert_eq!(at_once(PowerState::Awake), 2);
    assert_eq!(at_once(PowerState::Thrifty), 1);
}

/// The number of the one repo that somebody of Ben's server has in a space.
fn number(two: &Two, space: &str) -> i64 {
    let db = rusqlite::Connection::open(&two.away.server.path).unwrap();
    let sql = "SELECT r.id FROM space_repo r JOIN space s ON s.id = r.space WHERE s.uri = ?1";
    db.query_row(sql, [space], |row| row.get(0)).unwrap()
}

#[test]
fn who_waits_for_the_first_try_waits_for_no_other_server() {
    let two = two();
    // Two servers that take their time, with something for each.
    for host in ["slow", "slower"] {
        let keeper = Person::new(host, &format!("{host}.test"));
        keeper.publish(&two.world);
        let at = format!("{host}.test");
        two.world.make(&at, Ill::Slow(Duration::from_secs(4)));
        let space = keeper.space("a");
        let path = "com.example.note/a";
        two.away.server.write(&two.bea, &space, path, &note("a"));
        two.world.first_asked(&format!("https://{at}/"));
    }
    let rev = two.ben_writes("quick");
    let began = Instant::now();
    let notifier = two.away.notifier();
    notifier.poke_and_wait(number(&two, &two.space), Duration::from_secs(3));
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(writers(&two.home, &two.space), [(two.ben.did.clone(), rev)]);
    // The two are still at it.
    assert_eq!(notifier.state().desk.going(), 2);
    // If that server is down it is over as soon as that is known, and at once
    // the next time.
    two.world.make("home.test", Ill::Down);
    for _ in 0..2 {
        two.ben_writes("nobody hears this");
        let began = Instant::now();
        notifier.poke_and_wait(number(&two, &two.space), Duration::from_secs(3));
        assert!(began.elapsed() < Duration::from_secs(1));
    }
    assert_eq!(two.world.count_asked(HOME), 2);
    // For one that is slow itself it is over when the time is.
    let slow = Person::new("slow", "slow.test").space("a");
    let began = Instant::now();
    notifier.poke_and_wait(number(&two, &slow), Duration::from_millis(300));
    assert!(began.elapsed() >= Duration::from_millis(300));
    assert!(began.elapsed() < Duration::from_secs(2));
}

/// Somebody writes in many spaces on a server that takes its time. They keep no
/// more than a quarter of the connections with that, and whoever comes then is
/// answered at once, and their word told all the same.
#[test]
fn only_so_many_wait_for_a_first_try_at_once() {
    let two = two();
    let keeper = Person::new("slow", "slow.test");
    keeper.publish(&two.world);
    let slow = Ill::Slow(Duration::from_secs(4));
    two.world.make("slow.test", slow);
    let (space, path) = (keeper.space("a"), "com.example.note/a");
    two.away.server.write(&two.bea, &space, path, &note("a"));
    let slow = number(&two, &space);
    let notifier = two.away.notifier();
    std::thread::scope(|scope| {
        let most = super::super::MOST_WAITING;
        for _ in 0..most {
            scope.spawn(|| notifier.poke_and_wait(slow, Duration::from_secs(3)));
        }
        until("they do not wait", || {
            notifier.state().desk.waiting() == most
        });
        let rev = two.ben_writes("quick");
        notifier.poke_and_wait(number(&two, &two.space), Duration::from_secs(60));
        assert_eq!(notifier.state().desk.waiting(), most, "nobody was to go");
        until("nobody hears of it", || {
            writers(&two.home, &two.space) == [(two.ben.did.clone(), rev.clone())]
        });
    });
    assert_eq!(notifier.state().desk.waiting(), 0);
}

#[test]
fn of_a_thousand_pokes_from_eight_threads_comes_one_notice_for_each_write() {
    let two = two();
    let notifier = two.away.notifier();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..125 {
                    notifier.poke();
                    std::thread::yield_now();
                }
            });
        }
        for n in 0..5 {
            two.ben_writes(&format!("{n}"));
            two.write(&two.bea, &format!("{n}"));
        }
    });
    until("not everybody is told", || owed(&two.away).is_empty());
    rests(&two.away);
    let told = asked_at(&two.world, HOME);
    let mut seen = std::collections::BTreeSet::new();
    for one in &told {
        let what = (
            one.json["repo"].to_string(),
            one.json["repoRev"].to_string(),
        );
        assert!(seen.insert(what), "told twice: {one:?}");
    }
    assert!((2..=10).contains(&told.len()));
    let heads: Vec<String> = [&two.bea, &two.ben]
        .iter()
        .map(|who| {
            let store = two.away.server.store();
            let account = two.away.server.account(who);
            let space = SpaceRef::new(&two.space).unwrap();
            let head = store.space_head(&account, space).unwrap().unwrap();
            head.rev.to_string()
        })
        .collect();
    let mut known: Vec<String> = writers(&two.home, &two.space)
        .into_iter()
        .map(|w| w.1)
        .collect();
    known.sort();
    let mut heads = heads;
    heads.sort();
    assert_eq!(known, heads);
}

#[test]
fn a_write_that_is_for_everybody_starts_no_thread() {
    let two = two();
    two.ben_writes("a");
    until("nobody hears of it", || {
        !writers(&two.home, &two.space).is_empty()
    });
    settle(&two.away);
    rests(&two.away);
    let pokes = two.away.notifier().state().pokes;
    let store = two.away.server.store();
    for n in 0..20 {
        let mut record = Vec::new();
        let value = solarpds_drisl::from_json(note("hello").to_string().as_bytes()).unwrap();
        assert!(value.encode(&mut record));
        let write = solarpds_store::RecordWrite::Create {
            collection: "com.example.note",
            rkey: &n.to_string(),
            record: &record,
        };
        store
            .write(&two.bea.did, &[write], now() * 1_000_000)
            .unwrap();
    }
    // Each of them said so, and this comes after them all.
    let last = two.ben_writes("b");
    until("nobody hears of the last", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), last.clone())]
    });
    rests(&two.away);
    assert_eq!(two.away.notifier().state().pokes, pokes + 1);
}

#[test]
fn a_host_that_sleeps_hears_what_was_written_once_it_is_awake() {
    let two = two();
    let store = two.home.server.store();
    let at = now() * 1_000_000;
    store.set_power(PowerState::Asleep, Some(600), at).unwrap();
    let rev = two.ben_writes("while she sleeps");
    until("nobody is told", || two.world.count_asked(HOME) == 1);
    settle(&two.away);
    assert_eq!(owed(&two.away), [1]);
    after(&two.away, 9 * MINUTE_MS);
    assert_eq!(two.world.count_asked(HOME), 1, "it said ten minutes");
    store.set_power(PowerState::Awake, None, at).unwrap();
    after(&two.away, MINUTE_MS);
    assert_eq!(writers(&two.home, &two.space), [(two.ben.did.clone(), rev)]);
    rests(&two.away);
}

#[test]
fn a_server_that_sleeps_tells_nobody_and_tells_everything_once_it_is_awake() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    let rev = two.ben_writes("before it sleeps");
    until("nobody is told", || two.world.count_asked(HOME) == 1);
    settle(&two.away);
    assert!(is_running(&two.away), "there is nothing it waits for");
    let store = two.away.server.store();
    let at = now() * 1_000_000;
    for state in [
        PowerState::WindingDown,
        PowerState::Asleep,
        PowerState::Waking,
    ] {
        store.set_power(state, None, at).unwrap();
        // It hears of that by itself, and nothing is left that would wake it.
        rests(&two.away);
        after(&two.away, HOUR_MS);
        rests(&two.away);
        assert_eq!(two.world.count_asked(HOME), 1, "{state:?}");
    }
    two.world.heal("home.test");
    // The one it could not reach is not left alone any longer.
    store.set_power(PowerState::Awake, None, at).unwrap();
    until("nobody hears of it", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), rev.clone())]
    });
    rests(&two.away);
}

#[test]
fn what_was_owed_when_a_server_stopped_is_told_when_it_starts() {
    let mut two = two();
    two.world.make("home.test", Ill::Down);
    let rev = two.ben_writes("before it stops");
    until("nobody is told", || two.world.count_asked(HOME) == 1);
    settle(&two.away);
    two.world.heal("home.test");
    two.away.restart();
    until("nobody hears of it", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), rev.clone())]
    });
    rests(&two.away);
    // The next start has nothing to do.
    let told = two.world.count_asked(HOME);
    two.away.restart();
    settle(&two.away);
    rests(&two.away);
    assert_eq!(two.world.count_asked(HOME), told);
}

#[test]
fn what_a_host_has_heard_is_written_down_at_once_and_not_said_again_after_a_start_or_a_sleep() {
    let mut two = two();
    let db = rusqlite::Connection::open(&two.away.server.path).unwrap();
    let ask = |sql: &str| -> i64 { db.query_row(sql, [], |row| row.get(0)).unwrap() };
    for text in ["a", "b", "c"] {
        two.ben_writes(text);
        settle(&two.away);
        assert_eq!(two.world.count_asked(HOME), 1);
        assert_eq!(ask("SELECT told = rev FROM space_repo"), 1);
        two.world.asked();
    }
    // Whoever starts anew has nothing to say and nothing to write.
    let before = ask("PRAGMA data_version");
    two.away.restart();
    settle(&two.away);
    rests(&two.away);
    assert_eq!(ask("PRAGMA data_version"), before);
    // Nor has whoever wakes.
    let store = two.away.server.store();
    let at = now() * 1_000_000;
    store.set_power(PowerState::Asleep, None, at).unwrap();
    settle(&two.away);
    store.set_power(PowerState::Awake, None, at).unwrap();
    settle(&two.away);
    assert_eq!(two.world.count_asked(HOME), 0);
}

/// As when the disk is full: the host goes on being owed what it has just taken.
#[test]
fn a_host_is_not_told_for_ever_what_cannot_be_written_down() {
    let mut two = two();
    two.ben_writes("first");
    settle(&two.away);
    assert_eq!(two.world.count_asked(HOME), 1);
    two.world.asked();
    let db = rusqlite::Connection::open(&two.away.server.path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE UPDATE OF told ON space_repo
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
    )
    .unwrap();
    for text in ["a", "b"] {
        two.ben_writes(text);
        for _ in 0..3 {
            settle(&two.away);
        }
        assert_eq!(owed(&two.away).len(), 1);
        // Once for each head, however often the store is looked at.
        assert_eq!(two.world.count_asked(HOME), 1);
        two.world.asked();
    }
    // It is said once more after a start, when it can be written.
    db.execute_batch("DROP TRIGGER full").unwrap();
    settle(&two.away);
    assert_eq!(two.world.count_asked(HOME), 0);
    two.away.restart();
    settle(&two.away);
    assert_eq!((two.world.count_asked(HOME), owed(&two.away).len()), (1, 0));
}

#[test]
fn going_to_sleep_in_the_middle_of_a_notice_ends_with_that_one() {
    let two = two();
    let path = two.away.server.path.clone();
    let slept = Arc::new(AtomicUsize::new(0));
    let own = slept.clone();
    two.world.does(HOME, move |_| {
        if own.fetch_add(1, Ordering::SeqCst) == 0 {
            // Meanwhile there is more to tell, and somebody says goodnight.
            std::thread::sleep(Duration::from_millis(300));
            let store = Store::open(&path).unwrap();
            let at = now() * 1_000_000;
            store.set_power(PowerState::WindingDown, None, at).unwrap();
        }
        says(200, "")
    });
    two.ben_writes("a");
    two.world.first_asked(HOME);
    two.write(&two.bea, "a");
    let began = Instant::now();
    rests(&two.away);
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(slept.load(Ordering::SeqCst), 1);
    // Whoever waits for something then is let go as well.
    let began = Instant::now();
    two.away
        .notifier()
        .poke_and_wait(1, Duration::from_secs(10));
    assert!(began.elapsed() < Duration::from_secs(5));
    let store = two.away.server.store();
    store
        .set_power(PowerState::Awake, None, now() * 1_000_000)
        .unwrap();
    until("the rest is not told", || owed(&two.away).is_empty());
}

#[test]
fn an_account_that_leaves_while_its_host_is_looked_up_is_not_spoken_for() {
    let two = two();
    let (path, ben) = (two.away.server.path.clone(), two.ben.did.clone());
    let document = two.ann.document().to_string();
    two.world.does(&two.ann.at(), move |_| {
        let store = Store::open(&path).unwrap();
        store.deactivate(&ben, now() * 1_000_000).unwrap();
        says(200, &document)
    });
    let rev = two.ben_writes("a");
    until("nobody is looked up", || {
        two.world.count_asked(&two.ann.at()) > 0
    });
    settle(&two.away);
    rests(&two.away);
    assert_eq!(two.world.count_asked(HOME), 0);
    // It is told if he comes back.
    let store = two.away.server.store();
    store.activate(&two.ben.did, now() * 1_000_000).unwrap();
    until("nobody hears of it", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), rev.clone())]
    });
}

#[test]
fn the_newest_revision_is_told_if_more_is_written_while_the_host_is_looked_up() {
    let two = two();
    let (path, document) = (two.away.server.path.clone(), two.ann.document().to_string());
    let account = two.away.server.account(&two.ben);
    let space = two.space.clone();
    let newest = Arc::new(std::sync::Mutex::new(String::new()));
    let own = newest.clone();
    two.world.does(&two.ann.at(), move |_| {
        let mut newest = own.lock().unwrap();
        if newest.is_empty() {
            let store = Store::open(&path).unwrap();
            let write = solarpds_store::space::SpaceWrite::Put {
                path: solarpds_syntax::RepoPath::new("com.example.note/two").unwrap(),
                record: b"\xa1e$typepcom.example.note",
            };
            let space = SpaceRef::new(&space).unwrap();
            let made = store.space_write(&account, space, &[write], now() * 1_000_000);
            *newest = made.unwrap().unwrap().rev.to_string();
        }
        says(200, &document)
    });
    two.ben_writes("a");
    until("nobody hears of it", || {
        !writers(&two.home, &two.space).is_empty()
    });
    settle(&two.away);
    let told = asked_at(&two.world, HOME);
    let revs: Vec<&str> = told
        .iter()
        .map(|asked| asked.json["repoRev"].as_str().unwrap())
        .collect();
    assert_eq!(revs, [newest.lock().unwrap().as_str()]);
}

#[test]
fn what_brings_a_thread_down_is_not_tried_again_and_holds_nothing_else_up() {
    let two = two();
    let bad = Person::new("bad", "bad.test");
    bad.publish(&two.world);
    let at = format!("https://bad.test/xrpc/{REPO_UPDATE}");
    two.world.does(&at, |_| panic!("on purpose"));
    let path = "com.example.note/a";
    let write = |text: &str| {
        two.away
            .server
            .write(&two.bea, &bad.space("a"), path, &note(text))
    };
    write("a");
    until("nobody is told", || two.world.count_asked(&at) == 1);
    settle(&two.away);
    let rev = two.ben_writes("a");
    until("nobody else hears anything", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), rev.clone())]
    });
    after(&two.away, 10 * HOUR_MS);
    assert_eq!(two.world.count_asked(&at), 1);
    rests(&two.away);
    // The next write is told all the same, and whoever waits for it is let
    // go.
    write("b");
    let began = Instant::now();
    let number = match &two.away.server.store().space_owed(10).unwrap()[..] {
        [Owed::Repo { repo, .. }] => *repo,
        other => panic!("{other:?}"),
    };
    let notifier = two.away.notifier();
    notifier.poke_and_wait(number, Duration::from_secs(10));
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(two.world.count_asked(&at), 2);
}

#[test]
fn a_store_that_takes_no_writes_does_not_have_anyone_told_twice() {
    let two = two();
    two.ben_writes("a");
    until("nobody hears of it", || {
        !writers(&two.home, &two.space).is_empty()
    });
    settle(&two.away);
    two.world.asked();
    // From here on nothing can be written down of what came of it.
    let db = rusqlite::Connection::open(&two.away.server.path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE UPDATE OF owed_since ON space_repo
         BEGIN SELECT RAISE(FAIL, 'the disk is full'); END",
    )
    .unwrap();
    two.write(&two.bea, "a");
    until("nobody is told", || two.world.count_asked(HOME) == 1);
    for _ in 0..5 {
        after(&two.away, HOUR_MS);
    }
    assert_eq!(two.world.count_asked(HOME), 1);
    rests(&two.away);
    // Nor is one that cannot be reached tried all the time.
    two.world.make("home.test", Ill::Down);
    db.execute("UPDATE space_repo SET told = NULL", []).unwrap();
    settle(&two.away);
    settle(&two.away);
    assert_eq!(two.world.count_asked(HOME), 2);
}

/// The thread is there, for as long as the other server is not, and sleeps.
#[test]
fn whoever_waits_for_a_server_that_is_down_does_nothing_meanwhile() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    two.ben_writes("a");
    until("nobody is told", || owed(&two.away) == [1]);
    settle(&two.away);
    let looks = || two.away.notifier().state().desk.looked();
    let before = looks();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((looks() - before, is_running(&two.away)), (0, true));
    assert_eq!(two.world.count_asked(HOME), 1);
}

/// It says so, and has another try in a minute, or when it is told that there
/// is something new.
#[test]
fn a_store_that_cannot_be_read_is_not_asked_over_and_over() {
    let two = two();
    let db = rusqlite::Connection::open(&two.away.server.path).unwrap();
    two.world.make("home.test", Ill::Down);
    let rev = two.ben_writes("a");
    until("nobody is told", || owed(&two.away) == [1]);
    db.execute_batch("ALTER TABLE space_repo RENAME TO lost")
        .unwrap();
    two.world.heal("home.test");
    settle(&two.away);
    after(&two.away, HOUR_MS);
    let said = || two.away.notifier().state().lines.clone();
    let before = said();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(said(), before);
    assert!(is_running(&two.away));
    assert_eq!(writers(&two.home, &two.space), []);
    db.execute_batch("ALTER TABLE lost RENAME TO space_repo")
        .unwrap();
    settle(&two.away);
    assert_eq!(writers(&two.home, &two.space), [(two.ben.did.clone(), rev)]);
    rests(&two.away);
}

#[test]
fn listeners_hear_of_each_step_in_order_and_can_see_that_they_missed_none() {
    let two = two();
    two.listen("secret");
    two.world.put(READER, "");
    let mut revs = Vec::new();
    for n in 0..10 {
        revs.push(two.ben_writes(&format!("{n}")));
        let ben = (two.ben.did.clone(), revs[n].clone());
        until("it is not taken", || {
            writers(&two.home, &two.space).contains(&ben)
        });
        if n == 4 {
            two.write(&two.bea, "in between");
            until("she is not taken", || {
                writers(&two.home, &two.space).len() == 2
            });
        }
    }
    let store = two.home.server.store();
    until("not all of it is told", || {
        // Those that wait have to for two seconds.
        two.home.memory.skip_ms(500);
        two.home.notifier().poke();
        let told = updates(&two.world.asked.lock().unwrap());
        told.iter().any(|update| update["repoRev"] == revs[9])
    });
    let asked = asked_at(&two.world, READER);
    for one in &asked {
        assert_eq!((one.by.as_str(), one.method), ("home.test", "POST"));
        assert_eq!(one.authorization, None);
        assert_eq!(one.json["space"], two.space);
        assert_eq!(one.json["token"], "secret");
        assert_eq!(one.json.as_object().unwrap().len(), 3);
    }
    let updates = updates(&asked);
    let mut at: Option<String> = None;
    for update in &updates {
        assert_eq!(update["$type"], "com.atproto.space.defs#repoWrite");
        let prev = update.get("prevSpaceRev").map(|p| p.as_str().unwrap());
        assert_eq!(prev, at.as_deref(), "{updates:?}");
        at = Some(update["spaceRev"].as_str().unwrap().into());
        let data = update["data"]["$bytes"].as_str().unwrap();
        let data = data.replace('+', "-").replace('/', "_");
        assert_eq!(from_base64url(&data).unwrap().len(), 32);
    }
    // They have heard of where everybody is, and of where the space is.
    let space = hosted(&two.home, &two.space);
    assert_eq!(at, space.rev.map(|rev| rev.to_string()));
    let last = |did: &str| -> Json {
        let of = |update: &&Json| update["repo"] == did;
        updates.iter().rfind(of).unwrap()["repoRev"].clone()
    };
    for (did, rev) in writers(&two.home, &two.space) {
        assert_eq!(last(&did), rev);
    }
    // One who is taken out is told of too.
    let ben = Did::new(&two.ben.did).unwrap();
    let step = store.space_writer_remove(&space, ben, now() * 1_000_000);
    let news = super::super::News::Removed {
        did: two.ben.did.clone(),
    };
    let step = step.unwrap().unwrap();
    two.home.notifier().changed(&two.space, news, step);
    after(&two.home, 2000);
    let told = asked_at(&two.world, READER);
    assert_eq!(told.len(), 1);
    assert_eq!(
        told[0].json["update"],
        json!({
            "$type": "com.atproto.space.defs#repoRemoved",
            "repo": two.ben.did,
            "spaceRev": step.rev.to_string(),
            "prevSpaceRev": at.unwrap(),
        })
    );
    rests(&two.home);
}

/// What waits for a listener is told only while they still listen: by then the
/// space may be gone, or whoever keeps it.
#[test]
fn a_listener_is_told_nothing_more_once_the_one_who_tells_them_has_left() {
    let two = two();
    two.listen("secret");
    let (path, ann) = (two.home.server.path.clone(), two.ann.did.clone());
    two.world.does(READER, move |_| {
        let store = Store::open(&path).unwrap();
        store.deactivate(&ann, now() * 1_000_000).unwrap();
        says(200, "")
    });
    // Three steps at once, so that two are left when she goes.
    let store = two.home.server.store();
    let steps: Vec<_> = (0..3)
        .map(|n| {
            let rev = Tid::from_parts((now() - 1000) * 1_000_000 + n, 0).unwrap();
            let who = format!("did:web:n{n}.test");
            let did = Did::new(&who).unwrap();
            let of = hosted(&two.home, &two.space);
            let step = store.space_wrote(&of, None, did, rev, &[7; 32], now() * 1_000_000);
            let news = super::super::News::Wrote {
                did: who.clone(),
                rev,
                data: [7; 32],
            };
            (news, step.unwrap().unwrap())
        })
        .collect();
    {
        // The thread looks once all of them are there.
        let notifier = two.home.notifier();
        let _app = hold(&notifier.0.app);
        for (news, step) in steps {
            notifier.changed(&two.space, news, step);
        }
    }
    settle(&two.home);
    rests(&two.home);
    let told = updates(&asked_at(&two.world, READER));
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["repo"], "did:web:n0.test");
}

#[test]
fn a_space_nobody_listens_to_is_told_of_to_nobody_and_keeps_no_thread() {
    let two = two();
    for n in 0..20 {
        two.hears_of("did:web:far.test", n);
    }
    rests(&two.home);
    assert_eq!(two.world.asked().len(), 0);
    assert_eq!(two.home.notifier().state().desk.next_ms(), None);
}

#[test]
fn a_listener_that_does_not_answer_is_told_again_once_it_does_or_registers_again() {
    let two = two();
    two.listen("secret");
    two.world.make("reader.test", Ill::Down);
    two.hears_of("did:web:far.test", 1);
    settle(&two.home);
    assert_eq!(asked_at(&two.world, READER).len(), 1);
    // It is not there for the next step either.
    two.home.memory.skip_ms(5000);
    two.hears_of("did:web:far.test", 2);
    settle(&two.home);
    assert_eq!(asked_at(&two.world, READER).len(), 1);
    two.world.heal("reader.test");
    two.world.put(READER, "");
    two.home.memory.skip_ms(5000);
    two.hears_of("did:web:far.test", 3);
    settle(&two.home);
    after(&two.home, MINUTE_MS);
    assert_eq!(two.world.asked().len(), 0, "it is left alone for a while");
    rests(&two.home);
    two.home.memory.skip_ms(MINUTE_MS);
    let rev = two.hears_of("did:web:far.test", 4);
    settle(&two.home);
    let told = updates(&asked_at(&two.world, READER));
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["repoRev"], rev.to_string());
    // It is told what the space was at before, and so that it has missed
    // something.
    assert!(told[0]["prevSpaceRev"].is_string());
    // One that says that it cannot hear just now and asks again is told
    // again.
    two.world.make("reader.test", Ill::Says(503, None));
    for n in [5, 6] {
        two.home.memory.skip_ms(3000);
        two.hears_of("did:web:far.test", n);
        settle(&two.home);
    }
    two.world.heal("reader.test");
    assert_eq!(asked_at(&two.world, READER).len(), 2);
    let db = rusqlite::Connection::open(&two.home.server.path).unwrap();
    db.execute("UPDATE space_listener SET expires = expires + 1", [])
        .unwrap();
    two.home.memory.skip_ms(2000);
    two.hears_of("did:web:far.test", 7);
    settle(&two.home);
    assert_eq!(asked_at(&two.world, READER).len(), 1);
}

#[test]
fn whoever_let_a_registration_lapse_is_told_so_once_and_then_nothing() {
    let two = two();
    two.listen("secret");
    two.world.put(READER, "");
    let db = rusqlite::Connection::open(&two.home.server.path).unwrap();
    let past = i64::try_from((now() - 5) * 1_000_000).unwrap();
    db.execute("UPDATE space_listener SET expires = ?1", [past])
        .unwrap();
    // It is known by the next step that they would have heard of. They are not
    // there at first.
    two.world.make("reader.test", Ill::Says(503, None));
    two.hears_of("did:web:far.test", 1);
    settle(&two.home);
    assert_eq!(asked_at(&two.world, READER).len(), 1);
    assert_eq!(owed(&two.home), [1]);
    two.world.heal("reader.test");
    after(&two.home, MINUTE_MS);
    let told = asked_at(&two.world, READER);
    assert_eq!(told.len(), 1, "{told:?}");
    let space = hosted(&two.home, &two.space);
    assert_eq!(
        told[0].json,
        json!({
            "space": two.space,
            "token": "secret",
            "update": {
                "$type": "com.atproto.space.notifySpaceUpdate#registrationExpired",
                "spaceRev": space.rev.unwrap().to_string(),
            },
        })
    );
    assert_eq!(told[0].authorization, None);
    two.home.memory.skip_ms(2000);
    two.hears_of("did:web:far.test", 2);
    after(&two.home, HOUR_MS);
    assert_eq!(two.world.asked().len(), 0);
    rests(&two.home);
}

#[test]
fn everyone_who_ever_listened_is_told_that_a_space_is_gone() {
    let two = two();
    for host in ["one", "two"] {
        two.listen_at(&format!("https://{host}.test"), host);
        let at = format!("https://{host}.test/xrpc/com.atproto.space.notifySpaceUpdate");
        two.world.put(&at, "");
    }
    let db = rusqlite::Connection::open(&two.home.server.path).unwrap();
    db.execute(
        "UPDATE space_listener SET expires = 5 WHERE token = 'one'",
        [],
    )
    .unwrap();
    // The second knows no such notice at first.
    let at = "https://two.test/xrpc/com.atproto.space.notifySpaceUpdate";
    two.world.say(at, 501, None, "");
    let store = two.home.server.store();
    store
        .space_delete(&hosted(&two.home, &two.space), now() * 1_000_000)
        .unwrap();
    settle(&two.home);
    let mut told: Vec<Json> = two.world.asked().into_iter().map(|a| a.json).collect();
    told.sort_by_key(|told| told["token"].to_string());
    let want = |token: &str| {
        json!({
            "space": two.space,
            "token": token,
            "update": {"$type": "com.atproto.space.notifySpaceUpdate#spaceDeleted"},
        })
    };
    assert_eq!(told, [want("one"), want("two")]);
    assert_eq!(owed(&two.home), [1]);
    two.world.put(at, "");
    after(&two.home, 2 * MINUTE_MS);
    assert_eq!(two.world.asked().len(), 1);
    assert!(owed(&two.home).is_empty());
    rests(&two.home);
}

/// A server that has a space of Ann's which an app manages, and Ben on it
/// too.
pub(in crate::space) fn managed() -> (Arc<World>, Here, Person, Person, String) {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "home.test");
    let home = start(&world, "home.test", &[&ann, &ben]);
    let space = ann.space("managed");
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    home.server.keep_space(&ann, &space, &policy, &[]);
    let document = json!({
        "id": "did:web:manager.test",
        "service": [{
            "id": "#access",
            "type": "SpaceManager",
            "serviceEndpoint": "https://manager.test",
        }],
    });
    world.put(
        "https://manager.test/.well-known/did.json",
        document.to_string(),
    );
    (world, home, ann, ben, space)
}

/// Where the app is asked.
pub(in crate::space) const CHECK: &str =
    "https://manager.test/xrpc/com.atproto.managedspace.checkAccess";

#[test]
fn an_app_is_asked_about_someone_here_who_wrote_in_a_space_here() {
    let (world, home, _, ben, space) = managed();
    let path = "com.example.note/a";
    world.say(CHECK, 503, None, "");
    let rev = home.server.write(&ben, &space, path, &note("a"));
    until("the app is not asked", || world.count_asked(CHECK) == 1);
    settle(&home);
    // Nothing has been said against him.
    assert_eq!((writers(&home, &space), owed(&home)), (vec![], vec![1]));
    world.put(CHECK, json!({"read": true, "write": true}).to_string());
    after(&home, MINUTE_MS);
    assert_eq!(writers(&home, &space), [(ben.did.clone(), rev)]);
    assert!(owed(&home).is_empty());
    // No server was told anything, this one least of all.
    let asked = world.asked();
    assert!(asked.iter().all(|asked| !asked.at.contains("notify")));
    // A no is one, and is not asked for twice.
    world.put(CHECK, json!({"read": true, "write": false}).to_string());
    home.server.write(&ben, &space, path, &note("b"));
    until("the app is not asked", || world.count_asked(CHECK) == 1);
    after(&home, HOUR_MS);
    assert_eq!((world.count_asked(CHECK), owed(&home)), (1, vec![]));
    // An answer that is none is asked for again.
    world.put(CHECK, "what?");
    home.server.write(&ben, &space, path, &note("c"));
    until("the app is not asked", || world.count_asked(CHECK) == 2);
    settle(&home);
    assert_eq!(owed(&home), [1]);
}

#[test]
fn a_policy_that_changes_while_the_app_is_asked_is_what_counts() {
    let (world, home, _, ben, space) = managed();
    let path = home.server.path.clone();
    let uri = space.clone();
    world.does(CHECK, move |_| {
        // The space is Ann's alone by the time the app says yes.
        let store = Store::open(&path).unwrap();
        let space = SpaceRef::new(&uri).unwrap();
        let hosted = store.hosted_space(space).unwrap().unwrap();
        store
            .space_update(&hosted, &Policy::Personal, now() * 1_000_000)
            .unwrap();
        says(200, json!({"read": true, "write": true}))
    });
    home.server
        .write(&ben, &space, "com.example.note/a", &note("a"));
    until("the app is not asked", || world.count_asked(CHECK) == 1);
    settle(&home);
    assert_eq!((writers(&home, &space), owed(&home)), (vec![], vec![]));
}

/// Another program begins to write while the app is asked. What the app said is
/// written down after that, and nobody who reads waits with it.
#[test]
fn what_an_app_said_waits_for_another_program_and_nobody_waits_with_it() {
    let (world, home, _, ben, space) = managed();
    let other = rusqlite::Connection::open(&home.server.path).unwrap();
    let other = Arc::new(Mutex::new(other));
    let begins = other.clone();
    world.does(CHECK, move |_| {
        hold(&begins).execute_batch("BEGIN IMMEDIATE").unwrap();
        says(200, json!({"read": true, "write": true}))
    });
    let path = "com.example.note/a";
    let rev = home.server.write(&ben, &space, path, &note("a"));
    until("the app is not asked", || world.count_asked(CHECK) == 1);
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(3) {
        let asked = Instant::now();
        assert_eq!(owed(&home), [0]);
        assert!(asked.elapsed() < Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(50));
    }
    hold(&other).execute_batch("ROLLBACK").unwrap();
    until("what the app said is lost", || {
        writers(&home, &space) == [(ben.did.clone(), rev.clone())]
    });
    settle(&home);
    assert!(owed(&home).is_empty());
}

/// Ann has an account here that is not active, with her space, as when she is
/// on her way in. Until she is, word of it is for the server that her document
/// names, whatever that makes of it.
#[test]
fn word_of_a_space_is_for_this_server_once_its_authority_is_active_and_not_before() {
    let old = format!("https://old.test/xrpc/{REPO_UPDATE}");
    // Her server knows no such notice, or is down, or her document names this
    // one already.
    for (n, there) in [Some(501), Some(530), None].into_iter().enumerate() {
        let world = World::new();
        let ann = Person::new("ann", "home.test");
        let ben = Person::new("ben", "home.test");
        let home = start(&world, "home.test", &[&ann, &ben]);
        let space = ann.space("a");
        home.server
            .keep_space(&ann, &space, &by_members(true, true), &[]);
        if there.is_some() {
            let mut away = Person::new("ann", "home.test");
            away.host = "old.test".into();
            away.publish(&world);
        }
        let store = home.server.store();
        store.deactivate(&ann.did, now() * 1_000_000).unwrap();
        settle(&home);
        world.does(&old, move |_| says(there.unwrap_or(500), ""));
        let path = "com.example.note/a";
        let rev = home.server.write(&ben, &space, path, &note("a"));
        settle(&home);
        let told = usize::from(there.is_some());
        assert_eq!(world.count_asked(&old), told, "{n}");
        assert_eq!(owed(&home).len(), 1, "{n}");
        assert_eq!(writers(&home, &space), [], "{n}");
        store.activate(&ann.did, now() * 1_000_000).unwrap();
        until("he is not known", || {
            writers(&home, &space) == [(ben.did.clone(), rev.clone())]
        });
        settle(&home);
        assert!(owed(&home).is_empty(), "{n}");
        assert_eq!(world.count_asked(&old), told, "{n}");
        rests(&home);
    }
}

/// Where Ben's server is asked where his repo is.
pub(in crate::space) const LATEST: &str =
    "https://away.test/xrpc/com.atproto.space.getLatestCommit";

/// Has Ben's server say that his repo in a space is at this revision.
pub(in crate::space) fn is_at(two: &Two, rev: Tid) {
    let commit = json!({"commit": {
        "ver": 1,
        "space": two.space,
        "repo": two.ben.did,
        "rev": rev.to_string(),
        "data": {"$bytes": base64url(&[9; 32]).replace('-', "+").replace('_', "/")},
    }});
    two.world.put(LATEST, commit.to_string());
}

#[test]
fn after_a_sleep_writers_elsewhere_are_asked_what_was_missed() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    settle(&two.home);
    let newer = Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap();
    is_at(&two, newer);
    assert_eq!(two.world.count_asked(LATEST), 0, "it has not slept");
    two.home.restart();
    let is_known = |rev: Tid| writers(&two.home, &two.space)[0].1 == rev.to_string();
    until("what was missed is not found", || is_known(newer));
    let asked = asked_at(&two.world, LATEST);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (asked[0].by.as_str(), asked[0].method),
        ("home.test", "GET")
    );
    settle(&two.home);
    rests(&two.home);
    // A nap within the hour asks nobody until that is over. The next one after
    // it does.
    let store = two.home.server.store();
    let nap = |two: &Two| {
        let at = now() * 1_000_000;
        store.set_power(PowerState::Asleep, None, at).unwrap();
        settle(&two.home);
        rests(&two.home);
        store.set_power(PowerState::Awake, None, at).unwrap();
        settle(&two.home);
    };
    nap(&two);
    assert_eq!(two.world.count_asked(LATEST), 0);
    let left = two.home.notifier().state().desk.next_ms().unwrap() - two.home.memory.now_ms();
    assert!((59 * MINUTE_MS..=HOUR_MS).contains(&left), "{left}");
    two.home.set_clock(now() + 2 * 3600);
    nap(&two);
    assert_eq!(two.world.count_asked(LATEST), 1);
    // And without one nobody is asked, however long it is.
    two.home.set_clock(now() + 20 * 3600);
    after(&two.home, 18 * HOUR_MS);
    assert_eq!(two.world.count_asked(LATEST), 1);
}

/// In a space that anybody may write in, anybody can have written under as many
/// DIDs as they like, with a server for each that never was there.
#[test]
fn whoever_is_on_a_list_is_asked_before_all_those_who_are_on_none() {
    let mut two = two();
    let club = two.ann.space("club");
    // Cat may write there too, and has not yet, as far as is known.
    let cat = Person::new("cat", "cats.test");
    cat.publish(&two.world);
    let members = [(&two.ben, true, true), (&cat, true, true)];
    let policy = by_members(false, false);
    two.home
        .server
        .keep_space(&two.ann, &club, &policy, &members);
    let store = two.home.server.store();
    let at = now() * 1_000_000;
    let wrote = |space: &str, who: &str| {
        let (who, rev) = (Did::new(who).unwrap(), Tid::from_parts(at, 0).unwrap());
        let done = store.space_wrote(&hosted(&two.home, space), None, who, rev, &[7; 32], at);
        done.unwrap();
    };
    // The space they wrote in comes before the other in the store.
    for n in 0..20 {
        wrote(&two.space, &format!("did:web:stranger{n}.test"));
    }
    wrote(&club, &two.ben.did);
    settle(&two.home);
    two.world.asked();
    two.home.restart();
    let last = "https://stranger9.test";
    until("they are not asked", || two.world.count_asked(last) > 0);
    let asked = two.world.asked();
    let place = |of: &str| asked.iter().position(|asked| asked.at.starts_with(of));
    let stranger = place("https://stranger").unwrap();
    assert!(place(LATEST).unwrap() < stranger);
    assert!(place("https://cats.test").unwrap() < stranger);
}

#[test]
fn what_came_of_a_job_is_said_even_if_no_thread_can_be_had() {
    // The same work done by the one who hands it out.
    let two = two();
    two.away.notifier().state().desk.begin_look(3);
    let rev = two.ben_writes("a");
    let owed = two.away.server.store().space_owed(1).unwrap().remove(0);
    until("nobody hears of it", || {
        writers(&two.home, &two.space) == [(two.ben.did.clone(), rev.clone())]
    });
    rests(&two.away);
    let app = Arc::new(std::sync::Mutex::new(
        crate::respond::App::new(
            two.away.server.store(),
            crate::respond::Config {
                hostname: "away.test".into(),
            },
        )
        .unwrap(),
    ));
    let notifier = Notifier::new(app.clone(), two.away.memory.clone());
    let office = Office::new(&app, &two.away.memory, &notifier);
    notifier.state().desk.begin_look(1);
    notifier.state().desk.offer(owed, 0);
    let job = notifier.state().desk.next().unwrap();
    work(office, job);
    assert_eq!(notifier.state().desk.going(), 0);
    assert_eq!(
        one(office, job),
        End::Nothing,
        "there is no such job any more"
    );
}
