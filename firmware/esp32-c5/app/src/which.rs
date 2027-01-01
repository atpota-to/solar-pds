//! Which Wi-Fi network is joined: those that the settings know, in what order they are tried, and
//! what is done when one is lost. It knows nothing of the chip, so that a computer can go through
//! all of it in no time: `on_a_computer.rs`. What carries it out is in `wifi.rs`.

use std::time::Duration;

/// How many networks the settings can have.
pub const MOST: usize = 5;

/// For how long a start tries, if it has tried all once by then: after that the chip starts again.
const START: Duration = Duration::from_secs(30);

/// How long the strongest access point of a network has to let the board in and to give it an
/// address, if other networks are known.
const EACH: Duration = Duration::from_secs(20);

/// How long the other access points of that network have, each. Where there is only WPA2, a wrong
/// password takes ten seconds to be one.
const NEXT: Duration = Duration::from_secs(12);

/// How long a network has that does not say its name. It takes twelve seconds to look for it.
const UNSEEN: Duration = Duration::from_secs(30);

/// How long a network that was lost is tried for by itself, before the others are.
const SAME: Duration = Duration::from_secs(30);

/// How long the access point has that the board was at last. If it is there, two are enough, and if
/// it is not, the radio would go on looking for it for twelve.
const SHORTLY: Duration = Duration::from_secs(5);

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

/// An access point that was seen, and that the board could join with a password.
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
    /// It was not done with letting the board in when its time was over, or was not found by then.
    Late,
    /// Anything else, with ESP-IDF's number for it.
    Other(i32),
}

