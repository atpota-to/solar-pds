//! The token desk over real connections: what an app is told when what it
//! brings is missing, wrong, late, used before or not its own, and which of
//! those answers may end a session.
//!
//! A client that is told `invalid_grant` forgets that it was signed in, so
//! nearly every test here ends by showing that the session still works, or
//! that it is over.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::*;
use serde_json::{Value, json};
use solarpds_oauth::tokens::{Access, SessionId};
use solarpds_repo::token::from_base64url;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::Trouble;
use solarpds_store::{Change, OauthSession, PowerState};
use std::sync::Barrier;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// What the apps here ask for.
const SCOPE: &str = "atproto repo:app.bsky.feed.post";
/// The type of a form.
const FORM: &str = "application/x-www-form-urlencoded";
/// The kind of assertion there is.
const JWT: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";
/// The three endpoints.
const PATHS: [&str; 3] = ["/oauth/par", "/oauth/token", "/oauth/revoke"];
/// A minute in the store's microseconds.
const MINUTE: i64 = 60_000_000;
/// An hour in them.
const HOUR: i64 = 60 * MINUTE;
/// A day in them.
const DAY: i64 = 24 * HOUR;

/// Checks what every answer of the three endpoints has to have, whatever it
/// says, and gives it back.
fn sound(reply: Reply) -> Reply {
    let say = format!("{} {:?} {}", reply.status, reply.headers, reply.text());
    for (name, value) in [
        ("content-type", "application/json"),
        ("access-control-allow-origin", "*"),
        (
            "access-control-expose-headers",
            "DPoP-Nonce, Retry-After, WWW-Authenticate",
        ),
        ("cache-control", "no-store"),
        ("pragma", "no-cache"),
    ] {
        let given: Vec<&String> = reply
            .headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v)
            .collect();
        assert_eq!(given, [value], "{name}: {say}");
    }
    for (_, value) in &reply.headers {
        assert!(value.bytes().all(|b| (b' '..=b'~').contains(&b)), "{say}");
    }
    let nonce = reply.header("dpop-nonce").expect(&say);
    assert_eq!(from_base64url(nonce).unwrap().len(), 32, "{say}");

    let body = reply.json();
    assert!(body.is_object(), "{say}");
    let (status, error) = reply.error();
    if status < 300 {
        assert_eq!(error, "", "{say}");
    } else {
        let why = body["error_description"].as_str().expect(&say);
        assert!(!error.is_empty() && !why.is_empty(), "{say}");
        assert!(why.bytes().all(|b| (b' '..=b'~').contains(&b)), "{say}");
        assert_eq!(body.as_object().unwrap().len(), 2, "{say}");
    }
    let waits = matches!(status, 429 | 503);
    assert_eq!(reply.header("retry-after").is_some(), waits, "{say}");
    // The error's name has to be found in the header to the letter, and a
    // quotation mark in the description would end it early.
    let challenge = reply.header("www-authenticate");
    assert_eq!(challenge.is_some(), error == "invalid_dpop_proof", "{say}");
    if let Some(challenge) = challenge {
        assert_eq!(status, 401, "{say}");
        let start = r#"DPoP algs="ES256", error="invalid_dpop_proof", error_description=""#;
        assert!(challenge.starts_with(start), "{say}");
        assert!(challenge.ends_with('"'), "{say}");
        assert_eq!(challenge.matches('"').count(), 6, "{say}");
    }
    reply
}

/// The status and the error's name, for comparing with.
fn says(status: u16, error: &str) -> (u16, String) {
    (status, error.to_owned())
}

/// Gives an app the nonce for its next proof, as any answer does.
fn greet(server: &Server, app: &Client) {
    app.heed(sound(request(server, "POST", "/oauth/token", "", "")));
}

/// A proof for one of the endpoints, with `more` put over its claims.
fn proof(app: &Client, path: &str, more: Value) -> String {
    app.proof("POST", &format!("{ORIGIN}{path}"), None, more)
}

/// Sends a form with this proof and nothing that was not asked for.
fn send(server: &Server, app: &Client, path: &str, proof: &str, fields: &[(&str, &str)]) -> Reply {
    let headers = format!("DPoP: {proof}\r\nContent-Type: {FORM}\r\n");
    app.heed(sound(request(
        server,
        "POST",
        path,
        &headers,
        &form(fields),
    )))
}

/// The fields of an exchange of `code`.
fn exchange_fields<'a>(app: &'a Client, code: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("client_id", &app.id),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &app.redirect_uri),
        ("code_verifier", &app.verifier),
    ]
}

/// The fields of a refresh.
fn refresh_fields<'a>(app: &'a Client, token: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("client_id", &app.id),
        ("grant_type", "refresh_token"),
        ("refresh_token", token),
    ]
}

/// Makes a change to the store behind the server's back.
fn change(server: &Server, sql: &str, by: i64) {
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    assert!(conn.execute(sql, [by]).unwrap() > 0, "{sql}");
}

/// Makes every session older by so many microseconds.
fn grow_old(server: &Server, by: i64) {
    change(
        server,
        "UPDATE oauth_session SET created = created - ?1, refreshed = refreshed - ?1,
             expires = expires - ?1, key_checked = key_checked - ?1",
        by,
    );
}

/// The one session there is, if there is one.
fn only_session(server: &Server) -> Option<OauthSession> {
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    let ids: Vec<[u8; 16]> = conn
        .prepare("SELECT id FROM oauth_session")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(ids.len() < 2, "more than one session");
    server.store().oauth_session(ids.first()?).unwrap()
}

/// Asks who the token is for.
fn me(server: &Server, app: &Client, access: &str) -> (u16, String) {
    app.call(
        server,
        access,
        "GET",
        "com.atproto.server.getSession",
        "",
        "",
    )
    .error()
}

/// Sets the power state, as the command line does.
fn power(server: &Server, state: PowerState) {
    server
        .store()
        .set_power(state, None, now() * 1_000_000)
        .unwrap();
}

// What is in the body.

#[test]
fn every_answer_has_the_headers_and_the_body_a_client_needs() {
    let server = start("desk-headers");
    for path in PATHS {
        let ask = |headers: &str, body: &str| sound(request(&server, "POST", path, headers, body));
        assert_eq!(ask("", "").error(), says(415, "invalid_request"), "{path}");
        let form = format!("Content-Type: {FORM}\r\n");
        let missing = match path {
            "/oauth/par" => says(400, "invalid_client"),
            "/oauth/token" => says(401, "invalid_dpop_proof"),
            _ => says(400, "invalid_request"),
        };
        assert_eq!(ask(&form, "").error(), missing, "{path}");
        let long = format!("token={}", "a".repeat(32 * 1024));
        assert_eq!(
            ask(&form, &long).error(),
            says(413, "invalid_request"),
            "{path}"
        );
        // Whatever is quoted back, it stays JSON and it stays a header.
        let odd = "a%22%5C%0D%0Ab%F0%9F%98%80=1&a%22%5C%0D%0Ab%F0%9F%98%80=2";
        assert_eq!(
            ask(&form, odd).error(),
            says(400, "invalid_request"),
            "{path}"
        );
        let odd = format!("Content-Type: {FORM}\r\nDPoP: a\"b\\c\r\n");
        let odd = ask(&odd, "token=x&client_id=x");
        assert_eq!(odd.error(), says(401, "invalid_dpop_proof"), "{path}");
    }
}

