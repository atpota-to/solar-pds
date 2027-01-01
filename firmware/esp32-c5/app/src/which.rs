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

/// A network that was lost so often in so long is taken for one that comes and goes. For as long it
/// is tried after the others, and so is one of which somebody said that it is of no use.
const OFTEN: usize = 3;
const WHILE: Duration = Duration::from_secs(600);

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

/// Where the board is, as it is written down for the next start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Last {
    /// What the network is called.
    pub name: String,
    /// At which of its access points the board is.
    pub place: Place,
    /// How strong that was when it was written down, in dBm.
    pub signal: i8,
}

impl Last {
    /// As a line of text.
    pub fn text(&self) -> String {
        let bssid: String = (self.place.bssid.iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let (channel, signal, name) = (self.place.channel, self.signal, &self.name);
        format!("{bssid} {channel} {signal} {name}\n")
    }

    /// From that, if it is all there.
    pub fn read(text: &str) -> Option<Last> {
        let mut parts = text.strip_suffix('\n')?.splitn(4, ' ');
        let address = parts.next()?;
        let mut bssid = [0; 6];
        if address.len() != 2 * bssid.len() {
            return None;
        }
        for (n, byte) in bssid.iter_mut().enumerate() {
            *byte = u8::from_str_radix(address.get(2 * n..2 * n + 2)?, 16).ok()?;
        }
        let channel = parts.next()?.parse().ok().filter(|channel| *channel > 0)?;
        let signal = parts.next()?.parse().ok()?;
        Some(Last {
            name: parts.next()?.to_owned(),
            place: Place { bssid, channel },
            signal,
        })
    }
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

/// How it ended with a network that the board was in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It was lost.
    Lost,
    /// The board is still in it, and somebody says that it is of no use: whom they ask for does not
    /// answer there.
    NoUse,
}

/// What this needs of a chip.
pub trait Radio {
    /// How long it has run.
    fn now(&self) -> Duration;
    /// Looks at what there is. What cannot be looked at is as if nothing were there. If it is in a
    /// network, it leaves that first.
    fn look(&mut self) -> Vec<Seen>;
    /// Tries once to join a network, for this long at most, and says at which access point it did.
    /// If none is given, whichever is the strongest. If it is in one, it leaves that first.
    fn join(&mut self, network: &Network, at: Option<Place>, most: Duration) -> Result<Place, No>;
    /// Where the board was before this start, if it was in this network.
    fn was_at(&mut self, network: &Network) -> Option<Place>;
    /// Waits until the network that it is in, this one, is lost, or is said to be of no use.
    fn until(&mut self, network: &Network) -> End;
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
    /// Which networks were lost in the last while, and when.
    losses: Vec<(usize, Duration)>,
    /// Until when each network is tried after the others.
    last: [Duration; MOST],
}

impl Past {
    /// Whether this network is tried after the others.
    fn is_last(&self, which: usize, now: Duration) -> bool {
        self.last.get(which).is_some_and(|until| now < *until)
    }

