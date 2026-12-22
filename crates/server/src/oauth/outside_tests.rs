//! What is asked of other servers, with nothing in the way: a stand-in for
//! the network, and the time given and not waited for. The same over
//! connections, from an app that asks to one that is refused, is in
//! `tests/oauth_clients.rs` and `tests/oauth_sets.rs`.

use super::*;
use crate::oauth::clients::{self, SURE_MS};
use crate::oauth::sets::{self, NotGranted};
use crate::oauth::{Fault, Memory};
use serde_json::{Value, json};
use solarpds_fetch::{Answer, Error};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::time::Duration;

#[path = "../../tests/oauth_support/publisher.rs"]
mod publisher;
use publisher::{COLLECTION, Publisher, repo, stored};

/// One thing that was asked for: where, what, and until when.
type Asked = (String, Option<Wanted>, Instant);

/// What there is by each address or name.
type There = HashMap<String, Result<Vec<u8>, Trouble>>;

/// The rest of the internet.
#[derive(Default, Clone)]
struct World {
    /// The answers.
    there: Arc<Mutex<There>>,
    /// What was asked for, in order.
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl World {
    /// Puts something at an address.
    fn put(&self, at: &str, body: impl Into<Vec<u8>>) {
        hold(&self.there).insert(at.into(), Ok(body.into()));
    }

    /// Makes an address fail.
    fn fail(&self, at: &str, why: Trouble) {
        hold(&self.there).insert(at.into(), Err(why));
    }

    /// How much was asked for since this was last called.
    fn asked(&self) -> usize {
        std::mem::take(&mut *hold(&self.asked)).len()
    }

    /// The answer to one question.
    fn answer(&self, at: &str, wanted: Option<Wanted>, until: Instant) -> Result<Vec<u8>, Trouble> {
        hold(&self.asked).push((at.into(), wanted, until));
        let there = hold(&self.there).get(at).cloned();
        there.unwrap_or_else(|| Err(Trouble::Unreachable(format!("nothing at {at}"))))
    }

    /// The memory of a server that has this for its network.
    fn memory(&self) -> Memory {
        let mut memory = Memory::new("pds.test", &[1; 32], &[2; 32]);
        memory.outside = Box::new(self.clone());
        memory
    }
}

impl Outside for World {
    fn get(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        self.answer(url, Some(wanted), until)
    }

    fn texts(&self, name: &str, until: Instant) -> Result<Vec<String>, Trouble> {
        let all = String::from_utf8(self.answer(name, None, until)?).unwrap();
        Ok(all.lines().map(str::to_owned).collect())
    }
}

/// Network number `n`.
fn network(n: u8) -> Option<IpAddr> {
    Some(Ipv4Addr::new(198, 18, n, 0).into())
}

/// Someone from network `n` who asks about an app nobody here uses.
fn stranger(n: u8) -> Asker {
    Asker {
        from: network(n),
        known: false,
    }
}

/// Someone from network `n` who asks about an app in use here.
fn known(n: u8) -> Asker {
    Asker {
        known: true,
        ..stranger(n)
    }
}

/// An errand of a stranger's, begun at this time by the memory's clock.
fn errand(memory: &Memory, n: u8, began_ms: u64) -> Errand<'_> {
    let mut errand = Errand::new(memory, network(n), &|| false);
    errand.began_ms = began_ms;
    errand
}

/// How many turns are taken, and how many wait for one.
fn state(turns: &Turns) -> (usize, usize) {
    let state = hold(&turns.state);
    (state.running.len(), state.waiting)
}

