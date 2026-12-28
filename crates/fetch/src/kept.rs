//! Connections that are kept once an answer has been read, for the next request to the
//! same place: that one then waits for no connection and no TLS handshake.
//!
//! The other side can close such a connection whenever it likes, and what lies between can
//! forget it. Whoever asks must not notice, nor ever be given what was meant for somebody
//! else:
//!
//! - Only a `GET` without a body goes over a kept connection or leaves one behind. It does no
//!   harm if it arrives twice.
//! - A connection is kept only after an answer whose end is beyond doubt ([`left_over`]).
//! - It is looked at as it is put away and again as it is taken out ([`is_ready`]). One that
//!   has an end, an error or anything else on it is closed.
//! - If it fails all the same before anything of the answer has come, the request is sent
//!   once more, over a new connection. That is the request as it was, with the token that it
//!   had. A 408 counts as such a failure: some services say it to nobody in particular as
//!   they close what they have waited on for long enough.
//!
//! No thread belongs to this and no timer. What nobody has used for too long is closed when
//! the next request comes by, or by whoever calls [`Kept::tidy`].

use crate::public::{PUBLIC, held, public_target};
use crate::{
    ANYWHERE, Answer, Error, Head, Limits, Reach, ReadWrite, Target, ask, dial, request_head,
    request_to, target,
};
use std::io::{self, ErrorKind};
use std::net::TcpStream;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How many are kept in all. An app that is opened asks for several things at once, and a
/// wave of four gained nothing from fewer.
const MOST: usize = 4;

/// How long the other side may take to acknowledge what is sent over a kept connection. If
/// nobody is there any more, as after the provider has given this machine a new address,
/// nothing says so, and the request would else wait for as long as an answer may take.
#[cfg(target_os = "linux")]
const UNHEARD: Duration = Duration::from_secs(5);

/// How long the look at a connection goes on at most. It waits for nothing, but TLS has it
/// read on for as long as there is something that is not of an answer, and a service could
/// send that without end while whoever asked waits for the answer that is already here.
const LOOK: Duration = Duration::from_secs(1);

/// A connection that nobody is using.
struct Idle {
    tls: bool,
    host: String,
    port: u16,
    /// Whether it could only go where anyone could. Who asks within those bounds is given
    /// no other, or it would lead past them, and who asks without has settings of their own.
    guarded: bool,
    /// When it was put away.
    since: Instant,
    input: Box<dyn ReadWrite>,
}

/// Connections kept for the next request to the same place.
pub struct Kept {
    /// The one used last is at the end.
    idle: Mutex<Vec<Idle>>,
    /// How long one is kept that nobody uses.
    longest: Duration,
}

impl Kept {
    /// None as yet, and none that nobody uses for `longest`.
    pub const fn up_to(longest: Duration) -> Kept {
        Kept {
            idle: Mutex::new(Vec::new()),
            longest,
        }
    }

    /// Makes one request and reads its answer whole, as [`request`](crate::request) does. A
    /// `GET` without a body goes over a connection that an earlier one left, if there is
    /// one that is still good, and leaves its own to the next.
    pub fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        limits: &Limits,
    ) -> Result<Answer, Error> {
        let target = target(url).ok_or(Error::Url)?;
        self.request_to(method, &target, headers, body, limits, &ANYWHERE)
    }

    /// [`Kept::request`] for an address that a stranger may have chosen, within the bounds of
    /// [`request_public`](crate::request_public) but for the length of the URL, which is the
    /// caller's to see to.
    pub fn request_public(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        limits: &Limits,
    ) -> Result<Answer, Error> {
        let target = public_target(url)?;
        self.request_to(method, &target, headers, body, &held(limits), &PUBLIC)
    }

    /// [`Kept::request`], of a URL already taken apart, within `reach`.
    pub(crate) fn request_to(
        &self,
        method: &str,
        target: &Target<'_>,
        headers: &[(&str, &str)],
        body: &[u8],
        limits: &Limits,
        reach: &Reach,
    ) -> Result<Answer, Error> {
        self.tidy();
        if method != "GET" || !body.is_empty() {
            return request_to(method, target, headers, body, limits, reach);
        }
        let request = request_head(method, target, headers, None, "")?;
        let ask = |input: &mut dyn ReadWrite| ask(input, &request, None, target, limits, reach);
        let mut begun = None;
        if let Some(mut input) = self.take(target, limits, reach) {
            match ask(&mut *input) {
                Ok(head) if head.status != 408 => begun = Some((head, input)),
                // An end, an error, or the 408 that nobody in particular was told.
                failed => {
                    // What is wrong with this one is most likely wrong with the others too. If
                    // nobody answers on them, each would cost somebody the whole wait. But a
                    // stranger's service may fail when it likes: it closes none of the owner's.
                    let of_a_stranger = reach.is_guarded();
                    self.all().retain(|idle| of_a_stranger && !idle.guarded);
                    if let Err(e) = failed
                        && !is_to_be_repeated(&mut *input, &e)
                    {
                        return Err(e);
                    }
                }
            }
        }
        let (head, input) = match begun {
            Some(begun) => begun,
            None => {
                let mut input = dial(target, limits, reach)?;
                (ask(&mut *input)?, input)
            }
        };
        let left_over = left_over(&head);
        let (answer, mut body) = head.opened(input, false, limits.max_answer)?.whole()?;
        // The look also has rustls give back the room that it took for the answer.
        if left_over == Some(&*body.buf) && is_ready(&mut *body.input, limits) {
            self.put(target, reach, body.input);
        }
        Ok(answer)
    }

    /// Closes what nobody has used for too long.
    pub fn tidy(&self) {
        self.all()
            .retain(|idle| idle.since.elapsed() < self.longest);
    }

    fn all(&self) -> MutexGuard<'_, Vec<Idle>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Of the connections there, the one used last that is still good.
    fn take(
        &self,
        target: &Target<'_>,
        limits: &Limits,
        reach: &Reach,
    ) -> Option<Box<dyn ReadWrite>> {
        let there = (target.tls, target.host, target.port, reach.is_guarded());
        loop {
            let mut input = {
                let mut all = self.all();
                let at = all
                    .iter()
                    .rposition(|idle| (idle.tls, &*idle.host, idle.port, idle.guarded) == there)?;
                all.remove(at).input
            };
            if is_ready(&mut *input, limits) {
                return Some(input);
            }
        }
    }

    /// Keeps a connection, in place of the one that has waited longest if there are too many.
    fn put(&self, target: &Target<'_>, reach: &Reach, input: Box<dyn ReadWrite>) {
        let mut all = self.all();
        if all.len() >= MOST {
            all.remove(0);
        }
        all.push(Idle {
            tls: target.tls,
            host: target.host.to_owned(),
            port: target.port,
            guarded: reach.is_guarded(),
            since: Instant::now(),
            input,
        });
    }
}

