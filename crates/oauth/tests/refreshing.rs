//! The rules for refresh tokens, tried on a small world: a server, a client
//! whose programs share what they keep, a line that loses and delays what is
//! sent, a server that starts again or is put back from a copy, someone who
//! sends requests again that they saw go by, and a thief.
//!
//! Every run is made from its number alone, so one that fails can be run
//! again.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_oauth::session::{
    Look, RefreshBrought, Row, Seen, Verdict, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;
use std::collections::BTreeMap;

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// When every run begins, in microseconds since 1970.
const BEGAN: u64 = 1_798_000_000_000_000;
const ID: SessionId = SessionId::from_bytes([7; 16]);

/// The longest one trip over the line takes. A request and an answer that
/// each take this are just under the minute the rules allow for.
const SLOWEST: u64 = 29_900;

/// The same numbers from the same seed (splitmix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn between(&mut self, from: u64, to: u64) -> u64 {
        from + self.below(to - from + 1)
    }

    fn percent(&mut self, chance: u64) -> bool {
        self.below(100) < chance
    }

    fn one_of(&mut self, choices: &[u64]) -> u64 {
        choices[self.below(choices.len() as u64) as usize]
    }
}

/// What a client keeps of a session.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tokens {
    generation: u32,
    /// When the access token runs out.
    until: u64,
}

/// A refresh token on its way to the server.
#[derive(Clone, Copy, Debug)]
struct Refresh {
    /// The program that sent it, and which of its requests this is.
    program: usize,
    request: u64,
    generation: u32,
}

#[derive(Clone, Copy, Debug)]
enum Event {
    /// A program has something to ask the server.
    Wake(usize),
    /// A program refreshes without need.
    Force(usize),
    /// Every program of the honest client wakes at about the same time.
    Burst,
    RefreshArrives(Refresh),
    AnswerArrives(Refresh, Tokens),
    /// A program has waited long enough for its answer.
    GiveUp(usize, u64),
    AccessArrives(Tokens),
    /// A refresh that the server has had before arrives again, from someone
    /// without the key. It was made for the server's start of this number.
    SeenArrives(u32, u64),
    Restart,
}

/// How the thief goes about it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Thief {
    /// Runs the same program as the client, which refreshes when it has to.
    SameProgram,
    /// Comes at times that have nothing to do with the client's.
    OwnTime,
    /// Refreshes halfway between two refreshes of the client, and leaves
    /// what he gets unused until the client has come for it too.
    Patient,
}

/// Which rules the server goes by.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Rules {
    /// The ones that are built.
    Built,
    /// The minute runs from when the row moved, and not from each time the
    /// generation was given out.
    MinuteFromTheMove,
    /// A server that has just started takes a session it knows nothing of
    /// for one that has not moved lately.
    StartNotCounted,
    /// The row does not say which token was last brought. A client whose
    /// answer was lost is given the same generation again, and with it the
    /// one that someone else may have come for in its name.
    SameAgain,
    /// A token that is two generations old or more is taken for stolen,
    /// however lately it was used.
    OvertakenIsStolen,
}

/// How a run differs from others.
#[derive(Clone, Copy, Debug)]
struct Ways {
    /// How many programs of the client there are.
    programs: usize,
    /// How many trips in a hundred are lost, and how many are slow.
    lost: u64,
    slow: u64,
    /// The most time between one program's waking and another's.
    spread: u64,
    /// Whether the client is never idle, so that it refreshes on the dot.
    busy: bool,
    /// How often the server starts again, on average, and how many times in
    /// a hundred it is put back to an earlier state when it does.
    restarts: Option<u64>,
    put_back: u64,
    /// How many requests in a hundred are seen and sent again.
    seen_again: u64,
    /// How many answers in a hundred are followed by another refresh within
    /// seconds, though the new token has not run out.
    forced: u64,
    /// Whether an answer that comes late is kept in the place of a newer one.
    keeps_late: bool,
    rules: Rules,
}

struct World {
    ways: Ways,
    rng: Rng,
    now: u64,
    /// What is to happen, in order. The second number keeps two things at
    /// one time apart.
    ahead: BTreeMap<(u64, u64), Event>,
    count: u64,

