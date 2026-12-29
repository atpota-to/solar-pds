//! The server on the chip. What a person or a supervisor does on Linux before it may write
//! (`solarpds wake`) is done here at each start: the network, the time, a look at the store.

use crate::settings::Settings;
use crate::{CARD, board, report};
use solarpds_server::{App, Config, Crawl, Failed, Limits};
use solarpds_store::{PowerState, Store};
use std::net::TcpListener;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How much memory SQLite may keep pages in, in KiB. It has 2 MiB on Linux.
const CACHE_KIB: u32 = 512;

/// Who is asked for the time if the settings name nobody: volunteers' servers, a near one.
const TIME_SERVER: &str = "pool.ntp.org";

/// How far behind the newest commit the clock may be for it to be worth waiting.
const PATIENCE: Duration = Duration::from_secs(600);

/// What the chip has room for. ESP-IDF is told how many sockets there can be, in
/// `sdkconfig.defaults`: one for each connection here, for the listener, for one that is
/// turned away, and for what the server asks of others.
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
    let mut store = Store::open(path.as_ref()).map_err(said("the store"))?;
    store
        .set_cache_kib(CACHE_KIB)
        .map_err(said("SQLite's cache"))?;
    // However it was left: the chip has only now started.
    store
        .set_power(PowerState::Waking, None, now())
        .map_err(said("closing writes"))?;
    if settings.get("writes") == Some("closed") {
        println!("writes stay closed, as the settings say");
    } else {
        open_writes(&store)?;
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
    crate::cut(settings, "cut_from_serving")?;
    println!("SERVING: {hostname}");
    Err(solarpds_server::serve(listener, app, limits()).to_string())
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

/// Opens writes, if the clock and the store are as they should be. If not it says why, and
/// the server only answers whoever reads. What `solarpds wake` does on Linux.
fn open_writes(store: &Store) -> Result<(), String> {
    let newest = store
        .newest_revision_micros()
        .and_then(|newest| Ok(newest.max(store.space_newest_micros()?)))
        .map_err(said("the newest commit"))?;
    // A clock that was a little fast before this start is waited for.
    let ahead = Duration::from_micros(newest.unwrap_or_default().saturating_sub(now()));
    if ahead <= PATIENCE {
        std::thread::sleep(ahead);
    }
    if newest.is_some_and(|newest| now() < newest) {
        println!(
            "WRITES STAY CLOSED: the newest time in the store is {}, and it is only {}",
            solarpds_repo::datetime(newest.unwrap_or_default()),
            solarpds_repo::datetime(now()),
        );
        return Ok(());
    }
    let begun = Instant::now();
    if let Some(wrong) = store.quick_check().map_err(said("SQLite's check"))? {
        println!("WRITES STAY CLOSED: SQLite finds the store damaged: {wrong}");
        return Ok(());
    }
    // Room for whoever has to end something when the card is full. It is there after the
    // first start.
    if let Err(error) = store.keep_spare() {
        println!("no room can be kept free for a full card: {error}");
    }
    store
        .set_power(PowerState::Awake, None, now())
        .and_then(|()| store.renew_unused_uploads(now()))
        .map_err(said("opening writes"))?;
    println!(
        "writes are open: the store was looked through in {:.1} s",
        begun.elapsed().as_secs_f32()
    );
    Ok(())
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
