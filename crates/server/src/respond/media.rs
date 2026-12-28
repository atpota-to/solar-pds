//! What a file is, by how it begins.
//!
//! An upload says what it is in a header, and that is wrong or missing often
//! enough: `curl --data-binary` calls a picture `application/x-www-form-urlencoded`,
//! and a post that shows it is then refused, since what a post shows has to be
//! `image/*`. The reference reads the first bytes of every upload and goes by
//! them whatever the header says, with the names its library has (`file-type`).
//! Here the names are the same, for the pictures and videos that people post,
//! and whatever begins in another way is what its header says.
//!
//! JPEG, PNG, GIF and WebP each begin in a way of their own, so for them the
//! bytes win here too. The others share a beginning with their kin, and what is
//! in the file may be told better by whoever made it: an AVIF can begin as any
//! HEIF does, and a sound file as a video. So there the header stands if it can
//! be true, and the bytes win only over one that says nothing or cannot be.
//!
//! Tried with files whose beginnings were written by hand, and beside the
//! reference (`tools/compare-validation.sh`), not with one from every camera.

/// What an upload is kept as: `said` is what its header calls it, and `start`
/// how it begins.
pub(super) fn kept_as(said: String, start: &[u8]) -> String {
    let Some(found) = begins_as(start) else {
        return said;
    };
    let is_one_of = |kinds: &[&str]| kinds.iter().any(|kind| said.starts_with(kind));
    let can_be = match found {
        // One that moves, which only shows further in.
        "image/png" => said == "image/apng",
        "image/jpeg" | "image/gif" | "image/webp" => false,
        "video/webm" => is_one_of(&["video/webm", "audio/webm"]),
        _ if found.starts_with("image/") => is_one_of(&["image/avif", "image/hei"]),
        _ => is_one_of(&["video/", "audio/"]) && !said.ends_with("/webm") && !said.ends_with("/*"),
    };
    if can_be { said } else { found.to_owned() }
}

/// What a file is that begins like this, if that is one of those known here.
fn begins_as(start: &[u8]) -> Option<&'static str> {
    Some(match start {
        // Not JPEG-LS, which nobody shows, and which goes on with 0xf7.
        [0xff, 0xd8, 0xff, next, ..] if *next != 0xf7 => "image/jpeg",
        [
            0x89,
            b'P',
            b'N',
            b'G',
            b'\r',
            b'\n',
            0x1a,
            b'\n',
            _,
            _,
            _,
            _,
            b'I',
            b'H',
            b'D',
            b'R',
            ..,
        ] => "image/png",
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "image/gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "image/webp",
        // Its name for itself is one of a few fields that come first, in no order.
        [0x1a, 0x45, 0xdf, 0xa3, fields @ ..] => {
            let name = b"\x42\x82\x84webm";
            fields.windows(name.len()).find(|at| at == name)?;
            "video/webm"
        }
        [_, _, _, _, b'f', b't', b'y', b'p', brand @ ..] => match brand.first_chunk()? {
            b"avif" | b"avis" => "image/avif",
            b"heic" | b"heix" => "image/heic",
            b"mif1" => "image/heif",
            b"qt  " => "video/quicktime",
            b"M4V " => "video/x-m4v",
            b"M4A " => "audio/x-m4a",
            b"3g2a" | b"3g2b" | b"3g2c" => "video/3gpp2",
            [b'3', b'g', ..] => "video/3gpp",
            b"avc1" | b"dash" | b"MSNV" | [b'i', b's', b'o', _] | [b'm', b'p', b'4', _] => {
                "video/mp4"
            }
            _ => return None,
        },
        _ => return None,
    })
}
