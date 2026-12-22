//! Client assertions, held against what the reference answers to each.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{key, never, public, token, value, vectors, verify};
use solarpds_oauth::assertion::{
    ASSERTION_TYPE, Assertion, AssertionError, Sender, check, read_keys,
};
use solarpds_oauth::dpop::Proof;
use solarpds_oauth::jwk::Key;
use solarpds_oauth::jwt::JwtError;

/// Assertions the two answer otherwise: the name, and what ours says, or
/// nothing where ours takes one the reference refuses.
const OTHERWISE: [(&str, &str); 8] = [
    ("jti a number", "unexpected \"jti\" claim value"),
    ("jti empty", "unexpected \"jti\" claim value"),
    ("iat 1 second ahead", ""),
    ("iat 30 seconds ahead", ""),
    ("nbf 30 seconds ahead", ""),
    // The reference takes a public key for a private one if it is said to be
    // for signing as well.
    ("mixed set, key \"ops sign and verify\"", ""),
    // Keys this server cannot check a signature with.
    ("mixed set, key \"k256\"", "the algorithm must be ES256"),
    ("mixed set, key \"p384\"", "the algorithm must be ES256"),
];

/// Assertions both refuse, where ours says it in other words.
const REWORDED: [(&str, &str); 7] = [
    (
        "another type",
        "client_assertion_type is missing, or is not one this server takes",
    ),
    ("no kid", "\"kid\" required in client_assertion"),
    ("kid empty", "\"kid\" required in client_assertion"),
    ("alg none", "the algorithm must be ES256"),
    (
        "alg HS256 with the key as the secret",
        "the algorithm must be ES256",
    ),
    ("crit", "no \"crit\" extension is supported"),
    (
        "mixed set, key \"twice\"",
        "no applicable key found in the JSON Web Key Set",
    ),
];

#[test]
fn assertions_are_answered_as_the_reference_answers_them() {
    let file = vectors("assertions.json");
    let cases = file["assertions"].as_array().unwrap();
    assert_eq!(cases.len(), 56);
    let (mut good, mut otherwise, mut reworded) = (0, 0, 0);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let set = case["set"].as_str().unwrap();
        let sender = Sender {
            kind: case["type"].as_str().unwrap(),
            assertion: case["assertion"].as_str().unwrap(),
            client_id: file["client_id"].as_str().unwrap(),
            proof: None,
        };
        let ours = check(
            &sender,
            &read_keys(&value(&file["key_sets"][set])).unwrap(),
            file["issuer"].as_str().unwrap(),
            file["now"].as_i64().unwrap(),
            verify,
        );
        let answer = &case["answer"];
        // Whatever is wrong with an assertion is the client's fault.
        if let Err(e) = &ours {
            assert_eq!(e.code(), "invalid_client", "{name}");
        }
        if let Some((_, words)) = OTHERWISE.iter().find(|(n, _)| *n == name) {
            assert_eq!(ours.is_ok(), answer["error"].is_string(), "{name}");
            if let Err(e) = ours {
                assert!(e.to_string().ends_with(words), "{name}: {e}");
            }
            otherwise += 1;
        } else if let Some((_, words)) = REWORDED.iter().find(|(n, _)| *n == name) {
            assert_eq!(answer["error"], "invalid_client", "{name}");
            let e = ours.unwrap_err();
            assert!(e.to_string().ends_with(words), "{name}: {e}");
            reworded += 1;
        } else if answer["error"].is_string() {
            let e = ours.unwrap_err();
            assert_eq!(e.code(), answer["error"], "{name}");
            assert_eq!(e.to_string(), answer["description"], "{name}");
        } else {
            let ours = ours.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(ours.kid, answer["kid"], "{name}");
            assert_eq!(ours.key.thumbprint(), answer["jkt"], "{name}");
            assert_eq!(ours.jti, answer["jti"], "{name}");
            good += 1;
        }
    }
    assert_eq!((good, otherwise, reworded), (12, 8, 7));
}

#[test]
fn a_key_that_cannot_be_used_does_not_spoil_the_others() {
    let file = vectors("assertions.json");
    let set = |name: &str| read_keys(&value(&file["key_sets"][name])).unwrap();
    assert!(!set("mixed").is_empty());
    assert!(set("empty").is_empty());
    let parse = |json: &str| read_keys(&solarpds_drisl::from_json(json.as_bytes()).unwrap());
    let others = r#"{"keys":[{"kty":"RSA","kid":"a"},7]}"#;
    assert_eq!(parse(others), Some(Vec::new()));
    for not_a_set in ["{}", "[]", "1", r#"{"keys":{}}"#, r#"{"keys":null}"#] {
        assert_eq!(parse(not_a_set), None, "{not_a_set}");
    }
}

const CLIENT: &str = "https://app.example/client.json";
const ISSUER: &str = "https://pds.example";
const NOW: i64 = 1_798_000_000;

/// The client's one key.
fn keys() -> [(String, Key); 1] {
    [("k".into(), public(&key(3).1))]
}