    /// The server: the row, unless it was deleted, and what is remembered.
    generation: Option<u32>,
    brought: u32,
    seen: Seen,
    moved: Option<u64>,
    started: u64,
    starts: u64,
    /// What the row said after each write, the last one last: its generation
    /// and the one brought. A copy put back is one of the last few.
    written: Vec<(u32, u32)>,

    /// What each party keeps: the client, then the thief.
    kept: [Option<Tokens>; 2],
    /// The request each program waits on an answer to. The last is the
    /// thief's.
    waiting: Vec<Option<u64>>,
    thief: Option<Thief>,
    /// When the patient thief thinks the client will refresh next.
    expects: u64,

    /// Who ended the session, when, and what was said.
    ended: Option<(usize, u64, &'static str)>,
    told: Told,
    /// How many times the thief was given tokens.
    stolen: u64,
}

/// How often each of the rarer things happened, so that a test can say it
/// did.
#[derive(Clone, Copy, Debug, Default)]
struct Told {
    /// A token was taken again because the answer to it was never used, and
    /// another answer given.
    lost: u64,
    /// And because the answer was given out less than a minute before.
    crossed: u64,
    /// The row caught up with a token of a later generation.
    caught_up: u64,
    /// A proof used before would have ended the session.
    replayed: u64,
    /// A token was told to wait, since later ones may have overtaken it.
    overtaken: u64,
}

impl World {
    fn new(seed: u64, ways: Ways) -> World {
        let mut world = World {
            ways,
            rng: Rng(seed),
            now: 0,
            ahead: BTreeMap::new(),
            count: 0,
            generation: Some(1),
            brought: 0,
            seen: Seen::new(),
            moved: None,
            started: 0,
            starts: 0,
            written: vec![(1, 0)],
            kept: [
                Some(Tokens {
                    generation: 1,
                    until: 25 * MINUTE,
                }),
                None,
            ],
            waiting: vec![None; ways.programs + 1],
            thief: None,
            expects: 0,
            ended: None,
            told: Told::default(),
            stolen: 0,
        };
        world.after(0, Event::Burst);
        world.plan_restart();
        world
    }

    fn after(&mut self, wait: u64, event: Event) {
        self.count += 1;
        self.ahead.insert((self.now + wait, self.count), event);
    }

    fn plan_restart(&mut self) {
        if let Some(every) = self.ways.restarts {
            let wait = self.rng.between(1, 2 * every);
            self.after(wait, Event::Restart);
        }
    }

    /// The number of the thief's one program.
    fn thief_program(&self) -> usize {
        self.ways.programs
    }

    /// How long a trip takes, or `None` if what was sent is lost.
    fn trip(&mut self) -> Option<u64> {
        if self.rng.percent(self.ways.lost) {
            None
        } else if self.rng.percent(self.ways.slow) {
            Some(self.rng.between(300, SLOWEST))
        } else {
            Some(self.rng.between(5, 300))
        }
    }

    fn send(&mut self, event: Event) {
        if let Some(wait) = self.trip() {
            self.after(wait, event);
        }
    }

    /// Runs until `end`, or until the session is ended.
    fn run(&mut self, end: u64) {
        while let Some((&(at, count), &event)) = self.ahead.first_key_value() {
            if at > end || self.ended.is_some() {
                break;
            }
            self.ahead.remove(&(at, count));
            self.now = at;
            self.happen(event);
        }
        self.now = end;
    }

