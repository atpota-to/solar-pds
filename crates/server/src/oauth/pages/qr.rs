//! Draws a QR code, for a phone to read a key from the screen of another machine.
//!
//! There is one kind: 41 modules a side, which is version 6, with the least correction, L. It
//! holds 134 bytes. What there is to choose between is only of use where the size matters.
//! For the same reason there is one mask. The standard has whoever makes a code choose the
//! best of eight, and whoever reads one take any: it is there so that nothing in a code
//! looks like the squares in its corners.
//!
//! ISO/IEC 18004 is what this goes by. The tests compare what is drawn with what another
//! program draws.

use solarpds_oauth::codes::MOST_ADDRESS;

/// How many modules a side has.
const SIDE: usize = 41;

/// How many bytes one is made of before the correction, in two blocks of the same length.
const DATA: usize = 136;
const BLOCKS: usize = 2;

/// How many bytes of correction each block has.
const EXTRA: usize = 18;

/// What is written beside the corners: level L and mask 0, with a correction of its own.
const FORMAT: u32 = 0b111_0111_1100_0100;

/// The modules that are dark, a row to a number, the leftmost the lowest bit.
type Modules = [u64; SIDE];

/// The code for a text of at most 134 bytes, as the `d` of a path in SVG, a square of one by
/// one for each module. `None` if it is longer.
pub(super) fn path(text: &str) -> Option<String> {
    let modules = modules(text)?;
    let mut path = String::new();
    for (y, row) in modules.iter().enumerate() {
        let mut x = 0;
        while x < SIDE {
            let long = (row >> x).trailing_ones();
            if long > 0 {
                path.push_str(&format!("M{x} {y}h{long}v1h-{long}z"));
            }
            x += (long as usize).max(1);
        }
    }
    Some(path)
}

/// Two numbers of the field that the correction is worked out in, multiplied.
fn times(a: u8, b: u8) -> u8 {
    let mut out = 0u32;
    for bit in (0..8).rev() {
        out = (out << 1) ^ ((out >> 7) * 0x11d);
        out ^= u32::from(b >> bit & 1) * u32::from(a);
    }
    out.to_le_bytes()[0]
}

/// The bytes that correct a block: what is left of it when it is divided by the polynomial
/// whose roots are the first powers of two.
fn correction(block: &[u8]) -> [u8; EXTRA] {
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
    for byte in block {
        let factor = byte ^ left[0];
        left.rotate_left(1);
        left[EXTRA - 1] = 0;
        for (left, by) in left.iter_mut().zip(by) {
            *left ^= times(by, factor);
        }
    }
    left
}

