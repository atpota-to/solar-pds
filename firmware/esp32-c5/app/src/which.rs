//! Which Wi-Fi network is joined: those that the settings know, in what order they are tried, and
//! what is done when one is lost. It knows nothing of the chip, so that a computer can go through
//! all of it in no time: `on_a_computer.rs`. What carries it out is in `wifi.rs`.

use std::time::Duration;

/// How many networks the settings can have.
pub const MOST: usize = 5;

/// For how long a start tries, if it has tried all once by then: after that the chip starts again.
const START: Duration = Duration::from_secs(30);

/// How long each network has, if there are others: to let the board in, and to give it an address.
const EACH: Duration = Duration::from_secs(20);

/// How long a network that was lost is tried for by itself, before the others are.
const SAME: Duration = Duration::from_secs(30);

/// How long nothing is tried after none could be joined.
const BETWEEN: Duration = Duration::from_secs(10);

/// The same after one try.
const SHORT: Duration = Duration::from_secs(1);

/// A network that the settings know. It has no way to be shown, since the password is in it.
pub struct Network {
    /// What it is called.
    pub name: String,
    /// Its password.
    pub password: String,
}

/// Which access point it is, of those that a network may have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Its address.
    pub bssid: [u8; 6],
    /// Its channel.
    pub channel: u8,
}

/// An access point that was seen.
pub struct Seen {
    /// The name of its network. It is empty if that is hidden.
    pub name: Vec<u8>,
    /// Which one it is.
    pub place: Place,
    /// How strong it is, in dBm.
    pub signal: i8,
}

/// Why a network could not be joined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    /// It is not there.
    Absent,
    /// It was asked, and it looks as if the password were wrong.
    Refused,
    /// It let the board in and gave it no address.
    Silent,
    /// Anything else, with ESP-IDF's number for it.
    Other(i32),
}

impl std::fmt::Display for No {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            No::Absent => write!(to, "it is not there"),
            No::Refused => write!(to, "it did not let the board in: is the password right?"),
            No::Silent => write!(to, "it let the board in and gave it no address"),
            No::Other(reason) => write!(to, "ESP-IDF's reason {reason}"),
        }
    }
}

/// What this needs of a chip.
pub trait Radio {
    /// How long it has run.
    fn now(&self) -> Duration;
    /// Looks at what there is. What cannot be looked at is as if nothing were there.
    fn look(&mut self) -> Vec<Seen>;
    /// Tries once to join a network, for this long at most, and says at which access point it did.
    /// If none is given, whichever is the strongest.
    fn join(&mut self, network: &Network, at: Option<Place>, most: Duration) -> Result<Place, No>;
    /// Waits until the network that it is in, this one, is lost.
    fn until_lost(&mut self, network: &Network);
    /// Waits.
    fn pause(&mut self, time: Duration);
    /// Says that this network is tried.
    fn tries(&mut self, network: &Network);
    /// Says that this one could not be joined, or was lost, and why.
    fn not(&mut self, network: &Network, why: No);
}

/// What the lines of the network with this number are called, counted from 0.
pub fn lines(number: usize) -> (String, String) {
    match number {
        0 => ("ssid".into(), "password".into()),
        _ => (
            format!("ssid{}", number + 1),
            format!("password{}", number + 1),
        ),
    }
}

/// The networks that the settings have, the first first, and what is wrong with others.
pub fn known<'a>(get: impl Fn(&str) -> Option<&'a str>) -> (Vec<Network>, Vec<String>) {
    let (mut all, mut wrong) = (Vec::new(), Vec::new());
    for number in 0..MOST {
        let (ssid, password) = lines(number);
        match (get(&ssid), get(&password)) {
            (None, None) => {}
            (Some(_), None) => {
                wrong.push(format!("the settings have `{ssid}` and no `{password}`"))
            }
            (None, Some(_)) => {
                wrong.push(format!("the settings have `{password}` and no `{ssid}`"))
            }
            (Some(name), Some(_)) if name.len() > 32 => {
                wrong.push(format!(
                    "`{ssid}` is longer than the 32 bytes that a name can have"
                ));
            }
            (Some(_), Some(secret)) if !is_password(secret) => {
                wrong.push(format!("`{password}` is not 8 to 63 signs long"));
            }
            (Some(name), Some(secret)) => all.push(Network {
                name: name.to_owned(),
                password: secret.to_owned(),
            }),
        }
    }
    if all.is_empty() && wrong.is_empty() {
        wrong.push("the settings do not say `ssid`".into());
    }
    (all, wrong)
}

/// Whether WPA2 and WPA3 take this for a password. Of 64 digits it is the key itself.
pub fn is_password(secret: &str) -> bool {
    (8..=63).contains(&secret.len())
        || secret.len() == 64 && secret.bytes().all(|digit| digit.is_ascii_hexdigit())
}

