//! The setup: for a while the board has a network of its own, with one page on which a phone says
//! which networks the board is to join. What is on the page, and what its buttons do, is in
//! `setup.rs`; here is what carries it out.
//!
//! It is a start of the chip by itself. The store is not opened, and no server runs: who is in this
//! network gets the page and nothing else. It opens if somebody holds the button, or if the card
//! names no network that could be joined. That one is not there is no reason, or whoever can disturb
//! the radio could have it opened. The password is another one each time, and is only on the screen.

use crate::board::{self, Start};
use crate::face::{self, Look, Mood, Picture};
use crate::settings::Settings;
use crate::setup::{self, Answer, Setup};
use crate::{code, report, rewrite, which};
use solarpds_http::{Body, Head, Length};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// What the board's network is called. With a longer name the code for it would be too large.
const NAME: &str = "Solar";

/// For how long it is open after the page was last used, and how many times as long in all.
const OPEN: Duration = Duration::from_secs(600);
const IN_ALL: u32 = 6;

/// For how long the first code has each of the two things below it.
const TURN: u64 = 5;

/// How long a phone has to send the next piece of a request, and all of it.
const PIECE: Duration = Duration::from_secs(5);
const WHOLE: Duration = Duration::from_secs(10);

/// How long the head of a request can be, and what follows it. The page sends half of that.
const HEAD: usize = 8 * 1024;
const BODY: usize = 2 * 1024;

/// How many connections there can be at once. Phones open some that they do not use.
const MOST: u32 = 8;

/// Whether it is to open at this start. `is_missing` is whether there is no file with settings.
pub fn is_wanted(settings: &Result<Settings, String>, is_missing: bool) -> bool {
    match (board::started_for(), settings) {
        (Start::Setup, _) => true,
        // It was open, and nobody did anything.
        (Start::SetupShut | Start::AnewAndShut, _) => false,
        (_, Ok(settings)) => {
            settings.get("job").is_none_or(|job| job == "serve")
                && which::known(|name| settings.get(name)).0.is_empty()
        }
        (_, Err(_)) => is_missing,
    }
}

/// Opens it, and starts the chip again once it is over. It only comes back if there is no screen: it
/// does not open then, since nobody could be told the password.
pub fn open(path: &str, settings: Option<&Settings>) {
    let get = |name| settings.and_then(|settings| settings.get(name));
    let stays_shut = |why: &str| {
        println!("SETUP: {why}, so it stays shut. The networks go into solarpds.txt on a computer");
    };
    if get("screen") == Some("off") {
        return stays_shut("the screen is off");
    }
    match board::face_start(true, get("turned") == Some("yes")) {
        Ok(true) => {}
        Ok(false) => return stays_shut("this board has no screen"),
        Err(error) => return stays_shut(&format!("the screen does not work: {error}")),
    }
    let next = match run(path, settings) {
        Ok(next) => next,
        Err(error) => {
            println!("SETUP: {error}");
            show(&sun(Mood::Trouble, &format!("no setup: {error}")));
            std::thread::sleep(Duration::from_secs(20));
            Start::SetupShut
        }
    };
    show(&sun(Mood::Waking, "starting again"));
    board::restart_for(next);
}

fn sun(mood: Mood, words: &str) -> Picture {
    face::draw(&Look {
        mood,
        name: String::new(),
        words: words.to_owned(),
        battery: None,
    })
}

fn show(picture: &Picture) {
    if let Err(error) = board::screen_show(picture.bytes()) {
        println!("SETUP: the screen: {error}");
    }
}

