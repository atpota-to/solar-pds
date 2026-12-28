//! What is asked of other servers for spaces: whose turn it takes, for how
//! long, and what is made of the answer. A stand-in for the network, and
//! nothing waited for that can be given.

use super::*;
use solarpds_fetch::{Answer, Error, Kept};
use std::net::Ipv4Addr;

/// A DID's document in the PLC directory.
const PLC: &str = "https://plc.directory/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
/// One on a server of its own.
const WEB: &str = "https://web.example.com/.well-known/did.json";

/// One question: how it was asked, where, and until when.
type Asked = (&'static str, String, Instant);

/// The rest of the internet, which has an answer to everything.
#[derive(Default, Clone)]
struct World {
    /// What was asked of it.
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl World {
    /// The memory of a server that has this for its network.
    fn memory(&self) -> Memory {
        let mut memory = Memory::new("pds.test", &[1; 32], &[2; 32]);
        memory.outside = Box::new(self.clone());
        memory
    }

    /// Notes a question.
    fn note(&self, how: &'static str, at: &str, until: Instant) {
        hold(&self.asked).push((how, at.into(), until));
    }

    /// What was asked since this was last called.
    fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut *hold(&self.asked))
    }
}

impl Outside for World {
    fn get(&self, url: &str, _: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        self.note("get", url, until);
        Ok(Vec::new())
    }

    fn get_for_spaces(&self, url: &str, _: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        self.note("get for spaces", url, until);
        Ok(Vec::new())
    }

    fn texts(&self, name: &str, until: Instant) -> Result<Vec<String>, Trouble> {
        self.note("texts", name, until);
        Ok(Vec::new())
    }

    fn ask(&self, ask: &Ask<'_>, until: Instant) -> Result<Told, Trouble> {
        self.note(ask.method, ask.url, until);
        Ok(Told {
            status: 429,
            retry_after: Some(7),
            body: b"{}".to_vec(),
        })
    }
}

/// Network number `n`.
fn network(n: u8) -> Option<IpAddr> {
    Some(Ipv4Addr::new(198, 18, n, 0).into())
}

/// Someone from network `n`.
fn asker(n: u8) -> Asker {
    Asker {
        from: network(n),
        signed_in: false,
        known: None,
        app: None,
    }
}

/// The same, for person number `n`, who is known in the space.
fn known(n: u8) -> Asker {
    Asker {
        known: Some(n.into()),
        ..asker(n)
    }
}

/// The same, asking app number `app`.
fn at(app: u64, asker: Asker) -> Asker {
    Asker {
        app: Some(app),
        ..asker
    }
}

/// A notice to `url`.
fn notice(url: &str) -> Ask<'_> {
    Ask {
        method: "POST",
        url,
        authorization: None,
        headers: &[],
        json: b"{}",
    }
}

/// How many have turns of each kind: to sign in, at the directory, and at
/// anyone else's server for a space.
fn running(memory: &Memory) -> (usize, usize, usize) {
    let count = |turns: &Turns| hold(&turns.state).running.len();
    let spaces = &memory.space_turns;
    (
        count(&memory.turns),
        count(&spaces.plc),
        count(&spaces.rest),
    )
}

/// The same at the apps that manage spaces.
fn at_apps(memory: &Memory) -> usize {
    hold(&memory.space_turns.apps.state).running.len()
}

/// Every turn of a kind, each held by another network.
fn all_of(turns: &Turns, how_many: u8) -> Vec<Turn<'_>> {
    let held: Vec<_> = (1..=how_many)
        .map(|n| turns.take(asker(n), 0).ok().unwrap())
        .collect();
    assert!(!hold(&turns.state).has_room(asker(200)));
    held
}