/// Whom to try, one after the other: those that were seen, in the order of the settings and at the
/// strongest of their access points, and then the others, whose names may be hidden.
pub fn order(known: &[Network], seen: &[Seen]) -> Vec<(usize, Option<Place>)> {
    let places = known.iter().map(|network| strongest(network, seen));
    let (there, not_seen): (Vec<_>, Vec<_>) =
        places.enumerate().partition(|(_, place)| place.is_some());
    [there, not_seen].concat()
}

/// The strongest access point of a network.
fn strongest(network: &Network, seen: &[Seen]) -> Option<Place> {
    let of_it = seen
        .iter()
        .filter(|one| one.name == network.name.as_bytes());
    of_it.max_by_key(|one| one.signal).map(|one| one.place)
}

/// Joins the first that it can, and says which that is. If there is none for a while, why not.
pub fn join(known: &[Network], radio: &mut impl Radio) -> Result<(usize, Place), No> {
    let until = radio.now() + START;
    loop {
        match round(known, radio) {
            Err(_) if radio.now() < until => radio.pause(SHORT),
            done => return done,
        }
    }
}

/// Stays in a network from now on: whenever it is lost that one is tried first, and then all.
pub fn stay(known: &[Network], radio: &mut impl Radio, mut is_in: (usize, Place)) -> ! {
    loop {
        if let Some(network) = known.get(is_in.0) {
            radio.until_lost(network);
        }
        is_in = again(known, radio, is_in);
    }
}

/// Joins a network again after this one was lost.
fn again(known: &[Network], radio: &mut impl Radio, was_in: (usize, Place)) -> (usize, Place) {
    let (which, place) = was_in;
    if let Some(network) = known.get(which) {
        let until = radio.now() + SAME;
        let mut at = Some(place);
        while radio.now() < until {
            let left = until.saturating_sub(radio.now());
            match radio.join(network, at, left.min(EACH)) {
                Ok(place) => return (which, place),
                // Once is enough to say so.
                Err(why) if at.is_some() => radio.not(network, why),
                Err(_) => {}
            }
            at = None;
            radio.pause(SHORT);
        }
    }
    loop {
        if let Ok(is_in) = round(known, radio) {
            return is_in;
        }
        radio.pause(BETWEEN);
    }
}

/// Looks at what there is, and tries each network once. If none can be joined, it says why of the
/// last that was there.
fn round(known: &[Network], radio: &mut impl Radio) -> Result<(usize, Place), No> {
    let most = if known.len() == 1 { START } else { EACH };
    let mut reason = No::Absent;
    let seen = radio.look();
    for (which, at) in order(known, &seen) {
        let Some(network) = known.get(which) else {
            continue;
        };
        radio.tries(network);
        match one(network, radio, at, most) {
            Ok(place) => return Ok((which, place)),
            Err(why) => {
                radio.not(network, why);
                if why != No::Absent {
                    reason = why;
                }
            }
        }
    }
    Err(reason)
}