/// Everything there is to write, in the order in which it is: a byte of one block and a byte
/// of the other, and then their corrections in the same way.
fn written(text: &str) -> Option<Vec<u8>> {
    let len = u8::try_from(text.len()).ok()?;
    if text.len() > MOST_ADDRESS {
        return None;
    }
    // Four bits that say it is bytes, eight for how many, the bytes, and four for the end.
    let mut data = vec![0x40 | len >> 4];
    let mut low = len << 4;
    for byte in text.bytes() {
        data.push(low | byte >> 4);
        low = byte << 4;
    }
    data.push(low);
    data.extend([0xec, 0x11].iter().cycle().take(DATA - data.len()));

    let blocks: Vec<&[u8]> = data.chunks(DATA / BLOCKS).collect();
    let corrections: Vec<[u8; EXTRA]> = blocks.iter().map(|block| correction(block)).collect();
    let mut all = Vec::with_capacity(DATA + BLOCKS * EXTRA);
    for n in 0..DATA / BLOCKS {
        all.extend(blocks.iter().filter_map(|block| block.get(n)));
    }
    for n in 0..EXTRA {
        all.extend(corrections.iter().filter_map(|block| block.get(n)));
    }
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
        (33.., 8) => bit(SIDE - 1 - x),
        (8, 34..) => bit(y - 26),
        (8, 33) => Some(true),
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
            *row |= u64::from(is_dark) << x;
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
    /// for version 6, level L, mask 0 and bytes.
    const EXAMPLE: &str = "otpauth://totp/ada.example.org?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ\
                           &issuer=pds.example.org";
    const DRAWN: Modules = [
        0x1fd_ea7a_7a7f,
        0x105_fddc_da41,
        0x175_0e76_6f5d,
        0x174_d777_e45d,
        0x174_b555_565d,
        0x105_d9d9_c641,
        0x1fd_5555_557f,
        0x000_aaee_f500,
        0x047_3201_05f7,
        0x1a5_323f_b199,
        0x14b_5545_5a7a,
        0x011_b7f6_6d8e,
        0x10f_3d55_db59,
        0x10d_3fff_dcac,
        0x187_1b99_bf7e,
        0x08a_f773_35bd,
        0x187_be98_8ec9,
        0x02f_455d_9ea1,
        0x1ec_0232_37c5,
        0x192_b991_9905,
        0x02e_3000_03ea,
        0x167_088a_a818,
        0x1fa_4264_6461,
        0x105_b6ae_a939,
        0x0a7_3301_024b,
        0x08d_373b_fc30,
        0x1e6_1554_43c9,
        0x11b_7e67_609f,
        0x0a7_fd55_5757,
        0x1a5_37fd_ff8c,
        0x1bf_579b_bcd9,
        0x003_6737_34ae,
        0x0bf_b299_8ef1,
        0x091_9119_8500,
        0x1d5_b232_277f,
        0x011_a810_8f41,
        0x11f_2008_0d5d,
        0x030_92a8_a85d,
        0x1b3_0026_235d,
        0x08b_f6ea_e941,
        0x1a3_2b10_017f,
    ];

    /// The same of the longest text, which leaves no room for anything else.
    const FULL: Modules = [
        0x1fc_642e_ca7f,
        0x105_9fdb_9841,
        0x175_5c4d_475d,
        0x175_86f6_405d,
        0x175_8640_fe5d,
        0x105_9fdb_9a41,
        0x1fd_5555_557f,
        0x000_a3b2_b300,
        0x047_9083_27f7,
        0x12d_9bd9_3202,
        0x19d_7135_7362,
        0x03e_e7f6_fe1b,
        0x1ac_7909_b979,
        0x10c_79ff_0cb8,
        0x119_7135_76dc,
        0x00e_e7f6_e02a,
        0x12d_9083_297d,
        0x12d_9bf9_3003,
        0x1b4_0246_06ea,
        0x0bd_2a3b_2ca2,
        0x1ac_f909_35c4,
        0x10c_79df_1280,
        0x130_0246_07e5,
        0x08d_2a3b_2f1b,
        0x12c_1083_aa6b,
        0x10c_1bf9_343c,
        0x1cf_1357_144d,
        0x123_6e7f_6e18,
        0x12c_f908_3467,
        0x16c_79df_9084,
        0x143_1357_1161,
        0x19b_6e7f_6a1a,
        0x1bf_1083_aa79,
        0x111_1df9_3100,
        0x1f5_a460_217f,
        0x1b1_b2a3_b341,
        0x13f_7108_3b5d,
        0x0f2_7bdf_925d,
        0x072_a460_255d,
        0x099_32a3_b741,
        0x1bf_1883_b77f,
    ];

    #[test]
    fn a_code_is_what_another_program_draws() {
        assert_eq!(modules(EXAMPLE).unwrap(), DRAWN);
        let longest: String = ('0'..='z').cycle().take(MOST_ADDRESS).collect();
        assert_eq!(modules(&longest).unwrap(), FULL);
        assert!(modules(&(longest + "1")).is_none());
        assert!(modules("").is_some());
    }

    #[test]
    fn the_path_has_every_dark_module_and_no_other() {
        let path = path(EXAMPLE).unwrap();
        let mut drawn = [0; SIDE];
        for one in path.split('z').filter(|one| !one.is_empty()) {
            let (at, long) = one.split_once('h').unwrap();
            let (x, y) = at[1..].split_once(' ').unwrap();
            let (long, back) = long.split_once("v1h-").unwrap();
            assert_eq!(long, back);
            let (x, y): (u32, usize) = (x.parse().unwrap(), y.parse().unwrap());
            drawn[y] |= ((1u64 << long.parse::<u32>().unwrap()) - 1) << x;
        }
        assert_eq!(drawn, DRAWN);
    }
}