#[test]
fn a_crowd_at_one_of_the_three_does_not_shut_the_others() {
    let world = World::default();
    let memory = world.memory();
    let can_sign_in = |n| {
        let mut errand = Errand::new(&memory, network(n));
        errand.get(WEB, Wanted::Document).is_ok()
    };
    let can_ask = |n, url| {
        let mut errand = Errand::for_spaces(&memory, network(n));
        errand.get(url, Wanted::Identity).is_ok()
    };
    // Nobody waits here: a kind that is full has all the strangers who may wait
    // for it.
    let full = |turns: &Turns| {
        let mut state = hold(&turns.state);
        let crowd = (100..100 + state.bounds.waiting.strangers).map(|n| asker(n as u8));
        state.waiting.extend(crowd);
    };
    let empty = |turns: &Turns| hold(&turns.state).waiting.clear();

    let held = all_of(&memory.space_turns.rest, 4);
    full(&memory.space_turns.rest);
    assert!(!can_ask(20, WEB));
    assert!(can_ask(21, PLC));
    assert!(can_sign_in(22));
    drop(held);
    empty(&memory.space_turns.rest);

    let held = all_of(&memory.space_turns.plc, 4);
    full(&memory.space_turns.plc);
    assert!(!can_ask(23, PLC));
    assert!(can_ask(24, WEB));
    assert!(can_sign_in(25));
    drop(held);
    empty(&memory.space_turns.plc);

    let held = all_of(&memory.turns, 8);
    full(&memory.turns);
    assert!(!can_sign_in(26));
    assert!(can_ask(27, PLC) && can_ask(27, WEB));
    drop(held);
    assert_eq!(running(&memory), (0, 0, 0));
}

#[test]
fn a_turn_at_the_directory_goes_back_with_the_answer_and_the_other_at_the_end() {
    let world = World::default();
    let memory = world.memory();
    let mut errand = Errand::for_spaces(&memory, network(1));
    assert_eq!(running(&memory), (0, 0, 0));
    errand.get(PLC, Wanted::Identity).unwrap();
    assert_eq!(running(&memory), (0, 0, 0));
    errand.texts("_atproto.example.com").unwrap();
    assert_eq!(running(&memory), (0, 0, 1));
    // With the one in hand it has the other for a moment all the same, and
    // it takes no second one of the first kind.
    errand.get(PLC, Wanted::Identity).unwrap();
    errand.get(WEB, Wanted::Identity).unwrap();
    errand.ask(&notice(WEB), WHOLE_TURN).unwrap();
    assert_eq!(running(&memory), (0, 0, 1));
    assert_eq!(hold(&memory.space_turns.rest.state).counts[0].turns, 1);
    assert_eq!(hold(&memory.space_turns.plc.state).counts[0].turns, 2);
    drop(errand);
    assert_eq!(running(&memory), (0, 0, 0));
    let how: Vec<_> = world.asked().into_iter().map(|asked| asked.0).collect();
    let spaces = "get for spaces";
    assert_eq!(how, [spaces, "texts", spaces, spaces, "POST"]);
}

#[test]
fn only_the_directory_itself_is_the_directory() {
    let world = World::default();
    let memory = world.memory();
    for url in [
        "https://plc.directory.example.com/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
        "https://plc.directory@example.com/",
        "https://plc.directory",
        "http://plc.directory/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
        "https://example.com/https://plc.directory/",
    ] {
        let mut errand = Errand::for_spaces(&memory, network(1));
        errand.get(url, Wanted::Identity).unwrap();
        assert_eq!(running(&memory), (0, 0, 1), "{url}");
    }
    assert!(hold(&memory.space_turns.plc.state).counts.is_empty());
}

#[test]
fn everything_an_errand_asks_is_over_by_the_same_time_whatever_turns_it_takes() {
    let world = World::default();
    let memory = world.memory();
    let before = Instant::now();
    let mut errand = Errand::for_spaces(&memory, network(1));
    errand.get(PLC, Wanted::Identity).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    errand.get(WEB, Wanted::Identity).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    errand.get(PLC, Wanted::Identity).unwrap();
    let untils: Vec<_> = world.asked().into_iter().map(|asked| asked.2).collect();
    assert!(untils[0] >= before + WHOLE_TURN);
    assert_eq!(untils, [untils[0]; 3]);
    assert!(errand.has_time());
    // No more is asked once that has come.
    errand.over = Some(Instant::now());
    assert!(!errand.has_time());
    errand.get(PLC, Wanted::Identity).unwrap();
    assert!(world.asked()[0].2 <= Instant::now());
}