    fn happen(&mut self, event: Event) {
        match event {
            Event::Burst => {
                for program in 0..self.ways.programs {
                    let wait = self.rng.between(0, self.ways.spread);
                    self.after(wait, Event::Wake(program));
                }
                if !self.ways.busy {
                    let wait = self.rng.between(MINUTE, 40 * MINUTE);
                    self.after(wait, Event::Burst);
                }
            }
            Event::Wake(program) => self.wake(program, false),
            Event::Force(program) => self.wake(program, true),
            Event::RefreshArrives(refresh) => self.refresh_arrives(refresh),
            Event::AnswerArrives(refresh, tokens) => {
                // An answer that comes after its program gave up is lost.
                if self.waiting[refresh.program] == Some(refresh.request) {
                    self.waiting[refresh.program] = None;
                    self.answered(refresh.program, tokens);
                }
            }
            Event::GiveUp(program, request) => {
                if self.waiting[program] == Some(request) {
                    self.waiting[program] = None;
                    self.wake(program, false);
                }
            }
            Event::AccessArrives(tokens) => {
                if self.generation.is_some() && self.now < tokens.until {
                    self.seen.note(ID, tokens.generation);
                }
            }
            Event::SeenArrives(generation, start) => {
                // The nonces of an earlier start are refused before any of
                // this is looked at.
                if start == self.starts {
                    let who = self.waiting.len();
                    let _ = self.judge(who, generation, true);
                }
            }
            Event::Restart => {
                self.seen = Seen::new();
                self.moved = None;
                self.started = self.now;
                self.starts += 1;
                if self.rng.percent(self.ways.put_back) && self.generation.is_some() {
                    let back = self.rng.below(5) as usize;
                    let left = self.written.len().saturating_sub(back).max(1);
                    self.written.truncate(left);
                    let (generation, brought) = self.written[left - 1];
                    self.generation = Some(generation);
                    self.brought = brought;
                }
                self.plan_restart();
            }
        }
    }

    /// A program looks at what is kept, and refreshes if the access token
    /// is about to run out. Otherwise it uses it.
    fn wake(&mut self, program: usize, force: bool) {
        if self.waiting[program].is_some() {
            return;
        }
        let is_thief = program == self.thief_program();
        let Some(tokens) = self.kept[usize::from(is_thief)] else {
            return;
        };
        let early = self.rng.between(10 * SECOND, 40 * SECOND);
        let early = if is_thief && self.thief != Some(Thief::SameProgram) {
            // This one refreshes whenever he comes.
            DAY
        } else {
            early
        };
        if self.now + early < tokens.until && !force {
            self.send(Event::AccessArrives(tokens));
            if self.ways.busy {
                let wait = tokens.until - early - self.now;
                self.after(wait, Event::Wake(program));
            }
            return;
        }
        self.count += 1;
        let request = self.count;
        self.waiting[program] = Some(request);
        self.send(Event::RefreshArrives(Refresh {
            program,
            request,
            generation: tokens.generation,
        }));
        let patience = self.rng.between(10 * SECOND, MINUTE);
        self.after(patience, Event::GiveUp(program, request));
    }

    /// A program has new tokens. It keeps them, over whatever is there unless
    /// it is one that looks, and goes on with what it was about.
    fn answered(&mut self, program: usize, tokens: Tokens) {
        let is_thief = program == self.thief_program();
        let kept = &mut self.kept[usize::from(is_thief)];
        let newer = kept.is_some_and(|there| there.generation > tokens.generation);
        if self.ways.keeps_late || !newer {
            *kept = Some(tokens);
        }
        if self.rng.percent(self.ways.forced) {
            let wait = self.rng.between(0, 20 * SECOND);
            self.after(wait, Event::Force(program));
        }
        match self.thief.filter(|_| is_thief) {
            None | Some(Thief::SameProgram) => {
                self.send(Event::AccessArrives(tokens));
                if self.ways.busy {
                    let wait = (tokens.until - self.now).saturating_sub(30 * SECOND);
                    self.after(wait, Event::Wake(program));
                }
            }
            Some(Thief::OwnTime) => {
                self.send(Event::AccessArrives(tokens));
                let wait = self.rng.between(MINUTE, 50 * MINUTE);
                self.after(wait, Event::Wake(program));
            }
            Some(Thief::Patient) => {
                // Once the client must have come for it, it can be used, and
                // the next is fetched halfway to the client's next coming.
                let used = self.expects + 4 * MINUTE;
                self.after(used - self.now, Event::AccessArrives(tokens));
                self.expects += 25 * MINUTE - 25 * SECOND;
                let next = self.expects - 12 * MINUTE;
                self.after(next - self.now, Event::Wake(program));
            }
        }
    }

    fn refresh_arrives(&mut self, refresh: Refresh) {
        if self.rng.percent(self.ways.seen_again) {
            // For as long as the proof's nonce is taken, about.
            let wait = self.rng.between(0, 3 * MINUTE);
            self.after(wait, Event::SeenArrives(refresh.generation, self.starts));
        }
        if let Some(tokens) = self.judge(refresh.program, refresh.generation, false) {
            self.stolen += u64::from(refresh.program == self.thief_program());
            self.send(Event::AnswerArrives(refresh, tokens));
        }
    }

