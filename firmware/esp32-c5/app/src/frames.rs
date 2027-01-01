//! What goes through the tunnel of `tunnel.rs`, without any input or output: the messages of a
//! WebSocket, the frames in them, and the streams with what each may still send. One stream is one
//! connection to the server.
//!
//! All of it comes from the network. So whatever it is, cut at any byte, it is an error at worst
//! and never a panic, which would start the chip again; and none of it is kept beyond what each
//! stream may send.

use std::collections::VecDeque;

/// How many streams there can be: requests, and readers of the firehose. The server takes 12
/// connections.
pub const REQUESTS: usize = 6;
pub const READERS: usize = 5;

/// What the far end may send in one stream before it is told that there is room for more.
pub const WINDOW: usize = 16_384;
/// The least that it is told of at once.
const QUARTER: usize = WINDOW / 4;
/// The longest message: a frame with as much in it as a stream may send.
pub const LONGEST: usize = 4 + WINDOW;
/// The most that is sent in one frame.
pub const PIECE: usize = 8 * 1024;
/// What may be owed to the far end in frames without data before no more is taken from it.
const OWED: usize = 1024;

// The kinds of frames.
const OPEN: u8 = 2;
const DATA: u8 = 3;
const END: u8 = 4;
const RESET: u8 = 5;
const CREDIT: u8 = 6;

/// Why a stream is reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Nothing of it reached the server.
    Refused = 1,
    /// The server has gone away in the middle of it.
    Cut = 2,
    /// The far end did what it may not.
    Wrong = 3,
}

