//! Review of 2af7278.
//!
//! Rules that hold, and that no test held: each of these passes, and each
//! fails with a change to the source that every other test lets by. The
//! change is named above the test. With all ten changes made at once,
//! `cargo test --workspace` had nothing to say but for this file.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod oauth_support;

use oauth_support::*;
use serde_json::json;
use solarpds_server::Trouble;
use solarpds_store::OauthSession;
use std::time::Duration;

const MINUTE: i64 = 60 * 1_000_000;
const DAY: u64 = 24 * 3600 * 1_000_000;

const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\n";

fn field(page: &str, name: &str) -> String {
    let at = page.find(&format!("name=\"{name}\"")).unwrap();
    let from = at + page[at..].find("value=\"").unwrap() + 7;
    let to = from + page[from..].find('"').unwrap();
    page[from..to].replace("&amp;", "&")
}

/// The code an app gets by way of the page, on which the owner presses
/// Allow.
fn code_from_the_page(server: &Server, app: &Client) -> String {
    app.publish(&server.world, "atproto");
    code_for_what_is_published(server, app)
}

fn code_for_what_is_published(server: &Server, app: &Client) -> String {
    let pushed = app.push(server, "atproto", &[]);
    let reply = request(
        server,
        "POST",
        "/oauth/authorize",
        FORM,
        &allow(server, &pushed),
    );
    code(&reply)
}

/// The code in the address a browser is sent back to.
fn code(reply: &Reply) -> String {
    assert_eq!(reply.status, 303, "{}", reply.text());
    let to = reply.header("location").unwrap();
    let code = to.split_once("code=").unwrap().1;
    code.split('&').next().unwrap().to_owned()
}

/// What the page's form sends when Allow is pressed, for what was pushed.
fn allow(server: &Server, pushed: &Reply) -> String {
    let uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", CLIENT), ("request_uri", &uri)]);
    let page = format!("/oauth/authorize?{query}");
    let page = request(server, "GET", &page, "", "").text();
    form(&[
        ("client_id", &field(&page, "client_id")),
        ("request_uri", &field(&page, "request_uri")),
        ("shown", &field(&page, "shown")),
        ("handle", HANDLE),
        ("password", &server.password),
        ("action", "allow"),
    ])
}

/// The one session there is.
fn session(server: &Server) -> OauthSession {
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    let id: [u8; 16] = conn
        .query_row("SELECT id FROM oauth_session", [], |row| row.get(0))
        .unwrap();
    server.store().oauth_session(&id).unwrap().unwrap()
}

fn me(server: &Server, app: &Client, access: &str) -> u16 {
    let nsid = "com.atproto.server.getSession";
    app.call(server, access, "GET", nsid, "", "").status
}

/// `docs/oauth.md`, "the clock": a board that starts with its clock behind
/// "does not take an old token for a new one". The gate asks the clock
/// alone, so it is `oauth_auth` in `respond/auth.rs` that sees this, by
/// `proved.expires.saturating_mul(1_000_000) <= now`. Without that half of
/// its condition every other test passes.
#[test]
fn an_old_token_is_refused_by_a_board_whose_clock_is_behind_what_it_has_written() {
    let server = start("review21-truth-behind");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, "atproto transition:generic");
    let input = json!({
        "repo": DID, "collection": "app.bsky.feed.post", "validate": false,
        "record": {
            "$type": "app.bsky.feed.post", "text": "hello",
            "createdAt": "2026-12-22T00:00:00Z",
        },
    });
    let nsid = "com.atproto.repo.createRecord";
    let posted = app.procedure(&server, &tokens.access, nsid, &input);
    assert_eq!(posted.status, 200, "{}", posted.text());

    // What a board has that wakes thinking it is some minutes ago: the last
    // thing it wrote is later than its clock.
    let written_later = |by: i64| {
        let conn = rusqlite::Connection::open(&server.path).unwrap();
        let sql = "UPDATE event SET time = time + ?1";
        assert!(conn.execute(sql, [by]).unwrap() > 0);
    };
    written_later(24 * MINUTE);
    assert_eq!(
        me(&server, &app, &tokens.access),
        200,
        "it has a minute left"
    );
    written_later(2 * MINUTE);
    assert_eq!(me(&server, &app, &tokens.access), 401, "26 minutes old");
    // The session is not over for that.
    let next = app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(me(&server, &app, &next.access), 200);
}

/// A code is of use only with the key that signed the request it answers.
/// The page is what writes that key down, as `dpop_jkt` in the approval in
/// `pages/asking.rs`. With `None` there every other test passes: those of
/// the token endpoint write the approval into the store themselves, and
/// those of the page bring each code with the key it belongs to.
#[test]
fn a_code_from_the_page_is_of_no_use_with_another_key_than_asked_for_it() {
    let server = start("review21-truth-code-key");
    let app = Client::public(1);
    let code = code_from_the_page(&server, &app);
    // Somebody who has the code and the secret that goes with it, as from
    // the app's own memory or a log, and not its key.
    let thief = Client {
        key: Client::public(2).key,
        verifier: app.verifier.clone(),
        ..Client::public(1)
    };
    let reply = thief.exchange(&server, &code);
    assert_eq!(reply.status, 400, "{}", reply.text());
    assert!(reply.text().contains("by another key than the request's"));

    // The control: with its key, the app is let in.
    let app = Client::public(1);
    let code = code_from_the_page(&server, &app);
    app.exchange(&server, &code).tokens();
}

