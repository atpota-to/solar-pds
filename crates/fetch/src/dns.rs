//! TXT records. The standard library finds a name's addresses and nothing
//! else, so this asks the system's name servers itself, by the rules of RFC
//! 1035.
//!
//! It is a stub: the server asked is one that finds answers for others, as
//! the ones in `/etc/resolv.conf` do. It asks over UDP, and over TCP when
//! an answer is too long for that. Anyone can send a packet over UDP that
//! claims to be from the server, so one is taken only if it came to the
//! port the system picked for this question alone, with the number the
//! question had, about the name asked. Even then nothing in it is trusted:
//! whoever owns the name wrote it.

use crate::Error;
use crate::deadline::{Timed, left, timed_out};
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6, TcpStream, UdpSocket};
use std::path::Path;
use std::time::{Duration, Instant};

/// Where the system names its name servers.
const RESOLV_CONF: &str = "/etc/resolv.conf";

/// The most of it that is read, which is far more than it says.
const MAX_CONF: u64 = 64 * 1024;

/// The most name servers asked, as many as the C library asks.
const MAX_SERVERS: usize = 3;

/// The longest one server is waited for before the next is asked. A server
/// that has to go and find the answer may need a second or two, and has it
/// by the time it is asked again.
const TRY: Duration = Duration::from_secs(3);

/// The largest answer asked for over UDP: what gets through any network in
/// one piece.
const UDP_SIZE: u16 = 1232;

/// How many packets that are not the answer are passed over before a server
/// is given up on. Someone guessing at the question's number gets this many
/// guesses out of 65,536, then has the port to guess again too.
const MAX_STRAYS: usize = 64;

/// The most records taken in an answer. A name with this many TXT records
/// is not one that says who it belongs to.
const MAX_RECORDS: usize = 128;

/// The most aliases followed from a name to its records.
const MAX_ALIASES: usize = 8;

/// The most times reading one name may jump to another place in the answer,
/// where the rest of it is written. Without a limit a name could lead round
/// in a circle.
const MAX_JUMPS: usize = 16;

/// The longest a name may be, as it is written in a question.
const MAX_NAME: usize = 255;

/// Where a question or an answer goes on after its fixed part.
const HEADER: usize = 12;

/// The kind of record that says a name is an alias of another.
const CNAME: u16 = 5;

/// The kind of record asked for.
const TXT: u16 = 16;

/// The class of every record on the internet.
const IN: u16 = 1;

/// The TXT records of a name, each as one string: empty if the name has
/// none or does not exist. A record that is not UTF-8 has the replacement
/// character where it is not.
///
/// The servers are asked in turn, and those that said nothing or failed
/// once more, until `deadline` or for eighteen seconds, whichever is
/// sooner. An error means that no server gave an answer, not that there are
/// no records.
pub fn txt(name: &str, deadline: Instant) -> Result<Vec<String>, Error> {
    ask(name, deadline, &servers(Path::new(RESOLV_CONF)))
}

/// The name servers a `resolv.conf` names, the first three, or the one on
/// this machine if it names none, as the C library has it.
fn servers(conf: &Path) -> Vec<SocketAddr> {
    let mut text = Vec::new();
    // One that cannot be read is one that names none.
    let _ = File::open(conf).and_then(|file| file.take(MAX_CONF).read_to_end(&mut text));
    let mut found: Vec<SocketAddr> = String::from_utf8_lossy(&text)
        .lines()
        .filter_map(server)
        .take(MAX_SERVERS)
        .collect();
    if found.is_empty() {
        found.push(SocketAddr::from((Ipv4Addr::LOCALHOST, 53)));
    }
    found
}

/// The address on a `nameserver` line. One on the local network may say
/// which of this machine's networks it is on, by number or by name, as in
/// `fe80::1%wlan0`.
fn server(line: &str) -> Option<SocketAddr> {
    let mut words = line.split_ascii_whitespace();
    if words.next()? != "nameserver" {
        return None;
    }
    let word = words.next()?;
    let (address, zone) = word.split_once('%').unwrap_or((word, "0"));
    Some(match address.parse().ok()? {
        IpAddr::V4(ip) => SocketAddr::from((ip, 53)),
        IpAddr::V6(ip) => SocketAddrV6::new(ip, 53, 0, zone_number(zone)?).into(),
    })
}

/// The number of one of this machine's networks, given that or its name.
fn zone_number(zone: &str) -> Option<u32> {
    zone.parse().ok().or_else(|| {
        let number = Path::new("/sys/class/net").join(zone).join("ifindex");
        std::fs::read_to_string(number).ok()?.trim().parse().ok()
    })
}

/// Asks each server in turn, then each once more, until one answers.
fn ask(name: &str, deadline: Instant, servers: &[SocketAddr]) -> Result<Vec<String>, Error> {
    let question = question(name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a name that can be looked up",
        )
    })?;
    let mut why = Error::Io(timed_out());
    let mut tries = servers.len() as u32 * 2;
    // The second time without saying that a long answer can be taken over
    // UDP, which a few old servers, and what stands in front of some, do
    // not understand.
    for long in [true, false] {
        for &server in servers {
            let Ok(left) = left(deadline) else {
                return Err(why);
            };
            let until = Instant::now() + (left / tries.max(1)).min(TRY);
            match ask_one(server, &question, long, until, texts) {
                Ok(texts) => return Ok(texts),
                Err(e) => why = e,
            }
            tries = tries.saturating_sub(1);
        }
    }
    Err(why)
}

