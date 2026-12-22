//! What the tests of what an app is given share: opening the page, pressing
//! its buttons as a browser would, and having the server forget what it has
//! read of every app, as it does by itself after ten minutes.

// Each test file is a program of its own, and none uses all of this.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::oauth_support::{CALLBACK, Client, HANDLE, Reply, Server, form, request, unique};
use solarpds_server::Trouble;

/// What a browser sends with a form.
pub const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://pds.test\r\nSec-Fetch-Site: same-origin\r\n";

/// An app with no key of its own, with a request no other test has made: each
/// can be allowed once.
pub fn app() -> Client {
    Client {
        verifier: format!("{:-<43}", format!("v-{}", unique())),
        ..Client::public(1)
    }
}

/// Pushes a request, and returns the address the app then opens.
pub fn pushed(server: &Server, app: &Client, scope: &str, more: &[(&str, &str)]) -> String {
    let reply = app.push(server, scope, more);
    assert_eq!(reply.status, 201, "{}", reply.text());
    let request_uri = reply.json()["request_uri"].as_str().unwrap().to_owned();
    format!(
        "/oauth/authorize?{}",
        form(&[("client_id", &app.id), ("request_uri", &request_uri)])
    )
}

/// Opens an address as a browser would from another site.
pub fn open(server: &Server, address: &str) -> Reply {
    request(server, "GET", address, "Sec-Fetch-Site: cross-site\r\n", "")
}

/// Undoes what the page did to text.
pub fn plain(text: &str) -> String {
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text.to_owned(), |text, (from, to)| text.replace(from, to))
}

/// The value of a field on a page.
pub fn value(page: &str, name: &str) -> String {
    let at = page
        .find(&format!("name=\"{name}\""))
        .unwrap_or_else(|| panic!("no {name} in {page}"));
    let tag = &page[at..at + page[at..].find('>').unwrap()];
    let from = tag.find("value=\"").expect("a value") + 7;
    plain(&tag[from..from + tag[from..].find('"').unwrap()])
}

/// Fills in a page's form and presses a button. The page's own hidden fields
/// go with it.
pub fn press(server: &Server, page: &Reply, more: &[(&str, &str)]) -> Reply {
    let text = page.text();
    let hidden: Vec<(&str, String)> = text
        .split("<input type=\"hidden\" name=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .map(|name| (name, value(&text, name)))
        .collect();
    let mut fields: Vec<(&str, &str)> = hidden.iter().map(|(n, v)| (*n, v.as_str())).collect();
    assert!(fields.len() >= 3, "{text}");
    fields.extend(more);
    request(server, "POST", "/oauth/authorize", FORM, &form(&fields))
}

/// Presses Allow as the account's owner.
pub fn allow(server: &Server, page: &Reply) -> Reply {
    press(
        server,
        page,
        &[
            ("handle", HANDLE),
            ("password", &server.password),
            ("action", "allow"),
        ],
    )
}

/// The code an answer sent the app.
pub fn code(reply: &Reply) -> String {
    assert_eq!(reply.status, 303, "{}", reply.text());
    let location = reply.header("location").unwrap();
    let (_, answer) = location.split_once('?').unwrap();
    let (name, code) = answer.split('&').next().unwrap().split_once('=').unwrap();
    assert_eq!(name, "code", "{location}");
    code.to_owned()
}

/// Has the server forget what it has read of every app: it remembers 32, so
/// that many others push it out. None of these is there, which it remembers
/// too. Each is asked for from another network, since one has few turns.
pub fn forget_apps(server: &Server, round: u8) {
    for n in 0..32 {
        let app = Client {
            id: format!("https://a{n}.round{round}.example.org/client.json"),
            ..Client::public(1)
        };
        server.world.fail(&app.id, Trouble::Status(404));
        let fields = form(&[
            ("client_id", &app.id),
            ("response_type", "code"),
            ("redirect_uri", CALLBACK),
            ("scope", "atproto"),
            ("code_challenge", &app.challenge()),
            ("code_challenge_method", "S256"),
        ]);
        let headers = format!("X-Forwarded-For: 198.51.{n}.{round}\r\n{FORM}");
        let refused = request(server, "POST", "/oauth/par", &headers, &fields);
        assert_eq!(refused.error(), (400, "invalid_client_metadata".into()));
    }
}
