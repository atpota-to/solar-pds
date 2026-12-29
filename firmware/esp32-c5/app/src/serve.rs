//! The server on the chip. What a person or a supervisor does on Linux before it may write
//! (`solarpds wake`) is done here at each start: the network, the time, a look at the store.

use crate::settings::Settings;
use crate::{CARD, board, report};
use solarpds_server::identity::{Place, Settling, at_its_host, everybody, is_asked};
use solarpds_server::{App, Config, Crawl, Failed, Limits};
use solarpds_store::{PowerState, Store};
use std::net::TcpListener;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How much memory SQLite may keep pages in, in KiB. It has 2 MiB on Linux.
const CACHE_KIB: u32 = 512;

/// Who is asked for the time if the settings name nobody: volunteers' servers, a near one.
const TIME_SERVER: &str = "pool.ntp.org";

/// What the chip has room for. ESP-IDF is told how many sockets there can be, in
/// `sdkconfig.defaults`, which has to fit these.
fn limits() -> Limits {
    Limits {
        max_connections: 12,
        max_streams: 2,
        max_proxied: 2,
        max_subscribers: 4,
        // As on Linux, where a thread's stack takes up only what it has used. Here it is
        // taken whole. The server's tests need between 36 and 40 KiB.
        stack: 96 * 1024,
        piece: 32 * 1024,
        ..Limits::default()
    }
}

fn said<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> String {
    move |error| format!("{what}: {error}")
}

/// The time of day, in microseconds since 1970.
fn now() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(now.as_micros()).unwrap_or(u64::MAX)
}

/// Joins the network and serves until the power goes. If the network is not there, the chip
/// starts again after a while, and so tries until it is.
pub fn for_ever(settings: &Settings) -> Result<(), String> {
    let hostname = settings.need("hostname")?;
    let ip = board::join_wifi(
        settings.need("ssid")?,
        settings.need("password")?,
        Duration::from_secs(30),
    )?;
    println!("wifi: connected, address {ip}");
    report("with Wi-Fi");
    learn_time(settings)?;

    let path = format!("{CARD}/solar.db");
    if !std::fs::exists(&path).map_err(said("the store"))? {
        return Err("there is no store on the card: `card.py put` puts one there".into());
    }
    let mut store = Store::open_existing(path.as_ref()).map_err(said("the store"))?;
    store
        .set_cache_kib(CACHE_KIB)
        .map_err(said("SQLite's cache"))?;
    // However it was left: the chip has only now started. A card that takes no more writes can
    // still be read.
    let mut closed = close_writes(&store);
    for _ in 0..5 {
        if closed.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        closed = close_writes(&store);
    }
    if let Err(error) = &closed {
        println!("WRITES STAY CLOSED: the card takes none: {error}");
    }

    let mut app = App::new(
        store,
        Config {
            hostname: hostname.to_owned(),
        },
    )?;
    if let Some(plc) = settings.get("plc") {
        app.set_plc(plc)?;
    }
    for service in settings.list("services") {
        let (target, url) = service
            .split_once('=')
            .ok_or("a service in the settings is not <did#service>=<url>")?;
        app.set_service(target, url)?;
    }
    let relays: Vec<String> = settings.list("relays").map(str::to_owned).collect();
    if !relays.is_empty() {
        let named = hostname.to_owned();
        let request = move |relay: &str| request_crawl(relay, &named);
        app.set_crawl(Crawl::new(hostname, relays, Box::new(request)));
    }
    let listener = TcpListener::bind("0.0.0.0:80").map_err(said("port 80"))?;
    report("with the store open");
    if settings.get("watch").is_some() {
        watch()?;
    }
    match settings.get("power") {
        None | Some("full") => {}
        Some("slower") => board::save_power(false)?,
        Some("sleep") => board::save_power(true)?,
        Some(_) => return Err("`power` is full, slower or sleep".into()),
    }
    println!("SERVING: {hostname}");
    open_writes_beside(settings, closed.is_ok())?;
    Err(solarpds_server::serve(listener, app, limits()).to_string())
}

/// Has the store say that writes are closed, which everybody goes by who would write.
fn close_writes(store: &Store) -> Result<(), solarpds_store::Error> {
    store.set_power(PowerState::Waking, None, now())
}