/// Whether the name servers say that a name has no address, neither an IPv4 nor an IPv6 one.
/// Where nobody says so, in the few seconds that this takes at most, it may have one.
///
/// This is for ESP-IDF, where the standard library gives every lookup that failed the same
/// empty reason, and lwIP knows no more.
#[cfg(target_os = "espidf")]
pub(crate) fn has_no_address(name: &str) -> bool {
    lacks_address(name, Instant::now() + TRY, &servers(Path::new(RESOLV_CONF)))
}

#[cfg(any(test, target_os = "espidf"))]
fn lacks_address(name: &str, deadline: Instant, servers: &[SocketAddr]) -> bool {
    const A: u16 = 1;
    const AAAA: u16 = 28;
    let Some(question) = question(name) else {
        return false;
    };
    // The kind of record is the last of the question but for the class.
    let (named, _) = question.split_at(question.len().saturating_sub(4));
    [A, AAAA].iter().all(|kind| {
        let asked = [named, &kind.to_be_bytes(), &IN.to_be_bytes()].concat();
        let has = |answer: &[u8], question| has_record(answer, question, *kind);
        servers.iter().any(|server| {
            let share = left(deadline).unwrap_or_default() / servers.len().max(1) as u32;
            let until = Instant::now() + share;
            matches!(ask_one(*server, &asked, true, until, has), Ok(false))
        })
    })
}

/// Whether there is a record of this kind in an answer, whoever's it is: one of another name is
/// there only for an alias.
#[cfg(any(test, target_os = "espidf"))]
fn has_record(answer: &[u8], question: usize, kind: u16) -> Result<bool, Error> {
    match answer.get(3).map(|flags| flags & 15) {
        Some(0) => {}
        Some(3) => return Ok(false),
        _ => return Err(Error::Answer("the name server failed or refused")),
    }
    let mut at = HEADER + question;
    let mut next = || {
        name_at(answer, &mut at)?;
        let is_one = number(answer, at)? == kind && number(answer, at + 2)? == IN;
        at += 10 + usize::from(number(answer, at + 8)?);
        (at <= answer.len()).then_some(is_one)
    };
    (0..number(answer, 6).unwrap_or_default())
        .try_fold(false, |has, _| Some(has | next()?))
        .ok_or(Error::Answer("the name server's answer could not be read"))
}

/// The question part of a packet: the name, then that its TXT records are
/// wanted. `None` if it is not a name: labels of letters, digits, `-` and
/// `_`, 63 at most in each.
fn question(name: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(name.len().min(MAX_NAME) + 6);
    for label in name.split('.') {
        let length = u8::try_from(label.len()).ok()?;
        let fine = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        if !(1..=63).contains(&length) || !label.bytes().all(fine) {
            return None;
        }
        out.push(length);
        out.extend_from_slice(label.as_bytes());
        // The empty label that ends it is still to come.
        if out.len() >= MAX_NAME {
            return None;
        }
    }
    out.push(0);
    out.extend_from_slice(&TXT.to_be_bytes());
    out.extend_from_slice(&IN.to_be_bytes());
    Some(out)
}

/// A whole packet asking `question`, under a number nobody could guess.
fn packet(question: &[u8], long: bool) -> io::Result<Vec<u8>> {
    let mut number = [0u8; 2];
    getrandom::getrandom(&mut number)?;
    let mut out = Vec::with_capacity(HEADER + question.len() + 11);
    out.extend_from_slice(&number);
    // A question, to be followed up until there is an answer; one of them,
    // and no records but perhaps the one below.
    out.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, u8::from(long)]);
    out.extend_from_slice(question);
    if long {
        // RFC 6891's record, which says how long an answer can be.
        out.extend_from_slice(&[0, 0, 41]);
        out.extend_from_slice(&UDP_SIZE.to_be_bytes());
        out.extend_from_slice(&[0; 6]);
    }
    Ok(out)
}

/// Asks one server, once, waiting no longer than `until`. `read` is given its answer, and how
/// long the question was.
fn ask_one<T>(
    server: SocketAddr,
    question: &[u8],
    long: bool,
    until: Instant,
    read: impl Fn(&[u8], usize) -> Result<T, Error>,
) -> Result<T, Error> {
    let packet = packet(question, long)?;
    // A socket for this question alone, on a port the system picks. Being
    // connected, it is given only what comes from the server, and hears at
    // once if nothing listens there.
    let any = match server {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    let socket = UdpSocket::bind((any, 0))?;
    socket.connect(server)?;
    socket.send(&packet)?;
    let mut room = [0u8; 4096];
    for _ in 0..MAX_STRAYS {
        socket.set_read_timeout(Some(left(until)?))?;
        let length = match socket.recv(&mut room) {
            Ok(length) => length,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Err(timed_out().into()),
            Err(e) => return Err(e.into()),
        };
        let answer = room.get(..length).unwrap_or_default();
        if is_answer(answer, &packet, question) {
            return if is_cut_short(answer) {
                ask_over_tcp(server, &packet, question, until, read)
            } else {
                read(answer, question.len())
            };
        }
    }
    Err(Error::Answer("the name server sent other answers only"))
}

/// Asks the same over TCP, where an answer may be 65,535 bytes. Each packet
/// has its length in front of it.
fn ask_over_tcp<T>(
    server: SocketAddr,
    packet: &[u8],
    question: &[u8],
    until: Instant,
    read: impl Fn(&[u8], usize) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut stream = Timed {
        stream: TcpStream::connect_timeout(&server, left(until)?)?,
        io: TRY,
        deadline: Some(until),
        pace: None,
        begun: false,
    };
    let mut sent = (packet.len() as u16).to_be_bytes().to_vec();
    sent.extend_from_slice(packet);
    stream.write_all(&sent)?;
    let mut length = [0u8; 2];
    stream.read_exact(&mut length)?;
    let mut answer = vec![0u8; usize::from(u16::from_be_bytes(length))];
    stream.read_exact(&mut answer)?;
    if !is_answer(&answer, packet, question) || is_cut_short(&answer) {
        return Err(Error::Answer("the name server answered something else"));
    }
    read(&answer, question.len())
}

/// Whether `answer` is an answer, to the packet sent: the same number, and
/// the same question said back, perhaps in other letters' case.
fn is_answer(answer: &[u8], packet: &[u8], question: &[u8]) -> bool {
    let is_a_reply = answer.get(2).is_some_and(|flags| flags & 0xf8 == 0x80);
    // The bytes that are not letters are never taken for ones: a label's
    // length is 63 at most, and the letters begin at 65.
    let same_question = answer
        .get(HEADER..HEADER + question.len())
        .is_some_and(|said| said.eq_ignore_ascii_case(question));
    is_a_reply
        && answer.get(..2) == packet.get(..2)
        && number(answer, 4) == Some(1)
        && same_question
}

/// Whether an answer says that it was too long for the packet.
fn is_cut_short(answer: &[u8]) -> bool {
    answer.get(2).is_some_and(|flags| flags & 2 != 0)
}

/// The two-byte number at `at`.
fn number(packet: &[u8], at: usize) -> Option<u16> {
    let bytes = packet.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}

/// One record of an answer that is of use here.
struct Record<'a> {
    /// Whose it is, as [`name_at`] gives it.
    owner: Vec<u8>,
    /// [`TXT`] or [`CNAME`].
    kind: u16,
    /// Its data.
    data: &'a [u8],
    /// Where in the packet that begins, for a name in it, which may point
    /// back.
    at: usize,
}