impl std::fmt::Display for No {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            No::Absent => write!(to, "it is not there"),
            No::Refused => write!(to, "it did not let the board in: is the password right?"),
            No::Silent => write!(to, "it let the board in and gave it no address"),
            No::Late => write!(to, "it did not let the board in in time"),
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

/// The access points that a network has, of those that were seen, the strongest first.
fn places(network: &Network, seen: &[Seen]) -> Vec<Place> {
    let of_it = |one: &&Seen| one.name == network.name.as_bytes();
    let mut of_it: Vec<&Seen> = seen.iter().filter(of_it).collect();
    of_it.sort_by_key(|one| -i32::from(one.signal));
    of_it.iter().map(|one| one.place).collect()
}

/// Whether there is an access point that does not say what its network is called.
fn some_hide(seen: &[Seen]) -> bool {
    seen.iter().any(|one| one.name.is_empty())
}

/// What is remembered from one round to the next.
#[derive(Default)]
struct Past {
    /// How many networks were asked for by name that were not seen.
    asked_for: usize,
}

/// Joins the first that it can, and says which that is. If there is none for a while, why not.
pub fn join(known: &[Network], radio: &mut impl Radio) -> Result<(usize, Place), No> {
    let until = radio.now() + START;
    let mut past = Past::default();
    loop {
        match round(known, radio, &mut past) {
            Ok(is_in) => return Ok(is_in),
            Err((why, left)) if radio.now() >= until && left <= past.asked_for => return Err(why),
            Err(_) => radio.pause(SHORT),
        }
    }
}

/// Stays in a network from now on: whenever it is lost that one is tried first, and then all.
pub fn stay(known: &[Network], radio: &mut impl Radio, mut is_in: (usize, Place)) -> ! {
    let mut past = Past::default();
    loop {
        if let Some(network) = known.get(is_in.0) {
            radio.until_lost(network);
        }
        is_in = again(known, radio, &mut past, is_in);
    }
}

/// Joins a network again after this one was lost.
fn again(
    known: &[Network],
    radio: &mut impl Radio,
    past: &mut Past,
    (which, place): (usize, Place),
) -> (usize, Place) {
    if let Some(network) = known.get(which) {
        let until = radio.now() + SAME;
        match radio.join(network, Some(place), SHORTLY) {
            Ok(place) => return (which, place),
            // Once is enough to say so.
            Err(why) => radio.not(network, why),
        }
        while radio.now() < until {
            let seen = radio.look();
            let mut at = places(network, &seen);
            if at.is_empty() && some_hide(&seen) {
                at.push(place);
            }
            if !at.is_empty()
                && let Ok(place) = one(network, radio, &at, EACH)
            {
                return (which, place);
            }
            radio.pause(SHORT);
        }
    }
    loop {
        if let Ok(is_in) = round(known, radio, past) {
            return is_in;
        }
        radio.pause(BETWEEN);
    }
}

/// Looks at what there is, and tries each network once that is there, in the order of the settings.
/// Then, if there is one that does not say its name, one of those that were not seen, each time the
/// next: to look for one takes as long as to look at all there is twice. If none can be joined, it
/// says why of the last that was there, and how many such there are.
fn round(
    known: &[Network],
    radio: &mut impl Radio,
    past: &mut Past,
) -> Result<(usize, Place), (No, usize)> {
    let most = if known.len() == 1 { START } else { EACH };
    let seen = radio.look();
    let all = known.iter().map(|network| places(network, &seen));
    let (there, mut unseen): (Vec<_>, Vec<_>) =
        (all.enumerate()).partition(|(_, places)| !places.is_empty());
    if !some_hide(&seen) {
        unseen.clear();
    }
    let count = unseen.len();
    let next = (count > 0).then(|| unseen.swap_remove(past.asked_for % count));
    let mut reason = No::Absent;
    for (which, places) in there.into_iter().chain(next) {
        let Some(network) = known.get(which) else {
            continue;
        };
        radio.tries(network);
        let is_unseen = places.is_empty();
        past.asked_for += usize::from(is_unseen);
        match one(
            network,
            radio,
            &places,
            if is_unseen { UNSEEN } else { most },
        ) {
            Ok(place) => return Ok((which, place)),
            Err(why) => {
                radio.not(network, why);
                if why != No::Absent {
                    reason = why;
                }
            }
        }
    }
    Err((reason, count))
}

/// Tries one network: each of its access points, the first of them for this long. If there is none
/// to try, whichever there is of its name. That it refused is only said if all of them did: another
/// network can have the same name, and one that is stronger.
fn one(
    network: &Network,
    radio: &mut impl Radio,
    places: &[Place],
    most: Duration,
) -> Result<Place, No> {
    let mut at: Vec<Option<Place>> = places.iter().copied().map(Some).collect();
    if at.is_empty() {
        at.push(None);
    }
    let (mut reason, mut count) = (No::Absent, 0);
    while let Some(place) = at.get(count).copied() {
        let why = match radio.join(network, place, if count == 0 { most } else { NEXT }) {
            Ok(place) => return Ok(place),
            Err(why) => why,
        };
        // Once can be a bad connection: then the password looks wrong as well.
        if at.len() == 1 && place.is_some() && matches!(why, No::Refused | No::Late | No::Other(_))
        {
            at.push(place);
        }
        reason = match (reason, why) {
            (No::Absent, why) | (why, No::Absent) => why,
            (No::Refused, why) | (why, _) => why,
        };
        count += 1;
        if count < at.len() {
            radio.pause(SHORT);
        }
    }
    Err(reason)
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
    fn the_strongest_comes_first() {
        let there = [
            seen("home", 1, -80),
            seen("neighbour", 2, -20),
            seen("home", 3, -50),
            seen("", 5, -10),
            seen("home", 6, -70),
        ];
        let at_home = [place(3), place(6), place(1)];
        assert_eq!(places(&network("home", ""), &there), at_home);
        assert_eq!(places(&network("work", ""), &there), []);
        assert!(some_hide(&there) && !some_hide(&there[..3]));
    }

    /// An access point, and what would come of trying it.
    #[derive(Clone)]
    struct Ap {
        name: &'static str,
        password: &'static str,
        signal: i8,
        /// From when to when it is there, in seconds.
        from: u64,
        until: u64,
        /// Whether it gives addresses, and whether it says its name.
        gives: bool,
        is_hidden: bool,
    }

    fn ap(name: &'static str, password: &'static str, signal: i8) -> Ap {
        Ap {
            name,
            password,
            signal,
            from: 0,
            until: EVER,
            gives: true,
            is_hidden: false,
        }
    }

    impl Ap {
        fn from(self, from: u64, until: u64) -> Ap {
            Ap {
                from,
                until,
                ..self
            }
        }
    }

    /// What a radio would do. The times are those of the emulator: a look takes five seconds, one
    /// through all channels for a name 11.5, and a wrong password ten where there is only WPA2.
    #[derive(Default)]
    struct Air {
        now: Duration,
        there: Vec<Ap>,
        /// How many of the next tries fail for no reason.
        bad_luck: u32,
        said: Vec<String>,
        looks: u32,
        joined: Option<(String, u64)>,
    }

    impl Air {
        fn of(there: &[Ap]) -> Air {
            Air {
                there: there.to_vec(),
                ..Air::default()
            }
        }

        fn is_there(&self, which: usize) -> bool {
            let now = self.now.as_secs();
            self.there[which].from <= now && now < self.there[which].until
        }

        fn count(&self, what: &str) -> usize {
            self.said.iter().filter(|said| *said == what).count()
        }

        /// As long as `time`, or as there is. `false` if it was cut short.
        fn takes(&mut self, time: f64, most: Duration) -> bool {
            let time = Duration::from_secs_f64(time);
            self.now += time.min(most);
            time <= most
        }
    }

    impl Radio for Air {
        fn now(&self) -> Duration {
            self.now
        }

        fn look(&mut self) -> Vec<Seen> {
            self.looks += 1;
            assert!(self.now.as_secs() < 20_000, "it goes on for ever");
            self.now += Duration::from_secs(5);
            let there = (0..self.there.len()).filter(|which| self.is_there(*which));
            there
                .map(|which| {
                    let one = &self.there[which];
                    let name = if one.is_hidden { "" } else { one.name };
                    seen(name, which as u8, one.signal)
                })
                .collect()
        }

        fn join(
            &mut self,
            network: &Network,
            at: Option<Place>,
            most: Duration,
        ) -> Result<Place, No> {
            assert!(!most.is_zero() && self.joined.is_none());
            let of_it = (0..self.there.len())
                .filter(|which| self.there[*which].name == network.name && self.is_there(*which));
            let which = match at {
                Some(at) => of_it
                    .filter(|which| *which == usize::from(at.channel))
                    .last(),
                None => of_it.max_by_key(|which| self.there[*which].signal),
            };
            let at_which = at.map_or("?".to_owned(), |at| at.channel.to_string());
            self.said.push(format!(
                "join {} {} at {at_which}",
                network.name, network.password
            ));
            let begun = self.now;
            if which.is_none() || at.is_none() {
                // Through all channels.
                if !self.takes(11.5, most) {
                    return Err(No::Late);
                }
            }
            let Some(which) = which else {
                return Err(No::Absent);
            };
            let left = most.saturating_sub(self.now - begun);
            if self.bad_luck > 0 {
                self.bad_luck -= 1;
                self.takes(1.0, left);
                return Err([No::Refused, No::Other(39)][self.bad_luck as usize % 2]);
            }
            let one = self.there[which].clone();
            if one.password != network.password {
                return Err(if self.takes(10.0, left) {
                    No::Refused
                } else {
                    No::Late
                });
            }
            if !one.gives {
                self.now += left;
                return Err(No::Silent);
            }
            if !self.takes(1.0, left) {
                return Err(No::Silent);
            }
            self.joined = Some((network.name.clone(), one.until));
            Ok(place(which as u8))
        }

        fn until_lost(&mut self, network: &Network) {
            let (name, until) = self.joined.take().unwrap();
            assert_eq!(name, network.name);
            // A test ends where nothing more happens.
            assert!(until < u64::MAX, "the end");
            self.now = self.now.max(Duration::from_secs(until));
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

    /// What is known of `home`, and of others that are not there.
    fn home_and(others: &[&str]) -> Vec<Network> {
        let others = others.iter().map(|name| network(name, "other"));
        [network("home", "right")]
            .into_iter()
            .chain(others)
            .collect()
    }

    #[test]
    fn a_start() {
        // One network.
        let mut air = Air::of(&[ap("home", "right", -50)]);
        assert_eq!(join(&home_and(&[]), &mut air), Ok((0, place(0))));
        assert_eq!((air.now.as_secs(), air.looks), (6, 1));

        // The first is not there, the second has a wrong password, the third is right.
        let known = [
            network("away", "x"),
            network("home", "wrong"),
            network("home", "right"),
        ];
        let mut air = Air::of(&[ap("home", "right", -50)]);
        assert_eq!(join(&known, &mut air), Ok((2, place(0))));
        let said = [
            "tries home",
            "join home wrong at 0",
            "join home wrong at 0",
            "not home: Refused",
            "tries home",
            "join home right at 0",
        ];
        assert_eq!(air.said, said);

        // A dead router costs its time and no more.
        let known = [network("dead", "x"), network("home", "right")];
        let dead = Ap {
            gives: false,
            ..ap("dead", "x", -50)
        };
        let mut air = Air::of(&[dead, ap("home", "right", -50)]);
        assert_eq!(join(&known, &mut air), Ok((1, place(1))));
        assert!(air.now < EACH + Duration::from_secs(8), "{:?}", air.now);

        // A wrong password says more than that another one is not there.
        let mut air = Air::of(&[ap("home", "changed", -50)]);
        assert_eq!(join(&home_and(&["away"]), &mut air), Err(No::Refused));

        // A bad connection looks like a wrong password, once.
        for bad_luck in [1, 2] {
            let mut air = Air::of(&[ap("home", "right", -50)]);
            air.bad_luck = bad_luck;
            assert_eq!(join(&home_and(&[]), &mut air), Ok((0, place(0))));
        }
    }

    /// An access point that is nearer and has the same name with another password, a neighbour's or
    /// a stranger's, or an old repeater, is not the end of it.
    #[test]
    fn several_of_one_name() {
        let two = [ap("home", "another", -40), ap("home", "right", -60)];
        for others in [&[][..], &["away"]] {
            let known = home_and(others);
            let mut air = Air::of(&two);
            assert_eq!(join(&known, &mut air), Ok((0, place(1))), "{:?}", air.said);
            assert!(air.now.as_secs() < 30, "{:?}", air.now);

            // Nor after a loss.
            let back = ap("home", "right", -60).from(60, 120);
            let last = ap("home", "right", -60).from(300, EVER);
            let mut air = Air::of(&[two[0].clone(), back, last]);
            air.now = Duration::from_secs(60);
            let said = stays(&known, &mut air);
            assert_eq!(said.last().unwrap(), "join home right at 2");
            assert!(air.now.as_secs() < 340, "{:?}", air.now);
        }
        // Each is asked, the strongest first, and the password is only wrong if all say so.
        let mut air = Air::of(&[
            ap("home", "a", -60),
            ap("home", "b", -40),
            ap("home", "c", -50),
        ]);
        assert_eq!(join(&home_and(&[]), &mut air), Err(No::Refused));
        let asked = [1, 2, 0].map(|at| format!("join home right at {at}"));
        assert_eq!(air.said[1..4], asked);
        let dead = Ap {
            gives: false,
            ..ap("home", "right", -60)
        };
        let mut air = Air::of(&[ap("home", "a", -50), dead.clone()]);
        assert_eq!(join(&home_and(&[]), &mut air), Err(No::Silent));
        // One that lets the board in and has no way on does not stand in front of another either.
        let near = Ap {
            signal: -30,
            ..dead
        };
        let mut air = Air::of(&[near, ap("home", "right", -50)]);
        assert_eq!(join(&home_and(&["away"]), &mut air), Ok((0, place(1))));
    }

    /// Each that is not there takes a long look through all channels for its name, so it is only
    /// asked for by name if there is one that does not say its own.
    #[test]
    fn those_that_are_not_seen() {
        let others = ["a", "b", "c", "d"];
        let known = home_and(&others);
        let mut air = Air::default();
        assert_eq!(join(&known, &mut air), Err(No::Absent));
        assert!(
            !air.said.iter().any(|said| said.starts_with("join")),
            "{:?}",
            air.said
        );
        assert!(
            air.now >= START && air.now < START + Duration::from_secs(8),
            "{:?}",
            air.now
        );

        // One that hides its name is found, whichever it is, and nobody has to wait for all.
        let hidden = |name| Ap {
            is_hidden: true,
            ..ap(name, "other", -50)
        };
        let mut air = Air::of(&[hidden("d")]);
        assert_eq!(join(&known, &mut air), Ok((4, place(0))), "{:?}", air.said);
        assert_eq!((air.count("join a other at ?"), air.looks), (1, 5));

        // A neighbour's hidden one is no reason to wait for over a minute for one that is back.
        let back = ap("home", "right", -50).from(0, 100);
        let mut air = Air::of(&[
            back.clone(),
            back.from(152, EVER),
            Ap {
                is_hidden: true,
                ..ap("neighbour", "?", -70)
            },
        ]);
        stays(&known, &mut air);
        assert!(air.now.as_secs() < 190, "{:?}", air.now);
    }

    /// What was joined, and when, until nothing happens any more.
    fn stays(known: &[Network], air: &mut Air) -> Vec<String> {
        let is_in = join(known, air).unwrap();
        let all = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stay(known, air, is_in);
        }));
        assert!(all.is_err());
        air.said.clone()
    }