/// Holds a test up until this many wait for a turn.
fn until_waiting(turns: &Turns, how_many: usize) {
    let began = Instant::now();
    while state(turns).1 < how_many {
        assert!(began.elapsed() < PATIENCE, "they do not wait");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether there would be a turn for `asker` at this moment.
fn room(turns: &Turns, asker: Asker) -> bool {
    hold(&turns.state).has_room(asker)
}

#[test]
fn three_strangers_have_turns_at_once_and_one_more_is_kept_for_apps_in_use() {
    let turns = Turns::new();
    let first = turns.take(stranger(1), 0).ok().unwrap();
    let _second = turns.take(stranger(2), 0).ok().unwrap();
    let third = turns.take(stranger(3), 0).ok().unwrap();
    assert!(!room(&turns, stranger(4)));
    assert!(room(&turns, known(4)));
    let fourth = turns.take(known(4), 0).ok().unwrap();
    assert!(!room(&turns, known(5)));
    // An app in use may have one of anybody's turns too. A stranger then has
    // two there are left, and never the fourth.
    drop(first);
    assert!(room(&turns, stranger(4)) && room(&turns, known(5)));
    let _fifth = turns.take(known(5), 0).ok().unwrap();
    assert!(!room(&turns, stranger(4)));
    drop(fourth);
    drop(third);
    assert!(room(&turns, stranger(4)));
    assert_eq!(state(&turns), (2, 0));
}

#[test]
fn a_network_has_one_turn_at_a_time_and_one_more_for_an_app_in_use() {
    let turns = Turns::new();
    let _one = turns.take(stranger(1), 0).ok().unwrap();
    assert!(!room(&turns, stranger(1)));
    assert!(room(&turns, stranger(2)));
    // Who gives the id of an app in use gets that one, and not every turn.
    let _two = turns.take(known(1), 0).ok().unwrap();
    assert!(!room(&turns, known(1)));
    assert!(room(&turns, known(2)));
    // Those whose network cannot be told are one network.
    let nobody = Asker {
        from: None,
        known: false,
    };
    let _three = turns.take(nobody, 0).ok().unwrap();
    assert!(!room(&turns, nobody));
}

#[test]
fn a_turn_is_given_back_however_it_ends() {
    let world = World::default();
    let memory = world.memory();
    let free = || state(&memory.turns) == (0, 0);
    // Nothing is taken until something is asked for.
    let mut errand_ = errand(&memory, 1, 0);
    assert!(free());
    // What was asked for could not be had: the turn is still this one's.
    let nothing = errand_.get("https://a.example.com/", Wanted::Document);
    assert!(nothing.is_err());
    assert_eq!(state(&memory.turns), (1, 0));
    drop(errand_);
    assert!(free());
    // The thread ends in a panic, the turn in hand.
    let ended = std::thread::scope(|scope| {
        let thread = scope.spawn(|| {
            let mut errand = errand(&memory, 1, 0);
            errand.begin().unwrap();
            assert_eq!(state(&memory.turns), (1, 0));
            panic!("as a defect would");
        });
        thread.join()
    });
    assert!(ended.is_err());
    assert!(free());
    // Refused, there is none to give back.
    for _ in 0..40 {
        let _ = errand(&memory, 1, 0).begin();
    }
    assert!(free());
    assert_eq!(world.asked(), 1);
}

#[test]
fn eight_wait_for_a_turn_and_none_for_longer_than_five_seconds() {
    let turns = Turns::new();
    let held = [1, 2, 3].map(|n| turns.take(stranger(n), 0).ok().unwrap());
    let began = Instant::now();
    std::thread::scope(|scope| {
        let waiting: Vec<_> = (0..8)
            .map(|n| {
                let turns = &turns;
                scope.spawn(move || {
                    let refused = turns.take(stranger(10 + n), 0).err();
                    (refused, began.elapsed())
                })
            })
            .collect();
        until_waiting(&turns, WAITING);
        // One more is told at once, and an app in use has no need to wait.
        assert_eq!(turns.take(stranger(9), 0).err(), Some(NoTurn::Busy));
        assert!(turns.take(known(9), 0).is_ok());
        assert!(began.elapsed() < PATIENCE);
        for waited in waiting {
            let (refused, after) = waited.join().unwrap();
            assert_eq!(refused, Some(NoTurn::Busy));
            assert!(after >= PATIENCE, "{after:?}");
        }
    });
    assert_eq!(state(&turns), (3, 0));
    drop(held);
    assert_eq!(state(&turns), (0, 0));
}

#[test]
fn who_waits_is_let_in_when_there_is_room_and_has_the_whole_of_a_turn() {
    let turns = Turns::new();
    let before = Instant::now();
    let held = turns.take(stranger(1), 0).ok().unwrap();
    // With nobody in the way the turn's time runs from when it was asked
    // for.
    assert!(held.until >= before + WHOLE_TURN);
    assert!(held.until <= Instant::now() + WHOLE_TURN);
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| {
            let turn = turns.take(stranger(1), 0).ok().unwrap();
            turn.until
        });
        until_waiting(&turns, 1);
        std::thread::sleep(Duration::from_millis(50));
        let given_back = Instant::now();
        drop(held);
        // And with somebody, from when they were done.
        assert!(waits.join().unwrap() >= given_back + WHOLE_TURN);
    });
    assert_eq!(state(&turns), (0, 0));
}

