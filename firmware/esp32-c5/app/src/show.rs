//! When the screen and the coloured LED are lit, and what the face says. It knows nothing of the
//! board, so that a computer can go through a day of it in no time: `on_a_computer.rs`.

use crate::face::{Look, Mood};
use crate::tunnel::Way;
use solarpds_drisl::Decoder;
use solarpds_store::{Account, Error, PowerState, Store};
use std::path::Path;
use std::time::Duration;

/// For how long the screen is lit each time, and the LED after a post.
const LIT: Duration = Duration::from_secs(20);

/// How long it is from one look at the store to the next, at least.
const BETWEEN: Duration = Duration::from_secs(2);

/// When to ask again for memory to look at it, if there was too little.
const LATER: Duration = Duration::from_secs(10);

/// When to look again after something was wrong that nobody will say is over.
const AGAIN: Duration = Duration::from_secs(60);

/// What an event may have at most to be looked at: a tool can write hundreds of posts in one, for
/// which there may be no memory, and the program ends if there is none.
const EVENT: usize = 64 * 1024;

/// How long nothing has to have been written for it to nap. That is for the face alone: writes
/// are open meanwhile, and whoever asks is answered.
const QUIET: Duration = Duration::from_secs(600);

/// How long the button is to be held for the setup, and after how much of that the screen says so.
const HOLD: Duration = Duration::from_secs(5);
const HOLDS: Duration = Duration::from_millis(1500);

/// What the screen says once that is over.
const LET_GO: &str = "let go for Wi-Fi setup";

/// How long a reading of the battery is shown: see `Power::charge`.
const DAY_MICROS: u64 = 86_400_000_000;

/// When the screen is lit: the setting `screen`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// For a while when there is something to see.
    Short,
    On,
    Off,
}

/// How it is with the network.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Net {
    /// Nothing was said of it yet.
    #[default]
    Unknown,
    /// The one of this name is tried.
    Joining(String),
    /// The board is in this one, and has this address there. That is also what is said for the
    /// first while after it was lost. `refused` is another one that is there and did not let the
    /// board in, if any is.
    Joined {
        name: String,
        address: String,
        refused: Option<String>,
    },
}

/// What the rest of the program has said of how it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// How it is with the network.
    pub net: Net,
    /// How it is with the tunnel.
    pub way: Way,
    /// What is wrong, if something is.
    pub trouble: Option<String>,
    /// What it is doing, until it serves.
    pub step: &'static str,
    /// The server's name, once it serves.
    pub serves: Option<String>,
    /// What there is to say of the account that the board makes by itself, in place of what the
    /// store says. See `first.rs`.
    pub first: Option<Look>,
}

/// What has happened since the last time.
#[derive(Clone, Copy, Debug, Default)]
pub struct News {
    /// Somebody pressed the button.
    pub button: bool,
    /// Something may have been written to the store.
    pub store: bool,
}

/// What the face needs of a board.
pub trait Board {
    /// Shows this, and lights the screen.
    fn show(&mut self, look: &Look) -> Result<(), String>;
    /// Puts the screen out.
    fn dark(&mut self);
    /// Lights the LED, or puts it out.
    fn led(&mut self, on: bool);
    /// Whether there is memory enough to look at the store.
    fn has_room(&self) -> bool;
    /// Whether the clock is known to be ahead, for which the server refuses writes.
    fn is_ahead(&self) -> bool;
    /// Whether the button is down.
    fn is_held(&self) -> bool;
}

/// What the screen has on it.
#[derive(PartialEq)]
enum Shown {
    Unknown,
    Nothing,
    This(Look),
}

/// What the button shows in place of the face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    /// The server's public name, and whether it can be reached there. Only with a tunnel: of any
    /// other way the board knows nothing.
    Name,
    /// The board's address in its network, and which that is.
    Address,
}

/// The face, over time. Times are since any beginning.
pub struct Show {
    screen: Screen,
    /// Whether the LED is to be lit for a post.
    has_led: bool,
    /// Where the store is.
    path: String,
    said: Said,
    /// How the server is, but for a post.
    is: Look,
    shown: Shown,
    lit_until: Duration,
    /// Whether somebody has just set up the networks: then the screen is lit until the board is in
    /// one, or has said why it is in none.
    pub waits: bool,
    /// Whether there can be a setup. There is none without a card.
    pub has_setup: bool,
    /// What is shown in place of the face, if anything, and until when.
    page: Option<(Page, Duration)>,
    /// Since when the button is held, if it is.
    held: Option<Duration>,
    /// What the screen says while it is.
    hint: Option<&'static str>,
    /// Whether it was held for long enough and let go: somebody wants the setup.
    pub wants_setup: bool,
    /// Who has just posted, and until when that is shown.
    posted: Option<(String, Duration)>,
    /// Whether the store is to be looked at, and not before when.
    asks: bool,
    next: Duration,
    /// When something was last written, or it began to serve, and how long after that it naps.
    busy: Duration,
    pub quiet: Duration,
    /// Whether the next time that the tunnel is open is to be shown.
    shut: bool,
    /// The newest event in the store that was looked at.
    seen: Option<i64>,
    /// When to look again with no news: the reading of the battery that is shown is too old
    /// then, or what was wrong may be over.
    again: Option<Duration>,
}

impl Show {
    /// `lit` is whether the screen is to be lit at the start.
    pub fn new(screen: Screen, has_led: bool, lit: bool, path: String) -> Show {
        Show {
            screen,
            has_led,
            path,
            said: Said::default(),
            is: words(Mood::Waking, "starting"),
            shown: Shown::Unknown,
            lit_until: if lit { LIT } else { Duration::ZERO },
            waits: false,
            has_setup: true,
            page: None,
            held: None,
            hint: None,
            wants_setup: false,
            posted: None,
            asks: false,
            next: Duration::ZERO,
            busy: Duration::ZERO,
            quiet: QUIET,
            shut: true,
            seen: None,
            again: None,
        }
    }

