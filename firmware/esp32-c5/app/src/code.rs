//! Draws a QR code for a phone to read from the board's own display, which is 80 pixels high.
//!
//! The server has one kind of code for a large screen, in `oauth/pages/qr.rs`, which is where the
//! way it is done here is from. That kind has 41 modules a side, so here each could have only one
//! pixel. This one is the largest that leaves three to each: 25 modules, which is version 2, with
//! the least correction, L. It holds 32 bytes. There is one mask of the eight that the standard
//! has, ISO/IEC 18004: whoever reads a code takes any. The tests compare what is drawn with what
//! another program draws.

use crate::face::{self, Picture};

/// How many modules a side has.
const SIDE: usize = 25;

/// How many bytes one is made of, and how many more there are to correct them.
const DATA: usize = 34;
const EXTRA: usize = 10;

/// How long a text can be, in bytes.
const MOST: usize = 32;

/// What is written beside the corners: level L and mask 0, with a correction of its own.
const FORMAT: u32 = 0b111_0111_1100_0100;

/// The modules that are dark, a row to a number, the leftmost the lowest bit.
pub type Modules = [u32; SIDE];

/// What has a phone join the access point of this name, and says the same in words, and in two small
/// lines what else there is to say. `None` if the two are too long together.
pub fn join(name: &str, password: &str, last: (&str, &str)) -> Option<Picture> {
    let code = modules(&format!("WIFI:T:WPA;S:{name};P:{password};;"))?;
    let said = [("Wi-Fi", name), ("password", password)];
    Some(face::with_code(&code, &said, last))
}

/// What has a phone that has joined open the page at this address.
pub fn open(address: &str) -> Option<Picture> {
    let code = modules(&format!("http://{address}/"))?;
    let said = [("now open", address)];
    Some(face::with_code(&code, &said, STOPS))
}

/// How to end the setup, in two lines.
pub const STOPS: (&str, &str) = ("the button", "stops this");

/// Two numbers of the field that the correction is worked out in, multiplied.
fn times(a: u8, b: u8) -> u8 {
    let mut out = 0u32;
    for bit in (0..8).rev() {
        out = (out << 1) ^ ((out >> 7) * 0x11d);
        out ^= u32::from(b >> bit & 1) * u32::from(a);
    }
    out.to_le_bytes()[0]
}

/// The bytes that correct the others: what is left of those when they are divided by the polynomial
/// whose roots are the first powers of two.
fn correction(data: &[u8]) -> [u8; EXTRA] {
    let mut by = [0; EXTRA];
    by[EXTRA - 1] = 1;
    let mut root = 1;
    for _ in 0..EXTRA {
        let mut before = 0;
        for one in by.iter_mut().rev() {
            let next = times(*one, root) ^ before;
            before = *one;
            *one = next;
        }
        root = times(root, 2);
    }
    let mut left = [0u8; EXTRA];
    for byte in data {
        let factor = byte ^ left[0];
        left.rotate_left(1);
        left[EXTRA - 1] = 0;
        for (left, by) in left.iter_mut().zip(by) {
            *left ^= times(by, factor);
        }
    }
    left
}

/// Everything there is to write, in the order in which it is.
fn written(text: &str) -> Option<Vec<u8>> {
    let len = u8::try_from(text.len()).ok()?;
    if text.len() > MOST {
        return None;
    }
    // Four bits that say it is bytes, eight for how many, the bytes, and four for the end.
    let mut all = vec![0x40 | len >> 4];
    let mut low = len << 4;
    for byte in text.bytes() {
        all.push(low | byte >> 4);
        low = byte << 4;
    }
    all.push(low);
    all.extend([0xec, 0x11].iter().cycle().take(DATA - all.len()));
    let more = correction(&all);
    all.extend(more);
    Some(all)
}

/// What is the same in every code at a place, if anything is: whether it is dark there.
fn fixed(x: usize, y: usize) -> Option<bool> {
    // How far it is from the middle of a square, going round it.
    let round = |cx: usize, cy: usize| x.abs_diff(cx).max(y.abs_diff(cy));
    // The three squares in the corners, with a light line around each.
    for (cx, cy) in [(3, 3), (SIDE - 4, 3), (3, SIDE - 4)] {
        match round(cx, cy) {
            2 | 4 => return Some(false),
            0..=3 => return Some(true),
            _ => {}
        }
    }
    // The small one.
    if let at @ 0..=2 = round(SIDE - 7, SIDE - 7) {
        return Some(at != 1);
    }
    if x == 6 || y == 6 {
        return Some((x + y).is_multiple_of(2));
    }
    // The format, twice: beside the first corner, and shared out between the other two. The
    // module above the lower one is always dark.
    let bit = |n: usize| Some(FORMAT >> n & 1 == 1);
    match (x, y) {
        (8, 0..=5) => bit(y),
        (8, 7 | 8) => bit(y - 1),
        (7, 8) => bit(8),
        (0..=5, 8) => bit(14 - x),
        (17.., 8) => bit(SIDE - 1 - x),
        (8, 18..) => bit(y - 10),
        (8, 17) => Some(true),
        _ => None,
    }
}

