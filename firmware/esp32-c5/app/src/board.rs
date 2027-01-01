//! What Rust asks of the C parts of the firmware (`main/solarpds.h`): keep the two alike.
//! All the `unsafe` in the firmware is in this file, and in `poll.rs`, which a computer runs as well.

use std::ffi::{CStr, CString, c_char, c_int};
use std::net::Ipv4Addr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// Free heap, in bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Heap {
    /// Now.
    pub free: u32,
    /// At its lowest since the start. Each region's own lowest, added up, so it can be
    /// less than was ever true at one moment, and never more.
    pub lowest: u32,
    /// The largest piece of what is free now.
    pub largest: u32,
}

/// What has gone to and from the card since the start.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CardUse {
    /// Times the card was asked for something.
    pub reads: u32,
    /// Sectors read, of 512 bytes.
    pub sectors_read: u32,
    /// Times it was given something.
    pub writes: u32,
    /// Sectors written.
    pub sectors_written: u32,
    /// How large it is.
    pub megabytes: u32,
    /// How fast its clock is.
    pub khz: u32,
}

/// An access point that was seen.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AccessPoint {
    name: [[u8; 11]; 3], // 33 bytes, for which there is no `Default`
    /// Its address.
    pub bssid: [u8; 6],
    /// Its channel, or 0 for none.
    pub channel: u8,
    /// How strong it is, in dBm.
    pub signal: i8,
    /// Whether the board could join it, with a password.
    pub fits: bool,
}

impl AccessPoint {
    /// The name of its network. None if that is hidden.
    pub fn name(&self) -> &[u8] {
        let name = self.name.as_flattened();
        name.split(|byte| *byte == 0).next().unwrap_or_default()
    }
}

/// ESP-IDF's `ESP_ERR_TIMEOUT`.
const TIMEOUT: c_int = 0x107;
/// ESP-IDF's `ESP_ERR_NOT_SUPPORTED`.
const NOT_SUPPORTED: c_int = 0x106;

/// News for whoever is in [`wait`], one bit for each kind: the button was pressed.
pub const BUTTON: u32 = 1;
/// The program has something to say.
pub const SAID: u32 = 2;
/// Something may have been written to the store.
pub const STORE: u32 = 4;

/// Why the chip started, as `enum solarpds_start` of the C side has it, in the same order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// The power came, or there is nothing known of it.
    Power,
    /// [`restart`] was called.
    Anew,
    /// Somebody wants the setup.
    Setup,
    /// That was shut and not done, and is not to open by itself again.
    SetupShut,
    /// [`restart`] was called after that, and the same holds.
    AnewAndShut,
    /// It was done.
    AfterSetup,
}

unsafe extern "C" {
    fn solarpds_card_use(out: *mut CardUse);
    fn solarpds_card_cut_after(sectors: u32, left: c_int);
    fn solarpds_card_fail(one_in: u32, times: u32);
    fn solarpds_card_refuse(seconds: u32);
    fn solarpds_card_unread(sector: u32);
    fn solarpds_mend(database: *const c_char) -> bool;
    fn solarpds_restart();
    fn solarpds_restart_for(what: c_int);
    fn solarpds_started_for() -> c_int;
    fn solarpds_save_power(sleep: bool) -> c_int;
    fn solarpds_wifi_start() -> c_int;
    fn solarpds_wifi_look(out: *mut AccessPoint, most: c_int) -> c_int;
    fn solarpds_wifi_join(
        ssid: *const c_char,
        password: *const c_char,
        at: *mut AccessPoint,
        wait_ms: u32,
    ) -> c_int;
    fn solarpds_wifi_wait(wait_ms: u32) -> c_int;
    fn solarpds_wifi_no_use();
    fn solarpds_wifi_leave();
    fn solarpds_wifi_address(ip: *mut [u8; 4]) -> bool;
    fn solarpds_wifi_awake(yes: bool);
    fn solarpds_time_said(unix_seconds: i64) -> bool;
    fn solarpds_open(files: *mut u32, sockets: *mut u32, connections: *mut u32);
    fn solarpds_wifi_open(
        ssid: *const c_char,
        password: *const c_char,
        ip: *const [u8; 4],
    ) -> c_int;
    fn solarpds_wifi_has_guest() -> bool;
    fn solarpds_heap(on_chip: *mut Heap, outside: *mut Heap);
    fn solarpds_stack_left() -> u32;
    fn solarpds_set_clock(unix_seconds: i64) -> c_int;
    fn solarpds_ask_time(server: *const c_char, wait_ms: u32) -> c_int;
    fn solarpds_files_log_for(who: c_int);
    fn solarpds_face_start(screen: bool, round: bool) -> c_int;
    fn solarpds_screen_show(picture: *const u8) -> c_int;
    fn solarpds_screen_dark();
    fn solarpds_led(on: bool);
    fn solarpds_wait(ms: u32) -> u32;
    fn solarpds_news(of: u32);
    fn solarpds_button_is_down() -> bool;
}

