//! This server's own line is down for a while, and everything it had to say
//! has failed by the time it is back. How long is it then until everybody who is
//! there has heard, when some others are not?

use super::*;

/// A server of a few people: `well` servers of others that answer in a tenth of a
/// second, `gone` boxes that are off, each of which takes as long as it can to be
/// found not to answer, and one space on each. Everybody has written in the
/// evening, and the line was down until midnight.
struct Evening {
    /// All of it.
    model: Model,
    /// The repos whose hosts are well.
    well: Vec<usize>,
}

/// See there. `writers` people elsewhere write in the spaces here, one on each
/// server in turn, and `ends` listeners at boxes that are off are owed the end of
/// their registration.
fn evening(well: usize, gone: usize, writers: usize, ends: usize) -> Evening {
    let mut model = Model::new(5);
    for n in 0..well + gone {
        let at = model.place(&format!("p{n}"), 13_000);
        model.places[at].how = How::Down;
        model.keepers.push(at);
        model.repo(n);
    }
    let all = crowd(writers);
    model.far = all
        .iter()
        .enumerate()
        .map(|(n, one)| (one.clone(), (well + n % gone.max(1)) % (well + gone)))
        .collect();
    for n in 0..ends {
        let place = well + n % gone.max(1);
        model
            .ends
            .insert(1000 + n as i64, Ended { place, tries: 0 });
    }
    model.directory = (false, 5);
    for n in 0..well + gone {
        model.writes(n, false);
    }
    let then = model.now + 4 * HOUR_MS;
    model.goes_by(then);
    Evening {
        model,
        well: (0..well).collect(),
    }
}

impl Evening {
    /// The line is back.
    fn is_back(&mut self) {
        self.model.directory = (true, 5);
        for n in &self.well {
            self.model.places[*n].how = How::Well;
            self.model.places[*n].takes_ms = 100;
        }
    }

    /// How long it takes, in seconds, until half and until all of those who are
    /// there have heard, and how many of the boxes that are off were asked how
    /// often until then.
    fn all_hear(&mut self) -> (u64, u64) {
        let began = self.model.now;
        let mut half = 0;
        while self.model.now < began + 24 * HOUR_MS {
            let then = self.model.now + 1000;
            self.model.goes_by(then);
            let owed = |n: &&usize| self.model.owed(**n).is_some();
            let left = self.well.iter().filter(owed).count();
            if half == 0 && left * 2 <= self.well.len() {
                half = self.model.now - began;
            }
            if left == 0 {
                return (half / 1000, (self.model.now - began) / 1000);
            }
        }
        panic!("a day later somebody has not heard");
    }
}

/// After a night in which nothing went out, this server starts anew. There are
/// thirty servers that are well, ten boxes that are off, and forty people to be
/// asked who write from those boxes. Everybody who is there has heard within a
/// quarter of an hour, and all of it goes on without a stop.
#[test]
fn after_a_start_all_who_are_there_hear_within_a_quarter_of_an_hour() {
    for (well, gone, writers, ends) in [
        (30, 0, 0, 0),
        (30, 3, 0, 0),
        (30, 10, 40, 0),
        (100, 10, 100, 60),
    ] {
        let mut it = evening(well, gone, writers, ends);
        it.is_back();
        it.model.settled = false;
        it.model.poke();
        let (half, all) = it.all_hear();
        assert!(
            all <= 15 * 60,
            "{well} well, {gone} gone, {writers} writers, {ends} ends: half have heard after \
             {half} s and all after {all} s"
        );
        assert!(it.model.wrong.is_empty(), "{:?}", it.model.wrong);
    }
}

/// Nothing tells this server that its line is back, so it goes by its waits: an
/// hour at the most, and all who are there have heard.
#[test]
fn once_its_own_line_is_back_all_who_are_there_hear_within_the_hour() {
    for (well, gone, writers, ends) in [(30, 0, 0, 0), (30, 10, 40, 20)] {
        let mut it = evening(well, gone, writers, ends);
        it.is_back();
        let (half, all) = it.all_hear();
        assert!(
            all <= 65 * 60,
            "{well} well, {gone} gone, {writers} writers, {ends} ends: half have heard after \
             {half} s and all after {all} s"
        );
        assert!(it.model.wrong.is_empty(), "{:?}", it.model.wrong);
    }
}