#[test]
fn a_network_has_thirty_turns_in_five_minutes() {
    let turns = Turns::new();
    let ask = |asker: Asker, now_ms: u64| turns.take(asker, now_ms).err();
    let began = 7_000;
    for n in 0..u64::from(SHARE) {
        assert_eq!(ask(stranger(1), began + n), None);
    }
    let refused = Some(NoTurn::TooOften);
    assert_eq!(ask(stranger(1), began + 100), refused);
    // Others are not held to it, nor is an app in use.
    assert_eq!(ask(stranger(2), began + 100), None);
    for n in 0..100 {
        assert_eq!(ask(known(1), began + n), None);
    }
    // It lasts for five minutes from the first, though more was asked for.
    assert_eq!(ask(stranger(1), began + WINDOW_MS - 1), refused);
    assert_eq!(ask(stranger(1), began + WINDOW_MS), None);
    for _ in 1..SHARE {
        assert_eq!(ask(stranger(1), began + WINDOW_MS + 1), None);
    }
    assert_eq!(ask(stranger(1), began + WINDOW_MS + 2), refused);
}

#[test]
fn a_crowd_of_networks_is_counted_in_a_list_that_does_not_grow() {
    let mut asking = Asking::default();
    let network = |n: u32| Some(IpAddr::from(Ipv4Addr::from_bits(n << 8)));
    for n in 0..5_000 {
        assert!(asking.count(network(n), u64::from(n)));
        assert!(asking.counts.len() <= NETWORKS);
    }
    // The newest are the ones still counted.
    let last = asking.counts.iter().map(|(_, began, _)| *began).min();
    assert_eq!(last, Some(5_000 - NETWORKS as u64));
}

#[test]
fn an_errand_has_one_turn_and_everything_in_it_the_same_end() {
    let world = World::default();
    let memory = world.memory();
    let times = std::cell::Cell::new(0);
    let known = || {
        times.set(times.get() + 1);
        true
    };
    let mut errand = Errand::new(&memory, None, &known);
    assert!(!errand.known());
    assert_eq!(times.get(), 0);
    let began = Instant::now();
    let _ = errand.get("https://a.example.com/", Wanted::Document);
    let _ = errand.texts("_lexicon.example.com");
    let _ = errand.get("https://b.example.com/", Wanted::Record);
    assert!(errand.known());
    assert_eq!(times.get(), 1);
    assert_eq!(state(&memory.turns), (1, 0));
    let asked = std::mem::take(&mut *hold(&world.asked));
    assert_eq!(asked.len(), 3);
    for (at, _, until) in &asked {
        assert_eq!(*until, asked[0].2, "{at}");
        assert!(*until >= began + WHOLE_TURN);
        assert!(*until <= Instant::now() + WHOLE_TURN);
    }
}

/// An answer with this type and body.
fn answered(status: u16, kind: Option<&str>, length: usize) -> Answer {
    let kind = kind.map(|kind| ("content-type".to_owned(), kind.to_owned()));
    Answer {
        status,
        headers: kind.into_iter().collect(),
        body: vec![b'x'; length],
    }
}

#[test]
fn an_answer_is_taken_only_if_it_is_what_was_wanted() {
    let json = Some("application/json");
    for (wanted, most) in [
        (Wanted::Document, 32 * 1024),
        (Wanted::Keys, 32 * 1024),
        (Wanted::Identity, 64 * 1024),
        (Wanted::Record, 256 * 1024),
    ] {
        assert!(body(answered(200, json, most), wanted).is_ok());
        assert_eq!(
            body(answered(200, json, most + 1), wanted),
            Err(Trouble::Unfit("it is too large"))
        );
        for status in [204, 301, 302, 304, 401, 404, 500] {
            assert_eq!(
                body(answered(status, json, 2), wanted),
                Err(Trouble::Status(status))
            );
        }
        // Only an app's document has to say what it is.
        for kind in [
            None,
            Some("text/html"),
            Some("text/plain; charset=utf-8"),
            Some("application/jsonp"),
            Some("application/ld+json"),
            Some("application/octet-stream; application/json"),
        ] {
            let taken = body(answered(200, kind, 2), wanted).is_ok();
            assert_eq!(taken, wanted != Wanted::Document, "{kind:?}");
        }
    }
    for kind in ["Application/JSON", "application/json ; charset=UTF-8"] {
        assert!(body(answered(200, Some(kind), 2), Wanted::Document).is_ok());
    }
    // Some hosts compress what they send whether they were asked to or not,
    // and "it is not JSON" would tell whoever runs one nothing.
    for (coding, taken) in [("identity", true), ("gzip", false), ("BR", false)] {
        let mut answer = answered(200, json, 2);
        let coding = ("content-encoding".to_owned(), coding.to_owned());
        answer.headers.push(coding);
        assert_eq!(body(answer, Wanted::Document).is_ok(), taken);
    }
}

