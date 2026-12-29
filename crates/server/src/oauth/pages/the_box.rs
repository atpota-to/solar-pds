//! The machine, the server and who has an account on it, for the owner of the box.
//!
//! All of it is read when the page is asked for and none of it is kept. What the machine
//! says of itself is in small files that the kernel makes up, and which of them there are
//! depends on the machine: a line for which there is none is left out, or for which there
//! is nothing that makes sense, and nothing is said in its place.
//!
//! How much room is left on the disk is not here. The standard library does not ask for
//! that, so the page has the line that does.

use super::how_it_is;
use super::html::{Html, day, typed};
use super::places::{Place, owners};
use super::power::{Said, Span, tell};
use crate::oauth::{Call, Office};
use crate::respond::Response;
use crate::serve::Known;
use solarpds_fetch::clock::{Wrong, wrong};
use solarpds_store::{AccountHere, AllHere};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// How many accounts are shown one by one.
const MOST: usize = 100;

/// Shows it.
pub(in crate::oauth) fn the_box(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let place_of = (Place::TheBox, Span::Today);
    owners(
        office,
        call,
        body,
        place_of,
        "The box",
        &|html, store, now, again| {
            html.put("<p>Read just now, for this page. None of it is kept.</p>");
            again(html);
            html.put("<h2>The machine</h2><ul class=\"f g\">");
            machine(html, &first_of);
            html.put("</ul><h2>The server</h2><ul class=\"f g\">");
            let is_open = store.power()?.state.writes_open() && !crate::clock::is_ahead();
            let up_secs = office.memory.now_ms() / 1_000;
            let here = store.here(now.micros, MOST)?;
            server(html, is_open, now.wall(None), wrong().as_ref(), up_secs);
            let keeping = &office.memory.keeping;
            let (folder, copy) = (keeping.folder.as_deref(), keeping.known());
            copied(html, folder, &copy, now.micros);
            room(html, store.path(), &here);
            troubles(html, &copy);
            html.put("<p>The front page has this line under the server&#39;s name. To change it, type another in its place:</p>");
            let line = crate::quoted(&store.front_line()?);
            typed(html, "front-page", Some(store.path()))
                .put(" ")
                .say(&line);
            html.put("</pre><h2>Accounts</h2><ul class=\"f\">");
            let origin = &office.memory.origin;
            for account in &here.accounts {
                let (says, _) = how_it_is(store, &account.did, account.active, origin)?;
                one_account(html, account, &says);
            }
            html.put("</ul>");
            if here.more {
                html.put("<p class=\"soft\">The first 100. This prints all of them:</p>");
                typed(html, "accounts", Some(store.path())).put("</pre>");
            }
            Ok(())
        },
    )
}

