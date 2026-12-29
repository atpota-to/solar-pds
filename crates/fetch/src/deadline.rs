//! Keeping a request to a time of its own: the connection that waits no
//! longer than is left, and the name lookup that is not waited for past it.

use crate::PACE;
use std::io::{self, IoSlice, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How a name's addresses are found: given the host and the port.
pub(crate) type Lookup = fn(&str, u16) -> io::Result<Vec<SocketAddr>>;

/// The error for running out of time.
pub(crate) fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "it took too long")
}

/// The time left until `deadline`, never nothing: an error once it has
/// come, since the system takes a wait of nothing to mean for ever. Nor less
/// than a millisecond, which is nothing to ESP-IDF.
pub(crate) fn left(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .map(|left| left.max(Duration::from_millis(1)))
        .ok_or_else(timed_out)
}

/// The system says "would block" when a wait set on a socket runs out. To
/// whoever set a deadline that is a request that took too long.
fn late(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::WouldBlock {
        timed_out()
    } else {
        e
    }
}

/// How the answer comes, where it has to come at a least pace.
pub(crate) struct Pace {
    /// When the piece that is coming has to be here.
    due: Instant,
    /// How much of it is here. `None` until the answer has begun.
    here: Option<usize>,
}

impl Pace {
    /// For an answer that has to begin within `io`.
    pub(crate) fn from_now(io: Duration) -> Pace {
        Pace {
            due: Instant::now() + io,
            here: None,
        }
    }

    /// Counts what has come towards the piece it belongs to. The next piece
    /// has its time from when this one is whole, and the first from the first
    /// byte.
    pub(crate) fn came(&mut self, bytes: usize, io: Duration) {
        match self.here.map(|here| here.saturating_add(bytes)) {
            Some(here) if here < PACE => self.here = Some(here),
            _ => {
                *self = Pace {
                    here: Some(0),
                    ..Pace::from_now(io)
                }
            }
        }
    }
}

/// A connection. With a deadline, each read and write is given what is left
/// of the time and no more, so that a server which sends a byte now and
/// then cannot hold the thread past it. With a pace to keep, each read is
/// given what is left for the piece that is coming. Without either it is the
/// connection as it is, with the waits already set on it.
pub(crate) struct Timed {
    /// The connection.
    pub(crate) stream: TcpStream,
    /// The longest any one read or write may wait, if there is a deadline or
    /// a pace.
    pub(crate) io: Duration,
    /// When it must be over.
    pub(crate) deadline: Option<Instant>,
    /// The pace the answer has to come at, once it is due, if there is one.
    pub(crate) pace: Option<Pace>,
    /// Whether anything of the answer has come.
    pub(crate) begun: bool,
}

impl Timed {
    /// Sets how long the next write may wait.
    fn before_write(&self) -> io::Result<()> {
        match self.deadline {
            Some(deadline) => self
                .stream
                .set_write_timeout(Some(self.io.min(left(deadline)?))),
            None => Ok(()),
        }
    }

    /// `e`, or what it means when there is a deadline or a pace.
    fn failed(&self, e: io::Error) -> io::Error {
        if self.deadline.is_some() || self.pace.is_some() {
            late(e)
        } else {
            e
        }
    }
}

impl Read for Timed {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let due = self.pace.as_ref().map(|pace| pace.due);
        if let Some(by) = self.deadline.into_iter().chain(due).min() {
            self.stream.set_read_timeout(Some(self.io.min(left(by)?)))?;
        }
        self.stream.read(out).map_err(|e| self.failed(e))
    }
}

