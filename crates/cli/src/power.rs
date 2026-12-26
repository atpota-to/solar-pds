//! The commands a box's supervisor runs as the battery rises and falls:
//! `power` to show or set the state, and to keep what is read of the battery
//! and the panel, `wind-down` before the power is cut, and `wake` when it
//! comes back. See docs/power.md.

use crate::{USAGE, check_hostname, now_micros, open, open_to_end, request_crawl, with_cache};
use solarpds_store::readings::{Reading, flag, tenths};
use solarpds_store::{PowerState, Store};
use std::io::Read;
use std::path::Path;

/// The most that `power <store> -` reads: a line of every figure there is has less than
/// a hundred bytes.
const MOST_INPUT: u64 = 500;

/// The `power` command: shows the state, or sets it to awake or thrifty, and keeps a
/// reading if there is one.
pub fn power(args: &[String]) -> Result<(), String> {
    if let [store, input] = args
        && input == "-"
    {
        return from_input(store);
    }
    let (mut reading, mut any, mut plain) = (Reading::default(), false, Vec::new());
    let mut rest = args.iter().map(String::as_str).peekable();
    while let Some(arg) = rest.next() {
        if flag(&mut reading, &mut any, arg, rest.peek().copied())? {
            rest.next();
        } else {
            plain.push(arg);
        }
    }
    let (store, wanted) = match plain.as_slice() {
        [store] => (*store, None),
        [store, state] => (*store, Some(open_state(state)?)),
        _ => return Err(USAGE.into()),
    };
    let store = open_untidied(store)?;
    let now = now_micros()?;
    // Before the state, so that it is kept where that is refused.
    if reading != Reading::default() {
        store
            .keep_reading(&reading, now)
            .map_err(|e| e.to_string())?;
    }
    if let Some(state) = wanted {
        // Writes closed open only through the wake checklist; looked at and
        // set under the write lock, so that a `wind-down` meanwhile stands.
        let set = store
            .set_power_when(|p| p.state.writes_open(), state, None, now_micros()?)
            .map_err(|e| e.to_string())?;
        if !set {
            let now = store.power().map_err(|e| e.to_string())?;
            return Err(format!(
                "the server is {}, and writes are closed: run `solarpds wake` to open them",
                now.state.name()
            ));
        }
    }
    // As one: whoever reads the first line may be gone before a second is written, as
    // `head -1` is.
    let lines = state_line(&store)? + &reading_line(&store, now)?;
    print!("{lines}");
    Ok(())
}

/// The store for a command that is run every few minutes: it leaves what others have left
/// there for whoever opens it next.
fn open_untidied(path: &str) -> Result<Store, String> {
    with_cache(Store::open_untidied(Path::new(path)))
}

/// The states with this name that this command sets.
fn open_state(name: &str) -> Result<PowerState, String> {
    match PowerState::parse(name) {
        Some(state @ (PowerState::Awake | PowerState::Thrifty)) => Ok(state),
        Some(_) => Err(format!(
            "{name} is set by `solarpds wind-down`, `wake` or `serve --waking`, \
             which do what it takes"
        )),
        None => Err(format!("{name:?} is not a power state: awake or thrifty")),
    }
}

/// `power <store> -`: keeps a reading whose flags come from standard input, and says
/// nothing if all is well.
///
/// It is for something that may tell how the battery is and is trusted with no more. So
/// it takes figures and nothing else, not much of them, and none within a minute of the
/// last: each writes to the disk.
fn from_input(store: &str) -> Result<(), String> {
    let mut input = Vec::new();
    std::io::stdin()
        .take(MOST_INPUT + 1)
        .read_to_end(&mut input)
        .map_err(|e| format!("standard input: {e}"))?;
    if input.len() as u64 > MOST_INPUT {
        return Err(format!("a reading has {MOST_INPUT} bytes at most"));
    }
    let input = std::str::from_utf8(&input).map_err(|_| "a reading is plain text")?;
    let (mut reading, mut any) = (Reading::default(), false);
    let mut words = input.split_whitespace();
    while let Some(word) = words.next() {
        let value = words.next();
        if !flag(&mut reading, &mut any, word, value)? {
            return Err(format!("{word:?} is no figure of a reading"));
        }
    }
    if !any {
        return Err("there is no figure in what was read".into());
    }
    let store = open_untidied(store)?;
    let now = now_micros()?;
    if store.just_read(now).map_err(|e| e.to_string())? {
        return Err("a reading was kept less than a minute ago: this one is not".into());
    }
    store.keep_reading(&reading, now).map_err(|e| e.to_string())
}