    /// The server judges a refresh token, writes what it is told to, and
    /// answers. What a stranger is answered goes nowhere.
    fn judge(&mut self, who: usize, generation: u32, replayed_proof: bool) -> Option<Tokens> {
        let row = Row {
            client_id: "client",
            jkt: Some("key"),
            redirect_uri: None,
            challenge: None,
            refreshes: true,
            generation: self.generation?,
            brought: self.brought,
            created: BEGAN,
            refreshed: BEGAN,
            expires: session_end(BEGAN, false),
            key_checked: None,
        };
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation,
            replayed_proof,
            look: Look::Nothing,
        };
        let now_ms = self.now - self.started;
        let mut recall = self.seen.recall(&ID, now_ms);
        let since_moved = self.moved.map(|moved| now_ms - moved);
        recall.given_ago = match (self.ways.rules, since_moved) {
            (Rules::MinuteFromTheMove, Some(moved)) => moved,
            (Rules::StartNotCounted, None) => u64::MAX,
            _ => recall.given_ago,
        };
        if self.ways.rules == Rules::OvertakenIsStolen {
            recall.brought_ago = u64::MAX;
        }
        let now = BEGAN + self.now * 1000;
        let grant = match judge_refresh(&row, &brought, recall, true, now) {
            Verdict::Move(mut change, mut grant) => {
                assert!(change.generation > row.generation);
                assert!(!replayed_proof);
                self.told.caught_up += u64::from(generation > row.generation);
                let again = generation < row.generation;
                self.told.lost += u64::from(again);
                if again && self.ways.rules == Rules::SameAgain {
                    change.generation = row.generation;
                    grant.generation = row.generation;
                }
                self.generation = Some(change.generation);
                self.brought = change.brought;
                self.written.push((change.generation, change.brought));
                self.moved = Some(now_ms);
                grant
            }
            Verdict::Again(grant) => {
                self.told.crossed += 1;
                grant
            }
            Verdict::End(why) => {
                self.generation = None;
                self.seen.forget(&ID);
                self.ended = Some((who, self.now, why));
                return None;
            }
            Verdict::Replayed if replayed_proof => {
                self.told.replayed += 1;
                return None;
            }
            // Its program hears nothing it can use, and goes on with what is
            // kept when it next wakes.
            Verdict::Overtaken => {
                assert!(!replayed_proof);
                self.told.overtaken += 1;
                return None;
            }
            other => panic!("{other:?}"),
        };
        self.seen.gave(ID, grant.generation, self.brought, now_ms);
        Some(Tokens {
            generation: grant.generation,
            until: self.now + grant.expires_in() * SECOND,
        })
    }

    /// The thief has a copy of `tokens`, and first comes `wait` later.
    fn steal(&mut self, thief: Thief, tokens: Tokens, wait: u64) {
        self.kept[1] = Some(tokens);
        self.thief = Some(thief);
        self.expects = tokens.until - 25 * SECOND;
        let program = self.thief_program();
        self.after(wait, Event::Wake(program));
    }

    /// What the client keeps now.
    fn tokens(&self) -> Tokens {
        self.kept[0].unwrap()
    }
}

/// The ways of an honest run, all of them different.
fn rough_ways(seed: u64) -> Ways {
    let mut rng = Rng(seed ^ 0x7761_7973);
    Ways {
        programs: rng.between(1, 6) as usize,
        lost: rng.one_of(&[0, 5, 30, 60]),
        slow: rng.one_of(&[0, 10, 80]),
        spread: rng.one_of(&[0, 100, 5 * SECOND, 59 * SECOND]),
        busy: rng.percent(30),
        restarts: match rng.one_of(&[0, 0, 2 * MINUTE, HOUR, 6 * HOUR]) {
            0 => None,
            every => Some(every),
        },
        put_back: rng.one_of(&[0, 0, 50]),
        seen_again: rng.one_of(&[0, 30]),
        forced: 0,
        keeps_late: true,
        rules: Rules::Built,
    }
}

/// A client with one program on a good line, and a server that stays up.
const QUIET: Ways = Ways {
    programs: 1,
    lost: 0,
    slow: 0,
    spread: 0,
    busy: true,
    restarts: None,
    put_back: 0,
    seen_again: 0,
    forced: 0,
    keeps_late: true,
    rules: Rules::Built,
};