impl Write for Timed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.before_write()?;
        self.stream.write(bytes).map_err(|e| self.failed(e))
    }

    // TLS records are written this way, several at once.
    fn write_vectored(&mut self, pieces: &[IoSlice<'_>]) -> io::Result<usize> {
        self.before_write()?;
        self.stream
            .write_vectored(pieces)
            .map_err(|e| self.failed(e))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// The most lookups that may be running at once, those given up on
/// included. A lookup can outlive the wait for it, so there have to be more
/// than there are ever waits at once: three times as many. One that glibc
/// takes 28 seconds over, begun as a wait of twenty ends, is still there when
/// the wait after the next begins. With musl it is never more than two.
///
/// This is for signing in, and for the services that the apps of the people here
/// name: for finding out where one is, and for what is then asked of it.
pub const MAX_LOOKUPS: usize = 57;

/// The same for what is asked about spaces, which has a count of its own: a
/// crowd at one of the two then leaves the other its lookups.
pub const MAX_SPACE_LOOKUPS: usize = 57;

/// A count of the lookups that are running, those given up on included.
#[derive(Debug)]
pub(crate) struct Lookups {
    /// How many there are.
    running: AtomicUsize,
    /// How many there may be.
    most: usize,
}

impl Lookups {
    /// None running, and at most this many to come.
    pub(crate) const fn up_to(most: usize) -> Lookups {
        Lookups {
            running: AtomicUsize::new(0),
            most,
        }
    }

    /// How many are running.
    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        self.running.load(Ordering::Acquire)
    }
}

/// One of the places a count of [`Lookups`] has, given back when dropped.
struct Place(&'static Lookups);

impl Place {
    fn take(lookups: &'static Lookups) -> Option<Place> {
        lookups
            .running
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < lookups.most).then_some(n + 1)
            })
            .ok()
            .map(|_| Place(lookups))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Looks a name up, waiting for the answer no longer than `deadline`.
///
/// The system's own lookup takes no time limit and cannot be stopped, so it
/// is run on a thread of its own, and when the time is up that thread is
/// left to finish by itself. The C library gives up after a time of its own,
/// measured at 5 seconds for musl, which the static builds have, and at 28
/// for glibc with three name servers that say nothing. A name server that
/// has glibc ask again over TCP, and then says nothing, can hold it for
/// minutes. Until it ends it keeps its place in `lookups`, so names that
/// hang can hold as many threads as that count has places and never more.
/// When all are held, a lookup fails at once.
pub(crate) fn lookup_by(
    deadline: Instant,
    lookup: Lookup,
    lookups: &'static Lookups,
    host: &str,
    port: u16,
) -> io::Result<Vec<SocketAddr>> {
    left(deadline)?;
    let place = Place::take(lookups).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::ResourceBusy,
            "too many names are still being looked up",
        )
    })?;
    let host = host.to_owned();
    // Where the thread leaves the answer, and how it says so. The standard
    // library's channels would do the same in 13 KB more of the program,
    // which uses them nowhere else.
    let ours = Arc::new((Mutex::new(None), Condvar::new()));
    let theirs = ours.clone();
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let answer = lookup(&host, port);
            drop(place);
            let (found, said) = &*theirs;
            *found.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
            said.notify_one();
        })?;
    let (found, said) = &*ours;
    let found = found.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut found, _) = said
        .wait_timeout_while(found, left(deadline)?, |found| found.is_none())
        .unwrap_or_else(PoisonError::into_inner);
    found.take().unwrap_or_else(|| Err(timed_out()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slow(_: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        std::thread::sleep(Duration::from_millis(1500));
        Ok(vec![SocketAddr::from(([192, 0, 2, 1], port))])
    }

    fn quick(_: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        Ok(vec![SocketAddr::from(([192, 0, 2, 1], port))])
    }

    #[test]
    fn a_lookup_that_hangs_is_given_up_on_and_only_so_many_hang() {
        static RUNNING: Lookups = Lookups::up_to(MAX_LOOKUPS);
        let began = Instant::now();
        for _ in 0..MAX_LOOKUPS {
            let deadline = Instant::now() + Duration::from_millis(10);
            let got = lookup_by(deadline, slow, &RUNNING, "a.example.com", 443);
            assert_eq!(got.unwrap_err().kind(), io::ErrorKind::TimedOut);
        }
        // Were the machine so slow that the first had ended, one more would
        // rightly be let in.
        if began.elapsed() < Duration::from_millis(1000) {
            let later = Instant::now() + Duration::from_secs(60);
            let got = lookup_by(later, quick, &RUNNING, "a.example.com", 443);
            assert_eq!(got.unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        }
        // Each gives its place back when it does end.
        while RUNNING.running() > 0 {
            assert!(began.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(20));
        }
        let later = Instant::now() + Duration::from_secs(60);
        let got = lookup_by(later, quick, &RUNNING, "a.example.com", 443).unwrap();
        assert_eq!(got, [SocketAddr::from(([192, 0, 2, 1], 443))]);
        assert_eq!(RUNNING.running(), 0);
    }

    #[test]
    fn a_deadline_that_has_passed_starts_no_lookup() {
        static RUNNING: Lookups = Lookups::up_to(MAX_LOOKUPS);
        fn never(_: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
            panic!("looked up");
        }
        let got = lookup_by(Instant::now(), never, &RUNNING, "a.example.com", 443);
        assert_eq!(got.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(RUNNING.running(), 0);
    }
}