#[test]
fn a_stranger_is_not_told_what_a_name_stands_for_on_this_network() {
    let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    let mut told = Vec::new();
    for error in [
        Error::NotPublic("the name gives an address that is not"),
        Error::Connect(std::io::Error::other("no such name")),
        Error::Connect(refused),
        Error::Io(std::io::Error::other("no TLS there")),
        Error::Answer("not HTTP"),
    ] {
        let world = World::default();
        let id = "https://nas.home.example.org/client.json";
        world.fail(id, trouble(&error));
        let memory = world.memory();
        let fault = clients::find(&mut errand(&memory, 1, 0), id, u64::MAX).unwrap_err();
        assert_eq!((fault.status, fault.code), (400, "invalid_client_metadata"));
        told.push(fault.description);
    }
    told.dedup();
    assert_eq!(
        told,
        ["the client's metadata document could not be reached"]
    );

    // The log is told, in one line, whatever the other server put in it.
    let long = format!("a\n\x1b[2Jb{}", "c".repeat(5_000));
    let Trouble::Unreachable(why) = trouble(&Error::Io(std::io::Error::other(long))) else {
        panic!("something else");
    };
    assert!(why.contains("a\\n\\u{1b}[2Jbccc"), "{why}");
    assert!(why.len() < 400);
}

/// A small cache: of `most` things and a kilobyte.
fn cache(most: usize) -> Cache<u32, &'static str> {
    Cache::new(most, 1024, 600_000)
}

/// What a cache has by this name.
fn has(
    cache: &mut Cache<u32, &'static str>,
    key: &str,
    now_ms: u64,
) -> Option<Result<(u32, u64), &'static str>> {
    let kept = cache.find(key, u64::MAX, now_ms)?;
    Some(kept.map(|kept| (*kept.value, kept.age_ms)))
}

#[test]
fn a_copy_is_good_for_its_time_and_a_failure_for_a_minute() {
    let mut cache = cache(4);
    cache.keep("a", Ok(Arc::new(1)), (0, false), 5_000);
    cache.keep("b", Err("no"), (0, false), 5_000);
    assert_eq!(has(&mut cache, "a", 5_000), Some(Ok((1, 0))));
    assert_eq!(has(&mut cache, "b", 64_999), Some(Err("no")));
    assert_eq!(has(&mut cache, "b", 65_000), None);
    assert_eq!(has(&mut cache, "a", 604_999), Some(Ok((1, 599_999))));
    assert_eq!(has(&mut cache, "a", 605_000), None);
    assert!(cache.entries.is_empty());
    // One that has to be newer than it is is as good as none.
    cache.keep("a", Ok(Arc::new(1)), (0, false), 0);
    assert!(cache.find("a", 60_000, 60_000).is_some());
    assert!(cache.find("a", 60_000, 60_001).is_none());
    // Names are what they are, letter for letter.
    assert_eq!(has(&mut cache, "A", 0), None);
}

#[test]
fn a_failure_does_not_put_out_a_copy_that_is_still_good() {
    let mut cache = cache(4);
    cache.keep("a", Ok(Arc::new(1)), (0, false), 0);
    cache.keep("a", Err("down"), (0, false), 100_000);
    // Whoever can do with the old one still has it.
    assert_eq!(has(&mut cache, "a", 100_001), Some(Ok((1, 100_001))));
    // Whoever cannot is told, for a minute, without its being asked for.
    let newer = |cache: &mut Cache<_, _>, now_ms| {
        let kept = cache.find("a", SURE_MS, now_ms)?;
        Some(kept.map(|kept: Kept<u32>| *kept.value))
    };
    assert_eq!(newer(&mut cache, 159_999), Some(Err("down")));
    assert_eq!(newer(&mut cache, 160_000), None);
    assert_eq!(has(&mut cache, "a", 160_000), Some(Ok((1, 160_000))));
    // The copy does not outlast its time for that, and a new one is good at
    // once.
    cache.keep("a", Err("down"), (0, false), 590_000);
    assert_eq!(has(&mut cache, "a", 600_000), Some(Err("down")));
    cache.keep("a", Ok(Arc::new(2)), (0, false), 600_001);
    assert_eq!(newer(&mut cache, 600_002), Some(Ok(2)));
    assert_eq!(cache.entries.len(), 1);
    // Nor for what the reason takes, where what is in use has all the rest.
    cache.keep("mine", Ok(Arc::new(0)), (1024 - 129 - 132, true), 600_003);
    cache.keep("a", Err("down"), (1, false), 600_004);
    assert_eq!(has(&mut cache, "a", 600_005), Some(Ok((2, 4))));
    assert_eq!(cache.entries.len(), 2);
}