/// A request may be pushed with no proof, and name its key in `dpop_jkt`.
/// `push` in `oauth/desk.rs` keeps it by `(None, named) => named.clone()`.
/// With `(None, _) => None` there every other test passes.
#[test]
fn a_key_that_was_only_named_is_the_only_one_that_can_bring_the_code() {
    let app = Client::public(1);
    let brought_by = |app_with: Client| {
        let server = start(&format!(
            "review21-truth-named-{}",
            thumbprint(&app_with.key)
        ));
        app.publish(&server.world, "atproto");
        let fields = form(&[
            ("client_id", CLIENT),
            ("response_type", "code"),
            ("redirect_uri", CALLBACK),
            ("scope", "atproto"),
            ("code_challenge", &app.challenge()),
            ("code_challenge_method", "S256"),
            ("dpop_jkt", &thumbprint(&app.key)),
        ]);
        let pushed = request(&server, "POST", "/oauth/par", FORM, &fields);
        let fields = allow(&server, &pushed);
        let code = code(&request(&server, "POST", "/oauth/authorize", FORM, &fields));
        let reply = app_with.exchange(&server, &code);
        (reply.status, reply.text())
    };
    // Both have the code and the secret that goes with it.
    let with = |seed: u8| Client {
        key: Client::public(seed).key,
        verifier: app.verifier.clone(),
        ..Client::public(1)
    };
    let (status, says) = brought_by(with(2));
    assert_eq!(status, 400, "{says}");
    assert!(says.contains("by another key than the request's"), "{says}");
    // The control: the one that was named can.
    let (status, says) = brought_by(with(1));
    assert_eq!(status, 200, "{says}");
}

/// The page takes a form and nothing else, by the `filter` on its kind in
/// `form` in `oauth/pages.rs`. Without it every other test passes.
#[test]
fn the_page_takes_a_form_and_nothing_that_says_it_is_something_else() {
    let server = start("review21-truth-form");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let fields = allow(&server, &app.push(&server, "atproto", &[]));
    for kind in ["application/json", "text/plain"] {
        let headers = format!("Content-Type: {kind}\r\n");
        let reply = request(&server, "POST", "/oauth/authorize", &headers, &fields);
        assert_eq!(reply.status, 400, "{kind}: {}", reply.text());
    }
    code(&request(&server, "POST", "/oauth/authorize", FORM, &fields));
}

/// An app with no key of its own is signed in for fourteen days, and one
/// with a key for two years. The page is what writes that down, by
/// `session_end(now, key.is_some())` in `pages/asking.rs`. With `true` there
/// every app in a browser stays for two years, and every other test passes.
#[test]
fn an_app_let_in_from_the_page_is_signed_in_for_as_long_as_its_kind_is() {
    for (app, days) in [(Client::public(1), 14), (Client::keyed(1), 730)] {
        let server = start(&format!("review21-truth-lasts-{days}"));
        let code = code_from_the_page(&server, &app);
        app.exchange(&server, &code).tokens();
        let session = session(&server);
        assert_eq!((session.expires - session.created) / DAY, days);
    }
}

/// An app whose document does not say that it refreshes is given no refresh
/// token. The page is what writes that down, by
/// `refreshes: asking.request.may_refresh` in `pages/asking.rs`. With `true`
/// there every other test passes: the one of this rule puts the 0 into the
/// store itself.
#[test]
fn an_app_that_does_not_say_it_refreshes_is_given_no_refresh_token() {
    for (grants, refreshes) in [
        (json!(["authorization_code"]), false),
        (json!(["authorization_code", "refresh_token"]), true),
    ] {
        let server = start(&format!("review21-truth-refreshes-{refreshes}"));
        let app = Client::public(1);
        let mut document = app.document("atproto");
        document["grant_types"] = grants;
        server.world.put(&app.id, document.to_string());
        let code = code_for_what_is_published(&server, &app);
        let reply = app.exchange(&server, &code);
        assert_eq!(reply.status, 200, "{}", reply.text());
        let given = reply.json().get("refresh_token").is_some();
        assert_eq!(given, refreshes, "{}", reply.text());
    }
}

/// A token to upload with ends with the session it was made in, by time as
/// well as by signing out. `service_auth` in `respond/auth.rs` says so with
/// `if row.expires <= now`. Without it every other test passes.
#[test]
fn a_token_to_upload_with_is_of_no_use_once_its_session_has_run_out() {
    let server = start("review21-truth-upload");
    let app = Client::public(1);
    let upload = "com.atproto.repo.uploadBlob";
    let scope = format!("atproto blob:video/* rpc:{upload}?aud=*");
    let tokens = app.sign_in(&server, &scope);
    let ask = format!(
        "com.atproto.server.getServiceAuth?aud=did:web:{HOST}&lxm={upload}&exp={}",
        now() + 1800
    );
    let made = app.call(&server, &tokens.access, "GET", &ask, "", "");
    let token = made.json()["token"].as_str().unwrap().to_owned();
    let bring = || {
        let headers = format!("Authorization: Bearer {token}\r\nContent-Type: video/mp4\r\n");
        let path = format!("/xrpc/{upload}");
        request(&server, "POST", &path, &headers, "a video").status
    };
    assert_eq!(bring(), 200);
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    conn.execute("UPDATE oauth_session SET expires = created", [])
        .unwrap();
    assert_eq!(bring(), 401);
}