/// Runs half a day of each of 4,000 rough ways. Returns how many clients
/// were signed out, and how often everything else happened.
fn half_a_day_each(change: impl Fn(&mut Ways)) -> (u64, Told) {
    let mut signed_out = 0;
    let mut told = Told::default();
    for seed in 0..4000 {
        let mut ways = rough_ways(seed);
        change(&mut ways);
        let mut world = World::new(seed, ways);
        world.run(12 * HOUR);
        signed_out += u64::from(world.ended.is_some());
        told.lost += world.told.lost;
        told.crossed += world.told.crossed;
        told.caught_up += world.told.caught_up;
        told.replayed += world.told.replayed;
        told.overtaken += world.told.overtaken;
    }
    (signed_out, told)
}

#[test]
fn nobody_is_signed_out_by_lost_answers_overlaps_restarts_copies_or_requests_sent_again() {
    let (signed_out, told) = half_a_day_each(|_| ());
    assert_eq!(signed_out, 0);
    // And every one of those did happen, thousands of times.
    let least = told.lost.min(told.crossed).min(told.replayed);
    assert!(least > 5000 && told.caught_up > 1000, "{told:?}");
}

#[test]
fn the_minute_has_to_run_from_each_answer_and_the_servers_start_has_to_count() {
    // The rules as they were first thought of, on the same runs.
    for rules in [Rules::MinuteFromTheMove, Rules::StartNotCounted] {
        let (signed_out, _) = half_a_day_each(|ways| ways.rules = rules);
        assert!(signed_out > 100, "{rules:?}: {signed_out}");
    }
}

#[test]
fn an_answer_lost_and_a_retry_that_crosses_another_do_not_sign_anyone_out() {
    // The shortest way to see why the minute runs from each answer. The row
    // moves to 2 and the answer is lost. Fifty seconds on, one program asks,
    // is given 2 and uses it. Another had asked just before, on a slower
    // line, and is heard twenty seconds after that.
    for (rules, kept) in [(Rules::Built, true), (Rules::MinuteFromTheMove, false)] {
        let mut world = World::new(0, Ways { rules, ..QUIET });
        world.ahead.clear();
        for (at, signed_in) in [(0, true), (50 * SECOND, true), (70 * SECOND, kept)] {
            world.now = at;
            assert_eq!(world.judge(0, 1, false).is_some(), signed_in, "{rules:?}");
            world.seen.note(ID, if at == 0 { 1 } else { 2 });
        }
    }
}

/// A third refresh, sent before the first two and heard after both, is two
/// generations old. One that three overtook is three, and so on.
#[test]
fn refreshing_several_times_within_the_minute_signs_nobody_out() {
    for forced in [1, 20] {
        let ways = |rules| {
            half_a_day_each(|ways| {
                ways.forced = forced;
                ways.keeps_late = false;
                ways.rules = rules;
            })
        };
        let (signed_out, told) = ways(Rules::Built);
        assert_eq!(signed_out, 0, "{forced}");
        assert!(told.overtaken > 50, "{forced}: {told:?}");
        // What it would be if they were taken for stolen.
        let (signed_out, _) = ways(Rules::OvertakenIsStolen);
        assert!(signed_out > 50, "{forced}: {signed_out}");
    }
}

/// What the rules do not forgive an honest client: that of two answers it keeps
/// the older one, because that came later. By the time it brings what it kept,
/// the newer has been used.
#[test]
fn an_older_answer_kept_in_the_place_of_a_newer_one_can_still_sign_someone_out() {
    let (signed_out, _) = half_a_day_each(|ways| ways.forced = 1);
    assert!((1..100).contains(&signed_out), "{signed_out}");
}