/// The free heap on the chip, and in the RAM outside it.
pub fn heap() -> (Heap, Heap) {
    let (mut on_chip, mut outside) = (Heap::default(), Heap::default());
    // SAFETY: both are places for what it writes, laid out as it expects.
    unsafe { solarpds_heap(&mut on_chip, &mut outside) };
    (on_chip, outside)
}

/// What has gone to and from the card.
pub fn card_use() -> CardUse {
    let mut used = CardUse::default();
    // SAFETY: as above.
    unsafe { solarpds_card_use(&mut used) };
    used
}

/// For a test: as this many sectors more are written, leaves the last of them as it was, or
/// spoils it as `noise` in the settings says (`yes`: all of it, `torn`: all but its beginning),
/// says `CUT` and lets nobody write again.
pub fn cut_after(sectors: u32, noise: Option<&str>) {
    let left = match noise {
        None => 0,
        Some("torn") => 2,
        Some(_) => 1,
    };
    // SAFETY: it sets two numbers that the card's writes look at.
    unsafe { solarpds_card_cut_after(sectors, left) }
}

/// For a test: has one in so many of the card's commands to read or write fail, and with it
/// this many in a row.
pub fn fail(one_in: u32, times: u32) {
    // SAFETY: it sets two numbers that every command to the card looks at.
    unsafe { solarpds_card_fail(one_in, times) }
}

/// For a test: has the card take no writes for so many seconds.
pub fn refuse(seconds: u32) {
    // SAFETY: it sets a time that every write looks at.
    unsafe { solarpds_card_refuse(seconds) }
}

/// For a test: has the card give an error for this sector until it is written again.
pub fn unread(sector: u32) {
    // SAFETY: it sets a number that every command to the card looks at.
    unsafe { solarpds_card_unread(sector) }
}

/// Writes anew the sector of a store or its log that a cut has left unreadable, if nothing can
/// be lost by that. Returns whether it did. Nobody may have the store open.
pub fn mend(database: &str) -> bool {
    let Ok(database) = CString::new(database) else {
        return false;
    };
    // SAFETY: the name ends in a zero and is there until the call is over.
    unsafe { solarpds_mend(database.as_ptr()) }
}

/// Who may write to the log of a store.
#[derive(Clone, Copy)]
pub enum Who {
    Everybody = 0,
    /// The thread that says so.
    OnlyMe = 1,
    Nobody = 2,
}

/// Has the card refuse everybody else who would write to the log of a store from now on.
pub fn log_for(who: Who) {
    // SAFETY: it takes a number, one of those that the C side has names for.
    unsafe { solarpds_files_log_for(who as c_int) }
}

/// Starts the chip again since something is wrong, after some seconds and not while the button is
/// down.
pub fn restart() {
    // SAFETY: it takes nothing. What is being written to the card is finished first.
    unsafe { solarpds_restart() }
}

/// Starts the chip again at once, for this, or as soon as the button is up.
pub fn restart_for(what: Start) {
    // SAFETY: it takes one of the numbers that the C side has names for, in the same order.
    unsafe { solarpds_restart_for(what as c_int) }
}

/// Why the chip started this time.
pub fn started_for() -> Start {
    // SAFETY: it takes nothing, and returns one of those numbers.
    match unsafe { solarpds_started_for() } {
        1 => Start::Anew,
        2 => Start::Setup,
        3 => Start::SetupShut,
        4 => Start::AnewAndShut,
        5 => Start::AfterSetup,
        _ => Start::Power,
    }
}

/// Gets ready for [`wait`], and if `screen` starts the display. If `round`, what it is given is
/// shown the other way up. `false` if the board has none.
/// This is for one thread, the one that then waits and shows.
pub fn face_start(screen: bool, round: bool) -> Result<bool, String> {
    // SAFETY: it takes two `bool`s. The card has been started, as it asks for: Rust was only
    // started after that, or after it had failed and nobody asks the card for anything.
    match unsafe { solarpds_face_start(screen, round) } {
        0 => Ok(true),
        NOT_SUPPORTED => Ok(false),
        error => Err(format!("starting it: ESP-IDF's error {error:#x}")),
    }
}

/// How many bytes the display takes for a picture.
const PICTURE: usize = 160 * 80 * 2;

/// Has the display show this, which is a whole picture, and lights it.
pub fn screen_show(picture: &[u8]) -> Result<(), String> {
    let Ok(picture) = <&[u8; PICTURE]>::try_from(picture) else {
        return Err(format!("a picture of {} bytes", picture.len()));
    };
    // SAFETY: it reads as many bytes as these are, and keeps nothing.
    match unsafe { solarpds_screen_show(picture.as_ptr()) } {
        0 => Ok(()),
        error => Err(format!("ESP-IDF's error {error:#x}")),
    }
}