    /// Does what is to be done now, and says how long nothing is to be done if there is no news:
    /// for ever if it says nothing. `time` is the time of day, in microseconds since 1970.
    pub fn turn(
        &mut self,
        now: Duration,
        time: u64,
        said: &Said,
        news: News,
        board: &mut impl Board,
    ) -> Option<Duration> {
        self.page = self.page.filter(|(_, until)| *until > now);
        if news.button {
            self.lit_until = now + LIT;
            // While it is lit, each press shows the next, and after the last the face.
            let is_lit = matches!(self.shown, Shown::This(_));
            let next = match self.page {
                None if is_lit && said.way != Way::None => Some(Page::Name),
                None if is_lit => Some(Page::Address),
                Some((Page::Name, _)) => Some(Page::Address),
                _ => None,
            };
            self.page = next.map(|page| (page, self.lit_until));
            self.held = Some(now);
        }
        let other_refused = match &said.net {
            Net::Joined { refused, .. } => Some(refused.is_some()),
            _ => said.trouble.as_ref().map(|_| false),
        };
        if let Some(other_refused) = other_refused.filter(|_| self.waits) {
            (self.waits, self.lit_until) = (false, now + LIT);
            // That one was typed a minute ago, and is shown with the address.
            self.page = other_refused.then_some((Page::Address, self.lit_until));
        }
        // That others can reach the server is shown once it is so, but not after each short cut.
        if said.way == Way::Open && self.shut && self.page.is_none() {
            (self.shut, self.lit_until) = (false, now + LIT);
            self.page = Some((Page::Name, self.lit_until));
        }
        let is_shut = matches!(said.way, Way::Shut { lasts: true, .. });
        self.shut |= is_shut;
        let holds = self.hold(now, board);
        if said.serves != self.said.serves {
            self.busy = now;
        }
        self.asks |= news.button || news.store || *said != self.said;
        if self.again.is_some_and(|at| at <= now) {
            (self.asks, self.again) = (true, None);
        }
        said.clone_into(&mut self.said);

        let (before, seen) = ((self.is.mood, self.is.words.clone()), self.seen);
        match said {
            Said {
                trouble: Some(what),
                ..
            } => self.is = words(Mood::Trouble, what),
            Said {
                net: Net::Joining(name),
                serves: None,
                ..
            } => {
                self.is = Look {
                    name: name.clone(),
                    ..words(Mood::Waking, "joining Wi-Fi")
                }
            }
            Said {
                net: Net::Joining(_),
                ..
            } => {
                // Nobody can write anything. Once it is in one there is news.
                self.asks = false;
                self.is = words(Mood::Trouble, "no Wi-Fi");
            }
            Said { serves: None, .. } => self.is = words(Mood::Waking, said.step),
            Said {
                way: Way::Shut { why, lasts: true },
                ..
            } => {
                // As with no Wi-Fi.
                self.asks = false;
                self.is = words(Mood::Trouble, why);
            }
            Said {
                first: Some(look), ..
            } => self.is = look.clone(),
            _ if self.asks && self.next <= now && !board.has_room() => {
                // The server needs what there is, and what is new can wait.
                self.next = now + LATER;
            }
            Said {
                serves: Some(name), ..
            } if self.asks && self.next <= now => {
                (self.asks, self.next) = (false, now + BETWEEN);
                match self.look(name, time, now, board.is_ahead()) {
                    Ok(Some(who)) => {
                        (self.posted, self.lit_until) = (Some((who, now + LIT)), now + LIT);
                        board.led(self.has_led);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        println!("the face: the store: {error}");
                        self.is = words(Mood::Trouble, "the store cannot be read");
                    }
                }
                if self.is.mood == Mood::Trouble {
                    self.again = Some(now + AGAIN);
                }
                // A reader of the firehose that goes away is news too, and nothing was written.
                if self.seen != seen || self.is.mood != before.0 {
                    self.busy = now;
                }
            }
            Said { .. } => {}
        }
        // What it does while it starts is no reason to light the screen again.
        // Nor is why there is no tunnel, which can be another reason each time it is tried. What it
        // says while it makes an account is one, as it is what somebody waits for.
        let is_told = is_shut && said.trouble.is_none();
        let says = before.1 != self.is.words && !is_told;
        if before.0 != self.is.mood || says && (before.0 == Mood::Trouble || said.first.is_some()) {
            self.lit_until = now + LIT;
        }
        if self.posted.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.posted = None;
            board.led(false);
        }
        self.show(now, board);

