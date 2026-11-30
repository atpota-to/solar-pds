//! Reading the part of a request's target after the `?`.

use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::fmt;

/// Why a query string was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryError {
    /// A `%` not followed by two hexadecimal digits, or bytes that are not
    /// UTF-8 once decoded.
    Encoding,
    /// A parameter that may be given once was given more than once.
    Repeated,
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            QueryError::Encoding => "the query string is not validly encoded",
            QueryError::Repeated => "a parameter is given more than once",
        })
    }
}

impl core::error::Error for QueryError {}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Undoes the encoding of one name or value: `%41` is `A` and `+` is a
/// space, as browsers and every HTTP library write them.
fn decode(text: &str) -> Result<Cow<'_, str>, QueryError> {
    if !text.bytes().any(|b| b == b'%' || b == b'+') {
        return Ok(Cow::Borrowed(text));
    }
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'+' => b' ',
            b'%' => {
                let high = bytes.next().and_then(hex).ok_or(QueryError::Encoding)?;
                let low = bytes.next().and_then(hex).ok_or(QueryError::Encoding)?;
                high << 4 | low
            }
            other => other,
        });
    }
    alloc::string::String::from_utf8(out)
        .map(Cow::Owned)
        .map_err(|_| QueryError::Encoding)
}

/// The `name=value` pairs of a query string, decoded, in the order given.
/// A name with no `=` has an empty value. Empty pairs, as in `a=1&&b=2`, are
/// passed over.
pub fn pairs(
    query: &str,
) -> impl Iterator<Item = Result<(Cow<'_, str>, Cow<'_, str>), QueryError>> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            Ok((decode(name)?, decode(value)?))
        })
}

/// The value of a parameter that may be given at most once.
pub fn single<'a>(query: &'a str, name: &str) -> Result<Option<Cow<'a, str>>, QueryError> {
    let mut found = None;
    for pair in pairs(query) {
        let (key, value) = pair?;
        if key == name {
            if found.is_some() {
                return Err(QueryError::Repeated);
            }
            found = Some(value);
        }
    }
    Ok(found)
}