/// An assertion made by that key `iat` seconds from now, with `more` put
/// after its claims.
fn made(iat: i64, more: &str) -> String {
    let iat = NOW + iat;
    let claims = format!(
        r#"{{"iss":"{CLIENT}","sub":"{CLIENT}","aud":"{ISSUER}","jti":"j","iat":{iat}{more}}}"#
    );
    token(&key(3).0, r#"{"alg":"ES256","kid":"k"}"#, &claims)
}

/// Checks an assertion that came with a proof, or with none.
fn ask(assertion: &str, proof: Option<&Proof>) -> Result<Assertion, AssertionError> {
    let sender = Sender {
        kind: ASSERTION_TYPE,
        assertion,
        client_id: CLIENT,
        proof,
    };
    check(&sender, &keys(), ISSUER, NOW, verify)
}

/// A good proof made `iat` seconds from now by the key made from `seed`.
fn proof(iat: i64, seed: u8) -> Proof {
    Proof {
        jkt: public(&key(seed).1).thumbprint(),
        jti: "p".into(),
        iat: NOW + iat,
        counter: 1,
    }
}

#[test]
fn a_good_assertion_says_which_key_and_what_to_remember() {
    let ours = ask(&made(-5, ""), Some(&proof(0, 1))).unwrap();
    let [(kid, key)] = keys();
    let want = Assertion {
        kid,
        key,
        jti: "j".into(),
        iat: NOW - 5,
    };
    assert_eq!(ours, want);
}

#[test]
fn an_assertion_is_good_for_a_minute_and_half_a_minute_early() {
    for (iat, want) in [
        (-61, Err(JwtError::Old)),
        (-60, Ok(())),
        (0, Ok(())),
        (30, Ok(())),
        (31, Err(JwtError::Early)),
    ] {
        let ours = ask(&made(iat, ""), None);
        let want = want.map_err(AssertionError::Token);
        assert_eq!(ours.map(|_| ()), want, "{iat}");
    }
}

#[test]
fn when_the_client_and_its_proof_agree_on_the_time_it_is_our_clock_that_is_wrong() {
    // An hour out, either way.
    for hour in [-3600, 3600] {
        let ends = format!(",\"exp\":{}", NOW + hour + 60);
        let late = made(hour, &ends);
        for (apart, ours) in [
            (-31, false),
            (-30, true),
            (0, true),
            (59, true),
            (60, false),
        ] {
            let e = ask(&late, Some(&proof(hour + apart, 1))).unwrap_err();
            assert_eq!(e == AssertionError::Clock, ours, "{hour} {apart}: {e}");
            let code = ["invalid_client", "temporarily_unavailable"][usize::from(ours)];
            assert_eq!(e.code(), code, "{hour} {apart}");
        }
        // With no proof there is nothing to go by.
        assert_eq!(ask(&late, None).unwrap_err().code(), "invalid_client");
    }
    // A good one is good whatever the proof says of the time.
    assert!(ask(&made(0, ""), Some(&proof(9999, 1))).is_ok());
}

#[test]
fn our_clock_is_not_blamed_for_anything_else() {
    let hour = 3600;
    let proof = proof(hour, 1);
    let mut spoilt = made(hour, "");
    spoilt.replace_range(spoilt.len() - 8..spoilt.len() - 4, "AAAA");
    for (bad, why) in [
        (spoilt, JwtError::Signature),
        // Over before it was made, whatever the time is.
        (
            made(hour, &format!(",\"exp\":{}", NOW + hour)),
            JwtError::Early,
        ),
        (made(hour, ",\"exp\":\"never\""), JwtError::NotATime("exp")),
    ] {
        let e = ask(&bad, Some(&proof)).unwrap_err();
        assert_eq!(e, AssertionError::Token(why));
    }
    let nameless = token(
        &key(3).0,
        r#"{"alg":"ES256","kid":"k"}"#,
        &format!(
            r#"{{"iss":"{CLIENT}","sub":"{CLIENT}","aud":"{ISSUER}","iat":{}}}"#,
            NOW + hour
        ),
    );
    let e = ask(&nameless, Some(&proof)).unwrap_err();
    assert_eq!(e, AssertionError::Token(JwtError::Missing("jti")));
}

#[test]
fn the_key_of_the_proof_must_be_another() {
    let e = ask(&made(0, ""), Some(&proof(0, 3))).unwrap_err();
    assert_eq!(e, AssertionError::SharedKey);
    assert_eq!(e.code(), "invalid_client");
}

#[test]
fn an_assertion_is_for_one_client_and_one_server() {
    let assertion = made(0, "");
    let ask = |client_id, issuer| {
        let sender = Sender {
            kind: ASSERTION_TYPE,
            assertion: &assertion,
            client_id,
            proof: None,
        };
        check(&sender, &keys(), issuer, NOW, verify)
    };
    assert!(ask(CLIENT, ISSUER).is_ok());
    for (client, issuer, claim) in [
        ("https://app.example/Client.json", ISSUER, "iss"),
        (CLIENT, "https://other.example", "aud"),
        (CLIENT, "https://pds.example/", "aud"),
    ] {
        let want = AssertionError::Token(JwtError::Unexpected(claim));
        assert_eq!(ask(client, issuer), Err(want));
    }
}

#[test]
fn a_key_that_is_not_the_clients_is_not_tried() {
    let sender = Sender {
        kind: ASSERTION_TYPE,
        assertion: &made(0, ""),
        client_id: CLIENT,
        proof: None,
    };
    let [(_, key)] = keys();
    let ask = |keys: &[(String, Key)]| check(&sender, keys, ISSUER, NOW, never);
    assert_eq!(ask(&[]), Err(AssertionError::UnknownKey));
    assert_eq!(ask(&[("K".into(), key)]), Err(AssertionError::UnknownKey));
}

#[test]
fn a_fraction_of_a_second_is_named_as_the_trouble() {
    let e = ask(&made(0, r#","exp":1798000060.5"#), None).unwrap_err();
    assert_eq!(e, AssertionError::Token(JwtError::Number));
}

#[test]
fn a_client_is_never_told_that_its_session_is_over() {
    for (error, code) in [
        (AssertionError::Kind, "invalid_client"),
        (AssertionError::UnknownKey, "invalid_client"),
        (AssertionError::Reused, "invalid_client"),
        (AssertionError::Absent, "invalid_request"),
        (AssertionError::Clock, "temporarily_unavailable"),
    ] {
        assert_eq!(error.code(), code, "{error}");
    }
}
