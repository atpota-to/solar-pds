//! Review of asking relays (round 40): what somebody makes of the log who reads only
//! the last line about a relay in it, whatever the relay did and however often it
//! worded a failure anew.
//!
//! If the last try went well, the last line is not that it failed. If it has failed
//! for more than a day, the last line says so, and is no older than a day. And there
//! are never more than ten failures and ten that went well in any twenty-four hours:
//! five for each of the two days that these can be part of.
//!
//! This held when it was written, and is kept.

use super::*;
use solarpds_testkit::Rng;

const MINUTE: Duration = Duration::from_secs(60);

#[test]
fn the_last_line_about_a_relay_is_true_and_a_day_has_few_of_them() {
    for seed in 0..500 {
        let mut rng = Rng::new(seed);
        let mut it = Relay {
            name: "relay.test".into(),
            ..Relay::default()
        };
        let (mut now, mut newest) = (Duration::ZERO, 1);
        // How often it changes its mind and its words, and how busy the server is.
        let (moods, wordings, writes) = (1 + rng.below(30), 1 + rng.below(9), rng.below(4));
        let mut well = rng.chance(1, 2);
        let mut said: Vec<(Duration, bool)> = Vec::new();
        let mut failing: Option<Duration> = None;
        while now < 20 * DAY {
            if rng.chance(1, moods) {
                well = !well;
            }
            let result = if well {
                failing = None;
                Ok(())
            } else {
                failing = failing.or(Some(now));
                Err(Failed {
                    why: format!("relay.test: 500 {}", rng.below(wordings)),
                    answered: rng.chance(1, 2),
                })
            };
            if let Some(line) = it.asked(now, newest, result, "pds.test") {
                let yes = line == "relay.test was asked to read pds.test";
                assert!(yes || line.contains("relay.test: 500 "), "{line}");
                assert_eq!(yes, well, "seed {seed}: {line}");
                said.push((now, yes));
            }
            let last = said.last().unwrap();
            if well {
                assert!(last.1, "seed {seed}: it goes well, and the log says not");
            }
            if failing.is_some_and(|since| now.saturating_sub(since) > DAY) {
                assert!(!last.1, "seed {seed}: it has failed for a day unsaid");
                assert!(now.saturating_sub(last.0) <= DAY, "seed {seed}: {last:?}");
            }
            if rng.below(4) < writes {
                newest += 1;
            }
            now = match it.due(newest) {
                Some(due) => due + MINUTE * u32::try_from(rng.below(3)).unwrap(),
                None => {
                    newest += 1;
                    let quiet = MINUTE * u32::try_from(rng.below(24 * 60)).unwrap();
                    (now + quiet).max(it.due(newest).unwrap())
                }
            };
        }
        for (n, (from, _)) in said.iter().enumerate() {
            let day = said[n..].iter().take_while(|(at, _)| *at < *from + DAY);
            let day: Vec<bool> = day.map(|(_, yes)| *yes).collect();
            let well = day.iter().filter(|yes| **yes).count();
            let not = day.len() - well;
            assert!(well <= 10 && not <= 10, "seed {seed}: {well} and {not}");
        }
    }
}
