//! Writing the head of a response, and a body in chunks.

use alloc::vec::Vec;

/// How the body of a response is delimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Length {
    /// This many bytes follow.
    Known(u64),
    /// Chunks follow, written with [`write_chunk`] and ended with
    /// [`write_last_chunk`]. Only an HTTP/1.1 client understands this.
    Chunked,
    /// The body runs until the connection closes. For an HTTP/1.0 client
    /// when the length is not known in advance.
    UntilClose,
    /// No body and no length, for the statuses that never have one, such as
    /// 204 and 304.
    Absent,
}

/// The head of a response.
#[derive(Debug, Clone, Copy)]
pub struct Head<'a> {
    /// The status code.
    pub status: u16,
    /// How the body is delimited.
    pub length: Length,
    /// Whether the connection stays open for another request. Ignored, and
    /// taken as no, when the length is [`Length::UntilClose`].
    pub keep_alive: bool,
    /// The time, in seconds since 1970, for the `Date` header. A server
    /// that knows the time is required to send it; one that does not passes
    /// `None`.
    pub date: Option<u64>,
    /// Any other headers, such as `content-type`.
    pub headers: &'a [(&'a str, &'a str)],
}

fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        303 => "See Other",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        417 => "Expectation Failed",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        // The phrase is decoration; clients go by the number.
        _ => "",
    }
}

/// Whether `name` can be a header's name: letters, digits and a few marks.
fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Whether `value` can be a header's value: printable ASCII, spaces and
/// tabs. A line break in one would let whoever supplied it write headers,
/// or a whole second response.
fn is_value(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
}