/// Writes a line of a list: what it is of, and what there is to say.
fn line(html: &mut Html, what: &'static str, says: &'static str, values: &[Said<'_>]) {
    html.put("<li><b>").put(what).put("</b><span>");
    tell(html, says, values);
    html.put("</span></li>");
}

/// Writes what the machine says of itself just now. `read` gives what a file begins with,
/// or nothing if it cannot be read.
fn machine(html: &mut Html, read: &dyn Fn(&str) -> String) {
    // The first is of a board such as a Raspberry Pi, and has a zero at its end. The other
    // is of a PC.
    for path in ["/proc/device-tree/model", "/sys/class/dmi/id/product_name"] {
        let name = read(path);
        let name = name.trim_end_matches('\0').trim();
        if !name.is_empty() {
            line(html, "Board", "\u{1}", &[Said::Text(name)]);
            break;
        }
    }
    if let Some(secs) = number(&read("/proc/uptime"), "") {
        running(html, secs);
    }
    let load = read("/proc/loadavg");
    let mut load = load.split(' ').map(Said::Text);
    if let (Some(one), Some(five), Some(fifteen)) = (load.next(), load.next(), load.next()) {
        let says = "\u{1}, \u{1} and \u{1} over 1, 5 and 15 minutes";
        line(html, "Load", says, &[one, five, fifteen]);
    }
    let memory = read("/proc/meminfo") + &read("/proc/self/status");
    // They say kB and mean 1024 bytes.
    let of = |name| number(&memory, name).map(Said::Memory);
    let all = (of("MemAvailable:"), of("MemTotal:"), of("VmRSS:"));
    if let (Some(free), Some(all), Some(own)) = all {
        let says = "\u{1} free of \u{1}. This server uses \u{1}.";
        line(html, "Memory", says, &[free, all, own]);
    }
    // In thousandths of a degree. A sensor that is not ready says nought, or something out
    // of this world. Below nought there is a minus and no number, and the line is left out.
    let heat = number(&read("/sys/class/thermal/thermal_zone0/temp"), "");
    if let Some(heat @ 1..=125_000) = heat {
        line(html, "Temperature", "\u{1}\u{a0}°C", &[Said::Whole(heat)]);
    }
    // A Raspberry Pi finds its supply too low, and says so of the last two seconds. Which
    // number it has among the sensors is not said anywhere.
    for n in 0..8 {
        let read = |file| read(&format!("/sys/class/hwmon/hwmon{n}/{file}"));
        if read("name").trim() == "rpi_volt"
            && let Some(low) = number(&read("in0_lcrit_alarm"), "")
        {
            let says = if low == 0 {
                "Enough in the last two seconds"
            } else {
                "Too low in the last two seconds. The board may slow down, or stop."
            };
            line(html, "Supply", says, &[]);
        }
    }
}

/// What a small file begins with, or nothing if it cannot be read.
fn first_of(path: &str) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = File::open(path) {
        // What was read before it went wrong is as good as the rest.
        let _ = file.take(4_096).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The number that comes after this word, or at the start if there is no word.
fn number(text: &str, after: &str) -> Option<u64> {
    let (_, rest) = text.split_once(after)?;
    let rest = rest.trim_start();
    let end = rest.find(|c: char| !c.is_ascii_digit());
    rest.get(..end.unwrap_or(rest.len()))?.parse().ok()
}

/// Writes for how long something has been running.
fn running(html: &mut Html, secs: u64) {
    let secs = i64::try_from(secs).unwrap_or(i64::MAX);
    line(html, "Running", "For \u{1}", &[Said::For(secs)]);
}

/// Writes how this server is. `at` is the time by its clock.
fn server(html: &mut Html, is_open: bool, at: i64, wrong: Option<&Wrong>, up_secs: u64) {
    line(html, "Writes", if is_open { "Open" } else { "Closed" }, &[]);
    let at = Said::ClockAndSeconds(at);
    if let Some(wrong) = wrong {
        let by = Said::For(i64::try_from(wrong.by.as_secs()).unwrap_or(i64::MAX));
        let way = Said::Text(if wrong.ahead { "ahead" } else { "behind" });
        let says = "\u{1} UTC. It is \u{1} \u{1}, by what \u{1} says.";
        line(html, "Clock", says, &[at, by, way, Said::Text(&wrong.says)]);
    } else {
        let says = "\u{1} UTC. No other server has said that it is wrong.";
        line(html, "Clock", says, &[at]);
    }
    running(html, up_secs);
}

/// Writes when the newest copy of the store was made. `now` is in microseconds since 1970.
fn copied(html: &mut Html, folder: Option<&Path>, copy: &Known, now: u64) {
    let Some(folder) = folder else {
        let says = "This server makes none by itself. With <code>--copy-to &lt;folder&gt;</code>, <code>solarpds serve</code> makes one a day.";
        return line(html, "Copies", says, &[]);
    };
    let folder = folder.to_string_lossy();
    let folder = Said::Text(&folder);
    match copy.made {
        None => line(html, "Copy", "None yet in \u{1}", &[folder]),
        Some(made) => {
            let secs = now.saturating_sub(made) / 1_000_000;
            let made = Said::Ago(i64::try_from(secs).unwrap_or(i64::MAX));
            line(html, "Copy", "Made \u{1}, in \u{1}", &[made, folder]);
        }
    }
}

/// Writes what is not as it should be with the copies.
fn troubles(html: &mut Html, copy: &Known) {
    if let Some(why) = &copy.why {
        let says = "<p class=\"care\"><strong>No new copy could be made.</strong> \u{1}. It is tried again in an hour, beside a request.</p>";
        html.fill(says, &[why]);
    }
    for but in &copy.but {
        html.fill("<p class=\"care\">Of the copy: \u{1}.</p>", &[but]);
    }
}

/// Writes how much room all of it takes, how to see what is left where the store is, and
/// whether some was kept.
fn room(html: &mut Html, store: &Path, here: &AllHere) {
    let room = [Said::Bytes(here.store_bytes), Said::Bytes(here.file_bytes)];
    let says = "Takes \u{1}, and \u{1} of pictures and videos beside it";
    line(html, "Store", says, &room);
    html.put("</ul>");
    if !here.has_spare {
        html.put("<p class=\"care\"><strong>The disk is full, or was.</strong> The 16\u{a0}MB kept free for signing out were not there at the last start, or have been used since.</p>");
    }
    // Only the service may look into the folder, and anybody at the folder.
    let folder = Path::new(".").join(store.parent().unwrap_or(store));
    html.fill(
        "<p>How much of the disk is free, the system says:</p><pre>df -h \u{1}</pre>",
        &[&crate::quoted(&folder.to_string_lossy())],
    );
}

/// Writes who has an account, and how it is.
fn one_account(html: &mut Html, account: &AccountHere, says: &str) {
    let wrote = account.wrote.map_or("No records".into(), |at| {
        "Last wrote on ".to_owned() + &day(at)
    });
    tell(
        html,
        "<li><strong>\u{1}</strong><p class=\"soft\"><code>\u{1}</code><br>\u{1}. \u{1}. Apps: \u{1}. Pictures and videos: \u{1}.</p></li>",
        &[
            Said::Text(account.handle.as_deref().unwrap_or("no handle")),
            Said::Text(&account.did),
            Said::Text(says),
            Said::Text(&wrote),
            Said::Number(account.apps),
            Said::Bytes(account.file_bytes),
        ],
    );
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// What is to be read of the lines that this writes.
    fn lines(write: impl Fn(&mut Html)) -> String {
        let mut html = Html::new();
        write(&mut html);
        let lines = html
            .text()
            .replace("</b><span>", ": ")
            .replace('\u{a0}', "_");
        let lines = lines.replace("<li><b>", "").replace("</span></li>", "\n");
        lines.trim_end().to_owned()
    }

    /// What is read of a machine that has these files.
    fn says(files: &[(&str, &str)]) -> String {
        lines(|html| {
            machine(html, &|path| {
                let file = files.iter().find(|(name, _)| *name == path);
                file.map_or(String::new(), |(_, text)| (*text).to_owned())
            });
        })
    }

    /// A Raspberry Pi 5, as the sources of its kernel have these files: none was at hand.
    const PI: [(&str, &str); 12] = [
        (
            "/proc/device-tree/model",
            "Raspberry Pi 5 Model B Rev 1.0\0",
        ),
        ("/proc/uptime", "1062342.77 4200011.03\n"),
        ("/proc/loadavg", "0.08 0.03 0.01 1/187 20412\n"),
        (
            "/proc/meminfo",
            "MemTotal:        8255104 kB\nMemFree:         5110336 kB\nMemAvailable:    7620480 kB\nBuffers:          102016 kB\n",
        ),
        (
            "/proc/self/status",
            "Name:\tsolarpds\nUmask:\t0077\nState:\tS (sleeping)\nVmPeak:\t   18432 kB\nVmRSS:\t    8736 kB\nRssAnon:\t    2112 kB\n",
        ),
        ("/sys/class/thermal/thermal_zone0/temp", "48350\n"),
        ("/sys/class/hwmon/hwmon0/name", "cpu_thermal\n"),
        ("/sys/class/hwmon/hwmon1/name", "rp1_adc\n"),
        ("/sys/class/hwmon/hwmon2/name", "pwmfan\n"),
        ("/sys/class/hwmon/hwmon3/name", "rpi_volt\n"),
        ("/sys/class/hwmon/hwmon3/in0_lcrit_alarm", "0\n"),
        ("/sys/class/dmi/id/product_name", "Not looked at\n"),
    ];

    #[test]
    fn a_machine_is_what_its_files_say_and_no_more() {
        let pi = "Board: Raspberry Pi 5 Model B Rev 1.0\nRunning: For 12 days\n\
                  Load: 0.08, 0.03 and 0.01 over 1, 5 and 15 minutes\n\
                  Memory: 7.3_GB free of 7.9_GB. This server uses 9_MB.\n\
                  Temperature: 48_°C\nSupply: ";
        assert_eq!(says(&PI), format!("{pi}Enough in the last two seconds"));
        let mut low = PI;
        for file in &mut low {
            if file.0.ends_with("alarm") {
                file.1 = "1\n";
            }
        }
        let too_low = "Too low in the last two seconds. The board may slow down, or stop.";
        assert_eq!(says(&low), format!("{pi}{too_low}"));

        // A PC has no such supply, and its name elsewhere.
        assert_eq!(
            says(&[
                ("/sys/class/dmi/id/product_name", "ThinkCentre M720q\n"),
                ("/proc/uptime", "52.10 198.44\n"),
                ("/proc/loadavg", "1.52 0.61 0.22 3/412 1188\n"),
                (
                    "/proc/meminfo",
                    "MemTotal:       16282636 kB\nMemFree:          402112 kB\nMemAvailable:   11904220 kB\n",
                ),
                (
                    "/proc/self/status",
                    "Name:\tsolarpds\nVmRSS:\t    8736 kB\n"
                ),
                ("/sys/class/thermal/thermal_zone0/temp", "27800\n"),
                ("/sys/class/hwmon/hwmon0/name", "acpitz\n"),
                ("/sys/class/hwmon/hwmon1/name", "coretemp\n"),
            ]),
            "Board: ThinkCentre M720q\nRunning: For less than a minute\n\
             Load: 1.52, 0.61 and 0.22 over 1, 5 and 15 minutes\n\
             Memory: 11.4_GB free of 15.5_GB. This server uses 9_MB.\nTemperature: 28_°C"
        );

        // A board with less than one of them, and one with as much as one is sold with.
        for (free, all, says) in [
            (1_048_063, 1_048_064, "1023_MB free of 1.0_GB"),
            (102_400, 442_368, "100_MB free of 432_MB"),
            (511, 1_048_576, "0_MB free of 1.0_GB"),
        ] {
            let memory = format!("MemTotal: {all} kB\nMemAvailable: {free} kB\n");
            let files = [
                ("/proc/meminfo", &*memory),
                ("/proc/self/status", "VmRSS: 1 kB"),
            ];
            let line = format!("Memory: {says}. This server uses 0_MB.");
            assert_eq!(self::says(&files), line);
        }
    }

    #[test]
    fn what_a_machine_does_not_say_or_what_makes_no_sense_is_left_out() {
        assert_eq!(says(&[]), "");
        for (path, text) in [
            ("/proc/device-tree/model", "\0"),
            ("/sys/class/dmi/id/product_name", " \n"),
            ("/proc/uptime", "a while\n"),
            ("/proc/uptime", "99999999999999999999999.00 1.00\n"),
            ("/proc/loadavg", "\n"),
            ("/proc/meminfo", "MemTotal:        8255104 kB\n"),
            (
                "/proc/meminfo",
                "MemTotal:  kB\nMemAvailable:    7620480 kB\n",
            ),
            ("/proc/self/status", "VmRSS:\t    8736 kB\n"),
            ("/sys/class/thermal/thermal_zone0/temp", "0\n"),
            ("/sys/class/thermal/thermal_zone0/temp", "-7600\n"),
            ("/sys/class/thermal/thermal_zone0/temp", "4294967295\n"),
            ("/sys/class/thermal/thermal_zone0/temp", "warm\n"),
            ("/sys/class/hwmon/hwmon1/name", "rpi_volt\n"),
        ] {
            assert_eq!(says(&[(path, text)]), "", "{path} {text}");
        }

        // Whatever has a name with something in it that a page would take for its own.
        let name = "<b>\u{202e}\u{7}\0";
        let board = says(&[("/proc/device-tree/model", name)]);
        assert_eq!(board, "Board: &lt;b&gt;");

        assert_eq!(first_of("/nothing/there"), "");
        // Longer than is read of any.
        assert_eq!(first_of("/dev/zero").len(), 4_096);
    }

    /// One who has an account here.
    fn account(did: &str) -> AccountHere {
        AccountHere {
            did: did.into(),
            handle: None,
            active: true,
            wrote: None,
            apps: 0,
            file_bytes: 0,
        }
    }

    #[test]
    fn the_server_and_the_accounts_are_said_in_words() {
        const NOW: u64 = 1_798_292_525_000_000;
        let here = AllHere {
            accounts: vec![
                AccountHere {
                    handle: Some("ada.example.com".into()),
                    wrote: Some(NOW - 1),
                    apps: 3,
                    file_bytes: 2_899_500_000,
                    ..account("did:web:ada.example.com")
                },
                AccountHere {
                    active: false,
                    file_bytes: 1,
                    ..account("did:web:<b>.example.com")
                },
            ],
            more: false,
            store_bytes: 212_499_999,
            file_bytes: 0,
            has_spare: true,
        };
        let now = 1_798_292_525;
        assert_eq!(
            lines(|html| server(html, true, now, None, 7_199)),
            "Writes: Open\nClock: 13:42:05 UTC. No other server has said that it is wrong.\n\
             Running: For 119 minutes"
        );
        for (ahead, by, says) in [
            (true, 7 * 60, "7 minutes ahead"),
            (false, 5 * 86_400, "5 days behind"),
        ] {
            let wrong = Wrong {
                ahead,
                by: Duration::from_secs(by),
                says: "plc.example".into(),
            };
            assert_eq!(
                lines(|html| server(html, !ahead, now, Some(&wrong), 59)),
                format!(
                    "Writes: {}\nClock: 13:42:05 UTC. It is {says}, by what plc.example says.\n\
                     Running: For less than a minute",
                    if ahead { "Closed" } else { "Open" }
                )
            );
        }

        let mut html = Html::new();
        for account in &here.accounts {
            one_account(&mut html, account, "Active");
        }
        assert_eq!(
            html.text().replace('\u{a0}', "_"),
            "<li><strong>ada.example.com</strong><p class=\"soft\">\
             <code>did:web:ada.example.com</code><br>Active. Last wrote on 26_Dec_2026. \
             Apps: 3. Pictures and videos: 2900_MB.</p></li>\
             <li><strong>no handle</strong><p class=\"soft\">\
             <code>did:web:&lt;b&gt;.example.com</code><br>Active. No records. \
             Apps: 0. Pictures and videos: under 1_MB.</p></li>"
        );

        // The folder is the one that the store is in, as a shell takes it.
        for (store, folder) in [
            ("/var/lib/solarpds/store.db", "/var/lib/solarpds"),
            ("/a b/s.db", "&#39;/a b&#39;"),
            ("s.db", "./"),
            ("-x/s.db", "./-x"),
        ] {
            let store = Path::new(store);
            assert_eq!(
                lines(|html| room(html, store, &here)),
                format!(
                    "Store: Takes 212_MB, and 0_MB of pictures and videos beside it\n</ul><p>How much \
                     of the disk is free, the system says:</p><pre>df -h {folder}</pre>"
                )
            );
        }
        let full = AllHere {
            has_spare: false,
            ..here
        };
        let full = lines(|html| room(html, Path::new("/s.db"), &full));
        assert!(full.contains("</ul><p class=\"care\"><strong>The disk is full, or was.</strong>"));
    }
}
