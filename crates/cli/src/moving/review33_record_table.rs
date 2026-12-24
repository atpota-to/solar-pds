//! The whole table of what can be of a space at two servers, and the one rule of
//! [`super::same`] held against it by whoever knows how it came to that.
//!
//! A space is played through at three servers: this one, another, and a third.
//! Every thing that the account does to it is an event with a number, and each
//! server's copy of the space knows which it has seen, of the settings and of
//! the repo. That is the truth, and the rule is told nothing of it: it is given
//! the two sides and the row that the commands would have kept, by what
//! `arriving.rs` and `leaving.rs` do, played after here step by step, with
//! [`way`], [`same_now`] and [`half_sent`] themselves.
//!
//! Held is, of each decision that asks nobody:
//!
//! - *lost*: what is replaced or deleted has been seen by what takes its place;
//! - *untrue*: what is left as the older of the two has been seen by the other;
//! - *mixed*: what is here afterwards is what one of the two had, and not the
//!   settings of the one with the repo of the other, but where the repo here was
//!   let go of with something in it that did not go along;
//! - *needless*: whoever moves back and forth by these commands alone, and
//!   gives no flag, is asked nothing, since each of the two then knows of all
//!   that the other has.
//!
//! `cargo test -p solarpds review33_record -- --nocapture` prints the table.
//! `REVIEW33_STEPS` says how many steps the histories have, which take longer by
//! the step. With `REVIEW33_MENDED` set the commands are played as if what is
//! found without it had been mended, each in the smallest way, to see that this is
//! enough and what is left to find besides: see [`is_mended`].

use super::same::{Going, Repo, Side, Way, half_sent, same_now, way};
use solarpds_store::space::{SameAt, Settings, nothing_written};
use solarpds_syntax::Tid;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// The servers: this one, another, and a third.
const HERE: usize = 0;
const OTHER: usize = 1;
const THIRD: usize = 2;

/// Their addresses, as an identity names them.
const ADDRESS: [&str; 3] = [
    "https://here.test",
    "https://other.test",
    "https://third.test",
];

/// The account's own space at a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Own {
    /// It never was there, or was let go of.
    Not,
    /// It was deleted there, and the server knows that.
    Deleted,
    /// It is there, with these members, a bit for each.
    Live(u32),
}

/// What a server has of the space, and what that has seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Copy {
    /// The space itself; of somebody else's always `Not`.
    own: Own,
    /// The events that the settings have seen.
    own_seen: u64,
    /// The revision of the account's repo, and its records, a bit for each.
    repo: Option<(u64, u32)>,
    /// The events that the repo has seen.
    repo_seen: u64,
}

impl Copy {
    /// Nothing at all.
    const NONE: Copy = Copy {
        own: Own::Not,
        own_seen: 0,
        repo: None,
        repo_seen: 0,
    };

    /// The settings and the records, without where the repo stands and what it has
    /// seen: no repo is as good as one with nothing in it.
    fn has(&self) -> (Option<u32>, u32) {
        let own = match self.own {
            Own::Live(members) => Some(members),
            Own::Not | Own::Deleted => None,
        };
        (own, self.records())
    }

    fn records(&self) -> u32 {
        self.repo.map_or(0, |(_, records)| records)
    }

    fn is_live(&self) -> bool {
        matches!(self.own, Own::Live(_))
    }
}

/// A digest that stands for these bits; none is that of nothing.
fn digest(bits: u32) -> [u8; 32] {
    if bits == 0 {
        return nothing_written();
    }
    let mut digest = [0x5a; 32];
    for (to, from) in digest.iter_mut().zip(bits.to_be_bytes()) {
        *to = from;
    }
    digest
}

/// What the account does in the space where it lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    /// Writes a record.
    Write,
    /// Deletes the one it wrote last.
    Unwrite,
    /// Lets somebody in.
    LetIn,
    /// Takes out who was let in last.
    TakeOut,
    /// Deletes the space.
    Delete,
    /// Makes the space, or makes it anew.
    Make,
}

/// What the owner says when it is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    Replace,
    Leave,
}

/// Where a run is cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// It is not.
    No,
    /// Once the settings are kept, and before the repo.
    Settings,
    /// Once the repo is there, and before that is kept.
    Repo,
}

/// One step of a history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Do(Act),
    /// `move-in`, run here.
    In(Says),
    /// `move-in` that is cut off, and given up: the account stays where it is.
    InCut(Cut, Says),
    /// `move-in` that is cut off, and is run again with `--leave-space`.
    InCutLeaving(Cut, Says),
    /// `move-in` with `--leave-space`.
    InLeaving,
    /// `move-out` to a server.
    Out(usize, Says),
    /// `move-out` that is cut off, and given up: the account stays here.
    OutCut(usize, Cut),
    /// `move-out` that is done but for letting go of the space.
    OutKept(usize, Says),
    /// `move-out` to a server that does not take a deletion, or one that was cut off
    /// before that, and is finished by a second run.
    OutUndeleted(usize),
    /// `move-out`, with `--leave-space`.
    OutLeaving(usize),
    /// Another tool, which takes no spaces along, or does.
    Tool(usize, bool),
    /// A copy is made of a server's store, or it is put back from that.
    Save(usize),
    PutBack(usize),
}