/// What is left of an answer once its body has been read, if the connection is then good for
/// another request: the empty line after the last chunk, or nothing where the length was
/// given. `None` if it is not good for one, or if there is any doubt where the answer ends:
/// what was left of it would be taken for the next answer, which is somebody else's.
fn left_over(head: &Head) -> Option<&'static [u8]> {
    let all = |name: &'static str| {
        let named = head.headers.iter().filter(move |(n, _)| n == name);
        named.map(|(_, value)| value.as_str())
    };
    let closes = all("connection").any(|value| value.to_ascii_lowercase().contains("close"));
    // The last two have no body, whatever their headers say of one.
    if !head.current || closes || matches!(head.status, ..200 | 204 | 304) {
        return None;
    }
    let mut codings = all("transfer-encoding");
    match (
        all("content-length").count(),
        codings.next(),
        codings.next(),
    ) {
        (1, None, _) => Some(b""),
        (0, Some("chunked"), None) => Some(b"\r\n"),
        _ => None,
    }
}

/// Gets a connection that was used ready for the next request, and says whether it is good
/// for one: whether it is open and has nothing on it. It is read from without waiting, and
/// through TLS, which may only have had something of its own to say, such as a new key. The
/// one thing that this does not see is the beginning of a TLS record that is still to come.
fn is_ready(input: &mut dyn ReadWrite, limits: &Limits) -> bool {
    let Some(timed) = input.timed() else {
        return false;
    };
    // The last request's time goes first. Were that over, nothing would be read at all, which
    // looks just like a connection that has nothing on it.
    let until = Instant::now() + LOOK;
    (timed.pace, timed.deadline, timed.begun) = (None, Some(until), false);
    let quiet = timed.stream.set_nonblocking(true).is_ok()
        && matches!(input.read(&mut [0]), Err(e) if is_a_wait(&e))
        // Else it was the time for the look that ran out, and not what there is to read.
        && Instant::now() < until;
    let Some(timed) = input.timed() else {
        return false;
    };
    (timed.io, timed.deadline) = (limits.io, limits.deadline);
    quiet && wait_for(&timed.stream, limits.io).is_ok()
}

/// Has a connection wait again, for as long as the next request may.
fn wait_for(stream: &TcpStream, io: Duration) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(io))?;
    stream.set_write_timeout(Some(io))?;
    #[cfg(target_os = "linux")]
    socket2::SockRef::from(stream).set_tcp_user_timeout(Some(UNHEARD))?;
    Ok(())
}

/// Whether a request that failed over a kept connection is sent once more: if nothing of its
/// answer had come, and it was not the wait for that which ran out.
fn is_to_be_repeated(input: &mut dyn ReadWrite, e: &Error) -> bool {
    let waited = matches!(e, Error::Io(e) if is_a_wait(e));
    !waited && input.timed().is_some_and(|timed| !timed.begun)
}

/// Whether this says that nothing came in the time there was. A wait of ours has no number of
/// the system's. That nobody acknowledged what was sent ([`UNHEARD`]) has one.
fn is_a_wait(e: &io::Error) -> bool {
    e.kind() == ErrorKind::WouldBlock
        || e.kind() == ErrorKind::TimedOut && e.raw_os_error().is_none()
}

#[cfg(test)]
mod tests;
