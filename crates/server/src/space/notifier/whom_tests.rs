//! Whom it is gone through each time and when the next is, by what is made up
//! to come of each question.

use super::super::desk::tests::far;
use super::*;

/// The time at which all of this begins.
const NOW: u64 = 1_000_000;

/// So many writers elsewhere, in the order that the store has them in.
fn crowd(n: usize) -> Vec<FarWriter> {
    let names: Vec<String> = (0..n).map(|n| format!("w{n:04}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    far(&names)
}

/// Goes through them once, with a store that has all of these, sixteen at a
/// time. Gives which of them were asked, by their place in the list.
fn goes(
    asking: &mut Asking,
    all: &[FarWriter],
    now_ms: u64,
    end: &dyn Fn(usize) -> End,
) -> Vec<usize> {
    let mut asked = Vec::new();
    loop {
        match asking.next(now_ms) {
            Next::Ask(writer) => {
                let at = all.iter().position(|one| *one == writer).unwrap();
                asked.push(at);
                asking.came(writer, end(at), now_ms);
                assert!(asking.missed.len() <= MOST_MISSED);
            }
            Next::Page => {
                let from = match asking.wants_more().unwrap() {
                    More::Members(_) | More::Unheard => all.len(),
                    More::Writers(None) => 0,
                    More::Writers(Some(last)) => {
                        all.iter().position(|one| one == last).unwrap() + 1
                    }
                };
                asking.more(all[from..].iter().take(16).cloned().collect());
            }
            Next::Wait => return asked,
            Next::Over => {
                assert!(asking.missed.is_empty() && asking.again_ms.is_none());
                return asked;
            }
        }
    }
}

/// Goes through them whenever it is time to, for as long as it is to be done.
/// Gives when that was, in minutes since the first, and who was asked.
fn goes_on(
    asking: &mut Asking,
    all: &[FarWriter],
    end: &dyn Fn(u64, usize) -> End,
) -> Vec<(u64, Vec<usize>)> {
    let mut now = NOW;
    let mut times = Vec::new();
    loop {
        let minute = (now - NOW) / MINUTE_MS;
        times.push((minute, goes(asking, all, now, &|at| end(minute, at))));
        let Some(again) = asking.again_ms() else {
            return times;
        };
        assert!(!asking.begins_again(again - 1));
        assert!(asking.begins_again(again));
        now = again;
    }
}

#[test]
fn whoever_was_missed_is_asked_again_and_nobody_else() {
    let all = crowd(40);
    let mut asking = Asking::new(5, NOW);
    let times = goes_on(&mut asking, &all, &|minute, at| match (at, minute) {
        (3, 0..3) => End::Failed(None),
        (20, 0..7) => End::Nowhere,
        (21, 0) => End::NotNow(None),
        (22, 0) => End::Ours,
        (23, 0) => End::Alone,
        (39, 0..2) => End::Failed(None),
        // There is no more to be had of these.
        (30, _) => End::Nothing,
        (31, _) => End::Held(None),
        _ => End::Answered,
    });
    let all: Vec<usize> = (0..40).collect();
    let want = [
        (0, all),
        (1, vec![3, 20, 21, 22, 23, 39]),
        (3, vec![3, 20, 39]),
        (7, vec![20]),
    ];
    assert_eq!(times, want);
}

#[test]
fn whoever_is_never_there_is_asked_ever_more_seldom_and_given_up_on_after_a_day() {
    let all = crowd(2);
    let mut asking = Asking::new(5, NOW);
    let times = goes_on(&mut asking, &all, &|_, _| End::Failed(None));
    let minutes: Vec<u64> = times.iter().map(|(minute, _)| *minute).collect();
    assert_eq!(minutes[..8], [0, 1, 3, 7, 15, 31, 63, 123]);
    assert_eq!(minutes.len(), 30);
    assert_eq!(*minutes.last().unwrap(), 24 * 60 + 3);
    assert!(times.iter().all(|(_, asked)| asked == &[0, 1]));
}

/// The first time each of them is asked. After that it is known soon that
/// nobody can be reached, and others are asked the next time.
#[test]
fn a_few_in_a_row_who_cannot_be_reached_are_enough_after_the_first_time() {
    let all = crowd(20);
    let mut asking = Asking::new(5, NOW);
    let times = goes_on(&mut asking, &all, &|minute, _| match minute {
        0..7 => End::Failed(None),
        _ => End::Answered,
    });
    let mut last: Vec<usize> = (16..20).chain(0..16).collect();
    assert_eq!(times[0].1, (0..20).collect::<Vec<_>>());
    assert_eq!(times[1], (1, (0..8).collect()));
    assert_eq!(times[2], (3, (8..16).collect()));
    assert_eq!(times[3].0, 7);
    let mut asked = times[3].1.clone();
    asked.sort_unstable();
    last.sort_unstable();
    assert_eq!(asked, last);
    assert_eq!(times[3].1[0], 16, "it begins with those not asked last");
    assert_eq!(times.len(), 4);
    // One who answers in between shows that others can be reached.
    let mut asking = Asking::new(5, NOW);
    let times = goes_on(&mut asking, &all, &|minute, at| match minute {
        0 => End::Failed(None),
        1 if at % 8 != 7 => End::Failed(None),
        _ => End::Answered,
    });
    assert_eq!(times[1].1.len(), 20);
}

/// The router comes later than the box, and there are more of them than are
/// remembered.
#[test]
fn nobody_is_forgotten_while_nobody_can_be_reached() {
    let all = crowd(300);
    let mut asking = Asking::new(5, NOW);
    let times = goes_on(&mut asking, &all, &|minute, _| match minute {
        0..60 => End::Nowhere,
        _ => End::Answered,
    });
    assert_eq!(times[0].1.len(), MOST_MISSED);
    assert!(times[1..6].iter().all(|(_, asked)| asked.len() == 8));
    let (minute, asked) = times.last().unwrap();
    assert_eq!((*minute, times.len()), (63, 7));
    let mut asked = asked.clone();
    asked.sort_unstable();
    assert_eq!(asked, (0..300).collect::<Vec<_>>());
}

/// Most of them are gone for good, and here and there one is not.
#[test]
fn those_who_are_gone_keep_nobody_from_being_asked() {
    let all = crowd(500);
    let is_there = |at: usize| at % 5 == 4;
    let mut asking = Asking::new(5, NOW);
    let end = |_: u64, at: usize| match is_there(at) {
        true => End::Answered,
        false => End::Failed(None),
    };
    let times = goes_on(&mut asking, &all, &end);
    assert_eq!(times[0].1.len(), 500);
    let later: usize = times[1..].iter().map(|(_, asked)| asked.len()).sum();
    assert_eq!(later, 29 * 8, "all that comes after it");
    // If all who are asked first are gone, and more than are remembered, the
    // others have their turn when those are given up on.
    let mut asking = Asking::new(5, NOW);
    let times = goes_on(&mut asking, &all, &|_, at| match at {
        0..200 => End::Failed(None),
        _ => End::Answered,
    });
    let last = times.iter().position(|(_, asked)| asked.contains(&499));
    let (minute, _) = times[last.unwrap()];
    assert!((24 * 60..25 * 60).contains(&minute), "{minute}");
    let count = |at: usize| {
        times
            .iter()
            .filter(|(_, asked)| asked.contains(&at))
            .count()
    };
    assert!((0..500).all(|at| count(at) >= 1));
    assert!((200..500).all(|at| count(at) == 1));
}

#[test]
fn whoever_says_when_to_come_back_is_not_asked_before_that() {
    let all = crowd(3);
    let mut asking = Asking::new(5, NOW);
    let times = goes_on(&mut asking, &all, &|minute, at| match (at, minute) {
        (0, 0) => End::NotNow(Some(20 * 60)),
        (1, 0) => End::NotNow(Some(u64::MAX)),
        (2, 0) => End::NotNow(Some(1)),
        _ => End::Answered,
    });
    let asked: Vec<_> = times
        .into_iter()
        .filter(|(_, asked)| !asked.is_empty())
        .collect();
    // The second is waited for no longer than anybody is.
    let want = [
        (0, vec![0, 1, 2]),
        (1, vec![2]),
        (31, vec![0]),
        (363, vec![1]),
    ];
    assert_eq!(asked, want);
}

/// Those who were never heard of come once, and are asked again like the others
/// if they are missed. They are on a list as well, and so nobody who is on none
/// comes before them.
#[test]
fn whoever_is_on_no_list_comes_after_those_who_are_and_were_never_heard_of() {
    let all = crowd(6);
    let mut asking = Asking::new(5, NOW);
    let end = |at: usize| match at {
        1 | 5 => End::Nowhere,
        _ => End::Answered,
    };
    let mut asked = Vec::new();
    let mut now = NOW;
    let mut wanted = Vec::new();
    loop {
        match asking.next(now) {
            Next::Ask(writer) => {
                let at = all.iter().position(|one| *one == writer).unwrap();
                asked.push(at);
                asking.came(
                    writer,
                    if now == NOW { end(at) } else { End::Answered },
                    now,
                );
            }
            Next::Page => {
                let more = asking.wants_more().unwrap();
                let page = match more {
                    More::Members(None) => &all[1..2],
                    More::Writers(None) => &all[..1],
                    More::Members(Some(_)) | More::Writers(Some(_)) => &[],
                    More::Unheard => &all[4..],
                };
                wanted.push(match more {
                    More::Members(after) => ("on a list", after.cloned()),
                    More::Unheard => ("unheard", None),
                    More::Writers(after) => ("on none", after.cloned()),
                });
                asking.more(page.to_vec());
            }
            Next::Wait => {
                now = asking.again_ms().unwrap();
                assert!(asking.begins_again(now));
            }
            Next::Over => break,
        }
    }
    assert_eq!(asked, [1, 4, 5, 0, 1, 5]);
    // Each begins with their first, and not after the last of the others.
    let want = [
        ("on a list", None),
        ("on a list", Some(all[1].clone())),
        ("unheard", None),
        ("on none", None),
        ("on none", Some(all[0].clone())),
    ];
    assert_eq!(wanted, want);
}

#[test]
fn nobody_is_on_the_list_twice() {
    let all = crowd(2);
    let mut asking = Asking::new(5, NOW);
    for _ in 0..3 {
        asking.came(all[0].clone(), End::Alone, NOW);
    }
    assert_eq!(asking.missed.len(), 1);
}