/// Runs it, and says for what the chip is to start then.
fn run(path: &str, settings: Option<&Settings>) -> Result<Start, String> {
    let number = |name| settings.map_or(Ok(None), |settings| settings.number(name));
    // These four are for a test: a password and an address that it knows, how many seconds it is
    // open, and after how many sectors that it writes the card stops.
    let given = settings.and_then(|settings| settings.get("setup_password"));
    let given_address = settings.and_then(|settings| settings.get("setup_address"));
    let open = number("setup_for")?.map_or(OPEN, |seconds| Duration::from_secs(seconds.into()));
    let cut = number("cut_from_setup")?;

    show(&sun(Mood::Waking, "looking for networks"));
    board::wifi_start()?;
    let seen = board::wifi_look();
    let seen = seen.iter().filter(|one| one.fits);
    // Not sooner: only once the radio runs is what the chip gives for random known to be that.
    let password = match given {
        Some(password) => password.to_owned(),
        None => setup::password(random()?),
    };
    let address = match given_address {
        Some(address) => address.parse().map_err(|_| "`setup_address` is none")?,
        None => setup::address(random()?),
    };
    let token = random::<16>()?
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let text = match std::fs::read(path) {
        Ok(text) => String::from_utf8(text)
            .map(Some)
            .map_err(|_| "it is not written in UTF-8".to_owned()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    };
    let state = Setup::new(text, seen.map(|one| one.name().to_vec()), address, token);
    let state = Arc::new(Mutex::new(state));

    let at = address.to_string();
    let long = "the password is too long for a code";
    // Those of the first code take turns: where to go if the phone does not by itself, and how to
    // end this.
    let pictures = [
        code::join(NAME, &password, ("then open", &at)).ok_or(long)?,
        code::join(NAME, &password, code::STOPS).ok_or(long)?,
        code::open(&at).ok_or(long)?,
    ];
    board::wifi_open(NAME, &password, address)?;
    let names = UdpSocket::bind("0.0.0.0:53").map_err(|error| format!("port 53: {error}"))?;
    let pages = TcpListener::bind("0.0.0.0:80").map_err(|error| format!("port 80: {error}"))?;
    thread(8, move || answer_names(&names, address))?;
    let (for_pages, path) = (state.clone(), path.to_owned());
    let put = move |text: &str| {
        if let Some(sectors) = cut {
            board::cut_after(sectors, None);
        }
        rewrite::put(&path, text).inspect_err(|error| println!("SETUP: {path}: {error}"))
    };
    thread(8, move || take_all(&pages, &for_pages, Arc::new(put)))?;
    println!(
        "SETUP: open for {} s as {NAME:?} at {address}, with the password that is on the screen",
        open.as_secs()
    );
    report("with the setup open");

    let (begun, mut shown) = (Instant::now(), None);
    let (mut used, mut uses) = (begun, 0);
    loop {
        let (is_done, now) = {
            let state = lock(&state);
            (state.is_done, state.uses)
        };
        if now != uses {
            (used, uses) = (Instant::now(), now);
        }
        if is_done {
            // The phone is to get the answer that says so.
            std::thread::sleep(Duration::from_secs(2));
            report("as the setup ends");
            println!("SETUP: done");
            return Ok(Start::AfterSetup);
        }
        let left = (open.saturating_sub(used.elapsed()))
            .min((open * IN_ALL).saturating_sub(begun.elapsed()));
        if left.is_zero() {
            println!("SETUP: shut, since its time is over");
            show(&sun(Mood::Waking, "the time is over"));
            std::thread::sleep(Duration::from_secs(5));
            return Ok(Start::SetupShut);
        }
        let which = if board::wifi_has_guest() {
            2
        } else {
            usize::from(begun.elapsed().as_secs() / TURN % 2 == 1)
        };
        if shown != Some(which)
            && let Some(picture) = pictures.get(which)
        {
            show(picture);
            shown = Some(which);
        }
        if board::wait(Some(left.min(Duration::from_secs(1)))) & board::BUTTON != 0 {
            println!("SETUP: shut by the button");
            return Ok(Start::SetupShut);
        }
    }
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    solarpds_store::random().map_err(|error| error.to_string())
}

fn lock(state: &Mutex<Setup>) -> std::sync::MutexGuard<'_, Setup> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn thread(kib: usize, act: impl FnOnce() + Send + 'static) -> Result<(), String> {
    std::thread::Builder::new()
        .stack_size(kib * 1024)
        .spawn(act)
        .map(|_| ())
        .map_err(|error| format!("a thread: {error}"))
}

/// Answers whoever asks for the address of a name.
fn answer_names(socket: &UdpSocket, address: Ipv4Addr) {
    let mut question = [0; 512];
    loop {
        match socket.recv_from(&mut question) {
            Ok((long, who)) => {
                let question = question.get(..long).unwrap_or_default();
                if let Some(answer) = setup::named(question, address) {
                    // If it does not arrive the phone asks again.
                    let _ = socket.send_to(&answer, who);
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Writes the file.
type Put = dyn Fn(&str) -> std::io::Result<()> + Send + Sync;

/// Has each connection answered in a thread of its own.
fn take_all(pages: &TcpListener, state: &Arc<Mutex<Setup>>, put: Arc<Put>) {
    let count = Arc::new(AtomicU32::new(0));
    for guest in pages.incoming() {
        let Ok(guest) = guest else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if count.fetch_add(1, Ordering::SeqCst) >= MOST {
            count.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (state, put, mine) = (state.clone(), put.clone(), count.clone());
        let answer = move || {
            // If it breaks off, whoever asked can ask again.
            let _ = answer(guest, &state, &*put);
            mine.fetch_sub(1, Ordering::SeqCst);
        };
        if let Err(error) = thread(32, answer) {
            println!("SETUP: {error}");
            count.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Answers the one request of a connection.
fn answer(mut guest: TcpStream, state: &Mutex<Setup>, put: &Put) -> std::io::Result<()> {
    let until = Instant::now() + WHOLE;
    guest.set_read_timeout(Some(PIECE))?;
    guest.set_write_timeout(Some(PIECE))?;
    let refused = |status| Answer {
        status,
        to: None,
        page: String::new(),
    };
    let (mut got, mut piece) = (Vec::new(), [0; 1024]);
    let (answer, only_head) = loop {
        match solarpds_http::parse(&got, HEAD) {
            Err(error) => break (refused(error.status()), false),
            Ok(None) => {}
            Ok(Some((asked, used))) => {
                let long = match asked.body {
                    Body::None => Some(0),
                    Body::Length(long) => usize::try_from(long).ok().filter(|long| *long <= BODY),
                    Body::Chunked => None,
                };
                let Some(long) = long else {
                    break (refused(413), false);
                };
                if let Some(body) = got.get(used..used + long) {
                    let answer = lock(state).answer(&asked, body, put);
                    break (answer, asked.method == "HEAD");
                }
            }
        }
        let count = guest.read(&mut piece)?;
        if count == 0 || Instant::now() > until {
            return Ok(());
        }
        got.extend(piece.get(..count).unwrap_or_default());
    };
    let mut headers = vec![
        ("content-type", "text/html; charset=utf-8"),
        ("cache-control", "no-store"),
        (
            "content-security-policy",
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; \
             frame-ancestors 'none'; base-uri 'none'",
        ),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ];
    headers.extend(answer.to.as_deref().map(|to| ("location", to)));
    let mut out = Vec::new();
    solarpds_http::write_head(
        &mut out,
        &Head {
            status: answer.status,
            length: Length::Known(answer.page.len() as u64),
            keep_alive: false,
            date: None,
            headers: &headers,
        },
    );
    if !only_head {
        out.extend(answer.page.as_bytes());
    }
    let sent = guest.write_all(&out);
    if lock(state).is_done {
        board::news(board::SAID);
    }
    sent
}
