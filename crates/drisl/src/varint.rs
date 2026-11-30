//! Unsigned variable-length integers, as used in CIDs and CAR files.
//!
//! This is the multiformats flavour of LEB128: seven bits per byte, lowest
//! first, at most nine bytes, and always the shortest form.

use alloc::vec::Vec;

/// The longest varint accepted, in bytes. Nine bytes carry 63 bits.
pub const MAX_LEN: usize = 9;

/// Reads a varint from the front of `buf`. Returns the value and how many
/// bytes it took, or `None` if the input ends early, runs past nine bytes or
/// is not in its shortest form.
pub fn read(buf: &[u8]) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    for (i, byte) in buf.iter().take(MAX_LEN).enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            // A final zero byte after the first means there was a shorter way
            // to write the same number.
            if *byte == 0 && i > 0 {
                return None;
            }
            return Some((value, i + 1));
        }
    }
    None
}

/// Appends `value` to `out` as a varint. Values above 63 bits cannot be
/// written and return `false`, leaving `out` untouched.
pub fn write(mut value: u64, out: &mut Vec<u8>) -> bool {
    if value >> 63 != 0 {
        return false;
    }
    loop {
        // Truncation is the point: take the low seven bits.
        let low = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(low);
            return true;
        }
        out.push(low | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn round_trip() {
        for v in [
            0u64,
            1,
            127,
            128,
            300,
            16_383,
            16_384,
            u64::from(u32::MAX),
            (1 << 63) - 1,
        ] {
            let mut buf = Vec::new();
            assert!(write(v, &mut buf));
            assert_eq!(read(&buf), Some((v, buf.len())));
            // Trailing bytes are left alone.
            buf.push(0xff);
            assert_eq!(read(&buf), Some((v, buf.len() - 1)));
        }
    }

    #[test]
    fn known_bytes() {
        let mut buf = Vec::new();
        write(300, &mut buf);
        assert_eq!(buf, vec![0xac, 0x02]);
    }

    #[test]
    fn refuses_bad_forms() {
        assert_eq!(read(&[]), None);
        assert_eq!(read(&[0x80]), None); // ends early
        assert_eq!(read(&[0x80, 0x00]), None); // zero written in two bytes
        assert_eq!(read(&[0xff; 10]), None); // too long
        assert_eq!(
            read(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01]),
            None
        );
        let mut buf = Vec::new();
        assert!(!write(1 << 63, &mut buf));
        assert!(buf.is_empty());
    }
}