#[test]
fn another_method_is_told_which_there_are_and_a_browser_may_ask_first() {
    let server = start("desk-methods");
    for path in PATHS {
        for method in ["GET", "HEAD", "PUT", "DELETE"] {
            let reply = request(&server, method, path, "", "");
            assert_eq!(reply.status, 405, "{method} {path}");
            assert_eq!(reply.header("allow"), Some("POST, OPTIONS"));
            assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
        }
        let asks = "Origin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\
                    Access-Control-Request-Headers: content-type,dpop\r\n";
        let reply = request(&server, "OPTIONS", path, asks, "");
        assert_eq!(reply.status, 204, "{path}");
        assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
        let methods = reply.header("access-control-allow-methods").unwrap();
        assert!(methods.contains("POST"), "{methods}");
        let allowed = reply.header("access-control-allow-headers");
        assert_eq!(allowed, Some("content-type,dpop"));
    }
}

#[test]
fn a_body_is_a_form_or_json_and_nothing_else() {
    let server = start("desk-types");
    let app = Client::public(1);
    let mut tokens = app.sign_in(&server, SCOPE);
    for (kind, json) in [
        (FORM, false),
        ("Application/X-WWW-Form-Urlencoded; Charset=UTF-8", false),
        ("application/json", true),
        ("APPLICATION/JSON;charset=utf-8", true),
    ] {
        let fields = refresh_fields(&app, &tokens.refresh);
        let body = if json {
            let object: serde_json::Map<String, Value> = fields
                .iter()
                .map(|(name, value)| ((*name).to_owned(), json!(value)))
                .collect();
            Value::from(object).to_string()
        } else {
            form(&fields)
        };
        let proof = proof(&app, "/oauth/token", json!({}));
        let headers = format!("DPoP: {proof}\r\nContent-Type: {kind}\r\n");
        let reply = sound(request(&server, "POST", "/oauth/token", &headers, &body));
        let next = app.heed(reply).tokens();
        assert_ne!(next.refresh, tokens.refresh, "{kind}");
        tokens = next;
    }
    for kind in [
        "text/plain",
        "multipart/form-data",
        "application/jwt",
        "json",
        ",",
    ] {
        let proof = proof(&app, "/oauth/token", json!({}));
        let headers = format!("DPoP: {proof}\r\nContent-Type: {kind}\r\n");
        let body = form(&refresh_fields(&app, &tokens.refresh));
        let reply = sound(request(&server, "POST", "/oauth/token", &headers, &body));
        assert_eq!(reply.error(), says(415, "invalid_request"), "{kind}");
    }
    // None of it is JSON this server reads, and all of it is answered.
    let deep = format!("{}{}", "[".repeat(16_000), "]".repeat(16_000));
    let many: Vec<String> = (0..65).map(|n| format!("\"p{n}\":1")).collect();
    let many = format!("{{{}}}", many.join(","));
    for body in [
        "",
        "null",
        "[]",
        "\"token\"",
        "{\"token\":",
        "{\"token\":1.5}",
        "{\"token\":\"a\",\"token\":\"a\"}",
        &deep,
        &many,
    ] {
        let headers = "Content-Type: application/json\r\n";
        let reply = sound(request(&server, "POST", "/oauth/revoke", headers, body));
        let start = body.get(..20).unwrap_or(body);
        assert_eq!(reply.error(), says(400, "invalid_request"), "{start}");
    }
    app.refresh(&server, &tokens.refresh).tokens();
}

#[test]
fn a_parameter_that_is_missing_or_wrong_does_not_end_anything() {
    let server = start("desk-parameters");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    greet(&server, &app);
    let ask = |fields: &[(&str, &str)]| {
        let proof = proof(&app, "/oauth/token", json!({}));
        send(&server, &app, "/oauth/token", &proof, fields).error()
    };
    let long = "a".repeat(8193);
    // Every parameter of a request that would be good, spoilt in each way.
    let spoil = |good: &[(&str, &str)]| {
        for at in 0..good.len() {
            let name = good[at].0;
            let mut missing = good.to_vec();
            missing.remove(at);
            assert_eq!(ask(&missing), says(400, "invalid_request"), "no {name}");
            let mut empty = good.to_vec();
            empty[at].1 = "";
            assert_eq!(ask(&empty), says(400, "invalid_request"), "empty {name}");
            let mut twice = good.to_vec();
            twice.push(good[at]);
            assert_eq!(ask(&twice), says(400, "invalid_request"), "two {name}");
            let mut large = good.to_vec();
            large[at].1 = &long;
            assert_eq!(ask(&large), says(400, "invalid_request"), "long {name}");
        }
        let mut other = good.to_vec();
        for (name, value) in &mut other {
            if *name == "grant_type" {
                *value = "password";
            }
        }
        assert_eq!(ask(&other), says(400, "unsupported_grant_type"));
    };
    spoil(&exchange_fields(&app, &code));
    let tokens = app.exchange(&server, &code).tokens();
    spoil(&refresh_fields(&app, &tokens.refresh));
    let next = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(me(&server, &app, &next.access), says(200, ""));

    // What this server does not know is passed over.
    let mut more = refresh_fields(&app, &next.refresh);
    more.extend([("resource", ORIGIN), ("scope", "atproto"), ("odd", "1")]);
    assert_eq!(ask(&more), says(200, ""));
}

#[test]
fn an_answer_with_tokens_has_every_member_every_time() {
    let server = start("desk-members");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    let first = app.exchange(&server, &code);
    let second = app.refresh(&server, &first.tokens().refresh);
    let again = app.refresh(&server, &first.tokens().refresh);
    for reply in [first, second, again] {
        let body = sound(reply).json();
        let mut names: Vec<&String> = body.as_object().unwrap().keys().collect();
        names.sort();
        assert_eq!(
            names,
            [
                "access_token",
                "expires_in",
                "refresh_token",
                "scope",
                "sub",
                "token_type"
            ]
        );
        assert_eq!(body["token_type"], "DPoP");
        assert_eq!(body["scope"], SCOPE);
        assert_eq!(body["sub"], DID);
        assert_eq!(body["expires_in"], 1500);
        let said = claims(body["access_token"].as_str().unwrap());
        assert_eq!(said["iss"], ORIGIN);
        assert_eq!(said["aud"], format!("did:web:{HOST}"));
        assert_eq!(said["sub"], DID);
        assert_eq!(said["cnf"]["jkt"], thumbprint(&app.key));
        let lasts = said["exp"].as_u64().unwrap() - said["iat"].as_u64().unwrap();
        assert_eq!(lasts, 1500);
        assert!(said["iat"].as_u64().unwrap().abs_diff(now()) < 30);
    }
}

// Proofs.