#[test]
fn an_ask_has_no_longer_than_it_was_given() {
    let world = World::default();
    let memory = world.memory();
    let mut errand = Errand::for_spaces(&memory, network(1));
    let before = Instant::now();
    let told = errand.ask(&notice(WEB), Duration::from_secs(3)).unwrap();
    // Any status is an answer to it.
    assert_eq!((told.status, told.retry_after), (429, Some(7)));
    let until = world.asked()[0].2;
    assert!(until >= before + Duration::from_secs(3));
    assert!(until <= Instant::now() + Duration::from_secs(3));
    // Nor longer than is left.
    errand.ask(&notice(WEB), Duration::from_secs(300)).unwrap();
    assert!(world.asked()[0].2 <= Instant::now() + WHOLE_TURN);
}

#[test]
fn what_the_server_sends_of_its_own_waits_for_nobodys_turn() {
    let world = World::default();
    let memory = world.memory();
    let _all = (
        all_of(&memory.turns, 8),
        all_of(&memory.space_turns.plc, 4),
        all_of(&memory.space_turns.rest, 4),
    );
    let until = Instant::now() + Duration::from_secs(9);
    let mut errand = Errand::own(&memory, until);
    errand.get(PLC, Wanted::Identity).unwrap();
    errand.get(WEB, Wanted::Identity).unwrap();
    errand.texts("_atproto.example.com").unwrap();
    errand.ask(&notice(WEB), WHOLE_TURN).unwrap();
    assert_eq!(running(&memory), (8, 4, 4));
    let asked = world.asked();
    assert_eq!(asked.len(), 4);
    assert!(asked.iter().all(|asked| asked.2 == until));
    // It has no lookups of those kept for signing in.
    assert!(asked.iter().all(|asked| asked.0 != "get"));
}

#[test]
fn a_large_server_can_have_every_did_looked_up_that_it_sends_notices_for() {
    let memory = World::default().memory();
    let turns = &memory.space_turns;
    // Two at once.
    let one = turns.plc.take(asker(1), 0).ok().unwrap();
    let two = turns.plc.take(asker(1), 0).ok().unwrap();
    assert!(!hold(&turns.plc.state).has_room(asker(1)));
    assert!(hold(&turns.plc.state).has_room(asker(2)));
    drop((one, two));
    // Three hundred in five minutes, however long the directory takes.
    for n in 2..300 {
        let turn = turns.plc.take(asker(1), 0);
        let mut turn = turn.unwrap_or_else(|why| panic!("{n}: {why:?}"));
        turn.began -= Duration::from_secs(19);
    }
    let after = |now_ms| turns.plc.take(asker(1), now_ms).err();
    assert_eq!(after(0), Some(NoTurn::TooOften));
    assert_eq!(after(WINDOW_MS), None);
    // That is not so of anyone else's server, which may be one that a
    // stranger keeps to hold turns with.
    for _ in 0..5 {
        let mut turn = turns.rest.take(asker(1), 0).ok().unwrap();
        turn.began -= WHOLE_TURN;
        assert!(!hold(&turns.rest.state).has_room(asker(1)));
    }
    let refused = turns.rest.take(asker(1), 0).err();
    assert_eq!(refused, Some(NoTurn::TooOften));
}

/// Strangers have four of the six turns at anyone's server, and two of the four
/// places to wait in. Each who is known has a share that nobody else uses up.
#[test]
fn whoever_is_known_in_a_space_has_a_turn_when_strangers_have_theirs() {
    let memory = World::default().memory();
    let rest = &memory.space_turns.rest;
    let held = all_of(rest, 4);
    hold(&rest.state).waiting.extend([asker(5), asker(6)]);
    assert!(!hold(&rest.state).may_wait(asker(7)));
    let own = rest.take(known(1), 0).ok().unwrap();
    assert!(!hold(&rest.state).has_room(known(1)));
    // Nor does one who is known have the last.
    let next = rest.take(known(2), 0).ok().unwrap();
    assert!(!hold(&rest.state).has_room(known(3)));
    hold(&rest.state).waiting.push(known(3));
    assert!(!hold(&rest.state).may_wait(known(3)) && hold(&rest.state).may_wait(known(4)));
    drop((held, own, next));
    hold(&rest.state).waiting.clear();
    // One turn there was of each kind.
    for n in 0..29 {
        assert!(rest.take(asker(1), 0).is_ok(), "{n}");
    }
    assert_eq!(rest.take(asker(1), 0).err(), Some(NoTurn::TooOften));
    for n in 0..29 {
        assert!(rest.take(known(1), 0).is_ok(), "{n}");
    }
    assert_eq!(rest.take(known(1), 0).err(), Some(NoTurn::TooOften));
    // How long they take is counted apart too.
    let mut long = rest.take(asker(2), 0).ok().unwrap();
    long.began -= Duration::from_secs(100);
    drop(long);
    assert_eq!(rest.take(asker(2), 0).err(), Some(NoTurn::TooOften));
    assert!(rest.take(known(2), 0).is_ok());
}

