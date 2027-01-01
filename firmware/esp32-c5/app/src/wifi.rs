//! The radio, and the thread that keeps the board in one of the networks that the settings know.
//! Which one is tried when is in `which.rs`.

use crate::settings::Settings;
use crate::show::Net;
use crate::which::{self, End, Last, Network, No, Place, Radio, Seen};
use crate::{CARD, board, screen};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// What the screen says if no network is known and the setup is shut: see `portal.rs`.
pub const NONE: &str = "no Wi-Fi is set: hold the button";

/// What file says where the board is, for the next start.
const LAST: &str = "wifi.last";

/// How much weaker than it was, in dB, an access point has to be for the next start to look whether
/// there is a better one.
const WEAKER: i8 = 15;

/// How often a network was joined, or the board got another address.
static JOINED: AtomicU32 = AtomicU32::new(0);

/// The network that the board is in: another number each time one was joined.
pub fn is_in() -> Option<u32> {
    board::address().map(|_| JOINED.load(Ordering::Relaxed))
}

/// Says that a network is of no use, by the number that [`is_in`] gave before this was found out:
/// it let the board in and gave it an address, and whom the board needs does not answer there. If
/// the board is still in it and knows others, it leaves it to look whether one of them is there. If
/// so it joins that one. If not, or if it cannot, it comes back, some seven seconds later. It does
/// that once in ten minutes at most, however often this is said. To say it takes no time. Whoever
/// does should have tried for some minutes.
pub fn no_use(network: u32) {
    if is_in() == Some(network) {
        board::wifi_no_use();
    }
}

/// Joins one of the known networks, and stays in one of them from now on.
pub fn join(settings: &Settings) -> Result<(), String> {
    let (known, mut wrong) = which::known(|name| settings.get(name));
    for what in &wrong {
        println!("wifi: {what}");
    }
    if known.is_empty() {
        screen::trouble(NONE);
        return Err(wrong.swap_remove(0));
    }
    let mut chip = Chip {
        begun: Instant::now(),
        lose_after: settings.number("lose_after")?.map(seconds),
        lose_for: seconds(settings.number("lose_for")?.unwrap_or(0)),
        nothing_until: Duration::ZERO,
        last: std::fs::read_to_string(format!("{CARD}/{LAST}"))
            .ok()
            .and_then(|text| Last::read(&text)),
        refused: None,
    };
    board::wifi_start()?;
    let joined = which::join(&known, &mut chip).map_err(|why| {
        screen::trouble(match why {
            No::Refused => "no Wi-Fi: wrong password?",
            _ => "no Wi-Fi",
        });
        format!("no Wi-Fi: {why}")
    })?;
    if let Some(after) = settings.number("no_use_after")? {
        // For a test: somebody says so of each network, again and again.
        let says = move || loop {
            let network = is_in();
            std::thread::sleep(seconds(after));
            network.map(no_use);
        };
        let thread = std::thread::Builder::new().stack_size(4 * 1024);
        thread
            .spawn(says)
            .map_err(|error| format!("a thread: {error}"))?;
    }
    std::thread::Builder::new()
        .stack_size(16 * 1024)
        .spawn(move || which::stay(&known, &mut chip, joined))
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
    /// Where the board is or was, as the card has it.
    last: Option<Last>,
    /// The last network that refused the password, until it takes one.
    refused: Option<String>,
}

impl Chip {
    /// For a test: whether there is no network now, whatever the radio says.
    fn has_nothing(&self) -> bool {
        self.now() < self.nothing_until
    }

    /// Writes down where the board is, if that is not what the card has.
    fn is_at(&mut self, last: Last) {
        let path = format!("{CARD}/{LAST}");
        let is_same = |was: &Last| (&was.name, was.place) == (&last.name, last.place);
        let written = match self.last.take_if(|was| is_same(was)) {
            // It was moved, or something is in the way.
            Some(was) if last.signal < was.signal.saturating_sub(WEAKER) => {
                std::fs::remove_file(path)
            }
            Some(was) => {
                self.last = Some(was);
                Ok(())
            }
            None => {
                let written = std::fs::write(path, last.text());
                self.last = Some(last);
                written
            }
        };
        if let Err(error) = written {
            println!("wifi: where it is was not written down: {error}");
        }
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
        // One of a known name that is open, or asks for a user's name as well, is another network.
        let seen = seen.iter().filter(|one| one.fits).map(|one| Seen {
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
        // It can be known twice, with another password.
        self.refused.take_if(|name| *name == network.name);
        says_joined(network, self.refused.as_ref());
        let (signal, place) = (
            place.signal,
            Place {
                bssid: place.bssid,
                channel: place.channel,
            },
        );
        self.is_at(Last {
            name: network.name.clone(),
            place,
            signal,
        });
        Ok(place)
    }

    fn was_at(&mut self, network: &Network) -> Option<Place> {
        let last = self.last.as_ref().filter(|last| last.name == network.name);
        last.map(|last| last.place)
    }

    fn until(&mut self, network: &Network) -> End {
        let after = self.lose_after.take();
        let until = after.map(|after| self.now() + after);
        let mut address = board::address();
        loop {
            let left = until.map(|until| until.saturating_sub(self.now()));
            match board::wifi_wait(left) {
                board::Wifi::Lost => {
                    println!("wifi: {:?} is lost", network.name);
                    return End::Lost;
                }
                board::Wifi::NoUse => {
                    println!("wifi: {:?} is said to be of no use", network.name);
                    return End::NoUse;
                }
                board::Wifi::Else => {}
            }
            if left.is_some_and(|left| left.is_zero()) {
                self.nothing_until = self.now() + self.lose_for;
                board::wifi_leave();
            }
            // It can have another one without having lost the network.
            let is = board::address();
            if is.is_some() && is != address {
                address = is;
                says_joined(network, self.refused.as_ref());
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
        if why == No::Refused {
            self.refused = Some(network.name.clone());
        }
    }
}

/// Says in which network the board is, and where, and which other one refused the password.
fn says_joined(network: &Network, refused: Option<&String>) {
    let Some(address) = board::address() else {
        return;
    };
    JOINED.fetch_add(1, Ordering::Relaxed);
    println!("wifi: connected, address {address}, in {:?}", network.name);
    screen::network(Net::Joined {
        name: network.name.clone(),
        address: address.to_string(),
        refused: refused.cloned(),
    });
}

/// What one of ESP-IDF's numbers means: below 256 they are its `wifi_err_reason_t`.
fn why(number: i32) -> No {
    match number {
        // Not found, or only with less than WPA2.
        201 | 210..=212 => No::Absent,
        // How a wrong password ends depends on the access point.
        2 | 14 | 15 | 202 | 204 => No::Refused,
        // `ESP_ERR_NOT_FOUND` and `ESP_ERR_TIMEOUT`
        0x105 => No::Silent,
        0x107 => No::Late,
        other => No::Other(other),
    }
}