#[test]
fn a_proof_that_is_wrong_is_refused_and_the_code_stays_good() {
    let server = start("desk-proofs");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    let fields = exchange_fields(&app, &code);
    greet(&server, &app);
    let path = "/oauth/token";
    let bad = says(401, "invalid_dpop_proof");

    let none = format!("Content-Type: {FORM}\r\n");
    let reply = sound(request(&server, "POST", path, &none, &form(&fields)));
    assert_eq!(reply.error(), bad);
    let two = format!(
        "DPoP: {}\r\nDPoP: {}\r\nContent-Type: {FORM}\r\n",
        proof(&app, path, json!({})),
        proof(&app, path, json!({}))
    );
    let reply = sound(request(&server, "POST", path, &two, &form(&fields)));
    assert_eq!(reply.error(), bad);

    for (what, more) in [
        (
            "another path",
            json!({"htu": format!("{ORIGIN}/oauth/revoke")}),
        ),
        (
            "another server",
            json!({"htu": "https://other.test/oauth/token"}),
        ),
        ("another method", json!({"htm": "GET"})),
        ("no name", json!({"jti": null})),
        ("a long name", json!({"jti": "a".repeat(257)})),
        ("no time", json!({"iat": null})),
        ("a fraction", json!({"iat": 1.5})),
        ("a token's hash", json!({"ath": "abc"})),
        ("a nonce that is not text", json!({"nonce": 7})),
        ("too long", json!({"more": "a".repeat(8 * 1024)})),
    ] {
        let reply = send(&server, &app, path, &proof(&app, path, more), &fields);
        assert_eq!(reply.error(), bad, "{what}");
    }

    let nonce = app.nonce.borrow().clone().unwrap();
    let good = json!({
        "jti": unique(), "htm": "POST", "htu": format!("{ORIGIN}{path}"),
        "iat": now(), "nonce": nonce,
    });
    let own = jwk(&app.key);
    let mut private = own.clone();
    private["d"] = json!("AA");
    let other = SigningKey::from_bytes(Curve::P256, &[9; 32]).unwrap();
    for (what, header, key) in [
        (
            "another type",
            json!({"typ": "JWT", "alg": "ES256", "jwk": own}),
            &app.key,
        ),
        (
            "another algorithm",
            json!({"typ": "dpop+jwt", "alg": "none", "jwk": own}),
            &app.key,
        ),
        (
            "no key",
            json!({"typ": "dpop+jwt", "alg": "ES256"}),
            &app.key,
        ),
        (
            "a private key",
            json!({"typ": "dpop+jwt", "alg": "ES256", "jwk": private}),
            &app.key,
        ),
        (
            "a signature by another",
            json!({"typ": "dpop+jwt", "alg": "ES256", "jwk": own}),
            &other,
        ),
    ] {
        let proof = sign(key, &header, &good);
        let reply = send(&server, &app, path, &proof, &fields);
        assert_eq!(reply.error(), bad, "{what}");
    }
    let reply = send(&server, &app, path, "a.b.c", &fields);
    assert_eq!(reply.error(), bad);

    assert_eq!(app.exchange(&server, &code).status, 200);
}

#[test]
fn a_nonce_that_is_missing_or_old_is_answered_with_a_new_one() {
    let mut server = start("desk-nonces");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    for path in PATHS {
        for more in [json!({"nonce": ""}), json!({"nonce": "abc"})] {
            let fields = [("client_id", app.id.as_str()), ("token", &tokens.refresh)];
            let reply = send(&server, &app, path, &proof(&app, path, more), &fields);
            assert_eq!(reply.error(), says(400, "use_dpop_nonce"), "{path}");
        }
    }
    // The nonces of a server that has stopped are of no use to the next.
    server.restart();
    let fields = refresh_fields(&app, &tokens.refresh);
    let old = proof(&app, "/oauth/token", json!({}));
    let reply = send(&server, &app, "/oauth/token", &old, &fields);
    assert_eq!(reply.error(), says(400, "use_dpop_nonce"));
    // The answer had the new one, and nothing was used up.
    let new = proof(&app, "/oauth/token", json!({}));
    send(&server, &app, "/oauth/token", &new, &fields).tokens();
}

#[test]
fn a_request_that_is_sent_again_whole_ends_no_session() {
    let server = start("desk-resent");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    greet(&server, &app);
    let exchange = proof(&app, "/oauth/token", json!({}));
    let fields = exchange_fields(&app, &code);
    let first = send(&server, &app, "/oauth/token", &exchange, &fields).tokens();
    // The code has been used, and by the look of it by two parties. But
    // whoever sent this has not shown that they hold a key.
    let reply = send(&server, &app, "/oauth/token", &exchange, &fields);
    assert_eq!(reply.error(), says(401, "invalid_dpop_proof"));

    let refresh = proof(&app, "/oauth/token", json!({}));
    let fields = refresh_fields(&app, &first.refresh);
    let second = send(&server, &app, "/oauth/token", &refresh, &fields).tokens();
    // A browser that lost the answer sends the same bytes again, and is
    // answered as it was.
    let same = send(&server, &app, "/oauth/token", &refresh, &fields).tokens();
    assert_eq!(same.refresh, second.refresh);
    let third = app.refresh(&server, &second.refresh).tokens();
    // Two behind is a token stolen, if the proof is new. This one is not.
    let reply = send(&server, &app, "/oauth/token", &refresh, &fields);
    assert_eq!(reply.error(), says(401, "invalid_dpop_proof"));
    assert_eq!(me(&server, &app, &third.access), says(200, ""));
    app.refresh(&server, &third.refresh).tokens();
}

// Requests pushed.

#[test]
fn a_pushed_request_that_is_wrong_is_told_what_is_wrong() {
    let server = start("desk-push");
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let long = "s".repeat(1025);
    let request = "invalid_request";
    let scope = "invalid_scope";
    for (name, value, error) in [
        ("response_type", "", request),
        ("response_type", "token", "unsupported_response_type"),
        ("response_mode", "form_post", request),
        ("redirect_uri", "", request),
        ("redirect_uri", "https://evil.example.com/callback", request),
        ("scope", "", scope),
        ("scope", "repo:app.bsky.feed.post", scope),
        ("scope", "atproto repo:app.bsky.feed.like", scope),
        ("scope", "atproto  repo:app.bsky.feed.post", request),
        ("state", &long, request),
        ("code_challenge", "", request),
        ("code_challenge", "abc", request),
        ("code_challenge_method", "", request),
        ("code_challenge_method", "plain", request),
        ("dpop_jkt", "abc", request),
        ("login_hint", "me@example.com", request),
        ("prompt", "now", request),
        ("prompt", "none", request),
        ("request", "a.b.c", request),
        ("request_uri", "urn:x", request),
        ("nonce", "n", request),
        ("claims", "{}", request),
        ("client_id", "", "invalid_client"),
        ("client_id", "junk", "invalid_client_metadata"),
        (
            "client_id",
            "https://nobody.example.com/client.json",
            "invalid_client_metadata",
        ),
    ] {
        let reply = sound(app.push(&server, SCOPE, &[(name, value)]));
        assert_eq!(reply.error(), says(400, error), "{name}={value}");
    }
    let good = sound(app.push(&server, SCOPE, &[("state", ""), ("display", "touch")]));
    assert_eq!(good.status, 201, "{}", good.text());
    let body = good.json();
    assert_eq!(body.as_object().unwrap().len(), 2);
    assert_eq!(body["expires_in"], 300);
    let uri = body["request_uri"].as_str().unwrap();
    assert!(
        uri.starts_with("urn:ietf:params:oauth:request_uri:"),
        "{uri}"
    );
}

#[test]
fn a_request_with_a_permission_set_that_cannot_be_read_is_refused_before_anyone_is_sent_here() {
    let server = start("desk-push-set");
    let app = Client::public(1);
    let scope = format!("{SCOPE} include:com.example.set");
    app.publish(&server.world, &scope);
    let reply = sound(app.push(&server, &scope, &[]));
    assert_eq!(reply.error(), says(400, "invalid_scope"));
    assert!(reply.text().contains("com.example.set"), "{}", reply.text());
    // Without it the same app is let through.
    assert_eq!(sound(app.push(&server, SCOPE, &[])).status, 201);
}

#[test]
fn a_request_too_long_for_a_browsers_address_is_refused_before_anyone_is_sent_here() {
    let server = start("desk-push-long");
    let most: Vec<String> = (0..99)
        .map(|n| format!("repo:com.example.{}.x{n:02}", "a".repeat(43)))
        .collect();
    let most = format!("atproto {}", most.join(" "));
    // Only an app under development can come to so much, with all it may ask
    // for in its id.
    let app = Client {
        id: format!(
            "http://localhost?redirect_uri=http://127.0.0.1/&scope={}",
            most.replace(' ', "+")
        ),
        redirect_uri: "http://127.0.0.1/".into(),
        ..Client::public(1)
    };
    // Each is as long as it may be by itself. Together they are too much.
    let state = "s".repeat(1024);
    let reply = sound(app.push(&server, &most, &[("state", &state)]));
    assert_eq!(reply.error(), says(400, "invalid_request"));
    assert!(reply.text().contains("too long"), "{}", reply.text());

    let reply = sound(app.push(&server, &most, &[("state", "s")]));
    assert_eq!(reply.status, 201, "{}", reply.text());
    let uri = reply.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", &app.id), ("request_uri", &uri)]);
    assert!("/oauth/authorize?".len() + query.len() <= 8000);
}

