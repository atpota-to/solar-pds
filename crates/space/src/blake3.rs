//! BLAKE3, as much of it as the set hash needs: one chunk of input, which is
//! at most 1,024 bytes, with as much output as is asked for.
//!
//! BLAKE3 cuts longer input into chunks and hashes them as a tree. The longest
//! path a record can have, with its CID, is 890 bytes, so there is only ever
//! one chunk, and no tree is built here. There is no key either. What is left
//! is the compression function and a loop over 64-byte blocks. The `blake3`
//! crate does all of it, and would add three crates, a build script and ten
//! kilobytes to the program for a hash that is taken once for each write.
//!
//! Checked against the official vectors, and against `@noble/hashes`.

/// The most input this takes, in bytes: one chunk.
pub(crate) const CHUNK_LEN: usize = 1024;

/// The first words of the fractional parts of square roots, as in SHA-256.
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
/// Marks the first block of a chunk.
const CHUNK_START: u32 = 1;
/// Marks the last block of a chunk.
const CHUNK_END: u32 = 2;
/// Marks the last block of the tree, which here is the chunk's last.
const ROOT: u32 = 8;
/// Which message word each of a round's sixteen places takes: in the first round
/// its own, and in each after that the paper's permutation of the one before.
const ORDER: [[u8; 16]; 7] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8],
    [3, 4, 10, 12, 13, 2, 7, 14, 6, 5, 9, 0, 11, 15, 8, 1],
    [10, 7, 12, 9, 14, 3, 13, 15, 4, 0, 11, 2, 5, 8, 1, 6],
    [12, 13, 9, 11, 15, 10, 14, 8, 7, 2, 5, 3, 0, 1, 6, 4],
    [9, 14, 11, 5, 8, 12, 15, 1, 13, 3, 0, 10, 2, 6, 4, 7],
    [11, 15, 5, 0, 1, 9, 8, 6, 14, 10, 2, 12, 3, 4, 7, 13],
];

/// The quarter round: stirs two words of the message into four of the state.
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
///
/// The state is held as four columns of four words, so that a round is four
/// quarter rounds down the columns and four along the diagonals.
fn compress(cv: &[u32; 8], m: &[u32; 16], counter: u64, len: u32, flags: u32) -> [u32; 16] {
    let [c0, c1, c2, c3, c4, c5, c6, c7] = *cv;
    let mut r0 = [c0, c4, IV[0], counter as u32];
    let mut r1 = [c1, c5, IV[1], (counter >> 32) as u32];
    let mut r2 = [c2, c6, IV[2], len];
    let mut r3 = [c3, c7, IV[3], flags];
    for o in &ORDER {
        #[expect(clippy::indexing_slicing, reason = "both are cut to below 16")]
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

/// A block's sixteen words, with zeros where it ends early.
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

/// Hashes `input` and hands `each` the output in blocks of 16 words, numbered
/// from 0, `blocks` of them. The bytes of the output are those of the words,
/// each with its lowest byte first.
///
/// `None` if `input` is longer than [`CHUNK_LEN`], and then `each` is never
/// called.
pub(crate) fn xof(input: &[u8], blocks: u64, mut each: impl FnMut(usize, [u32; 16])) -> Option<()> {
    if input.len() > CHUNK_LEN {
        return None;
    }
    // The last block is kept back, since only it makes output. Empty input is
    // one empty block.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{hex, vectors};
    use alloc::vec::Vec;

    /// `len` bytes of output for `input`, or `None` if it is too long.
    fn output(input: &[u8], len: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        xof(input, len.div_ceil(64) as u64, |n, words| {
            assert_eq!(n * 64, out.len(), "the blocks come in order");
            out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        })?;
        out.truncate(len);
        Some(out)
    }

    #[test]
    fn every_official_vector_of_one_chunk_comes_out_right() {
        let official = vectors("blake3-official.json");
        let mut held = 0;
        for case in official["cases"].as_array().unwrap() {
            let len = case["input_len"].as_u64().unwrap() as usize;
            let input: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let want = case["hash"].as_str().unwrap();
            match output(&input, want.len() / 2) {
                Some(ours) => {
                    assert_eq!(hex(&ours), want, "{len} bytes");
                    held += 1;
                }
                None => assert!(len > CHUNK_LEN, "{len} bytes were refused"),
            }
        }
        // 0 to 8, 63 to 65, 127 to 129, 1,023 and 1,024 bytes.
        assert_eq!(held, 17);
    }

    #[test]
    fn a_chunk_is_the_most_it_takes_and_nothing_is_handed_over_for_more() {
        assert!(output(&[b'x'; 1024], 64).is_some());
        for len in [1025, 1026, 2048, 100_000] {
            let mut called = false;
            assert_eq!(xof(&alloc::vec![b'x'; len], 1, |_, _| called = true), None);
            assert!(!called, "{len} bytes");
        }
    }

    #[test]
    fn asking_for_more_output_leaves_the_start_of_it_as_it_was() {
        let long = output(b"abc", 2048).unwrap();
        for len in [0, 1, 32, 64, 65, 200] {
            assert_eq!(output(b"abc", len).unwrap(), &long[..len]);
        }
    }
}