/// A hundred people elsewhere write in spaces here. This server starts with a
/// clock that is behind, as a box does that has none of its own, so everybody
/// answers that the question is not signed for now. Five minutes later its clock
/// is right, and all of them are asked again.
#[test]
fn a_clock_that_was_wrong_for_five_minutes_has_nobody_forgotten() {
    let mut model = Model::new(3);
    for n in 0..5 {
        let at = model.place(&format!("p{n}"), 50);
        model.places[at].how = How::Refuses;
    }
    let all = crowd(100);
    model.far = all
        .iter()
        .enumerate()
        .map(|(n, one)| (one.clone(), n % 5))
        .collect();
    model.missed = (0..100).collect();
    model.settled = false;
    model.poke();
    let then = model.now + 5 * MINUTE_MS;
    model.goes_by(then);
    for place in &mut model.places {
        place.how = How::Well;
    }
    let then = model.now + 25 * HOUR_MS;
    model.goes_by(then);
    assert!(model.missed.is_empty(), "never asked: {:?}", model.missed);
    assert!(!model.running);
}

/// A day of a server that knows forty others and is owed or owes hundreds of
/// things, with its own line down for an hour now and then. Gives when it last
/// started or woke as well.
fn great_night(seed: u64, all: &[FarWriter]) -> (Model, u64) {
    let mut model = Model::new(seed);
    let mut luck = Luck(seed ^ 0x5EED);
    let places = 1 + luck.next(40) as usize;
    for n in 0..places {
        let takes = [3, 20, 200, 1500, 9000][luck.next(5) as usize];
        model.place(&format!("p{n}"), takes);
        model.places[n].how = if luck.one_in(3) {
            ails(&mut luck)
        } else {
            How::Well
        };
    }
    for _ in 0..1 + luck.next(60) {
        let at = luck.next(places as u64) as usize;
        model.keepers.push(at);
    }
    for _ in 0..luck.next(400) {
        let keeper = luck.next(model.keepers.len() as u64) as usize;
        model.repo(keeper);
    }
    for space in 0..luck.next(40) as usize {
        model.spaces.push(Space::default());
        for n in 0..luck.next(5) {
            let place = luck.next(places as u64) as usize;
            model.reader(space, place, &format!("t{n}"));
        }
    }
    let far = luck.next(all.len() as u64) as usize;
    for writer in &all[..far] {
        let at = luck.next(places as u64) as usize;
        model.far.push((writer.clone(), at));
    }
    model.settled = false;
    model.missed = (0..far).collect();
    model.poke();
    let mut began = model.now;
    for _ in 0..60 {
        let ms = match luck.next(6) {
            0 => luck.next(3 * HOUR_MS),
            1..4 => luck.next(5 * MINUTE_MS),
            _ => luck.next(3000),
        };
        let then = model.now + ms;
        model.goes_by(then);
        match luck.next(12) {
            0..4 if !model.repos.is_empty() && model.awake => {
                for _ in 0..luck.next(80) {
                    let repo = luck.next(model.repos.len() as u64) as usize;
                    model.writes(repo, luck.one_in(20));
                }
            }
            4 | 5 if !model.spaces.is_empty() && model.awake => {
                for _ in 0..luck.next(40) {
                    let space = luck.next(model.spaces.len() as u64) as usize;
                    model.step(space, luck.next(6) as usize);
                }
            }
            6 => {
                for _ in 0..luck.next(120) {
                    let row = 1000 + luck.next(1000) as i64;
                    let place = luck.next(places as u64) as usize;
                    model.ends.entry(row).or_insert(Ended { place, tries: 0 });
                }
                model.poke();
            }
            7 => {
                // Its own line is down for an hour, and they are as they were.
                let before: Vec<How> = model.places.iter().map(|p| p.how).collect();
                let directory = std::mem::replace(&mut model.directory, (false, 5));
                model.places.iter_mut().for_each(|p| p.how = How::Down);
                let then = model.now + HOUR_MS;
                model.goes_by(then);
                model.directory = directory;
                for (place, how) in model.places.iter_mut().zip(before) {
                    place.how = how;
                }
            }
            8 => {
                let at = luck.next(places as u64) as usize;
                model.places[at].how = ails(&mut luck);
            }
            9 => {
                let at = luck.next(places as u64) as usize;
                model.places[at].how = How::Well;
            }
            10 => {
                model.awake = !model.awake;
                if model.awake {
                    model.settled = false;
                    model.missed = (0..far).collect();
                    began = model.now;
                }
                model.poke();
            }
            _ => {
                model.thrifty = !model.thrifty;
                model.poke();
            }
        }
        model.works();
    }
    if !model.awake {
        model.awake = true;
        model.settled = false;
        model.missed = (0..far).collect();
        model.poke();
        began = model.now;
    }
    (model, began)
}