#[test]
fn a_named_key_must_be_the_one_that_signed_the_proof_if_there_is_a_proof() {
    let server = start("desk-named-key");
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let own = thumbprint(&app.key);
    let other = thumbprint(&Client::public(2).key);
    let push = |jkt: &str| sound(app.push(&server, SCOPE, &[("dpop_jkt", jkt)]));
    assert_eq!(push(&own).status, 201);
    assert_eq!(push(&other).error(), says(400, "invalid_request"));

    let challenge = app.challenge();
    for jkt in ["", &own, &other] {
        let body = form(&[
            ("client_id", &app.id),
            ("response_type", "code"),
            ("redirect_uri", &app.redirect_uri),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("dpop_jkt", jkt),
        ]);
        let headers = format!("Content-Type: {FORM}\r\n");
        let reply = sound(request(&server, "POST", "/oauth/par", &headers, &body));
        assert_eq!(reply.status, 201, "{jkt}: {}", reply.text());
    }
}

#[test]
fn a_session_with_no_key_yet_is_tied_to_the_one_that_brings_the_code() {
    let server = start("desk-bound-late");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    change(
        &server,
        "UPDATE oauth_session SET dpop_jkt = NULL WHERE ?1",
        1,
    );
    let tokens = app.exchange(&server, &code).tokens();
    let bound = only_session(&server).unwrap().dpop_jkt;
    assert_eq!(bound, Some(thumbprint(&app.key)));
    let thief = Client {
        key: Client::public(2).key,
        ..Client::public(1)
    };
    let reply = sound(thief.refresh(&server, &tokens.refresh));
    assert_eq!(reply.error(), says(400, "invalid_grant"));
    app.refresh(&server, &tokens.refresh).tokens();
}

// Clients that have a key of their own.

/// A refresh with this assertion, and a proof with `more` put over it.
fn refresh_as(server: &Server, app: &Client, token: &str, assertion: &str, more: Value) -> Reply {
    let mut fields = refresh_fields(app, token);
    fields.push(("client_assertion_type", JWT));
    fields.push(("client_assertion", assertion));
    let proof = proof(app, "/oauth/token", more);
    send(server, app, "/oauth/token", &proof, &fields)
}

#[test]
fn a_client_with_a_key_pushes_signs_in_and_refreshes() {
    let server = start("desk-keyed");
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    assert_eq!(sound(app.push(&server, SCOPE, &[])).status, 201);
    let silent = sound(app.push(&server, SCOPE, &[("prompt", "none")]));
    assert_eq!(silent.status, 201, "a client with a key may ask in silence");
    let tokens = app.sign_in(&server, SCOPE);
    let next = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(me(&server, &app, &next.access), says(200, ""));
    let session = only_session(&server).unwrap();
    let lasts = session.expires - session.created;
    assert_eq!(lasts, 730 * u64::try_from(DAY).unwrap());
}

#[test]
fn an_assertion_that_is_wrong_is_refused_and_the_session_stays() {
    let server = start("desk-assertions");
    let app = Client::keyed(1);
    let tokens = app.sign_in(&server, SCOPE);
    let bad = says(400, "invalid_client");
    let (kid, key) = app.signs.as_ref().unwrap();
    let ask =
        |assertion: &str| refresh_as(&server, &app, &tokens.refresh, assertion, json!({})).error();
    let at = now();
    for (what, more) in [
        (
            "for the endpoint",
            json!({"aud": format!("{ORIGIN}/oauth/token")}),
        ),
        ("for another server", json!({"aud": "https://other.test"})),
        ("for nobody", json!({"aud": null})),
        (
            "from another",
            json!({"iss": "https://other.example.com/client.json"}),
        ),
        (
            "about another",
            json!({"sub": "https://other.example.com/client.json"}),
        ),
        ("with no name", json!({"jti": null})),
        ("with an empty name", json!({"jti": ""})),
        ("with no time", json!({"iat": null})),
        ("with a fraction", json!({"iat": 1.5})),
        ("old", json!({"iat": at - 75})),
        ("early", json!({"iat": at + 90})),
        ("past its end", json!({"exp": at - 5})),
        ("before its start", json!({"nbf": at + 90})),
    ] {
        assert_eq!(ask(&app.assertion(more)), bad, "{what}");
    }
    let good = claims(&app.assertion(json!({})));
    let other = SigningKey::from_bytes(Curve::P256, &[9; 32]).unwrap();
    // Told that, a client whose keys have changed has the person sign in, and
    // that session has the new key.
    let changed = sign(&other, &json!({"alg": "ES256", "kid": "k2"}), &good);
    assert_eq!(ask(&changed), says(400, "invalid_grant"));
    for (what, header, key) in [
        ("no key id", json!({"alg": "ES256"}), key),
        (
            "another algorithm",
            json!({"alg": "HS256", "kid": kid}),
            key,
        ),
        ("another key", json!({"alg": "ES256", "kid": kid}), &other),
    ] {
        assert_eq!(ask(&sign(key, &header, &good)), bad, "{what}");
    }
    assert_eq!(ask("a.b.c"), bad);

    let none = refresh_fields(&app, &tokens.refresh);
    let reply = send(
        &server,
        &app,
        "/oauth/token",
        &proof(&app, "/oauth/token", json!({})),
        &none,
    );
    assert_eq!(reply.error(), says(400, "invalid_request"));
    let assertion = app.assertion(json!({}));
    for kind in [
        "",
        "urn:ietf:params:oauth:client-assertion-type:saml2-bearer",
    ] {
        let mut fields = none.clone();
        fields.extend([
            ("client_assertion_type", kind),
            ("client_assertion", &assertion),
        ]);
        let proof = proof(&app, "/oauth/token", json!({}));
        let reply = send(&server, &app, "/oauth/token", &proof, &fields);
        assert_eq!(reply.error(), bad, "{kind}");
    }
    assert_eq!(only_session(&server).unwrap().generation, 1);
    // One for several servers is as good.
    let many = app.assertion(json!({"aud": ["https://other.test", ORIGIN]}));
    assert_eq!(ask(&many), says(200, ""));
}

