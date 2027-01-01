//! The server on the chip. What a person or a supervisor does on Linux before it may write
//! (`solarpds wake`) is done here at each start: the network, the time, a look at the store.

use crate::face::Mood;
use crate::first::{self, ASKS, Done, First, Outside, Step, Wait};
use crate::settings::{Settings, nearly};
use crate::tunnel::{self, Far, Ground, Way};
use crate::{CARD, board, board::For, board::Time, board::Who, report, screen, wifi};
use rusqlite::{Connection, OpenFlags};
use solarpds_drisl::Value;
use solarpds_repo::plc::State;
use solarpds_server::identity::{
    Internet, Names, Place, Settling, at_its_host, everybody, is_asked,
};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_server::{App, Config, Crawl, Failed, Limits};
use solarpds_store::{Error, PowerState, Store};
use std::cell::Cell;
use std::net::TcpListener;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How much memory SQLite may keep pages in, in KiB. It has 2 MiB on Linux.
const CACHE_KIB: u32 = 512;

/// After how long in which nobody has answered a network may be one of no use.
const NO_USE: Duration = Duration::from_secs(3 * 60);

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

/// Joins a network and serves until the power goes. If there is none, the chip starts again after a
/// while, and so tries until there is. If it is lost later, the server goes on: `which.rs`.
pub fn for_ever(settings: &Settings) -> Result<(), String> {
    let hostname = settings.need("hostname")?;
    screen::step("looking for Wi-Fi");
    wifi::join(settings)?;
    report("with Wi-Fi");
    screen::step("asking the time");
    let far = far(settings, hostname);
    learn_time(settings, far.as_ref())?;

    screen::step("opening the store");
    let path = format!("{CARD}/solar.db");
    let wanted = settings.get(ASKS);
    let other = nearly(settings, ASKS).filter(|_| wanted.is_none());
    if let Some(other) = other {
        println!(
            "`{other}` in the settings asks for nothing: what asks for an account is `{ASKS}`"
        );
    }
    // One that is empty is none: what a cut can leave as one is made, if the card has no journal.
    let is_there = std::fs::exists(&path).map_err(said("the store"))?
        && (wanted.is_none() || std::fs::metadata(&path).map_err(said("the store"))?.len() > 0);
    match wanted {
        _ if is_there => {}
        Some(handle) => make_store(handle)?,
        None => {
            screen::trouble(match other {
                None => "no store on the card",
                Some(_) => "the setting is written new_account",
            });
            return Err(format!(
                "there is no store on the card: `card.py put` puts one there, and `{ASKS} = \
                 <handle>` in the settings has the board make one with a new account"
            ));
        }
    }
    // Until the log is empty nobody else may write to it, whatever it is that they write.
    board::log_for(Who::OnlyMe);
    // A card that takes no more writes can still be read. Then nothing may be tidied either.
    let log = empty_log(&path);
    let mut store = if let Err(error) = &log {
        println!("{error}");
        Store::open_untidied(path.as_ref())
    } else {
        Store::open_existing(path.as_ref())
    }
    .map_err(said("the store"))?;
    drop(log);
    store
        .set_cache_kib(CACHE_KIB)
        .map_err(said("SQLite's cache"))?;
    // However it was left: the chip has only now started.
    let mut closed = close_writes(&path, &store);
    for _ in 0..5 {
        if closed.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        closed = close_writes(&path, &store);
    }
    if let Err(error) = &closed {
        solarpds_store::hold_writes(true);
        board::log_for(Who::Nobody);
        writes_are(
            "WRITES STAY CLOSED: the card takes none",
            Some("no writes: the card takes none"),
        );
        println!("the card says: {error}");
    } else {
        board::log_for(Who::Everybody);
    }

    // Whether that can be read is for the server to find out, as it is without that setting.
    let has_nobody = || store.accounts_page(None, 1).is_ok_and(|all| all.is_empty());
    NOBODY_YET.store(wanted.is_some() && has_nobody(), Ordering::Relaxed);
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
        // A relay that came now would find nothing, or not find this server. Once the account is
        // there the server sees something new, and asks a minute after the last time.
        let request = move |relay: &str| match NOBODY_YET.load(Ordering::Relaxed) {
            true => Err(Failed {
                why: format!("{relay}: there is no account to read yet"),
                answered: false,
            }),
            false => request_crawl(relay, &named),
        };
        app.set_crawl(Crawl::new(hostname, relays, Box::new(request)));
    }
    // With a tunnel all that is asked comes from this board itself. Whoever else is in the network
    // could say that they come from any address, which the server believes of who is near.
    let is_hidden = far.is_some() && settings.get("home") != Some("yes");
    let near = if is_hidden {
        "127.0.0.1:80"
    } else {
        "0.0.0.0:80"
    };
    let listener = TcpListener::bind(near).map_err(said("port 80"))?;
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
    screen::serves(hostname, app.events().clone());
    if far.is_some() {
        // Whoever makes an account waits for it.
        screen::way(tunnel::DIALLING);
    }
    open_writes_beside(settings, closed.is_ok())?;
    say_each_minute(format!("SERVING: {hostname}"))?;
    if let Some(far) = far {
        keep_tunnel(
            far,
            Here {
                time_server: time_server(settings).to_owned(),
                watched: settings.get("watch").is_some(),
            },
        )?;
    }
    Err(solarpds_server::serve(listener, app, limits()).to_string())
}