/// Of the turns to ask apps, and of the places to wait for one, any one app
/// leaves the next something: of what one asker may have, of what strangers may
/// have, and of all there are.
#[test]
fn one_slow_app_leaves_everybody_a_turn_and_a_place_to_wait_in_at_the_next_app() {
    for places in [FOR_APPS.running, FOR_APPS.waiting] {
        let mut taken: Vec<Asker> = Vec::new();
        let room = |taken: &[Asker], asker| places.room_for(taken, &asker);
        // One who asks at the slow app from as many connections as they like,
        // once as somebody who is known and once as a stranger.
        for one in [known(1), asker(2)] {
            taken.clear();
            while room(&taken, at(1, one)) {
                taken.push(at(1, one));
            }
            assert_eq!(taken.len(), places.each - 1);
            assert!(room(&taken, at(1, known(3))) && room(&taken, at(1, asker(4))));
            assert!(room(&taken, at(2, one)));
            taken.push(at(2, one));
            assert!(!room(&taken, at(3, one)));
        }
        // Then as many strangers as like to.
        taken.clear();
        for n in 10..50 {
            if room(&taken, at(1, asker(n))) {
                taken.push(at(1, asker(n)));
            }
        }
        assert_eq!(taken.len(), places.strangers - 1);
        assert!(room(&taken, at(2, asker(50))));
        // And people who are known, each of them once.
        for n in 60..100 {
            if room(&taken, at(1, known(n))) {
                taken.push(at(1, known(n)));
            }
        }
        assert_eq!(taken.len(), places.all - 1);
        assert!(room(&taken, at(2, known(100))) && room(&taken, at(2, asker(50))));
        // Of two slow apps strangers have all of theirs, and no more.
        taken.push(at(2, asker(50)));
        assert!(!room(&taken, at(3, asker(51))) && !room(&taken, at(3, known(100))));
        taken.retain(Asker::is_stranger);
        assert!(!room(&taken, at(3, asker(51))) && room(&taken, at(3, known(100))));
    }
}

/// Three people whose apps name services that hang have every turn to find one, and
/// fewer never do. How long that takes is the services' doing, and is held against nobody.
#[test]
fn it_takes_three_people_to_have_every_turn_to_find_a_service() {
    let memory = World::default().memory();
    let turns = &memory.service_turns;
    let room = |n: u8, service| hold(&turns.state).has_room(at(service, known(n)));
    let mut held = Vec::new();
    for n in 1..=3 {
        for service in [n, 10 + n].map(u64::from) {
            assert!(room(n, service));
            held.push(turns.take(at(service, known(n)), 0).ok().unwrap());
            // Not one more for the same service, nor a third for another.
            assert!(!room(n, service));
        }
        assert!(!room(n, 20));
    }
    assert!(!room(4, 20));
    for turn in &mut held {
        turn.began -= Duration::from_secs(3600);
    }
    drop(held);
    assert_eq!(turns.take(at(20, known(1)), 0).err(), None);
}

/// How many are asked about is counted for each person who is known, at each
/// network they are asked for from, and for each network of the others. Nobody
/// uses up what another may have, nor one app of a person what the next may.
#[test]
fn how_often_apps_are_asked_is_counted_for_each_who_is_known_and_each_network() {
    let memory = World::default().memory();
    let apps = &memory.space_turns.apps;
    let take = |asker| apps.take(at(4, asker), 0).err();
    let of_network_9 = |asker| Asker {
        from: network(9),
        ..asker
    };
    for one in [asker(9), of_network_9(known(1))] {
        assert!((0..300).all(|_| take(one).is_none()));
        assert_eq!(take(one), Some(NoTurn::TooOften));
    }
    // From elsewhere it is another app of theirs, or their own server.
    assert_eq!(take(known(1)), None);
    assert_eq!(take(of_network_9(known(2))), None);
    assert_eq!(take(asker(8)), None);
}