#[test]
fn an_assertion_is_good_once_wherever_it_was_used() {
    let server = start("desk-assertion-once");
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    let used = app.assertion(json!({}));
    let next = refresh_as(&server, &app, &tokens.refresh, &used, json!({})).tokens();
    let reply = refresh_as(&server, &app, &next.refresh, &used, json!({}));
    assert_eq!(reply.error(), says(400, "invalid_client"));

    let challenge = app.challenge();
    let push = |assertion: &str| {
        let fields = [
            ("client_id", app.id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", &app.redirect_uri),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("client_assertion_type", JWT),
            ("client_assertion", assertion),
        ];
        let proof = proof(&app, "/oauth/par", json!({}));
        send(&server, &app, "/oauth/par", &proof, &fields)
    };
    assert_eq!(push(&used).error(), says(400, "invalid_client"));
    let pushed = app.assertion(json!({}));
    assert_eq!(push(&pushed).status, 201);
    assert_eq!(push(&pushed).error(), says(400, "invalid_client"));
    let reply = refresh_as(&server, &app, &next.refresh, &pushed, json!({}));
    assert_eq!(reply.error(), says(400, "invalid_client"));
    app.refresh(&server, &next.refresh).tokens();

    // The server does not know what it was sent before it started.
    let before = app.assertion(json!({"iat": now() - 40}));
    let reply = refresh_as(&server, &app, &next.refresh, &before, json!({}));
    assert_eq!(reply.error(), says(503, "temporarily_unavailable"));
}

#[test]
fn an_assertion_by_the_key_of_the_proofs_is_refused() {
    let server = start("desk-shared-key");
    let mut app = Client::keyed(1);
    app.key = app.signs.as_ref().unwrap().1.clone();
    let code = server.approve(&app, SCOPE);
    let reply = sound(app.exchange(&server, &code));
    assert_eq!(reply.error(), says(400, "invalid_client"));
    assert_eq!(only_session(&server).unwrap().generation, 0);
}

#[test]
fn a_server_whose_clock_is_wrong_says_so_and_touches_nothing() {
    let server = start("desk-clock");
    let app = Client::keyed(1);
    let tokens = app.sign_in(&server, SCOPE);
    let ask = |assertion: u64, proof: u64| {
        let assertion = app.assertion(json!({"iat": assertion, "exp": assertion + 60}));
        let more = json!({"iat": proof});
        refresh_as(&server, &app, &tokens.refresh, &assertion, more).error()
    };
    // Two signatures by the client that agree on the time, one of them over
    // a nonce this server has just given out.
    for theirs in [now() - 3600, now() + 3600, now() + 400_000_000] {
        assert_eq!(ask(theirs, theirs), says(503, "temporarily_unavailable"));
    }
    assert_eq!(ask(now() - 3600, now() - 3500), says(400, "invalid_client"));
    assert_eq!(only_session(&server).unwrap().generation, 1);
    app.refresh(&server, &tokens.refresh).tokens();
}

#[test]
fn a_store_that_another_program_has_is_waited_for_and_then_asked_for_later() {
    let server = start("desk-busy");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    let other = rusqlite::Connection::open(&server.path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let reply = app.refresh(&server, &tokens.refresh);
    assert_eq!(reply.error(), says(503, "temporarily_unavailable"));
    assert!(reply.header("retry-after").is_some());
    other.execute_batch("ROLLBACK").unwrap();
    app.refresh(&server, &tokens.refresh).tokens();
}

#[test]
fn a_client_with_no_key_is_not_asked_for_what_it_sends_of_one() {
    let server = start("desk-public-assertion");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    refresh_as(&server, &app, &tokens.refresh, "nonsense", json!({})).tokens();
}

#[test]
fn a_document_is_looked_at_again_after_six_hours_and_not_before() {
    let server = start("desk-look");
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    grow_old(&server, 5 * HOUR);
    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(server.world.asked(), [""; 0]);

    grow_old(&server, 2 * HOUR);
    let looked = |server: &Server| {
        let at = only_session(server).unwrap().key_checked.unwrap() / 1_000_000;
        now().abs_diff(at) < 60
    };
    assert!(!looked(&server));
    // Whoever is refused all the same has nothing fetched for them.
    let thief = Client {
        key: Client::public(2).key,
        ..Client::keyed(1)
    };
    let reply = thief.refresh(&server, &tokens.refresh);
    assert_eq!(reply.error(), says(400, "invalid_grant"));
    let forged = refresh_as(&server, &app, &tokens.refresh, "a.b.c", json!({}));
    assert_eq!(forged.error(), says(400, "invalid_client"));
    assert_eq!(server.world.asked(), [""; 0]);

    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(server.world.asked(), [CLIENT]);
    assert!(looked(&server));
    app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(server.world.asked(), [""; 0]);
}

#[test]
fn several_that_refresh_at_once_when_a_look_is_due_all_get_the_same_next_token() {
    let server = start("desk-look-race");
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    grow_old(&server, 7 * HOUR);
    server.world.delay_ms.store(300, Ordering::SeqCst);
    let requests: Vec<_> = (0..6)
        .map(|_| {
            let assertion = app.assertion(json!({}));
            let mut fields = refresh_fields(&app, &tokens.refresh);
            fields.extend([
                ("client_assertion_type", JWT),
                ("client_assertion", &assertion),
            ]);
            written(&app, &fields)
        })
        .collect();
    let replies = at_once(&[&server], &requests);
    let next = replies[0].tokens().refresh;
    for reply in &replies {
        assert_eq!(reply.tokens().refresh, next);
    }
    // A few may have looked at once, and it was noted that they did.
    assert!(server.world.asked().iter().all(|at| at == CLIENT));
    app.refresh(&server, &next).tokens();
    assert_eq!(server.world.asked(), [""; 0]);
}

#[test]
fn a_session_ends_when_its_key_has_left_the_clients_document() {
    /// Writes the new document, with another client to take a key from.
    type Document = fn(&Client) -> Value;
    let other = Client::keyed(7);
    let gone: [(&str, Document); 3] = [
        ("another key of the same id", |other| other.document(SCOPE)),
        ("the same key by another id", |_| {
            let app = Client::keyed(1);
            let mut document = app.document(SCOPE);
            document["jwks"]["keys"][0]["kid"] = json!("k2");
            document
        }),
        ("no keys any more", |_| Client::public(1).document(SCOPE)),
    ];
    for (what, document) in gone {
        let server = start("desk-look-gone");
        let app = Client::keyed(1);
        let tokens = app.sign_in(&server, SCOPE);
        server.world.put(CLIENT, document(&other).to_string());
        // Until the document is read again nobody knows.
        let tokens = app.refresh(&server, &tokens.refresh).tokens();
        grow_old(&server, 7 * HOUR);
        let reply = sound(app.refresh(&server, &tokens.refresh));
        assert_eq!(reply.error(), says(400, "invalid_grant"), "{what}");
        assert_eq!(only_session(&server), None, "{what}");
        assert_eq!(
            me(&server, &app, &tokens.access),
            says(401, "invalid_token")
        );
    }
}

#[test]
fn a_document_that_cannot_be_had_ends_no_session_and_after_three_days_stops_it() {
    for (name, trouble) in [
        ("desk-look-down", Trouble::Unreachable("timed out".into())),
        ("desk-look-missing", Trouble::Status(404)),
    ] {
        let mut server = start(name);
        let app = Client::keyed(1);
        let tokens = app.sign_in(&server, SCOPE);
        server.world.fail(CLIENT, trouble);
        grow_old(&server, 71 * HOUR);
        let checked = only_session(&server).unwrap().key_checked;
        let tokens = app.refresh(&server, &tokens.refresh).tokens();
        assert_eq!(server.world.asked(), [CLIENT]);
        // For a minute it is remembered that it could not be had.
        let tokens = app.refresh(&server, &tokens.refresh).tokens();
        assert_eq!(server.world.asked(), [""; 0]);
        assert_eq!(only_session(&server).unwrap().key_checked, checked);

        grow_old(&server, 2 * HOUR);
        let reply = sound(app.refresh(&server, &tokens.refresh));
        assert_eq!(reply.error(), says(503, "temporarily_unavailable"));
        assert!(!reply.text().contains("clock"), "{}", reply.text());
        // What it has already it can go on using.
        assert_eq!(me(&server, &app, &tokens.access), says(200, ""));

        app.publish(&server.world, SCOPE);
        server.restart();
        app.refresh(&server, &tokens.refresh).tokens();
        app.refresh(&server, &tokens.refresh).tokens();
    }
}

#[test]
fn a_document_that_makes_no_sense_is_one_that_cannot_be_had() {
    let server = start("desk-look-nonsense");
    let app = Client::keyed(1);
    let tokens = app.sign_in(&server, SCOPE);
    grow_old(&server, 7 * HOUR);
    // What a host answers any address with while it is being mended.
    server.world.put(CLIENT, "<!doctype html><p>Back soon");
    app.refresh(&server, &tokens.refresh).tokens();
}

#[test]
fn strangers_with_keys_of_their_own_cannot_keep_a_client_from_refreshing() {
    let server = start("desk-crowd");
    let app = Client::keyed(1);
    let tokens = app.sign_in(&server, SCOPE);
    // Anyone can publish a document with a key in it. Eight of them, each
    // with as many requests as one client may make, fill the list of
    // assertions used.
    let mut told = Vec::new();
    let began = Instant::now();
    for crowd in 0..=8 {
        let stranger = Client {
            id: format!("https://app.example.com/{crowd}.json"),
            ..Client::keyed(1)
        };
        stranger.publish(&server.world, SCOPE);
        for _ in 0..64 {
            told.push(stranger.push(&server, SCOPE, &[]).error());
        }
    }
    assert_eq!(told.first(), Some(&says(201, "")));
    // Each is remembered for a minute. Under emulation, as in
    // tools/test-arm.sh, so many take longer to make, and the list is not
    // full in the end. What follows has to be so either way.
    if began.elapsed() < Duration::from_secs(50) {
        assert_eq!(told.last(), Some(&says(503, "temporarily_unavailable")));
    }
    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    // Nor does that make one good twice.
    let used = app.assertion(json!({}));
    let next = refresh_as(&server, &app, &tokens.refresh, &used, json!({})).tokens();
    let reply = refresh_as(&server, &app, &next.refresh, &used, json!({}));
    assert_eq!(reply.error(), says(400, "invalid_client"));
}

// Codes.

#[test]
fn a_code_that_comes_with_something_wrong_is_spent() {
    /// Makes one thing about the client wrong.
    type Spoil = fn(&mut Client);
    let app = Client::public(1);
    let wrong: [(&str, Spoil); 4] = [
        ("another verifier", |app| app.verifier = "x".repeat(43)),
        ("another address", |app| app.redirect_uri.push('2')),
        ("another client", |app| {
            app.id = "https://other.example.com/client.json".into()
        }),
        ("another key", |app| app.key = Client::public(2).key),
    ];
    for (what, spoil) in wrong {
        let server = start("desk-code-wrong");
        let code = server.approve(&app, SCOPE);
        let mut other = Client {
            verifier: app.verifier.clone(),
            ..Client::public(1)
        };
        spoil(&mut other);
        let reply = sound(other.exchange(&server, &code));
        assert_eq!(reply.error(), says(400, "invalid_grant"), "{what}");
        assert_eq!(only_session(&server), None, "{what}");
        let reply = app.exchange(&server, &code);
        assert_eq!(reply.error(), says(400, "invalid_grant"), "{what}");
    }
}

#[test]
fn a_code_that_this_server_did_not_make_is_refused() {
    let server = start("desk-code-forged");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    let tokens = app.sign_in(&start("desk-code-elsewhere"), SCOPE);
    let mut changed = code.clone().into_bytes();
    changed[0] = if changed[0] == b'A' { b'B' } else { b'A' };
    let changed = String::from_utf8(changed).unwrap();
    for bad in [
        &changed,
        &tokens.refresh,
        "x",
        &code[1..],
        &format!("{code}A"),
    ] {
        let reply = sound(app.exchange(&server, bad));
        assert_eq!(reply.error(), says(400, "invalid_grant"), "{bad}");
        let reply = sound(app.refresh(&server, bad));
        assert_eq!(reply.error(), says(400, "invalid_grant"), "{bad}");
    }
    // A code is not a refresh token.
    assert_eq!(
        app.refresh(&server, &code).error(),
        says(400, "invalid_grant")
    );
    app.exchange(&server, &code).tokens();
}

#[test]
fn a_code_brought_twice_ends_the_session_for_ten_minutes_and_no_longer() {
    let server = start("desk-code-replay");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    let tokens = app.exchange(&server, &code).tokens();
    // Months later someone finds the code in a browser's history.
    grow_old(&server, 11 * MINUTE);
    let finder = |app: &Client| Client {
        key: Client::public(2).key,
        verifier: app.verifier.clone(),
        ..Client::public(1)
    };
    for who in [&app, &finder(&app)] {
        let reply = sound(who.exchange(&server, &code));
        assert_eq!(reply.error(), says(400, "invalid_grant"));
    }
    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    let out = sound(app.post(&server, "/oauth/revoke", &[("token", &tokens.refresh)]));
    assert_eq!(out.status, 200);
    // Within ten minutes it was more likely caught on its way.
    let app = Client::public(3);
    let code = server.approve(&app, SCOPE);
    let tokens = app.exchange(&server, &code).tokens();
    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    grow_old(&server, 9 * MINUTE);
    assert_eq!(me(&server, &app, &tokens.access), says(200, ""));
    let reply = sound(finder(&app).exchange(&server, &code));
    assert_eq!(reply.error(), says(400, "invalid_grant"));
    assert_eq!(only_session(&server), None);
    assert_eq!(
        me(&server, &app, &tokens.access),
        says(401, "invalid_token")
    );
}

#[test]
fn a_code_is_good_for_five_minutes_by_a_clock_that_can_be_trusted() {
    let server = start("desk-code-late");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    grow_old(&server, 6 * MINUTE);
    for state in [
        PowerState::Waking,
        PowerState::WindingDown,
        PowerState::Asleep,
    ] {
        power(&server, state);
        let reply = sound(app.exchange(&server, &code));
        assert_eq!(
            reply.error(),
            says(503, "temporarily_unavailable"),
            "{state:?}"
        );
        assert!(reply.text().contains("clock"), "{}", reply.text());
    }
    // The clock was an hour ahead, say, and has been put right.
    grow_old(&server, -2 * MINUTE);
    app.exchange(&server, &code).tokens();

    change(&server, "DELETE FROM oauth_session WHERE ?1", 1);
    power(&server, PowerState::Thrifty);
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    grow_old(&server, 6 * MINUTE);
    let reply = sound(app.exchange(&server, &code));
    assert_eq!(reply.error(), says(400, "invalid_grant"));
    assert_eq!(only_session(&server), None);
}

/// A request written out, so that several can be sent at once.
fn written(app: &Client, fields: &[(&str, &str)]) -> (String, String) {
    let proof = proof(app, "/oauth/token", json!({}));
    let headers = format!("DPoP: {proof}\r\nContent-Type: {FORM}\r\n");
    (headers, form(fields))
}

/// Sends all of these at the same moment, each to one of the servers in
/// turn.
fn at_once(servers: &[&Server], requests: &[(String, String)]) -> Vec<Reply> {
    let ready = Barrier::new(requests.len());
    std::thread::scope(|scope| {
        let sent: Vec<_> = requests
            .iter()
            .zip(servers.iter().cycle())
            .map(|((headers, body), server)| {
                let ready = &ready;
                scope.spawn(move || {
                    ready.wait();
                    sound(request(server, "POST", "/oauth/token", headers, body))
                })
            })
            .collect();
        sent.into_iter().map(|one| one.join().unwrap()).collect()
    })
}

#[test]
fn of_several_that_bring_one_code_at_once_one_is_answered() {
    let server = start("desk-code-race");
    let app = Client::public(1);
    greet(&server, &app);
    for _ in 0..5 {
        let code = server.approve(&app, SCOPE);
        let fields = exchange_fields(&app, &code);
        let requests: Vec<_> = (0..6).map(|_| written(&app, &fields)).collect();
        let replies = at_once(&[&server], &requests);
        let good = replies.iter().filter(|reply| reply.status == 200).count();
        assert_eq!(good, 1);
        for reply in replies.iter().filter(|reply| reply.status != 200) {
            assert_eq!(reply.error(), says(400, "invalid_grant"));
        }
        assert_eq!(only_session(&server), None);
        change(&server, "DELETE FROM oauth_challenge WHERE ?1", 1);
    }
}

// Refresh tokens.

#[test]
fn several_that_refresh_at_once_all_get_the_same_next_token() {
    let server = start("desk-refresh-race");
    let app = Client::public(1);
    let mut tokens = app.sign_in(&server, SCOPE);
    for round in 2..7 {
        let fields = refresh_fields(&app, &tokens.refresh);
        let requests: Vec<_> = (0..8).map(|_| written(&app, &fields)).collect();
        let all: Vec<Tokens> = at_once(&[&server], &requests)
            .iter()
            .map(Reply::tokens)
            .collect();
        for one in &all {
            assert_eq!(one.refresh, all[0].refresh);
            assert_eq!(me(&server, &app, &one.access), says(200, ""));
        }
        assert_eq!(only_session(&server).unwrap().generation, round);
        tokens = all[0].clone();
    }
}

#[test]
fn two_servers_over_one_store_do_not_take_each_other_for_thieves() {
    let mut server = start("desk-refresh-two");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    let first = server.address;
    server.restart();
    let second = std::mem::replace(&mut server.address, first);
    let reply = app.refresh(&server, &tokens.refresh).tokens();
    server.address = second;
    let again = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(again.refresh, reply.refresh);
}

#[test]
fn answers_that_are_lost_within_the_minute_are_given_again_however_many() {
    let server = start("desk-lost");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    let first = app.refresh(&server, &tokens.refresh).tokens();
    for _ in 0..4 {
        let again = app.refresh(&server, &tokens.refresh).tokens();
        assert_eq!(again.refresh, first.refresh);
    }
    assert_eq!(only_session(&server).unwrap().generation, 2);
    app.refresh(&server, &first.refresh).tokens();
}

/// One that is only a few behind may have been overtaken on its way, and ends
/// the session once a minute is over: see `overtaken_refresh.rs` and
/// `desk_tests.rs`.
#[test]
fn a_refresh_token_nine_behind_ends_the_session() {
    let server = start("desk-reuse");
    let app = Client::public(1);
    let first = app.sign_in(&server, SCOPE);
    let mut last = first.clone();
    for _ in 0..9 {
        last = app.refresh(&server, &last.refresh).tokens();
    }
    let reply = sound(app.refresh(&server, &first.refresh));
    assert_eq!(reply.error(), says(400, "invalid_grant"));
    assert_eq!(only_session(&server), None);
    assert_eq!(me(&server, &app, &last.access), says(401, "invalid_token"));
    let reply = sound(app.refresh(&server, &last.refresh));
    assert_eq!(reply.error(), says(400, "invalid_grant"));
}

#[test]
fn whoever_has_a_token_and_not_its_key_can_do_nothing_with_it() {
    let server = start("desk-stolen");
    let app = Client::public(1);
    let first = app.sign_in(&server, SCOPE);
    let second = app.refresh(&server, &first.refresh).tokens();
    let third = app.refresh(&server, &second.refresh).tokens();
    let thief = Client {
        key: Client::public(2).key,
        ..Client::public(1)
    };
    let stranger = Client {
        id: "https://other.example.com/client.json".into(),
        ..Client::public(1)
    };
    for who in [&thief, &stranger] {
        for token in [&first, &second, &third] {
            let reply = sound(who.refresh(&server, &token.refresh));
            assert_eq!(reply.error(), says(400, "invalid_grant"));
            let reply = sound(who.post(&server, "/oauth/revoke", &[("token", &token.refresh)]));
            assert_eq!((reply.status, reply.text().as_str()), (200, "{}"));
        }
    }
    assert_eq!(me(&server, &app, &third.access), says(200, ""));
    app.refresh(&server, &third.refresh).tokens();
}

#[test]
fn a_store_put_back_from_a_copy_catches_up_with_its_clients() {
    let mut server = start("desk-restored");
    let app = Client::public(1);
    let first = app.sign_in(&server, SCOPE);
    let copy = server.path.with_file_name("copy.db");
    rusqlite::Connection::open(&server.path)
        .unwrap()
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    let second = app.refresh(&server, &first.refresh).tokens();
    let third = app.refresh(&server, &second.refresh).tokens();

    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o600)).unwrap();
    server.path = copy;
    server.restart();
    assert_eq!(only_session(&server).unwrap().generation, 1);
    assert_eq!(me(&server, &app, &third.access), says(200, ""));
    let fourth = app.refresh(&server, &third.refresh).tokens();
    assert_eq!(only_session(&server).unwrap().generation, 4);
    app.refresh(&server, &fourth.refresh).tokens();
}