    #[test]
    fn a_loss() {
        let known = [network("home", "right"), network("phone", "other")];
        let (home, phone) = (ap("home", "right", -50), ap("phone", "other", -50));
        // It is back soon: the same one, although the other is there.
        let mut air = Air::of(&[
            home.clone().from(0, 100),
            phone.clone(),
            home.clone().from(112, EVER),
        ]);
        let said = stays(&known, &mut air);
        assert!(!said.contains(&"tries phone".into()), "{said:?}");
        assert!(air.now.as_secs() < 125, "{:?}", air.now);

        // It is not back: the other one, soon after the time that it has for itself. And when the
        // first is there again, a network that works is not left for it.
        let mut air = Air::of(&[
            home.clone().from(0, 100),
            phone.clone(),
            home.clone().from(200, EVER),
        ]);
        let said = stays(&known, &mut air);
        assert_eq!(said.last().unwrap(), "join phone other at 1");
        assert!((130..150).contains(&air.now.as_secs()), "{:?}", air.now);

        // Nothing is there for a long time: it goes on trying, and says so once for the first.
        let mut air = Air::of(&[phone.from(0, 100), home.from(5_000, EVER)]);
        let said = stays(&known, &mut air);
        assert_eq!(said.last().unwrap(), "join home right at 1");
        assert!((5_000..5_030).contains(&air.now.as_secs()), "{:?}", air.now);
        assert_eq!(air.count("not phone: Late"), 1);
    }
}