#[test]
fn what_is_unused_for_longest_makes_room_for_what_is_new() {
    let mut cache = cache(3);
    for (n, name) in ["a", "b", "c"].into_iter().enumerate() {
        cache.keep(name, Ok(Arc::new(0)), (0, false), n as u64);
    }
    assert!(has(&mut cache, "a", 10).is_some());
    cache.keep("d", Ok(Arc::new(0)), (0, false), 11);
    let mut names = ["a", "b", "c", "d"].map(|name| has(&mut cache, name, 12).is_some());
    assert_eq!(names, [true, false, true, true]);
    // The bytes are counted as the number is, a failure's with the others.
    let half = 1024 - 3 * 129;
    cache.keep("e", Err("no"), (half, false), 13);
    names = ["a", "c", "d", "e"].map(|name| has(&mut cache, name, 14).is_some());
    assert_eq!(names, [false, true, true, true]);
    cache.keep("f", Ok(Arc::new(0)), (1024 - 129, false), 15);
    assert_eq!(cache.entries.len(), 1);
    // One that would not fit in all of it is not kept, and drives out none.
    cache.keep("g", Ok(Arc::new(0)), (1024 - 128, false), 16);
    assert!(has(&mut cache, "f", 17).is_some());
    // The same one again takes its own place.
    for n in 18..30 {
        cache.keep("f", Ok(Arc::new(0)), (800, false), n);
        cache.keep("f", Err("no"), (800, false), n);
    }
    assert_eq!(cache.entries.len(), 1);
}

#[test]
fn a_stranger_cannot_push_out_the_document_of_an_app_in_use() {
    let mut cache = cache(3);
    cache.keep("mine", Ok(Arc::new(0)), (200, true), 0);
    for n in 1..50 {
        cache.keep(&n.to_string(), Ok(Arc::new(0)), (0, false), n);
        // And as large as there is room for.
        cache.keep("large", Ok(Arc::new(0)), (1024 - 133, false), n);
    }
    assert!(has(&mut cache, "mine", 50).is_some());
    // Nor when the apps in use are all there is room for.
    cache.keep("mine too", Ok(Arc::new(0)), (0, true), 51);
    cache.keep("and mine", Ok(Arc::new(0)), (0, true), 52);
    cache.keep("not mine", Ok(Arc::new(0)), (0, false), 53);
    assert!(has(&mut cache, "not mine", 54).is_none());
    assert_eq!(cache.entries.len(), 3);
    // Among themselves it is the one unused for longest.
    assert!(has(&mut cache, "mine", 55).is_some());
    cache.keep("one more", Ok(Arc::new(0)), (0, true), 56);
    let names = ["mine", "mine too", "and mine", "one more"];
    let there = names.map(|name| has(&mut cache, name, 57).is_some());
    assert_eq!(there, [true, false, true, true]);
}

/// The id of the app in these tests.
const APP: &str = "https://app.example.com/client.json";

/// Its document, with these members changed.
fn document(changes: Value) -> String {
    let mut document = json!({
        "client_id": APP,
        "redirect_uris": ["https://app.example.com/callback"],
        "scope": "atproto",
        "grant_types": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_method": "none",
        "dpop_bound_access_tokens": true,
    });
    for (name, value) in changes.as_object().unwrap() {
        document[name] = value.clone();
    }
    document.to_string()
}

/// Whether an app may ask for `scope`, by what its document says.
fn may_ask(app: &clients::App, scope: &str) -> Result<(), Fault> {
    let may = app.client.scope.split(' ').any(|listed| listed == scope);
    may.then_some(())
        .ok_or_else(|| Fault::new(400, "invalid_scope", "not listed"))
}

#[test]
fn an_app_is_refused_only_on_the_word_of_a_document_read_within_the_minute() {
    let world = World::default();
    let memory = world.memory();
    let ask = |scope: &str, now_ms: u64| {
        let mut errand = errand(&memory, 1, now_ms);
        let judged = clients::judged(&mut errand, APP, |app| may_ask(app, scope));
        judged.map(|_| ()).map_err(|why| why.code)
    };
    world.put(APP, document(json!({})));
    assert_eq!(ask("atproto", 0), Ok(()));
    assert_eq!(world.asked(), 1);
    // Its document says more now, but the copy of it is new enough to go by.
    world.put(APP, document(json!({"scope": "atproto blob:*/*"})));
    assert_eq!(ask("blob:*/*", SURE_MS), Err("invalid_scope"));
    assert_eq!(world.asked(), 0);
    assert_eq!(ask("blob:*/*", SURE_MS + 1), Ok(()));
    assert_eq!(world.asked(), 1);
    // What the old copy allows needs no newer one.
    assert_eq!(ask("atproto", SURE_MS + 600_000), Ok(()));
    assert_eq!(world.asked(), 0);
    // What a new one refuses too is refused, and read once for that.
    let later = 2 * SURE_MS + 2;
    assert_eq!(ask("repo:*", later), Err("invalid_scope"));
    assert_eq!(world.asked(), 1);
    assert_eq!(ask("repo:*", later + SURE_MS), Err("invalid_scope"));
    assert_eq!(world.asked(), 0);
    // Ten minutes after it was last read it is read again for anyone.
    assert_eq!(ask("atproto", later + 599_999), Ok(()));
    assert_eq!(world.asked(), 0);
    assert_eq!(ask("atproto", later + 600_000), Ok(()));
    assert_eq!(world.asked(), 1);
}