/// Two apps of one person have one turn at a time between them, and one place to
/// wait in. The one that has its turns used up by a server that hangs leaves the
/// other all of its own share.
#[test]
fn one_app_of_a_person_has_its_own_share_and_not_a_turn_of_its_own() {
    let memory = World::default().memory();
    let rest = &memory.space_turns.rest;
    let first = known(1);
    let second = Asker {
        from: network(2),
        ..first
    };
    for _ in 0..10 {
        let mut turn = rest.take(first, 0).ok().unwrap();
        assert!(!hold(&rest.state).has_room(second));
        turn.began -= Duration::from_secs(10);
    }
    assert_eq!(rest.take(first, 0).err(), Some(NoTurn::TooOften));
    for n in 0..30 {
        assert!(rest.take(second, 0).is_ok(), "{n}");
    }
    assert_eq!(rest.take(second, 0).err(), Some(NoTurn::TooOften));
}

/// While an app is asked no turn of another kind is held, and none of its own
/// once it is over, whatever came of it. All of it ends when the first turn
/// would have.
#[test]
fn an_errand_holds_a_turn_at_an_app_only_while_it_asks_there() {
    let world = World::default();
    let memory = world.memory();
    let mut errand = Errand::for_spaces(&memory, network(1));
    errand.get(WEB, Wanted::Identity).unwrap();
    assert_eq!((running(&memory).2, at_apps(&memory)), (1, 0));
    let said: Result<(), NoTurn> = errand.at_app(1, |errand| {
        assert_eq!((running(&memory).2, at_apps(&memory)), (0, 0));
        errand.get(PLC, Wanted::Identity).unwrap();
        assert_eq!((running(&memory).2, at_apps(&memory)), (0, 0));
        errand.get(WEB, Wanted::Identity).unwrap();
        errand.ask(&notice(WEB), WHOLE_TURN).unwrap();
        assert_eq!((running(&memory).2, at_apps(&memory)), (0, 1));
        Err(NoTurn::Busy)
    });
    assert_eq!(said, Err(NoTurn::Busy));
    assert_eq!((running(&memory).2, at_apps(&memory)), (0, 0));
    errand.get(WEB, Wanted::Identity).unwrap();
    assert_eq!((running(&memory).2, at_apps(&memory)), (1, 0));
    drop(errand);
    assert_eq!((running(&memory).2, at_apps(&memory)), (0, 0));
    let untils: Vec<_> = world.asked().into_iter().map(|asked| asked.2).collect();
    assert_eq!(untils, [untils[0]; 5]);
    // The one at the directory was a stranger's as any other there.
    assert_eq!(hold(&memory.space_turns.plc.state).counts[0].turns, 1);
    assert_eq!(hold(&memory.space_turns.apps.state).counts[0].turns, 1);
    // This server's own wait for nobody.
    let all = all_of(&memory.space_turns.apps, 3);
    let mut errand = Errand::own(&memory, Instant::now() + WHOLE_TURN);
    errand.at_app(1, |errand| errand.get(WEB, Wanted::Identity).unwrap());
    assert_eq!(at_apps(&memory), all.len());
}

#[test]
fn few_wait_for_a_turn_about_a_space_and_the_rest_are_told_at_once() {
    let memory = World::default().memory();
    let turns = &memory.space_turns;
    let may_wait = |turns: &Turns, n| hold(&turns.state).may_wait(asker(n));
    let waits = |turns: &Turns, n| hold(&turns.state).waiting.push(asker(n));
    // Each holds a connection meanwhile, and there are not many.
    waits(&turns.rest, 1);
    assert!(!may_wait(&turns.rest, 1) && may_wait(&turns.rest, 2));
    waits(&turns.rest, 2);
    assert!(!may_wait(&turns.rest, 3));
    waits(&turns.plc, 1);
    waits(&turns.plc, 1);
    assert!(!may_wait(&turns.plc, 1) && may_wait(&turns.plc, 2));
    waits(&turns.plc, 2);
    waits(&turns.plc, 2);
    assert!(!may_wait(&turns.plc, 3));
}

