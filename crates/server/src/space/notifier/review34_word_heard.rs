//! A server that hears of every write to its store, those to public repos too, and
//! wakes its thread only if there is news in it: in whatever state the desk is, what
//! is no news any more wakes it no second time, and what has come unsaid is told in
//! the end with nobody saying so.

use super::*;

/// How many commits to public repos it hears of one after the other.
const HEARD: u64 = 100;

/// How many looks they may come to. Two are what something new makes. When more ends
/// of registrations are owed than there is room for, one of them takes the place of
/// a repo at the same server that there is room for, and that is news again with the
/// next commit: once for each place that is left there, and sixteen are all it has.
const FEW: u64 = 20;

impl Model {
    /// As [`super::super::Notifier::is_news`], and its poke.
    fn heard(&mut self) -> bool {
        let is_news = if !self.awake {
            self.running
        } else if !self.settled || self.desk.is_to_ask() {
            true
        } else {
            let repos = (0..self.repos.len()).filter_map(|n| self.owed(n));
            let ends = self.ends.keys().filter_map(|row| self.end(*row));
            let owed: Vec<Owed> = repos.chain(ends).collect();
            let now = self.now;
            owed.iter().any(|owed| self.desk.is_news(owed, now))
        };
        if is_news {
            self.poke();
        }
        is_news
    }

    /// Somebody writes in a repo here by a command, and nobody says so.
    fn brings(&mut self, n: usize) {
        self.repos[n].rev += 1 + self.luck.next(3);
        self.repos[n].tries = 0;
        self.since.entry(n).or_insert(self.now);
    }

    /// Whether something is on its way that has changed since it went, which is
    /// news for as long as it is.
    fn has_stale(&self) -> bool {
        self.flights.iter().any(|flight| match &flight.task {
            Task::Owed(Owed::Repo { repo, rev: at, .. }) => {
                self.repos[*repo as usize].rev != number(*at)
            }
            _ => false,
        })
    }
}

/// What came of the nights: how many hearings there were, the most looks that a
/// hundred of them in a row came to with nothing new in the store, and what was wrong.
#[derive(Debug, Default)]
struct Heard {
    hearings: u64,
    most: u64,
    wrong: Vec<String>,
}

/// One night of a server to whose store only commands write what others are to be
/// told, which it hears of with the next commit.
fn hears(seed: u64, all: &[FarWriter], heard: &mut Heard) -> Model {
    let mut model = night(seed, all);
    let mut luck = Luck(seed ^ 0x3434);
    let places = model.places.len() as u64;
    for step in 0..150 {
        let ms = match luck.next(4) {
            0 => luck.next(3 * HOUR_MS),
            1 => luck.next(5 * MINUTE_MS),
            _ => luck.next(3000),
        };
        let then = model.now + ms;
        model.goes_by(then);
        match luck.next(12) {
            0..5 if !model.repos.is_empty() && model.awake => {
                for _ in 0..[1, 1, 3, 40][luck.next(4) as usize] {
                    let repo = luck.next(model.repos.len() as u64) as usize;
                    model.brings(repo);
                }
            }
            5 => {
                let at = luck.next(places) as usize;
                model.places[at].how = ails(&mut luck);
            }
            6 => {
                let at = luck.next(places) as usize;
                model.places[at].how = How::Well;
            }
            7 => model.directory = (luck.one_in(2), [5, 700, 9000][luck.next(3) as usize]),
            8 => {
                model.awake = !model.awake;
                model.settled &= !model.awake;
            }
            9 => model.thrifty = !model.thrifty,
            10 => {
                let by = luck.next(20 * HOUR_MS) * 1000;
                model.wall = if luck.one_in(2) {
                    model.wall + by
                } else {
                    model.wall.saturating_sub(by)
                };
            }
            // A look at the store fails, and it lets go of everything.
            _ if model.flights.is_empty() => model.desk.stop(),
            _ => {}
        }
        // One commit after the other to the public repos of this server, in the same
        // moment, with nothing in the store that was not there.
        let looks = model.looks;
        for _ in 0..HEARD {
            model.heard();
            model.works();
        }
        heard.hearings += HEARD;
        let looked = model.looks - looks;
        // Writes to public repos are closed too while it sleeps, so none is heard of.
        let has_none = !model.awake && !model.flights.is_empty();
        if !model.has_stale() && !has_none {
            heard.most = heard.most.max(looked);
            if looked > FEW {
                heard.wrong.push(format!(
                    "{seed}, {step}: {looked} looks for {HEARD} commits, awake {}, thrifty {}, \
                     {} on their way",
                    model.awake,
                    model.thrifty,
                    model.flights.len()
                ));
            }
        }
    }
    model
}

#[test]
fn what_is_no_news_wakes_nobody_twice_and_what_came_unsaid_is_told() {
    let all = crowd(40);
    let nights: u64 = std::env::var("NIGHTS").map_or(10, |n| n.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(3400, |n| n.parse().unwrap());
    let mut heard = Heard::default();
    for seed in from..from + nights {
        let mut model = hears(seed, &all, &mut heard);
        if !model.awake {
            model.awake = true;
            model.settled = false;
        }
        // Everybody is well, and the last commit of the night is heard of.
        model.heal();
        model.heard();
        let then = model.now + 9 * HOUR_MS;
        model.goes_by(then);
        let (repos, ends) = model.left();
        if !repos.is_empty() || !ends.is_empty() {
            let next = model.desk.next_ms();
            heard.wrong.push(format!(
                "{seed}: nobody hears of {repos:?} and {ends:?}, and it looks again in {next:?}"
            ));
        }
        let wrong = model.wrong.iter().map(|line| format!("{seed}: {line}"));
        heard.wrong.extend(wrong);
    }
    eprintln!(
        "{nights} nights, {} commits heard of, {} looks at the most for {HEARD} of them, {} wrong",
        heard.hearings,
        heard.most,
        heard.wrong.len()
    );
    heard.wrong.truncate(12);
    assert!(heard.wrong.is_empty(), "{:#?}", heard.wrong);
}
