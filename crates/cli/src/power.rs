//! The commands a box's supervisor runs as the battery rises and falls:
//! `power` to show or set the state and the battery's charge, `wind-down`
//! before the power is cut, and `wake` when it comes back. See
//! docs/power.md.

use crate::{USAGE, check_hostname, now_micros, open, request_crawl};
use solarpds_store::{PowerState, Store};

/// The `power` command: shows the state, or sets it to awake or thrifty,
/// and keeps the battery's charge if given.
pub fn power(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut battery = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--battery" => {
                let value = rest.next().ok_or("--battery needs a percentage")?;
                let percent: u8 = value
                    .parse()
                    .ok()
                    .filter(|p| *p <= 100)
                    .ok_or_else(|| format!("{value:?} is not a percentage from 0 to 100"))?;
                battery = Some(percent);
            }
            _ => plain.push(arg.as_str()),
        }
    }
    let (store, wanted) = match plain.as_slice() {
        [store] => (*store, None),
        [store, state] => (*store, Some(*state)),
        _ => return Err(USAGE.into()),
    };
    let store = open(store, false)?;
    if let Some(percent) = battery {
        store.set_battery(percent).map_err(|e| e.to_string())?;
    }
    if let Some(wanted) = wanted {
        let state = match PowerState::parse(wanted) {
            Some(state @ (PowerState::Awake | PowerState::Thrifty)) => state,
            Some(_) => {
                return Err(format!(
                    "{wanted} is set by `solarpds wind-down` and `solarpds wake`, \
                     which do what it takes"
                ));
            }
            None => return Err(format!("{wanted:?} is not a power state: awake or thrifty")),
        };
        let now = store.power().map_err(|e| e.to_string())?;
        // Writes closed open only through the wake checklist.
        if !now.state.writes_open() {
            return Err(format!(
                "the server is {}, and writes are closed: run `solarpds wake` to open them",
                now.state.name()
            ));
        }
        store
            .set_power(state, None, now_micros()?)
            .map_err(|e| e.to_string())?;
    }
    show(&store)
}

/// Says what the state is.
fn show(store: &Store) -> Result<(), String> {
    let power = store.power().map_err(|e| e.to_string())?;
    let writes = if power.state.writes_open() {
        "open"
    } else {
        "closed"
    };
    print!("{}: writes {writes}", power.state.name());
    if let Some(battery) = power.battery {
        print!(", battery {battery}%");
    }
    if power.since_micros > 0 {
        print!(", since {}", solarpds_repo::datetime(power.since_micros));
    }
    println!();
    Ok(())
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
    let store = open(store, false)?;
    store
        .set_power(PowerState::WindingDown, retry_after, now_micros()?)
        .map_err(|e| e.to_string())?;
    println!("writes are closed: a write is told to come back later");
    // A write already under way finishes first: the checkpoint waits its
    // turn. A reader, such as an export in progress, can keep part of the
    // log in use; it is asked a few times more.
    let mut tries = 0;
    loop {
        match store.checkpoint() {
            Ok(()) => break,
            Err(solarpds_store::Error::Busy) if tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            Err(e) => {
                return Err(format!(
                    "{e}; writes stay closed, and what is in the log is safe in it, \
                     though the store takes longer to open"
                ));
            }
        }
    }
    println!("the store is checkpointed: the power can go");
    Ok(())
}

/// The `wake` command: the wake checklist. Writes stay closed until the
/// clock is no earlier than the newest commit and the store's quick check
/// finds nothing wrong; then relays are asked to read the server again, and
/// writes open.
pub fn wake(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut crawl = Vec::new();
    let mut hostname = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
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
    if store.power().map_err(|e| e.to_string())?.state != PowerState::Waking {
        store
            .set_power(PowerState::Waking, None, now)
            .map_err(|e| e.to_string())?;
    }
    // The clock: every commit's revision is its time, and they must only go
    // up. A board without a battery-backed clock that has not yet been told
    // the time is behind the newest of them.
    if let Some(newest) = store.newest_revision_micros().map_err(|e| e.to_string())?
        && now < newest
    {
        return Err(format!(
            "the clock says {}, earlier than the newest commit here, {}: writes stay closed \
             until the time is set; run wake again then",
            solarpds_repo::datetime(now),
            solarpds_repo::datetime(newest)
        ));
    }
    println!("the clock is no earlier than the newest commit");
    if let Some(found) = store.quick_check().map_err(|e| e.to_string())? {
        return Err(format!(
            "the store's quick check found something wrong, and writes stay closed: {found}"
        ));
    }
    println!("the store's quick check found nothing wrong");
    // Relays that marked the server gone while it slept read it again from
    // their cursors. One that cannot be asked is said, and does not keep
    // writes closed.
    if let Some(hostname) = hostname {
        for relay in &crawl {
            match request_crawl(relay, hostname) {
                Ok(()) => println!("{relay} was asked to read {hostname}"),
                Err(e) => println!("{relay} could not be asked to read {hostname}: {e}"),
            }
        }
    }
    store
        .set_power(PowerState::Awake, None, now_micros()?)
        .map_err(|e| e.to_string())?;
    println!("writes are open");
    Ok(())
}