/// Makes an empty store for the account of this name, if the card never had one.
fn make_store(handle: &str) -> Result<(), String> {
    first::name(ASKS, handle).inspect_err(|_| screen::trouble("new_account is no name"))?;
    let Some(found) = first::make_store(CARD)? else {
        println!("there was no store on the card, and an empty one is made for {handle}");
        return Ok(());
    };
    screen::trouble(&format!("no store on the card, but {found}"));
    Err(format!(
        "there is no store on the card, but `{found}` is there, so it had one. None is made, since \
         an account in it would be another one than the account that there was. `card.py put` puts a \
         store back, and docs/moving.md says under `my board died` how `{0}` brings an account back. \
         For another account the card may have nothing that begins with `solar.db`, no folder `taken` \
         and no `{0}`. Keep what is in them: whoever has it can take the old account back",
        first::FILE
    ))
}

/// What was last said of writes.
static WRITES: Mutex<String> = Mutex::new(String::new());

/// What was last said of the account that the board makes by itself, or of its keys.
static FIRST: Mutex<String> = Mutex::new(String::new());

/// Whether there is no account yet, and one is to be made.
static NOBODY_YET: AtomicBool = AtomicBool::new(false);

/// Says how it is with writes. If that is not as it should be, `trouble` is what the screen says.
fn writes_are(what: &str, trouble: Option<&str>) {
    println!("{what}");
    match trouble {
        Some(trouble) => screen::trouble(trouble),
        None => screen::fine(),
    }
    if let Ok(mut said) = WRITES.lock() {
        what.clone_into(&mut said);
    }
}

/// Where the tunnel goes, if the settings want one that there can be.
fn far(settings: &Settings, hostname: &str) -> Option<Far> {
    let key = settings.get("tunnel_key")?;
    if key.len() < tunnel::SHORTEST_KEY {
        println!("the tunnel: `tunnel_key` is too short, so there is none");
        let why = "no tunnel: its key is too short";
        screen::way(Way::Shut { why, lasts: true });
        return None;
    }
    Some(Far {
        name: settings.get("tunnel").unwrap_or(hostname).to_owned(),
        port: 443,
        key: key.to_owned(),
        server: ([127, 0, 0, 1], 80).into(),
    })
}

/// This board, for the tunnel.
struct Here {
    /// Who is asked for the time.
    time_server: String,
    /// For a test: whether to say how much of the stack was never used.
    watched: bool,
}

impl Ground for Here {
    fn network(&self) -> Option<u32> {
        wifi::is_in()
    }

    fn stay_awake(&self, yes: bool) {
        board::wifi_awake(For::Tunnel, yes);
        if self.watched && !yes {
            println!("the tunnel: its stack has {} left", board::stack_left());
        }
    }

    fn way(&self, is: Way) {
        screen::way(is);
    }

