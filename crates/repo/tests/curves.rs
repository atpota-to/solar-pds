//! What the curves sign and refuse, so that a change of their library shows.
//!
//! `data/curves.txt` was made with the library as it is in December 2026: keys,
//! what they sign, and what is refused. The same key and message must go on
//! giving the same signature to the byte, and nothing may be taken that was
//! refused. The cases at the edges were made with plain arithmetic and no curve
//! library, so they say what is right and not only what was.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_repo::{Curve, KeyError, PublicKey, SigningKey};
use solarpds_testkit::{Rng, hex};

/// The lines of the file that begin with `kind`: the curve, and the words that
/// come after it.
fn lines(kind: &str) -> Vec<(Curve, Vec<&'static str>)> {
    let mut found = vec![];
    for line in include_str!("data/curves.txt").lines() {
        let words: Vec<&str> = line.split(' ').collect();
        if words[0] == kind {
            found.push((curve(words[1]), words[2..].to_vec()));
        }
    }
    found
}

fn curve(name: &str) -> Curve {
    match name {
        "K256" => Curve::K256,
        "P256" => Curve::P256,
        other => panic!("no curve: {other}"),
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_key_signs_as_it_always_did() {
    let cases = lines("sign");
    for (curve, words) in &cases {
        let [secret, message, public, signature] = words[..] else {
            panic!("{words:?}");
        };
        let key = SigningKey::from_bytes(*curve, &hex(secret)).unwrap();
        // An empty message is written as nothing between two spaces.
        let message = hex(message);
        assert_eq!(key.public().to_multikey(), public, "{secret}");
        assert_eq!(to_hex(&key.sign(&message)), signature, "{secret}");
        assert_eq!(to_hex(&key.to_bytes()), secret);
        let key = PublicKey::from_multikey(public).unwrap();
        assert_eq!(key.verify(&message, &hex(signature)), Ok(()), "{secret}");
    }
    assert_eq!(cases.len(), 80);
}

/// Many more than there is room for in a file, held by one hash over all.
#[test]
fn a_thousand_more_keys_sign_as_they_always_did() {
    for (curve, words) in lines("many") {
        let mut rng = Rng::new(26);
        let mut all = vec![];
        for _ in 0..1000 {
            let secret = rng.bytes(32);
            let len = rng.index(300);
            let message = rng.bytes(len);
            let key = SigningKey::from_bytes(curve, &secret).unwrap();
            all.extend(key.public().to_multikey().bytes());
            all.extend(key.sign(&message));
        }
        assert_eq!(to_hex(&solarpds_drisl::sha256(&all)), words[0], "{curve:?}");
    }
}

#[test]
fn signatures_at_the_edges_are_judged_as_they_were() {
    let cases = lines("check");
    for (curve, words) in &cases {
        let [public, message, signature, verdict, what] = words[..] else {
            panic!("{words:?}");
        };
        let key = PublicKey::from_multikey(public).unwrap();
        assert_eq!(key.curve(), *curve);
        let (message, signature) = (hex(message), hex(signature));
        let strict = key.verify(&message, &signature).is_ok();
        let either = key.verify_either(&message, &signature).is_ok();
        let want = match verdict {
            "low" => (true, true),
            "high" => (false, true),
            "no" => (false, false),
            other => panic!("no verdict: {other}"),
        };
        assert_eq!((strict, either), want, "{curve:?} {what}");
        // One of another length is none, whatever is left out or added.
        for len in 0..64 {
            assert!(key.verify_either(&message, &signature[..len]).is_err());
        }
        let longer = [&signature[..], &[0]].concat();
        assert!(key.verify_either(&message, &longer).is_err());
    }
    assert_eq!(cases.len(), 2 * 25);
}

#[test]
fn public_keys_are_read_and_refused_as_they_were() {
    let cases = lines("point");
    for (curve, words) in &cases {
        let [point, want, what] = words[..] else {
            panic!("{words:?}");
        };
        let got = PublicKey::from_sec1_multibase(*curve, point).map(|key| key.to_multikey());
        let want = match want {
            "no" => Err(KeyError::InvalidKey),
            key => Ok(key.to_owned()),
        };
        assert_eq!(got, want, "{curve:?} {what}");
    }
    assert_eq!(cases.len(), 54);
}

#[test]
fn private_keys_that_are_none_are_refused_as_they_were() {
    let cases = lines("secret");
    for (curve, words) in &cases {
        let got = SigningKey::from_bytes(*curve, &hex(words[0]));
        assert_eq!(got.err(), Some(KeyError::InvalidKey), "{curve:?} {words:?}");
    }
    assert_eq!(cases.len(), 2 * 7);
}
