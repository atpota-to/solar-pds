//! Solar PDS on an ESP32-C5. C has mounted the card at `/card` by the time this starts
//! (`main/main.c`). What it is to do is in `solarpds.txt` there: see `settings.rs`.

mod board;
mod code;
mod face;
mod files;
mod first;
mod frames;
mod poll;
mod portal;
mod rewrite;
mod screen;
mod serve;
mod settings;
mod setup;
mod show;
mod sqlite;
mod trial;
mod tunnel;
mod which;
mod wifi;

use settings::Settings;

/// Where the card's files are.
const CARD: &str = "/card";

/// Does what the settings say. If C could not use the card, `wrong` says why, and C has said so to
/// whoever listens: then there is only the screen to do.
fn main(wrong: Option<&str>) {
    if let Some(wrong) = wrong {
        screen::start_without_card();
        screen::trouble(wrong);
        board::restart();
        return;
    }
    match run() {
        // `run.py` waits for this word and stops the emulator at it.
        Ok(()) => println!("DONE: well"),
        Err(error) => {
            println!("DONE: failed, {error}");
            screen::failed(&error);
            // Nobody may be there to press the button, and the next time it can go well.
            board::restart();
        }
    }
}

fn run() -> Result<(), String> {
    let path = format!("{CARD}/solarpds.txt");
    if let Err(error) = rewrite::tidy(&path) {
        println!("{path}.new: {error}"); // the board can do without that
    }
    let settings = Settings::read(&path);
    let is_missing = settings.is_err() && std::fs::exists(&path).is_ok_and(|is_there| !is_there);
    if portal::is_wanted(&settings, is_missing) {
        portal::open(&path, settings.as_ref().ok());
    }
    let settings = settings.inspect_err(|_| {
        screen::start(None);
        // If it is there, what is wrong with it is shown.
        if is_missing {
            screen::trouble(wifi::NONE);
        }
    })?;
    // The other jobs are for tests, and have a screen only if they are given one.
    if settings.get("job").is_none_or(|job| job == "serve") || settings.get("screen").is_some() {
        screen::start(Some(&settings));
    }
    report("at the start");
    match settings.get("job").unwrap_or("serve") {
        "look" => look(&settings),
        "trial" => within(|| trial::all(CARD)),
        "write" => {
            cut(&settings, "cut_from_start")?;
            unread(&settings)?;
            within(|| {
                // As the server does at its start.
                let path = format!("{CARD}/solar.db");
                let _log = match std::fs::exists(&path) {
                    Ok(true) => Some(serve::empty_log(&path)?),
                    _ => None,
                };
                trial::for_ever(CARD, || {
                    // For a test: how seldom the card fails, and how often in a row.
                    if let Some(one_in) = settings.number("fail_one_in")? {
                        board::fail(one_in, settings.number("fail_times")?.unwrap_or(1));
                    }
                    cut(&settings, "cut_from_first_write")
                })
            })
        }
        "files" => files::a_few(CARD),
        "rewrite" => {
            let new = which::Network {
                name: settings.need("new")?.to_owned(),
                password: settings.need("new_password")?.to_owned(),
            };
            let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
            let text = rewrite::with(Some(&text), &[new], None)?;
            cut(&settings, "cut_from_first_write")?;
            rewrite::put(&path, &text).map_err(|error| error.to_string())
        }
        "rename" => files::renaming(CARD, settings.need("kind")?, || {
            cut(&settings, "cut_from_first_write")
        }),
        "serve" => {
            ready_sqlite()?;
            // For a test: how many seconds the card takes no writes.
            if let Some(seconds) = settings.number("refuse_writes")? {
                board::refuse(seconds);
            }
            unread(&settings)?;
            cut(&settings, "cut_from_start")?;
            serve::for_ever(&settings)
        }
        job => Err(format!("there is no job `{job}`")),
    }
}

/// For a test: has the card stop as if the power went, if the setting `name` says after how
/// many sectors.
fn cut(settings: &Settings, name: &str) -> Result<(), String> {
    if let Some(sectors) = settings.number(name)? {
        board::cut_after(sectors, settings.get("noise"));
    }
    Ok(())
}

/// For a test: which sector the card cannot read, if any, as a cut can leave the one that was
/// being written.
fn unread(settings: &Settings) -> Result<(), String> {
    if let Some(sector) = settings.number("unread")? {
        board::unread(sector);
    }
    Ok(())
}

/// Looks whether everything the server needs is there: the card, threads, the network.
fn look(settings: &Settings) -> Result<(), String> {
    files::check(&format!("{CARD}/look"))?;
    println!("files: as expected");
    let threads: Vec<_> = (0..8)
        .map(|n: u32| {
            std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn(move || n * n)
        })
        .collect::<Result<_, _>>()
        .map_err(|error| format!("threads: {error}"))?;
    let sum: u32 = threads
        .into_iter()
        .filter_map(|thread| thread.join().ok())
        .sum();
    if sum != 140 {
        return Err(format!("the threads came to {sum}"));
    }
    println!("threads: 8 at once, with stacks of 256 KiB");
    wifi::join(settings)?;
    // What the crates read of the system: `main/system.c`.
    for (path, begins) in [
        ("/etc/resolv.conf", "nameserver "),
        ("/proc/uptime", ""),
        ("/proc/sys/kernel/random/boot_id", ""),
        ("/proc/device-tree/model", ""),
        ("/proc/meminfo", "MemTotal: "),
        ("/proc/self/status", "VmRSS: "),
    ] {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        if !text.starts_with(begins) || text.trim().is_empty() {
            return Err(format!("{path} says {text:?}"));
        }
        println!("{path}: {}", text.trim().replace('\n', ", "));
    }
    report("with Wi-Fi");
    Ok(())
}

/// Tells SQLite what kind of system this is, before anything opens the store.
fn ready_sqlite() -> Result<(), String> {
    sqlite::one_program()?;
    // Where SQLite puts what is too large to sort in memory.
    // SAFETY: there is one thread, and nothing else reads or sets these.
    unsafe { std::env::set_var("SQLITE_TMPDIR", CARD) };
    Ok(())
}

/// Does something with the store, and says what memory that took.
fn within(act: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    ready_sqlite()?;
    act()?;
    report("at the end");
    Ok(())
}

/// Says how much memory is left, in a form that `run.py` can read as well.
fn report(when: &str) {
    let (on_chip, outside) = board::heap();
    let card = board::card_use();
    println!(
        "memory {when}: chip free {} lowest {} largest {}; outside free {} lowest {} largest {}; \
         this stack has {} left; card gave {} sectors in {} reads, took {} in {} writes",
        on_chip.free,
        on_chip.lowest,
        on_chip.largest,
        outside.free,
        outside.lowest,
        outside.largest,
        board::stack_left(),
        card.sectors_read,
        card.reads,
        card.sectors_written,
        card.writes,
    );
}