/// What ends the whole connection: the other end does not keep to what was agreed.
#[derive(Debug, PartialEq, Eq)]
pub struct Broken(pub &'static str);

// The kinds of a WebSocket's frames.
const MORE: u8 = 0;
pub const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// What came whole.
#[derive(Debug, PartialEq, Eq)]
pub enum Message<'a> {
    Binary(&'a [u8]),
    Text(&'a [u8]),
    Ping(&'a [u8]),
    Pong,
    /// The code says why the other end closes, if it says it.
    Close(Option<u16>),
}

/// Puts the messages of a WebSocket together from bytes that come cut anywhere.
pub struct Messages {
    /// The beginning of the frame it is in, and how much of that is there.
    head: [u8; 4],
    have: usize,
    /// How much of what is in the frame is still to come, once its beginning is there.
    left: Option<usize>,
    /// A message can be in several frames: this is of which kind it is, and what there is of it.
    kind: Option<u8>,
    message: Vec<u8>,
    /// What is in a ping or the like, which can come between two of them.
    aside: Vec<u8>,
}

impl Messages {
    pub fn new() -> Messages {
        Messages {
            head: [0; 4],
            have: 0,
            left: None,
            kind: None,
            message: Vec::new(),
            aside: Vec::new(),
        }
    }

    /// Takes from `some` up to the end of a message, and returns it. Without one, all was taken and
    /// more has to come.
    pub fn next(&mut self, some: &mut &[u8]) -> Result<Option<Message<'_>>, Broken> {
        let Some(kind) = self.fill(some)? else {
            return Ok(None);
        };
        Ok(Some(match kind {
            TEXT => Message::Text(&self.message),
            BINARY => Message::Binary(&self.message),
            PING => Message::Ping(&self.aside),
            PONG => Message::Pong,
            _ => Message::Close(
                self.aside
                    .first_chunk()
                    .map(|code| u16::from_be_bytes(*code)),
            ),
        }))
    }

    /// Goes on up to the end of a message, and says of which kind it is.
    fn fill(&mut self, some: &mut &[u8]) -> Result<Option<u8>, Broken> {
        loop {
            let left = match self.left {
                Some(left) => left,
                None => match self.begin(some)? {
                    Some(left) => left,
                    None => return Ok(None),
                },
            };
            let (now, rest) = some.split_at(left.min(some.len()));
            *some = rest;
            let [first, ..] = self.head;
            let (kind, is_last) = (first & 15, first & 0x80 != 0);
            let to = if kind < CLOSE {
                &mut self.message
            } else {
                &mut self.aside
            };
            to.extend_from_slice(now);
            if now.len() < left {
                self.left = Some(left - now.len());
                return Ok(None);
            }
            (self.left, self.have) = (None, 0);
            if kind >= CLOSE {
                return Ok(Some(kind));
            }
            if is_last {
                return Ok(self.kind.take());
            }
        }
    }

    /// Takes the beginning of a frame, and returns how much is in it once that is there.
    fn begin(&mut self, some: &mut &[u8]) -> Result<Option<usize>, Broken> {
        loop {
            let [first, second, high, low] = self.head;
            let length = match (self.have, second) {
                (2, 0..126) => Some(usize::from(second)),
                (4, _) => Some(usize::from(u16::from_be_bytes([high, low]))),
                _ => None,
            };
            if let Some(length) = length {
                self.allow(first, length)?;
                self.left = Some(length);
                return Ok(Some(length));
            }
            let Some((byte, rest)) = some.split_first() else {
                return Ok(None);
            };
            *some = rest;
            if let Some(place) = self.head.get_mut(self.have) {
                *place = *byte;
            }
            self.have += 1;
            if self.have == 2 && *byte & 0x80 != 0 {
                return Err(Broken("a masked frame"));
            }
            if self.have == 2 && *byte == 127 {
                return Err(Broken("a frame that is too long"));
            }
        }
    }

    /// Looks whether a frame that begins like this may come now.
    fn allow(&mut self, first: u8, length: usize) -> Result<(), Broken> {
        let (kind, is_last) = (first & 15, first & 0x80 != 0);
        if first & 0x70 != 0 {
            return Err(Broken("a frame with bits that nothing was agreed of"));
        }
        match (kind, self.kind) {
            (TEXT | BINARY, None) => {
                self.kind = Some(kind);
                self.message.clear();
            }
            (MORE, Some(_)) => {}
            (TEXT | BINARY | MORE, _) => return Err(Broken("a frame out of its turn")),
            (CLOSE | PING | PONG, _) if is_last && length < 126 => self.aside.clear(),
            _ => return Err(Broken("a frame of a kind that there is not")),
        }
        if kind < CLOSE && self.message.len() + length > LONGEST {
            return Err(Broken("a message that is too long"));
        }
        Ok(())
    }
}

/// Writes a message as one frame, masked with these bytes as a client's has to be. It is for
/// messages of less than 64 KiB, as all are here.
pub fn write(out: &mut Vec<u8>, kind: u8, mask: [u8; 4], parts: [&[u8]; 2]) {
    let length = parts.iter().map(|part| part.len()).sum::<usize>();
    out.push(0x80 | kind);
    match u8::try_from(length) {
        Ok(length @ 0..126) => out.push(0x80 | length),
        _ => {
            out.push(0x80 | 126);
            out.extend(u16::try_from(length).unwrap_or(u16::MAX).to_be_bytes());
        }
    }
    out.extend(mask);
    let all = parts.into_iter().flatten().zip(mask.into_iter().cycle());
    out.extend(all.map(|(byte, mask)| byte ^ mask));
}

/// What the far end can send.
#[derive(Debug, PartialEq, Eq)]
enum Frame<'a> {
    Open { is_reader: bool, head: &'a [u8] },
    Data(&'a [u8]),
    Reset,
    Credit(u32),
}

/// Reads a frame, and in which stream it is.
fn read(message: &[u8]) -> Result<(u16, Frame<'_>), Broken> {
    let Some(([kind, flag, high, low], rest)) = message.split_first_chunk() else {
        return Err(Broken("a frame that is too short"));
    };
    let id = u16::from_be_bytes([*high, *low]);
    if id == 0 {
        return Err(Broken("a frame in no stream"));
    }
    let frame = match *kind {
        OPEN => Frame::Open {
            is_reader: *flag == 1,
            head: rest,
        },
        DATA => Frame::Data(rest),
        RESET => Frame::Reset,
        CREDIT => match rest.try_into() {
            Ok(more) => Frame::Credit(u32::from_be_bytes(more)),
            Err(_) => return Err(Broken("credit of another length")),
        },
        _ => return Err(Broken("a frame of a kind that is not for this end")),
    };
    Ok((id, frame))
}

/// One stream: `to` is its connection to the server.
pub struct Stream<To> {
    id: u16,
    is_reader: bool,
    pub to: To,
    /// Whether there may be something to read from the server.
    pub has_news: bool,
    /// What the server is still to get.
    held: VecDeque<u8>,
    /// What it got, and what it will not take, of which the far end was not told yet.
    passed: usize,
    /// Whether it takes no more: it can have answered before it had all.
    is_deaf: bool,
    /// How much more the far end takes.
    room: u32,
}

impl<To> Stream<To> {
    /// Whether the server is still to get something.
    pub fn has_more(&self) -> bool {
        !self.held.is_empty()
    }

    /// Whether something may be sent to the far end.
    pub fn has_room(&self) -> bool {
        self.room > 0
    }
}

/// All the streams of a connection to the far end, and what this end owes it without data.
pub struct Streams<To> {
    all: Vec<Stream<To>>,
    /// What may be sent in a new stream.
    window: u32,
    /// The stream that sent last.
    last: u16,
    /// Where the four bytes come from that each message is masked with.
    mask: fn() -> [u8; 4],
    /// Messages that wait.
    owed: Vec<u8>,
}

impl<To> Streams<To> {
    pub fn new(window: u32, mask: fn() -> [u8; 4]) -> Streams<To> {
        Streams {
            all: Vec::new(),
            window,
            last: 0,
            mask,
            owed: Vec::new(),
        }
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Stream<To>> {
        self.all.iter_mut()
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    /// Whether so much is owed to the far end that nothing is to be taken from it now.
    pub fn is_full(&self) -> bool {
        self.owed.len() >= OWED
    }

    /// Whether anything is.
    pub fn is_owing(&self) -> bool {
        !self.owed.is_empty()
    }

    /// What is to be sent before all else. It is not owed any more.
    pub fn owed(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.owed)
    }

    /// Has a message sent that has no data of a stream.
    pub fn say(&mut self, kind: u8, text: &[u8]) {
        write(&mut self.owed, kind, (self.mask)(), [text, &[]]);
    }

    pub fn answer_ping(&mut self, said: &[u8]) {
        self.say(PONG, said);
    }

    pub fn close(&mut self, code: u16) {
        self.say(CLOSE, &code.to_be_bytes());
    }

    fn frame(&mut self, kind: u8, flag: u8, id: u16, rest: &[u8]) {
        let [high, low] = id.to_be_bytes();
        let head = [kind, flag, high, low];
        write(&mut self.owed, BINARY, (self.mask)(), [&head, rest]);
    }

    fn reset(&mut self, id: u16, why: Why) {
        self.all.retain(|stream| stream.id != id);
        self.frame(RESET, why as u8, id, &[]);
    }

    /// Does what a message from the far end asks for. `connect` makes a connection to the server,
    /// if it can.
    pub fn take(
        &mut self,
        message: &[u8],
        connect: impl FnOnce() -> Option<To>,
    ) -> Result<(), Broken> {
        let (id, frame) = read(message)?;
        let found = self.all.iter_mut().find(|stream| stream.id == id);
        match (frame, found) {
            (Frame::Open { .. }, Some(_)) => self.reset(id, Why::Wrong),
            (Frame::Open { is_reader, head }, None) => {
                let most = if is_reader { READERS } else { REQUESTS };
                let alike = self.all.iter().filter(|one| one.is_reader == is_reader);
                let to = (alike.count() < most).then(connect).flatten();
                let Some(to) = to else {
                    self.reset(id, Why::Refused);
                    return Ok(());
                };
                self.all.push(Stream {
                    id,
                    is_reader,
                    to,
                    has_news: false,
                    held: head.iter().copied().collect(),
                    passed: 0,
                    is_deaf: false,
                    room: self.window,
                });
            }
            (Frame::Data(some), Some(stream)) => {
                if stream.held.len() + stream.passed + some.len() > WINDOW {
                    self.reset(id, Why::Wrong);
                } else if stream.is_deaf {
                    stream.passed += some.len();
                } else {
                    // As much as there can be at once, or it would take up to twice that.
                    stream.held.reserve_exact(WINDOW - stream.held.len());
                    stream.held.extend(some);
                }
            }
            (Frame::Credit(more), Some(stream)) => {
                let room = stream.room.checked_add(more);
                match room.filter(|room| i32::try_from(*room).is_ok()) {
                    Some(room) => stream.room = room,
                    None => self.reset(id, Why::Wrong),
                }
            }
            (Frame::Reset, Some(_)) => self.all.retain(|stream| stream.id != id),
            // It was over before the far end knew.
            (Frame::Data(_) | Frame::Credit(_) | Frame::Reset, None) => {}
        }
        Ok(())
    }

    /// Gives the server what it is still to get, as far as it takes that now. `write` says how much
    /// it took of this, or nothing if it will never take more.
    pub fn pass_on(&mut self, mut write: impl FnMut(&mut To, &[u8]) -> Option<usize>) {
        let mut given = Vec::new();
        for stream in &mut self.all {
            while stream.has_more() {
                match write(&mut stream.to, stream.held.as_slices().0) {
                    Some(0) => break,
                    Some(count) => {
                        let count = count.min(stream.held.len());
                        stream.held.drain(..count);
                        stream.passed += count;
                    }
                    // What it says may still be read. The far end is given no more room, and so
                    // stops as well.
                    None => (stream.held, stream.is_deaf) = (VecDeque::new(), true),
                }
            }
            if stream.passed >= QUARTER && !stream.is_deaf {
                given.push((stream.id, std::mem::take(&mut stream.passed)));
            }
        }
        for (id, count) in given {
            let more = u32::try_from(count).unwrap_or_default();
            self.frame(CREDIT, 0, id, &more.to_be_bytes());
        }
    }

    /// The stream whose turn it is to send, if any has something and may: where it is in `all`.
    fn turn(&self) -> Option<usize> {
        let can = |(_, stream): &(usize, &Stream<To>)| stream.has_news && stream.has_room();
        // The next one after the last, by their numbers, and so around.
        let after =
            |(_, stream): &(usize, &Stream<To>)| stream.id.wrapping_sub(self.last).wrapping_sub(1);
        let all = self.all.iter().enumerate();
        all.filter(can).min_by_key(after).map(|(at, _)| at)
    }

    /// Whether a stream has something to send and may.
    pub fn has_news(&self) -> bool {
        self.turn().is_some()
    }

    /// Takes something from the stream whose turn it is, and writes a message with it to `out`.
    /// `read` is given the connection, and room for as much as may be sent.
    pub fn send(
        &mut self,
        out: &mut Vec<u8>,
        mut read: impl FnMut(&mut To, &mut [u8]) -> Came,
    ) -> bool {
        let mut piece = [0; PIECE];
        while let Some(at) = self.turn() {
            let Some(stream) = self.all.get_mut(at) else {
                return false;
            };
            let (id, most) = (stream.id, usize::try_from(stream.room).unwrap_or(PIECE));
            let place = piece.get_mut(..most.min(PIECE)).unwrap_or_default();
            match read(&mut stream.to, place) {
                Came::Some(count) => {
                    let some = place.get(..count).unwrap_or_default();
                    stream.room -= u32::try_from(some.len()).unwrap_or_default();
                    self.last = id;
                    let [high, low] = id.to_be_bytes();
                    write(out, BINARY, (self.mask)(), [&[DATA, 0, high, low], some]);
                    return true;
                }
                Came::Nothing => stream.has_news = false,
                Came::End => {
                    self.all.retain(|stream| stream.id != id);
                    self.frame(END, 0, id, &[]);
                }
                Came::Cut => self.reset(id, Why::Cut),
            }
        }
        false
    }
}

/// What came of reading from the server.
pub enum Came {
    /// So many bytes, at least one.
    Some(usize),
    /// Nothing yet.
    Nothing,
    /// The server has closed.
    End,
    /// The connection has failed.
    Cut,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look like chance, and are the same each time.
    struct Chance(u64);

    impl Chance {
        fn below(&mut self, most: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 >> 20).unwrap() % most
        }

        fn bytes(&mut self, count: usize) -> Vec<u8> {
            (0..count).map(|_| self.below(256) as u8).collect()
        }
    }

    /// A WebSocket's frame as the far end sends it.
    fn sent(first: u8, message: &[u8]) -> Vec<u8> {
        let mut out = vec![first];
        if message.len() < 126 {
            out.push(message.len() as u8);
        } else {
            out.push(126);
            out.extend((message.len() as u16).to_be_bytes());
        }
        out.extend(message);
        out
    }

    fn frame(kind: u8, flag: u8, id: u16, rest: &[u8]) -> Vec<u8> {
        let [high, low] = id.to_be_bytes();
        [&[kind, flag, high, low], rest].concat()
    }

    /// All the messages in this, which comes in pieces of so many bytes.
    fn all_in(some: &[u8], piece: usize) -> Result<Vec<String>, Broken> {
        let (mut messages, mut found) = (Messages::new(), Vec::new());
        for mut some in some.chunks(piece) {
            while let Some(message) = messages.next(&mut some)? {
                found.push(format!("{message:?}"));
            }
            assert!(some.is_empty());
        }
        Ok(found)
    }

    /// What this end sent, without the masks.
    fn said(mut some: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut found = Vec::new();
        while let [first, second, rest @ ..] = some {
            assert_eq!(first & 0xf0, 0x80);
            assert_eq!(second & 0x80, 0x80);
            let (length, rest) = match second & 0x7f {
                126 => {
                    let (length, rest) = rest.split_first_chunk().unwrap();
                    (usize::from(u16::from_be_bytes(*length)), rest)
                }
                length => (usize::from(length), rest),
            };
            let (mask, rest) = rest.split_first_chunk::<4>().unwrap();
            let (message, rest) = rest.split_at(length);
            let mask = mask.iter().cycle();
            let plain = message.iter().zip(mask).map(|(byte, mask)| byte ^ mask);
            found.push((first & 15, plain.collect()));
            some = rest;
        }
        assert!(some.is_empty());
        found
    }

    fn mask() -> [u8; 4] {
        [0x5a, 1, 0xff, 0x80]
    }

    type Taken = Result<(), Broken>;

    /// Streams to a server that writes down what it gets.
    struct Scene(Streams<Vec<u8>>);

    impl Scene {
        fn new(window: u32) -> Scene {
            Scene(Streams::new(window, mask))
        }

        fn take(&mut self, kind: u8, flag: u8, id: u16, rest: &[u8]) -> Taken {
            self.0
                .take(&frame(kind, flag, id, rest), || Some(Vec::new()))
        }

        /// The server takes all that is there.
        fn pass_on(&mut self) {
            self.0.pass_on(|to, some| {
                to.extend(some);
                Some(some.len())
            });
        }

        fn owed(&mut self) -> Vec<Vec<u8>> {
            let all = said(&self.0.owed()).into_iter();
            all.map(|(kind, message)| {
                assert_eq!(kind, BINARY);
                message
            })
            .collect()
        }

        /// What is sent with this much to read from every server.
        fn send(&mut self, count: usize) -> Option<(u16, usize)> {
            let mut out = Vec::new();
            for stream in self.0.iter_mut() {
                stream.has_news = true;
            }
            let sends = self.0.send(&mut out, |_, place| {
                assert!(!place.is_empty());
                Came::Some(count.min(place.len()))
            });
            let [(kind, message)] = &said(&out)[..] else {
                assert!(!sends);
                return None;
            };
            assert!(sends);
            assert_eq!((*kind, &message[..2]), (BINARY, &[DATA, 0][..]));
            let id = u16::from_be_bytes([message[2], message[3]]);
            Some((id, message.len() - 4))
        }
    }

    #[test]
    fn messages_are_the_same_however_they_are_cut() {
        let long = vec![7; 200];
        let whole = [
            sent(0x82, &frame(OPEN, 1, 7, b"GET / HTTP/1.1")),
            sent(0x81, b"pong"),
            sent(0x82, &long),
            // A message in three parts, with a ping and a pong between them.
            sent(0x02, b"one,"),
            sent(0x89, b"there?"),
            sent(0x00, b"two,"),
            sent(0x8a, b""),
            sent(0x80, b"three"),
            sent(0x81, b""),
            sent(0x88, b"\x0f\xa1replaced"),
            sent(0x88, b""),
        ]
        .concat();
        let once = all_in(&whole, whole.len()).unwrap();
        assert_eq!(once.len(), 9);
        assert_eq!(once[3], format!("{:?}", Message::Ping(b"there?")));
        assert_eq!(once[5], format!("{:?}", Message::Binary(b"one,two,three")));
        assert_eq!(once[7], "Close(Some(4001))");
        assert_eq!(once[8], "Close(None)");
        for piece in 1..whole.len() {
            assert_eq!(all_in(&whole, piece).unwrap(), once, "in pieces of {piece}");
        }
    }

    #[test]
    fn a_message_is_as_long_as_a_frame_can_be_and_no_longer() {
        for length in [0, 125, 126, 127, 65_535.min(LONGEST), LONGEST - 1] {
            let message = vec![3; length];
            let found = all_in(&sent(0x82, &message), 1000).unwrap();
            assert_eq!(found, [format!("{:?}", Message::Binary(&message))]);
        }
        assert_eq!(LONGEST, 16_388);
        let long = Err(Broken("a message that is too long"));
        assert_eq!(all_in(&sent(0x82, &vec![0; LONGEST + 1]), 1000), long);
        // Nor in parts.
        let parts = [sent(0x02, &vec![0; LONGEST]), sent(0x80, b"1")].concat();
        assert_eq!(all_in(&parts, 1000), long);
        // That is said before any of it is taken.
        assert_eq!(all_in(&[0x82, 126, 0x40, 0x05], 4), long);
    }

    #[test]
    fn what_was_not_agreed_ends_the_connection() {
        for wrong in [
            &[0x82, 0x81, 1, 2, 3, 4, 5][..], // masked
            &[0x82, 127, 0, 0, 0, 0, 0, 0, 0, 1],
            &[0xc2, 0],
            &[0x92, 0],
            &[0x83, 0],
            &[0x8b, 0],
            &[0x80, 0],              // goes on with nothing
            &[0x02, 0, 0x82, 0],     // another one in the middle of one
            &[0x09, 0],              // a ping in parts
            &[0x89, 126, 0, 126, 0], // and one that is too long
        ] {
            assert!(all_in(wrong, 1).is_err(), "{wrong:x?}");
            assert!(all_in(wrong, 100).is_err(), "{wrong:x?}");
        }
        let mut scene = Scene::new(65_536);
        for wrong in [
            &[][..],
            &[DATA, 0, 0],
            &[OPEN, 0, 0, 0],
            &[DATA, 0, 0, 0, 1],
            &[END, 0, 0, 1],
            &[0, 0, 0, 1],
            &[1, 0, 0, 1],
            &[7, 0, 0, 1],
            &[CREDIT, 0, 0, 1, 0, 0, 0],
            &[CREDIT, 0, 0, 1, 0, 0, 0, 0, 0],
        ] {
            assert!(scene.0.take(wrong, || None).is_err(), "{wrong:x?}");
        }
        assert_eq!(scene.owed(), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn what_is_written_is_masked_and_says_its_length() {
        for length in [0, 125, 126, PIECE] {
            let (mut out, message) = (Vec::new(), vec![9; length]);
            write(&mut out, BINARY, mask(), [&message, b"end"]);
            let all = [&message[..], b"end"].concat();
            assert_eq!(said(&out), [(BINARY, all)]);
        }
        let mut out = Vec::new();
        write(&mut out, TEXT, mask(), [b"ping", &[]]);
        assert_eq!(out[..6], [0x81, 0x84, 0x5a, 1, 0xff, 0x80]);
        assert_eq!(out[6], b'p' ^ 0x5a);
    }

    #[test]
    fn a_request_goes_to_the_server_and_its_answer_back() {
        let mut scene = Scene::new(65_536);
        scene.take(OPEN, 0, 7, b"POST / HTTP/1.1\r\n\r\n").unwrap();
        scene.take(DATA, 0, 7, b"body").unwrap();
        scene.pass_on();
        let to = &scene.0.iter_mut().next().unwrap().to;
        assert_eq!(to, b"POST / HTTP/1.1\r\n\r\nbody");
        assert_eq!(scene.owed(), Vec::<Vec<u8>>::new());
        assert_eq!(scene.send(300), Some((7, 300)));
        let mut out = Vec::new();
        scene.0.iter_mut().next().unwrap().has_news = true;
        assert!(!scene.0.send(&mut out, |_, _| Came::End));
        assert_eq!((out.len(), scene.0.len()), (0, 0));
        assert_eq!(scene.owed(), [[END, 0, 0, 7]]);
        // What was on its way meanwhile.
        for (kind, rest) in [(DATA, &b"more"[..]), (CREDIT, &[0, 0, 1, 0]), (RESET, &[])] {
            scene.take(kind, 0, 7, rest).unwrap();
        }
        assert_eq!(scene.owed(), Vec::<Vec<u8>>::new());
        // If the server goes away, that is said.
        scene.take(OPEN, 0, 8, b"GET").unwrap();
        scene.0.iter_mut().next().unwrap().has_news = true;
        assert!(!scene.0.send(&mut out, |_, _| Came::Cut));
        assert_eq!(scene.owed(), [[RESET, 2, 0, 8]]);
    }

    #[test]
    fn there_are_no_more_streams_than_were_agreed() {
        let mut scene = Scene::new(65_536);
        for id in 1..=7 {
            scene.take(OPEN, 0, id, b"GET").unwrap();
        }
        assert_eq!(scene.owed(), [[RESET, 1, 0, 7]]);
        for id in 11..=16 {
            scene.take(OPEN, 1, id, b"GET").unwrap();
        }
        assert_eq!(scene.owed(), [[RESET, 1, 0, 16]]);
        assert_eq!(scene.0.len(), 11);
        // One that is there already is given up, as the far end cannot mean both.
        scene.take(OPEN, 0, 3, b"GET").unwrap();
        assert_eq!(scene.owed(), [[RESET, 3, 0, 3]]);
        assert_eq!(scene.0.len(), 10);
        // The server cannot be reached.
        scene.0.take(&frame(OPEN, 0, 3, b"GET"), || None).unwrap();
        assert_eq!(scene.owed(), [[RESET, 1, 0, 3]]);
        scene.take(RESET, 0, 4, &[]).unwrap();
        assert_eq!((scene.0.len(), scene.owed().len()), (9, 0));
    }

    #[test]
    fn a_stream_holds_no_more_than_its_window() {
        let mut scene = Scene::new(65_536);
        scene.take(OPEN, 0, 1, &[1; 384]).unwrap();
        scene.take(DATA, 0, 1, &[2; 16_000]).unwrap();
        let held = &scene.0.iter_mut().next().unwrap().held;
        assert_eq!((held.len(), held.capacity()), (WINDOW, WINDOW));
        assert_eq!(scene.owed().len(), 0);
        // It may send again what was passed on, and not before that.
        let mut count = 4_095;
        let mut take_some = |to: &mut Vec<u8>, some: &[u8]| {
            let now = count.min(some.len());
            to.extend(&some[..now]);
            count -= now;
            Some(now)
        };
        scene.0.pass_on(&mut take_some);
        assert_eq!(scene.owed().len(), 0);
        count = 1;
        let mut take_one = |to: &mut Vec<u8>, some: &[u8]| {
            let now = count.min(some.len());
            to.extend(&some[..now]);
            count -= now;
            Some(now)
        };
        scene.0.pass_on(&mut take_one);
        assert_eq!(scene.owed(), [[CREDIT, 0, 0, 1, 0, 0, 0x10, 0]]);
        scene.take(DATA, 0, 1, &[3; 4_096]).unwrap();
        assert_eq!(scene.owed().len(), 0);
        scene.take(DATA, 0, 1, &[4]).unwrap();
        assert_eq!(scene.owed(), [[RESET, 3, 0, 1]]);
        assert_eq!(scene.0.len(), 0);
    }

    #[test]
    fn a_server_that_answers_early_gets_no_more_and_is_still_read() {
        let mut scene = Scene::new(65_536);
        scene.take(OPEN, 0, 1, b"POST").unwrap();
        scene.take(DATA, 0, 1, &[2; 10_000]).unwrap();
        scene.0.pass_on(|_, _| None);
        scene.take(DATA, 0, 1, &[2; 6_000]).unwrap();
        scene.0.pass_on(|_, _| panic!("there is nothing for it"));
        assert_eq!(scene.owed().len(), 0);
        assert_eq!(scene.0.iter_mut().next().unwrap().held.capacity(), 0);
        assert_eq!(scene.send(100), Some((1, 100)));
    }

    #[test]
    fn no_more_is_sent_than_the_far_end_has_room_for() {
        let mut scene = Scene::new(10_000);
        scene.take(OPEN, 0, 1, b"GET").unwrap();
        assert_eq!(scene.send(PIECE), Some((1, 8_192)));
        assert_eq!(scene.send(PIECE), Some((1, 1_808)));
        assert_eq!(scene.send(PIECE), None);
        scene.take(CREDIT, 0, 1, &1_u32.to_be_bytes()).unwrap();
        assert_eq!(scene.send(PIECE), Some((1, 1)));
        assert_eq!(scene.send(PIECE), None);
        let most = (1_u32 << 31) - 1;
        scene.take(CREDIT, 0, 1, &most.to_be_bytes()).unwrap();
        assert_eq!(scene.owed().len(), 0);
        scene.take(CREDIT, 0, 1, &1_u32.to_be_bytes()).unwrap();
        assert_eq!(scene.owed(), [[RESET, 3, 0, 1]]);
        scene.take(OPEN, 0, 2, b"GET").unwrap();
        scene.take(CREDIT, 0, 2, &u32::MAX.to_be_bytes()).unwrap();
        assert_eq!(scene.owed(), [[RESET, 3, 0, 2]]);
    }

    #[test]
    fn each_stream_has_its_turn() {
        let mut scene = Scene::new(1 << 30);
        // Around the highest number there is.
        let ids = [65_533, 65_534, 65_535, 1, 2, 3];
        for id in ids {
            scene.take(OPEN, 0, id, b"GET").unwrap();
        }
        let turns: Vec<u16> = (0..18).map(|_| scene.send(PIECE).unwrap().0).collect();
        for turns in turns.chunks(6) {
            let mut sorted = turns.to_vec();
            sorted.sort_by_key(|id| id.wrapping_add(10));
            assert_eq!(sorted, ids);
        }
        // One that has nothing is passed over.
        for stream in scene.0.iter_mut() {
            stream.has_news = true;
        }
        let mut asked = 0;
        let sends = scene.0.send(&mut Vec::new(), |_, _| {
            asked += 1;
            if asked < 3 {
                Came::Nothing
            } else {
                Came::Some(1)
            }
        });
        assert!(sends && asked == 3);
        assert_eq!(scene.0.iter_mut().filter(|one| one.has_news).count(), 4);
    }

    #[test]
    fn whoever_asks_without_end_is_not_listened_to() {
        let mut scene = Scene::new(65_536);
        let mut count = 0;
        while !scene.0.is_full() {
            scene.take(CREDIT, 0, 9, &[0; 4]).unwrap();
            scene.0.take(&frame(OPEN, 0, 9, b""), || None).unwrap();
            count += 1;
        }
        assert!(count <= OWED / 10 + 1, "{count}");
        assert!(scene.0.owed().len() < OWED + 20);
        assert!(!scene.0.is_full());
    }

    /// Anything at all may come, and then it is an error at worst.
    #[test]
    fn nothing_that_comes_is_a_panic() {
        let mut chance = Chance(0x5eed);
        for round in 0..5_000 {
            let mut scene = Scene::new(65_536);
            let mut messages = Messages::new();
            let mut all = Vec::new();
            for _ in 0..chance.below(12) {
                // Mostly what could be meant, for noise does not get far.
                let count = chance.below(40);
                let rest = match chance.below(8) {
                    0 => chance.bytes(WINDOW),
                    1 => vec![0xff; 4],
                    2 => vec![0, 0, 0x10, 0],
                    _ => chance.bytes(count),
                };
                let (kind, id) = (chance.below(9), chance.below(5));
                let message = frame(kind as u8, chance.below(3) as u8, id as u16, &rest);
                let first = match chance.below(30) {
                    0 => chance.below(256) as u8,
                    1 => 0x02,
                    2 => 0x80,
                    3 => 0x81,
                    _ => 0x82,
                };
                all.extend(sent(first, message.get(..LONGEST).unwrap_or(&message)));
            }
            if round % 3 == 0 && !all.is_empty() {
                for _ in 0..3 {
                    let at = chance.below(all.len());
                    all[at] = chance.below(256) as u8;
                }
            }
            let mut rest = &all[..];
            'all: while !rest.is_empty() {
                let (mut some, later) = rest.split_at(1 + chance.below(rest.len()));
                rest = later;
                loop {
                    match messages.next(&mut some) {
                        Ok(Some(Message::Binary(message))) => {
                            let connects = chance.below(4) > 0;
                            let took = scene.0.take(message, || connects.then(Vec::new));
                            if took.is_err() {
                                break 'all;
                            }
                        }
                        Ok(Some(Message::Ping(said))) => scene.0.answer_ping(said),
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(_) => break 'all,
                    }
                }
                if chance.below(3) == 0 {
                    scene.0.pass_on(|_, some| match chance.below(4) {
                        0 => None,
                        1 => Some(0),
                        _ => Some(1 + chance.below(some.len())),
                    });
                    scene.send(1 + chance.below(PIECE));
                }
                for stream in scene.0.iter_mut() {
                    assert!(stream.held.len() + stream.passed <= WINDOW);
                    assert!(stream.held.capacity() <= WINDOW);
                }
                assert!(messages.message.len() <= LONGEST && messages.aside.len() < 126);
                said(&scene.0.owed());
            }
        }
    }

    /// Both ends over a long time, in which everything that is sent has to come, in order.
    #[test]
    fn all_of_an_upload_comes_in_its_order() {
        let mut chance = Chance(0xca11);
        let mut scene = Scene::new(65_536);
        let all: Vec<Vec<u8>> = (0..4).map(|_| chance.bytes(300_000)).collect();
        // What the far end has sent of each, and how much more it may.
        let mut sends = [(0, WINDOW); 4];
        for id in 1..=4 {
            scene.take(OPEN, 0, id, &[]).unwrap();
        }
        while sends.iter().any(|(at, _)| *at < 300_000) {
            let n = chance.below(4);
            let (at, room) = &mut sends[n];
            let count = (1 + chance.below(WINDOW)).min(*room).min(300_000 - *at);
            let some = &all[n][*at..*at + count];
            (*at, *room) = (*at + count, *room - count);
            scene.take(DATA, 0, n as u16 + 1, some).unwrap();
            scene.0.pass_on(|to, some| {
                let count = chance.below(some.len() + 1);
                to.extend(&some[..count]);
                Some(count)
            });
            for message in scene.owed() {
                let [CREDIT, 0, 0, id, more @ ..] = &message[..] else {
                    panic!("{message:?}");
                };
                let more = u32::from_be_bytes(more.try_into().unwrap());
                sends[usize::from(*id) - 1].1 += more as usize;
            }
        }
        scene.pass_on();
        for (stream, all) in scene.0.iter_mut().zip(&all) {
            assert!(stream.to == *all);
        }
    }
}