    /// Whether the others are to be looked at now, in place of this network, with which it ended
    /// like this. That is only so once in a while, or the board would go from one to the other and
    /// back for as long as none is any good.
    fn doubts(&mut self, known: &[Network], which: usize, end: End, now: Duration) -> bool {
        if end == End::Lost {
            self.losses.retain(|(_, at)| now < *at + WHILE);
            self.losses.push((which, now));
            if self.losses.iter().filter(|(one, _)| *one == which).count() < OFTEN {
                return false;
            }
        }
        if self.is_last(which, now) {
            return false;
        }
        // It can be there twice, with another password.
        let name = known.get(which).map(|one| &one.name);
        for (one, last) in known.iter().zip(&mut self.last) {
            if Some(&one.name) == name {
                *last = now + WHILE;
            }
        }
        true
    }
}

/// Joins the first that it can, and says which that is. If there is none for a while, why not. If
/// the board was in the first of the settings at last, it goes back to where it was without a look
/// at all there is, which takes longer than all else of a start.
pub fn join(known: &[Network], radio: &mut impl Radio) -> Result<(usize, Place), No> {
    if let Some(first) = known.first()
        && let Some(place) = radio.was_at(first)
    {
        radio.tries(first);
        match radio.join(first, Some(place), SHORTLY) {
            Ok(place) => return Ok((0, place)),
            Err(why) => radio.not(first, why),
        }
    }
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

/// Stays in a network from now on: whenever it is lost that one is tried first, and then all. If it
/// comes and goes, or is of no use, one of the others that are there is taken, if it can be joined.
pub fn stay(known: &[Network], radio: &mut impl Radio, mut is_in: (usize, Place)) -> ! {
    let mut past = Past::default();
    loop {
        let end = match known.get(is_in.0) {
            Some(network) => radio.until(network),
            None => End::Lost,
        };
        let mut is_out = end == End::Lost;
        if past.doubts(known, is_in.0, end, radio.now()) {
            match another(known, radio, &past, is_in.0) {
                Ok(other) => {
                    is_in = other;
                    continue;
                }
                Err(was_left) => is_out |= was_left,
            }
        }
        if is_out {
            is_in = again(known, radio, &mut past, is_in);
        }
    }
}

/// Joins another network than this one, of those that are there and are not tried last themselves.
/// If it cannot, it says whether it looked, for which it had to leave this one.
fn another(
    known: &[Network],
    radio: &mut impl Radio,
    past: &Past,
    than: usize,
) -> Result<(usize, Place), bool> {
    let (now, name) = (radio.now(), known.get(than).map(|one| &one.name));
    let others = || {
        (known.iter().enumerate())
            .filter(|(which, one)| Some(&one.name) != name && !past.is_last(*which, now))
    };
    if others().next().is_none() {
        return Err(false);
    }
    let seen = radio.look();
    for (which, network) in others() {
        let places = places(network, &seen);
        if places.is_empty() {
            continue;
        }
        radio.tries(network);
        match one(network, radio, &places, EACH) {
            Ok(place) => return Ok((which, place)),
            Err(why) => radio.not(network, why),
        }
    }
    Err(true)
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

/// Looks at what there is, and tries each network once that is there, in the order of the settings,
/// but for those that are tried last.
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
    let (mut there, mut unseen): (Vec<_>, Vec<_>) =
        (all.enumerate()).partition(|(_, places)| !places.is_empty());
    let now = radio.now();
    there.sort_by_key(|(which, _)| past.is_last(*which, now));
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
        /// Which networks are of no use. Somebody says so every minute while the board is in one.
        useless: Vec<&'static str>,
        /// Where the board was before this start.
        last: Option<(&'static str, u8)>,
        /// What was joined, and when.
        was_in: Vec<(String, u64)>,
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
            self.joined = None;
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
            assert!(!most.is_zero());
            self.joined = None;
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
            self.was_in.push((network.name.clone(), self.now.as_secs()));
            Ok(place(which as u8))
        }

        fn was_at(&mut self, network: &Network) -> Option<Place> {
            let (_, at) = self.last.filter(|(name, _)| *name == network.name)?;
            Some(place(at))
        }

        fn until(&mut self, network: &Network) -> End {
            let (name, until) = self.joined.clone().unwrap();
            assert_eq!(name, network.name);
            let says = self.now.as_secs() + 60;
            if self.useless.contains(&name.as_str()) && says < until {
                assert!(says < 10_000, "the end");
                self.now = Duration::from_secs(says);
                return End::NoUse;
            }
            self.joined = None;
            // A test ends where nothing more happens.
            assert!(until < u64::MAX, "the end");
            self.now = self.now.max(Duration::from_secs(until));
            End::Lost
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

    /// One that comes and goes is not stayed with for ever if another one is there.
    #[test]
    fn one_that_comes_and_goes() {
        let known = [network("home", "right"), network("phone", "other")];
        let on_and_off = |seconds: u64, times: u64| {
            (0..times)
                .map(move |n| ap("home", "right", -50).from(n * seconds * 2, (n * 2 + 1) * seconds))
        };
        let mut there: Vec<Ap> = on_and_off(20, 500).collect();
        there.truncate(200);
        there.push(ap("phone", "other", -60));
        let mut air = Air::of(&there);
        let said = stays(&known, &mut air);
        assert_eq!(said.last().unwrap(), "join phone other at 200");
        assert!(air.now.as_secs() < 200, "{:?}", air.now);

        // If there is no other, it is joined each time.
        there.pop();
        there.push(ap("home", "right", -50).from(200 * 40, EVER));
        let mut air = Air::of(&there);
        let said = stays(&known, &mut air);
        let joined = said.iter().filter(|said| said.starts_with("join home"));
        assert!(joined.count() >= 200);

        // Twice in ten minutes is nothing: a router that starts again does that.
        let twice = [
            ap("home", "right", -50).from(0, 100),
            ap("home", "right", -50).from(110, 200),
            ap("home", "right", -50).from(210, EVER),
            ap("phone", "other", -60),
        ];
        let said = stays(&known, &mut Air::of(&twice));
        assert!(!said.contains(&"tries phone".into()), "{said:?}");
    }

    /// A network with nothing behind it is left for another one that is there, and if all are like
    /// that the board does not go from one to the other each time that somebody says so.
    #[test]
    fn one_that_is_of_no_use() {
        let known = [
            network("home", "right"),
            network("home", "old"),
            network("phone", "other"),
            network("work", "third"),
        ];
        let there = |names: &[usize]| -> Vec<Ap> {
            let all = [
                ap("home", "right", -50),
                ap("phone", "other", -50),
                ap("work", "third", -50),
            ];
            names.iter().map(|n| all[*n].clone()).collect()
        };
        let names = |air: &Air| -> Vec<String> {
            air.was_in.iter().map(|(name, _)| name.clone()).collect()
        };
        let mut air = Air::of(&there(&[0, 1, 2]));
        air.useless = vec!["home", "phone"];
        stays(&known, &mut air);
        assert_eq!(names(&air), ["home", "phone", "work"]);
        // It was of no use a minute ago, so it is not the first to be tried once the other is lost.
        let mut air = Air::of(&there(&[0, 1, 2]));
        air.there[1].until = 150;
        air.useless = vec!["home"];
        stays(&known, &mut air);
        assert_eq!(names(&air), ["home", "phone", "work"]);

        // There is no other: it is back after a look, and that is not each time that it is said.
        let mut air = Air::of(&there(&[0]));
        air.useless = vec!["home"];
        stays(&known, &mut air);
        assert!(names(&air).iter().all(|name| name == "home"));
        assert!((10..20).contains(&air.looks), "{}", air.looks);
        assert_eq!(names(&air).len(), air.looks as usize);
        // If it is the only one that is known, nobody looks, and it is not left.
        air.now = Duration::ZERO;
        (air.looks, air.was_in) = (0, Vec::new());
        stays(&known[..2], &mut air);
        assert_eq!((names(&air).len(), air.looks), (1, 1));

        // The other one does not let it in: back again.
        let mut air = Air::of(&[ap("home", "right", -50), ap("phone", "changed", -50)]);
        air.useless = vec!["home"];
        stays(&known, &mut air);
        assert!(names(&air).iter().all(|name| name == "home"));
        assert!((10..20).contains(&air.was_in.len()), "{:?}", air.was_in);

        // None is of any use: each is tried once, and after that it is one change in some minutes.
        let mut air = Air::of(&there(&[0, 1, 2]));
        air.useless = vec!["home", "phone", "work"];
        stays(&known, &mut air);
        assert_eq!(names(&air)[..4], ["home", "phone", "work", "home"]);
        assert!(air.was_in.len() < 60, "{:?}", air.was_in);
        for three in air.was_in.windows(4).skip(1) {
            assert!(three[3].1 - three[0].1 >= 600, "{three:?}");
        }
    }

    /// A start goes to where the board was at last without a look, if that is the first network.
    #[test]
    fn where_it_was_at_last() {
        let known = home_and(&["phone"]);
        let both = [ap("home", "right", -50), ap("phone", "other", -40)];
        let mut air = Air::of(&both);
        air.last = Some(("home", 0));
        assert_eq!(join(&known, &mut air), Ok((0, place(0))));
        assert_eq!((air.now.as_secs(), air.looks), (1, 0));
        // It was in the second: the first can be there again.
        let mut air = Air::of(&both);
        air.last = Some(("phone", 1));
        assert_eq!(join(&known, &mut air), Ok((0, place(0))));
        // It is gone, or its password was changed: that costs five seconds.
        for gone in [
            ap("home", "right", -50).from(1000, EVER),
            ap("home", "new", -50),
        ] {
            let mut air = Air::of(&[gone, ap("home", "right", -60)]);
            air.last = Some(("home", 0));
            assert_eq!(join(&known, &mut air), Ok((0, place(1))));
            assert!(air.now.as_secs() < 25, "{:?}", air.now);
        }
    }

    #[test]
    fn what_is_written_of_where_it_is() {
        let last = Last {
            name: "My = home 2".into(),
            place: Place {
                bssid: [0, 0x1f, 2, 3, 4, 0xff],
                channel: 149,
            },
            signal: -61,
        };
        let text = last.text();
        assert_eq!(text, "001f020304ff 149 -61 My = home 2\n");
        assert_eq!(Last::read(&text), Some(last));
        for cut in 0..20 {
            assert_eq!(Last::read(&text[..cut]), None, "{cut}");
        }
        for odd in [
            "",
            "001f020304ff 0 -61 a\n",
            "001f0203\u{e9}f 1 -61 a\n",
            "\0\0\0\0",
        ] {
            assert_eq!(Last::read(odd), None, "{odd:?}");
        }
    }
}
