//! The key of a MAC, which two servers agree on without having met.
//!
//! What a member's server says about their repo in a space is not signed, since
//! a signature could be shown to anyone. It has a MAC instead, which only the
//! two who hold its key can check, and either of whom could have made it. An
//! account has a key on P-256 for this, apart from the one it signs with, and
//! its DID document gives the public half as `#atproto_kem`. Whoever asks makes
//! a key for the occasion, and sends the public half: the key share. Each side
//! puts its own secret and the other's public key together.
//!
//! How that comes to 32 bytes is HPKE's export (RFC 9180), with its suite
//! DHKEM(P-256, HKDF-SHA256), HKDF-SHA256 and nothing encrypted. Of HPKE no
//! more than this is needed, and it is a dozen HMACs, written out here in the
//! RFC's words. Every output is 32 bytes long, so that HKDF's second step is
//! one HMAC each time.
//!
//! A key share is somebody else's to choose, and one that is not on the curve
//! could be chosen so as to give the secret away bit by bit. It is refused when
//! it is read. P-256 has no points of a small order that would need a look of
//! their own.

use core::fmt;
use hmac::{Hmac, Mac};
use p256::ecdsa::{SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use sha2::Sha256;
use solarpds_repo::PublicKey;

/// What HPKE calls the part of it that agrees on a secret: DHKEM(P-256,
/// HKDF-SHA256).
const KEM: &[u8] = b"KEM\x00\x10";
/// What it calls the whole: that, HKDF-SHA256, and export only.
const SUITE: &[u8] = b"HPKE\x00\x10\x00\x01\xff\xff";
/// What atproto uses it for.
const INFO: &[u8] = b"atproto-mac";

/// An account's key for agreeing on the keys of MACs.
#[derive(Clone)]
pub struct KemKey(SigningKey);

impl fmt::Debug for KemKey {
    /// Says nothing of the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KemKey")
    }
}

impl KemKey {
    /// The key with these 32 bytes. `None` for the few that are not a key:
    /// zero, and what is as large as the curve's order or larger.
    pub fn from_bytes(bytes: &[u8; 32]) -> Option<KemKey> {
        SigningKey::from_slice(bytes).ok().map(KemKey)
    }

    /// The public half, for the DID document.
    pub fn public(&self) -> PublicKey {
        PublicKey::P256(*self.0.verifying_key())
    }

    /// The key of a MAC for whoever sent `key_share`, a point on P-256 as SEC1
    /// writes one, compressed or not. `None` if it is no such point.
    ///
    /// This takes about as long as checking a signature. The same key share
    /// always gives the same.
    pub fn export(&self, key_share: &[u8]) -> Option<[u8; 32]> {
        self.export_for(key_share, INFO, b"")
    }

    /// HPKE's export, with everything that can be chosen in it.
    fn export_for(&self, key_share: &[u8], info: &[u8], context: &[u8]) -> Option<[u8; 32]> {
        // SEC1 has a form without a sign, too, which the library would take.
        if !matches!(key_share.first(), Some(2..=4)) {
            return None;
        }
        let theirs = VerifyingKey::from_sec1_bytes(key_share).ok()?;
        let point =
            p256::ProjectivePoint::from(*theirs.as_affine()) * *self.0.as_nonzero_scalar().as_ref();
        let point = point.to_affine().to_encoded_point(false);

        // Section 4.1: the secret the two have in common.
        let eae_prk = extract(KEM, b"", b"eae_prk", point.x()?)?;
        let (theirs, ours) = (
            uncompressed(&theirs)?,
            uncompressed(self.0.verifying_key())?,
        );
        let common = expand(KEM, &eae_prk, b"shared_secret", &[&theirs, &ours])?;

        // Section 5.1: the key schedule, in base mode and with no key of old.
        let psk_id_hash = extract(SUITE, b"", b"psk_id_hash", b"")?;
        let info_hash = extract(SUITE, b"", b"info_hash", info)?;
        let secret = extract(SUITE, &common, b"secret", b"")?;
        let exporter = expand(SUITE, &secret, b"exp", &[b"\0", &psk_id_hash, &info_hash])?;

        // Section 5.3: the export.
        expand(SUITE, &exporter, b"sec", &[context])
    }
}

/// A point as SEC1 writes it with both coordinates: `04`, x and y.
pub(crate) fn uncompressed(key: &VerifyingKey) -> Option<[u8; 65]> {
    key.to_encoded_point(false).as_bytes().try_into().ok()
}

/// The RFC's `LabeledExtract`: HKDF's first step.
fn extract(suite: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]) -> Option<[u8; 32]> {
    hmac(salt, &[b"HPKE-v1", suite, label, ikm])
}

/// The RFC's `LabeledExpand` to 32 bytes: HKDF's second step. `info` is its
/// `info`, in parts.
fn expand(suite: &[u8], prk: &[u8; 32], label: &[u8], info: &[&[u8]]) -> Option<[u8; 32]> {
    let mut mac = keyed(prk)?;
    // How many bytes are wanted goes first, in two.
    mac.update(&[0, 32]);
    for part in [b"HPKE-v1", suite, label].iter().chain(info) {
        mac.update(part);
    }
    // Which of HKDF's blocks this is: the first and only.
    mac.update(&[1]);
    Some(mac.finalize().into_bytes().into())
}