/// The line that says what the newest reading was. Empty if there was none.
fn reading_line(store: &Store, now: u64) -> Result<String, String> {
    let Some(last) = store.last_reading().map_err(|e| e.to_string())? else {
        return Ok(String::new());
    };
    let reading = last.reading;
    let mut line = String::new();
    if let Some(battery) = reading.battery {
        line += &format!("battery {battery}%, ");
    }
    for (what, watts) in [("sun", reading.sun), ("draw", reading.draw)] {
        if let Some(watts) = watts {
            let watts = tenths(watts.into());
            line += &format!("{what} {} W, ", watts.strip_suffix(".0").unwrap_or(&watts));
        }
    }
    let minutes = now
        .checked_sub(last.at_micros)
        .map(|since| since / 60_000_000);
    line += &match minutes {
        None => "read later than now, by the clock".to_owned(),
        Some(0) => "read just now".to_owned(),
        Some(n @ ..120) => format!("read {n} min ago"),
        Some(n @ ..2_880) => format!("read {} h ago", n / 60),
        Some(n) => format!("read {} d ago", n / 1_440),
    };
    Ok(format!(
        "{line} ({})\n",
        solarpds_repo::datetime(last.at_micros)
    ))
}

/// The line that says what the state is.
fn state_line(store: &Store) -> Result<String, String> {
    let power = store.power().map_err(|e| e.to_string())?;
    let writes = if power.state.writes_open() {
        "open"
    } else {
        "closed"
    };
    let mut line = format!("{}: writes {writes}", power.state.name());
    if power.since_micros > 0 {
        line += &format!(", since {}", solarpds_repo::datetime(power.since_micros));
    }
    Ok(line + "\n")
}

/// The `wind-down` command: closes writes, then moves the write-ahead log
/// into the database file, so that the store is whole when the power goes.
pub fn wind_down(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut retry_after = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--retry-after" => {
                let value = rest
                    .next()
                    .ok_or("--retry-after needs a number of seconds")?;
                retry_after = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("{value:?} is not a number of seconds"))?,
                );
            }
            _ => plain.push(arg.as_str()),
        }
    }
    let [store] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open_to_end(store)?;
    // Held until this run ends: `wake` does not open from an asleep set by
    // a wind-down that is still emptying the log. A second wind-down waits.
    let held = wind_down_lock(&store)?;
    held.lock().map_err(|e| e.to_string())?;
    let since = now_micros()?;
    store
        .set_power(PowerState::WindingDown, retry_after, since)
        .map_err(|e| e.to_string())?;
    println!("writes are closed: a write is told to come back later");
    // Every commit in the log is synced: the store is whole without the
    // checkpoint, and only takes longer to open. Writes stay closed,
    // winding down, and `wake` leaves it so in this boot until a wind-down
    // has finished.
    checkpoint(&store).map_err(|e| {
        format!(
            "{e}: writes stay closed, and what is in the log is safe in it, though the \
             store takes longer to open; run wind-down again to finish"
        )
    })?;
    // Asleep, if no one has changed the state since this run set it: that
    // is what `wake` opens from, where a winding down set in this boot,
    // still under way, it leaves alone.
    let slept = now_micros()?;
    let asleep = store
        .set_power_when(
            |p| p.state == PowerState::WindingDown && p.since_micros == since,
            PowerState::Asleep,
            retry_after,
            slept,
        )
        .map_err(|e| e.to_string())?;
    if !asleep {
        return Err(changed(&store)?);
    }
    // Setting asleep wrote to the log, as may sign-ins meanwhile: emptied
    // again. Whatever is left is as safe in the log as before.
    let emptied = checkpoint(&store);
    // And still the asleep this run set: a `wake` meanwhile opens writes,
    // and then the power should not go.
    let power = store.power().map_err(|e| e.to_string())?;
    if !(power.state == PowerState::Asleep && power.since_micros == slept) {
        return Err(changed(&store)?);
    }
    match emptied {
        Ok(()) => println!("the store is checkpointed: the power can go"),
        Err(e) => println!(
            "the log was not emptied of the last writes ({e}), which are safe in it: the power can go"
        ),
    }
    Ok(())
}

