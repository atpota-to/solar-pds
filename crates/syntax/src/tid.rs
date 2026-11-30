//! Timestamp identifiers.

use crate::SyntaxError;
use core::fmt;

const ALPHABET: &[u8; 32] = b"234567abcdefghijklmnopqrstuvwxyz";

/// The largest microsecond timestamp a TID can carry: 53 bits.
const MAX_MICROS: u64 = (1 << 53) - 1;
const CLOCK_ID_BITS: u32 = 10;
const CLOCK_ID_MASK: u64 = (1 << CLOCK_ID_BITS) - 1;

/// A timestamp identifier: 13 characters such as `3jzfcijpj2z2a`, standing for
/// a 64-bit integer made of a microsecond timestamp and a 10-bit clock
/// identifier.
///
/// TIDs sort the same way as strings and as integers. A repo's revision is a
/// TID and must only ever go up, which is what [`Tid::next`] is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tid(u64);

impl Tid {
    /// The length of a TID in characters.
    pub const LEN: usize = 13;

    /// Parses the 13-character form.
    pub fn parse(s: &str) -> Result<Tid, SyntaxError> {
        let b = s.as_bytes();
        if b.is_empty() {
            return Err(SyntaxError::Empty);
        }
        if b.len() != Self::LEN {
            return Err(if b.len() > Self::LEN {
                SyntaxError::TooLong
            } else {
                SyntaxError::InvalidStructure
            });
        }
        let mut value: u64 = 0;
        for (i, c) in b.iter().enumerate() {
            let digit = match c {
                b'2'..=b'7' => u64::from(c - b'2'),
                b'a'..=b'z' => u64::from(c - b'a') + 6,
                _ => return Err(SyntaxError::InvalidCharacter),
            };
            // Thirteen characters carry 65 bits. The first may only use four
            // of its five, or the value would not fit in 64.
            if i == 0 && digit > 15 {
                return Err(SyntaxError::InvalidStructure);
            }
            value = (value << 5) | digit;
        }
        Ok(Tid(value))
    }

    /// Builds a TID from a timestamp in microseconds since the Unix epoch and
    /// a clock identifier. Returns `None` if the timestamp needs more than 53
    /// bits or the clock identifier more than 10.
    pub fn from_parts(micros: u64, clock_id: u16) -> Option<Tid> {
        if micros > MAX_MICROS || u64::from(clock_id) > CLOCK_ID_MASK {
            return None;
        }
        Some(Tid((micros << CLOCK_ID_BITS) | u64::from(clock_id)))
    }

    /// The next TID for a clock that must never go backwards.
    ///
    /// Returns a TID for `now_micros` if that is later than `prev`, and
    /// otherwise the TID one microsecond after `prev`. The result is always
    /// greater than `prev`. Returns `None` if the inputs are out of range or
    /// there is no later TID left.
    ///
    /// The caller supplies the time: this crate has no clock.
    pub fn next(prev: Option<Tid>, now_micros: u64, clock_id: u16) -> Option<Tid> {
        let candidate = Tid::from_parts(now_micros, clock_id)?;
        match prev {
            Some(p) if candidate <= p => {
                Tid::from_parts(p.timestamp_micros().checked_add(1)?, clock_id)
            }
            _ => Some(candidate),
        }
    }

    /// The whole 64-bit value.
    pub fn as_u64(self) -> u64 {
        self.0
    }

    /// The timestamp part, in microseconds since the Unix epoch.
    pub fn timestamp_micros(self) -> u64 {
        self.0 >> CLOCK_ID_BITS
    }

    /// The clock identifier part.
    pub fn clock_id(self) -> u16 {
        // The mask keeps ten bits, so this always fits.
        (self.0 & CLOCK_ID_MASK) as u16
    }

    /// The 13-character form, as ASCII bytes.
    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let mut out = [b'2'; Self::LEN];
        let mut v = self.0;
        for slot in out.iter_mut().rev() {
            // The mask keeps five bits, so the index is always below 32.
            *slot = ALPHABET.get((v & 31) as usize).copied().unwrap_or(b'2');
            v >>= 5;
        }
        out
    }
}

impl fmt::Display for Tid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.to_bytes() {
            fmt::Write::write_char(f, char::from(b))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn zero_and_round_trip() {
        assert_eq!(Tid::parse("2222222222222").unwrap().as_u64(), 0);
        for s in [
            "3jzfcijpj2z2a",
            "7777777777777",
            "3zzzzzzzzzzzz",
            "2222222222222",
        ] {
            assert_eq!(Tid::parse(s).unwrap().to_string(), s);
        }
        // The largest value the syntax allows uses all 64 bits.
        assert_eq!(Tid::parse("jzzzzzzzzzzzz").unwrap().as_u64(), u64::MAX);
    }

    #[test]
    fn parts() {
        let t = Tid::from_parts(1_700_000_000_000_000, 513).unwrap();
        assert_eq!(t.timestamp_micros(), 1_700_000_000_000_000);
        assert_eq!(t.clock_id(), 513);
        assert_eq!(Tid::parse(&t.to_string()).unwrap(), t);
        assert!(Tid::from_parts(1 << 53, 0).is_none());
        assert!(Tid::from_parts(0, 1024).is_none());
    }

    #[test]
    fn order_matches_strings() {
        let a = Tid::from_parts(1_000, 5).unwrap();
        let b = Tid::from_parts(1_001, 0).unwrap();
        assert!(a < b);
        assert!(a.to_string() < b.to_string());
    }

    #[test]
    fn next_never_goes_back() {
        let prev = Tid::from_parts(5_000, 7).unwrap();
        // The clock is ahead: use it.
        assert_eq!(Tid::next(Some(prev), 6_000, 7), Tid::from_parts(6_000, 7));
        // The clock went backwards: step past the previous one.
        let n = Tid::next(Some(prev), 4_000, 7).unwrap();
        assert!(n > prev);
        assert_eq!(n.timestamp_micros(), 5_001);
        // Same microsecond, lower clock identifier: still strictly later.
        let n = Tid::next(Some(prev), 5_000, 3).unwrap();
        assert!(n > prev);
        // No previous revision.
        assert_eq!(Tid::next(None, 9, 1), Tid::from_parts(9, 1));
        // Nothing later is left.
        let last = Tid::from_parts((1 << 53) - 1, 1023).unwrap();
        assert_eq!(Tid::next(Some(last), 0, 0), None);
    }
}
