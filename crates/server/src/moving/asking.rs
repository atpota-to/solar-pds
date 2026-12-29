//! What a method of a door goes on with an identity by: [`Settling`], as the server that
//! runs does it, and what a tool is told if that stops.

use crate::identity::{Halt, Place, Present, Settling, read_by};
use crate::oauth::{Memory, hold, unix_micros};
use crate::respond::{App, Failure, invalid, log};
use crate::space::Office;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// For how long the directory is asked for one request, all in all. A tool that waits for
/// its answer gives up some time, and what is on its way by then goes on when it asks again.
const MOST: Duration = Duration::from_secs(20);

/// In how many seconds to come back when the directory did not answer.
const SOON: u64 = 30;

/// Has `act` go on with an identity, by the directory that this server asks. The store is not
/// to be held meanwhile.
///
/// What the directory said less than a minute ago is good enough, but for a tool that may
/// have sent something to it by itself: [`Settling::ask_anew`] is for that.
pub(super) fn settling<T>(office: Office<'_>, act: impl FnOnce(&Settling<'_>) -> T) -> T {
    settling_in(office.mutex(), office.memory, act)
}

/// The same for whoever has the server and its memory.
pub(crate) fn settling_in<T>(
    app: &Mutex<App>,
    memory: &Memory,
    act: impl FnOnce(&Settling<'_>) -> T,
) -> T {
    let doors = hold(app).doors.clone();
    let until = Instant::now() + MOST;
    act(&Settling {
        place: Place::Server(app),
        directory: memory.directory.base(),
        read: &|url| read_by(&*memory.outside, url, until),
        now: &unix_micros,
        say: &|line| log(format_args!("{line}")),
        pause: &std::thread::sleep,
        until: Some(until),
        answers: Some(&doors.asked),
    })
}

/// What a DID says, for whoever only wants to know.
pub(super) fn seen(office: Office<'_>, did: &str) -> Result<Box<Present>, Halt> {
    settling(office, |s| s.seen(did))
}

/// What a tool is told when an identity could not be gone on with.
pub(super) fn halted(why: Halt) -> Failure {
    match why {
        Halt::Unread(why) => Failure::new(503, "ServiceUnavailable", why).after(SOON),
        Halt::Unfit(why) => invalid(why),
        Halt::Store(why) => why.into(),
    }
}
