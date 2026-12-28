//! Review of two things that `respond/own.rs` says of itself, and that were not so. Both
//! tests here failed for that until they were mended.
//!
//! It says that what is asked about an account is passed on to nobody. The names under
//! `com.atproto.temp.` were left out of its list. `checkHandleAvailability` has an email
//! address and a birth date in its query, `requestPhoneVerification` a telephone number
//! in its body, and both went to the AppView, or to any service that was named. (So they
//! do from the reference, which answers `checkSignupQueue` itself and not these.)
//!
//! It says that the message is what an app shows whoever pressed the button, and tells
//! them what to do instead. An app that somebody signed in to with OAuth got no such
//! message for fifteen methods, but "OAuth credentials are not supported for this
//! endpoint": as if another way to sign in would help, which is what the comment on
//! `not_here` sets out to avoid for app passwords.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, HANDLE, Server, request};
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const JSON: &str = "Content-Type: application/json\r\n";
const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";

/// A server whose AppView is a stand-in, and where to hear what that is sent.
fn start(name: &str) -> (Server, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (told, heard) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            let (mut got, mut piece) = (Vec::new(), [0u8; 4096]);
            while let Ok(n) = stream.read(&mut piece) {
                got.extend_from_slice(&piece[..n]);
                if n == 0 || got.ends_with(b"}") {
                    break;
                }
            }
            told.send(String::from_utf8_lossy(&got).into_owned())
                .unwrap();
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\
                  Connection: close\r\n\r\n{}",
            );
        }
    });
    let server = oauth_support::start_with(name, Limits::default(), &[(APPVIEW, url)]);
    (server, heard)
}

#[test]
fn no_email_address_and_no_birth_date_goes_to_the_appview() {
    let (server, heard) = start("review40-temp");
    let reply = request(
        &server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        JSON,
        &json!({"identifier": HANDLE, "password": server.app_password}).to_string(),
    );
    let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    let headers = format!("Authorization: Bearer {token}\r\n{JSON}");
    let asked = "/xrpc/com.atproto.temp.checkHandleAvailability?handle=new.test\
                 &email=me@example.com&birthDate=1990-05-17T00:00:00.000Z";
    request(&server, "GET", asked, &headers, "");
    let number = json!({"phoneNumber": "+441632960000"}).to_string();
    let verify = "/xrpc/com.atproto.temp.requestPhoneVerification";
    request(&server, "POST", verify, &headers, &number);
    let sent: Vec<String> = heard.try_iter().collect();
    for secret in ["me@example.com", "1990-05-17", "+441632960000"] {
        assert!(!sent.iter().any(|s| s.contains(secret)), "{sent:#?}");
    }
}

#[test]
fn an_oauth_app_is_told_what_to_do_instead_as_any_other_is() {
    let (server, _heard) = start("review40-oauth-words");
    let client = Client::public(7);
    let access = client
        .sign_in(&server, "atproto transition:generic identity:* account:*")
        .access;
    let mut without = Vec::new();
    for (name, words) in [
        ("identity.updateHandle", "`solarpds plc change`"),
        ("server.createAppPassword", "`solarpds app-password`"),
        ("server.listAppPasswords", "`solarpds app-password`"),
        ("server.revokeAppPassword", "`solarpds app-password`"),
        ("server.activateAccount", "`solarpds activate`"),
        ("server.deactivateAccount", "`solarpds deactivate`"),
        ("server.requestAccountDelete", "`solarpds deactivate`"),
        ("server.updateEmail", "no email address"),
        ("server.requestEmailUpdate", "no email address"),
        ("server.requestEmailConfirmation", "no email address"),
        ("server.confirmEmail", "no email address"),
        ("server.getAccountInviteCodes", "no invite codes"),
        (
            "identity.requestPlcOperationSignature",
            "`solarpds move-out`",
        ),
        ("identity.signPlcOperation", "`solarpds move-out`"),
        ("server.deleteAccount", "`solarpds deactivate`"),
        ("server.resetPassword", "`solarpds password`"),
    ] {
        let method = if name.contains(".list") {
            "GET"
        } else {
            "POST"
        };
        let name = format!("com.atproto.{name}");
        let reply = client.call(&server, &access, method, &name, JSON, "{}");
        if !reply.text().contains(words) {
            without.push(format!("{name}: {} {}", reply.status, reply.text()));
        }
    }
    assert!(without.is_empty(), "{without:#?}");
}