fn decimal(mut n: u64, out: &mut Vec<u8>) {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    loop {
        at -= 1;
        if let Some(slot) = digits.get_mut(at) {
            // A remainder of a division by ten always fits in a byte.
            *slot = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 || at == 0 {
            break;
        }
    }
    out.extend_from_slice(digits.get(at..).unwrap_or_default());
}

/// Appends the head of a response to `out`.
///
/// Returns `false`, writing nothing, if a header's name or value contains
/// something a header cannot, or the status is not three digits.
pub fn write_head(out: &mut Vec<u8>, head: &Head<'_>) -> bool {
    if !(100..=999).contains(&head.status)
        || !head.headers.iter().all(|(n, v)| is_token(n) && is_value(v))
    {
        return false;
    }
    out.extend_from_slice(b"HTTP/1.1 ");
    decimal(u64::from(head.status), out);
    out.push(b' ');
    out.extend_from_slice(reason(head.status).as_bytes());
    out.extend_from_slice(b"\r\n");
    if let Some(now) = head.date {
        out.extend_from_slice(b"date: ");
        http_date(now, out);
        out.extend_from_slice(b"\r\n");
    }
    // A `connection` header given by the caller, such as `upgrade`, goes
    // on one line with `close` when the connection is closing.
    let mut connection = None;
    for (name, value) in head.headers {
        if name.eq_ignore_ascii_case("connection") {
            connection = Some(*value);
            continue;
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    match head.length {
        Length::Known(n) => {
            out.extend_from_slice(b"content-length: ");
            decimal(n, out);
            out.extend_from_slice(b"\r\n");
        }
        Length::Chunked => out.extend_from_slice(b"transfer-encoding: chunked\r\n"),
        Length::UntilClose | Length::Absent => {}
    }
    let closing = !head.keep_alive || head.length == Length::UntilClose;
    match (connection, closing) {
        (Some(given), true) => {
            out.extend_from_slice(b"connection: ");
            out.extend_from_slice(given.as_bytes());
            out.extend_from_slice(b", close\r\n");
        }
        (Some(given), false) => {
            out.extend_from_slice(b"connection: ");
            out.extend_from_slice(given.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        (None, true) => out.extend_from_slice(b"connection: close\r\n"),
        (None, false) => {}
    }
    out.extend_from_slice(b"\r\n");
    true
}

/// Appends one chunk of a chunked body to `out`. An empty chunk would end
/// the body, so empty data writes nothing.
pub fn write_chunk(out: &mut Vec<u8>, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut digits = [0u8; 16];
    let mut at = digits.len();
    let mut n = data.len();
    loop {
        at -= 1;
        if let Some(slot) = digits.get_mut(at) {
            *slot = HEX.get(n & 15).copied().unwrap_or(b'0');
        }
        n >>= 4;
        if n == 0 || at == 0 {
            break;
        }
    }
    out.extend_from_slice(digits.get(at..).unwrap_or_default());
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
}

/// What [`begin_chunk`] writes: room for the length, which may be written
/// with leading zeros.
const CHUNK_START: &[u8; 10] = b"00000000\r\n";

/// Starts a chunk whose length is not known yet. Append the chunk's data to
/// `out` and then call [`end_chunk`] with the number this returns.
///
/// This is for filling a chunk straight into the buffer that will be sent,
/// with no second copy of the data.
pub fn begin_chunk(out: &mut Vec<u8>) -> usize {
    let at = out.len();
    out.extend_from_slice(CHUNK_START);
    at
}

/// Finishes a chunk started with [`begin_chunk`], given what it returned.
///
/// If no data was added the chunk is removed again, since an empty chunk
/// would end the body. Returns `false`, leaving `out` as it is, if the data
/// is too long for one chunk, which is 4 GiB, or if `at` does not hold what
/// [`begin_chunk`] wrote. That is as near as it can come to knowing a chunk
/// was begun there: data that happens to hold the same ten bytes at the
/// wrong place is not caught.
pub fn end_chunk(out: &mut Vec<u8>, at: usize) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let Some(data_start) = at.checked_add(10).filter(|start| *start <= out.len()) else {
        return false;
    };
    if out.get(at..data_start) != Some(CHUNK_START.as_slice()) {
        return false;
    }
    let len = out.len() - data_start;
    let Ok(mut n) = u32::try_from(len) else {
        return false;
    };
    if len == 0 {
        out.truncate(at);
        return true;
    }
    for slot in out.get_mut(at..at + 8).unwrap_or_default().iter_mut().rev() {
        *slot = HEX.get((n & 15) as usize).copied().unwrap_or(b'0');
        n >>= 4;
    }
    out.extend_from_slice(b"\r\n");
    true
}

/// Appends the empty chunk that ends a chunked body.
pub fn write_last_chunk(out: &mut Vec<u8>) {
    out.extend_from_slice(b"0\r\n\r\n");
}

/// Appends a time in the one format HTTP headers use, such as
/// `Sun, 06 Nov 1994 08:49:37 GMT`. `seconds` counts from the start of 1970.
pub fn http_date(seconds: u64, out: &mut Vec<u8>) {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = seconds / 86_400;
    let in_day = seconds % 86_400;
    // Days to a calendar date, counting years from 1 March 0000 so that the
    // leap day is the last day of its year. The method is Howard Hinnant's
    // "civil from days".
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);

    let two = |n: u64, out: &mut Vec<u8>| {
        if n < 10 {
            out.push(b'0');
        }
        decimal(n, out);
    };
    // 1 January 1970 was a Thursday.
    let weekday = DAYS.get((days % 7) as usize).copied().unwrap_or("Thu");
    let month_name = MONTHS
        .get((month as usize).wrapping_sub(1))
        .copied()
        .unwrap_or("Jan");
    out.extend_from_slice(weekday.as_bytes());
    out.extend_from_slice(b", ");
    two(day, out);
    out.push(b' ');
    out.extend_from_slice(month_name.as_bytes());
    out.push(b' ');
    // Years before 1000 cannot happen and years after 9999 are not this
    // code's problem.
    for width in [1000, 100, 10] {
        if year < width {
            out.push(b'0');
        }
    }
    decimal(year, out);
    out.push(b' ');
    two(in_day / 3_600, out);
    out.push(b':');
    two(in_day % 3_600 / 60, out);
    out.push(b':');
    two(in_day % 60, out);
    out.extend_from_slice(b" GMT");
}