/// The TXT records in an answer to a question of `question` bytes, for the
/// name asked or the one it is an alias of.
fn texts(answer: &[u8], question: usize) -> Result<Vec<String>, Error> {
    match answer.get(3).map(|flags| flags & 15) {
        Some(0) => {}
        // There is no such name.
        Some(3) => return Ok(Vec::new()),
        _ => return Err(Error::Answer("the name server failed or refused")),
    }
    records(answer, HEADER + question)
        .and_then(|records| follow(answer, &records))
        .ok_or(Error::Answer("the name server's answer could not be read"))
}

/// The records of use in an answer's first part, which begins at `at`. The
/// parts after it say where else to ask, and are not read.
fn records(answer: &[u8], mut at: usize) -> Option<Vec<Record<'_>>> {
    let count = usize::from(number(answer, 6)?);
    if count > MAX_RECORDS {
        return None;
    }
    let mut found = Vec::new();
    for _ in 0..count {
        let owner = name_at(answer, &mut at)?;
        let kind = number(answer, at)?;
        let class = number(answer, at + 2)?;
        // Four bytes between them say how long it may be kept.
        let length = usize::from(number(answer, at + 8)?);
        at += 10;
        let data = answer.get(at..at + length)?;
        if class == IN && (kind == TXT || kind == CNAME) {
            found.push(Record {
                owner,
                kind,
                data,
                at,
            });
        }
        at += length;
    }
    Some(found)
}

