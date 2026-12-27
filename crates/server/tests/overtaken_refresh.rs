//! A refresh that is held up on its way while later ones go past it, against
//! a real server and over real connections. The app is a program that starts to
//! send a request and has the last of it get through only when others have been
//! answered. That is what a bad line does, or a server with more to do than it
//! can, and it needs no thief.
//!
//! Until this was written, a token that two others had overtaken was taken for
//! stolen: the session ended, and the app threw it away at its next refresh.
//! Now such a request is told to come later and is given nothing.
//!
//! The same is asked of the sessions of app passwords, over a restart, and of
//! two devices at once. That the session does end if such a token comes when the
//! minute is over is in `desk_tests.rs`, where a minute can be made to go by.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::*;
use serde_json::json;
use std::io::Write;
use std::net::TcpStream;

const SCOPE: &str = "atproto";
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\n";

/// A request of which all but the last byte has been sent.
struct HeldUp(TcpStream, u8);

impl HeldUp {
    fn send(server: &Server, text: &str) -> HeldUp {
        let (last, most) = text.as_bytes().split_last().unwrap();
        let mut stream = connect(server);
        stream.write_all(most).unwrap();
        HeldUp(stream, *last)
    }

    /// The last byte gets through, and this is what is answered.
    fn arrives(mut self) -> Reply {
        self.0.write_all(&[self.1]).unwrap();
        read_reply(&mut self.0, false)
    }
}

/// Begins to refresh, by an app that has no key of its own.
fn begin(server: &Server, app: &Client, token: &str) -> HeldUp {
    let proof = app.proof("POST", &format!("{ORIGIN}/oauth/token"), None, json!({}));
    let body = form(&[
        ("client_id", &app.id),
        ("grant_type", "refresh_token"),
        ("refresh_token", token),
    ]);
    let length = body.len();
    let text = format!(
        "POST /oauth/token HTTP/1.1\r\nHost: {HOST}\r\nDPoP: {proof}\r\n{FORM}Content-Length: {length}\r\n\r\n{body}"
    );
    HeldUp::send(server, &text)
}

/// The access token is taken, and the refresh token gets others.
fn goes_on(server: &Server, app: &Client, tokens: &Tokens) {
    let me = "com.atproto.server.getSession";
    let reply = app.call(server, &tokens.access, "GET", me, "", "");
    assert_eq!(reply.status, 200, "{}", reply.text());
    app.refresh(server, &tokens.refresh).tokens();
}

/// Told this, an app keeps its session. What it needs came with the others'
/// answers.
fn told_to_come_later(reply: &Reply) {
    assert_eq!(reply.error(), (503, "temporarily_unavailable".into()));
    assert!(!reply.text().contains("_token\""), "{}", reply.text());
}

#[test]
fn a_refresh_that_others_overtook_on_its_way_signs_nobody_out() {
    for others in [1, 2, 3, 8] {
        let server = start("overtaken");
        let app = Client::public(1);
        let first = app.sign_in(&server, SCOPE);
        let held_up = begin(&server, &app, &first.refresh);
        let mut tokens = first;
        for _ in 0..others {
            tokens = app.refresh(&server, &tokens.refresh).tokens();
        }
        let reply = held_up.arrives();
        if others == 1 {
            // This only crossed the one before it, and gets the same.
            assert_eq!(reply.tokens().refresh, tokens.refresh);
        } else {
            told_to_come_later(&reply);
        }
        goes_on(&server, &app, &tokens);
    }
}

/// The control: no line is so bad that nine went past, so this is taken for
/// stolen at once.
#[test]
fn a_token_that_nine_others_came_after_ends_the_session() {
    let server = start("overtaken-by-nine");
    let app = Client::public(1);
    let first = app.sign_in(&server, SCOPE);
    let mut tokens = first.clone();
    for _ in 0..9 {
        tokens = app.refresh(&server, &tokens.refresh).tokens();
    }
    for token in [&first, &tokens] {
        let reply = app.refresh(&server, &token.refresh);
        assert_eq!(reply.error(), (400, "invalid_grant".into()));
    }
}

/// A request from before a restart has a nonce that is no good any more, so the
/// app makes it anew, with the same token. Others may have refreshed before the
/// restart, of which the server remembers nothing, or after it.
#[test]
fn a_refresh_that_a_restart_held_up_signs_nobody_out() {
    for before in [0, 1, 2] {
        let mut server = start("overtaken-restart");
        let app = Client::public(1);
        let slow = Client::public(1);
        let first = app.sign_in(&server, SCOPE);
        *slow.nonce.borrow_mut() = app.nonce.borrow().clone();
        let mut tokens = first.clone();
        for n in 0..2 {
            if n == before {
                server.restart();
            }
            tokens = app.refresh(&server, &tokens.refresh).tokens();
        }
        if before == 2 {
            server.restart();
        }
        told_to_come_later(&slow.refresh(&server, &first.refresh));
        goes_on(&server, &app, &tokens);
    }
}

/// Two devices have a session each, and what comes late from one is no business
/// of the other's.
#[test]
fn two_devices_that_refresh_at_once_do_not_sign_each_other_out() {
    let server = start("overtaken-devices");
    std::thread::scope(|scope| {
        for device in [1, 2] {
            let server = &server;
            scope.spawn(move || {
                let app = Client::public(device);
                let mut tokens = app.sign_in(server, SCOPE);
                for _ in 0..5 {
                    let held_up = begin(server, &app, &tokens.refresh);
                    for _ in 0..2 {
                        tokens = app.refresh(server, &tokens.refresh).tokens();
                    }
                    told_to_come_later(&held_up.arrives());
                }
                goes_on(server, &app, &tokens);
            });
        }
    });
}

/// The sessions of app passwords have it from the reference that a token once
/// used is good for two hours more, and is given what it was given before.
#[test]
fn a_session_of_an_app_password_goes_on_whatever_overtakes_what() {
    let server = start("overtaken-password");
    let json_type = "Content-Type: application/json\r\n";
    let body = json!({"identifier": DID, "password": server.app_password}).to_string();
    let target = "/xrpc/com.atproto.server.createSession";
    let signed_in = request(&server, "POST", target, json_type, &body);
    let refresh_of = |reply: &Reply| {
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()["refreshJwt"].as_str().unwrap().to_owned()
    };
    let bearer = |token: &str| format!("Authorization: Bearer {token}\r\n");
    let refresh = |token: &str| {
        let target = "/xrpc/com.atproto.server.refreshSession";
        refresh_of(&request(&server, "POST", target, &bearer(token), ""))
    };
    let first = refresh_of(&signed_in);
    let held_up = HeldUp::send(
        &server,
        &format!(
            "POST /xrpc/com.atproto.server.refreshSession HTTP/1.1\r\nHost: {HOST}\r\n{}Content-Length: 0\r\n\r\n",
            bearer(&first)
        ),
    );
    let mut last = first;
    for _ in 0..5 {
        last = refresh(&last);
    }
    // What it is given has been used too, and leads on to the newest.
    let mut late = refresh_of(&held_up.arrives());
    for _ in 0..4 {
        late = refresh(&late);
    }
    let id = |token: &str| claims(token)["jti"].clone();
    assert_eq!(id(&late), id(&last));
    refresh(&last);
}
