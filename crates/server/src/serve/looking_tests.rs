//! When the next look is due. The time is given in.

use super::*;

const MINUTE: Duration = Duration::from_secs(60);

fn left(n: usize) -> Vec<String> {
    (0..n).map(|n| format!("did:web:n{n}.test")).collect()
}

#[test]
fn the_first_is_at_once_and_the_next_a_day_after_it() {
    let start = Instant::now();
    let mut looking = Looking::new(start);
    assert!(looking.begins(start));
    // One at a time, however long it takes.
    assert!(!looking.begins(start + 5 * DAY));
    assert_eq!(looking.whom(left(3), start), left(3));
    assert!(!looking.is_over(Vec::new(), start + MINUTE));
    assert!(!looking.begins(start + DAY - MINUTE));
    assert!(looking.begins(start + DAY));
    assert_eq!(looking.whom(left(4), start + DAY), left(4));
}

#[test]
fn without_an_answer_the_next_is_soon_and_that_is_said_once() {
    let start = Instant::now();
    let mut now = start;
    let mut looking = Looking::new(now);
    let mut said = Vec::new();
    for (n, wait) in [1, 10, 60, 60].into_iter().enumerate() {
        assert!(looking.begins(now));
        // Everybody the first time, and then those that are left.
        let whom = looking.whom(left(5), now);
        assert_eq!(whom, left(if n == 0 { 5 } else { 2 }));
        said.push(looking.is_over(left(2), now));
        assert!(!looking.begins(now + wait * MINUTE - Duration::from_secs(1)));
        now += wait * MINUTE;
    }
    assert_eq!(said, [true, false, false, false]);
    // Now all have answered. What fails after that is news again.
    assert!(looking.begins(now));
    assert!(!looking.is_over(Vec::new(), now));
    now = start + DAY;
    assert!(looking.begins(now));
    looking.whom(left(5), now);
    assert!(looking.is_over(left(1), now));
    assert!(looking.begins(now + MINUTE));
}

#[test]
fn one_that_can_never_be_read_keeps_nobody_else_from_being_looked_at() {
    let start = Instant::now();
    let mut now = start;
    let mut looking = Looking::new(now);
    let mut wholes = Vec::new();
    // For three days, beside a request each half hour.
    while now < start + 3 * DAY {
        if looking.begins(now) {
            if looking.whom(left(5), now).len() == 5 {
                wholes.push((now - start).as_secs() / DAY.as_secs());
            }
            looking.is_over(left(1), now);
        }
        now += 30 * MINUTE;
    }
    assert_eq!(wholes, [0, 1, 2]);
}