/// Puts the display out, and to sleep.
pub fn screen_dark() {
    // SAFETY: it takes nothing.
    unsafe { solarpds_screen_dark() }
}

/// Lights the coloured LED, or puts it out.
pub fn led(on: bool) {
    // SAFETY: it takes a `bool`, and moves two pins that nobody else has.
    unsafe { solarpds_led(on) }
}

/// Waits for news, for this long at most if that is given, and returns what kinds there were
/// since the last time. It can return early with none. Not before [`face_start`].
pub fn wait(most: Option<Duration>) -> u32 {
    let ms = most.map_or(u32::MAX, |most| {
        u32::try_from(most.as_millis()).map_or(u32::MAX - 1, |ms| ms.min(u32::MAX - 1))
    });
    // SAFETY: it takes a number. What it waits on was made by `face_start`.
    unsafe { solarpds_wait(ms) }
}

/// Says that there is news of this kind.
pub fn news(of: u32) {
    // SAFETY: it sets a bit, and wakes who waits if somebody can.
    unsafe { solarpds_news(of) }
}

/// Whether the button is down now.
pub fn button_is_down() -> bool {
    // SAFETY: it takes nothing and looks at a pin.
    unsafe { solarpds_button_is_down() }
}

/// Has the chip run slower from now on while it has nothing to do, and sleep too if `sleep`.
pub fn save_power(sleep: bool) -> Result<(), String> {
    // SAFETY: it takes a `bool` and keeps nothing.
    match unsafe { solarpds_save_power(sleep) } {
        0 => Ok(()),
        error => Err(format!("saving power: ESP-IDF's error {error:#x}")),
    }
}

/// How many bytes of this thread's stack have never been used.
pub fn stack_left() -> u32 {
    // SAFETY: it takes nothing and looks only at the thread it is called in.
    unsafe { solarpds_stack_left() }
}

/// Starts the radio. The other calls that are about it come after this one.
pub fn wifi_start() -> Result<(), String> {
    // SAFETY: it takes nothing.
    match unsafe { solarpds_wifi_start() } {
        0 => Ok(()),
        error => Err(format!("starting Wi-Fi: ESP-IDF's error {error:#x}")),
    }
}

/// How many access points are looked at, the strongest.
const SEEN: usize = 64;

/// Looks at what networks there are.
pub fn wifi_look() -> Vec<AccessPoint> {
    let mut seen = vec![AccessPoint::default(); SEEN];
    // SAFETY: there is room for as many as it is told.
    let count = unsafe { solarpds_wifi_look(seen.as_mut_ptr(), SEEN as c_int) };
    seen.truncate(usize::try_from(count).unwrap_or_default());
    if seen.len() == SEEN {
        println!(
            "wifi: there are so many access points that only the strongest {SEEN} are looked at"
        );
    }
    seen
}

/// Tries once to join a network, and waits for an address. If `at` has a channel, at that access
/// point, and else at the strongest: then it says which that is. The error is ESP-IDF's.
pub fn wifi_join(
    ssid: &str,
    password: &str,
    at: &mut AccessPoint,
    wait: Duration,
) -> Result<(), i32> {
    /// ESP-IDF's `ESP_ERR_INVALID_ARG`.
    const INVALID: i32 = 0x102;
    let ssid = CString::new(ssid).map_err(|_| INVALID)?;
    let password = CString::new(password).map_err(|_| INVALID)?;
    let wait = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: both strings end in a zero and outlive the call, and `at` is laid out as it expects.
    match unsafe { solarpds_wifi_join(ssid.as_ptr(), password.as_ptr(), at, wait) } {
        0 => Ok(()),
        error => Err(error),
    }
}

/// What [`wifi_wait`] has seen.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wifi {
    /// The network is lost.
    Lost,
    /// [`wifi_no_use`] was called.
    NoUse,
    /// The time is over, or the board has another address.
    Else,
}

/// Waits until the network is lost or said to be of no use, for this long at most if that is given.
pub fn wifi_wait(most: Option<Duration>) -> Wifi {
    let ms = most.map_or(u32::MAX, |most| {
        u32::try_from(most.as_millis()).map_or(u32::MAX - 1, |ms| ms.min(u32::MAX - 1))
    });
    // SAFETY: it takes a number.
    match unsafe { solarpds_wifi_wait(ms) } {
        1 => Wifi::Lost,
        2 => Wifi::NoUse,
        _ => Wifi::Else,
    }
}

/// Says that the network that the board is in is of no use. It has to have been in one.
pub fn wifi_no_use() {
    // SAFETY: it takes nothing.
    unsafe { solarpds_wifi_no_use() }
}

