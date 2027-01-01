//! Waits for connections, several at once. It is beside `board.rs` since a computer runs it too.

use std::io;
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::time::Duration;

/// What is waited for of one connection, and then what came of it.
pub struct Wait {
    of: libc::pollfd,
}

impl Wait {
    /// Until there is something to read, or room to write.
    pub fn new(of: &TcpStream, reads: bool, writes: bool) -> Wait {
        let events = if reads { libc::POLLIN } else { 0 } | if writes { libc::POLLOUT } else { 0 };
        Wait {
            of: libc::pollfd {
                fd: of.as_raw_fd(),
                events,
                revents: 0,
            },
        }
    }

    /// Whether there is something to read, if that was asked: an error and the end are that as well.
    pub fn reads(&self) -> bool {
        self.of.events & libc::POLLIN != 0 && self.of.revents & !libc::POLLOUT != 0
    }
}

/// Waits until something has come of one of these, or this long.
pub fn poll(all: &mut [Wait], most: Duration) -> io::Result<()> {
    // One of which nothing is asked must not be there: an error of its would end the wait each time.
    debug_assert!(all.iter().all(|one| one.of.events != 0));
    let mut these: Vec<libc::pollfd> = all.iter().map(|one| one.of).collect();
    let count = these.len().try_into().unwrap_or(0);
    // Up to the next millisecond, or it would go round and round within the last one.
    let most = most.as_micros().div_ceil(1000);
    let most = most.try_into().unwrap_or(libc::c_int::MAX);
    // SAFETY: it reads and writes as many as are there, and keeps nothing.
    if unsafe { libc::poll(these.as_mut_ptr(), count, most) } < 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
        these.iter_mut().for_each(|one| one.revents = 0);
    }
    for (one, came) in all.iter_mut().zip(these) {
        one.of.revents = came.revents;
    }
    Ok(())
}