        let looks =
            self.asks && said.serves.is_some() && said.trouble.is_none() && said.first.is_none();
        let lit = matches!(self.shown, Shown::This(_));
        [
            holds,
            self.posted.as_ref().map(|(_, until)| *until),
            self.page.map(|(_, until)| until).filter(|_| lit),
            (lit && self.screen == Screen::Short && !self.waits).then_some(self.lit_until),
            self.again.filter(|_| lit || self.is.mood == Mood::Trouble),
            (lit && self.is.mood == Mood::Awake && !self.naps(now))
                .then_some(self.busy + self.quiet),
            looks.then_some(self.next),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|at| at.saturating_sub(now))
    }

    /// Looks for how long the button is held, and says when to look again. It counts once it is let
    /// go, and only if the screen has said so by then: the chip must not start while it is down.
    fn hold(&mut self, now: Duration, board: &impl Board) -> Option<Duration> {
        let since = self.held.filter(|_| self.has_setup)?;
        if !board.is_held() {
            self.wants_setup = self.hint == Some(LET_GO) && self.screen != Screen::Off;
            self.held = None;
            self.hint = self.wants_setup.then_some("starting again");
            return None;
        }
        self.lit_until = now + LIT;
        let (hint, next) = if now >= since + HOLD {
            (Some(LET_GO), None)
        } else if now >= since + HOLDS {
            (Some("hold on for Wi-Fi setup"), Some(since + HOLD))
        } else {
            (None, Some(since + HOLDS))
        };
        self.hint = hint;
        next
    }

    /// Whether there was nothing to do for so long that it naps, if it is awake.
    fn naps(&self, now: Duration) -> bool {
        now >= self.busy + self.quiet
    }

    /// Has the screen show what it is to, if it does not yet.
    fn show(&mut self, now: Duration, board: &mut impl Board) {
        let look = match &self.posted {
            _ if let Some(hint) = self.hint => words(Mood::Waking, hint),
            _ if matches!(self.page, Some((Page::Name, _))) => Look {
                mood: self.is.mood,
                name: self.said.serves.clone().unwrap_or_default(),
                words: match self.said.way {
                    Way::Shut { why, .. } => why,
                    Way::Open | Way::None => "connected",
                }
                .into(),
                battery: None,
            },
            _ if matches!(self.page, Some((Page::Address, _)))
                && let Net::Joined {
                    name,
                    address,
                    refused,
                } = &self.said.net =>
            {
                let (above, below) = match refused {
                    None => (address.clone(), name.clone()),
                    Some(other) => (
                        format!("{address} {name}"),
                        format!("wrong password for {other}?"),
                    ),
                };
                Look {
                    mood: self.is.mood,
                    name: above,
                    words: below,
                    battery: None,
                }
            }
            Some((who, _)) if self.is.mood != Mood::Trouble => Look {
                mood: Mood::Posted,
                name: who.clone(),
                words: "posted!".into(),
                battery: self.is.battery,
            },
            _ if self.is.mood == Mood::Awake && self.naps(now) => Look {
                mood: Mood::Asleep,
                words: "napping".into(),
                ..self.is.clone()
            },
            _ => self.is.clone(),
        };
        let lit = match self.screen {
            Screen::Short => self.waits || now < self.lit_until,
            Screen::On => true,
            Screen::Off => false,
        };
        let wanted = if lit {
            Shown::This(look)
        } else {
            Shown::Nothing
        };
        if wanted == self.shown {
            return;
        }
        if let Shown::This(look) = &wanted
            && let Err(error) = board.show(look)
        {
            // The server goes on without it.
            println!("the screen: {error}. It is left alone from now on");
            self.screen = Screen::Off;
            self.shown = Shown::Nothing;
            board.dark();
            return;
        }
        if wanted == Shown::Nothing {
            board.dark();
        }
        self.shown = wanted;
    }

    /// Looks at how the server is, and returns who has posted since the last time, if anybody.
    fn look(
        &mut self,
        server: &str,
        time: u64,
        now: Duration,
        is_ahead: bool,
    ) -> Result<Option<String>, Error> {
        // As it is: to tidy is for the server.
        let mut store = Store::open_untidied(Path::new(&self.path))?;
        store.set_cache_kib(64)?;
        let named = |account: Option<Account>| {
            let handle = account.and_then(|account| account.handle);
            handle.unwrap_or_else(|| server.to_owned())
        };
        let whose = match store.owner()? {
            None => store.accounts_page(None, 1)?.pop(),
            owner => owner,
        };
        let power = store.power()?;
        let (mood, says) = match power.state {
            PowerState::Awake | PowerState::Thrifty if is_ahead => {
                (Mood::Trouble, "no writes: the clock is ahead")
            }
            PowerState::Awake => (Mood::Awake, "awake"),
            PowerState::Thrifty => (Mood::Thrifty, "thrifty"),
            PowerState::WindingDown => (Mood::WindingDown, "winding down"),
            PowerState::Asleep => (Mood::Asleep, "asleep"),
            PowerState::Waking => (Mood::Waking, "waking"),
        };
        let charge = power.charge(time);
        self.again = charge.map(|(_, read)| {
            // A thousandth of a second more, so that it is too old by then.
            now + Duration::from_micros((read + DAY_MICROS).saturating_sub(time) + 1000)
        });
        let is = Look {
            name: named(whose),
            battery: charge.map(|(percent, _)| percent),
            ..words(mood, says)
        };

        let newest = store.newest_event()?;
        let mut from = self.seen.unwrap_or(newest);
        let mut who = None;
        // Not all, if there are very many: it is only a face.
        for _ in 0..8 {
            if from >= newest {
                break;
            }
            let some = store.small_events(from, EVENT)?;
            who = some
                .iter()
                .rev()
                .find_map(|(_, frame)| poster(frame))
                .or(who);
            from = some.last().map_or(newest, |(number, _)| *number);
        }
        let who = who.map(|did| store.account(did.as_str())).transpose()?;
        // Not before all of it was read, or a post would be passed over.
        (self.is, self.seen) = (is, Some(newest));
        Ok(who.map(named))
    }
}

/// A look with these words and no name.
fn words(mood: Mood, words: &str) -> Look {
    Look {
        mood,
        name: String::new(),
        words: words.to_owned(),
        battery: None,
    }
}

