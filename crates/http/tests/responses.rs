//! Writing response heads, chunks and dates.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_http::{
    Head, Length, begin_chunk, end_chunk, http_date, write_chunk, write_head, write_last_chunk,
};

fn head(head: &Head<'_>) -> String {
    let mut out = Vec::new();
    assert!(write_head(&mut out, head));
    String::from_utf8(out).unwrap()
}

const PLAIN: Head<'static> = Head {
    status: 200,
    length: Length::Known(0),
    keep_alive: true,
    date: None,
    headers: &[],
};

#[test]
fn heads_are_written_exactly() {
    assert_eq!(head(&PLAIN), "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
    assert_eq!(
        head(&Head {
            status: 400,
            length: Length::Known(18_446_744_073_709_551_615),
            keep_alive: false,
            date: Some(784_111_777),
            headers: &[("content-type", "application/json"), ("x-a", "b c\td")],
        }),
        "HTTP/1.1 400 Bad Request\r\n\
         date: Sun, 06 Nov 1994 08:49:37 GMT\r\n\
         content-type: application/json\r\n\
         x-a: b c\td\r\n\
         content-length: 18446744073709551615\r\n\
         connection: close\r\n\r\n"
    );
    assert_eq!(
        head(&Head {
            length: Length::Chunked,
            ..PLAIN
        }),
        "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n"
    );
    // A body that ends when the connection does cannot leave it open.
    assert_eq!(
        head(&Head {
            length: Length::UntilClose,
            ..PLAIN
        }),
        "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n"
    );
    assert_eq!(
        head(&Head {
            status: 204,
            length: Length::Absent,
            ..PLAIN
        }),
        "HTTP/1.1 204 No Content\r\n\r\n"
    );
    // A status with no phrase of its own still makes a valid line.
    assert_eq!(
        head(&Head {
            status: 299,
            ..PLAIN
        }),
        "HTTP/1.1 299 \r\ncontent-length: 0\r\n\r\n"
    );
}

/// A header that could end the line would let its author write the rest of
/// the response. Nothing is written at all.
#[test]
fn headers_that_could_break_out_are_refused() {
    for (name, value) in [
        ("x", "a\r\nset-cookie: b"),
        ("x", "a\nb"),
        ("x", "a\rb"),
        ("x", "a\0b"),
        ("x", "caf\u{e9}"),
        ("x", "\x7f"),
        ("x y", "a"),
        ("x:", "a"),
        ("x\r\n", "a"),
        ("", "a"),
    ] {
        let mut out = b"before".to_vec();
        let refused = !write_head(
            &mut out,
            &Head {
                headers: &[("ok", "ok"), (name, value)],
                ..PLAIN
            },
        );
        assert!(refused, "{name:?}: {value:?}");
        assert_eq!(out, b"before");
    }
    for status in [0, 99, 1000, u16::MAX] {
        assert!(!write_head(&mut Vec::new(), &Head { status, ..PLAIN }));
    }
}

/// Reads a chunked body back, the plain way.
fn unchunk(mut bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line = bytes.windows(2).position(|w| w == b"\r\n").unwrap();
        let size = usize::from_str_radix(std::str::from_utf8(&bytes[..line]).unwrap(), 16).unwrap();
        bytes = &bytes[line + 2..];
        if size == 0 {
            assert_eq!(bytes, b"\r\n");
            return out;
        }
        out.extend_from_slice(&bytes[..size]);
        assert_eq!(&bytes[size..size + 2], b"\r\n");
        bytes = &bytes[size + 2..];
    }
}