impl Step {
    /// What kind of a move it is, if it is one, without what the owner said.
    fn kind(&self) -> Option<String> {
        let is = match self {
            Step::Do(_) => return None,
            Step::In(_) => "In".to_owned(),
            Step::InCut(cut, _) => format!("In, cut after {cut:?}"),
            Step::InCutLeaving(cut, _) => format!("In, cut after {cut:?}, and then left"),
            Step::Out(to, _) => format!("Out {to}"),
            step => format!("{step:?}"),
        };
        Some(is)
    }
}

/// A space, whoever's it is, at the three servers.
#[derive(Debug, Clone)]
struct World {
    /// Whether it is the account's own.
    is_own: bool,
    at: [Copy; 3],
    /// Where the account is active.
    home: usize,
    /// The row of `same_at` here.
    row: Option<SameAt>,
    /// How often a server has given a revision.
    clock: u64,
    /// How many events there have been.
    events: u32,
    /// How many records and members there have been, so that each is its own.
    given: u32,
    /// The events that brought each of the records and the members.
    came: Vec<u64>,
    /// The events that made the space, and those that deleted it.
    makes: u64,
    deletes: u64,
    saved: [Option<(Copy, Option<SameAt>)>; 3],
    /// Whether every move until now was by these commands with no flag, went
    /// through, and nothing was put back.
    plain: bool,
    /// What is wrong, by kind.
    wrong: Vec<(&'static str, String)>,
    /// How often the owner was asked, and how often by what only a whole history
    /// could have told.
    asked: [usize; 2],
}

/// Whether what is known to be wrong is to be thought of as mended:
///
/// - a space of the account's own that is not here, and in which nothing is
///   written, is one of which nothing is here;
/// - the row of half a copy that takes the place of what the other server has not
///   seen does not say that it has;
/// - what was known is forgotten before anything is sent that takes the place of
///   what the other server has, until all of it is there;
/// - settings that are brought alone are kept as what is the same in one go;
/// - no other tool takes spaces along, and nobody makes a space anew that was
///   deleted, since what comes of both of those is for [`way`] itself.
fn is_mended() -> bool {
    static MENDED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MENDED.get_or_init(|| std::env::var("REVIEW33_MENDED").is_ok())
}

impl World {
    fn new(is_own: bool, home: usize) -> World {
        World {
            is_own,
            at: [Copy::NONE; 3],
            home,
            row: None,
            clock: 10,
            events: 0,
            given: 0,
            came: Vec::new(),
            makes: 0,
            deletes: 0,
            saved: [const { None }; 3],
            plain: true,
            wrong: Vec::new(),
            asked: [0; 2],
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// The highest of these bits.
    fn last(bits: u32) -> u32 {
        bits.checked_ilog2().map_or(0, |n| 1 << n)
    }

    /// Something is done to the space where the account lives; `None` if that
    /// cannot be done.
    fn act(&mut self, act: Act) -> Option<()> {
        let event = 1u64.checked_shl(self.events)?;
        let new = 1u32.checked_shl(self.given)?;
        let rev = self.tick();
        let copy = &mut self.at[self.home];
        let writable = !self.is_own || copy.is_live();
        match act {
            Act::Write if writable => {
                copy.repo = Some((rev, copy.records() | new));
                copy.repo_seen |= event;
                self.given += 1;
                self.came.push(event);
            }
            Act::Unwrite if writable && copy.records() != 0 => {
                let records = copy.records();
                copy.repo = Some((rev, records & !World::last(records)));
                copy.repo_seen |= event;
            }
            Act::LetIn => {
                let Own::Live(members) = copy.own else {
                    return None;
                };
                copy.own = Own::Live(members | new);
                copy.own_seen |= event;
                self.given += 1;
                self.came.push(event);
            }
            Act::TakeOut => match copy.own {
                Own::Live(members) if members != 0 => {
                    copy.own = Own::Live(members & !World::last(members));
                    copy.own_seen |= event;
                }
                _ => return None,
            },
            Act::Delete if copy.is_live() => {
                copy.own = Own::Deleted;
                copy.repo = copy
                    .repo
                    .map(|(was, records)| (if records == 0 { was } else { rev }, 0));
                copy.own_seen |= event;
                copy.repo_seen |= event;
                self.deletes |= event;
            }
            Act::Make if self.is_own && !copy.is_live() => {
                copy.own = Own::Live(0);
                copy.repo = copy
                    .repo
                    .map(|(was, records)| (if records == 0 { was } else { rev }, 0));
                copy.own_seen |= event;
                copy.repo_seen |= event;
                self.makes |= event;
                if self.home == HERE {
                    self.row = None;
                }
            }
            _ => return None,
        }
        self.events += 1;
        Some(())
    }

    /// What this server has, as [`Side::here`] gives it: of a space that is known to
    /// be deleted no repo is told.
    fn here(&self) -> Side {
        let copy = &self.at[HERE];
        let settings = match copy.own {
            Own::Not => Settings::Not,
            Own::Deleted => Settings::Deleted,
            Own::Live(members) => Settings::Live(digest(members | 1 << 31)),
        };
        let hidden = is_mended() && self.is_own && copy.own == Own::Not && copy.records() == 0;
        let repo = copy.repo.filter(|_| copy.own != Own::Deleted && !hidden);
        Side {
            settings,
            repo: repo.map(|(rev, records)| Repo {
                rev: Tid::from_parts(rev, 0).expect("a revision"),
                all: digest(records),
                written: Some(digest(records)),
            }),
        }
    }

    /// What another server says that it has, as `side_there` gives it.
    fn there(&self, at: usize) -> Side {
        let copy = &self.at[at];
        let settings = match copy.own {
            _ if !self.is_own => Settings::Not,
            Own::Live(members) => Settings::Live(digest(members | 1 << 31)),
            Own::Not | Own::Deleted => Settings::Deleted,
        };
        let gone = settings == Settings::Deleted;
        let repo = copy.repo.filter(|(_, records)| !gone || *records != 0);
        let head = repo.map(|(rev, records)| {
            let rev = Tid::from_parts(rev, 0).expect("a revision");
            (rev, digest(records))
        });
        Side::there(settings, head)
    }

    /// Whether nothing is lost of what `one` has if what `by` has takes its place, of
    /// the settings and of the repo: nothing is there of which `by` never heard,
    /// and nothing comes back that `one` has deleted.
    fn seen(&self, one: usize, by: usize) -> (bool, bool) {
        let (one, by) = (&self.at[one], &self.at[by]);
        if self.is_own && one.own == Own::Not && one.records() == 0 {
            // There is nothing of it, and nobody there is told any more why.
            return (true, true);
        }
        let others = by.has().0.unwrap_or(0);
        let own = match one.own {
            // What was let go of was not deleted.
            Own::Not => true,
            Own::Live(members) => self.keeps((members, one.own_seen), (others, by.own_seen)),
            // By whom the space is still there may never have heard of that.
            Own::Deleted => {
                !by.is_live()
                    || one.own_seen & by.own_seen & self.makes == 0
                    || one.own_seen & !by.own_seen & self.deletes == 0
            }
        };
        let repo = self.keeps((one.records(), one.repo_seen), (by.records(), by.repo_seen));
        (own, repo)
    }

    /// Whether nothing is lost if these things take the place of those, each with
    /// the events that whoever has them has seen.
    fn keeps(
        &self,
        (those, seen_by_those): (u32, u64),
        (these, seen_by_these): (u32, u64),
    ) -> bool {
        self.came.iter().enumerate().all(|(n, event)| {
            let is_in = |things: u32| things & (1 << n) != 0;
            match (is_in(those), is_in(these)) {
                (true, false) => seen_by_these & event != 0,
                (false, true) => seen_by_those & event == 0,
                _ => true,
            }
        })
    }

    /// Whether whoever knows the whole history can say which of the two is the
    /// later, or that they are the same.
    fn is_clear(&self, other: usize) -> bool {
        let all = |(own, repo): (bool, bool)| own && repo;
        all(self.seen(HERE, other)) || all(self.seen(other, HERE))
    }

    /// Something is wrong.
    fn is_wrong(&mut self, kind: &'static str, why: &str, other: usize) {
        let mut told = String::new();
        _ = write!(
            told,
            "{why}: here {:?}, at {} {:?}, the row {}",
            self.at[HERE],
            ADDRESS[other],
            self.at[other],
            row(self.row.as_ref())
        );
        self.wrong.push((kind, told));
    }

    /// The owner is asked.
    fn ask(&mut self, other: usize) {
        self.asked[0] += 1;
        if self.is_clear(other) {
            self.asked[1] += 1;
            if self.plain {
                self.is_wrong("needless", "asked with nothing in the way", other);
            }
        }
    }

    /// What `from` has of the settings, or of the repo, takes the place of what `to`
    /// has. It is known there from then on what became of both.
    fn over(&mut self, from: usize, to: usize, (own, repo): (bool, bool)) {
        let rev = self.tick();
        let from = self.at[from];
        let to = &mut self.at[to];
        if self.is_own && to.own == Own::Not && to.records() == 0 {
            (to.own_seen, to.repo_seen) = (0, 0);
        }
        if own {
            to.own_seen |= from.own_seen;
            to.own = from.own;
        }
        if repo {
            to.repo_seen |= from.repo_seen;
            to.repo = Some((rev, from.records()));
        }
    }

    /// What `Arriving::look` makes of the rule: a space of the account's own is only
    /// deleted here if it was deleted there.
    fn arriving(&self, from: usize) -> Way {
        let (here, there) = (self.here(), self.there(from));
        let found = way(Going::In, &here, &there, self.row.as_ref(), ADDRESS[from]);
        let last = there.is_nothing() && (here.is_live() || here.is_written());
        let was_deleted = !self.is_own || self.at[from].own == Own::Deleted;
        if last && found == Way::Theirs && !was_deleted {
            return Way::Ours;
        }
        found
    }

    /// `move-in`: what `Arriving::look` and `Arriving::take` do.
    fn come(&mut self, from: usize, says: Says, cut: Cut) {
        let (here, there) = (self.here(), self.there(from));
        if here.is_nothing() && there.is_nothing() && self.row.is_none() {
            return;
        }
        let server = ADDRESS[from];
        let before = self.at[HERE];
        let mut found = self.arriving(from);
        let mut told = false;
        if found == Way::Ask {
            self.ask(from);
            if says == Says::Leave {
                self.plain = false;
                return;
            }
            (found, told) = (Way::Theirs, true);
            self.plain = false;
        }
        let gone = there.settings == Settings::Deleted || there.is_nothing();
        let same_repo = here.has_written_as(&there, self.row.as_ref());
        match found {
            Way::Ask => {}
            Way::Ours => {
                let newer = self.seen(from, HERE);
                let brought = here.settings == Settings::Not || here.settings == there.settings;
                if !there.is_left_over()
                    && !there.is_nothing()
                    && !(newer.1 && (newer.0 || brought))
                {
                    self.is_wrong("untrue", "said to be newer here", from);
                }
                if brought && there.is_live() {
                    self.over(from, HERE, (true, false));
                }
            }
            Way::Theirs if gone => {
                if !told && self.seen(HERE, from) != (true, true) {
                    self.is_wrong("lost", "deleted here, unasked", from);
                }
                let rev = self.tick();
                let (own_seen, repo_seen) = (self.at[from].own_seen, self.at[from].repo_seen);
                let copy = &mut self.at[HERE];
                if copy.is_live() {
                    copy.own = Own::Deleted;
                }
                copy.repo = copy
                    .repo
                    .map(|(was, records)| (if records == 0 { was } else { rev }, 0));
                copy.own_seen |= own_seen;
                copy.repo_seen |= repo_seen;
                let settings = match self.here().settings {
                    Settings::Not if self.is_own => Settings::Deleted,
                    settings => settings,
                };
                let nowhere = Side {
                    settings,
                    repo: None,
                };
                self.row = Some(same_now(&nowhere, &nowhere, server, false));
            }
            Way::Same | Way::Theirs => {
                if !told && found == Way::Theirs {
                    let lost = self.seen(HERE, from);
                    if lost != (true, true) {
                        self.is_wrong("lost", "replaced here, unasked", from);
                    }
                }
                if there.is_live() {
                    self.over(from, HERE, (true, false));
                    if !same_repo {
                        let mut half = SameAt {
                            there: None,
                            ..same_now(&self.here(), &there, server, false)
                        };
                        if is_mended() && told {
                            half.here = [0xff; 32];
                        }
                        self.row = Some(half);
                    } else if is_mended() {
                        self.row = Some(same_now(&self.here(), &there, server, false));
                    }
                }
                if cut == Cut::Settings {
                    return;
                }
                if !same_repo {
                    self.over(from, HERE, (false, true));
                    let settings = match &self.row {
                        Some(known) if known.server == server => known.settings,
                        _ => Settings::Not,
                    };
                    self.row = Some(SameAt {
                        settings,
                        ..same_now(&self.here(), &there, server, false)
                    });
                } else {
                    let (one, other) = (self.at[from].repo_seen, self.at[HERE].repo_seen);
                    self.at[HERE].repo_seen = one | other;
                }
                if cut == Cut::Repo {
                    return;
                }
                let here = self.here();
                let nothing = !here.is_live() && !here.is_written() && there.repo.is_none();
                if !(nothing && self.row.is_none() || self.is_own && here.settings == Settings::Not)
                {
                    self.row = Some(same_now(&here, &there, server, false));
                }
            }
        }
        // One of the two as a whole.
        let (after, theirs) = (self.at[HERE].has(), self.at[from].has());
        let stayed = before.own == Own::Not && before.records() != 0;
        if after != before.has()
            && after != theirs
            && !(stayed && after == (theirs.0, before.records()))
        {
            self.at[HERE] = before;
            self.is_wrong("mixed", &format!("{after:?} is here afterwards"), from);
        }
    }

    /// `move-out` up to the directory: what `Leaving::decide` and `Leaving::send`
    /// do. Gives whether the space stays as it is at both because that was said,
    /// and whether it is to be deleted there.
    fn go(&mut self, to: usize, says: Says, cut: Cut) -> (bool, bool) {
        let (here, there) = (self.here(), self.there(to));
        if here.settings == Settings::Not && (self.is_own || here.repo.is_none()) {
            return (false, false);
        }
        let server = ADDRESS[to];
        let mut found = way(Going::Out, &here, &there, self.row.as_ref(), server);
        let mut told = false;
        if found == Way::Ask {
            self.ask(to);
            self.plain = false;
            if says == Says::Leave {
                return (true, false);
            }
            (found, told) = (Way::Ours, true);
        }
        if found == Way::Theirs {
            if self.seen(HERE, to) != (true, true) {
                self.is_wrong("untrue", "said to have been there, all of it", to);
            }
            return (false, false);
        }
        if there.is_nothing() {
            // It is sent for whatever reason that is, and is another one there then.
            (self.at[to].own_seen, self.at[to].repo_seen) = (0, 0);
        } else if !told {
            // Nothing tells of settings that were changed, and changed back again there:
            // `docs/identity.md` says so.
            let as_it_was = self
                .row
                .as_ref()
                .is_some_and(|row| row.settings == there.settings);
            let (own, repo) = self.seen(to, HERE);
            if !((own || as_it_was) && repo) {
                self.is_wrong("lost", "replaced or deleted there, unasked", to);
            }
        }
        if here.settings == Settings::Deleted {
            return (false, there.is_live());
        }
        if self.is_own {
            if !there.is_live() {
                self.row = Some(half_sent(&here, server));
            }
        }
        if is_mended() && (there.is_live() || !self.is_own) {
            self.row = None;
        }
        if self.is_own {
            self.over(HERE, to, (true, false));
        }
        if cut == Cut::Settings {
            return (false, false);
        }
        if here.repo.is_some() || there.is_written() {
            self.over(HERE, to, (false, true));
        }
        if cut == Cut::Repo {
            return (false, false);
        }
        self.row = Some(same_now(&here, &self.there(to), server, true));
        (false, false)
    }

    /// What is let go of here once the account is at another server: see
    /// `Leaving::let_go`. What the account had deleted here is deleted there too, if
    /// it was to be, and is not known here any more.
    fn let_go(&mut self, to: usize, leaves: bool, delete: bool) {
        let rev = self.tick();
        if delete {
            let seen = (self.at[HERE].own_seen, self.at[HERE].repo_seen);
            let copy = &mut self.at[to];
            copy.own = Own::Deleted;
            copy.repo = copy.repo.map(|_| (rev, 0));
            copy.own_seen |= seen.0;
            copy.repo_seen |= seen.1;
        }
        let copy = &mut self.at[HERE];
        if !(leaves && copy.is_live()) {
            copy.own = Own::Not;
            if self.is_own && copy.records() == 0 {
                // Nothing is left of it here, nor of what became of it: what the other
                // server has is the account's from now on.
                (copy.own_seen, copy.repo_seen) = (0, 0);
            }
        }
    }

    /// Does one step; `None` if that is nothing that can be done now.
    fn step(&mut self, step: Step) -> Option<()> {
        match step {
            Step::Do(act) => return self.act(act),
            Step::In(says) if self.home != HERE => {
                self.come(self.home, says, Cut::No);
                self.home = HERE;
            }
            Step::InCut(cut, says) if self.home != HERE => {
                self.come(self.home, says, cut);
                self.plain = false;
            }
            Step::InCutLeaving(cut, says) if self.home != HERE => {
                self.come(self.home, says, cut);
                self.home = HERE;
                self.plain = false;
            }
            Step::InLeaving if self.home != HERE => {
                self.home = HERE;
                self.plain = false;
            }
            Step::Out(to, says) if self.home == HERE => {
                self.plain &= to == OTHER;
                let (leaves, delete) = self.go(to, says, Cut::No);
                self.let_go(to, leaves, delete);
                self.home = to;
            }
            Step::OutCut(to, cut) if self.home == HERE => {
                self.go(to, Says::Leave, cut);
                self.plain = false;
            }
            Step::OutKept(to, says) if self.home == HERE => {
                self.go(to, says, Cut::No);
                self.home = to;
                self.plain = false;
            }
            Step::OutUndeleted(to) if self.home == HERE && self.at[HERE].own == Own::Deleted => {
                let (leaves, _) = self.go(to, Says::Leave, Cut::No);
                self.let_go(to, leaves, false);
                self.home = to;
                self.plain = false;
            }
            Step::OutLeaving(to) if self.home == HERE => {
                self.let_go(to, true, false);
                self.home = to;
                self.plain = false;
            }
            Step::Tool(to, spaces) if self.home != to => {
                if spaces {
                    if to == HERE {
                        return None;
                    }
                    let (from, is_own) = (self.home, self.is_own);
                    self.over(from, to, (is_own, true));
                }
                self.home = to;
                self.plain = false;
            }
            Step::Save(at) if self.saved[at].is_none() => {
                self.saved[at] = Some((self.at[at], self.row.clone().filter(|_| at == HERE)));
            }
            Step::PutBack(at) if self.home != at => {
                let (copy, row) = self.saved[at].take()?;
                self.at[at] = copy;
                if at == HERE {
                    self.row = row;
                }
                self.plain = false;
            }
            _ => return None,
        }
        Some(())
    }
}

/// A row, for whoever reads the table.
fn row(row: Option<&SameAt>) -> String {
    let Some(row) = row else {
        return "none".to_owned();
    };
    format!(
        "{}{}{}",
        if row.went { "to " } else { "from " },
        row.server.trim_start_matches("https://"),
        if row.there.is_none() { ", half" } else { "" }
    )
}

/// What can be done, by the most that is let happen: only these commands with
/// no flag, and going between two servers; or everything.
fn steps(plain: bool, is_own: bool) -> Vec<Step> {
    let mut steps = vec![Step::Do(Act::Write), Step::Do(Act::Unwrite)];
    if is_own {
        steps.extend([Act::LetIn, Act::TakeOut, Act::Delete, Act::Make].map(Step::Do));
    }
    steps.extend([Step::In(Says::Replace), Step::Out(OTHER, Says::Replace)]);
    if plain {
        return steps;
    }
    steps.extend([
        Step::In(Says::Leave),
        Step::InCut(Cut::Settings, Says::Replace),
        Step::InCut(Cut::Repo, Says::Replace),
        Step::InCutLeaving(Cut::Settings, Says::Replace),
        Step::InLeaving,
        Step::Out(OTHER, Says::Leave),
        Step::Out(THIRD, Says::Leave),
        Step::OutCut(OTHER, Cut::Settings),
        Step::OutCut(OTHER, Cut::Repo),
        Step::OutKept(OTHER, Says::Replace),
        Step::OutUndeleted(OTHER),
        Step::OutLeaving(OTHER),
        Step::Tool(HERE, false),
        Step::Tool(OTHER, false),
        Step::Tool(OTHER, true),
        Step::Tool(THIRD, true),
        Step::Save(HERE),
        Step::PutBack(HERE),
    ]);
    steps
}

/// The shortest history of each thing that is wrong, by the kind of it and the
/// kinds of steps in it.
type Found = BTreeMap<(&'static str, Vec<String>), (Vec<Step>, String)>;

/// Plays every history of so many steps, and keeps the first of each kind that is
/// wrong. Nothing goes on from what is wrong. Gives how many there were.
fn play(
    world: &World,
    steps: &[Step],
    left: u32,
    told: &mut Vec<Step>,
    found: &mut Found,
) -> usize {
    let mut played = 0;
    for step in steps {
        let mut next = world.clone();
        let again = *step == Step::Do(Act::Make) && world.events != 0;
        if is_mended() && (again || matches!(step, Step::Tool(_, true))) {
            continue;
        }
        if next.step(*step).is_none() {
            continue;
        }
        played += 1;
        told.push(*step);
        if let Some((kind, why)) = next.wrong.first() {
            // How the last run ended makes no difference to what it was given.
            let (last, before) = told.split_last().expect("a step");
            let mut kinds: BTreeSet<String> = before.iter().filter_map(Step::kind).collect();
            kinds.extend(last.kind().map(|kind| format!("then {}", &kind[..2])));
            let shorter = |(old, _): &(Vec<Step>, String)| told.len() < old.len();
            let key = (*kind, kinds.into_iter().collect());
            if found.get(&key).is_none_or(shorter) {
                found.insert(key, (told.clone(), why.clone()));
            }
        } else if left > 1 {
            played += play(&next, steps, left - 1, told, found);
        }
        told.pop();
    }
    played
}

/// What is wrong, for whoever reads a failure: only what no shorter one of the same
/// kind explains, which has some of the same steps and no other.
fn tell(found: &Found) -> String {
    let mut out = String::new();
    for ((kind, kinds), (history, why)) in found {
        let explained = found.iter().any(|((other, some), _)| {
            other == kind && some.len() < kinds.len() && some.iter().all(|one| kinds.contains(one))
        });
        if !explained {
            _ = writeln!(out, "{kind}: {history:?}\n    {why}");
        }
    }
    out
}

/// How long the histories are, if `REVIEW33_STEPS` does not say.
fn how_long(or: u32) -> u32 {
    std::env::var("REVIEW33_STEPS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(or)
}

/// The beginnings of the histories: nothing anywhere, the same at both, and
/// something else at each.
fn beginnings(plain: bool, is_own: bool) -> Vec<Vec<Step>> {
    let some: &[Step] = if is_own {
        &[
            Step::Do(Act::Make),
            Step::Do(Act::LetIn),
            Step::Do(Act::Write),
        ]
    } else {
        &[Step::Do(Act::Write)]
    };
    let then = |more: &[Step]| [some, more].concat();
    let mut all = vec![vec![], then(&[Step::Out(OTHER, Says::Replace)])];
    if !plain {
        all.push(then(&[
            Step::Out(OTHER, Says::Replace),
            Step::In(Says::Replace),
        ]));
        all.push(then(&[&[Step::OutLeaving(OTHER)], some].concat()));
        all.push(then(
            &[
                &[Step::Tool(OTHER, false)],
                some,
                &[Step::Tool(HERE, false)],
            ]
            .concat(),
        ));
    }
    all
}

/// Holds every history from these beginnings.
#[track_caller]
fn hold(plain: bool, long: u32) {
    let (mut found, mut played) = (Found::new(), 0);
    for is_own in [true, false] {
        for home in [HERE, OTHER] {
            for beginning in beginnings(plain, is_own) {
                let mut world = World::new(is_own, home);
                let begun = beginning.iter().try_for_each(|step| world.step(*step));
                if begun.is_none() || (home == OTHER && !beginning.is_empty()) {
                    continue;
                }
                let steps = steps(plain, is_own);
                played += play(&world, &steps, long, &mut beginning.clone(), &mut found);
            }
        }
    }
    println!("{played} histories of up to {long} steps");
    assert!(found.is_empty(), "{}", tell(&found));
}

/// Whoever goes back and forth by these commands, and gives no flag, loses
/// nothing, is told nothing that is not so, and is asked nothing.
#[test]
fn back_and_forth_with_no_flag_nothing_is_lost_or_asked() {
    hold(true, how_long(6));
}

/// And with all that can be in the way of it nothing is lost either, and nothing
/// told that is not so.
#[test]
fn whatever_is_in_the_way_nothing_is_lost_unasked() {
    hold(false, how_long(4));
}

/// What became of a space at one of the two servers since both had the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Since {
    Nothing,
    /// Something was written.
    Written,
    /// Somebody was let in.
    LetIn,
    /// All that was written was deleted.
    Emptied,
    /// The space was deleted.
    Deleted,
    /// It was deleted, and made again with something in it.
    MadeAgain,
    /// It is not there and nobody there knows why, as at one put back to a copy from
    /// before; or, here, it was let go of when the account went on.
    Gone,
}

impl Since {
    const ALL: [Since; 7] = [
        Since::Nothing,
        Since::Written,
        Since::LetIn,
        Since::Emptied,
        Since::Deleted,
        Since::MadeAgain,
        Since::Gone,
    ];

    fn acts(self) -> &'static [Act] {
        match self {
            Since::Nothing | Since::Gone => &[],
            Since::Written => &[Act::Write],
            Since::LetIn => &[Act::LetIn],
            Since::Emptied => &[Act::Unwrite],
            Since::Deleted => &[Act::Delete],
            Since::MadeAgain => &[Act::Delete, Act::Make, Act::LetIn, Act::Write],
        }
    }
}

/// What the store here knows of when both had the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Knows {
    /// It was the same at the server that is asked.
    This,
    Nothing,
    /// It was the same at the third, and another tool took it to this one.
    Third,
}

/// One of the account's own, or of somebody else's, that both had and that this
/// became of. `None` if it cannot be.
fn became(is_own: bool, knows: Knows, here: Since, there: Since, going: Going) -> Option<World> {
    let mut world = World::new(is_own, HERE);
    let begin: &[Step] = if is_own {
        &[
            Step::Do(Act::Make),
            Step::Do(Act::LetIn),
            Step::Do(Act::Write),
        ]
    } else {
        &[Step::Do(Act::Write)]
    };
    let same: &[Step] = match knows {
        Knows::This => &[Step::Out(OTHER, Says::Leave), Step::In(Says::Leave)],
        Knows::Nothing => &[Step::Tool(OTHER, true), Step::Tool(HERE, false)],
        Knows::Third => &[
            Step::Out(THIRD, Says::Leave),
            Step::In(Says::Leave),
            Step::Tool(OTHER, true),
            Step::Tool(HERE, false),
        ],
    };
    for step in begin.iter().chain(same) {
        world.step(*step)?;
    }
    assert!(world.wrong.is_empty(), "{:?}", world.wrong);
    for act in here.acts() {
        world.act(*act)?;
    }
    if here == Since::Gone {
        // It is let go of once the account is at another, and only then.
        if going == Going::Out || !is_own {
            return None;
        }
        world.let_go(OTHER, false, false);
    }
    world.step(Step::Tool(OTHER, false))?;
    for act in there.acts() {
        world.act(*act)?;
    }
    if there == Since::Gone {
        world.at[OTHER] = Copy::NONE;
    }
    if going == Going::Out {
        world.step(Step::Tool(HERE, false))?;
    }
    Some(world)
}

/// What whoever has seen it all would do: what has news takes the place of what
/// has none, and where both have there is a question.
fn truth(world: &World) -> Way {
    let all = |(own, repo): (bool, bool)| own && repo;
    // What was let go of here and is there is to come home.
    let comes_back = world.at[HERE].own == Own::Not && world.at[OTHER].is_live();
    match (
        all(world.seen(HERE, OTHER)),
        all(world.seen(OTHER, HERE)) && !comes_back,
    ) {
        (true, true) => Way::Same,
        (true, false) => Way::Theirs,
        (false, true) => Way::Ours,
        (false, false) => Way::Ask,
    }
}

/// The whole table: what the store knows, by what became of the space here, by
/// what became of it there. Of each it is told what the history says is to stay,
/// and what the rule says. Where they are not the same the rule has to ask, and only
/// where nothing here can know better, or where `docs/identity.md` says that it
/// does otherwise.
#[test]
fn the_whole_table_says_what_the_history_says_or_asks() {
    let (mut table, mut wrong) = (String::new(), String::new());
    for is_own in [true, false] {
        for knows in [Knows::This, Knows::Nothing, Knows::Third] {
            for going in [Going::In, Going::Out] {
                let whose = if is_own { "its own" } else { "somebody else's" };
                _ = writeln!(
                    table,
                    "\n{going:?}, {whose}, {knows:?} is known\n{:14}{}",
                    "here \\ there",
                    {
                        let heads = Since::ALL.map(|there| format!("{:16}", format!("{there:?}")));
                        heads.concat()
                    }
                );
                for here in Since::ALL {
                    let mut line = String::new();
                    for there in Since::ALL {
                        let Some(world) = became(is_own, knows, here, there, going) else {
                            line += &format!("{:16}", "");
                            continue;
                        };
                        let (one, other) = (world.here(), world.there(OTHER));
                        let says = match going {
                            Going::In => world.arriving(OTHER),
                            Going::Out => {
                                way(going, &one, &other, world.row.as_ref(), ADDRESS[OTHER])
                            }
                        };
                        let so = truth(&world);
                        let mark = if says == so { "" } else { " (!)" };
                        line += &format!("{:16}", format!("{so:?}/{says:?}{mark}"));
                        let row = row(world.row.as_ref());
                        let known = world.row.is_some() && knows == Knows::This;
                        if says != so && !may_differ(known, (here, there), going, (so, says)) {
                            _ = writeln!(
                                wrong,
                                "{going:?}, {whose}, here {here:?}, there {there:?}, {knows:?} is known \
                                 (the row {row}): {so:?} by the history, and {says:?} by the rule"
                            );
                        }
                    }
                    if !line.trim().is_empty() {
                        _ = writeln!(table, "{:14}{line}", format!("{here:?}"));
                    }
                }
            }
        }
    }
    println!("by the history / by the rule{table}");
    assert!(wrong.is_empty(), "{table}\n\n{wrong}");
}

/// Whether the rule may say something else than the history does. `known` is whether
/// the store has kept what stood at both when they were last the same, and that at
/// the server that is asked.
fn may_differ(
    known: bool,
    (here, there): (Since, Since),
    going: Going,
    (so, says): (Way, Way),
) -> bool {
    match says {
        // Nobody but the owner can tell. What was made again here is one of which
        // nothing is known, whatever was known of the one before.
        Way::Ask if !known => true,
        // The policy and the members have no revision to tell by whether they were
        // changed there and changed back.
        Way::Ask => {
            (here == Since::LetIn && going == Going::In)
                // The one there is newer than the one that was emptied here, and
                // whoever deleted the one and emptied the other may want either.
                || (here, there) == (Since::Emptied, Since::MadeAgain)
        }
        // Where nothing is there, what is here is sent, or is kept and named.
        Way::Ours => there == Since::Deleted || there == Since::Gone,
        // What somebody else keeps, and is gone there, goes here, and is named. Of
        // its own nothing is here either.
        Way::Theirs => there == Since::Gone && going == Going::In && so != Way::Ask,
        Way::Same => false,
    }
}