#[test]
fn a_server_that_stopped_before_it_answered_answers_after() {
    let mut server = start("desk-died");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    let (id, _) = server.kept().read_refresh(&tokens.refresh).unwrap();
    // What the server writes, with nobody there to send the answer.
    let moved = server.store().turn(id.as_bytes(), |row| Change::Move {
        generation: row.generation + 1,
        brought: row.generation,
        jkt: row.dpop_jkt.clone().unwrap(),
        refreshed: row.refreshed,
        expires: row.expires,
        key_checked: None,
    });
    assert_eq!(moved.unwrap().unwrap().generation, 2);
    server.restart();
    let next = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(next.refresh, server.kept().refresh(&id, 2));
    assert_eq!(only_session(&server).unwrap().generation, 2);
    assert_eq!(me(&server, &app, &next.access), says(200, ""));
    app.refresh(&server, &next.refresh).tokens();
}

#[test]
fn a_session_is_over_when_its_time_is_and_not_by_a_clock_that_may_be_wrong() {
    // Fourteen days from the sign-in however often it is refreshed, and for
    // a client with a key ninety days from the last time.
    for (name, app, age) in [
        ("desk-over", Client::public(1), 14 * DAY),
        ("desk-over-keyed", Client::keyed(1), 91 * DAY),
    ] {
        let server = start(name);
        app.publish(&server.world, SCOPE);
        let tokens = app.sign_in(&server, SCOPE);
        grow_old(&server, age);
        for state in [PowerState::Waking, PowerState::WindingDown] {
            power(&server, state);
            let reply = sound(app.refresh(&server, &tokens.refresh));
            assert_eq!(
                reply.error(),
                says(503, "temporarily_unavailable"),
                "{name}"
            );
        }
        power(&server, PowerState::Awake);
        let reply = sound(app.refresh(&server, &tokens.refresh));
        assert_eq!(reply.error(), says(400, "invalid_grant"), "{name}");
        // It is left where it is: a clock put right brings it back.
        grow_old(&server, -2 * DAY);
        app.refresh(&server, &tokens.refresh).tokens();
    }
}