#[test]
fn chunks() {
    let mut out = Vec::new();
    write_chunk(&mut out, b"hello");
    assert_eq!(out, b"5\r\nhello\r\n");
    // An empty chunk would end the body, so it is not written.
    write_chunk(&mut out, b"");
    assert_eq!(out, b"5\r\nhello\r\n");
    write_last_chunk(&mut out);
    assert_eq!(out, b"5\r\nhello\r\n0\r\n\r\n");

    let mut out = Vec::new();
    let mut all = Vec::new();
    for len in [
        1usize, 9, 10, 15, 16, 17, 255, 256, 4095, 4096, 65_536, 1_000_000,
    ] {
        let data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
        write_chunk(&mut out, &data);
        all.extend_from_slice(&data);
    }
    write_last_chunk(&mut out);
    assert_eq!(unchunk(&out), all);
}

/// A chunk filled in place reads back the same as one written whole.
#[test]
fn chunks_filled_in_place() {
    let mut out = b"head".to_vec();
    let mut all = Vec::new();
    for len in [1usize, 15, 16, 255, 4096, 70_000] {
        let data: Vec<u8> = (0..len).map(|i| (i * 7 % 253) as u8).collect();
        let at = begin_chunk(&mut out);
        out.extend_from_slice(&data);
        assert!(end_chunk(&mut out, at));
        all.extend_from_slice(&data);
        // Nothing added: nothing written, or the body would end here.
        let before = out.clone();
        let at = begin_chunk(&mut out);
        assert!(end_chunk(&mut out, at));
        assert_eq!(out, before);
    }
    write_last_chunk(&mut out);
    assert_eq!(unchunk(&out[4..]), all);
    assert_eq!(&out[..4], b"head");

    // A place where no chunk was begun: past the end, or anywhere inside the
    // buffer but the one place.
    let mut out = b"short".to_vec();
    assert!(!end_chunk(&mut out, 0));
    assert!(!end_chunk(&mut out, usize::MAX));
    assert_eq!(out, b"short");
    let mut out = b"a head of some length".to_vec();
    let at = begin_chunk(&mut out);
    out.extend_from_slice(b"some data that runs on for a while");
    let before = out.clone();
    for wrong in (0..out.len()).filter(|&i| i != at) {
        assert!(!end_chunk(&mut out, wrong), "{wrong}");
        assert_eq!(out, before, "{wrong}");
    }
    assert!(end_chunk(&mut out, at));
}

fn date(seconds: u64) -> String {
    let mut out = Vec::new();
    http_date(seconds, &mut out);
    String::from_utf8(out).unwrap()
}

#[test]
fn dates() {
    assert_eq!(date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
    assert_eq!(date(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
    assert_eq!(date(951_782_399), "Mon, 28 Feb 2000 23:59:59 GMT");
    assert_eq!(date(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
    assert_eq!(date(1_709_208_000), "Thu, 29 Feb 2024 12:00:00 GMT");
    assert_eq!(date(4_102_444_800), "Fri, 01 Jan 2100 00:00:00 GMT");
}

/// Every day from 1970 to the year 2400, against a calendar kept the slow
/// way: one day at a time.
#[test]
fn dates_agree_with_a_calendar_counted_by_hand() {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [(&str, u64); 12] = [
        ("Jan", 31),
        ("Feb", 28),
        ("Mar", 31),
        ("Apr", 30),
        ("May", 31),
        ("Jun", 30),
        ("Jul", 31),
        ("Aug", 31),
        ("Sep", 30),
        ("Oct", 31),
        ("Nov", 30),
        ("Dec", 31),
    ];
    let (mut year, mut month, mut day) = (1970u64, 0usize, 1u64);
    for n in 0..157_000u64 {
        let expected = format!(
            "{}, {day:02} {} {year:04} 23:59:59 GMT",
            DAYS[(n % 7) as usize],
            MONTHS[month].0
        );
        assert_eq!(date(n * 86_400 + 86_399), expected);
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let length = MONTHS[month].1 + u64::from(month == 1 && leap);
        day += 1;
        if day > length {
            day = 1;
            month += 1;
            if month == 12 {
                month = 0;
                year += 1;
            }
        }
    }
    assert_eq!(year, 2399);
}
