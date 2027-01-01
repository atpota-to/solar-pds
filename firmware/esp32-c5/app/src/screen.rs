//! The thread that has the screen, the LED and the button, and what the others tell it. What is
//! shown when is in `show.rs`. Nobody waits for it, and nothing it meets stops the server.

use crate::face::{self, Look, Mood};
use crate::settings::Settings;
use crate::show::{Board, Net, News, Said, Screen, Show};
use crate::tunnel::Way;
use crate::{CARD, board, board::Start, serve};
use solarpds_server::Events;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How much memory there has to be outside the chip and on it, for the store to be looked at: that
/// opens it once more, and reads what was written. It takes about 7 KB on the chip, and what is
/// left there is for the network.
const ROOM: u32 = 512 * 1024;
const ROOM_ON_THE_CHIP: u32 = 64 * 1024;

/// What was last said of how the server is.
static SAID: Mutex<Said> = Mutex::new(Said {
    net: Net::Unknown,
    way: Way::None,
    trouble: None,
    step: "starting",
    serves: None,
    first: None,
});

/// Whether there is somebody to tell.
static IS_THERE: AtomicBool = AtomicBool::new(false);

fn say(change: impl FnOnce(&mut Said)) {
    change(&mut SAID.lock().unwrap_or_else(PoisonError::into_inner));
    board::news(board::SAID);
}

/// The server is starting, and is at this. Whatever was wrong is no more.
pub fn step(what: &'static str) {
    say(|said| (said.step, said.trouble) = (what, None));
}

/// How it is with the network.
pub fn network(net: Net) {
    say(|said| said.net = net);
}

/// How it is with the tunnel.
pub fn way(way: Way) {
    say(|said| said.way = way);
}

/// What was last said of the tunnel.
pub fn way_is() -> Way {
    SAID.lock().map(|said| said.way).unwrap_or_default()
}

/// Something is wrong.
pub fn trouble(what: &str) {
    say(|said| said.trouble = Some(what.to_owned()));
}

/// What there is to say of the account that the board makes by itself: under `name`, if there is
/// one. `mood` is how the sun looks.
pub fn first(mood: Mood, name: &str, words: &str) {
    say(|said| {
        said.trouble = None;
        said.first = Some(Look {
            mood,
            name: name.to_owned(),
            words: words.to_owned(),
            battery: None,
        });
    });
}

/// There is nothing to say of that.
pub fn no_first() {
    say(|said| (said.trouble, said.first) = (None, None));
}

/// The program ends with this error. If it was said what is wrong, that is shorter.
pub fn failed(error: &str) {
    say(|said| {
        said.trouble.get_or_insert_with(|| error.to_owned());
    });
}

/// Nothing is wrong any more.
pub fn fine() {
    say(|said| said.trouble = None);
}

/// From now on the store says how the server is, and what is written there.
pub fn serves(name: &str, events: Arc<Events>) {
    say(|said| said.serves = Some(name.to_owned()));
    if IS_THERE.load(Ordering::Relaxed) {
        thread(16 * 1024, move || {
            let (mut seen, never) = (events.count(), AtomicBool::new(false));
            loop {
                seen = events.wait(seen, &never);
                board::news(board::STORE);
            }
        });
    }
}

fn thread(stack: usize, act: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(stack).spawn(act);
    if let Err(error) = thread {
        println!("the screen: a thread: {error}");
    }
}

/// Starts it all, as the settings say. Without settings, as it is without them.
pub fn start(settings: Option<&Settings>) {
    begin(settings, true);
}

/// Starts it without a card, and so without settings, and without a setup that could change them.
pub fn start_without_card() {
    begin(None, false);
}

fn begin(settings: Option<&Settings>, has_setup: bool) {
    let get = |name| settings.and_then(|settings| settings.get(name));
    let screen = match get("screen") {
        None | Some("short") => Screen::Short,
        Some("on") => Screen::On,
        Some("off") => Screen::Off,
        Some(_) => {
            println!("`screen` is short, on or off, and is taken for short");
            Screen::Short
        }
    };
    let led = get("led") != Some("off");
    let round = get("turned") == Some("yes");
    if screen == Screen::Off && !led {
        return;
    }
    let (watched, over_and_over) = (get("watch").is_some(), get("redraw").is_some());
    // Both are for a test, `quiet` in seconds.
    let quiet = get("quiet").and_then(|quiet| quiet.parse().ok());
    IS_THERE.store(true, Ordering::Relaxed);
    // Not eight of these were ever used: `trials.py face` says how much is left.
    thread(32 * 1024, move || {
        let screen = match board::face_start(screen != Screen::Off, round) {
            Ok(true) => screen,
            Ok(false) => return IS_THERE.store(false, Ordering::Relaxed), // this board has none
            Err(error) => {
                println!("the screen: {error}");
                Screen::Off
            }
        };
        if over_and_over && screen != Screen::Off {
            draw_without_end();
        }
        // If the chip starts again and again since something is wrong, that is not shown each time,
        // but what is wrong is.
        let lit = !matches!(board::started_for(), Start::Anew | Start::AnewAndShut);
        let mut show = Show::new(screen, led, lit, format!("{CARD}/solar.db"));
        show.waits = board::started_for() == Start::AfterSetup;
        show.has_setup = has_setup;
        if let Some(quiet) = quiet {
            show.quiet = Duration::from_secs(quiet);
        }
        let begun = Instant::now();
        let mut news = News::default();
        loop {
            let said = SAID.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let time = u64::try_from(time.as_micros()).unwrap_or(u64::MAX);
            let most = show.turn(begun.elapsed(), time, &said, news, &mut Dongle);
            if show.wants_setup {
                if said.serves.is_some() {
                    serve::end();
                }
                println!("somebody holds the button: the chip starts again for the setup");
                board::restart_for(Start::Setup);
            }
            if watched {
                println!("the face: its stack has {} left", board::stack_left());
            }
            let what = board::wait(most);
            news = News {
                button: what & board::BUTTON != 0,
                store: what & board::STORE != 0,
            };
        }
    });
}

/// For a test: has the display take one picture after the other, for ever.
fn draw_without_end() {
    let look = |mood, words: &str| Look {
        mood,
        name: "redraw.test".into(),
        words: words.into(),
        battery: Some(50),
    };
    let both = [look(Mood::Awake, "awake"), look(Mood::Posted, "posted!")];
    let both = both.each_ref().map(face::draw);
    for (count, picture) in (1_u32..).zip(both.iter().cycle()) {
        if let Err(error) = board::screen_show(picture.bytes()) {
            println!("FAILED to draw: {error}");
        }
        if count.is_multiple_of(100) {
            println!("DREW {count}");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The board that this runs on.
struct Dongle;

impl Board for Dongle {
    fn show(&mut self, look: &Look) -> Result<(), String> {
        board::screen_show(face::draw(look).bytes())
    }

    fn dark(&mut self) {
        board::screen_dark();
    }

    fn led(&mut self, on: bool) {
        board::led(on);
    }

    fn has_room(&self) -> bool {
        let (chip, outside) = board::heap();
        chip.free >= ROOM_ON_THE_CHIP && outside.free >= ROOM && outside.largest >= ROOM / 4
    }

    fn is_ahead(&self) -> bool {
        solarpds_fetch::clock::ahead().is_some()
    }

    fn is_held(&self) -> bool {
        board::button_is_down()
    }
}
