//! Delegation tokens and credentials, held to what the reference makes of
//! each, and those made here to the ones it makes.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Rng, damage, unhex, vectors};
use solarpds_repo::token::{base64url, from_base64url};
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_space::{
    CREDENTIAL_SECS, Kind, MAX_TOKEN_LEN, Token, TokenError, credential_claims, delegation_claims,
    sign_token,
};
use solarpds_syntax::{Did, SpaceRef};

const NOW: u64 = 1_798_000_000;
const USER: &str = "did:plc:aaaabbbbccccddddeeeeffff";
const AUTHORITY: &str = "did:plc:ewvi7nxzyoun6zhxrhs64oiz";
const SPACE: &str = "at:space/did:plc:ewvi7nxzyoun6zhxrhs64oiz/com.example.group/3kbcq3p7ad400";
const JTI: &str = "000102030405060708090a0b0c0d0e0f";

/// One of the keys the vectors were made with.
fn key(name: &str) -> SigningKey {
    let file = vectors("keys.json");
    let curve = if name.ends_with("K256") {
        Curve::K256
    } else {
        Curve::P256
    };
    let secret = file["keys"][name]["private"].as_str().unwrap();
    let key = SigningKey::from_bytes(curve, &unhex(secret)).unwrap();
    assert_eq!(
        key.public().to_did_key(),
        file["keys"][name]["did"].as_str().unwrap()
    );
    key
}

fn kind(name: &str) -> Option<Kind> {
    match name {
        "delegation" => Some(Kind::Delegation),
        "credential" => Some(Kind::Credential),
        // An app's own, which is read in another crate.
        "clientAttestation" => None,
        other => panic!("no such token: {other}"),
    }
}

/// The whole of what is done with a token, with the keys that its issuer's
/// document has: first as it was remembered, and then as it is now.
fn check(kind: Kind, token: &str, now: u64, keys: &[PublicKey]) -> Result<(), TokenError> {
    let token = Token::read(kind, token)?;
    token.in_time(now)?;
    keys.iter()
        .map(|key| token.signed_by(key))
        .find(Result::is_ok)
        .unwrap_or(Err(TokenError::BadSignature))
}

/// Tokens that the reference takes and this refuses, of either kind.
const STRICTER: [(&str, TokenError); 7] = [
    // Written in another way than the one there is.
    ("padded base64url", TokenError::Malformed),
    (
        "plain base64 alphabet in the signature",
        TokenError::Malformed,
    ),
    ("a claim twice, the last one counts", TokenError::Malformed),
    ("exp with a fraction", TokenError::Malformed),
    // It asks to be refused by a reader that does not know what it names.
    ("crit in the header", TokenError::Malformed),
    // The library leaves this to the PDS, which refuses it.
    ("sub is a number", TokenError::Subject),
    // There is no end to what would have to be remembered.
    ("jti of 10,000 characters", TokenError::TooLong),
];

/// The same, of delegation tokens alone: each has to do with their life.
const STRICTER_DELEGATION: [(&str, TokenError); 4] = [
    ("iat 6 s ahead", TokenError::Early),
    ("lives 3600 s", TokenError::Life),
    ("lives 3601 s", TokenError::Life),
    ("lives ten years", TokenError::Life),
];

/// The same, of credentials alone.
const STRICTER_CREDENTIAL: [(&str, TokenError); 2] = [
    // No request signed with such a key could be good.
    ("cnf.kid on K-256", TokenError::HolderKey),
    // The library leaves this to the PDS, which refuses it.
    ("iss is not sub", TokenError::Issuer),
];

/// Tokens that both refuse, with the names that each has for it where they are
/// not the same.
const RENAMED: [(&str, &str, TokenError); 4] = [
    // Two that the reference trips over, which its PDS puts right.
    ("signature is one character", "", TokenError::Malformed),
    ("payload is null", "", TokenError::Malformed),
    // Claims have to be an object.
    ("payload is an array", "BadJwtIss", TokenError::Malformed),
    // The reference looks the key up before it says so.
    ("alg none", "BadJwtSignature", TokenError::Algorithm),
];

