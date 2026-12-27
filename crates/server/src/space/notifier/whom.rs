//! Who is to be asked where their repos are after a start or a sleep, and who
//! of them once more: whoever could not be reached, or gave an answer that
//! nothing could be made of yet.
//!
//! When a house has its power back, the box is there before the router is. So
//! the first time round may reach nobody. Those who were missed are asked
//! again a minute after it is over, all of them together, and then after waits
//! that double up to an hour, until each has answered or a day has gone by.
//! Their own servers may have given up long before that, and would say nothing
//! until they write again.
//!
//! A server that has failed once is waited for a moment before the next writer
//! there is asked, or one connection that was cut would have everybody there
//! missed, and most of them forgotten if they are many.
//!
//! There is one time for all of them, and none once nobody is missed. The desk
//! has one of them asked at a time. This is only the list.
//!
//! Those of them who are on the list of the space come first. Then come some who
//! are on the list of a space and may write, and of whom nothing has been heard.
//! Someone who wrote for the first time during the sleep is known by nothing
//! else. There can be ten thousand of them who never will, so they are few each
//! time, and others the next.
//!
//! Last come those who write and are on no list. Where anybody may write there
//! can be thousands of them, whose servers may never have been there.

use super::desk::End;
use super::hosts::{HOUR_MS, MINUTE_MS, given, growing};
use solarpds_store::space::FarWriter;
use std::collections::VecDeque;

/// How many who were missed are remembered.
const MOST_MISSED: usize = 128;

/// How many in a row can be missed before that is taken for a sign that nobody
/// can be reached just now, and the rest is left for the next time.
const MOST_IN_A_ROW: u32 = 8;

/// How long they are asked again and again, in milliseconds: a day.
const GIVEN_UP_MS: u64 = 24 * HOUR_MS;

/// What is to be taken from the store next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum More<T> {
    /// Those who write elsewhere and are on the list of the space, from after
    /// this one on.
    Members(Option<T>),
    /// Some of those who are on a list and may write, and have not been heard of.
    Unheard,
    /// Those who write elsewhere and are not on the list, from after this one on.
    Writers(Option<T>),
}

/// How much of that there still is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Writers who are on a list, and what comes after them.
    Members,
    /// Those who have not been heard of, and what comes after them.
    Unheard,
    /// Only the other writers.
    Writers,
    /// Nothing.
    Nothing,
}

/// Someone who was missed.
#[derive(Debug)]
struct Missed {
    /// Who.
    writer: FarWriter,
    /// Not before this, since their server said so.
    from_ms: u64,
}

/// What to do next.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// To ask this one.
    Ask(FarWriter),
    /// To take more of them from the store: see [`Asking::more`].
    Page,
    /// To wait: see [`Asking::again_ms`].
    Wait,
    /// Nothing. Everybody has been asked.
    Over,
}

/// Those who are asked.
#[derive(Debug)]
pub(super) struct Asking {
    /// When this began, by the wall clock, in microseconds.
    pub began_micros: u64,
    /// The next of those that the store has.
    page: VecDeque<FarWriter>,
    /// The last of that page, after whom the next begins.
    last: Option<FarWriter>,
    /// What there is after that.
    store: Left,
    /// Who was missed, whoever was asked last at the end.
    missed: VecDeque<Missed>,
    /// How many of those, from the first on, have still to be asked again this
    /// time.
    left: usize,
    /// How many in a row could not be reached this time.
    row: u32,
    /// How many times it has been gone through them.
    times: u32,
    /// When it is gone through them again, if that is not going on.
    again_ms: Option<u64>,
    /// Whether that is only to go on where it was left.
    is_brief: bool,
    /// When those who are missed are given up on.
    until_ms: u64,
}

impl Asking {
    /// Begins with the first there is.
    pub(super) fn new(now_micros: u64, now_ms: u64) -> Asking {
        Asking {
            began_micros: now_micros,
            page: VecDeque::new(),
            last: None,
            store: Left::Members,
            missed: VecDeque::new(),
            left: 0,
            row: 0,
            times: 0,
            again_ms: None,
            is_brief: false,
            until_ms: now_ms.saturating_add(GIVEN_UP_MS),
        }
    }

    /// Whether the store is to be asked for more of them, and for whom.
    pub(super) fn wants_more(&self) -> Option<More<&FarWriter>> {
        if self.again_ms.is_some() || self.left > 0 || !self.page.is_empty() {
            return None;
        }
        match self.store {
            Left::Members => Some(More::Members(self.last.as_ref())),
            Left::Unheard => Some(More::Unheard),
            Left::Writers => Some(More::Writers(self.last.as_ref())),
            Left::Nothing => None,
        }
    }