    fn time(&self, millis: u64) {
        let time = millis / 1000;
        // By less it is not worth a jump.
        if time.abs_diff(now() / 1_000_000) > 1 && board::time_said(time) {
            println!(
                "the time: {}, from the tunnel",
                solarpds_repo::datetime(now())
            );
        }
    }

    fn out_of_reach(&self, network: u32, since: Duration) {
        // If there is another known network, the board leaves this one for a moment. So not while it has
        // a connection to anybody: the one socket is the listener's.
        let (_, sockets, _) = board::open();
        if since < NO_USE || sockets > 1 {
            return;
        }
        // It can be that only the far end is away.
        let time = board::ask_time(&self.time_server, Duration::from_secs(10));
        if time.is_ok_and(|time| time == Time::Silent) {
            println!(
                "the tunnel: nobody has answered in this network for {} s",
                since.as_secs()
            );
            wifi::no_use(network);
        }
    }
}

/// Has a thread keep the tunnel open.
fn keep_tunnel(far: Far, here: Here) -> Result<(), String> {
    let keep = move || {
        if let Err(error) = tunnel::for_ever(&far, &here) {
            println!("{error}");
        }
    };
    std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(keep)
        .map(|_| ())
        .map_err(said("a thread for the tunnel"))
}

/// Says every minute how things are. The board's USB port is there once it has power, and what
/// it said before somebody listens is lost.
fn say_each_minute(who: String) -> Result<(), String> {
    let say = move || {
        loop {
            std::thread::sleep(Duration::from_secs(60));
            let who = board::address().map_or_else(
                || format!("{who}, in no network"),
                |address| format!("{who} at http://{address}"),
            );
            let card = board::card_use();
            println!(
                "{who}; {}; {}the card has {} MB, at {} kHz; it is {}",
                WRITES.lock().map(|said| said.clone()).unwrap_or_default(),
                FIRST.lock().map(|said| said.clone()).unwrap_or_default(),
                card.megabytes,
                card.khz,
                solarpds_repo::datetime(now())
            );
        }
    };
    std::thread::Builder::new()
        .stack_size(16 * 1024)
        .spawn(say)
        .map(|_| ())
        .map_err(said("a thread to say how things are"))
}

/// Whether there was no room on the card for something. Where the store's file cannot be made
/// longer SQLite does not say why. If the card takes no writes at all, no room can be given up
/// either, so nothing is lost by taking that for the same.
fn is_full(error: &Error) -> bool {
    let code = match error {
        Error::Sqlite(error) => error.sqlite_error().map(|error| error.extended_code),
        _ => None,
    };
    error.is_full() || code == Some(rusqlite::ffi::SQLITE_IOERR_TRUNCATE)
}

/// Does something to a store that needs room on the card. If there is none, some of what the
/// store keeps for that is given up, 2 MB at a time, for as long as there is any.
fn with_room<T>(path: &str, does: impl Fn() -> Result<T, Error>) -> Result<T, Error> {
    loop {
        match does() {
            Err(error) if is_full(&error) && solarpds_store::give_up_room(path.as_ref()) => {
                println!("the card is full: some of the room that is kept for that is given up");
            }
            done => return done,
        }
    }
}

/// Puts what is in a store's log into the store and empties the log, which has to come before
/// anything is written after a start.
///
/// SQLite is told that a cut can spoil the whole sector it was writing, and so ends each commit
/// on a sector of its own (`SQLITE_POWERSAFE_OVERWRITE=0`). But after a cut the log can end
/// in the middle of one, and SQLite goes on from there. If the power went again just then, the
/// last commit would be lost, which somebody was told is written.
///
/// If the store cannot be opened since the card does not read what was being written, that is
/// put right first. What this returns has to be kept until the store is open: SQLite deletes a
/// log when the last who has it goes.
pub fn empty_log(path: &str) -> Result<Connection, String> {
    let once = || {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let store = Connection::open_with_flags(path, flags)?;
        let busy = store.query_row("PRAGMA wal_checkpoint(TRUNCATE)", (), |row| {
            row.get::<_, i64>(0)
        })?;
        if busy == 0 {
            Ok(store)
        } else {
            Err(Error::Busy)
        }
    };
    let mut done = with_room(path, once);
    if done.is_err() && board::mend(path) {
        done = with_room(path, once);
    }
    done.map_err(|error| format!("the store's log: {error}"))
}