/// Whose event this is, if somebody has posted with it. An event is two things in a row: what
/// kind it is, and what happened, where a commit has its account and all it did.
fn poster(frame: &[u8]) -> Option<String> {
    let mut kind = Decoder::new(frame);
    kind.skip().ok()?;
    let mut event = Decoder::new(frame.get(kind.position()..)?);
    let (mut whose, mut posted) = (None, false);
    for _ in 0..event.map_len().ok()? {
        match event.text().ok()? {
            "repo" => whose = Some(event.text().ok()?.to_owned()),
            "ops" => {
                for _ in 0..event.array_len().ok()? {
                    let (mut made, mut post) = (false, false);
                    for _ in 0..event.map_len().ok()? {
                        match event.text().ok()? {
                            "action" => made = event.text().ok()? == "create",
                            "path" => {
                                post = event.text().ok()?.starts_with("app.bsky.feed.post/");
                            }
                            _ => drop(event.skip().ok()?),
                        }
                    }
                    posted |= made && post;
                }
            }
            _ => drop(event.skip().ok()?),
        }
    }
    whose.filter(|_| posted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solarpds_repo::{Curve, SigningKey};
    use solarpds_store::{RecordWrite, readings::Reading};

    /// 30 December 2026, in microseconds.
    const DATE: u64 = 1_798_588_800_000_000;
    const ALICE: &str = "did:plc:alicealicealicealicealic";
    const BOB: &str = "did:plc:bobbobbobbobbobbobbobbob";

    /// A board that keeps what it was told, a line each.
    #[derive(Default)]
    struct Told {
        lines: Vec<String>,
        is_broken: bool,
        is_full: bool,
        is_ahead: bool,
        is_held: bool,
    }

    impl Board for Told {
        fn show(&mut self, look: &Look) -> Result<(), String> {
            let battery = look
                .battery
                .map_or(String::new(), |full| format!(" {full}%"));
            let look = format!("{:?} {} {}{battery}", look.mood, look.name, look.words);
            self.lines.push(look.replace("  ", " ").trim().to_owned());
            if self.is_broken {
                return Err("it is broken".into());
            }
            Ok(())
        }
        fn dark(&mut self) {
            self.lines.push("dark".into());
        }
        fn led(&mut self, on: bool) {
            self.lines.push(if on { "led" } else { "no led" }.into());
        }
        fn has_room(&self) -> bool {
            !self.is_full
        }
        fn is_ahead(&self) -> bool {
            self.is_ahead
        }
        fn is_held(&self) -> bool {
            self.is_held
        }
    }

    /// A store in a folder of its own, a face, and a clock that goes only when told to.
    struct Scene {
        folder: String,
        store: Store,
        show: Show,
        said: Said,
        board: Told,
        now: Duration,
        /// When it wants its next turn, if there is no news.
        wakes: Option<Duration>,
        writes: u64,
    }

    impl Scene {
        fn new(name: &str, screen: Screen, led: bool, lit: bool) -> Scene {
            let folder =
                std::env::temp_dir().join(format!("solarpds-face-{}-{name}", std::process::id()));
            std::fs::remove_dir_all(&folder).ok();
            std::fs::create_dir(&folder).unwrap();
            let folder = folder.to_str().unwrap().to_owned();
            let path = format!("{folder}/solar.db");
            let store = Store::open(Path::new(&path)).unwrap();
            for did in [ALICE, BOB] {
                let key = SigningKey::from_bytes(Curve::K256, &[0x17; 32]).unwrap();
                store.create_account(did, &key, DATE).unwrap();
                let handle = if did == ALICE {
                    "alice.test"
                } else {
                    "bob.test"
                };
                let key = key.public().to_multikey();
                let json = format!(
                    r##"{{"id":"{did}","alsoKnownAs":["at://{handle}"],"verificationMethod":[
                        {{"id":"{did}#atproto","type":"Multikey","controller":"{did}",
                        "publicKeyMultibase":"{key}"}}]}}"##
                );
                let mut document = Vec::new();
                let value = solarpds_drisl::from_json(json.as_bytes()).unwrap();
                assert!(value.encode(&mut document));
                store
                    .set_identity(did, Some(handle), &document, DATE)
                    .unwrap();
            }
            store.set_power(PowerState::Waking, None, DATE).unwrap();
            Scene {
                show: Show::new(screen, led, lit, path),
                folder,
                store,
                said: Said::default(),
                board: Told::default(),
                now: Duration::ZERO,
                wakes: None,
                writes: 0,
            }
        }

        fn time(&self) -> u64 {
            DATE + u64::try_from(self.now.as_micros()).unwrap()
        }

        /// One turn, and what the board was told in it.
        fn turn(&mut self, news: News) -> String {
            let (now, time) = (self.now, self.time());
            let waits = self.show.turn(now, time, &self.said, news, &mut self.board);
            // Or it would go round and round.
            assert_ne!(waits, Some(Duration::ZERO));
            self.wakes = waits.map(|waits| now + waits);
            std::mem::take(&mut self.board.lines).join(", ")
        }

        /// What the board is told while this time goes by with no news, with the seconds.
        fn pass(&mut self, seconds: u64) -> String {
            let begun = self.now;
            let end = begun + Duration::from_secs(seconds);
            let mut told = Vec::new();
            while let Some(at) = self.wakes.filter(|&at| at <= end) {
                self.now = at;
                let after = (at - begun).as_secs();
                let lines = self.turn(News::default());
                if !lines.is_empty() {
                    told.push(format!("{after} s: {lines}"));
                }
            }
            self.now = end;
            told.join("; ")
        }

        fn write(&mut self, did: &str, collection: &str) -> String {
            self.writes += 1;
            let mut record = Vec::new();
            let json = format!(r#"{{"$type":"{collection}","text":"app.bsky.feed.post/a"}}"#);
            let value = solarpds_drisl::from_json(json.as_bytes()).unwrap();
            assert!(value.encode(&mut record));
            let write = RecordWrite::Create {
                collection,
                rkey: &format!("made-{}", self.writes),
                record: &record,
            };
            self.store.write(did, &[write], self.time()).unwrap();
            self.turn(News {
                store: true,
                ..News::default()
            })
        }

        /// The server's start, up to when writes are open.
        fn serve(&mut self) {
            self.said.serves = Some("pds.test".into());
            self.turn(News::default());
            self.pass(2);
            self.store
                .set_power(PowerState::Awake, None, self.time())
                .unwrap();
            self.turn(STORE);
        }
    }

    impl Drop for Scene {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.folder).ok();
        }
    }

    const STORE: News = News {
        store: true,
        button: false,
    };
    const BUTTON: News = News {
        button: true,
        store: false,
    };

    #[test]
    fn it_is_lit_at_the_start_and_when_the_state_changes_and_dark_after_that() {
        let mut scene = Scene::new("start", Screen::Short, true, true);
        scene.said.step = "looking for Wi-Fi";
        assert_eq!(scene.turn(News::default()), "Waking looking for Wi-Fi");
        scene.now += Duration::from_secs(5);
        scene.said.step = "asking the time";
        assert_eq!(scene.turn(News::default()), "Waking asking the time");
        // It is dark 20 seconds after the start, whatever it said meanwhile.
        assert_eq!(scene.pass(100), "15 s: dark");
        assert_eq!(scene.wakes, None);
        scene.said.serves = Some("pds.test".into());
        assert_eq!(scene.turn(News::default()), "");
        scene.pass(2);
        let time = scene.time();
        scene
            .store
            .set_power(PowerState::Awake, None, time)
            .unwrap();
        assert_eq!(scene.turn(STORE), "Awake alice.test awake");
        assert_eq!(scene.pass(100), "20 s: dark");
        scene
            .store
            .set_power(PowerState::WindingDown, None, time)
            .unwrap();
        assert_eq!(scene.turn(STORE), "WindingDown alice.test winding down");
        assert_eq!(scene.pass(100), "20 s: dark");
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn a_post_is_shown_and_a_like_is_not() {
        let mut scene = Scene::new("post", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        // What this one says looks like a post, and is none.
        assert_eq!(scene.write(ALICE, "app.bsky.feed.like"), "");
        assert_eq!(scene.pass(10), "");
        assert_eq!(
            scene.write(BOB, "app.bsky.feed.post"),
            "led, Posted bob.test posted!"
        );
        assert_eq!(scene.pass(100), "20 s: no led, dark");
        assert_eq!(scene.wakes, None);
        // One that comes soon after another is seen two seconds after it, and a like that comes
        // after a post does not hide it.
        assert_eq!(
            scene.write(ALICE, "app.bsky.feed.post"),
            "led, Posted alice.test posted!"
        );
        assert_eq!(scene.write(BOB, "app.bsky.feed.post"), "");
        assert_eq!(scene.write(BOB, "app.bsky.feed.like"), "");
        assert_eq!(
            scene.pass(100),
            "2 s: led, Posted bob.test posted!; 22 s: no led, dark"
        );
    }

    #[test]
    fn many_events_at_once_are_not_too_many() {
        let mut scene = Scene::new("many", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        scene.board.is_full = true;
        assert_eq!(scene.write(BOB, "app.bsky.feed.post"), "");
        for _ in 0..100 {
            assert_eq!(scene.write(ALICE, "app.bsky.feed.like"), "");
        }
        // With no memory to look it is not even tried, and then it is made up for.
        assert_eq!(scene.pass(95), "");
        scene.board.is_full = false;
        assert_eq!(
            scene.pass(100),
            "5 s: led, Posted bob.test posted!; 25 s: no led, dark"
        );
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn trouble_is_lit_once_and_the_button_shows_it_again() {
        // The chip started again since something was wrong, and nobody has to see that it does.
        let mut scene = Scene::new("trouble", Screen::Short, true, false);
        scene.said.step = "looking for Wi-Fi";
        assert_eq!(scene.turn(News::default()), "dark");
        assert_eq!(scene.wakes, None);
        scene.said.trouble = Some("no Wi-Fi".into());
        assert_eq!(scene.turn(News::default()), "Trouble no Wi-Fi");
        assert_eq!(scene.turn(News::default()), "");
        assert_eq!(scene.pass(100), "20 s: dark");
        assert_eq!(scene.turn(BUTTON), "Trouble no Wi-Fi");
        scene.now += Duration::from_secs(15);
        // Pressed again it stays.
        assert_eq!(scene.turn(BUTTON), "");
        assert_eq!(scene.pass(100), "20 s: dark");
        scene.said.trouble = Some("no settings".into());
        assert_eq!(scene.turn(News::default()), "Trouble no settings");
        assert_eq!(scene.pass(100), "20 s: dark");
        // While it serves, trouble comes first, and then goes.
        scene.said.serves = Some("pds.test".into());
        scene.said.trouble = None;
        assert_eq!(scene.turn(News::default()), "Waking alice.test waking");
        scene.said.trouble = Some("writes stay closed".into());
        assert_eq!(scene.turn(News::default()), "Trouble writes stay closed");
        assert_eq!(scene.pass(100), "20 s: dark");
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn the_network_is_named_while_it_is_joined_and_trouble_if_it_is_lost() {
        let mut scene = Scene::new("network", Screen::Short, true, true);
        scene.said.step = "looking for Wi-Fi";
        assert_eq!(scene.turn(News::default()), "Waking looking for Wi-Fi");
        for name in ["phone", "home"] {
            scene.said.net = Net::Joining(name.into());
            let told = scene.turn(News::default());
            assert_eq!(told, format!("Waking {name} joining Wi-Fi"));
        }
        let home = Net::Joined {
            name: "home".into(),
            address: "192.168.1.23".into(),
            refused: None,
        };
        scene.said.net = home.clone();
        scene.said.step = "asking the time";
        assert_eq!(scene.turn(News::default()), "Waking asking the time");
        scene.serve();
        assert_eq!(scene.pass(100), "20 s: dark");
        // It is lost, and for a while only which ones are tried is news.
        for (name, told) in [("phone", "Trouble no Wi-Fi"), ("home", "")] {
            scene.said.net = Net::Joining(name.into());
            assert_eq!(scene.turn(News::default()), told);
            assert_eq!(scene.turn(STORE), "");
        }
        assert_eq!(scene.pass(100), "20 s: dark");
        assert_eq!(scene.wakes, None);
        assert_eq!(scene.turn(BUTTON), "Trouble no Wi-Fi");
        // There is no address to show.
        assert_eq!(scene.turn(BUTTON), "");
        assert_eq!(scene.pass(100), "20 s: dark");
        scene.said.net = home;
        assert_eq!(scene.turn(News::default()), "Awake alice.test awake");
        assert_eq!(scene.pass(100), "20 s: dark");
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn a_second_press_shows_the_address() {
        let mut scene = Scene::new("address", Screen::Short, true, true);
        scene.said.net = Net::Joined {
            name: "home".into(),
            address: "192.168.1.23".into(),
            refused: None,
        };
        scene.serve();
        scene.pass(100);
        // In the dark the first press lights it, as ever.
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake");
        scene.pass(5);
        assert_eq!(scene.turn(BUTTON), "Awake 192.168.1.23 home");
        assert_eq!(scene.pass(100), "20 s: dark");
        assert_eq!(scene.wakes, None);
        // It begins with the face again, and a third press goes back to that.
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake");
        scene.pass(1);
        assert_eq!(scene.turn(BUTTON), "Awake 192.168.1.23 home");
        // A post waits behind it, with the LED lit.
        assert_eq!(scene.write(BOB, "app.bsky.feed.post"), "");
        assert_eq!(scene.pass(3), "1 s: led");
        assert_eq!(scene.turn(BUTTON), "Posted bob.test posted!");
        scene.pass(100);
        // What is wrong does as well.
        scene.said.trouble = Some("no writes".into());
        assert_eq!(scene.turn(News::default()), "Trouble no writes");
        assert_eq!(scene.turn(BUTTON), "Trouble 192.168.1.23 home");
        assert_eq!(scene.pass(100), "20 s: dark");

        // If it is lit all the time one press is enough, and it goes back by itself.
        let mut scene = Scene::new("address-on", Screen::On, true, true);
        scene.said.net = Net::Joined {
            name: "home".into(),
            address: "10.0.0.7".into(),
            refused: None,
        };
        scene.serve();
        scene.pass(10);
        assert_eq!(scene.turn(BUTTON), "Awake 10.0.0.7 home");
        assert_eq!(scene.pass(100), "20 s: Awake alice.test awake");
    }

    /// Whoever has just typed a password looks at the screen to see whether it was right.
    #[test]
    fn after_the_setup_it_is_lit_until_there_is_an_answer() {
        let begin = |name: &str| {
            let mut scene = Scene::new(name, Screen::Short, true, true);
            scene.show.waits = true;
            scene.said.net = Net::Joining("home".into());
            assert_eq!(scene.turn(News::default()), "Waking home joining Wi-Fi");
            assert_eq!(scene.pass(40), "");
            scene.said.net = Net::Joining("phone".into());
            assert_eq!(scene.turn(News::default()), "Waking phone joining Wi-Fi");
            scene
        };
        let mut scene = begin("after-wrong");
        scene.said.trouble = Some("no Wi-Fi: wrong password?".into());
        let told = scene.turn(News::default());
        assert_eq!(told, "Trouble no Wi-Fi: wrong password?");
        assert_eq!(scene.pass(100), "20 s: dark");

        let joined = |refused: Option<&str>| Net::Joined {
            name: "phone".into(),
            address: "10.0.0.7".into(),
            refused: refused.map(str::to_owned),
        };
        let mut scene = begin("after-right");
        (scene.said.net, scene.said.step) = (joined(None), "asking the time");
        assert_eq!(scene.turn(News::default()), "Waking asking the time");
        assert_eq!(scene.pass(100), "20 s: dark");
        // It is in the second network, and the first did not take the password.
        let mut scene = begin("after-other");
        (scene.said.net, scene.said.step) = (joined(Some("home")), "asking the time");
        let refused = "Waking 10.0.0.7 phone wrong password for home?";
        assert_eq!(scene.turn(News::default()), refused);
        assert_eq!(scene.pass(100), "20 s: dark");
        // That can be seen later as well, where the address is.
        scene.turn(BUTTON);
        assert_eq!(scene.turn(BUTTON), refused);
    }

    /// Without a card the setup would not open.
    #[test]
    fn without_a_card_no_setup_is_offered() {
        let mut scene = Scene::new("no-card", Screen::Short, true, true);
        scene.show.has_setup = false;
        scene.said.trouble = Some("no card".into());
        scene.board.is_held = true;
        assert_eq!(scene.turn(BUTTON), "Trouble no card");
        assert_eq!(scene.pass(10), "");
        scene.board.is_held = false;
        assert_eq!(scene.turn(News::default()), "");
        assert!(!scene.show.wants_setup);
    }

    #[test]
    fn to_hold_the_button_for_long_asks_for_the_setup() {
        let mut scene = Scene::new("hold", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        // Let go too early, it was a press like any other.
        scene.board.is_held = true;
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake");
        assert_eq!(scene.pass(4), "1 s: Waking hold on for Wi-Fi setup");
        scene.board.is_held = false;
        assert_eq!(scene.turn(News::default()), "Awake alice.test awake");
        assert!(!scene.show.wants_setup);
        assert_eq!(scene.pass(100), "17 s: dark");
        // Only once it is let go is it asked for, however long that takes.
        scene.board.is_held = true;
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake");
        assert_eq!(
            scene.pass(60),
            "1 s: Waking hold on for Wi-Fi setup; 5 s: Waking let go for Wi-Fi setup"
        );
        assert!(!scene.show.wants_setup);
        scene.board.is_held = false;
        assert_eq!(scene.turn(News::default()), "Waking starting again");
        assert!(scene.show.wants_setup);

        // If nobody was told that it is time, since this thread was busy, nothing happens.
        let mut scene = Scene::new("hold-busy", Screen::Short, true, true);
        scene.board.is_held = true;
        scene.turn(BUTTON);
        scene.now += Duration::from_secs(20);
        scene.board.is_held = false;
        scene.turn(News::default());
        assert!(!scene.show.wants_setup);
        // Nor does it if the display does not work, since nobody could read what is on it then.
        let mut scene = Scene::new("hold-broken", Screen::Short, true, true);
        (scene.board.is_broken, scene.board.is_held) = (true, true);
        scene.turn(BUTTON);
        scene.pass(10);
        scene.board.is_held = false;
        scene.turn(News::default());
        assert!(!scene.show.wants_setup);
    }

    #[test]
    fn the_public_name_is_shown_and_whether_it_leads_here() {
        let shut = |why, lasts| Way::Shut { why, lasts };
        let mut scene = Scene::new("way", Screen::Short, true, true);
        scene.said.net = Net::Joined {
            name: "home".into(),
            address: "192.168.1.23".into(),
            refused: None,
        };
        scene.said.way = shut("dialling", false);
        scene.serve();
        // The first time that it is open is shown.
        scene.said.way = Way::Open;
        assert_eq!(scene.turn(News::default()), "Awake pds.test connected");
        assert_eq!(scene.pass(100), "20 s: dark");
        // A short cut is not, and nothing is when it is over.
        scene.said.way = shut("the tunnel was cut", false);
        assert_eq!(scene.turn(News::default()), "");
        // But whoever asks is told.
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake");
        assert_eq!(scene.turn(BUTTON), "Awake pds.test the tunnel was cut");
        scene.said.way = Way::Open;
        assert_eq!(scene.turn(News::default()), "Awake pds.test connected");
        assert_eq!(scene.turn(BUTTON), "Awake 192.168.1.23 home");
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake");
        assert_eq!(scene.pass(100), "20 s: dark");

        // One that lasts is trouble, and is lit once, whatever it is from then on.
        scene.said.way = shut("no way to the tunnel", true);
        assert_eq!(scene.turn(News::default()), "Trouble no way to the tunnel");
        assert_eq!(scene.pass(100), "20 s: dark");
        scene.said.way = shut("the tunnel does not answer", true);
        assert_eq!(scene.turn(News::default()), "");
        assert_eq!(scene.pass(10_000), "");
        assert_eq!(scene.turn(BUTTON), "Trouble the tunnel does not answer");
        scene.pass(100);
        // What is wrong with the server comes first.
        scene.said.trouble = Some("no writes".into());
        assert_eq!(scene.turn(News::default()), "Trouble no writes");
        scene.said.trouble = None;
        scene.turn(News::default());
        scene.pass(100);
        scene.said.way = Way::Open;
        assert_eq!(scene.turn(News::default()), "Awake pds.test connected");
        assert_eq!(scene.pass(100), "20 s: dark");
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn who_wants_it_on_has_it_on_and_who_wants_it_off_has_it_off() {
        let mut scene = Scene::new("on", Screen::On, false, true);
        scene.serve();
        assert_eq!(scene.pass(10_000), "600 s: Asleep alice.test napping");
        assert_eq!(scene.wakes, None);
        let told = scene.write(ALICE, "app.bsky.feed.post");
        assert_eq!(told, "no led, Posted alice.test posted!");
        assert_eq!(
            scene.pass(10_000),
            "20 s: no led, Awake alice.test awake; 600 s: Asleep alice.test napping"
        );

        let mut scene = Scene::new("off", Screen::Off, true, true);
        assert_eq!(scene.turn(News::default()), "dark");
        scene.serve();
        assert_eq!(scene.pass(100), "");
        assert_eq!(scene.write(ALICE, "app.bsky.feed.post"), "led");
        assert_eq!(scene.turn(BUTTON), "");
        assert_eq!(scene.pass(100), "20 s: no led");
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn a_reading_of_the_battery_lights_nothing_and_is_gone_after_a_day() {
        let mut scene = Scene::new("battery", Screen::On, true, true);
        scene.serve();
        scene.pass(10);
        let reading = Reading {
            battery: Some(80),
            ..Reading::default()
        };
        scene.store.keep_reading(&reading, scene.time()).unwrap();
        assert_eq!(scene.turn(STORE), "Awake alice.test awake 80%");
        // Nor is it a reason to be awake.
        assert_eq!(scene.pass(86_399), "590 s: Asleep alice.test napping 80%");
        assert_eq!(scene.pass(100), "1 s: Asleep alice.test napping");
        assert_eq!(scene.wakes, None);

        let mut scene = Scene::new("battery-short", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        scene.store.keep_reading(&reading, scene.time()).unwrap();
        assert_eq!(scene.turn(STORE), "");
        assert_eq!(scene.wakes, None);
        scene.pass(5);
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake 80%");
        assert_eq!(scene.pass(100_000), "20 s: dark");
        assert_eq!(scene.turn(BUTTON), "Asleep alice.test napping");
    }

    #[test]
    fn it_naps_when_nothing_is_written_and_only_when_it_is_awake() {
        let mut scene = Scene::new("nap", Screen::Short, true, true);
        scene.serve();
        // While it is dark nobody sees it nap, so it does not wake for that.
        assert_eq!(scene.pass(599), "20 s: dark");
        assert_eq!(scene.wakes, None);
        assert_eq!(scene.turn(BUTTON), "Awake alice.test awake");
        assert_eq!(
            scene.pass(100),
            "1 s: Asleep alice.test napping; 20 s: dark"
        );
        assert_eq!(scene.wakes, None);
        // The button shows that it naps and does not wake it. What is written does.
        assert_eq!(scene.turn(BUTTON), "Asleep alice.test napping");
        scene.pass(5);
        let told = scene.write(ALICE, "app.bsky.feed.like");
        assert_eq!(told, "Awake alice.test awake");
        assert_eq!(scene.pass(1000), "15 s: dark");
        // In another state it says that one.
        let time = scene.time();
        for (state, says) in [
            (PowerState::Thrifty, "Thrifty alice.test thrifty"),
            (PowerState::Asleep, "Asleep alice.test asleep"),
        ] {
            scene.store.set_power(state, None, time).unwrap();
            assert_eq!(scene.turn(STORE), says);
            assert_eq!(scene.pass(1000), "20 s: dark");
            assert_eq!(scene.turn(BUTTON), says);
            assert_eq!(scene.pass(1000), "20 s: dark");
        }
        // Trouble is no nap.
        scene.said.trouble = Some("no writes".into());
        assert_eq!(scene.turn(News::default()), "Trouble no writes");
        assert_eq!(scene.pass(1000), "20 s: dark");
        assert_eq!(scene.turn(BUTTON), "Trouble no writes");
    }

    #[test]
    fn it_says_whose_it_is() {
        let mut scene = Scene::new("whose", Screen::On, true, true);
        scene.serve();
        scene.pass(10);
        let bob = scene.store.account(BOB).unwrap();
        scene.store.set_owner(bob.as_ref()).unwrap();
        assert_eq!(scene.turn(STORE), "Awake bob.test awake");
        // With no handle it is the server's own name.
        let time = scene.time();
        scene.store.set_identity(BOB, None, &[0xa0], time).unwrap();
        scene.pass(10);
        assert_eq!(scene.turn(STORE), "Awake pds.test awake");
    }

    #[test]
    fn a_display_that_fails_is_left_alone() {
        let mut scene = Scene::new("broken", Screen::On, true, true);
        scene.board.is_broken = true;
        assert_eq!(scene.turn(News::default()), "Waking, dark");
        scene.serve();
        assert_eq!(scene.pass(100), "");
        assert_eq!(scene.write(ALICE, "app.bsky.feed.post"), "led");
        assert_eq!(scene.pass(100), "20 s: no led");
    }

    #[test]
    fn a_store_that_is_not_there_is_trouble() {
        let mut scene = Scene::new("gone", Screen::On, true, true);
        scene.said.serves = Some("pds.test".into());
        scene.show.path = "/nowhere/solar.db".into();
        assert_eq!(
            scene.turn(News::default()),
            "Trouble the store cannot be read"
        );
        // It looks again by itself, and sooner if there is news.
        scene.pass(3);
        scene.show.path = format!("{}/solar.db", scene.folder);
        assert_eq!(scene.pass(100), "57 s: Waking alice.test waking");
        assert_eq!(scene.wakes, None);
        scene.show.path = "/nowhere/solar.db".into();
        assert_eq!(scene.turn(STORE), "Trouble the store cannot be read");
        scene.pass(3);
        scene.show.path = format!("{}/solar.db", scene.folder);
        assert_eq!(scene.turn(STORE), "Waking alice.test waking");
    }

    #[test]
    fn a_post_that_could_not_be_read_at_first_is_shown_once_it_can() {
        let mut scene = Scene::new("late", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        // Only the events cannot be read, so how the server is was read before that.
        let other = rusqlite::Connection::open(format!("{}/solar.db", scene.folder)).unwrap();
        let rename = |from, to| {
            let change = format!("ALTER TABLE event RENAME COLUMN {from} TO {to}");
            other.execute_batch(&change).unwrap();
        };
        scene.board.is_full = true;
        assert_eq!(scene.write(BOB, "app.bsky.feed.post"), "");
        scene.board.is_full = false;
        rename("frame", "gone");
        assert_eq!(scene.pass(15), "10 s: Trouble the store cannot be read");
        rename("gone", "frame");
        assert_eq!(
            scene.pass(100),
            "15 s: dark; 55 s: led, Posted bob.test posted!; 75 s: no led, dark"
        );
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn a_clock_that_is_ahead_is_trouble_until_it_is_right() {
        let mut scene = Scene::new("ahead", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        // The server says that something is new when it first refuses a write for it.
        scene.board.is_ahead = true;
        assert_eq!(
            scene.turn(STORE),
            "Trouble alice.test no writes: the clock is ahead"
        );
        assert_eq!(scene.pass(100), "20 s: dark");
        scene.board.is_ahead = false;
        assert_eq!(scene.pass(100), "20 s: Awake alice.test awake; 40 s: dark");
        assert_eq!(scene.wakes, None);
    }

    #[test]
    fn a_reader_that_goes_away_does_not_wake_it() {
        let mut scene = Scene::new("reader", Screen::On, true, true);
        scene.serve();
        assert_eq!(scene.pass(700), "600 s: Asleep alice.test napping");
        assert_eq!(scene.turn(STORE), "");
        assert_eq!(scene.pass(1000), "");
        assert_eq!(scene.wakes, None);
        let told = scene.write(ALICE, "app.bsky.feed.like");
        assert_eq!(told, "Awake alice.test awake");
    }

    #[test]
    fn what_is_too_large_to_look_at_is_passed_over() {
        let mut scene = Scene::new("large", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        let text = "x".repeat(1000);
        let mut record = Vec::new();
        let value = solarpds_drisl::from_json(
            format!(r#"{{"$type":"app.bsky.feed.post","text":"{text}"}}"#).as_bytes(),
        );
        assert!(value.unwrap().encode(&mut record));
        let write = |scene: &mut Scene, name: &str| {
            let rkeys: Vec<_> = (0..100).map(|n| format!("{name}-{n}")).collect();
            let writes: Vec<_> = rkeys
                .iter()
                .map(|rkey| RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey,
                    record: &record,
                })
                .collect();
            let time = scene.time();
            scene.store.write(BOB, &writes, time).unwrap();
        };
        write(&mut scene, "large");
        assert_eq!(scene.turn(STORE), "");
        assert_eq!(scene.pass(10), "");
        // What comes with it is not.
        write(&mut scene, "again");
        assert_eq!(
            scene.write(ALICE, "app.bsky.feed.post"),
            "led, Posted alice.test posted!"
        );
    }

    /// An account that the board makes by itself: each step of it lights the screen, and what it
    /// ends with stays until the next start.
    #[test]
    fn what_is_said_of_the_first_account_is_shown_in_place_of_the_store() {
        let mut scene = Scene::new("first", Screen::Short, true, true);
        scene.serve();
        scene.pass(100);
        let look = |mood, name: &str, words: &str| {
            Some(Look {
                mood,
                name: name.into(),
                words: words.into(),
                battery: None,
            })
        };
        scene.said.first = look(Mood::Waking, "new.test", "checking names");
        assert_eq!(
            scene.turn(News::default()),
            "Waking new.test checking names"
        );
        scene.said.trouble = Some("pds.test does not lead here yet".into());
        assert_eq!(
            scene.turn(News::default()),
            "Trouble pds.test does not lead here yet"
        );
        assert_eq!(scene.pass(100), "20 s: dark");
        // Tried again, it is the same, and that lights nothing.
        assert_eq!(scene.turn(News::default()), "");
        scene.said.trouble = None;
        scene.said.first = look(Mood::Waking, "new.test", "making keys");
        assert_eq!(scene.turn(News::default()), "Waking new.test making keys");
        scene.pass(15);
        scene.said.first = look(Mood::Waking, "new.test", "publishing");
        assert_eq!(scene.turn(News::default()), "Waking new.test publishing");
        scene.pass(15);
        scene.said.first = look(Mood::Posted, "", "account made");
        assert_eq!(scene.turn(News::default()), "Posted account made");
        // The store has something new by then, which is not looked at.
        assert_eq!(scene.write(ALICE, "app.bsky.feed.post"), "");
        assert_eq!(scene.pass(1000), "20 s: dark");
        assert_eq!(scene.wakes, None);
        assert_eq!(scene.turn(BUTTON), "Posted account made");
        // Without it the store says how it is again, and what was posted meanwhile.
        scene.said.first = None;
        assert_eq!(
            scene.turn(News::default()),
            "led, Posted alice.test posted!"
        );
    }

    #[test]
    fn what_is_no_event_is_nobodys_post() {
        for frame in [
            &b""[..],
            &[0xa0],
            &[0xa0, 0xa0],
            &[0xff; 40],
            b"\xa0\xa1\x63ops",
        ] {
            assert_eq!(poster(frame), None);
        }
    }
}