/// Waits until the chip knows the time, which it does not when it starts. Before that nobody
/// is answered: what is signed or handed out is dated, and no certificate can be checked.
fn learn_time(settings: &Settings) -> Result<(), String> {
    if let Some(time) = settings.get("time") {
        // For a test.
        return board::set_clock(time.parse().map_err(|_| "`time` is not a number")?);
    }
    let server = settings.get("time_server").unwrap_or(TIME_SERVER);
    while !board::ask_time(server, Duration::from_secs(30))? {
        println!("the time: {server} has not answered yet, and is asked again");
    }
    println!(
        "the time: {}, from {server}",
        solarpds_repo::datetime(now())
    );
    Ok(())
}

/// What keeps writes closed.
enum Shut {
    /// The clock is behind the newest time in the store, this one.
    Early(u64),
    /// An error, which can pass like the clock's.
    Failed(String),
    /// The store is damaged, and that takes a person.
    Damaged(String),
}

impl Shut {
    fn by<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> Shut {
        move |error| Shut::Failed(format!("{what}: {error}"))
    }
}

/// Has writes opened beside the server, which answers whoever reads meanwhile: to look through
/// a large store takes minutes. Unless the store is damaged it is tried again until it is done.
///
/// If they are not yet `closed`, since the card took no writes, that comes first, and is tried
/// each second: once the card takes them again, nobody is to write before the store was looked
/// at, or at all if the settings say that writes stay closed.
fn open_writes_beside(settings: &Settings, closed: bool) -> Result<(), String> {
    let stay_closed = settings.get("writes") == Some("closed");
    let trust_clock = settings.get("trust_clock") == Some("yes");
    let server = match settings.get("time") {
        Some(_) => None,
        None => Some(
            settings
                .get("time_server")
                .unwrap_or(TIME_SERVER)
                .to_owned(),
        ),
    };
    // For a test.
    let cut = (
        settings.number("cut_from_serving")?,
        settings.get("noise").map(str::to_owned),
    );
    let open = || Store::open_existing(format!("{CARD}/solar.db").as_ref());
    let until_open = move || {
        while !closed && open().and_then(|store| close_writes(&store)).is_err() {
            std::thread::sleep(Duration::from_secs(1));
        }
        if stay_closed {
            println!("writes stay closed, as the settings say");
            return;
        }
        let mut told = String::new();
        loop {
            let shut = open()
                .map_err(Shut::by("the store"))
                .and_then(|mut store| open_writes(&mut store, trust_clock));
            let why = match shut {
                Ok(()) => break,
                Err(Shut::Damaged(what)) => {
                    println!("WRITES STAY CLOSED: SQLite finds the store damaged: {what}");
                    return;
                }
                Err(Shut::Failed(why)) => format!(" for now: {why}"),
                Err(Shut::Early(newest)) => format!(
                    " until {}, the newest time in the store, which the clock is behind. If it is \
                     right, `trust_clock = yes` in the settings opens them",
                    solarpds_repo::datetime(newest),
                ),
            };
            if why != told {
                println!(
                    "WRITES STAY CLOSED{why}. It is {}",
                    solarpds_repo::datetime(now())
                );
                told = why;
            }
            // The clock is put right by the next answer about the time, or by waiting.
            std::thread::sleep(Duration::from_secs(60));
            if let Some(server) = &server
                && let Err(error) = board::ask_time(server, Duration::from_secs(30))
            {
                println!("{error}");
            }
        }
        if let (Some(sectors), noise) = cut {
            board::cut_after(sectors, noise.as_deref());
        }
    };
    std::thread::Builder::new()
        .stack_size(limits().stack)
        .spawn(until_open)
        .map(|_| ())
        .map_err(said("a thread to open writes"))
}