/// Steals a copy of what the client keeps in 500 runs, `later` after it was
/// kept, and gives each five days. Returns how many minutes each session
/// went on after the thief first came, shortest first, and the most times a
/// thief was given tokens.
fn thefts(rules: Rules, thief: Thief, busy: bool, later: u64) -> (Vec<u64>, u64) {
    let mut minutes = vec![];
    let mut most = 0;
    for seed in 0..500 {
        let mut world = World::new(
            seed,
            Ways {
                busy,
                rules,
                ..QUIET
            },
        );
        // Just after the client has been given new tokens.
        let mut at = HOUR;
        world.run(at);
        let before = world.tokens();
        while world.tokens() == before {
            at += SECOND;
            world.run(at);
        }
        let tokens = world.tokens();
        world.run(at + later);
        let wait = match thief {
            Thief::Patient => tokens.until - 25 * SECOND - 12 * MINUTE - world.now,
            _ => world.rng.below(20 * MINUTE),
        };
        world.steal(thief, tokens, wait);
        let came = world.now + wait;
        world.run(came + 5 * DAY);
        let ended = world.ended.map_or(came + 5 * DAY, |(_, at, _)| at);
        minutes.push((ended - came) / MINUTE);
        most = most.max(world.stolen);
    }
    minutes.sort_unstable();
    (minutes, most)
}

#[test]
fn a_thief_with_an_old_refresh_token_and_the_key_ends_the_session_and_gets_nothing() {
    // One generation old and used, or two and more: 26 minutes later the
    // client has refreshed once, and is using what it got.
    for later in [26 * MINUTE, 52 * MINUTE, DAY] {
        for thief in [Thief::SameProgram, Thief::OwnTime] {
            let (minutes, most) = thefts(Rules::Built, thief, true, later);
            assert_eq!(minutes.last(), Some(&0), "{later}");
            assert_eq!(most, 0);
        }
    }
}

#[test]
fn a_thief_with_the_tokens_of_the_moment_is_caught_within_a_few_refreshes() {
    for busy in [true, false] {
        let (minutes, most) = thefts(Rules::Built, Thief::OwnTime, busy, 0);
        assert!(minutes[250] < 30, "{}", minutes[250]);
        assert!(minutes[499] < 2 * 60, "{}", minutes[499]);
        assert!(most < 10, "{most}");
    }
}

/// One who refreshes so often that the client's token always seems to have been
/// overtaken just now. The client is told to come later, and not for long.
#[test]
fn a_thief_who_refreshes_all_the_time_is_caught_within_ten_minutes() {
    for every in [SECOND, 10 * SECOND, 59 * SECOND] {
        let mut world = World::new(0, QUIET);
        world.ahead.clear();
        world.now = HOUR;
        // Both have the same token, and he is the first to bring it. Each time
        // he comes with the one from before as well, so that it was given just
        // now. The client comes every second once he is two ahead.
        let theirs = 1;
        let (mut before, mut his) = (theirs, theirs);
        while world.ended.is_none() {
            let since = world.now - HOUR;
            if since.is_multiple_of(every) {
                world.judge(1, before, false).unwrap();
                let got = world.judge(1, his, false).unwrap();
                (before, his) = (his, got.generation);
                world.seen.note(ID, his);
            }
            if since >= every {
                assert_eq!(world.judge(0, theirs, false), None, "{since}");
            }
            assert!(since < 10 * MINUTE, "{every}");
            world.now += SECOND;
        }
        assert_eq!(world.ended.unwrap().0, 0);
        assert!(world.told.overtaken > 0, "{every}");
    }
}

/// One who fetches tokens halfway between two refreshes of the client, and
/// waits to use them. To the server the client's own refresh then looks like
/// one whose first answer was lost, so it is taken. But the client is given
/// a generation past the thief's, and his is known for old when he next
/// comes.
#[test]
fn a_thief_who_waits_for_the_client_each_time_is_caught_when_he_comes_again() {
    let (minutes, most) = thefts(Rules::Built, Thief::Patient, true, 0);
    assert!(minutes[499] < 30, "{}", minutes[499]);
    assert_eq!(most, 1);
    // What it would be if the client were given his.
    let (minutes, _) = thefts(Rules::SameAgain, Thief::Patient, true, 0);
    assert!(minutes[250] > 12 * 60, "{}", minutes[250]);
}

/// What the rules give up. It needs the key as well as the token, which a
/// browser does not let out.
#[test]
fn a_thief_in_step_with_the_client_goes_unnoticed_for_long() {
    // The same program on the same tokens refreshes at the same moments, so
    // it stays within the minute without trying to, for as long as neither
    // is ever idle.
    let (minutes, _) = thefts(Rules::Built, Thief::SameProgram, true, 0);
    assert!(minutes[250] > 3 * 60, "{}", minutes[250]);
}