    /// Takes what the store gave for that, or nothing if there are no more.
    pub(super) fn more(&mut self, page: Vec<FarWriter>) {
        let next = match self.store {
            Left::Members if page.is_empty() => Left::Unheard,
            Left::Unheard => Left::Writers,
            Left::Writers if page.is_empty() => Left::Nothing,
            same => same,
        };
        // What comes next begins with its first.
        self.last = page.last().filter(|_| next == self.store).cloned();
        self.store = next;
        self.page = page.into();
    }

    /// Takes one back who is to be the next.
    pub(super) fn put_back(&mut self, writer: FarWriter) {
        self.page.push_front(writer);
    }

    /// Goes on with this one, but not before then.
    pub(super) fn wait(&mut self, writer: FarWriter, until_ms: u64) {
        self.put_back(writer);
        self.again_ms = Some(until_ms);
        self.is_brief = true;
    }

    /// When it is gone through those who were missed again, or on through the
    /// rest.
    pub(super) fn again_ms(&self) -> Option<u64> {
        self.again_ms
    }

    /// Begins with that if it is time, and gives whether it has.
    pub(super) fn begins_again(&mut self, now_ms: u64) -> bool {
        let is_time = self.again_ms.is_some_and(|again| again <= now_ms);
        if is_time {
            self.again_ms = None;
            if !std::mem::take(&mut self.is_brief) {
                self.left = self.missed.len();
                self.row = 0;
            }
        }
        is_time
    }

    /// Who is next.
    ///
    /// The first time it is gone through everybody the store gives, whoever is
    /// missed, as long as there is room to remember them. After that, or if
    /// there is none, some in a row who cannot be reached are enough: the next
    /// time begins with the others.
    pub(super) fn next(&mut self, now_ms: u64) -> Next {
        if self.again_ms.is_some() {
            return Next::Wait;
        }
        let is_first = self.times == 0 && self.missed.len() < MOST_MISSED;
        if is_first || self.row < MOST_IN_A_ROW {
            while self.left > 0 {
                self.left -= 1;
                match self.missed.pop_front() {
                    Some(missed) if missed.from_ms > now_ms => self.missed.push_back(missed),
                    Some(missed) => return Next::Ask(missed.writer),
                    None => {}
                }
            }
            if let Some(writer) = self.page.pop_front() {
                return Next::Ask(writer);
            }
            if self.store != Left::Nothing {
                return Next::Page;
            }
        }
        self.end(now_ms)
    }

    /// Ends going through them this time.
    fn end(&mut self, now_ms: u64) -> Next {
        self.left = 0;
        self.times = self.times.saturating_add(1);
        if now_ms >= self.until_ms {
            // Whoever has not been asked at all for want of room is not to
            // pay for them: it begins anew after the last who was.
            self.missed.clear();
            self.times = 0;
            self.until_ms = now_ms.saturating_add(GIVEN_UP_MS);
        }
        let is_all = self.store == Left::Nothing && self.page.is_empty();
        if is_all && self.missed.is_empty() {
            return Next::Over;
        }
        self.again_ms = Some(now_ms.saturating_add(growing(MINUTE_MS, self.times)));
        Next::Wait
    }

    /// Takes what came of asking one of them.
    pub(super) fn came(&mut self, writer: FarWriter, end: End, now_ms: u64) {
        match end {
            End::Failed(_) | End::Nowhere | End::Ours => {
                self.row += 1;
                self.miss(writer, 0);
            }
            End::NotNow(asked) | End::TooMuch(asked) => {
                self.row = 0;
                self.miss(writer, now_ms.saturating_add(given(asked)));
            }
            // Nobody was asked, for another at the same place had failed.
            End::Alone => self.miss(writer, 0),
            End::Nothing => {}
            _ => self.row = 0,
        }
    }

    /// Remembers that one of them was missed, and is to be asked again from
    /// `from_ms` on. If there is no more room, whoever was asked longest ago is
    /// let go.
    pub(super) fn miss(&mut self, writer: FarWriter, from_ms: u64) {
        let same =
            |one: &Missed| (&one.writer.space, &one.writer.did) == (&writer.space, &writer.did);
        if self.missed.iter().any(same) {
            return;
        }
        if self.missed.len() >= MOST_MISSED {
            self.missed.pop_front();
            self.left = self.left.saturating_sub(1);
        }
        self.missed.push_back(Missed { writer, from_ms });
    }
}

#[cfg(test)]
#[path = "whom_tests.rs"]
mod tests;