/// The same as `whatever_happened_everybody_hears_all_of_it_in_the_end`, with a
/// great many of everything.
#[test]
fn with_a_great_many_of_everything_all_is_told_and_then_it_is_quiet() {
    let all = crowd(110);
    let nights: u64 = std::env::var("NIGHTS").map_or(6, |n| n.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(0, |n| n.parse().unwrap());
    let mut wrong = Vec::new();
    for seed in from..from + nights {
        let (mut model, began) = great_night(seed, &all);
        model.heal();
        // Who writes elsewhere is asked for a day after a start, and no longer.
        let is_asked = model.now + 2 * HOUR_MS < began + 24 * HOUR_MS;
        let looks = model.looks;
        let (repos, ends) = model.left();
        let most = 120 + 2 * (repos.len() + ends.len()) as u64;
        let then = model.now + 9 * HOUR_MS;
        model.goes_by(then);
        if model.left() != (vec![], vec![]) {
            wrong.push(format!(
                "{seed}: left {:?}, next {:?}",
                model.left(),
                model.desk.next_ms()
            ));
        }
        if is_asked && !model.missed.is_empty() {
            wrong.push(format!("{seed}: not asked {:?}", model.missed));
        }
        if model.running {
            wrong.push(format!("{seed}: it still runs"));
        }
        if model.looks - looks > most {
            wrong.push(format!(
                "{seed}: {} looks and at most {most}",
                model.looks - looks
            ));
        }
        wrong.extend(model.wrong.iter().map(|line| format!("{seed}: {line}")));
    }
    eprintln!("{nights} great nights, {} wrong", wrong.len());
    wrong.truncate(20);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// As in `servers_that_have_failed_all_night_do_not_hold_up_a_quick_one`, but the
/// line of this server was down in the evening as well when somebody wrote, so
/// that word for the quick server has failed once too. This server starts anew,
/// and they write a line. Gives how long that was on its way, in milliseconds.
fn the_first_line_after(friends: usize, writers: usize, has_failed: bool) -> u64 {
    let mut model = Model::new(9);
    let quick = model.place("quick", 30);
    model.keepers.push(quick);
    let mine = model.repo(0);
    for n in 0..friends {
        let at = model.place(&format!("friend{n}"), 13_000);
        model.places[at].how = How::Down;
        model.keepers.push(at);
        let repo = model.repo(n + 1);
        model.writes(repo, false);
    }
    let all = crowd(writers);
    model.far = all
        .iter()
        .enumerate()
        .map(|(n, one)| (one.clone(), 1 + n % friends))
        .collect();
    if has_failed {
        model.places[quick].how = How::Down;
        model.writes(mine, false);
    }
    let then = model.now + 10 * HOUR_MS;
    model.goes_by(then);
    model.places[quick].how = How::Well;
    model.settled = false;
    model.poke();
    let then = model.now + 1000;
    model.goes_by(then);
    let began = model.now;
    model.writes(mine, false);
    while model.owed(mine).is_some() {
        let then = model.now + 100;
        model.goes_by(then);
    }
    model.now - began
}

/// Whoever writes a line right after a start is not kept waiting by boxes that are
/// off, whether or not what they wrote before had failed.
#[test]
fn the_first_line_after_a_start_waits_for_nobody_who_is_gone() {
    for writers in [0, 40] {
        for has_failed in [false, true] {
            for friends in [1, 2, 4, 10, 20] {
                let took_ms = the_first_line_after(friends, writers, has_failed);
                assert!(
                    took_ms <= 1000,
                    "{friends} gone, {writers} writers, failed before {has_failed}: {took_ms} ms"
                );
            }
        }
    }
}