/// Has the store say that writes are closed, which everybody goes by who would write.
fn close_writes(path: &str, store: &Store) -> Result<(), Error> {
    with_room(path, || store.checkpoint())?; // see `empty_log`
    with_room(path, || store.set_power(PowerState::Waking, None, now()))
}

/// Ends writing, since the chip is about to start again: who was being answered has a moment for it,
/// and then the store is left as at a start, when all this is done once more.
pub fn end() {
    solarpds_store::hold_writes(true);
    std::thread::sleep(Duration::from_secs(1));
    board::log_for(Who::OnlyMe);
    let path = format!("{CARD}/solar.db");
    let closed = Store::open_untidied(path.as_ref()).and_then(|store| close_writes(&path, &store));
    if let Err(error) = closed {
        println!("the store is left as it is: {error}");
    }
}

/// Waits until the chip knows the time, which it does not when it starts. Before that nobody
/// is answered: what is signed or handed out is dated, and no certificate can be checked.
///
/// Some networks let nothing out but what a browser asks for, and no question to a time server. With
/// a tunnel its far end is asked as well then.
fn learn_time(settings: &Settings, far: Option<&Far>) -> Result<(), String> {
    if let Some(time) = settings.get("time") {
        // For a test.
        return board::set_clock(time.parse().map_err(|_| "`time` is not a number")?);
    }
    let server = time_server(settings);
    // The network that nobody has answered in so far, and since when.
    let mut silent = (wifi::is_in(), Instant::now());
    loop {
        let mut is_silent = match board::ask_time(server, Duration::from_secs(30))? {
            Time::Known => break,
            Time::Unknown => false,
            Time::Silent => true,
        };
        println!("the time: {server} has not answered yet, and is asked again");
        if let Some(Far { name, .. }) = far {
            match tunnel::time_at(name) {
                Ok(time) if board::time_said(time) => {
                    let time = solarpds_repo::datetime(now());
                    println!("the time: {time}, from {name}, until a time server answers");
                    return Ok(());
                }
                Ok(time) => {
                    println!("the time: {name} says {time}, which cannot be");
                    is_silent = false;
                }
                Err(error) => println!("the time: {name}: {error}"),
            }
        }
        screen::trouble("the clock is not known");
        let network = wifi::is_in();
        if !is_silent || network != silent.0 {
            silent = (network, Instant::now());
        } else if silent.1.elapsed() >= NO_USE
            && let Some(network) = network
        {
            wifi::no_use(network);
        }
    }
    println!(
        "the time: {}, from {server}",
        solarpds_repo::datetime(now())
    );
    Ok(())
}