/// Opens writes, if the clock and the store are as they should be, and nobody here is known to
/// have moved away. What `solarpds wake` does on Linux.
fn open_writes(store: &mut Store, trust_clock: bool) -> Result<(), Shut> {
    store
        .set_cache_kib(CACHE_KIB)
        .map_err(Shut::by("SQLite's cache"))?;
    let newest = store
        .newest_revision_micros()
        .and_then(|newest| Ok(newest.max(store.space_newest_micros()?)))
        .map_err(Shut::by("the newest commit"))?
        .unwrap_or_default();
    // A clock that was a little fast before this start is waited for.
    let ahead = Duration::from_micros(newest.saturating_sub(now()));
    if !trust_clock && ahead > Duration::from_secs(30) {
        return Err(Shut::Early(newest));
    } else if !trust_clock {
        std::thread::sleep(ahead);
    }
    let begun = Instant::now();
    if damage(store)?.is_some() {
        // SQLite also says this of a page that the card did not give at once.
        println!("SQLite finds the store damaged, and is asked again");
        if let Some(what) = damage(store)? {
            return Err(Shut::Damaged(what));
        }
    }
    let took = begun.elapsed().as_secs_f32();
    look_at_identities(store);
    // Room for whoever has to end something when the card is full. It is there after the
    // first start.
    if let Err(error) = store.keep_spare() {
        println!("no room can be kept free for a full card: {error}");
    }
    store
        .set_power(PowerState::Awake, None, now())
        .map_err(Shut::by("opening writes"))?;
    println!("writes are open: the store was looked through in {took:.1} s");
    if let Err(error) = store.renew_unused_uploads(now()) {
        println!("pictures that were uploaded for no post yet may be deleted early: {error}");
    }
    Ok(())
}

/// What SQLite finds wrong with the store.
fn damage(store: &Store) -> Result<Option<String>, Shut> {
    match store.quick_check() {
        Ok(found) => Ok(found),
        // It can be too damaged for the check to get to its end.
        Err(solarpds_store::Error::Sqlite(error))
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseCorrupt) =>
        {
            Ok(Some(error.to_string()))
        }
        Err(error) => Err(Shut::by("SQLite's check")(error)),
    }
}

/// Before anybody can write: if the store is a copy that was put back, an account may have moved
/// away since, and what is written to that one here would be lost. For ten seconds at most, as
/// on Linux. The server itself looks as well, for longer.
fn look_at_identities(store: &Store) {
    let Ok(Some(served)) = store.served() else {
        return;
    };
    let Ok(all) = everybody(store) else {
        return;
    };
    if all.is_empty() || !is_asked(&served) {
        return;
    }
    let settling = Settling {
        place: Place::Store(store),
        directory: &served.directory,
        read: &at_its_host,
        now: &now,
        say: &|line| println!("{line}"),
        pause: &std::thread::sleep,
        until: Some(Instant::now() + Duration::from_secs(10)),
        answers: None,
    };
    if let (left, Some(why)) = settling.round(all, &served.address) {
        println!(
            "the identities of {} accounts could not be looked at yet: {why}",
            left.len()
        );
    }
}

/// Asks a relay to read this server, as `solarpds serve --crawl` does.
fn request_crawl(relay: &str, hostname: &str) -> Result<(), Failed> {
    let base = match relay.trim_end_matches('/') {
        url if url.contains("://") => url.to_owned(),
        name => format!("https://{name}"),
    };
    let answer = solarpds_fetch::request(
        "POST",
        &format!("{base}/xrpc/com.atproto.sync.requestCrawl"),
        &[("content-type", "application/json")],
        format!("{{\"hostname\":\"{hostname}\"}}").as_bytes(),
        &solarpds_fetch::Limits {
            deadline: Some(Instant::now() + Duration::from_secs(60)),
            ..Default::default()
        },
    )
    .map_err(|error| Failed {
        why: format!("{relay}: {error}"),
        answered: false,
    })?;
    if !(200..300).contains(&answer.status) {
        let said = solarpds_fetch::printable(&answer.body, 300);
        return Err(Failed {
            why: format!("{relay}: {} {said}", answer.status),
            answered: true,
        });
    }
    println!("{relay} was asked to read {hostname}");
    Ok(())
}

/// For a test: says how much memory is left each time it is less than ever before, and every
/// ten seconds. This wakes the chip four times a second.
fn watch() -> Result<(), String> {
    let look = || {
        let mut before = (u32::MAX, u32::MAX);
        for turn in 0_u32.. {
            let (on_chip, outside) = board::heap();
            let now = (on_chip.lowest, outside.lowest);
            if now.0 < before.0 || now.1 < before.1 {
                report("at a new low");
                before = now;
            } else if turn % 40 == 0 {
                report("now");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    std::thread::Builder::new()
        .stack_size(16 * 1024)
        .spawn(look)
        .map(|_| ())
        .map_err(said("a thread to watch"))
}