#[test]
fn every_token_is_judged_as_the_reference_judges_it() {
    let (mut good, mut refused, mut stricter, mut renamed) = (0, 0, 0, 0);
    for case in vectors("tokens.json")["cases"].as_array().unwrap() {
        let Some(kind) = kind(case["type"].as_str().unwrap()) else {
            continue;
        };
        let name = case["name"].as_str().unwrap();
        // Nobody is told whom a credential is for, so it is never asked.
        if kind == Kind::Credential && case["want_aud"].is_string() {
            continue;
        }
        let keys: Vec<PublicKey> = case["did_keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| PublicKey::from_did_key(key.as_str().unwrap()).unwrap())
            .collect();
        let token = case["token"].as_str().unwrap();
        let mut ours = check(kind, token, case["now"].as_u64().unwrap(), &keys);
        // Which space was asked for is the caller's to compare.
        if let Some(want) = case["want_sub"].as_str()
            && let Ok(token) = Token::read(kind, token)
            && token.space() != SpaceRef::new(want).ok()
        {
            ours = Err(TokenError::Subject);
        }

        let own: &[_] = match kind {
            Kind::Delegation => &STRICTER_DELEGATION,
            Kind::Credential => &STRICTER_CREDENTIAL,
        };
        let listed = STRICTER.iter().chain(own).find(|(n, _)| *n == name);
        if case["accepted"] == true {
            if let Some((_, want)) = listed {
                assert_eq!(ours, Err(*want), "{kind:?}: {name}");
                stricter += 1;
            } else {
                assert_eq!(ours, Ok(()), "{kind:?}: {name}");
                good += 1;
            }
            continue;
        }
        if name.starts_with("key turned, from the other curve") {
            // The reference does not look at the new key then, and this does.
            assert_eq!(ours, Ok(()), "{kind:?}: {name}");
            good += 1;
            continue;
        }
        let ours = ours.expect_err(name);
        let code = case["code"].as_str().unwrap_or_default();
        if let Some((_, theirs, want)) = RENAMED.iter().find(|(n, ..)| *n == name) {
            assert_eq!((code, ours), (*theirs, *want), "{kind:?}: {name}");
            renamed += 1;
        } else {
            assert_eq!(ours.code(), code, "{kind:?}: {name}: {ours:?}");
            refused += 1;
        }
    }
    // The reference takes 50 of these and refuses 77. Two that it refuses are
    // good here, since the new key is looked at.
    assert_eq!((good, refused, stricter, renamed), (32, 67, 20, 8));
}

#[test]
fn what_is_made_here_is_what_the_reference_makes() {
    let file = vectors("tokens.json");
    let written = |name: &str| {
        let all = file["written"].as_array().unwrap();
        let one = all.iter().find(|one| one["type"] == name).unwrap();
        one["token"].as_str().unwrap().to_owned()
    };
    let space = SpaceRef::new(SPACE).unwrap();
    let claims = delegation_claims(Did::new(USER).unwrap(), space, JTI, NOW);
    assert_eq!(
        sign_token(Kind::Delegation, &claims, &key("userK256")),
        written("delegation")
    );
    let holder = key("holderP256").public();
    let claims = credential_claims(space, &holder, JTI, NOW, CREDENTIAL_SECS);
    assert_eq!(
        sign_token(Kind::Credential, &claims, &key("authorityK256")),
        written("credential")
    );
}

#[test]
fn what_is_made_here_reads_as_it_was_meant_with_either_curve() {
    let space = SpaceRef::new(SPACE).unwrap();
    let holder = key("holderP256").public();
    for signer in ["authorityK256", "authorityP256"] {
        let signer = key(signer);
        let claims = credential_claims(space, &holder, JTI, NOW, 3600);
        let token = sign_token(Kind::Credential, &claims, &signer);
        let read = Token::read(Kind::Credential, &token).unwrap();
        assert_eq!(read.iss, AUTHORITY);
        assert_eq!(read.space(), Some(space));
        assert_eq!(read.jti, JTI);
        assert_eq!((read.iat, read.exp), (Some(NOW), NOW + 3600));
        assert_eq!(read.cnf.as_ref().unwrap().to_did_key(), holder.to_did_key());
        assert_eq!(read.signed_by(&signer.public()), Ok(()));
        assert_eq!(read.signed_by(&holder), Err(TokenError::BadSignature));

        let claims = delegation_claims(Did::new(USER).unwrap(), space, "a\"\\b", NOW);
        let token = sign_token(Kind::Delegation, &claims, &signer);
        let read = Token::read(Kind::Delegation, &token).unwrap();
        assert_eq!((read.iss.as_str(), read.jti.as_str()), (USER, "a\"\\b"));
        assert_eq!(read.space(), Some(space));
        assert!(read.cnf.is_none());
        // Neither passes for the other, nor for another service's token.
        assert_eq!(
            Token::read(Kind::Credential, &token).unwrap_err(),
            TokenError::Kind
        );
        assert!(solarpds_repo::token::verify_service(&token, &signer.public()).is_err());
    }
}

/// The reference tells an issuer that is not there from one that is no DID, and
/// a key that is not there from one that no request could be signed with.
#[test]
fn an_issuer_or_a_key_that_is_none_has_the_name_the_reference_has_for_it() {
    let (good, other) = (key("holderP256").public(), key("userK256").public());
    let (good, other) = (good.to_did_key(), other.to_did_key());
    for (iss, kid, want, code) in [
        ("", &*good, TokenError::Issuer, "BadJwtIss"),
        ("someone", &good, TokenError::IssuerDid, "BadJwt"),
        (AUTHORITY, "", TokenError::Confirmation, "BadJwtCnf"),
        (AUTHORITY, "key", TokenError::Confirmation, "BadJwtCnf"),
        (
            AUTHORITY,
            "did:web:key.example",
            TokenError::HolderKey,
            "BadSpaceSignature",
        ),
        (
            AUTHORITY,
            &other,
            TokenError::HolderKey,
            "BadSpaceSignature",
        ),
    ] {
        let end = NOW + 60;
        let claims = format!(
            r#"{{"iss":"{iss}","sub":"{SPACE}","cnf":{{"kid":"{kid}"}},"iat":{NOW},"exp":{end},"jti":"a"}}"#
        );
        let signer = key("authorityK256");
        let token = sign_token(Kind::Credential, claims.as_bytes(), &signer);
        let why = Token::read(Kind::Credential, &token).unwrap_err();
        assert_eq!((why, why.code()), (want, code), "{iss} {kid}");
    }
}

/// A token with these claims, as text, that the user's key signed.
fn delegation(claims: &str) -> String {
    sign_token(Kind::Delegation, claims.as_bytes(), &key("userK256"))
}

#[test]
fn a_delegation_token_is_good_only_near_the_time_it_says() {
    let claims = |iat: &str, exp: u64| {
        let aud = format!("{AUTHORITY}#atproto_pds");
        delegation(&format!(
            r#"{{"iss":"{USER}","sub":"{SPACE}","aud":"{aud}",{iat}"exp":{exp},"jti":"a"}}"#
        ))
    };
    for (iat, exp, want) in [
        ("", NOW + 60, Ok(())),
        ("", NOW + 605, Ok(())),
        ("", NOW + 606, Err(TokenError::Life)),
        ("", NOW - 4, Ok(())),
        ("", NOW - 5, Err(TokenError::Expired)),
        ("", 0, Err(TokenError::Expired)),
        ("\"iat\":1798000005,", NOW + 60, Ok(())),
        ("\"iat\":1798000006,", NOW + 60, Err(TokenError::Early)),
        ("\"iat\":0,", NOW + 60, Ok(())),
        // Whole and in 64 bits, and still no time.
        ("", i64::MAX as u64, Err(TokenError::Life)),
    ] {
        let token = claims(iat, exp);
        let read = Token::read(Kind::Delegation, &token).unwrap();
        assert_eq!(read.in_time(NOW), want, "{iat} {exp}");
    }
    for bad in [
        "\"iat\":-1,",
        "\"iat\":\"1\",",
        "\"iat\":null,",
        "\"iat\":1e99,",
    ] {
        let refused = Token::read(Kind::Delegation, &claims(bad, NOW)).unwrap_err();
        assert_eq!(refused, TokenError::Malformed, "{bad}");
    }
}

#[test]
fn a_clock_at_either_end_of_time_breaks_nothing() {
    let token = vectors("tokens.json")["written"][1]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = Token::read(Kind::Credential, &token).unwrap();
    assert_eq!(read.in_time(0), Err(TokenError::Early));
    assert_eq!(read.in_time(u64::MAX), Err(TokenError::Expired));
}

#[test]
fn a_token_of_names_as_long_as_they_may_be_is_read() {
    let did = format!("did:web:{}", "a".repeat(2040));
    let nsid = format!("{}bb.{}", "a.".repeat(126), "c".repeat(62));
    let space = format!("at:space/{did}/{nsid}/{}", "k".repeat(512));
    let space = SpaceRef::new(&space).unwrap();
    let claims = delegation_claims(Did::new(&did).unwrap(), space, JTI, NOW);
    let token = sign_token(Kind::Delegation, &claims, &key("userP256"));
    assert!(token.len() < 10_000, "{}", token.len());
    let read = Token::read(Kind::Delegation, &token).unwrap();
    assert_eq!(read.space(), Some(space));
    let longer = format!("{token}{}", "A".repeat(MAX_TOKEN_LEN));
    assert_eq!(
        Token::read(Kind::Delegation, &longer).unwrap_err(),
        TokenError::TooLong
    );
}

/// Damage to the token as it is sent, and to the JSON in it, signed again: what
/// the text says has been changed in any way does not pass for signed, and what
/// was signed is refused or is a token with a space and a name.
#[test]
fn a_damaged_token_is_refused() {
    let whole = vectors("tokens.json")["written"][0]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let signer = key("userK256");
    let public = signer.public();
    let mut rng = Rng::new(5);
    for _ in 0..3_000 {
        let bytes = damage(&mut rng, whole.as_bytes(), b".=-_+/AZ09");
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if text != whole
            && let Ok(token) = Token::read(Kind::Delegation, &text)
        {
            assert_eq!(token.signed_by(&public), Err(TokenError::BadSignature));
        }
    }
    let claims = from_base64url(whole.split('.').nth(1).unwrap()).unwrap();
    let mut read = 0;
    for _ in 0..20_000 {
        let bytes = damage(&mut rng, &claims, b"{}[]\",:\\0123456789.eE-truefalsn");
        let token = format!(
            "{}.{}.{}",
            whole.split('.').next().unwrap(),
            base64url(&bytes),
            base64url(&[1; 64])
        );
        if let Ok(token) = Token::read(Kind::Delegation, &token) {
            assert!(token.space().is_some() && Did::new(&token.iss).is_ok());
            assert!(!token.jti.is_empty());
            read += 1;
        }
    }
    assert!(read > 100, "{read}");
}