#[test]
fn a_stranger_cannot_have_an_app_refused_while_its_own_server_is_down() {
    let world = World::default();
    let memory = world.memory();
    world.put(APP, document(json!({})));
    let ask = |scope: &str, now_ms: u64| {
        let mut errand = errand(&memory, 1, now_ms);
        let judged = clients::judged(&mut errand, APP, |app| may_ask(app, scope));
        judged.map(|_| ()).map_err(|why| why.code)
    };
    assert_eq!(ask("atproto", 0), Ok(()));
    world.fail(APP, Trouble::Status(503));
    // Anyone can give the app's id with something it has never asked for,
    // which has its document read again.
    assert_eq!(ask("repo:*", 100_000), Err("invalid_client_metadata"));
    assert_eq!(world.asked(), 2);
    assert_eq!(ask("atproto", 100_001), Ok(()));
    // But not again and again, with nothing between.
    for n in 0..10 {
        assert_eq!(ask("repo:*", 100_002 + n), Err("invalid_client_metadata"));
    }
    assert_eq!(world.asked(), 0);
}

#[test]
fn what_is_kept_of_a_document_is_what_is_used_of_it() {
    let world = World::default();
    let memory = world.memory();
    let key = json!({
        "kty": "EC", "crv": "P-256", "kid": "k1",
        "x": "MKBCTNIcKUSDii11ySs3526iDZ8AiTo7Tu6KPAqv7D4",
        "y": "4Etl6SRW2YiLUrN5vfvVHuhp7x8PxltmWWlbbM4IFyM",
    });
    let mut keys = vec![json!([1]); 6_000];
    keys.push(key.clone());
    world.put(
        APP,
        document(json!({
            "token_endpoint_auth_method": "private_key_jwt",
            "token_endpoint_auth_signing_alg": "ES256",
            "jwks": {"keys": keys},
            "junk": "x".repeat(4_000),
        })),
    );
    let found = clients::find(&mut errand(&memory, 1, 0), APP, u64::MAX).unwrap();
    let keys = found.app.keys.as_deref().unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].0, "k1");
    // The key set would take a quarter of a megabyte.
    let kept = format!("{:?}", found.app);
    assert!(kept.len() < 2_000, "{} bytes", kept.len());
    let size = |memory: &Memory| hold(&memory.documents).entries[0].size;
    assert!(size(&memory) < 1_000);

    // Many short texts are counted for what they take, which is more than
    // the document did.
    let uris = vec!["http://127.0.0.1"; 1_500];
    let many = document(json!({"redirect_uris": uris, "application_type": "native"}));
    world.put(APP, many.clone());
    clients::find(&mut errand(&memory, 1, 700_000), APP, u64::MAX).unwrap();
    assert!(size(&memory) > 2 * many.len());

    // So is the address its keys are at, which is kept with the rest and can
    // be longer than all of it.
    let at = format!("https://app.example.com/{}", "k".repeat(2_000));
    world.put(&at, json!({"keys": [key]}).to_string());
    let elsewhere = json!({
        "token_endpoint_auth_method": "private_key_jwt",
        "token_endpoint_auth_signing_alg": "ES256",
        "jwks_uri": at,
    });
    world.put(APP, document(elsewhere));
    clients::find(&mut errand(&memory, 1, 1_400_000), APP, u64::MAX).unwrap();
    assert!(size(&memory) > at.len());
}

#[test]
fn apps_in_use_are_told_from_others_by_who_is_signed_in() {
    let world = World::default();
    let memory = world.memory();
    let id = |n: u32| format!("https://app{n}.example.com/client.json");
    world.put(APP, document(json!({})));
    let mut mine = Errand::new(&memory, network(0), &|| true);
    mine.began_ms = 0;
    clients::find(&mut mine, APP, u64::MAX).unwrap();
    drop(mine);
    for n in 0..100 {
        world.put(&id(n), document(json!({"client_id": id(n)})));
        let network = u8::try_from(n).unwrap();
        clients::find(&mut errand(&memory, network, 1), &id(n), u64::MAX).unwrap();
    }
    assert_eq!(world.asked(), 101);
    assert_eq!(hold(&memory.documents).entries.len(), 32);
    clients::find(&mut errand(&memory, 1, 2), APP, u64::MAX).unwrap();
    assert_eq!(world.asked(), 0);
}

