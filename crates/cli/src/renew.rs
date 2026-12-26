//! The `renew` command: gives a public repo whose revision lies in the future one by
//! the clock, so that relays take what is written here again.
//!
//! It is for after the clock was ahead, and has been put right. `solarpds spaces renew`
//! is another thing: that is for spaces, after a copy was put back.

use crate::moving::{typed, writes_open};
use crate::{CLOCK_LEEWAY_MICROS, USAGE, note, now_micros, open};
use solarpds_repo::datetime;
use solarpds_store::Store;

/// The `renew` command.
pub fn renew(args: &[String]) -> Result<(), String> {
    let trust_clock = args.iter().any(|a| a == "--trust-clock");
    let plain: Vec<&String> = args.iter().filter(|a| *a != "--trust-clock").collect();
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    let account = store
        .account(did)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no account {did} in that store"))?;
    writes_open(&store, path)?;
    let now = now_micros()?;
    let clock = datetime(now);
    let revision = account.rev.timestamp_micros();
    if revision <= now.saturating_add(CLOCK_LEEWAY_MICROS) {
        println!(
            "nothing was changed: the clock says {clock}, and the revision of {did} is of {}, which \
             is not further ahead than relays bear",
            datetime(revision)
        );
        return Ok(());
    }
    if !trust_clock {
        return Err(format!(
            "the revision of {did} is of {}, and this machine's clock says {clock}. If the clock is \
             right, relays take nothing that is written here until that time has come, and this \
             command puts it right: run it again with --trust-clock. If it is behind, set it, and \
             there is nothing to put right. Nothing was changed",
            datetime(revision)
        ));
    }
    store.bring_back(did, now).map_err(|e| e.to_string())?;
    println!(
        "{did} has a revision by the clock now, {clock}, and nothing in it was changed. Relays are \
         told to read it as it is, what was written meanwhile included. One that is not reading here \
         just now hears of it when it is asked again: `serve --crawl` does that within twenty \
         minutes, and `solarpds request-crawl` at once"
    );
    Ok(())
}

/// Says when the server starts that relays take nothing of an account, since nothing
/// else shows it, and that something in a space is dated ahead, which stays so.
pub fn say_ahead(store: &Store, path: &str) {
    let Ok(now) = now_micros() else { return };
    for (did, revision) in store.repos_ahead(now).unwrap_or_default() {
        note(format_args!(
            "the revision of {did} is of {}, which is ahead of the clock, and relays take nothing \
             that is written there until then. If the clock is right and was ahead before, `solarpds \
             renew {} {did} --trust-clock` puts that right",
            datetime(revision),
            typed(path)
        ));
    }
    let newest = store.space_newest_micros().ok().flatten();
    if let Some(newest) = newest.filter(|at| *at > now.saturating_add(CLOCK_LEEWAY_MICROS)) {
        note(format_args!(
            "a revision in a space here is of {}, which is ahead of the clock. If the clock is right \
             and was ahead before, nothing puts that right, and it is over when that time has come. \
             Until then other servers may not take what is written there, and once the box has slept \
             only `solarpds wake {} --trust-clock` opens writes",
            datetime(newest),
            typed(path)
        ));
    }
}