#[test]
fn apps_stay_signed_in_while_writes_are_closed() {
    let server = start("desk-closed");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    power(&server, PowerState::WindingDown);
    let tokens = app.exchange(&server, &code).tokens();
    power(&server, PowerState::Asleep);
    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    power(&server, PowerState::Waking);
    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(me(&server, &app, &tokens.access), says(200, ""));
    let out = sound(app.post(&server, "/oauth/revoke", &[("token", &tokens.access)]));
    assert_eq!(out.status, 200);
    assert_eq!(only_session(&server), None);
}

#[test]
fn a_token_does_not_outlast_its_session() {
    let server = start("desk-last");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    grow_old(&server, 14 * DAY - 2 * MINUTE);
    let last = sound(app.refresh(&server, &tokens.refresh));
    let lasts = last.json()["expires_in"].as_u64().unwrap();
    assert!((60..=120).contains(&lasts), "{lasts}");
    let ends = only_session(&server).unwrap().expires / 1_000_000;
    let said = claims(&last.tokens().access);
    assert!(said["exp"].as_u64().unwrap() <= ends);
    assert_eq!(me(&server, &app, &last.tokens().access), says(200, ""));
    grow_old(&server, 2 * MINUTE);
    let over = me(&server, &app, &last.tokens().access);
    assert_eq!(over, says(401, "invalid_token"));
}