/// Moves the write-ahead log into the database file. A write already under
/// way finishes first. A reader, such as an export in progress, can keep
/// part of the log in use; each try waits a tenth of a second at most, so
/// as not to hold up the server's own work, and the tries go on for ten
/// seconds.
fn checkpoint(store: &Store) -> Result<(), solarpds_store::Error> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match store.checkpoint() {
            Err(solarpds_store::Error::Busy) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            done => return done,
        }
    }
}

/// The file a running `wind-down` holds locked, beside the store and apart
/// from its files, whose locks are SQLite's. Root may run a command on a store that
/// the server has as somebody else, who has to be able to open it as well.
fn wind_down_lock(store: &Store) -> Result<std::fs::File, String> {
    use std::io::{Error, ErrorKind::AlreadyExists};
    use std::os::unix::fs::OpenOptionsExt;
    let mut name = store.path().as_os_str().to_owned();
    name.push(".wind-down");
    let name = std::path::PathBuf::from(name);
    // One that is new is no link to anything, and only such a one is given away.
    let new = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&name);
    let lock = match new {
        Ok(lock) => {
            store.give(&lock);
            Ok(lock)
        }
        Err(e) if e.kind() == AlreadyExists => match std::fs::metadata(&name) {
            // To open a pipe is to wait for whoever reads from it.
            Ok(meta) if !meta.is_file() => Err(Error::other("it is not a plain file")),
            _ => std::fs::OpenOptions::new().write(true).open(&name),
        },
        Err(e) => Err(e),
    };
    lock.map_err(|e| {
        format!(
            "the wind-down lock beside the store, {}: {e}",
            name.display()
        )
    })
}

/// Why a wind-down stops short: another command changed the state.
fn changed(store: &Store) -> Result<String, String> {
    let state = store.power().map_err(|e| e.to_string())?.state;
    Ok(format!(
        "the state was changed to {} by another command while winding down: \
         this run does not say the power can go",
        state.name()
    ))
}