/// HMAC-SHA256 of these parts, one after the other. It takes a key of any
/// length, so there is always an answer.
pub(crate) fn hmac(key: &[u8], parts: &[&[u8]]) -> Option<[u8; 32]> {
    let mut mac = keyed(key)?;
    for part in parts {
        mac.update(part);
    }
    Some(mac.finalize().into_bytes().into())
}

/// An HMAC-SHA256 that has its key and nothing else yet.
fn keyed(key: &[u8]) -> Option<Hmac<Sha256>> {
    Hmac::new_from_slice(key).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::common::{hex, unhex, vectors};
    use alloc::vec::Vec;

    fn key(hex: &serde_json::Value) -> KemKey {
        let bytes: [u8; 32] = unhex(hex.as_str().unwrap()).try_into().unwrap();
        KemKey::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn hpkes_own_vector_comes_out_right_with_each_context() {
        let file = vectors("hpke-official.json");
        let case = &file[0];
        let bytes = |name: &str| unhex(case[name].as_str().unwrap());
        assert_eq!((&case["kem_id"], &case["kdf_id"]), (&16.into(), &1.into()));
        assert_eq!(
            (&case["aead_id"], &case["mode"]),
            (&65535.into(), &0.into())
        );
        let key = key(&case["skRm"]);
        let PublicKey::P256(public) = key.public() else {
            panic!("a KEM key is on P-256");
        };
        assert_eq!(uncompressed(&public).unwrap().to_vec(), bytes("pkRm"));
        let exports = case["exports"].as_array().unwrap();
        for export in exports {
            let context = unhex(export["exporter_context"].as_str().unwrap());
            let out = key.export_for(&bytes("enc"), &bytes("info"), &context);
            assert_eq!(
                hex(&out.unwrap()),
                export["exported_value"].as_str().unwrap()
            );
        }
        assert_eq!(exports.len(), 3);
    }

    #[test]
    fn a_macs_key_is_the_one_the_reference_agrees_on() {
        let file = vectors("kem.json");
        let cases = file["good"].as_array().unwrap();
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let text = |name: &str| case[name].as_str().unwrap();
            let key = key(&case["skR"]);
            assert_eq!(key.public().to_did_key(), text("pkR_did"), "{name}");
            let whole = unhex(text("enc_uncompressed"));
            let out = key.export(&whole).unwrap();
            assert_eq!(hex(&out), text("shared_secret"), "{name}");
            // The same point written the short way is the same key share.
            let sign = 2 + (whole[64] & 1);
            let short: Vec<u8> = [&[sign], &whole[1..33]].concat();
            assert_eq!(key.export(&short), Some(out), "{name}");
        }
        assert_eq!(cases.len(), 3);
    }

    #[test]
    fn what_is_not_a_point_on_the_curve_is_no_key_share() {
        let file = vectors("kem.json");
        let key = key(&file["good"][0]["skR"]);
        let whole = unhex(file["good"][0]["enc_uncompressed"].as_str().unwrap());
        assert!(key.export(&whole).is_some());
        // Each bit of it changed: the point is off the curve, or it is no point.
        for bit in 0..65 * 8 {
            let mut other = whole.clone();
            other[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(key.export(&other), None, "{bit}");
        }
        for len in 0..65 {
            // The first 33 bytes begin as a long point does and not a short one.
            assert_eq!(key.export(&whole[..len]), None, "{len}");
        }
        let with_tag = |tag: u8, len: usize| [&[tag], &whole[1..len]].concat();
        // The point at infinity, the form without a sign and the hybrid forms.
        for bad in [
            with_tag(0, 1),
            with_tag(5, 33),
            with_tag(6, 65),
            with_tag(7, 65),
        ] {
            assert_eq!(key.export(&bad), None, "{}", hex(&bad));
        }
        let mut longer = whole;
        longer.push(0);
        assert_eq!(key.export(&longer), None);
        // The generator of K-256, which is a point on another curve.
        let other = "0479be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798\
                     483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8";
        assert_eq!(key.export(&unhex(other)), None);
    }

    #[test]
    fn a_key_is_not_zero_nor_as_large_as_the_order_of_the_curve() {
        let order = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551";
        let mut bytes: [u8; 32] = unhex(order).try_into().unwrap();
        assert!(KemKey::from_bytes(&bytes).is_none());
        bytes[31] -= 1;
        assert!(KemKey::from_bytes(&bytes).is_some());
        assert!(KemKey::from_bytes(&[0; 32]).is_none());
        assert!(KemKey::from_bytes(&[0xff; 32]).is_none());
    }

    #[test]
    fn a_key_is_not_written_where_it_is_printed() {
        let key = KemKey::from_bytes(&[0x41; 32]).unwrap();
        assert_eq!(alloc::format!("{key:?}"), "KemKey");
    }
}