/// Leaves the network.
pub fn wifi_leave() {
    // SAFETY: it takes nothing.
    unsafe { solarpds_wifi_leave() }
}

/// Who can need the radio to stay awake.
#[derive(Clone, Copy)]
pub enum For {
    Keys = 1,
    Tunnel = 2,
}

/// Has the radio stay awake between two packets for as long as anybody needs that. Otherwise it
/// sleeps as it does by itself.
pub fn wifi_awake(whom: For, yes: bool) {
    static WANTED: Mutex<u8> = Mutex::new(0);
    // It is held until the radio was told, so that the last who says something is the last heard.
    let mut wanted = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
    let before = *wanted != 0;
    if yes {
        *wanted |= whom as u8;
    } else {
        *wanted &= !(whom as u8);
    }
    let now = *wanted != 0;
    if now != before {
        // SAFETY: it takes a `bool` and keeps nothing. The radio was started before this is called.
        unsafe { solarpds_wifi_awake(now) }
    }
}

/// Sets the clock by what somebody says who is no time server, as long as none has answered.
/// Returns whether it was set.
pub fn time_said(unix_seconds: u64) -> bool {
    // SAFETY: it takes a number and keeps nothing.
    i64::try_from(unix_seconds).is_ok_and(|now| unsafe { solarpds_time_said(now) })
}

/// How many files are open, how many sockets, and how many connections the network's side has, with
/// those that are over and keep their place for a while.
pub fn open() -> (u32, u32, u32) {
    let (mut files, mut sockets, mut connections) = (0, 0, 0);
    // SAFETY: these are places for the three numbers that it writes.
    unsafe { solarpds_open(&mut files, &mut sockets, &mut connections) };
    (files, sockets, connections)
}

/// The address that the board has in the network that it is in.
pub fn address() -> Option<Ipv4Addr> {
    let mut ip = [0; 4];
    // SAFETY: it writes the four bytes that there are.
    unsafe { solarpds_wifi_address(&mut ip) }.then(|| Ipv4Addr::from(ip))
}

/// Opens a network of the board's own, in which it has this address, until the chip starts again. The
/// radio has to have been started, and the board be in no network.
pub fn wifi_open(ssid: &str, password: &str, address: Ipv4Addr) -> Result<(), String> {
    let zero = |_| "a zero in the network's name or password";
    let ssid = CString::new(ssid).map_err(zero)?;
    let password = CString::new(password).map_err(zero)?;
    let ip = address.octets();
    // SAFETY: both strings end in a zero, and they and the address outlive the call.
    match unsafe { solarpds_wifi_open(ssid.as_ptr(), password.as_ptr(), &raw const ip) } {
        0 => Ok(()),
        error => Err(format!("opening a network: ESP-IDF's error {error:#x}")),
    }
}

/// Whether somebody is in the board's own network who knew its password.
pub fn wifi_has_guest() -> bool {
    // SAFETY: it takes nothing.
    unsafe { solarpds_wifi_has_guest() }
}

/// Sets the time of day.
pub fn set_clock(unix_seconds: i64) -> Result<(), String> {
    // SAFETY: it takes a number and keeps nothing.
    match unsafe { solarpds_set_clock(unix_seconds) } {
        0 => Ok(()),
        _ => Err("the clock cannot be set to that".into()),
    }
}

/// What came of asking a time server.
#[derive(PartialEq, Eq)]
pub enum Time {
    Known,
    /// It has answered, and does not know it.
    Unknown,
    /// It has not answered yet.
    Silent,
}

/// Sets the clock by what this NTP server says, and has that done again every hour. If that does
/// not come of it now, it is asked again all the same.
pub fn ask_time(server: &str, wait: Duration) -> Result<Time, String> {
    let server = CString::new(server).map_err(|_| "a zero in the time server's name")?;
    let wait = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: the name ends in a zero, outlives the call and is copied in it.
    match unsafe { solarpds_ask_time(server.as_ptr(), wait) } {
        0 => Ok(Time::Known),
        // `ESP_ERR_INVALID_RESPONSE`
        0x108 => Ok(Time::Unknown),
        TIMEOUT => Ok(Time::Silent),
        error => Err(format!("asking for the time: ESP-IDF's error {error:#x}")),
    }
}

/// Where C starts Rust, in a thread of its own. If the card cannot be used, `wrong` says so.
#[unsafe(no_mangle)]
extern "C" fn solarpds_main(wrong: *const c_char) {
    // SAFETY: it is null or a text of the C side that ends in a zero and stays.
    let wrong = (!wrong.is_null()).then(|| unsafe { CStr::from_ptr(wrong) });
    crate::main(wrong.map(CStr::to_string_lossy).as_deref());
}
