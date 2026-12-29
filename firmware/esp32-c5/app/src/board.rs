//! What Rust asks of the C parts of the firmware (`main/solarpds.h`): keep the two alike.
//! All the `unsafe` in the firmware is in this file.

use std::ffi::{CString, c_char, c_int};
use std::net::Ipv4Addr;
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

/// ESP-IDF's `ESP_ERR_TIMEOUT`.
const TIMEOUT: c_int = 0x107;

unsafe extern "C" {
    fn solarpds_card_use(out: *mut CardUse);
    fn solarpds_card_cut_after(sectors: u32, left: c_int);
    fn solarpds_card_fail(one_in: u32, times: u32);
    fn solarpds_card_refuse(seconds: u32);
    fn solarpds_card_unread(sector: u32);
    fn solarpds_mend(database: *const c_char) -> bool;
    fn solarpds_restart();
    fn solarpds_save_power(sleep: bool) -> c_int;
    fn solarpds_wifi_join(
        ssid: *const c_char,
        password: *const c_char,
        wait_ms: u32,
        ip: *mut [u8; 4],
    ) -> c_int;
    fn solarpds_heap(on_chip: *mut Heap, outside: *mut Heap);
    fn solarpds_stack_left() -> u32;
    fn solarpds_set_clock(unix_seconds: i64) -> c_int;
    fn solarpds_ask_time(server: *const c_char, wait_ms: u32) -> c_int;
    fn solarpds_files_log_for(who: c_int);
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

/// Starts the chip again, after ten seconds.
pub fn restart() {
    // SAFETY: it takes nothing. The card was written to last by whoever failed.
    unsafe { solarpds_restart() }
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

/// Joins a Wi-Fi network and waits for an address.
pub fn join_wifi(ssid: &str, password: &str, wait: Duration) -> Result<Ipv4Addr, String> {
    let ssid = CString::new(ssid).map_err(|_| "a zero in the network's name")?;
    let password = CString::new(password).map_err(|_| "a zero in the network's password")?;
    let wait = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
    let mut ip = [0; 4];
    // SAFETY: both strings end in a zero and outlive the call; `ip` is four bytes.
    match unsafe { solarpds_wifi_join(ssid.as_ptr(), password.as_ptr(), wait, &mut ip) } {
        0 => Ok(Ipv4Addr::from(ip)),
        error => Err(format!("no Wi-Fi: ESP-IDF's error {error:#x}")),
    }
}

/// Sets the time of day.
pub fn set_clock(unix_seconds: i64) -> Result<(), String> {
    // SAFETY: it takes a number and keeps nothing.
    match unsafe { solarpds_set_clock(unix_seconds) } {
        0 => Ok(()),
        _ => Err("the clock cannot be set to that".into()),
    }
}

/// Sets the clock by what this NTP server says, and has that done again every hour. `false`
/// if it has not answered yet, and then it is asked again all the same.
pub fn ask_time(server: &str, wait: Duration) -> Result<bool, String> {
    let server = CString::new(server).map_err(|_| "a zero in the time server's name")?;
    let wait = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: the name ends in a zero, outlives the call and is copied in it.
    match unsafe { solarpds_ask_time(server.as_ptr(), wait) } {
        0 => Ok(true),
        TIMEOUT => Ok(false),
        error => Err(format!("asking for the time: ESP-IDF's error {error:#x}")),
    }
}

/// Where C starts Rust, in a thread of its own.
#[unsafe(no_mangle)]
extern "C" fn solarpds_main() {
    crate::main();
}
