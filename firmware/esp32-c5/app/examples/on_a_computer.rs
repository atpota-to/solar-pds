//! Runs on a computer what the firmware runs on the chip, so that the two can be compared.
//!
//!     on_a_computer files DIR | all DIR | steps DIR COUNT | left DIR
//!     | advance DIR STEP
//!     | face MOOD NAME WORDS [PERCENT] | join NAME PASSWORD LINE LINE | open ADDRESS
//!     | tunnel URL KEY PORT
//!
//! `face`, `join` and `open` write what the screen shows to where the output goes, as the display
//! gets it: `trials.py face` makes PNGs of such. The last two of them are for the setup. `tunnel`
//! joins the far end at this URL, which begins with `https://`, with the server that listens at this
//! port of this computer, until it is stopped.

#[path = "../src/code.rs"]
mod code;
#[path = "../src/face.rs"]
mod face;
#[path = "../src/files.rs"]
mod files;
#[cfg(test)]
#[path = "../src/first.rs"]
mod first;
#[path = "../src/frames.rs"]
mod frames;
#[path = "../src/poll.rs"]
mod poll;
#[cfg(test)]
#[path = "../src/rewrite.rs"]
mod rewrite;
#[cfg(test)]
#[allow(dead_code, reason = "only the firmware reads the file")]
#[path = "../src/settings.rs"]
mod settings;
#[cfg(test)]
#[path = "../src/setup.rs"]
mod setup;
#[cfg(test)]
#[path = "../src/show.rs"]
mod show;
#[path = "../src/sqlite.rs"]
mod sqlite;
#[path = "../src/trial.rs"]
mod trial;
#[allow(dead_code, reason = "the time and a short key are for the firmware")]
#[path = "../src/tunnel.rs"]
mod tunnel;
#[cfg(test)]
#[path = "../src/which.rs"]
mod which;

use std::io::Write;

/// Draws a face, and writes its pixels to the output.
fn face(mood: &str, name: &str, words: &str, battery: Option<&str>) -> Result<(), String> {
    use face::Mood;
    let mood = match mood {
        "awake" => Mood::Awake,
        "thrifty" => Mood::Thrifty,
        "winding-down" => Mood::WindingDown,
        "asleep" => Mood::Asleep,
        "waking" => Mood::Waking,
        "posted" => Mood::Posted,
        "trouble" => Mood::Trouble,
        _ => return Err(format!("there is no mood `{mood}`")),
    };
    let battery = battery.map(str::parse).transpose();
    let look = face::Look {
        mood,
        name: name.to_owned(),
        words: words.to_owned(),
        battery: battery.map_err(|_| "the battery is not a number of percent")?,
    };
    show(&face::draw(&look))
}

/// Writes a picture's pixels to the output.
fn show(picture: &face::Picture) -> Result<(), String> {
    std::io::stdout()
        .write_all(picture.bytes())
        .map_err(|error| error.to_string())
}

/// This computer, which stays in its network and has the time already.
struct Here;

impl tunnel::Ground for Here {
    fn network(&self) -> Option<u32> {
        Some(0)
    }

    fn stay_awake(&self, _: bool) {}

    fn way(&self, is: tunnel::Way) {
        println!("the way: {is:?}");
    }

    fn time(&self, now: u64) {
        println!("the far end's time: {now}");
    }

    fn out_of_reach(&self, _: u32, since: std::time::Duration) {
        println!("out of reach for {since:?}");
    }
}

/// Keeps a tunnel open.
fn keep_tunnel(url: &str, key: &str, port: &str) -> Result<(), String> {
    let place = url.strip_prefix("https://").ok_or("this URL has no TLS")?;
    let place = place.trim_end_matches('/');
    let (name, at) = place.split_once(':').unwrap_or((place, "443"));
    let number = |port: &str| port.parse().map_err(|_| format!("{port} is no port"));
    let far = tunnel::Far {
        name: name.to_owned(),
        port: number(at)?,
        key: key.to_owned(),
        server: ([127, 0, 0, 1], number(port)?).into(),
    };
    tunnel::for_ever(&far, &Here)
}

fn main() {
    let given: Vec<String> = std::env::args().skip(1).collect();
    let given: Vec<&str> = given.iter().map(String::as_str).collect();
    let done = trial::one_program().and_then(|()| match given[..] {
        ["files", dir] => files::check(&format!("{dir}/look")),
        ["all", dir] => trial::all(dir),
        ["steps", dir, count] => trial::steps(dir, count.parse().unwrap_or(0)),
        ["left", dir] => trial::left(dir),
        ["advance", dir, to] => trial::advance(dir, to.parse().unwrap_or(0)),
        ["face", mood, name, words] => face(mood, name, words, None),
        ["face", mood, name, words, battery] => face(mood, name, words, Some(battery)),
        ["tunnel", url, key, port] => keep_tunnel(url, key, port),
        ["join", name, password, last, line] => code::join(name, password, (last, line))
            .ok_or("that is too long for a code".into())
            .and_then(|picture| show(&picture)),
        ["open", address] => code::open(address)
            .ok_or("that is too long for a code".into())
            .and_then(|picture| show(&picture)),
        _ => Err("see the top of on_a_computer.rs".into()),
    });
    if let Err(error) = done {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