/// The `wake` command: the wake checklist. Writes stay closed until the
/// clock is no earlier than the newest commit, event or revision in a space
/// and the store's quick check finds nothing wrong; then writes open, and
/// relays are asked to read the server again.
pub fn wake(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut crawl = Vec::new();
    let mut hostname = None;
    let mut trust_clock = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--trust-clock" => trust_clock = true,
            "--crawl" => crawl.push(rest.next().ok_or("--crawl needs a relay")?.as_str()),
            "--hostname" => hostname = Some(rest.next().ok_or("--hostname needs a value")?),
            _ => plain.push(arg.as_str()),
        }
    }
    let [store] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    if !crawl.is_empty() {
        let hostname = hostname.ok_or("--crawl needs --hostname, the name relays read")?;
        check_hostname(hostname)?;
    }
    let store = open(store, false)?;
    let now = now_micros()?;
    // The state as this run begins: an asleep set after it is a wind-down
    // given while waking, which stands.
    let before = store.power().map_err(|e| e.to_string())?;
    // And whether a wind-down still runs: an asleep it has set is not one
    // it has finished with until it lets go of its lock.
    let winding = matches!(
        wind_down_lock(&store)?.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    );
    // Closed first, if they were open. A state that closes them already,
    // as the winding down a halted box was left in, stays.
    store
        .set_power_when(|p| p.state.writes_open(), PowerState::Waking, None, now)
        .map_err(|e| e.to_string())?;
    // The clock: every commit's revision is its time, and they must only go
    // up. A board without a battery-backed clock that has not yet been told
    // the time is behind the newest of them. What is in spaces has revisions of
    // its own, by the same clock, and nothing of it is on the firehose.
    let newest = store
        .newest_revision_micros()
        .and_then(|newest| Ok(newest.max(store.space_newest_micros()?)))
        .map_err(|e| e.to_string())?;
    match newest {
        Some(newest) if now < newest && trust_clock => println!(
            "the clock says {}, earlier than the newest time here, {}; trusted as asked: \
             revisions go on from the newest until the clock passes it",
            solarpds_repo::datetime(now),
            solarpds_repo::datetime(newest)
        ),
        Some(newest) if now < newest => {
            return Err(format!(
                "the clock says {}, earlier than the newest time here, a commit's, an event's or \
                 a space's, {}: writes stay closed until the time is set; run wake again then, or \
                 with --trust-clock if the clock is right and the store's time ran ahead",
                solarpds_repo::datetime(now),
                solarpds_repo::datetime(newest)
            ));
        }
        _ => {
            println!("the clock is no earlier than the newest commit, event or revision in a space")
        }
    }
    if let Some(found) = store.quick_check().map_err(|e| e.to_string())? {
        return Err(format!(
            "the store's quick check found something wrong, and writes stay closed: {found}"
        ));
    }
    println!("the store's quick check found nothing wrong");
    // Open from waking; or asleep, as `wind-down` leaves a box it has
    // finished with, if it was asleep when this run began; or from a
    // winding down an earlier boot left, as a box whose power went before it
    // finished. Not from a winding down set in this boot: that one is under
    // way, or was stopped part way.
    let opened = store
        .set_power_when(
            |p| match p.state {
                PowerState::Waking => true,
                PowerState::Asleep => {
                    before.state == PowerState::Asleep
                        && p.since_micros == before.since_micros
                        && !winding
                }
                PowerState::WindingDown => !p.set_this_boot,
                _ => false,
            },
            PowerState::Awake,
            None,
            now_micros()?,
        )
        .map_err(|e| e.to_string())?;
    if !opened {
        let power = store.power().map_err(|e| e.to_string())?;
        return Err(match power.state {
            PowerState::WindingDown => "a wind-down is under way in this boot, or was stopped \
                 before it finished: writes stay closed; run wind-down again, then wake"
                .to_owned(),
            PowerState::Asleep => "a wind-down ran while waking: writes stay closed; once it \
                 has finished, run wake again if the power is to stay"
                .to_owned(),
            state => format!(
                "the state changed to {} while waking: writes stay closed",
                state.name()
            ),
        });
    }
    // Uploads waiting for their post get a fresh hour: theirs may have run
    // out while the box slept.
    store
        .renew_unused_uploads(now_micros()?)
        .map_err(|e| e.to_string())?;
    println!("writes are open");
    // Relays that marked the server gone while it slept read it again from
    // their cursors. Asked once writes are open, so that a relay slow to
    // answer, or not there, keeps nothing closed.
    if let Some(hostname) = hostname {
        for relay in &crawl {
            match request_crawl(relay, hostname) {
                Ok(()) => println!("{relay} was asked to read {hostname}"),
                Err(failed) => println!(
                    "{relay} could not be asked to read {hostname}: {}",
                    failed.why
                ),
            }
        }
    }
    Ok(())
}