/// `docs/oauth.md`, "what it costs": up to 256 KB of clients' documents are
/// kept. That is `MOST_BYTES` in `oauth/clients.rs`, and there is no other
/// limit but 32 documents, which may come to five megabytes. With a thousand
/// times as much there every other test passes.
#[test]
fn no_more_than_256_kb_of_clients_documents_are_kept() {
    let server = start("review21-truth-kept");
    let ask = |n: usize| {
        let app = Client {
            id: format!("https://large{n}.example.com/client.json"),
            ..Client::public(1)
        };
        // Nearly all of the 32 KB a document may have, and all of it kept.
        let mut document = app.document("atproto");
        let more = (0..14).map(|i| format!("{CALLBACK}/{i}/{}", "a".repeat(2000)));
        document["redirect_uris"] = std::iter::once(CALLBACK.to_owned()).chain(more).collect();
        server.world.put(&app.id, document.to_string());
        server.world.asked();
        let reply = app.push(&server, "atproto", &[]);
        assert_eq!(reply.status, 201, "{}", reply.text());
        server.world.asked().len()
    };
    for n in 0..8 {
        assert_eq!(ask(n), 1);
    }
    assert_eq!(ask(0), 0, "eight of them are 224 KB, and are kept");
    for n in 8..16 {
        assert_eq!(ask(n), 1);
    }
    assert_eq!(ask(1), 1, "sixteen of them would be 448 KB");
}

/// An app that has put another key in the place of the one a request was
/// signed with, under the same name, has changed since it asked, and the page
/// says so: `asking.rs` compares the key itself by `there == key`. With the
/// names alone compared there every other test passes, and the session would
/// be tied to a key the app has taken away.
#[test]
fn a_key_put_in_the_place_of_another_under_its_name_is_another_key() {
    for (changed, status) in [(false, 200), (true, 400)] {
        let server = start(&format!("review21-truth-same-name-{changed}"));
        let app = Client::keyed(1);
        app.publish(&server.world, "atproto");
        let pushed = app.push(&server, "atproto", &[]);
        let uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
        if changed {
            Client::keyed(2).publish(&server.world, "atproto");
        }
        // Thirty-two others push the document out, so it is read again. Each
        // is asked for from another network, since one has few turns.
        for n in 0..32 {
            let fields = form(&[
                (
                    "client_id",
                    &format!("https://a{n}.example.org/client.json"),
                ),
                ("response_type", "code"),
                ("redirect_uri", CALLBACK),
                ("scope", "atproto"),
                ("code_challenge", &app.challenge()),
                ("code_challenge_method", "S256"),
            ]);
            let from = format!("X-Forwarded-For: 198.51.{n}.7\r\n{FORM}");
            let other = format!("https://a{n}.example.org/client.json");
            server.world.fail(&other, Trouble::Status(404));
            let reply = request(&server, "POST", "/oauth/par", &from, &fields);
            assert_eq!(reply.status, 400, "{}", reply.text());
        }
        let query = form(&[("client_id", CLIENT), ("request_uri", &uri)]);
        let page = format!("/oauth/authorize?{query}");
        let page = request(&server, "GET", &page, "", "");
        assert_eq!(page.status, status, "{}", page.text());
        assert_eq!(page.text().contains("The app has changed"), changed);
    }
}

/// `docs/oauth.md`, "how a session works": a refresh token that comes after
/// its successor has been used ends the session. The use of an access token
/// counts, and `oauth_auth` in `respond/auth.rs` notes it with
/// `app.oauth.seen`. Without that line every other test passes: the one of
/// this rule notes the use itself. It takes a minute, since for that long an
/// old token is taken whatever was used.
#[test]
fn a_refresh_token_from_before_ends_the_session_once_the_next_access_token_is_used() {
    let one = |name: &str, uses: bool| {
        let server = start(name);
        let app = Client::public(1);
        let first = app.sign_in(&server, "atproto");
        let second = app.refresh(&server, &first.refresh).tokens();
        if uses {
            assert_eq!(me(&server, &app, &second.access), 200);
        }
        std::thread::sleep(Duration::from_secs(62));
        app.refresh(&server, &first.refresh).error()
    };
    std::thread::scope(|scope| {
        let unused = scope.spawn(|| one("review21-truth-unused", false));
        let used = one("review21-truth-used", true);
        assert_eq!(used, (400, "invalid_grant".into()));
        // The control: an answer that never came may be asked for again.
        assert_eq!(unused.join().unwrap(), (200, String::new()));
    });
}
