//! A probe: the parsers that take a stranger's bytes, by themselves.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use solarpds_drisl::{Value, from_json};
use solarpds_oauth::assertion::read_attestation;
use solarpds_repo::PublicKey;
use solarpds_repo::token::base64url;
use solarpds_space::{CredentialUse, Kind, MacRequest, Profile, Token};
use solarpds_syntax::{Did, SpaceRef};
use solarpds_testkit::Rng;

fn verify(key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool {
    use p256::ecdsa::signature::Verifier;
    let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(key).unwrap();
    p256::ecdsa::Signature::from_slice(signature).is_ok_and(|s| key.verify(message, &s).is_ok())
}

const LIKELY: &[u8] = b"\"\"{}[]:,\\u0e+-.#%;=()/*?\"0129 aAzZ\t'<>&~|_";

fn damage(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for _ in 0..=rng.index(4) {
        if out.is_empty() {
            break;
        }
        let at = rng.index(out.len());
        let end = (at + 1 + rng.index(24)).min(out.len());
        let new = if rng.chance(3, 4) {
            LIKELY[rng.index(LIKELY.len())]
        } else {
            rng.next_u64() as u8
        };
        match rng.below(8) {
            0 => out.truncate(at),
            1 => {
                let piece = out[at..end].to_vec();
                out.splice(at..at, piece);
            }
            2 => {
                out.drain(at..end);
            }
            3 => out[at] = new,
            4 => out.insert(at, new),
            5 => out[at] ^= 1 << rng.below(8),
            6 => {
                let n: [&[u8]; 12] = [
                    b"9223372036854775808",
                    b"-9223372036854775809",
                    b"1e999",
                    b"null",
                    b"true",
                    b"\\ud800",
                    b"\\u0000",
                    b"999999999999999",
                    b"[[[[[[[[",
                    b"0.5",
                    b";a=1.",
                    "\u{1F600}".as_bytes(),
                ];
                let n = n[rng.index(n.len())];
                out.splice(at..end, n.iter().copied());
            }
            _ => {
                let other = rng.index(out.len());
                out.swap(at, other);
            }
        }
    }
    out
}

fn vectors(name: &str) -> serde_json::Value {
    let path = format!(
        "{}/../../tests/vectors/spaces/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn loops() {
    let rounds: u64 = std::env::var("ROUNDS").map_or(4_000, |r| r.parse().unwrap());
    let file = vectors("credential-signature.json");
    let h = |n: &str| file["cases"][0]["headers"][n].as_str().unwrap().to_owned();
    let key = PublicKey::from_did_key(file["cases"][0]["cnf_kid"].as_str().unwrap()).unwrap();
    let whole = [
        "authorization",
        "atproto-space-audience",
        "signature-input",
        "signature",
    ]
    .map(h);
    let credential = whole[0].split_once(' ').unwrap().1.to_owned();
    let attest = vectors("client-attestation.json")["cases"][0]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let delegation = vectors("tokens.json")["written"][0]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let share = file["cases"][0]["cnf_kid"].as_str().unwrap();
    let accept = format!(
        "mac=(\"atproto-space-commit\";sf);keyid=\"{share}\";tag=\"atproto-space-commit\";alg=\"hmac-sha256\", x=1;b=?0, y=(1 2.5 :aa==:);z"
    );
    let mut n = [0u64; 12];
    for seed in [101, 202, 303] {
        let mut rng = Rng::new(seed);
        for _ in 0..rounds {
            // Tokens: the whole, or one part of it before it is encoded.
            for (at, (kind, text)) in [
                (Kind::Delegation, &delegation),
                (Kind::Credential, &credential),
            ]
            .into_iter()
            .enumerate()
            {
                let parts: Vec<&str> = text.split('.').collect();
                let mut own: Vec<String> = parts.iter().map(|p| (*p).to_owned()).collect();
                let which = rng.index(3);
                if which < 2 {
                    let raw = solarpds_repo::token::from_base64url(parts[which]).unwrap();
                    own[which] = base64url(&damage(&mut rng, &raw));
                } else {
                    own = vec![
                        String::from_utf8_lossy(&damage(&mut rng, text.as_bytes())).into_owned(),
                    ];
                }
                let text = own.join(".");
                if let Ok(token) = Token::read(kind, &text) {
                    n[at] += 1;
                    assert!(
                        Did::new(&token.iss).is_ok()
                            && token.space().is_some()
                            && !token.jti.is_empty()
                    );
                    let _ = token.in_time(rng.next_u64());
                    let _ = token.in_time(1_798_000_001);
                }
            }
            let parts: Vec<&str> = attest.split('.').collect();
            let which = rng.index(2);
            let raw = solarpds_repo::token::from_base64url(parts[which]).unwrap();
            let mut own: Vec<String> = parts.iter().map(|p| (*p).to_owned()).collect();
            own[which] = base64url(&damage(&mut rng, &raw));
            n[2] += u64::from(read_attestation(&own.join(".")).is_ok());
            // The headers.
            let mut sent = whole.clone();
            let which = rng.index(4);
            sent[which] =
                String::from_utf8_lossy(&damage(&mut rng, whole[which].as_bytes())).into_owned();
            let used = CredentialUse {
                authorization: &sent[0],
                audience: &sent[1],
                signature_input: &sent[2],
                signature: &sent[3],
            };
            if used.check(&key, verify).is_ok() {
                n[3] += 1;
                assert_eq!(sent[0].trim_matches([' ', '\t']), whole[0]);
                assert_eq!(sent[1].trim_matches([' ', '\t']), whole[1]);
            }
            let asked = String::from_utf8_lossy(&damage(&mut rng, accept.as_bytes())).into_owned();
            for profile in [Profile::Commit, Profile::Record] {
                if let Ok(Some(found)) = MacRequest::find(&asked, profile) {
                    n[4] += 1;
                    // What is said back reads as what was asked for, and no
                    // line of a header is broken by it.
                    let back = found.answer(&[7; 32], "ver=1".into());
                    assert!(
                        back.signature_input
                            .bytes()
                            .all(|b| (0x20..0x7f).contains(&b)),
                        "{asked:?}"
                    );
                    let again = MacRequest::find(&back.signature_input, profile)
                        .unwrap()
                        .unwrap();
                    let twice = again.answer(&[7; 32], "ver=1".into());
                    assert_eq!(
                        (&back.signature_input, &back.signature),
                        (&twice.signature_input, &twice.signature),
                        "{asked:?}"
                    );
                }
            }
            let uri = "at:space/did:plc:ewvi7nxzyoun6zhxrhs64oiz/com.example.group/3kbcq3p7ad400";
            let text = String::from_utf8_lossy(&damage(&mut rng, uri.as_bytes())).into_owned();
            if let Ok(space) = SpaceRef::new(&text) {
                n[5] += 1;
                assert_eq!(space.as_str(), text);
                assert!(text.bytes().all(|b| (0x21..0x7f).contains(&b)));
            }
            let json = br#"{"space":"at:space/did:plc:ewvi7nxzyoun6zhxrhs64oiz/com.example.group/3kbcq3p7ad400","repo":"did:web:a.test","repoRev":"3kbcq3p7ad400","data":{"$bytes":"CQkJ"},"credentials":["a\u00e9",{"b":[1,-2,{"$link":"bafkreihffx5a2e7k5uwrmmgofbvzujc5cmw5h4espouwuxt3liqoflx3ee"}]}],"n":null,"t":true}"#;
            let bytes = damage(&mut rng, json);
            if let Ok(value) = from_json(&bytes) {
                n[6] += 1;
                let (mut whole, mut out) = (Vec::new(), Vec::new());
                assert!(value.encode(&mut whole));
                solarpds_drisl::to_json(&whole, &mut out).unwrap();
                assert_eq!(from_json(&out).unwrap(), value);
            }
        }
    }
    println!(
        "seeds 101 202 303, {rounds} rounds each; read: delegation {} credential {} attestation {} headers {} mac {} space {} json {}",
        n[0], n[1], n[2], n[3], n[4], n[5], n[6]
    );
}