/// Puts all of a publisher's set where it is looked for.
fn put(world: &World, publisher: &Publisher, nsid: &str) {
    for (at, what) in publisher.answers(nsid) {
        world.put(&at, what);
    }
}

/// A publisher of one set, which gives leave to write to one collection.
fn publisher(nsid: &str) -> Publisher {
    let mut publisher = Publisher::new("did:plc:pppppppppppppppppppppppp", "pds.example.net");
    let own = nsid.rsplit_once('.').unwrap().0;
    publisher.publish(nsid, json!([repo(&[&format!("{own}.note")])]));
    publisher
}

#[test]
fn the_sets_people_publish_give_what_the_reference_gives() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/oauth/permission-sets"
    );
    let read = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(format!("{folder}/{name}.json")).unwrap()).unwrap()
    };
    let world = World::default();
    let memory = world.memory();
    let expected = read("_expected-expansions");
    let cases = expected["cases"].as_array().unwrap();
    assert!(cases.len() > 20);
    for (n, case) in cases.iter().enumerate() {
        let nsid = case["set"].as_str().unwrap();
        let mut publisher = publisher(nsid);
        publisher.put(
            &format!("{COLLECTION}/{nsid}"),
            stored(&read(nsid)["value"]),
        );
        put(&world, &publisher, nsid);
        let include = case["scope"].as_str().unwrap();
        let asked = format!("atproto {include} transition:generic something:else");
        let network = u8::try_from(n).unwrap();
        let granted = sets::grant(&mut errand(&memory, network, 0), &asked).unwrap();
        // Those for spaces are left out: this server has none.
        let scopes = case["scopes"].as_array().unwrap();
        let mut wanted = vec!["atproto"];
        wanted.extend(
            scopes
                .iter()
                .map(|scope| scope.as_str().unwrap())
                .filter(|scope| !scope.starts_with("space:")),
        );
        wanted.push("transition:generic");
        assert_eq!(granted.scope, wanted.join(" "), "{include}");
        assert_eq!(granted.sets.len(), 1);
        assert_eq!(granted.sets[0].nsid, nsid);
        let title = &read(nsid)["value"]["defs"]["main"]["title"];
        assert_eq!(granted.sets[0].set.title.as_deref(), title.as_str());
    }
}

#[test]
fn a_set_asked_for_twice_is_read_once_and_given_for_each_service() {
    let world = World::default();
    let memory = world.memory();
    let nsid = "net.example.authBasic";
    let mut publisher = publisher(nsid);
    let calls = json!({
        "type": "permission",
        "resource": "rpc",
        "lxm": ["net.example.get"],
        "inheritAud": true,
    });
    publisher.publish(nsid, json!([calls]));
    put(&world, &publisher, nsid);
    let one = "include:net.example.authBasic?aud=did:web:one.example.net%23a";
    let two = "include:net.example.authBasic?aud=did:web:two.example.net%23a";
    let none = "include:net.example.authBasic";
    let asked = format!("{two} atproto {one} {two} {none}");
    let granted = sets::grant(&mut errand(&memory, 1, 0), &asked).unwrap();
    assert_eq!(
        granted.scope,
        "rpc:net.example.get?aud=did:web:two.example.net%23a atproto \
         rpc:net.example.get?aud=did:web:one.example.net%23a"
    );
    let scopes: Vec<&str> = granted.sets.iter().map(|set| &*set.scopes).collect();
    assert_eq!(
        scopes,
        [
            "rpc:net.example.get?aud=did:web:two.example.net%23a",
            "rpc:net.example.get?aud=did:web:one.example.net%23a",
            "",
        ]
    );
    assert_eq!(world.asked(), 3);
}

#[test]
fn a_stranger_cannot_push_out_the_set_of_an_app_in_use() {
    let world = World::default();
    let memory = world.memory();
    let nsid = "net.example.authBasic";
    let asked = "include:net.example.authBasic";
    put(&world, &publisher(nsid), nsid);
    let mut mine = Errand::new(&memory, network(0), &|| true);
    mine.began_ms = 0;
    sets::grant(&mut mine, asked).unwrap();
    drop(mine);
    for n in 0..5 {
        let theirs: Vec<String> = (0..8)
            .map(|at| format!("net.example.n{n}{at}.authBasic"))
            .collect();
        for nsid in &theirs {
            put(&world, &publisher(nsid), nsid);
        }
        let asked = format!("include:{}", theirs.join(" include:"));
        sets::grant(&mut errand(&memory, n, 1), &asked).unwrap();
    }
    assert_eq!(world.asked(), 3 * 41);
    assert_eq!(hold(&memory.sets).entries.len(), 16);
    sets::grant(&mut errand(&memory, 9, 2), asked).unwrap();
    assert_eq!(world.asked(), 0);
}