/// The texts of the name asked, or of the one its aliases lead to, as far
/// as these records say.
fn follow(answer: &[u8], records: &[Record<'_>]) -> Option<Vec<String>> {
    let mut at = HEADER;
    let mut wanted = name_at(answer, &mut at)?;
    for _ in 0..=MAX_ALIASES {
        let mut texts = Vec::new();
        let mut alias = None;
        for record in records.iter().filter(|record| record.owner == wanted) {
            if record.kind == TXT {
                texts.push(text(record.data)?);
            } else {
                let mut at = record.at;
                alias = Some(name_at(answer, &mut at)?);
            }
        }
        match alias {
            Some(alias) if texts.is_empty() => wanted = alias,
            _ => return Some(texts),
        }
    }
    None
}

/// The name written at `at`, in lowercase, its labels each with its length
/// in front; `at` is moved past it. The end of a name may be written as a
/// pointer to where the same ending is written already.
fn name_at(packet: &[u8], at: &mut usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut from = *at;
    let mut jumps = 0;
    loop {
        let length = usize::from(*packet.get(from)?);
        match length {
            0 => {
                if jumps == 0 {
                    *at = from + 1;
                }
                return Some(out);
            }
            1..=63 => {
                let label = packet.get(from..from + 1 + length)?;
                out.extend(label.iter().map(u8::to_ascii_lowercase));
                if out.len() >= MAX_NAME {
                    return None;
                }
                from += 1 + length;
            }
            // Two bits that say it is a pointer, and fourteen that say
            // where to.
            0xc0..=0xff => {
                if jumps == 0 {
                    *at = from + 2;
                }
                jumps += 1;
                if jumps > MAX_JUMPS {
                    return None;
                }
                from = usize::from(number(packet, from)? & 0x3fff);
            }
            _ => return None,
        }
    }
}

/// What a TXT record says: one or more pieces of at most 255 bytes, each
/// with its length in front, that belong together.
fn text(mut data: &[u8]) -> Option<String> {
    let mut whole = Vec::with_capacity(data.len());
    while let Some((&length, rest)) = data.split_first() {
        let (piece, rest) = rest.split_at_checked(usize::from(length))?;
        whole.extend_from_slice(piece);
        data = rest;
    }
    Some(String::from_utf8_lossy(&whole).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread::spawn;

    fn hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text
            .chars()
            .filter_map(|c| c.to_digit(16))
            .map(|d| d as u8)
            .collect();
        digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect()
    }

    // Three answers written by another DNS library, dnspython 2.9.2, on 22
    // December 2026, with made-up records.

    /// `_lexicon.bsky.app`, with one record.
    const ONE: &str = "123481800001000100000001085f6c657869636f6e0462736b79036170700000100001c0
        0c001000010000012c0025246469643d6469643a706c633a347634793572336c77736274
        6d737868696c65326c6a616300002904d0000000000000";

    /// `_Lexicon.shop.example.com`, an alias of `_lexicon.Example.com`, an
    /// alias of `names.example.net`, which has two records, one of them in
    /// two pieces. A record of the name's server follows.
    const ALIASES: &str = "123481800001000400010001085f4c657869636f6e0473686f70076578616d706c650363
        6f6d0000100001c00c000500010000012c000b085f6c657869636f6ec01ac03700050001
        0000012c0013056e616d6573076578616d706c65036e657400c04e001000010000003c00
        0807616e6f74686572c04e001000010000003c00190c6469643d6469643a7765623a0b65
        78616d706c652e636f6dc054000200010000003c0005026e73c05400002904d000000000
        0000";

    /// `_lexicon.example.org`, which does not exist.
    const NO_SUCH_NAME: &str =
        "123481830001000000010001085f6c657869636f6e076578616d706c65036f7267000010
        0001c015000600010000003c0020026e73c01504726f6f74c01500000001000000020000
        0003000000040000000500002904d0000000000000";

    /// What this file reads in an answer to a question about `name`.
    fn read(answer: &[u8], name: &str) -> Result<Vec<String>, Error> {
        let question = question(name).unwrap();
        assert!(is_answer(answer, &[0x12, 0x34], &question), "{name}");
        texts(answer, question.len())
    }

    /// A record: its owner, as written in the packet, its kind, its data.
    type Raw<'a> = (&'a [u8], u16, &'a [u8]);

    /// The name the question is about, by a pointer to it.
    const ASKED: &[u8] = &[0xc0, 12];

    /// An answer to `packet`, in the fewest bytes that make one.
    fn reply(packet: &[u8], rcode: u8, records: &[Raw]) -> Vec<u8> {
        let mut end = HEADER;
        while packet[end] != 0 {
            end += 1 + usize::from(packet[end]);
        }
        let mut out = packet[..2].to_vec();
        out.extend([0x81, 0x80 | rcode, 0, 1]);
        out.extend((records.len() as u16).to_be_bytes());
        out.extend([0, 0, 0, 0]);
        out.extend(&packet[HEADER..end + 5]);
        for (owner, kind, data) in records {
            out.extend(*owner);
            out.extend(kind.to_be_bytes());
            out.extend([0, 1, 0, 0, 0, 60]);
            out.extend((data.len() as u16).to_be_bytes());
            out.extend(*data);
        }
        out
    }

    /// One piece of a TXT record.
    fn piece(text: &str) -> Vec<u8> {
        let mut out = vec![text.len() as u8];
        out.extend(text.as_bytes());
        out
    }

    /// A packet asking about `name`, numbered 0x1234.
    fn asking(name: &str) -> Vec<u8> {
        let mut packet = packet(&question(name).unwrap(), true).unwrap();
        packet[..2].copy_from_slice(&[0x12, 0x34]);
        packet
    }

    #[test]
    fn a_question_is_written_as_the_rfcs_have_it() {
        let packet = asking("_lexicon.bsky.app");
        assert_eq!(
            packet,
            hex("1234 0100 0001 0000 0000 0001
                 08 5f6c657869636f6e 04 62736b79 03 617070 00 0010 0001
                 00 0029 04d0 00000000 0000")
        );
        let plain = super::packet(&question("a.b").unwrap(), false).unwrap();
        assert_eq!(
            plain[2..],
            hex("0100 0001 0000 0000 0000 01 61 01 62 00 0010 0001")
        );
    }

    #[test]
    fn a_name_is_asked_about_only_if_it_is_one() {
        let label = "a".repeat(63);
        // 253 characters is the most, which is 255 bytes in a packet.
        let longest = format!("{label}.{label}.{label}.{}", "a".repeat(61));
        for good in [
            "a",
            "_lexicon.example.com",
            "xn--bcher-kva.example",
            &label,
            &longest,
        ] {
            assert!(question(good).is_some(), "{good}");
        }
        assert_eq!(question(&longest).unwrap().len(), MAX_NAME + 4);
        let long_label = "a".repeat(64);
        let too_long = format!("{longest}a");
        let far_too_long = "a.".repeat(1 << 20);
        for bad in [
            "",
            ".",
            "a.",
            ".a",
            "a..b",
            "a b",
            "a\0b",
            "b\u{fc}cher.example",
            &long_label,
            &too_long,
            &far_too_long,
        ] {
            assert!(question(bad).is_none(), "{bad:.80}");
        }
        let e = ask("a..b", Instant::now() + TRY, &[]).unwrap_err();
        assert!(matches!(e, Error::Io(e) if e.kind() == io::ErrorKind::InvalidInput));
    }

    #[test]
    fn answers_another_library_wrote_are_read() {
        assert_eq!(
            read(&hex(ONE), "_lexicon.bsky.app").unwrap(),
            ["did=did:plc:4v4y5r3lwsbtmsxhile2ljac"]
        );
        assert_eq!(
            read(&hex(ALIASES), "_lexicon.shop.example.com").unwrap(),
            ["another", "did=did:web:example.com"]
        );
        let none = read(&hex(NO_SUCH_NAME), "_lexicon.example.org").unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn only_records_of_the_name_asked_count() {
        let packet = asking("a.example.com");
        let other = b"\x01b\xc0\x0e".as_slice();
        let (mine, theirs) = (piece("mine"), piece("theirs"));
        let answer = reply(
            &packet,
            0,
            &[
                (other, TXT, &theirs),
                (ASKED, 1, &[1, 2, 3, 4]),
                (ASKED, TXT, &mine),
            ],
        );
        assert_eq!(read(&answer, "a.example.com").unwrap(), ["mine"]);
        // A record of another class is not the internet's.
        let mut answer = reply(&packet, 0, &[(ASKED, TXT, &mine)]);
        let class = answer.len() - mine.len() - 7;
        assert_eq!(answer[class], 1);
        answer[class] = 3;
        assert!(read(&answer, "a.example.com").unwrap().is_empty());
        // An alias that these records do not follow up.
        let answer = reply(&packet, 0, &[(ASKED, CNAME, other)]);
        assert!(read(&answer, "a.example.com").unwrap().is_empty());
    }

    #[test]
    fn a_record_in_pieces_is_one_text() {
        let packet = asking("a.example.com");
        let mut data = piece(&"x".repeat(255));
        data.extend(piece("y"));
        data.extend(piece(""));
        data.extend(piece("z"));
        let answer = reply(
            &packet,
            0,
            &[(ASKED, TXT, &data), (ASKED, TXT, &[2, b'a', 0xff])],
        );
        assert_eq!(
            read(&answer, "a.example.com").unwrap(),
            [format!("{}yz", "x".repeat(255)), "a\u{fffd}".into()]
        );
        // One whose piece says it is longer than the record.
        let answer = reply(&packet, 0, &[(ASKED, TXT, &[2, b'a'])]);
        assert!(matches!(
            read(&answer, "a.example.com"),
            Err(Error::Answer(_))
        ));
    }

    #[test]
    fn a_chain_of_aliases_is_followed_so_far_and_no_further() {
        let packet = asking("0.example.com");
        let label = |i: usize| vec![1, b'a' + i as u8, 0xc0, 14];
        let hello = piece("hello");
        for (aliases, good) in [(MAX_ALIASES, true), (MAX_ALIASES + 1, false)] {
            let names: Vec<_> = (0..aliases).map(label).collect();
            let mut records: Vec<Raw> = vec![(ASKED, CNAME, &names[0])];
            for pair in names.windows(2) {
                records.push((&pair[0], CNAME, &pair[1]));
            }
            records.push((names.last().unwrap(), TXT, &hello));
            // The order they come in does not matter.
            records.reverse();
            let got = read(&reply(&packet, 0, &records), "0.example.com");
            if good {
                assert_eq!(got.unwrap(), ["hello"]);
            } else {
                assert!(matches!(got, Err(Error::Answer(_))), "{got:?}");
            }
        }
        // An alias of itself.
        let answer = reply(&packet, 0, &[(ASKED, CNAME, ASKED)]);
        assert!(matches!(
            read(&answer, "0.example.com"),
            Err(Error::Answer(_))
        ));
    }

    #[test]
    fn names_that_lead_nowhere_or_round_in_a_circle_are_refused() {
        let packet = asking("a.example.com");
        let here = packet.len() - 11;
        let itself = [0xc0, here as u8];
        let hello = piece("hello");
        for owner in [
            &itself[..],
            // Past the end, and one byte short of a pointer.
            &[0xff, 0xff],
            // The two kinds of label that are not used.
            &[0x40, 1, 2, 3],
            &[0x80, 1, 2, 3],
        ] {
            let answer = reply(&packet, 0, &[(owner, TXT, &hello)]);
            let got = read(&answer, "a.example.com");
            assert!(matches!(got, Err(Error::Answer(_))), "{owner:?}: {got:?}");
        }
        // A name longer than a name can be, made of pointers to labels
        // written once.
        let mut long = Vec::new();
        for _ in 0..4 {
            long.push(63);
            long.extend([b'a'; 63]);
        }
        long.push(0);
        let answer = reply(&packet, 0, &[(&long, TXT, &hello)]);
        assert!(matches!(
            read(&answer, "a.example.com"),
            Err(Error::Answer(_))
        ));
    }

    #[test]
    fn what_is_not_the_answer_to_the_question_is_told_apart() {
        let packet = asking("a.example.com");
        let question = question("a.example.com").unwrap();
        let good = reply(&packet, 0, &[]);
        assert!(is_answer(&good, &packet, &question));
        let mut shouted = good.clone();
        shouted.make_ascii_uppercase();
        assert!(is_answer(&shouted, &packet, &question));
        // Its number, both bytes; a question and not an answer; another
        // kind of question; more questions than one, and none; the name;
        // the kind of record; the class.
        for (at, to) in [
            (0, 0x13),
            (1, 0x35),
            (2, 0x01),
            (2, 0x89),
            (5, 2),
            (5, 0),
            (4, 1),
            (13, b'b'),
            (28, 1),
            (30, 3),
        ] {
            let mut bad = good.clone();
            assert_ne!(bad[at], to);
            bad[at] = to;
            assert!(!is_answer(&bad, &packet, &question), "{at}");
        }
        for end in 0..good.len() {
            assert!(!is_answer(&good[..end], &packet, &question), "{end}");
        }
        assert!(!is_answer(&packet, &packet, &question));
    }

    /// Numbers that look random and are the same each time.
    struct Mixer(u64);

    impl Mixer {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16) as usize % n
        }
    }

    #[test]
    fn answers_changed_at_random_are_read_or_refused_and_nothing_worse() {
        let mut mixer = Mixer(0x9e37_79b9_7f4a_7c15);
        let seeds: Vec<(Vec<u8>, usize)> = [
            (ONE, "_lexicon.bsky.app"),
            (ALIASES, "_lexicon.shop.example.com"),
            (NO_SUCH_NAME, "_lexicon.example.org"),
        ]
        .map(|(answer, name)| (hex(answer), question(name).unwrap().len()))
        .into();
        let began = Instant::now();
        let (mut read, mut refused) = (0, 0);
        for _ in 0..60_000 {
            let (seed, question) = &seeds[mixer.below(seeds.len())];
            let mut answer = seed.clone();
            for _ in 0..1 + mixer.below(6) {
                let at = mixer.below(answer.len());
                match mixer.below(6) {
                    0 => answer[at] = mixer.below(256) as u8,
                    1 => answer[at] ^= 1 << mixer.below(8),
                    // Pointers, which are what can go wrong, to anywhere
                    // near.
                    2 if at + 1 < answer.len() => {
                        answer[at] = 0xc0;
                        answer[at + 1] = mixer.below(answer.len()) as u8;
                    }
                    3 => answer.truncate(at.max(1)),
                    4 => answer.insert(at, mixer.below(256) as u8),
                    _ => {
                        let more = answer[at..].to_vec();
                        answer.extend(more);
                    }
                }
            }
            match texts(&answer, *question) {
                Ok(texts) => {
                    // Never more than was sent, but for the replacement
                    // character, which is three bytes in place of one.
                    let size: usize = texts.iter().map(String::len).sum();
                    assert!(size <= 3 * answer.len());
                    read += 1;
                }
                Err(Error::Answer(_)) => refused += 1,
                Err(other) => panic!("{other:?}"),
            }
        }
        // Both happen, or the changes test nothing.
        assert!(read > 5_000 && refused > 5_000, "{read} {refused}");
        assert!(began.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn the_worst_answer_that_fits_in_a_packet_is_soon_done_with() {
        // As many records as are taken, each owned by a name that jumps as
        // often as it may between labels as long as they may be, all of
        // them aliases, in the largest packet there is.
        let packet = asking("a.example.com");
        let mut data = vec![0u8; 400];
        let base = reply(&packet, 0, &[(ASKED, CNAME, ASKED)]).len();
        // Labels of 14 characters, each with a pointer to the one before.
        let mut before = 12u16;
        for i in 0..MAX_JUMPS - 2 {
            let at = i * 17;
            data[at] = 14;
            data[at + 1..at + 15].fill(b'a');
            data[at + 15..at + 17].copy_from_slice(&(0xc000 | before).to_be_bytes());
            before = (base - 2 + at) as u16;
        }
        let owner = (0xc000 | before).to_be_bytes();
        let mut records: Vec<Raw> = vec![(ASKED, 1, &data)];
        while records.len() < MAX_RECORDS {
            records.push((&owner, CNAME, &owner));
        }
        let mut answer = reply(&packet, 0, &records);
        let end = HEADER + question("a.example.com").unwrap().len();
        let found = super::records(&answer, end).unwrap();
        assert_eq!(found.len(), MAX_RECORDS - 1);
        assert_eq!(found[0].owner.len(), 14 * 15 + 14);
        answer.resize(65_535, 0);
        let began = Instant::now();
        for _ in 0..100 {
            assert!(read(&answer, "a.example.com").unwrap().is_empty());
        }
        assert!(began.elapsed() < Duration::from_secs(20));
        // One record more than are taken, and as many as can be said.
        records.push((&owner, CNAME, &owner));
        let more = reply(&packet, 0, &records);
        assert!(read(&more, "a.example.com").is_err());
        answer[6..8].fill(0xff);
        assert!(read(&answer, "a.example.com").is_err());
    }

    #[test]
    fn the_first_three_name_servers_of_the_file_are_asked() {
        let path = std::env::temp_dir().join(format!("solarpds-fetch-{}.conf", std::process::id()));
        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            let found: Vec<String> = servers(&path).iter().map(SocketAddr::to_string).collect();
            found
        };
        assert_eq!(
            read(
                "# nameserver 192.0.2.9\n; nameserver 192.0.2.8\nsearch home\n\
                 nameserver 127.0.0.53\nnameserver\t2001:db8::1 \r\n\
                 nameserver not.an.address\nnameserver\nnameservers 192.0.2.7\n\
                 options edns0 trust-ad\nnameserver fe80::1%2\nnameserver 192.0.2.4\n"
            ),
            ["127.0.0.53:53", "[2001:db8::1]:53", "[fe80::1%2]:53"]
        );
        assert_eq!(
            read("nameserver fe80::1%no-such-network\n"),
            ["127.0.0.1:53"]
        );
        // The loopback network is the first on any Linux.
        if Path::new("/sys/class/net/lo/ifindex").exists() {
            assert_eq!(read("nameserver fe80::1%lo\n"), ["[fe80::1%1]:53"]);
        }
        assert_eq!(read(""), ["127.0.0.1:53"]);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(servers(&path), [SocketAddr::from(([127, 0, 0, 1], 53))]);
    }

    /// The questions a name server was sent.
    type Asked = Arc<Mutex<Vec<Vec<u8>>>>;

    /// A name server on this machine that sends, for the question whose
    /// turn it is, the packets `answers` gives.
    fn name_server(
        answers: impl Fn(usize, &[u8]) -> Vec<Vec<u8>> + Send + 'static,
    ) -> (SocketAddr, Asked) {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        let asked = Asked::default();
        let list = asked.clone();
        spawn(move || {
            let mut room = [0u8; 2048];
            loop {
                let (length, from) = socket.recv_from(&mut room).unwrap();
                let packet = &room[..length];
                let turn = {
                    let mut list = list.lock().unwrap();
                    list.push(packet.to_vec());
                    list.len() - 1
                };
                for answer in answers(turn, packet) {
                    socket.send_to(&answer, from).unwrap();
                }
            }
        });
        (address, asked)
    }

    /// One that has a record saying `text`.
    fn that_says(text: &'static str) -> (SocketAddr, Asked) {
        name_server(move |_, packet| vec![reply(packet, 0, &[(ASKED, TXT, &piece(text))])])
    }

    fn soon(millis: u64) -> Instant {
        Instant::now() + Duration::from_millis(millis)
    }

    #[test]
    fn packets_that_are_not_the_answer_are_passed_over() {
        let (server, asked) = name_server(|_, packet| {
            let good = reply(packet, 0, &[(ASKED, TXT, &piece("good"))]);
            let bad = reply(packet, 0, &[(ASKED, TXT, &piece("bad"))]);
            let mut number = bad.clone();
            number[0] ^= 1;
            let mut name = bad.clone();
            name[13] = b'z';
            let mut question = bad.clone();
            question[2] &= 0x7f;
            let mut shouted = good.clone();
            shouted[HEADER..HEADER + 15].make_ascii_uppercase();
            vec![
                number,
                name,
                question,
                vec![],
                bad[..20].to_vec(),
                shouted,
                bad,
            ]
        });
        let got = ask("a.example.com", soon(20_000), &[server]).unwrap();
        assert_eq!(got, ["good"]);
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_flood_of_packets_that_are_not_the_answer_ends_the_try() {
        let (server, asked) = name_server(|turn, packet| {
            let mut wrong = reply(packet, 0, &[]);
            wrong[0] ^= 1;
            let mut all = vec![wrong; if turn == 0 { MAX_STRAYS } else { 0 }];
            all.push(reply(packet, 0, &[(ASKED, TXT, &piece("good"))]));
            all
        });
        let got = ask("a.example.com", soon(20_000), &[server]).unwrap();
        assert_eq!(got, ["good"]);
        // The first question's answer came too late to be read.
        assert_eq!(asked.lock().unwrap().len(), 2);
    }

    #[test]
    fn no_such_name_and_no_records_both_give_an_empty_list() {
        for rcode in [0, 3] {
            let (server, _) = name_server(move |_, packet| vec![reply(packet, rcode, &[])]);
            let (other, asked) = that_says("not asked");
            let got = ask("a.example.com", soon(20_000), &[server, other]).unwrap();
            assert!(got.is_empty());
            assert!(asked.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn a_server_that_fails_or_refuses_is_passed_over_for_the_next() {
        for rcode in [2, 5] {
            let (server, _) = name_server(move |_, packet| vec![reply(packet, rcode, &[])]);
            let (other, _) = that_says("hello");
            let got = ask("a.example.com", soon(20_000), &[server, other]).unwrap();
            assert_eq!(got, ["hello"]);
            // With nowhere else to go it is asked once more, and that is all.
            let (server, asked) = name_server(move |_, packet| vec![reply(packet, rcode, &[])]);
            let got = ask("a.example.com", soon(20_000), &[server]);
            assert!(matches!(got, Err(Error::Answer(_))), "{got:?}");
            assert_eq!(asked.lock().unwrap().len(), 2);
        }
    }

    #[test]
    fn a_malformed_answer_is_passed_over_for_the_next() {
        let (server, _) = name_server(|_, packet| vec![reply(packet, 0, &[(ASKED, TXT, &[9])])]);
        let (other, _) = that_says("hello");
        let got = ask("a.example.com", soon(20_000), &[server, other]).unwrap();
        assert_eq!(got, ["hello"]);
    }

    #[test]
    fn where_nothing_listens_the_next_is_asked_at_once() {
        // A port that was free a moment ago.
        let closed = UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let (other, _) = that_says("hello");
        let began = Instant::now();
        let got = ask("a.example.com", soon(60_000), &[closed, other]).unwrap();
        assert_eq!(got, ["hello"]);
        assert!(began.elapsed() < TRY);
    }

    #[test]
    fn a_silent_server_is_left_for_the_next_and_a_lost_packet_is_sent_again() {
        let (silent, _) = name_server(|_, _| Vec::new());
        let (other, _) = that_says("hello");
        let got = ask("a.example.com", soon(4_000), &[silent, other]).unwrap();
        assert_eq!(got, ["hello"]);

        let (server, asked) = name_server(|turn, packet| match turn {
            0 => Vec::new(),
            _ => vec![reply(packet, 0, &[(ASKED, TXT, &piece("hello"))])],
        });
        let got = ask("a.example.com", soon(4_000), &[server]).unwrap();
        assert_eq!(got, ["hello"]);
        let asked = asked.lock().unwrap();
        // The second time without the record that some do not understand.
        assert_eq!(asked.len(), 2);
        assert_eq!((asked[0][11], asked[1][11]), (1, 0));
        assert_eq!(asked[0].len(), asked[1].len() + 11);
    }

    #[test]
    fn a_name_has_no_address_only_if_a_server_says_so() {
        // What there is for each of the two kinds of address.
        let says = |v4: u8, v6: u8, records: bool| {
            name_server(move |_, packet| {
                let kind = packet[HEADER + 15 + 1];
                assert!(kind == 1 || kind == 28, "{kind}");
                let other = b"\x01b\xc0\x0e".as_slice();
                let alias: Raw = (ASKED, CNAME, other);
                let (rcode, address): (_, Raw) = match kind {
                    1 => (v4, (other, 1, &[192, 0, 2, 1])),
                    _ => (v6, (other, 28, &[0x20; 16])),
                };
                let has = records && rcode == 0;
                let all = if has {
                    vec![alias, address]
                } else {
                    vec![alias]
                };
                vec![reply(packet, rcode, &all)]
            })
            .0
        };
        let lacks = |servers: &[SocketAddr]| lacks_address("a.example.com", soon(3_000), servers);
        // There is no such name, or there is one and only an alias that leads to nothing.
        assert!(lacks(&[says(3, 3, false)]));
        assert!(lacks(&[says(0, 0, false)]));
        // One of the two kinds is enough to have one.
        assert!(!lacks(&[says(0, 0, true)]));
        assert!(!lacks(&[says(0, 3, true)]));
        assert!(!lacks(&[says(3, 0, true)]));
        // A server that fails or is silent says nothing, and another one can.
        assert!(!lacks(&[says(2, 2, false)]));
        assert!(!lacks(&[says(3, 2, false)]));
        let silent = name_server(|_, _| Vec::new()).0;
        assert!(!lacks(&[silent]));
        assert!(lacks(&[silent, says(3, 3, false)]));
        assert!(!lacks(&[]));
        // Nor is anything said of what is no name, or of an answer that cannot be read.
        assert!(!lacks_address("a..b", soon(3_000), &[says(3, 3, false)]));
        let short = name_server(|_, packet| vec![reply(packet, 0, &[(ASKED, 1, &[])])]);
        assert!(!lacks(&[short.0]));
        let cut = name_server(|_, packet| {
            let mut answer = reply(packet, 0, &[(ASKED, 16, &[1, 2, 3])]);
            answer.truncate(answer.len() - 1);
            vec![answer]
        });
        assert!(!lacks(&[cut.0]));
    }

    #[test]
    fn servers_that_all_say_nothing_are_given_up_on_by_the_deadline() {
        let silent = || name_server(|_, _| Vec::new()).0;
        let began = Instant::now();
        let got = ask("a.example.com", soon(600), &[silent(), silent(), silent()]);
        let took = began.elapsed();
        assert!(
            matches!(&got, Err(Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{got:?}"
        );
        assert!(took >= Duration::from_millis(500), "{took:?}");
        assert!(took < Duration::from_secs(10), "{took:?}");
        let got = ask("a.example.com", Instant::now(), &[silent()]);
        assert!(
            matches!(&got, Err(Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{got:?}"
        );
    }

    /// A name server whose answers do not fit over UDP, and which over TCP
    /// does `tcp`, given the connection and the packet.
    fn with_long_answers(tcp: fn(&mut TcpStream, &[u8])) -> SocketAddr {
        // The same port for both, which may be taken for the second.
        let (udp, listener) = loop {
            let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
            if let Ok(listener) = TcpListener::bind(udp.local_addr().unwrap()) {
                break (udp, listener);
            }
        };
        let address = udp.local_addr().unwrap();
        spawn(move || {
            let mut room = [0u8; 2048];
            loop {
                let (length, from) = udp.recv_from(&mut room).unwrap();
                // What fitted, which is not to be taken for the whole.
                let mut answer = reply(&room[..length], 0, &[(ASKED, TXT, &piece("some"))]);
                answer[2] |= 2;
                udp.send_to(&answer, from).unwrap();
            }
        });
        spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut length = [0u8; 2];
                stream.read_exact(&mut length).unwrap();
                let mut packet = vec![0u8; usize::from(u16::from_be_bytes(length))];
                stream.read_exact(&mut packet).unwrap();
                tcp(&mut stream, &packet);
            }
        });
        address
    }

    /// An answer of 100 records of 200 bytes, with its length in front.
    fn long_answer(packet: &[u8]) -> Vec<u8> {
        let data = piece(&"x".repeat(199));
        let answer = reply(packet, 0, &vec![(ASKED, TXT, data.as_slice()); 100]);
        let mut out = (answer.len() as u16).to_be_bytes().to_vec();
        out.extend(answer);
        out
    }

    #[test]
    fn an_answer_too_long_for_udp_is_asked_for_over_tcp() {
        let server = with_long_answers(|stream, packet| {
            // In two parts, the first of them ending within the length.
            let answer = long_answer(packet);
            stream.write_all(&answer[..1]).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            stream.write_all(&answer[1..]).unwrap();
        });
        let got = ask("a.example.com", soon(20_000), &[server]).unwrap();
        assert_eq!(got, vec!["x".repeat(199); 100]);
    }

    #[test]
    fn a_bad_answer_over_tcp_is_passed_over_for_the_next() {
        let bad: [fn(&mut TcpStream, &[u8]); 4] = [
            // Closed with nothing said, or partway.
            |_, _| {},
            |stream, packet| stream.write_all(&long_answer(packet)[..500]).unwrap(),
            // To another question, and cut short again.
            |stream, packet| {
                let mut answer = long_answer(packet);
                answer[2] ^= 1;
                stream.write_all(&answer).unwrap();
            },
            |stream, packet| {
                let mut answer = long_answer(packet);
                answer[4] |= 2;
                stream.write_all(&answer).unwrap();
            },
        ];
        for tcp in bad {
            let (other, _) = that_says("hello");
            let servers = [with_long_answers(tcp), other];
            let got = ask("a.example.com", soon(20_000), &servers).unwrap();
            assert_eq!(got, ["hello"]);
        }
    }

    #[test]
    fn an_answer_over_tcp_a_byte_at_a_time_is_given_up_on_by_the_deadline() {
        let server = with_long_answers(|stream, packet| {
            for byte in long_answer(packet) {
                if stream.write_all(&[byte]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let began = Instant::now();
        let got = ask("a.example.com", soon(600), &[server]);
        assert!(
            matches!(&got, Err(Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{got:?}"
        );
        assert!(began.elapsed() < Duration::from_secs(10));
    }
}