/// Tries one network for so long, and not as long if it is not there or refuses twice. Once can be
/// a bad connection: then the password looks wrong as well.
fn one(
    network: &Network,
    radio: &mut impl Radio,
    mut at: Option<Place>,
    most: Duration,
) -> Result<Place, No> {
    let until = radio.now() + most;
    let mut refused = false;
    loop {
        let left = until.saturating_sub(radio.now());
        let why = match radio.join(network, at, left) {
            Ok(place) => return Ok(place),
            Err(why) => why,
        };
        let is_over = match why {
            No::Absent => at.is_none(),
            No::Refused => std::mem::replace(&mut refused, true),
            No::Silent | No::Other(_) => false,
        };
        if is_over || radio.now() + SHORT >= until {
            return Err(why);
        }
        // Another access point of it may do better, but not with that password.
        if why != No::Refused {
            at = None;
        }
        radio.pause(SHORT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn network(name: &str, password: &str) -> Network {
        Network {
            name: name.into(),
            password: password.into(),
        }
    }

    fn place(number: u8) -> Place {
        Place {
            bssid: [2, 0, 0, 0, 0, number],
            channel: number,
        }
    }

    fn seen(name: &str, number: u8, signal: i8) -> Seen {
        Seen {
            name: name.into(),
            place: place(number),
            signal,
        }
    }

    fn read(lines: &[(&str, &str)]) -> (Vec<(String, String)>, Vec<String>) {
        let lines: BTreeMap<_, _> = lines.iter().copied().collect();
        let (all, wrong) = known(|name| lines.get(name).copied());
        let all = all.into_iter().map(|one| (one.name, one.password));
        (all.collect(), wrong)
    }

    #[test]
    fn what_the_settings_know() {
        let of = |name: &str, password: &str| (name.to_owned(), password.to_owned());
        // As every card was until now.
        let (all, wrong) = read(&[("ssid", "home"), ("password", "with = in it")]);
        assert_eq!((all, wrong.len()), (vec![of("home", "with = in it")], 0));
        // Gaps, and the same name twice.
        let (all, wrong) = read(&[
            ("ssid2", "home"),
            ("password2", "the new one"),
            ("ssid5", "home"),
            ("password5", "the old one"),
            ("ssid6", "one too many"),
        ]);
        let both = vec![of("home", "the new one"), of("home", "the old one")];
        assert_eq!((all, wrong.len()), (both, 0));
        // What is wrong with one is said, without any password, and the others are still known.
        let long = "x".repeat(33);
        let (all, wrong) = read(&[
            ("ssid", "home"),
            ("password2", "secret number two"),
            ("ssid3", &long),
            ("password3", "secret number three"),
            ("ssid4", "cafe"),
            ("password4", "secret"),
            ("ssid5", "work"),
            ("password5", "secret number five"),
        ]);
        assert_eq!(all, [of("work", "secret number five")]);
        assert_eq!(
            wrong,
            [
                "the settings have `ssid` and no `password`",
                "the settings have `password2` and no `ssid2`",
                "`ssid3` is longer than the 32 bytes that a name can have",
                "`password4` is not 8 to 63 signs long",
            ]
        );
        assert_eq!(read(&[]).1, ["the settings do not say `ssid`"]);
        assert!(is_password(&"0aF".repeat(22)[..64]) && !is_password(&"x".repeat(64)));
    }

    #[test]
    fn the_order() {
        let known = [
            network("home", "new"),
            network("phone", ""),
            network("home", "old"),
            network("work", ""),
        ];
        let there = [
            seen("home", 1, -80),
            seen("neighbour", 2, -20),
            seen("home", 3, -50),
            seen("work", 4, -90),
            seen("", 5, -10),
            seen("home", 6, -70),
        ];
        let at_home = Some(place(3));
        let those = [(0, at_home), (2, at_home), (3, Some(place(4))), (1, None)];
        assert_eq!(order(&known, &there), those);
        let none: Vec<_> = (0..4).map(|which| (which, None)).collect();
        assert_eq!(order(&known, &[]), none);
    }

    /// What a radio would do: which networks there are, from when to when, and with which password.
    #[derive(Default)]
    struct Air {
        now: Duration,
        /// Name, password, whether it gives addresses, from when and until when it is there.
        there: Vec<(&'static str, &'static str, bool, u64, u64)>,
        /// How many of the next tries fail for no reason.
        bad_luck: u32,
        said: Vec<String>,
        joined: Option<(String, u64)>,
    }

    impl Air {
        fn at(&self, name: &str) -> Option<(usize, &'static str, bool)> {
            let now = self.now.as_secs();
            let is = self
                .there
                .iter()
                .position(|one| one.0 == name && one.3 <= now && now < one.4);
            is.map(|at| (at, self.there[at].1, self.there[at].2))
        }

        fn takes(&mut self, seconds: u64) {
            self.now += Duration::from_secs(seconds);
            self.said.push(format!("{}", self.now.as_secs()));
        }
    }

    impl Radio for Air {
        fn now(&self) -> Duration {
            self.now
        }

        fn look(&mut self) -> Vec<Seen> {
            self.now += Duration::from_secs(4);
            let names: Vec<_> = self.there.iter().map(|one| one.0).collect();
            let there = names
                .into_iter()
                .filter_map(|name| Some((name, self.at(name)?.0)));
            there.map(|(name, at)| seen(name, at as u8, -50)).collect()
        }

        fn join(
            &mut self,
            network: &Network,
            at: Option<Place>,
            most: Duration,
        ) -> Result<Place, No> {
            assert!(!most.is_zero() && self.joined.is_none());
            self.said
                .push(format!("join {} {}", network.name, network.password));
            self.now += Duration::from_secs(if at.is_some() { 1 } else { 4 });
            if self.bad_luck > 0 {
                self.bad_luck -= 1;
                return Err([No::Refused, No::Other(39)][self.bad_luck as usize % 2]);
            }
            match self.at(&network.name) {
                None => Err(No::Absent),
                Some((_, password, _)) if password != network.password => Err(No::Refused),
                Some((_, _, false)) => {
                    self.now += most;
                    Err(No::Silent)
                }
                Some((which, ..)) => {
                    let until = self.there[which].4;
                    self.joined = Some((network.name.clone(), until));
                    Ok(place(which as u8))
                }
            }
        }

        fn until_lost(&mut self, network: &Network) {
            let (name, until) = self.joined.take().unwrap();
            assert_eq!(name, network.name);
            // A test ends where nothing more happens.
            assert!(until < u64::MAX, "the end");
            self.now = Duration::from_secs(until);
        }

        fn pause(&mut self, time: Duration) {
            self.now += time;
        }

        fn tries(&mut self, network: &Network) {
            self.said.push(format!("tries {}", network.name));
        }

        fn not(&mut self, network: &Network, why: No) {
            self.said.push(format!("not {}: {why:?}", network.name));
        }
    }

    const EVER: u64 = u64::MAX;

    #[test]
    fn a_start() {
        // One network.
        let mut air = Air {
            there: vec![("home", "right", true, 0, EVER)],
            ..Air::default()
        };
        let one = [network("home", "right")];
        assert_eq!(join(&one, &mut air), Ok((0, place(0))));
        assert_eq!(air.now.as_secs(), 5);

        // The first is not there, the second has a wrong password, the third is right.
        let known = [
            network("away", "x"),
            network("home", "wrong"),
            network("home", "right"),
        ];
        let mut air = Air {
            there: vec![("home", "right", true, 0, EVER)],
            ..Air::default()
        };
        assert_eq!(join(&known, &mut air), Ok((2, place(0))));
        let said = [
            "tries home",
            "join home wrong",
            "join home wrong",
            "not home: Refused",
            "tries home",
            "join home right",
        ];
        assert_eq!(air.said, said);

        // A dead router costs its time and no more. What was not seen is tried as well.
        let known = [network("dead", "x"), network("home", "right")];
        let mut air = Air {
            there: vec![
                ("dead", "x", false, 0, EVER),
                ("home", "right", true, 8, EVER),
            ],
            ..Air::default()
        };
        assert_eq!(join(&known, &mut air), Ok((1, place(1))));
        assert!(air.now < EACH + Duration::from_secs(12), "{:?}", air.now);

        // None: each was tried, more than once if there was time, and then it is over.
        let mut air = Air::default();
        assert_eq!(join(&known, &mut air), Err(No::Absent));
        let tried = |name: &str| {
            air.said
                .iter()
                .filter(|said| **said == format!("join {name}"))
                .count()
        };
        assert!(tried("dead x") > 1 && tried("home right") > 1);
        assert!(air.now >= START && air.now < START * 2, "{:?}", air.now);

        // A wrong password says more than that another one is not there.
        let mut air = Air {
            there: vec![("home", "changed", true, 0, EVER)],
            ..Air::default()
        };
        let known = [network("home", "right"), network("away", "x")];
        assert_eq!(join(&known, &mut air), Err(No::Refused));

        // A bad connection looks like a wrong password, once.
        let mut air = Air {
            there: vec![("home", "right", true, 0, EVER)],
            bad_luck: 2,
            ..Air::default()
        };
        assert_eq!(join(&one, &mut air), Ok((0, place(0))));
    }

    /// What was joined, and when, until nothing happens any more.
    fn stays(known: &[Network], air: &mut Air) -> Vec<String> {
        let is_in = join(known, air).unwrap();
        air.takes(0);
        let all = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stay(known, air, is_in);
        }));
        assert!(all.is_err());
        air.said.clone()
    }

    #[test]
    fn a_loss() {
        let known = [network("home", "right"), network("phone", "other")];
        // It is back soon: the same one, although the other is there.
        let mut air = Air {
            there: vec![
                ("home", "right", true, 0, 100),
                ("phone", "other", true, 0, EVER),
                ("home", "right", true, 112, EVER),
            ],
            ..Air::default()
        };
        let said = stays(&known, &mut air);
        assert!(!said.contains(&"tries phone".into()), "{said:?}");
        assert!(air.now.as_secs() < 120);

        // It is not back: the other one, soon after the time that it has for itself. And when the
        // first is there again, a network that works is not left for it.
        let mut air = Air {
            there: vec![
                ("home", "right", true, 0, 100),
                ("phone", "other", true, 0, EVER),
                ("home", "right", true, 200, EVER),
            ],
            ..Air::default()
        };
        let said = stays(&known, &mut air);
        assert_eq!(said.last().unwrap(), "join phone other");
        assert!((130..150).contains(&air.now.as_secs()), "{:?}", air.now);

        // Nothing is there for a long time: it goes on trying, and says so once for the first.
        let mut air = Air {
            there: vec![
                ("phone", "other", true, 0, 100),
                ("home", "right", true, 5_000, EVER),
            ],
            ..Air::default()
        };
        let said = stays(&known, &mut air);
        assert_eq!(said.last().unwrap(), "join home right");
        assert!((5_000..5_030).contains(&air.now.as_secs()), "{:?}", air.now);
    }
}
