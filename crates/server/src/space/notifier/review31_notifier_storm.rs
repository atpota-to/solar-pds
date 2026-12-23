//! Everything at once, for some seconds and in no order: writes, notices,
//! pokes, people who wait, a server that is ill in one way after another, a
//! listener too, naps, and a battery that runs low. Whatever happened, in the
//! end each server knows all of it, nothing was told in the wrong order, and
//! no thread is left.

use super::round::tests::{
    HOME, HOUR_MS, READER, after, hosted, note, owed, rests, says, settle, two, updates, writers,
};
use crate::oauth::{Told, hold};
use crate::oauth_support::now;
use crate::space_support::{Ill, until};
use solarpds_store::{Error, PowerState};
use solarpds_syntax::{Did, Tid};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The next of a row of numbers in no order.
fn luck(seed: &AtomicU64) -> u64 {
    let mut x = seed.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// What a server can have.
fn ill(n: u64) -> Option<Ill> {
    Some(match n {
        0 => Ill::Down,
        1 => Ill::Slow(Duration::from_millis(60)),
        2 => Ill::Says(503, Some(0)),
        3 => Ill::Says(429, Some(u64::MAX)),
        4 => Ill::Says(301, None),
        5 => Ill::Says(500, None),
        6 => Ill::Says(530, Some(1)),
        7 => Ill::Says(501, None),
        _ => return None,
    })
}

#[test]
fn after_a_storm_everyone_knows_everything_and_all_is_quiet() {
    let two = two();
    two.listen("secret");
    let named = AtomicU64::new(7);
    let bad = AtomicBool::new(true);
    let (named, bad) = (std::sync::Arc::new(named), std::sync::Arc::new(bad));
    let (its, is_bad) = (named.clone(), bad.clone());
    two.world.does(READER, move |_| {
        let error = |name: &str| format!("{{\"error\":\"{name}\"}}");
        match (is_bad.load(Ordering::Relaxed), luck(&its) % 40) {
            (true, 0) => says(500, error("InternalServerError")),
            (true, 1) => Told {
                retry_after: Some(3),
                ..says(429, error("RateLimitExceeded"))
            },
            _ => says(200, ""),
        }
    });
    let first = std::process::id();
    eprintln!("begins with {first}");
    let seed = AtomicU64::new(first.into());
    let ends = Instant::now() + Duration::from_secs(12);
    let goes_on = || Instant::now() < ends;
    std::thread::scope(|scope| {
        for who in [&two.ben, &two.bea] {
            let (two, seed) = (&two, &seed);
            scope.spawn(move || {
                let account = two.away.server.account(who);
                let mut n = 0;
                while goes_on() {
                    n += 1;
                    let store = two.away.server.store();
                    let mut record = Vec::new();
                    let json = note(&format!("{n}")).to_string();
                    let value = solarpds_drisl::from_json(json.as_bytes()).unwrap();
                    assert!(value.encode(&mut record));
                    let write = solarpds_store::space::SpaceWrite::Put {
                        path: solarpds_syntax::RepoPath::new("com.example.note/one").unwrap(),
                        record: &record,
                    };
                    let space = solarpds_syntax::SpaceRef::new(&two.space).unwrap();
                    match store.space_write(&account, space, &[write], now() * 1_000_000) {
                        Ok(_) => {}
                        Err(solarpds_store::space::SpaceError::Store(
                            Error::WritesClosed | Error::Busy,
                        )) => {}
                        Err(why) => panic!("{why}"),
                    }
                    std::thread::sleep(Duration::from_millis(luck(seed) % 25));
                }
            });
        }
        // Somebody elsewhere, whose own server has no trouble.
        scope.spawn(|| {
            let mut n = 0;
            while goes_on() {
                n += 1;
                let rev = Tid::from_parts((now() - 1000) * 1_000_000 + n, 0).unwrap();
                let store = two.home.server.store();
                let of = hosted(&two.home, &two.space);
                let did = Did::new("did:web:far.test").unwrap();
                // As the handler does it, with the server's own store.
                let notifier = two.home.notifier();
                let _app = hold(&notifier.0.app);
                if let Ok(Some(step)) =
                    store.space_wrote(&of, None, did, rev, &[7; 32], now() * 1_000_000)
                {
                    let news = super::News::Wrote {
                        did: did.as_str().into(),
                        rev,
                        data: [7; 32],
                    };
                    notifier.changed(&two.space, news, step);
                }
                drop(_app);
                std::thread::sleep(Duration::from_millis(luck(&seed) % 40));
            }
        });
        // Whoever changes how things are.
        scope.spawn(|| {
            while goes_on() {
                for host in ["home.test", "reader.test", "plc.directory"] {
                    let n = luck(&seed);
                    match ill(if host == "reader.test" {
                        n % 256
                    } else {
                        n % 32
                    }) {
                        Some(ill) => two.world.make(host, ill),
                        None => two.world.heal(host),
                    }
                }
                std::thread::sleep(Duration::from_millis(luck(&seed) % 120));
            }
        });
        scope.spawn(|| {
            while goes_on() {
                for here in [&two.home, &two.away] {
                    let state = match luck(&seed) % 16 {
                        0 => PowerState::Asleep,
                        1 => PowerState::WindingDown,
                        2 | 3 => PowerState::Thrifty,
                        _ => PowerState::Awake,
                    };
                    let at = now() * 1_000_000;
                    let _ = here.server.store().set_power(state, Some(1), at);
                    let ms = [2000, 3000, 40_000, 700_000][(luck(&seed) % 4) as usize];
                    here.memory.skip_ms(ms);
                }
                std::thread::sleep(Duration::from_millis(luck(&seed) % 200));
            }
        });
        // Whoever pokes, and whoever waits.
        for _ in 0..3 {
            scope.spawn(|| {
                while goes_on() {
                    let notifier = two.away.notifier();
                    let most = Duration::from_millis(500);
                    let began = Instant::now();
                    notifier.poke_and_wait((luck(&seed) % 4) as i64, most);
                    assert!(began.elapsed() < Duration::from_secs(4));
                    two.home.notifier().poke();
                    std::thread::sleep(Duration::from_millis(luck(&seed) % 10));
                }
            });
        }
    });
    bad.store(false, Ordering::Relaxed);
    for host in ["home.test", "reader.test", "plc.directory"] {
        two.world.heal(host);
    }
    let at = now() * 1_000_000;
    for here in [&two.home, &two.away] {
        let set = here.server.store().set_power(PowerState::Awake, None, at);
        set.unwrap();
    }
    let sent = two.world.count_asked(HOME);
    let revs = [two.ben_writes("the last"), two.write(&two.bea, "the last")];
    for _ in 0..8 {
        after(&two.away, HOUR_MS);
        after(&two.home, HOUR_MS);
    }
    let mut want = vec![
        (two.ben.did.clone(), revs[0].clone()),
        (two.bea.did.clone(), revs[1].clone()),
    ];
    want.sort();
    let mut known = writers(&two.home, &two.space);
    known.retain(|(did, _)| did != "did:web:far.test");
    assert_eq!(known, want);
    assert_eq!(owed(&two.away), Vec::<u32>::new());
    // One more step, which the listener is told of at once by now.
    settle(&two.home);
    let told: Vec<_> = updates(&asked_all(&two));
    let mut last: HashMap<String, String> = HashMap::new();
    let mut at = String::new();
    for update in &told {
        let text = |name: &str| update[name].as_str().unwrap_or_default().to_owned();
        let (rev, before) = (text("spaceRev"), text("prevSpaceRev"));
        assert!(rev > before, "{update}");
        assert!(rev >= at, "told in the wrong order: {rev} after {at}");
        // What it was told last is not behind what this one follows on from,
        // so a gap can be seen.
        assert!(
            before >= at,
            "a gap that cannot be seen: {before} after {at}"
        );
        at = rev;
        let (repo, rev) = (text("repo"), text("repoRev"));
        if let Some(known) = last.insert(repo, rev.clone()) {
            assert!(rev >= known, "a repo went back");
        }
    }
    // The third is asked for after each nap, an hour after the last time. They
    // have no server, and a day later that is given up.
    let start = now();
    for hours in 1..=26 {
        two.home.set_clock(start + hours * 3600);
        after(&two.home, HOUR_MS);
    }
    rests(&two.home);
    rests(&two.away);
    until("someone still waits", || {
        two.away.notifier().state().desk.going() == 0
    });
    assert_eq!(two.away.notifier().state().desk.next_ms(), None);
    let steps = hosted(&two.home, &two.space).rev;
    eprintln!("{sent} notices, {} updates, now at {steps:?}", told.len());
}

/// All that the listener was asked.
fn asked_all(two: &super::round::tests::Two) -> Vec<crate::space_support::Asked> {
    let asked = two.world.asked.lock().unwrap();
    let mut asked: Vec<_> = asked.clone();
    asked.retain(|asked| asked.at == READER);
    asked
}
