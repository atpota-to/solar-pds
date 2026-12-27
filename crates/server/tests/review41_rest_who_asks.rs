//! Review of what each kind of caller gets for a method that stays at this server
//! and is not answered here (`not_here` in `crates/server/src/respond/own.rs`):
//! nobody, an app password, a refresh token, a token that is nonsense, and an app
//! that signed in with OAuth, whose proof may lack a nonce.
//!
//! What has to hold: whoever has a good token of either kind is told what to do
//! instead, with 501, and never with a word that makes an app sign in or refresh
//! once more, which would not help. An app whose proof lacks the nonce, as every
//! app's first does, is given one with 401 and a challenge that its library acts
//! on, and with that it gets to the 501, whichever method it was. The answer has to
//! be readable by a script in a browser both times.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, HANDLE, ORIGIN, Reply, Server, request, start};
use serde_json::json;

/// Some that an app password is refused by the reference, some it is not, some that
/// nobody has given a name yet, and some with another case.
const STAY: [&str; 12] = [
    "com.atproto.server.deleteAccount",
    "com.atproto.server.createAppPassword",
    "com.atproto.server.updateEmail",
    "com.atproto.identity.updateHandle",
    "com.atproto.identity.signPlcOperation",
    "com.atproto.repo.importRepo",
    "com.atproto.repo.listMissingBlobs",
    "com.atproto.admin.getAccountInfo",
    "com.atproto.temp.checkHandleAvailability",
    "com.atproto.sync.requestCrawl",
    "com.atproto.server.nobodyThoughtOfThis",
    "COM.ATPROTO.SERVER.deleteAccount",
];

const FROM_A_PAGE: &str = "Origin: https://app.example.com\r\n";

/// Refused with what to do instead, for a page's script to read.
fn says_what_to_do(reply: &Reply, what: &str) {
    assert_eq!(
        reply.error(),
        (501, "MethodNotImplemented".into()),
        "{what}"
    );
    assert_eq!(
        reply.header("access-control-allow-origin"),
        Some("*"),
        "{what}"
    );
    assert_eq!(reply.header("www-authenticate"), None, "{what}");
    let message = reply.json()["message"].as_str().unwrap().to_owned();
    assert!(!message.contains("OAuth"), "{what}: {message}");
    assert!(message.len() > 30, "{what}: {message}");
}

fn tokens(server: &Server) -> [String; 2] {
    let body = json!({"identifier": HANDLE, "password": server.app_password});
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        "Content-Type: application/json\r\n",
        &body.to_string(),
    );
    ["accessJwt", "refreshJwt"].map(|name| reply.json()[name].as_str().unwrap().to_owned())
}

/// Holds.
#[test]
fn whoever_asks_is_told_what_to_do_instead() {
    let server = start("rest-who-asks");
    let [access, refresh] = tokens(&server);
    for name in STAY {
        let path = format!("/xrpc/{name}");
        for (who, header) in [
            ("nobody", String::new()),
            (
                "an app password",
                format!("Authorization: Bearer {access}\r\n"),
            ),
            (
                "a refresh token",
                format!("Authorization: Bearer {refresh}\r\n"),
            ),
            ("nonsense", "Authorization: Bearer a.b.c\r\n".to_owned()),
            (
                "an admin",
                "Authorization: Basic YWRtaW46eA==\r\n".to_owned(),
            ),
        ] {
            for (method, body) in [("GET", ""), ("POST", "{}")] {
                let kind = if body.is_empty() {
                    ""
                } else {
                    "Content-Type: application/json\r\n"
                };
                let headers = format!("{FROM_A_PAGE}{header}{kind}");
                let reply = request(&server, method, &path, &headers, body);
                says_what_to_do(&reply, &format!("{method} {name} by {who}"));
            }
        }
    }
}

/// Holds.
#[test]
fn an_app_whose_proof_has_no_nonce_yet_goes_on_and_is_told_too() {
    let server = start("rest-nonce");
    let app = Client::public(41);
    let access = app
        .sign_in(
            &server,
            "atproto transition:generic identity:* account:*?action=manage",
        )
        .access;
    for name in STAY {
        for (method, body) in [("GET", ""), ("POST", r#"{"password":"x"}"#)] {
            let what = format!("{method} {name}");
            let path = format!("/xrpc/{name}");
            let ask = || {
                let proof = app.proof(method, &format!("{ORIGIN}{path}"), Some(&access), json!({}));
                let headers = format!(
                    "{FROM_A_PAGE}Authorization: DPoP {access}\r\nDPoP: {proof}\r\n\
                     Content-Type: application/json\r\n"
                );
                request(&server, method, &path, &headers, body)
            };
            *app.nonce.borrow_mut() = None;
            let first = ask();
            assert_eq!(first.error(), (401, "use_dpop_nonce".into()), "{what}");
            // What the reference's client goes by, in this header and in no other place.
            let challenge = first.header("www-authenticate").unwrap();
            assert!(
                challenge.starts_with("DPoP") && challenge.contains("error=\"use_dpop_nonce\""),
                "{what}: {challenge}"
            );
            let exposed = first.header("access-control-expose-headers").unwrap();
            for name in ["DPoP-Nonce", "WWW-Authenticate"] {
                assert!(exposed.contains(name), "{what}: {exposed}");
            }
            assert_eq!(first.header("access-control-allow-origin"), Some("*"));
            let nonce = first.header("dpop-nonce").unwrap().to_owned();
            *app.nonce.borrow_mut() = Some(nonce);
            says_what_to_do(&ask(), &what);
        }
    }
}