#[test]
fn a_client_that_may_not_refresh_has_one_token_and_no_more() {
    let server = start("desk-once");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    change(
        &server,
        "UPDATE oauth_session SET refreshes = 0 WHERE ?1",
        1,
    );
    let reply = sound(app.exchange(&server, &code));
    let body = reply.json();
    assert!(body.get("refresh_token").is_none(), "{body}");
    assert_eq!(body["expires_in"], 1500);
    let access = body["access_token"].as_str().unwrap();
    assert_eq!(me(&server, &app, access), says(200, ""));
    let session = only_session(&server).unwrap();
    let ends = session.expires / 1_000_000;
    assert_eq!(claims(access)["exp"].as_u64(), Some(ends));
    // Nobody was given this, and it would be of no use.
    let token = server.kept().refresh(&SessionId::from_bytes(session.id), 1);
    let reply = sound(app.refresh(&server, &token));
    assert_eq!(reply.error(), says(400, "invalid_grant"));
}

#[test]
fn tokens_are_good_when_the_clock_is_behind_what_the_store_has_written() {
    let server = start("desk-behind");
    let app = Client::public(1);
    let post = |access: &str| {
        let record = json!({
            "$type": "app.bsky.feed.post", "text": "hello",
            "createdAt": "2026-12-22T00:00:00Z",
        });
        let input = json!({
            "repo": DID, "collection": "app.bsky.feed.post", "record": record,
            "validate": false,
        });
        app.procedure(&server, access, "com.atproto.repo.createRecord", &input)
            .error()
    };
    let first = app.sign_in(&server, SCOPE);
    assert_eq!(post(&first.access), says(200, ""));
    // The same as a board that wakes thinking it is two days ago.
    change(&server, "UPDATE event SET time = time + ?1", 2 * DAY);
    let ahead = now() + 170_000;
    for generation in 2..5 {
        let app = Client::public(generation);
        change(&server, "DELETE FROM oauth_session WHERE ?1", 1);
        let tokens = app.sign_in(&server, SCOPE);
        let next = app.refresh(&server, &tokens.refresh);
        assert_eq!(next.json()["expires_in"], 1500);
        let said = claims(&next.tokens().access);
        assert!(said["iat"].as_u64().unwrap() > ahead, "{said}");
        assert_eq!(me(&server, &app, &next.tokens().access), says(200, ""));
        let last = app.refresh(&server, &next.tokens().refresh).tokens();
        assert_eq!(me(&server, &app, &last.access), says(200, ""));
    }
}

// Ending a session.

#[test]
fn whoever_holds_any_token_of_a_session_can_end_it() {
    /// Which token is brought, of the first and the last given out.
    type Pick = fn(&Server, &Tokens, &Tokens) -> String;
    let kinds: [(&str, Pick); 5] = [
        ("refresh token", |_, _, last| last.refresh.clone()),
        ("refresh token from before", |_, first, _| {
            first.refresh.clone()
        }),
        ("access token", |_, _, last| last.access.clone()),
        ("access token from before", |_, first, _| {
            first.access.clone()
        }),
        ("access token out of time", |server, _, last| {
            let (session, generation) = server.kept().read_refresh(&last.refresh).unwrap();
            let expired = Access {
                session,
                generation,
                issuer: ORIGIN.into(),
                audience: format!("did:web:{HOST}"),
                did: DID.into(),
                jkt: thumbprint(&Client::public(1).key),
                issued: now() - 4000,
                expires: now() - 2500,
            };
            server.kept().access(&expired).unwrap()
        }),
    ];
    let app = Client::public(1);
    let form_type = format!("Content-Type: {FORM}\r\n");
    for (what, pick) in kinds {
        for bare in [false, true] {
            let server = start("desk-revoke");
            let first = app.sign_in(&server, SCOPE);
            let last = app.refresh(&server, &first.refresh).tokens();
            let token = pick(&server, &first, &last);
            // The reference client brings its id and a proof. A script that
            // has only the token may still do some good with it.
            let reply = if bare {
                let body = form(&[("token", &token), ("token_type_hint", "x")]);
                sound(request(&server, "POST", "/oauth/revoke", &form_type, &body))
            } else {
                sound(app.post(&server, "/oauth/revoke", &[("token", &token)]))
            };
            assert_eq!((reply.status, reply.text().as_str()), (200, "{}"), "{what}");
            assert_eq!(only_session(&server), None, "{what}");
            assert_eq!(me(&server, &app, &last.access), says(401, "invalid_token"));
            let reply = app.refresh(&server, &last.refresh);
            assert_eq!(reply.error(), says(400, "invalid_grant"), "{what}");
            // Once more is no fault.
            let reply = sound(app.post(&server, "/oauth/revoke", &[("token", &token)]));
            assert_eq!(reply.status, 200, "{what}");
        }
    }
}

#[test]
fn what_is_no_token_of_the_session_ends_nothing_and_is_not_told_so() {
    let server = start("desk-revoke-not");
    let app = Client::public(1);
    let code = server.approve(&app, SCOPE);
    let tokens = app.exchange(&server, &code).tokens();
    let mut changed = tokens.refresh.clone();
    let last = if changed.ends_with('A') { "E" } else { "A" };
    changed.replace_range(changed.len() - 1.., last);
    let password = {
        let body = json!({"identifier": DID, "password": server.app_password}).to_string();
        let path = "/xrpc/com.atproto.server.createSession";
        let headers = "Content-Type: application/json\r\n";
        let reply = request(&server, "POST", path, headers, &body);
        reply.json()["refreshJwt"].as_str().unwrap().to_owned()
    };
    for token in [
        &code,
        &changed,
        "x",
        "a.b.c",
        &password,
        &"é\"\r\n".repeat(50),
    ] {
        let reply = sound(app.post(&server, "/oauth/revoke", &[("token", token)]));
        assert_eq!(
            (reply.status, reply.text().as_str()),
            (200, "{}"),
            "{token}"
        );
    }
    for fields in [&[][..], &[("token", "")]] {
        let reply = sound(app.post(&server, "/oauth/revoke", fields));
        assert_eq!(reply.error(), says(400, "invalid_request"));
    }
    // A proof that is no good is a fault of its own, and is told.
    let bad = proof(&app, "/oauth/token", json!({}));
    let fields = [("token", tokens.refresh.as_str())];
    let reply = send(&server, &app, "/oauth/revoke", &bad, &fields);
    assert_eq!(reply.error(), says(401, "invalid_dpop_proof"));
    app.refresh(&server, &tokens.refresh).tokens();
}

#[test]
fn a_session_ended_from_elsewhere_is_over_at_the_next_request() {
    let server = start("desk-ended");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.end_oauth_sessions(&account).unwrap().len(), 1);
    assert_eq!(
        me(&server, &app, &tokens.access),
        says(401, "invalid_token")
    );
    let reply = sound(app.refresh(&server, &tokens.refresh));
    assert_eq!(reply.error(), says(400, "invalid_grant"));
}