/// What is said of a set that could not be had.
fn why(granted: Result<sets::Granted, NotGranted>) -> Missing {
    match granted {
        Err(NotGranted::Set(_, why)) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_set_asked_for_when_the_time_was_gone_is_not_refused_to_others_for_that() {
    let world = World::default();
    let memory = world.memory();
    let nsid = "net.example.authBasic";
    let asked = "atproto include:net.example.authBasic";
    let publisher = publisher(nsid);
    put(&world, &publisher, nsid);
    let proof = publisher.proof_url(nsid);
    let down = Trouble::Unreachable("out of time".into());
    world.fail(&proof, down.clone());

    // A stranger names first a set of their own whose server says nothing,
    // for long enough that nothing after it can be had.
    let late = |errand: &mut Errand<'_>| {
        errand.begin().unwrap();
        let turn = errand.turn.as_mut().unwrap();
        turn.until = Instant::now() + FAIR - Duration::from_secs(1);
    };
    let mut slow = errand(&memory, 1, 0);
    late(&mut slow);
    let told = why(sets::grant(&mut slow, asked));
    assert_eq!(told, Missing::NoTurn(NoTurn::Busy));
    drop(slow);
    // It is asked for again, and is there.
    put(&world, &publisher, nsid);
    world.asked();
    assert!(sets::grant(&mut errand(&memory, 1, 0), asked).is_ok());
    assert_eq!(world.asked(), 3);

    // With time enough it is the set's own fault, and is remembered. So is
    // one that is no good, however late that is seen.
    let hour = 3_600_000;
    world.fail(&proof, down.clone());
    let told = why(sets::grant(&mut errand(&memory, 1, hour), asked));
    assert_eq!(told, Missing::Theirs(down.clone()));
    world.asked();
    let told = why(sets::grant(&mut errand(&memory, 1, hour + 59_999), asked));
    assert_eq!(told, Missing::Theirs(down));
    assert_eq!(world.asked(), 0);
    world.put(&proof, "not a proof");
    let mut slow = errand(&memory, 1, hour + 60_000);
    late(&mut slow);
    let broken = why(sets::grant(&mut slow, asked));
    drop(slow);
    assert!(matches!(broken, Missing::Theirs(Trouble::Unfit(_))));
    world.asked();
    let told = why(sets::grant(&mut errand(&memory, 1, hour + 60_001), asked));
    assert_eq!(told, broken);
    assert_eq!(world.asked(), 0);
}

#[test]
fn having_no_turn_is_remembered_against_nobody() {
    let world = World::default();
    let memory = world.memory();
    let nsid = "net.example.authBasic";
    let asked = "include:net.example.authBasic";
    put(&world, &publisher(nsid), nsid);
    world.put(APP, document(json!({})));
    // This network has had its share.
    for _ in 0..SHARE {
        errand(&memory, 1, 0).begin().unwrap();
    }
    let fault = clients::find(&mut errand(&memory, 1, 1), APP, u64::MAX).unwrap_err();
    assert_eq!((fault.status, fault.code), (429, "temporarily_unavailable"));
    let told = why(sets::grant(&mut errand(&memory, 1, 1), asked));
    assert_eq!(told, Missing::NoTurn(NoTurn::TooOften));
    assert_eq!(world.asked(), 0);
    // The next one has not, and what the first has read is there for it.
    assert!(clients::find(&mut errand(&memory, 2, 2), APP, u64::MAX).is_ok());
    assert!(sets::grant(&mut errand(&memory, 2, 2), asked).is_ok());
    world.asked();
    assert!(clients::find(&mut errand(&memory, 1, 3), APP, u64::MAX).is_ok());
    assert!(sets::grant(&mut errand(&memory, 1, 3), asked).is_ok());
    assert_eq!(world.asked(), 0);
}

#[test]
fn what_someone_else_read_while_this_one_waited_is_not_read_again() {
    let world = World::default();
    let memory = world.memory();
    world.put(APP, document(json!({})));
    std::thread::scope(|scope| {
        let mut first = errand(&memory, 1, 0);
        first.begin().unwrap();
        let second = scope.spawn(|| {
            let found = clients::find(&mut errand(&memory, 1, 0), APP, u64::MAX);
            found.is_ok()
        });
        until_waiting(&memory.turns, 1);
        clients::find(&mut first, APP, u64::MAX).unwrap();
        drop(first);
        assert!(second.join().unwrap());
    });
    assert_eq!(world.asked(), 1);
}