/// An answer with these headers.
fn answer(status: u16, headers: &[(&str, &str)], length: usize) -> Answer {
    let own = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    Answer {
        status,
        headers: headers.iter().map(own).collect(),
        body: vec![b' '; length],
    }
}

#[test]
fn what_is_answered_to_an_ask_is_told_whatever_it_is_but_for_its_length() {
    for status in [200, 204, 301, 404, 429, 500] {
        let told = told(answer(status, &[], 2)).unwrap();
        assert_eq!((told.status, told.retry_after), (status, None));
        assert_eq!(told.body, b"  ");
    }
    assert!(told(answer(200, &[], MAX_TOLD)).is_ok());
    let refused = told(answer(200, &[], MAX_TOLD + 1)).err();
    assert_eq!(refused, Some(Trouble::Unfit("it is too large")));
    // How long to wait is a number of seconds, or is not said.
    for (given, seconds) in [
        ("120", Some(120)),
        (" 5 ", Some(5)),
        ("0", Some(0)),
        ("-5", None),
        ("1.5", None),
        ("Fri, 31 Dec 1999 23:59:59 GMT", None),
        ("99999999999999999999999", None),
    ] {
        let told = told(answer(429, &[("retry-after", given)], 0)).unwrap();
        assert_eq!(told.retry_after, seconds, "{given:?}");
    }
}

/// The real network, asked for what it does not go out for.
#[test]
fn the_network_is_asked_at_public_names_over_https_and_not_once_time_is_up() {
    let later = Instant::now() + WHOLE_TURN;
    for url in [
        "http://pds.example.com/xrpc/a.b.c",
        "https://127.0.0.1/xrpc/a.b.c",
        "https://[::1]/xrpc/a.b.c",
        "https://pds.example.com:8443/xrpc/a.b.c",
        "https://me@pds.example.com/xrpc/a.b.c",
        "https://localhost/xrpc/a.b.c",
    ] {
        let asked = Network.ask(&notice(url), later).err();
        let got = Network.get_for_spaces(url, Wanted::Identity, later).err();
        for refused in [asked, got] {
            let unasked = match &refused {
                Some(Trouble::Unfit(_)) => true,
                Some(Trouble::Unreachable(why)) => why.starts_with("not a public address"),
                _ => false,
            };
            assert!(unasked, "{url}: {refused:?}");
        }
        // Its time is over, so that nobody would be asked by a way that is open.
        let limits = solarpds_fetch::Limits {
            deadline: Some(Instant::now()),
            ..Default::default()
        };
        let kept = Kept::up_to(WHOLE_TURN);
        let passed_on = Network.pass_on(&kept, "GET", url, &[], &[], &limits);
        let why = passed_on.err();
        let unasked = matches!(&why, Some(Error::NotPublic(_) | Error::Url));
        assert!(unasked, "{url}: {why:?}");
    }
    let began = Instant::now();
    let asked = Network.ask(&notice(WEB), began);
    assert!(matches!(asked, Err(Trouble::Unreachable(_))), "{asked:?}");
    assert!(began.elapsed() < Duration::from_secs(1));
}

/// A stand-in that has nothing to say of spaces.
struct Plain;

impl Outside for Plain {
    fn get(&self, _: &str, _: Wanted, _: Instant) -> Result<Vec<u8>, Trouble> {
        Ok(b"here".to_vec())
    }

    fn texts(&self, _: &str, _: Instant) -> Result<Vec<String>, Trouble> {
        Ok(Vec::new())
    }
}

#[test]
fn a_stand_in_with_no_way_to_ask_says_so_and_still_gives_what_is_got() {
    let until = Instant::now() + WHOLE_TURN;
    let got = Plain.get_for_spaces(WEB, Wanted::Identity, until);
    assert_eq!(got, Ok(b"here".to_vec()));
    let asked = Plain.ask(&notice(WEB), until);
    assert!(matches!(asked, Err(Trouble::Unreachable(_))), "{asked:?}");
}