/// The whole code.
fn modules(text: &str) -> Option<Modules> {
    let all = written(text)?;
    let mut bits = all
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1 == 1));
    let mut modules = [0; SIDE];
    let mut set = |x: usize, y: usize, is_dark: bool| {
        if let Some(row) = modules.get_mut(y) {
            *row |= u32::from(is_dark) << x;
        }
    };
    for y in 0..SIDE {
        for x in 0..SIDE {
            set(x, y, fixed(x, y) == Some(true));
        }
    }
    // Up two columns and down the next two, from the right, and past the column that is the
    // same in all.
    for pair in 0..SIDE / 2 {
        let right = SIDE - 1 - 2 * pair;
        let right = if right <= 6 { right - 1 } else { right };
        for step in 0..SIDE {
            let y = if pair % 2 == 0 { SIDE - 1 - step } else { step };
            for x in [right, right - 1] {
                if fixed(x, y).is_none() {
                    // Seven are left over at the end.
                    let bit = bits.next().unwrap_or(false);
                    set(x, y, bit ^ (x + y).is_multiple_of(2));
                }
            }
        }
    }
    Some(modules)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `qrcode` 8.3.1 draws, a library in Python: a row to a number, as here. It was asked
    /// for version 2, level L, mask 0 and bytes. This text leaves no room for anything else.
    const FULL: (&str, Modules) = (
        "WIFI:T:WPA;S:Solar;P:k7mwq3xhb;;",
        [
            0x1fc_8c7f, 0x105_8841, 0x175_555d, 0x174_805d, 0x174_aa5d, 0x104_8841, 0x1fd_557f,
            0x001_ef00, 0x047_8ff7, 0x083_7588, 0x194_4755, 0x009_2621, 0x05d_e44a, 0x0e5_4234,
            0x1e8_6251, 0x124_2f12, 0x1bf_26cd, 0x071_1700, 0x195_677f, 0x091_7141, 0x17f_635d,
            0x181_f45d, 0x15e_255d, 0x0bb_7f41, 0x1a3_3f7f,
        ],
    );

    const SHORT: (&str, Modules) = (
        "http://192.168.4.1/",
        [
            0x1fd_927f, 0x104_bc41, 0x174_975d, 0x174_0e5d, 0x175_e45d, 0x104_c241, 0x1fd_557f,
            0x001_f700, 0x046_4df7, 0x10c_0c99, 0x1dd_2372, 0x09f_0803, 0x1ad_9161, 0x12e_3a22,
            0x1db_5965, 0x0ae_f11a, 0x03f_cbe9, 0x1f1_4f00, 0x195_a37f, 0x131_8b41, 0x11f_175d,
            0x053_be5d, 0x133_d95d, 0x0b3_7141, 0x18f_497f,
        ],
    );

    #[test]
    fn a_code_is_what_another_program_draws() {
        for (text, drawn) in [FULL, SHORT] {
            assert_eq!(modules(text).unwrap(), drawn, "{text}");
        }
        assert!(modules(&"a".repeat(MOST + 1)).is_none());
        assert!(modules("").is_some());
    }

    /// Each module is a square of whole pixels, with light around all of them, and the words are
    /// beside that and not over the edge.
    #[test]
    fn the_picture_has_the_code_and_the_words() {
        let picture = join("Solar", "k7mwq3xhb", STOPS).unwrap();
        let other = open("192.168.4.1").unwrap();
        for (picture, code) in [(&picture, FULL.1), (&other, SHORT.1)] {
            assert!(!picture.beside);
            let pixel = |x: usize, y: usize| {
                let at = 2 * (160 * y + x);
                u16::from_be_bytes([picture.bytes()[at], picture.bytes()[at + 1]])
            };
            let [left, top, size] =
                [face::CODE.0, face::CODE.1, face::MODULE].map(|n| usize::try_from(n).unwrap());
            let light = pixel(0, 0);
            for at in 0..80 * (left + size * SIDE + left) {
                let (x, y) = (at / 80, at % 80);
                let module = (x.checked_sub(left).map(|x| x / size))
                    .zip(y.checked_sub(top).map(|y| y / size))
                    .filter(|(x, y)| *x < SIDE && *y < SIDE);
                let is_dark = module.is_some_and(|(x, y)| code[y] >> x & 1 == 1);
                assert_eq!(pixel(x, y) != light, is_dark, "at {x}, {y}");
            }
        }
        assert!(join("Solar", "k7mwq3xhbb", STOPS).is_none());
    }
}
