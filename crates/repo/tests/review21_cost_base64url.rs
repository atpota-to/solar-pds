//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! Reading base64url looks for each character along a list of all
//! sixty-four until it meets it.
//!
//! Every request from an app signed in with OAuth brings two tokens to be
//! read, about eight hundred characters, and the search is some 160,000
//! instructions of it: a fifth of what a signature check costs, for work that
//! a comparison or two to a character would do. A proof may be 8 KiB, and
//! anyone can send one.
//!
//! It is seen in the time depending on which characters there are: those at
//! the front of the list are found at once and those at its end are not.
//! What is timed is one text against another of the same length, the least of
//! many rounds of each.

#![allow(clippy::unwrap_used)]

use solarpds_repo::token::{base64url, from_base64url};
use std::hint::black_box;
use std::time::{Duration, Instant};

/// How many times over one may take what the other does.
const MOST: u32 = 4;

/// The least time each takes, in many rounds turn about.
fn least(mut one: impl FnMut(), mut other: impl FnMut()) -> (Duration, Duration) {
    let time = |read: &mut dyn FnMut()| {
        let began = Instant::now();
        for _ in 0..20 {
            read();
        }
        began.elapsed()
    };
    let mut best = (Duration::MAX, Duration::MAX);
    for _ in 0..60 {
        best.0 = best.0.min(time(&mut one));
        best.1 = best.1.min(time(&mut other));
    }
    best
}

#[test]
fn a_token_is_read_in_about_the_same_time_whichever_characters_are_in_it() {
    let (first, last) = ("A".repeat(4096), "_".repeat(4096));
    let (last, first) = least(
        || assert_eq!(black_box(from_base64url(&last)).unwrap().len(), 3072),
        || assert_eq!(black_box(from_base64url(&first)).unwrap().len(), 3072),
    );
    assert!(
        last < first * MOST,
        "the last character of the list took {last:?} and the first {first:?}"
    );
}

/// The control: writing the same two texts, which looks nothing for.
#[test]
fn a_token_is_written_in_about_the_same_time_whichever_characters_are_in_it() {
    let (first, last) = ([0; 3072], [0xff; 3072]);
    let (last, first) = least(
        || assert_eq!(black_box(base64url(&last)).len(), 4096),
        || assert_eq!(black_box(base64url(&first)).len(), 4096),
    );
    assert!(
        last < first * MOST,
        "the last character of the list took {last:?} and the first {first:?}"
    );
}
