//! The radio, and the thread that keeps the board in one of the networks that the settings know.
//! Which one is tried when is in `which.rs`.

use crate::settings::Settings;
use crate::show::Net;
use crate::which::{self, Network, No, Place, Radio, Seen};
use crate::{board, screen};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How often a network was joined, or the board got another address.
static JOINED: AtomicU32 = AtomicU32::new(0);

/// The network that the board is in: another number each time one was joined.
pub fn is_in() -> Option<u32> {
    board::address().map(|_| JOINED.load(Ordering::Relaxed))
}

/// Joins one of the known networks, and stays in one of them from now on.
pub fn join(settings: &Settings) -> Result<(), String> {
    let (known, mut wrong) = which::known(|name| settings.get(name));
    for what in &wrong {
        println!("wifi: {what}");
    }
    if known.is_empty() {
        return Err(wrong.swap_remove(0));
    }
    let mut chip = Chip {
        begun: Instant::now(),
        lose_after: settings.number("lose_after")?.map(seconds),
        lose_for: seconds(settings.number("lose_for")?.unwrap_or(0)),
        nothing_until: Duration::ZERO,
    };
    board::wifi_start()?;
    let is_in = which::join(&known, &mut chip).map_err(|why| {
        screen::trouble(match why {
            No::Refused => "no Wi-Fi: wrong password?",
            _ => "no Wi-Fi",
        });
        format!("no Wi-Fi: {why}")
    })?;
    std::thread::Builder::new()
        .stack_size(16 * 1024)
        .spawn(move || which::stay(&known, &mut chip, is_in))
        .map_err(|error| format!("a thread for Wi-Fi: {error}"))?;
    Ok(())
}

fn seconds(count: u32) -> Duration {
    Duration::from_secs(count.into())
}

/// The radio of this chip.
struct Chip {
    begun: Instant,
    /// For a test: how long after it was joined the network is lost, once, and for how long there is
    /// none at all then.
    lose_after: Option<Duration>,
    lose_for: Duration,
    nothing_until: Duration,
}

impl Chip {
    /// For a test: whether there is no network now, whatever the radio says.
    fn has_nothing(&self) -> bool {
        self.now() < self.nothing_until
    }
}

impl Radio for Chip {
    fn now(&self) -> Duration {
        self.begun.elapsed()
    }

    fn look(&mut self) -> Vec<Seen> {
        let mut seen = board::wifi_look();
        if self.has_nothing() {
            seen.clear();
        }
        let seen = seen.iter().map(|one| Seen {
            name: one.name().to_owned(),
            place: Place {
                bssid: one.bssid,
                channel: one.channel,
            },
            signal: one.signal,
        });
        seen.collect()
    }

    fn join(&mut self, network: &Network, at: Option<Place>, most: Duration) -> Result<Place, No> {
        if self.has_nothing() {
            return Err(No::Absent);
        }
        let mut place = board::AccessPoint::default();
        if let Some(at) = at {
            (place.bssid, place.channel) = (at.bssid, at.channel);
        }
        board::wifi_join(&network.name, &network.password, &mut place, most).map_err(why)?;
        says_joined(network);
        Ok(Place {
            bssid: place.bssid,
            channel: place.channel,
        })
    }

    fn until_lost(&mut self, network: &Network) {
        let after = self.lose_after.take();
        let until = after.map(|after| self.now() + after);
        let mut address = board::address();
        loop {
            let left = until.map(|until| until.saturating_sub(self.now()));
            if board::wifi_lost(left) {
                return println!("wifi: {:?} is lost", network.name);
            }
            if left.is_some_and(|left| left.is_zero()) {
                self.nothing_until = self.now() + self.lose_for;
                board::wifi_leave();
            }
            // It can have another one without having lost the network.
            let is = board::address();
            if is.is_some() && is != address {
                address = is;
                says_joined(network);
            }
        }
    }

    fn pause(&mut self, time: Duration) {
        std::thread::sleep(time);
    }

    fn tries(&mut self, network: &Network) {
        println!("wifi: joining {:?}", network.name);
        screen::network(Net::Joining(network.name.clone()));
    }

    fn not(&mut self, network: &Network, why: No) {
        println!("wifi: {:?}: {why}", network.name);
    }
}

/// Says in which network the board is, and where.
fn says_joined(network: &Network) {
    let Some(address) = board::address() else {
        return;
    };
    JOINED.fetch_add(1, Ordering::Relaxed);
    println!("wifi: connected, address {address}, in {:?}", network.name);
    screen::network(Net::Joined {
        name: network.name.clone(),
        address: address.to_string(),
    });
}

/// What one of ESP-IDF's numbers means: below 256 they are its `wifi_err_reason_t`.
fn why(number: i32) -> No {
    match number {
        // Not found, or only with less than WPA2.
        201 | 210..=212 => No::Absent,
        // How a wrong password ends depends on the access point.
        2 | 14 | 15 | 202 | 204 => No::Refused,
        // `ESP_ERR_NOT_FOUND`
        0x105 => No::Silent,
        other => No::Other(other),
    }
}