fn time_server(settings: &Settings) -> &str {
    settings.get("time_server").unwrap_or(TIME_SERVER)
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
/// If they are not yet `closed`, since the card took no writes, that comes first. It is tried
/// each second, and after a minute once in each. Until then nobody can write anything, which
/// this program sees to by itself.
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
    // For a test: after how many seconds that is tried again.
    let again = settings.number("try_again")?;
    let new = NewAccount {
        again: again.map(|seconds| Duration::from_secs(seconds.into())),
        time_server: server.clone(),
        handle: settings.get(ASKS).map(str::to_owned),
        hostname: settings.get("hostname").unwrap_or_default().to_owned(),
        directory: settings
            .get("plc")
            .unwrap_or(plc_directory::DEFAULT)
            .trim_end_matches('/')
            .to_owned(),
    };
    let path = format!("{CARD}/solar.db");
    let until_open = move || {
        if !closed {
            board::log_for(Who::OnlyMe);
            let close = || close_writes(&path, &Store::open_untidied(path.as_ref())?);
            for turn in 0_u32.. {
                match close() {
                    Ok(()) => break,
                    Err(error) if turn % 60 == 59 => println!("the card says: {error}"),
                    Err(_) => {}
                }
                std::thread::sleep(Duration::from_secs(if turn < 60 { 1 } else { 60 }));
            }
            board::log_for(Who::Everybody);
        }
        solarpds_store::hold_writes(false);
        if stay_closed {
            writes_are("writes stay closed, as the settings say", None);
            return;
        }
        writes_are("writes are closed until the store was looked through", None);
        let mut told = String::new();
        loop {
            let shut = Store::open_existing(path.as_ref())
                .map_err(Shut::by("the store"))
                .and_then(|mut store| open_writes(&mut store, trust_clock));
            let (why, in_short) = match shut {
                Ok(()) => break,
                Err(Shut::Damaged(what)) => {
                    writes_are(
                        &format!("WRITES STAY CLOSED: SQLite finds the store damaged: {what}"),
                        Some("no writes: the store is damaged"),
                    );
                    return;
                }
                Err(Shut::Failed(why)) => {
                    let in_short = format!("no writes: {why}");
                    (format!(" for now: {why}"), in_short)
                }
                Err(Shut::Early(newest)) => (
                    format!(
                        " until {}, the newest time in the store, which the clock is behind. If it \
                         is right, `trust_clock = yes` in the settings opens them",
                        solarpds_repo::datetime(newest),
                    ),
                    "no writes: the clock is behind".to_owned(),
                ),
            };
            if why != told {
                writes_are(&format!("WRITES STAY CLOSED{why}"), Some(&in_short));
                println!("it is {}", solarpds_repo::datetime(now()));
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
        new.see_to(&path);
    };
    std::thread::Builder::new()
        .stack_size(limits().stack)
        .spawn(until_open)
        .map(|_| ())
        .map_err(said("a thread to open writes"))
}

/// The account that the settings ask for with `new_account`, if they do: see `first.rs`.
struct NewAccount {
    again: Option<Duration>,
    time_server: Option<String>,
    handle: Option<String>,
    hostname: String,
    directory: String,
}

impl NewAccount {
    /// Has the account made or what is left of that finished, if there is anything to do. Then, as at
    /// every start, whoever looks is told if keys are on the card that need not be there.
    fn see_to(&self, path: &str) {
        let done = if self.handle.is_some() || first::is_under_way(path) {
            self.make(path)
        } else {
            Done::Nothing(String::new())
        };
        NOBODY_YET.store(false, Ordering::Relaxed);
        let file = first::FILE;
        let why = match done {
            Done::Made { did, handle } => {
                report("with the account made");
                // Nobody can know the password before the card was out, and that ends this start.
                let words = "account made: its password is on the card";
                screen::first(Mood::Posted, "", words);
                return self.is(format!(
                    "the account is made: {handle}, {did}. Its password and its recovery key are in \
                     {file} on the card, which says what to do with it; "
                ));
            }
            Done::Nothing(why) if why.is_empty() => why,
            Done::Nothing(why) if self.handle.is_some() => {
                format!("`{ASKS}` makes no account: {why}; ")
            }
            Done::Nothing(why) => format!("{why}; "),
        };
        // Only what was said here is taken back.
        if FIRST.lock().is_ok_and(|said| !said.is_empty()) {
            screen::no_first();
        }
        let (words, what) = match first::has_file(CARD) {
            None => return self.is(why),
            Some(true) => (
                "account made: take the keys off the card",
                "the recovery key and the first password of its account",
            ),
            Some(false) => (
                "take the old keys off the card",
                "the keys of an account that is not here",
            ),
        };
        self.is(format!(
            "{why}{file} is on the card, with {what}. Copy it to a computer, and delete it from the \
             card; "
        ));
        screen::first(Mood::Trouble, "", words);
        std::thread::sleep(Duration::from_secs(20));
        screen::no_first();
    }

    /// Does not end before it is done. What stands in its way is said, and it is tried again until it
    /// is out of the way.
    fn make(&self, path: &str) -> Done {
        let store = loop {
            match Store::open_existing(path.as_ref()).and_then(|mut store| {
                store.set_cache_kib(CACHE_KIB)?;
                Ok(store)
            }) {
                Ok(store) => break store,
                Err(error) => {
                    let why = format!("the store: {error}");
                    self.waits(&Wait::new(format!("no account yet: {why}"), why));
                }
            }
            std::thread::sleep(self.again.unwrap_or(Duration::from_secs(60)));
        };
        let first = First {
            card: CARD,
            store: &store,
            handle: self.handle.as_deref().unwrap_or_default(),
            hostname: &self.hostname,
            directory: &self.directory,
            outside: &TheInternet(self, Cell::new(false)),
            unknown: Cell::new(0),
        };
        loop {
            // Keys are drawn in this, and there is not always something on its way just before.
            board::wifi_awake(For::Keys, true);
            let done = match self.handle {
                Some(_) => first.turn(),
                None => first.rest(),
            };
            board::wifi_awake(For::Keys, false);
            let wait = match done {
                Ok(done) => return done,
                Err(wait) => wait,
            };
            self.waits(&wait);
            pause(self.again.unwrap_or(wait.again));
            // By itself the chip asks for the time once an hour.
            if let Some(server) = &self.time_server
                && solarpds_fetch::clock::ahead().is_some()
                && let Err(error) = board::ask_time(server, Duration::from_secs(30))
            {
                println!("{error}");
            }
        }
    }

    /// Says why it is not done yet, once for each reason.
    fn waits(&self, wait: &Wait) {
        screen::trouble(match screen::way_is() {
            // That comes first, as nothing leads here without it.
            Way::Shut { why, lasts: true } => why,
            _ => &wait.short,
        });
        let how = match wait.is_made {
            true => "the account is made, but that is not finished",
            false => "there is no account yet",
        };
        self.is(format!("{how}: {}; ", wait.why));
    }

    fn is(&self, what: String) {
        if let Ok(mut said) = FIRST.lock()
            && *said != what
        {
            if !what.is_empty() {
                println!("{}", what.trim_end_matches("; "));
            }
            *said = what;
        }
    }
}

/// Waits for so long, or only until there is a tunnel if that was missing.
fn pause(time: Duration) {
    let (begun, was_shut) = (Instant::now(), screen::way_is() != Way::Open);
    while begun.elapsed() < time && !(was_shut && screen::way_is() == Way::Open) {
        std::thread::sleep(Duration::from_secs(1).min(time));
    }
}

/// The world as the board sees it, and whether the account's names were looked at before.
struct TheInternet<'a>(&'a NewAccount, Cell<bool>);

impl Outside for TheInternet<'_> {
    /// Each start of a server has another series of numbers that it gives to apps, one for each
    /// minute, and tells the newest to whoever asks as an app does. So the server behind the
    /// public name is this one if it says the same as the one in here.
    fn leads_here(&self) -> Result<(), String> {
        // The board has just begun to dial, or dials again. If that lasts it says so itself.
        while let Way::Shut { why, lasts } = screen::way_is() {
            if lasts {
                return Err(format!("there is no tunnel: {why}"));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let hostname = &self.0.hostname;
        let public = format!("https://{hostname}");
        let number = |base: &str| {
            let limits = solarpds_fetch::Limits {
                deadline: Some(Instant::now() + Duration::from_secs(20)),
                max_answer: 64 * 1024,
                ..Default::default()
            };
            let url = format!("{base}/xrpc/_health");
            solarpds_fetch::request("GET", &url, &[("dpop", "?")], &[], &limits)
                .map_err(|error| format!("{base} cannot be asked: {error}"))
                .map(|answer| {
                    (
                        answer.header("dpop-nonce").map(str::to_owned),
                        answer.status,
                    )
                })
        };
        let inside = || Ok::<_, String>(number("http://127.0.0.1")?.0);
        let before = inside()?;
        let (there, status) = number(&public).map_err(|why| {
            format!(
                "{why}. If {public} opens on a phone that is not in this Wi-Fi, the router does not \
                 let the board reach its own public address, and docs/esp32-c5.md names the ways \
                 round that"
            )
        })?;
        // The minute may have gone by meanwhile.
        if there.is_some() && (there == before || there == inside()?) {
            return Ok(());
        }
        Err(match (there, status) {
            (Some(_), _) => format!("{public} leads to another server of this kind"),
            (None, 200) => format!(
                "{public} answers, but not as this board does. It leads to something else, or what \
                 stands in front of the board takes away headers that apps need"
            ),
            (None, 500..) => format!(
                "what stands in front of the board at {public} answers {status}. It may not reach \
                 the board: what it passes on has to go to the board's address, which the board says \
                 each minute"
            ),
            (None, _) => {
                format!("{public} leads to something else than this board, which answers {status}")
            }
        })
    }

    fn names(&self) -> &dyn Names {
        &Internet
    }

    fn find(&self, did: &str) -> Result<Option<State>, String> {
        plc_directory::find(&self.0.directory, did)
    }

    fn submit(&self, did: &str, operation: &Value) -> Result<(), SubmitError> {
        let until = Instant::now() + Duration::from_secs(60);
        plc_directory::submit_by(&self.0.directory, did, operation, Some(until))
    }

    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }

    fn now(&self) -> u64 {
        now()
    }

    fn ahead(&self) -> Option<String> {
        solarpds_fetch::clock::ahead()
    }

    fn at(&self, step: Step, handle: &str) {
        let words = match step {
            // What was in the way last time stays on the screen until it is known to be gone.
            Step::Names if self.1.replace(true) => return,
            Step::Names => "checking names",
            Step::Keys => "making keys",
            Step::Publishing => "publishing",
            Step::Kept => return NOBODY_YET.store(false, Ordering::Relaxed),
            Step::Written | Step::Begun | Step::Set | Step::Noted => return,
        };
        println!("the new account: {words}");
        screen::first(Mood::Waking, handle, words);
    }

    fn say(&self, line: &str) {
        println!("{line}");
    }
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
    if let Ok(all) = everybody(store) {
        look_at_identities(store, all);
    }
    // Room for whoever has to end something when the card is full. It is there after the
    // first start.
    if let Err(error) = store.keep_spare() {
        println!("no room can be kept free for a full card: {error}");
    }
    store
        .set_power(PowerState::Awake, None, now())
        .map_err(Shut::by("opening writes"))?;
    writes_are(
        &format!("writes are open: the store was looked through in {took:.1} s"),
        None,
    );
    if let Err(error) = store.renew_unused_uploads(now()) {
        println!("pictures that were uploaded for no post yet may be deleted early: {error}");
    }
    // An operation that was on its way when the power went can be settled only now, and until
    // then its account takes no writes.
    if let Ok(under_way) = store.operations() {
        look_at_identities(store, under_way.into_iter().map(|(did, _)| did).collect());
    }
    Ok(())
}

/// What SQLite finds wrong with the store.
fn damage(store: &Store) -> Result<Option<String>, Shut> {
    // It lists pages that it could not read with what is wrong in others. If the card did not
    // answer for a while, that says nothing of the store.
    let unread = |found: &String| {
        ["unable to get the page", "failed to get page"]
            .iter()
            .any(|said| found.contains(said))
    };
    match store.quick_check() {
        Ok(Some(found)) if unread(&found) => Err(Shut::Failed(
            "the card did not give all of the store".into(),
        )),
        Ok(found) => Ok(found),
        // It can be too damaged for the check to get to its end.
        Err(Error::Sqlite(error))
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseCorrupt) =>
        {
            Ok(Some(error.to_string()))
        }
        Err(error) => Err(Shut::by("SQLite's check")(error)),
    }
}

/// Asks the directory about these accounts, for ten seconds at most, as `solarpds wake` does.
/// Before anybody can write that is for all: if the store is a copy that was put back, one may
/// have moved away since, and what is written to that one here would be lost. The server itself
/// looks as well, for longer.
fn look_at_identities(store: &Store, all: Vec<String>) {
    let Ok(Some(served)) = store.served() else {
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
/// ten seconds, and how much is open each time that is more than ever before. This wakes the chip
/// four times a second.
fn watch() -> Result<(), String> {
    let look = || {
        let mut before = (u32::MAX, u32::MAX);
        let mut most = (0, 0, 0);
        for turn in 0_u32.. {
            let (on_chip, outside) = board::heap();
            let now = (on_chip.lowest, outside.lowest);
            if now.0 < before.0 || now.1 < before.1 {
                report("at a new low");
                before = now;
            } else if turn % 40 == 0 {
                report("now");
            }
            let open = board::open();
            let now = (most.0.max(open.0), most.1.max(open.1), most.2.max(open.2));
            if now != most {
                most = now;
                let (files, sockets, connections) = most;
                println!(
                    "open: {files} files, {sockets} sockets, {connections} connections at most"
                );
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
