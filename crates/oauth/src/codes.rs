//! The codes of an authenticator app: six digits worked out from a key that the app and this
//! server have, and from the time, as RFC 6238 has them. They are of the plainest kind, with
//! SHA-1 and thirty seconds, which is the one that every such app knows. HMAC does not rest
//! on what is broken in SHA-1.

use alloc::string::String;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use solarpds_repo::plc::base32;

/// How many bytes a key has: as many as SHA-1 makes.
pub const KEY_BYTES: usize = 20;

/// For how long a code is the one that the app shows.
pub const STEP_SECS: u64 = 30;

/// The most characters of an address that [`address`] makes.
pub const MOST_ADDRESS: usize = 134;

/// The characters in one that are always there, with the key.
const FIXED: usize = "otpauth://totp/?secret=&issuer=".len() + KEY_BYTES * 8 / 5;

/// What a code is worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// It is good, and is that of this step.
    Good(u64),
    /// It would be, had it or a later one not been used.
    Used,
    /// It is not one for now.
    Wrong,
}

/// What the app shows in one step, as a number. The steps are counted from 1970.
pub fn code(key: &[u8; KEY_BYTES], step: u64) -> Option<u32> {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).ok()?;
    mac.update(&step.to_be_bytes());
    let mac = mac.finalize().into_bytes();
    let at = usize::from(mac.last()? & 15);
    let four = mac.get(at..)?.first_chunk()?;
    Some((u32::from_be_bytes(*four) & 0x7fff_ffff) % 1_000_000)
}

/// Reads a code that somebody typed, with or without spaces in it. `now_secs` is the time, and
/// `used` the step of the last one that was good.
///
/// The one before and the one after are taken as well: people type slowly, and no two clocks
/// say the same.
pub fn read(key: &[u8; KEY_BYTES], typed: &str, now_secs: u64, used: u64) -> Code {
    let digits: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Code::Wrong;
    }
    let typed = digits.parse().ok();
    let now = now_secs / STEP_SECS;
    // The newest first: two steps can have the same code, and the last of them is the one
    // that is still to be used.
    let step = (now.saturating_sub(1)..=now.saturating_add(1))
        .rev()
        .find(|&step| typed.is_some() && code(key, step) == typed);
    match step {
        Some(step) if step > used => Code::Good(step),
        Some(_) => Code::Used,
        None => Code::Wrong,
    }
}

/// The key as somebody types it into an app: thirty-two letters and numbers in groups of four.
pub fn key_to_type(key: &[u8; KEY_BYTES]) -> String {
    let mut out = String::new();
    for (n, letter) in base32(key).to_ascii_uppercase().chars().enumerate() {
        if n > 0 && n % 4 == 0 {
            out.push(' ');
        }
        out.push(letter);
    }
    out
}

/// The address that a QR code has in it, or a link: what an app needs to know of the key. The
/// names are there for whoever looks through the list in the app. They are cut where they are
/// too long for a QR code, of which there is one size.
pub fn address(key: &[u8; KEY_BYTES], account: &str, server: &str) -> String {
    let most = MOST_ADDRESS - FIXED;
    let server = written(server, most / 2);
    // An app takes what is before a colon for the name of the server, also of one that is
    // written as %3A. A DID has some, and is shown for an account without a handle.
    let account = written(&account.replace(':', "-"), most - server.len());
    let key = base32(key).to_ascii_uppercase();
    let parts = [
        "otpauth://totp/",
        &account,
        "?secret=",
        &key,
        "&issuer=",
        &server,
    ];
    parts.concat()
}

/// A name as it is written in an address, with at most so many characters.
fn written(name: &str, most: usize) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let as_it_is = c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        let more = if as_it_is { 1 } else { 3 };
        if out.len() + more > most {
            break;
        }
        match c {
            c if as_it_is => out.push(c),
            ':' => out.push_str("%3A"),
            _ => out.push_str("%3F"),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key of the examples in RFC 6238.
    const KEY: &[u8; KEY_BYTES] = b"12345678901234567890";

    #[test]
    fn codes_are_those_of_the_examples_in_rfc_6238() {
        // Appendix B, the lines with SHA1. They have eight digits, of which these are the
        // last six.
        for (now, digits) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(read(KEY, digits, now, 0), Code::Good(now / 30), "{now}");
        }
    }

    #[test]
    fn a_code_is_good_for_a_step_on_either_side_and_once() {
        let step = 1_234_567_890 / 30;
        let start = step * 30;
        let is = |now, used| read(KEY, "005924", now, used);
        assert_eq!(is(start - 31, 0), Code::Wrong);
        for now in [
            start - 30,
            start - 1,
            start,
            start + 29,
            start + 30,
            start + 59,
        ] {
            assert_eq!(is(now, 0), Code::Good(step));
            assert_eq!(is(now, step - 1), Code::Good(step));
            assert_eq!(is(now, step), Code::Used);
            assert_eq!(is(now, step + 1), Code::Used);
        }
        assert_eq!(is(start + 60, 0), Code::Wrong);
    }

    #[test]
    fn only_six_digits_are_a_code() {
        let is = |typed| read(KEY, typed, 1_234_567_890, 0);
        for good in ["005924", "005 924", " 005924\n"] {
            assert!(matches!(is(good), Code::Good(_)), "{good}");
        }
        for wrong in [
            "",
            "5924",
            "05924",
            "0005924",
            "+05924",
            "00592a",
            "٠٠٥٩٢٤",
            "005925",
        ] {
            assert_eq!(is(wrong), Code::Wrong, "{wrong}");
        }
        // At the ends of the time there is.
        for now in [0, 29, u64::MAX] {
            assert_eq!(read(KEY, "", now, 0), Code::Wrong);
            let _ = read(KEY, "123456", now, 0);
        }
    }

    #[test]
    fn a_key_is_written_as_apps_read_it() {
        // printf 12345678901234567890 | base32
        assert_eq!(key_to_type(KEY), "GEZD GNBV GY3T QOJQ GEZD GNBV GY3T QOJQ");
        assert_eq!(
            address(KEY, "ada.example.org", "pds.example.org"),
            "otpauth://totp/ada.example.org?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ\
             &issuer=pds.example.org"
        );
        assert_eq!(
            address(KEY, "did:plc:ewvi7nxzyoun6zhxrhs64oiz", "localhost:2583"),
            "otpauth://totp/did-plc-ewvi7nxzyoun6zhxrhs64oiz\
             ?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=localhost%3A2583"
        );
    }

    #[test]
    fn an_address_is_never_too_long_and_never_cut_within_a_sign() {
        let long = "a".repeat(253);
        for (account, server) in [
            (&*long, &*long),
            (&long, "a.example"),
            ("a.example", &long),
            (&":".repeat(80), &":".repeat(80)),
            ("&secret=é", "x&y"),
        ] {
            let address = address(KEY, account, server);
            assert!(address.len() <= MOST_ADDRESS, "{address}");
            let signs = address.split('%').skip(1);
            assert!(
                signs
                    .into_iter()
                    .all(|sign| sign.starts_with("3A") || sign.starts_with("3F"))
            );
            assert_eq!(address.matches('&').count(), 1);
            assert_eq!(address.matches("secret=").count(), 1);
        }
        assert_eq!(address(KEY, &long, "a.example").len(), MOST_ADDRESS);
    }
}
