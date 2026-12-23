//! BLAKE3 for one chunk (at most 1,024 bytes of input), with as much output
//! as is asked for. No tree and no key.

const IV: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];
const CHUNK_START: u32 = 1;
const CHUNK_END: u32 = 2;
const ROOT: u32 = 8;
/// Which message word each of a round's sixteen places takes: the paper's
/// permutation, applied over and over, written out.
const ORDER: [[u8; 16]; 7] = order();

const fn order() -> [[u8; 16]; 7] {
    let step = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
    let mut all = [[0u8; 16]; 7];
    let mut i = 0;
    while i < 16 {
        all[0][i] = i as u8;
        i += 1;
    }
    let mut round = 1;
    while round < 7 {
        let mut i = 0;
        while i < 16 {
            all[round][i] = all[round - 1][step[i] as usize];
            i += 1;
        }
        round += 1;
    }
    all
}

#[inline(always)]
fn mix([a, b, c, d]: [u32; 4], x: u32, y: u32) -> [u32; 4] {
    let a = a.wrapping_add(b).wrapping_add(x);
    let d = (d ^ a).rotate_right(16);
    let c = c.wrapping_add(d);
    let b = (b ^ c).rotate_right(12);
    let a = a.wrapping_add(b).wrapping_add(y);
    let d = (d ^ a).rotate_right(8);
    let c = c.wrapping_add(d);
    let b = (b ^ c).rotate_right(7);
    [a, b, c, d]
}

/// The compression function: sixteen words, of which the first eight are the
/// next chaining value.
fn compress(cv: &[u32; 8], m: &[u32; 16], counter: u64, len: u32, flags: u32) -> [u32; 16] {
    let [c0, c1, c2, c3, c4, c5, c6, c7] = *cv;
    let mut r0 = [c0, c4, IV[0], counter as u32];
    let mut r1 = [c1, c5, IV[1], (counter >> 32) as u32];
    let mut r2 = [c2, c6, IV[2], len];
    let mut r3 = [c3, c7, IV[3], flags];
    for o in &ORDER {
        let w = |i: usize| m[usize::from(o[i & 15]) & 15];
        r0 = mix(r0, w(0), w(1));
        r1 = mix(r1, w(2), w(3));
        r2 = mix(r2, w(4), w(5));
        r3 = mix(r3, w(6), w(7));
        let d0 = mix([r0[0], r1[1], r2[2], r3[3]], w(8), w(9));
        let d1 = mix([r1[0], r2[1], r3[2], r0[3]], w(10), w(11));
        let d2 = mix([r2[0], r3[1], r0[2], r1[3]], w(12), w(13));
        let d3 = mix([r3[0], r0[1], r1[2], r2[3]], w(14), w(15));
        r0 = [d0[0], d3[1], d2[2], d1[3]];
        r1 = [d1[0], d0[1], d3[2], d2[3]];
        r2 = [d2[0], d1[1], d0[2], d3[3]];
        r3 = [d3[0], d2[1], d1[2], d0[3]];
    }
    [
        r0[0] ^ r0[2],
        r1[0] ^ r1[2],
        r2[0] ^ r2[2],
        r3[0] ^ r3[2],
        r0[1] ^ r0[3],
        r1[1] ^ r1[3],
        r2[1] ^ r2[3],
        r3[1] ^ r3[3],
        r0[2] ^ c0,
        r1[2] ^ c1,
        r2[2] ^ c2,
        r3[2] ^ c3,
        r0[3] ^ c4,
        r1[3] ^ c5,
        r2[3] ^ c6,
        r3[3] ^ c7,
    ]
}

fn words(block: &[u8]) -> [u32; 16] {
    let mut m = [0u32; 16];
    for (word, bytes) in m.iter_mut().zip(block.chunks(4)) {
        let mut b = [0u8; 4];
        for (to, from) in b.iter_mut().zip(bytes) {
            *to = *from;
        }
        *word = u32::from_le_bytes(b);
    }
    m
}

/// Hands `each` the output as 16-word blocks, `blocks` of them. `None` if
/// `input` is longer than one chunk.
pub(crate) fn xof(input: &[u8], blocks: u64, mut each: impl FnMut(usize, [u32; 16])) -> Option<()> {
    if input.len() > 1024 {
        return None;
    }
    let last_at = input.len().saturating_sub(1) / 64 * 64;
    let (whole, last) = input.split_at(last_at);
    let mut cv = IV;
    let mut start = CHUNK_START;
    for block in whole.chunks(64) {
        let out = compress(&cv, &words(block), 0, 64, start);
        for (to, from) in cv.iter_mut().zip(out) {
            *to = from;
        }
        start = 0;
    }
    let m = words(last);
    for counter in 0..blocks {
        each(
            counter as usize,
            compress(
                &cv,
                &m,
                counter,
                last.len() as u32,
                start | CHUNK_END | ROOT,
            ),
        );
    }
    Some(())
}
