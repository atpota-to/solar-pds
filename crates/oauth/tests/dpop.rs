//! Proofs, held against what the reference answers to each, and the ways a
//! proof could be used for something it was not made for.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{key, never, public, token, vectors, verify};
use solarpds_oauth::dpop::{Nonces, Proof, ProofError, Replays, UseError, check, counter};
use solarpds_oauth::jwt::JwtError;
use solarpds_repo::token::{base64url, from_base64url};

/// The nonces a vector file was made with.
fn nonces(secret: &[u8]) -> Nonces {
    Nonces::new(secret.try_into().unwrap())
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// What the reference says of a proof: its thumbprint and name, or the error
/// and its description.
type Answer<'a> = Result<(&'a str, &'a str), (&'a str, &'a str)>;

/// Whether ours and the reference's answer to a proof are the same.
fn compare(name: &str, ours: &Result<Proof, ProofError>, want: Answer) {
    match (ours, want) {
        (Ok(proof), Ok(want)) => {
            assert_eq!((proof.jkt.as_str(), proof.jti.as_str()), want, "{name}");
        }
        (Err(e), Err((code, why))) => {
            assert_eq!(e.code(), code, "{name}");
            assert_eq!(e.to_string(), why, "{name}");
        }
        _ => panic!("{name}: ours {ours:?}, the reference's {want:?}"),
    }
}

/// Proofs the reference refuses for their times alone, which this server
/// does not hold against a clock.
const TIMES: [&str; 4] = [
    "bad-iat-191-old",
    "bad-iat-181-ahead",
    "exp long past",
    "nbf far ahead",
];

/// Proofs with no nonce and another fault that the reference names first.
/// This server looks for that only once the nonce is good.
const NONCE_FIRST: [&str; 2] = [
    "no nonce, signature of another key",
    "no nonce, iat an hour old",
];

/// Proofs the reference takes and this server refuses, and what it says of
/// them.
const STRICTER: [(&str, &str); 21] = [
    // Every algorithm but the one atproto asks everyone to have.
    ("es256k-low-s-resource", "the algorithm must be ES256"),
    ("es256k-high-s-resource", "the algorithm must be ES256"),
    ("rs256-resource", "the algorithm must be ES256"),
    ("es384-resource", "the algorithm must be ES256"),
    ("eddsa-resource", "the algorithm must be ES256"),
    // A number that is not whole and a key given twice are not in atproto's
    // data model, which is how the JSON is read.
    ("iat with a fraction", "every number must be whole"),
    ("a claim too big for 64 bits", "every number must be whole"),
    ("jti given twice", "JWT Claims Set must be"),
    // What only a browser's way of reading a URL puts right.
    ("htu a port left empty", "\"htu\" mismatch"),
    ("htu an empty name", "\"htu\" must not contain"),
    ("htu a dot segment", "\"htu\" mismatch"),
    ("htu backslashes", "\"htu\" is not a valid URL"),
    ("htu one slash", "\"htu\" is not a valid URL"),
    ("htu spaces round it", "\"htu\" mismatch"),
    // The one extension the reference knows is about tokens unlike these.
    ("crit b64", "no \"crit\" extension"),
    ("jwk with d null", "the key is a private key"),
    // One key, one spelling, one thumbprint.
    ("jwk with x padded", "the key is not a point"),
    (
        "jwk whose x has its first zero left out",
        "the key is not a point",
    ),
    ("signature padded", "signature verification failed"),
    ("header padded", "JWS Protected Header is invalid"),
    // Names have to be remembered.
    ("a jti of 257 bytes", "\"jti\" is over 256 bytes"),
];

/// Proofs that both refuse, where ours says it in other words.
const REWORDED: [(&str, &str); 14] = [
    ("bad-jwk-private", "the key is a private key"),
    ("bad-alg-none", "the algorithm must be ES256"),
    ("bad-alg-k256-with-p256-jwk", "the algorithm must be ES256"),
    ("bad-jwk-oct-hs256", "the algorithm must be ES256"),
    ("bad-crit-unknown", "no \"crit\" extension is supported"),
    ("bad-jwk-off-curve", "the key is not a point on P-256"),
    ("htu another scheme", "DPoP \"htu\" mismatch"),
    ("alg in lower case", "the algorithm must be ES256"),
    ("alg missing", "the algorithm must be ES256"),
    ("crit empty", "no \"crit\" extension is supported"),
    ("crit null", "no \"crit\" extension is supported"),
    ("jwk with no y", "the key is not a point on P-256"),
    (
        "jwk with x and y the other way round",
        "the key is not a point on P-256",
    ),
    ("header a list", "JWS Protected Header is invalid"),
];

/// How many proofs were answered in each way.
#[derive(Debug, Default, PartialEq)]
struct Tally {
    good: usize,
    refused: usize,
    stricter: usize,
    reworded: usize,
    times: usize,
    nonce_first: usize,
}

/// Holds our answer to a proof against the reference's, or against what the
/// lists above say of it.
fn judge(tally: &mut Tally, name: &str, ours: &Result<Proof, ProofError>, want: Answer) {
    let listed = |list: &[(&str, &'static str)]| {
        let found = list.iter().find(|(listed, _)| *listed == name);
        found.map(|(_, words)| *words)
    };
    if TIMES.contains(&name) {
        assert_eq!(want.unwrap_err().0, "invalid_dpop_proof", "{name}");
        assert!(ours.is_ok(), "{name}: {ours:?}");
        tally.times += 1;
    } else if NONCE_FIRST.contains(&name) {
        assert_eq!(want.unwrap_err().0, "invalid_dpop_proof", "{name}");
        let words = "Authorization server requires nonce in DPoP proof";
        compare(name, ours, Err(("use_dpop_nonce", words)));
        tally.nonce_first += 1;
    } else if let Some(words) = listed(&STRICTER) {
        assert!(want.is_ok(), "{name}");
        let e = ours.as_ref().unwrap_err();
        assert_eq!(e.code(), "invalid_dpop_proof", "{name}");
        assert!(e.to_string().contains(words), "{name}: {e}");
        tally.stricter += 1;
    } else if let Some(words) = listed(&REWORDED) {
        let e = ours.as_ref().unwrap_err();
        assert_eq!(e.code(), want.unwrap_err().0, "{name}");
        assert!(e.to_string().ends_with(words), "{name}: {e}");
        tally.reworded += 1;
    } else {
        compare(name, ours, want);
        if want.is_ok() {
            tally.good += 1;
        } else {
            tally.refused += 1;
        }
    }
}

#[test]
fn the_first_vectors_are_answered_as_the_reference_answers_them() {
    let file = vectors("dpop.json");
    let nonces = nonces(&unhex(file["dpop_secret_hex"].as_str().unwrap()));
    let mut tally = Tally::default();
    for case in file["proofs"].as_array().unwrap() {
        let ours = check(
            case["proof"].as_str().unwrap(),
            case["http_method"].as_str().unwrap(),
            case["http_url"].as_str().unwrap(),
            &nonces,
            file["now_ms"].as_u64().unwrap(),
            case["access_token"].as_str(),
            verify,
        );
        let expect = &case["expect"];
        let text = |name: &str| expect[name].as_str().unwrap();
        let want = if expect["ok"].as_bool().unwrap() {
            Ok((text("jkt"), text("jti")))
        } else {
            Err((text("error"), text("error_description")))
        };
        judge(&mut tally, case["name"].as_str().unwrap(), &ours, want);
    }
    let want = Tally {
        good: 9,
        refused: 18,
        stricter: 5,
        reworded: 6,
        times: 2,
        nonce_first: 0,
    };
    assert_eq!(tally, want);
}

#[test]
fn faults_together_and_odd_forms_are_answered_as_the_reference_answers_them() {
    let file = vectors("proofs.json");
    let secret = from_base64url(file["nonce_secret"].as_str().unwrap()).unwrap();
    let nonces = nonces(&secret);
    let mut tally = Tally::default();
    for case in file["proofs"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let ours = check(
            case["proof"].as_str().unwrap(),
            case["method"].as_str().unwrap(),
            case["url"].as_str().unwrap(),
            &nonces,
            file["now_ms"].as_u64().unwrap(),
            case["access_token"].as_str(),
            verify,
        );
        if name == "a jti of 9,000 characters" {
            // Too long a token, wherever the length is.
            assert_eq!(ours, Err(ProofError::Token(JwtError::TooLong)));
            continue;
        }
        let answer = &case["answer"];
        let text = |name: &str| answer[name].as_str().unwrap();
        let want = if answer["error"].is_null() {
            Ok((text("jkt"), text("jti")))
        } else {
            Err((text("error"), text("description")))
        };
        judge(&mut tally, name, &ours, want);
    }
    let want = Tally {
        good: 22,
        refused: 53,
        stricter: 16,
        reworded: 8,
        times: 2,
        nonce_first: 2,
    };
    assert_eq!(tally, want);
}

#[test]
fn nonces_are_made_and_taken_as_the_reference_makes_and_takes_them() {
    let file = vectors("dpop.json");
    let nonces = nonces(&unhex(file["dpop_secret_hex"].as_str().unwrap()));
    let cases = file["nonce_derivation"].as_array().unwrap();
    assert!(cases.len() >= 6);
    for case in cases {
        let now_ms = case["now_ms"].as_u64().unwrap();
        let count = case["counter"].as_u64().unwrap();
        assert_eq!(counter(now_ms), count);
        assert_eq!(nonces.current(now_ms), case["served_in_header"]);
        for (i, nonce) in case["accepted"].as_array().unwrap().iter().enumerate() {
            // In the first minute there was none before, and the reference,
            // which counts from 1970, makes one for minute -1.
            let want = (count + i as u64).checked_sub(1);
            assert_eq!(nonces.accepts(now_ms, nonce.as_str().unwrap()), want);
        }
    }
    // Given 40.5 seconds into a minute, as the file has it.
    let given = file["now_ms"].as_u64().unwrap() / 60_000 * 60_000 + 40_500;
    let nonce = nonces.current(given);
    for case in file["nonce_lifetime"].as_array().unwrap() {
        let after = (case["seconds_after_issue"].as_f64().unwrap() * 1000.0) as u64;
        assert_eq!(
            nonces.accepts(given + after, &nonce).is_some(),
            case["accepted"].as_bool().unwrap(),
            "{after} ms after"
        );
    }
}

#[test]
fn the_proof_printed_in_the_rfc_lacks_only_a_nonce() {
    let rfc = &vectors("dpop.json")["rfc9449"];
    let ask = |method| {
        check(
            rfc["proof"].as_str().unwrap(),
            method,
            "https://server.example.com/token",
            &Nonces::new(&[1; 32]),
            0,
            None,
            never,
        )
    };
    assert_eq!(ask("POST").unwrap_err().code(), "use_dpop_nonce");
    assert_eq!(ask("GET").unwrap_err().code(), "invalid_dpop_proof");
}

const HERE: &str = "https://pds.example/xrpc/com.atproto.repo.createRecord";
const ACCESS: &str = "a.b.c";

/// A proof for a POST to [`HERE`] with [`ACCESS`], signed with key 1, after
/// `change` has been at its header and its claims.
fn made(
    nonces: &Nonces,
    change: impl Fn(&mut serde_json::Value, &mut serde_json::Value),
) -> String {
    let (secret, jwk) = key(1);
    let mut header = serde_json::json!({"typ": "dpop+jwt", "alg": "ES256", "jwk": jwk});
    let mut claims = serde_json::json!({
        "jti": "one",
        "htm": "POST",
        "htu": HERE,
        "iat": 1_798_000_000,
        "nonce": nonces.current(0),
        "ath": base64url(&solarpds_drisl::sha256(ACCESS.as_bytes())),
    });
    change(&mut header, &mut claims);
    token(&secret, &header.to_string(), &claims.to_string())
}

#[test]
fn a_proof_is_good_for_its_own_request_only() {
    let nonces = Nonces::new(&[7; 32]);
    let proof = made(&nonces, |_, _| {});
    let ask = |method, url, token| check(&proof, method, url, &nonces, 0, token, verify);

    let good = ask("POST", HERE, Some(ACCESS)).unwrap();
    assert_eq!(good.jkt, public(&key(1).1).thumbprint());
    assert_eq!((good.jti.as_str(), good.counter), ("one", 1));
    assert_eq!(good.iat, 1_798_000_000);
    // A query is no part of what is proved.
    let query = format!("{HERE}?a=b");
    assert_eq!(ask("POST", &query, Some(ACCESS)).unwrap(), good);

    let other = "https://pds.example/xrpc/com.atproto.repo.deleteRecord";
    let refused = [
        ask("GET", HERE, Some(ACCESS)),
        ask("POST", other, Some(ACCESS)),
        ask(
            "POST",
            "https://other.example/xrpc/com.atproto.repo.createRecord",
            Some(ACCESS),
        ),
        ask("POST", HERE, Some("a.b.d")),
        ask("POST", HERE, Some("")),
        ask("POST", HERE, None),
    ];
    for (i, answer) in refused.into_iter().enumerate() {
        assert_eq!(answer.unwrap_err().code(), "invalid_dpop_proof", "case {i}");
    }
    // Another server's nonces, or this one's from before a restart.
    let others = Nonces::new(&[8; 32]);
    let answer = check(&proof, "POST", HERE, &others, 0, Some(ACCESS), never);
    assert_eq!(answer.unwrap_err().code(), "use_dpop_nonce");
}

#[test]
fn a_signature_is_checked_only_when_nothing_else_is_wrong() {
    let nonces = Nonces::new(&[7; 32]);
    let later = nonces.current(600_000);
    // `never` ends the test if it is asked.
    for (code, part, name, to) in [
        ("use_dpop_nonce", "claims", "nonce", "".into()),
        ("use_dpop_nonce", "claims", "nonce", later.into()),
        ("invalid_dpop_proof", "claims", "nonce", 1.into()),
        ("invalid_dpop_proof", "claims", "ath", "A".into()),
        ("invalid_dpop_proof", "claims", "jti", "".into()),
        ("invalid_dpop_proof", "claims", "iat", "1".into()),
        ("invalid_dpop_proof", "claims", "htm", "post".into()),
        ("invalid_dpop_proof", "claims", "htu", "/".into()),
        ("invalid_dpop_proof", "header", "typ", "JWT".into()),
        ("invalid_dpop_proof", "header", "alg", "none".into()),
        ("invalid_dpop_proof", "header", "crit", "x".into()),
        ("invalid_dpop_proof", "header", "jwk", serde_json::json!({})),
    ] {
        let proof = made(&nonces, |header, claims| {
            let part = if part == "header" { header } else { claims };
            part[name] = to.clone();
        });
        let answer = check(&proof, "POST", HERE, &nonces, 0, Some(ACCESS), never);
        assert_eq!(answer.unwrap_err().code(), code, "{name}: {to}");
    }
    // Neither is one that cannot be one.
    let proof = made(&nonces, |_, _| {});
    let short = &proof[..proof.len() - 4];
    let answer = check(short, "POST", HERE, &nonces, 0, Some(ACCESS), never);
    assert_eq!(answer, Err(ProofError::Token(JwtError::Signature)));
}

#[test]
fn a_nonce_is_asked_for_before_the_key_is_looked_at() {
    let nonces = Nonces::new(&[7; 32]);
    let proof = made(&nonces, |header, claims| {
        header["jwk"] = 1.into();
        claims["nonce"] = "".into();
        claims["ath"] = 1.into();
    });
    let answer = check(&proof, "POST", HERE, &nonces, 0, Some(ACCESS), never);
    assert_eq!(answer.unwrap_err().code(), "use_dpop_nonce");
}

#[test]
fn the_times_in_a_proof_are_not_held_against_a_clock() {
    let nonces = Nonces::new(&[7; 32]);
    let ask = |iat: serde_json::Value| {
        let proof = made(&nonces, |_, claims| {
            claims["iat"] = iat.clone();
            // indigo's proofs end 30 seconds after they are made.
            claims["exp"] = 30.into();
            claims["nbf"] = i64::MAX.into();
        });
        check(&proof, "POST", HERE, &nonces, 0, Some(ACCESS), verify).map(|proof| proof.iat)
    };
    for iat in [0, -1, 1_798_000_000, i64::MAX, i64::MIN] {
        assert_eq!(ask(iat.into()), Ok(iat));
    }
    let not_a_time = ProofError::Token(JwtError::NotATime("iat"));
    assert_eq!(ask("0".into()), Err(not_a_time));
    assert_eq!(ask(0.5.into()), Err(ProofError::Token(JwtError::Number)));
}

#[test]
fn a_name_is_1_to_256_bytes_long() {
    let nonces = Nonces::new(&[7; 32]);
    let ask = |jti: &str| {
        let proof = made(&nonces, |_, claims| claims["jti"] = jti.into());
        check(&proof, "POST", HERE, &nonces, 0, Some(ACCESS), verify).map(|proof| proof.jti)
    };
    // Bytes, not characters.
    for good in ["j", &"j".repeat(256), &"é".repeat(128)] {
        assert_eq!(ask(good).as_deref(), Ok(good));
    }
    for bad in ["", &"j".repeat(257), &"é".repeat(129)] {
        assert_eq!(ask(bad).unwrap_err().code(), "invalid_dpop_proof");
    }
}

#[test]
fn a_nonce_is_good_from_the_first_minute_after_the_start_and_for_two_to_three() {
    let nonces = Nonces::new(&[7; 32]);
    for (given, until) in [(0, 180_000), (59_999, 180_000), (60_000, 240_000)] {
        let nonce = nonces.current(given);
        assert_eq!(nonce.len(), 43);
        assert!(nonces.accepts(given, &nonce).is_some());
        assert!(nonces.accepts(until - 1, &nonce).is_some());
        assert_eq!(nonces.accepts(until, &nonce), None);
    }
    // One that is not given out yet is not taken.
    let early = nonces.current(60_000);
    assert_eq!(nonces.accepts(59_999, &early), None);
    assert_eq!(nonces.accepts(60_000, &early), Some(2));
    for bad in ["", "A", &"A".repeat(43), &"A".repeat(8000), "é"] {
        assert_eq!(nonces.accepts(0, bad), None);
    }
    // As long as a clock can run.
    let last = nonces.current(u64::MAX);
    assert!(nonces.accepts(u64::MAX, &last).is_some());
}

#[test]
fn changing_any_one_character_of_a_proof_spoils_it() {
    let nonces = Nonces::new(&[7; 32]);
    let proof = made(&nonces, |_, _| {});
    let ask = |proof: &str| check(proof, "POST", HERE, &nonces, 0, Some(ACCESS), verify);
    assert!(ask(&proof).is_ok());
    // Every seventh character, since each may cost a signature to check, and
    // the last ones, which hold bits that say nothing.
    for at in (0..proof.len())
        .step_by(7)
        .chain(proof.len() - 2..proof.len())
    {
        let mut bytes = proof.clone().into_bytes();
        bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
        let changed = String::from_utf8(bytes).unwrap();
        assert!(ask(&changed).is_err(), "character {at}");
    }
    // And cutting it short anywhere, or putting anything after it.
    for end in (0..proof.len()).step_by(11) {
        assert!(ask(&proof[..end]).is_err(), "cut at {end}");
    }
    for more in [" ", "=", ".", "\0", "A", ", "] {
        assert!(ask(&format!("{proof}{more}")).is_err(), "{more:?} after");
        assert!(ask(&format!("{more}{proof}")).is_err(), "{more:?} before");
    }
}

#[test]
fn a_proof_is_used_once_by_each_session() {
    let nonces = Nonces::new(&[7; 32]);
    let proof = made(&nonces, |_, _| {});
    let mut replays = Replays::new(&[7; 32], 8, 8);
    let mut send = |now_ms: u64, session: &[u8]| -> Result<_, ProofError> {
        let proof = check(&proof, "POST", HERE, &nonces, now_ms, Some(ACCESS), verify)?;
        let now = counter(now_ms);
        Ok(replays.first_use(proof.counter, now, (b"owner", session), &proof.jti))
    };
    assert_eq!(send(0, b"a"), Ok(Ok(())));
    assert_eq!(send(0, b"b"), Ok(Ok(())));
    // For as long as the nonce is taken, the use is remembered.
    for now_ms in [0, 59_999, 60_000, 120_000, 179_999] {
        assert_eq!(send(now_ms, b"a"), Ok(Err(UseError::Again)), "{now_ms}");
    }
    let stale = send(180_000, b"a").unwrap_err();
    assert_eq!(stale.code(), "use_dpop_nonce");
}

#[test]
fn an_assertion_is_remembered_for_as_long_as_it_can_be_good() {
    // Wherever in a minute it first comes, and for the 90 seconds from half
    // a minute before it was made to a minute after.
    for first in [60_000, 90_000, 119_999] {
        let mut replays = Replays::new(&[7; 32], 8, 8);
        let mut send = |now_ms: u64, jti| {
            let now = counter(now_ms);
            let client = &b"https://app.example/client.json"[..];
            replays.first_use(now + 1, now, (client, client), jti)
        };
        assert_eq!(send(first, "a"), Ok(()));
        for after in [0, 1, 60_000, 90_000] {
            assert_eq!(send(first + after, "a"), Err(UseError::Again), "{after}");
        }
        assert_eq!(send(first + 180_000, "a"), Ok(()));
    }
}
