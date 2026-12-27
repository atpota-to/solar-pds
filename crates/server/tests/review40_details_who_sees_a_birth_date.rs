//! Review of who is shown a birth date: nobody. Every method that is answered
//! here is asked, by everybody who can be signed in and by nobody, for a service
//! and for none, with what would make each of them give something. The date is in
//! no answer, and goes to no service. Whether somebody is 18 is told only to an
//! app that may read the preferences.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Reply, Server, request};
use serde_json::{Value, json};
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// A day that is written nowhere else.
const BORN: &str = "1977-07-07";
const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
const OTHER: &str = "did:web:service.example.com#any";
const JSON: &str = "Content-Type: application/json\r\n";

/// A server with two services, both a stand-in that keeps what it was sent, and
/// an account with a birth date, in preferences as another server gave them.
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
                if n == 0 || got.ends_with(b"\r\n\r\n") || got.ends_with(b"}") {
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
    let services = [(APPVIEW, url.clone()), (OTHER, url)];
    let server = oauth_support::start_with(name, Limits::default(), &services);
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let list = json!([
        {"$type": "app.bsky.actor.defs#declaredAgePref", "isOverAge13": false},
        {"$type": "app.bsky.actor.defs#personalDetailsPref",
         "birthDate": format!("{BORN}T00:00:00.000Z"), "more": BORN},
        {"$type": "com.example.kept", "birthDate": BORN},
    ]);
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(list.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    store.bring_preferences(&account, &bytes).unwrap();
    (server, heard)
}

/// Somebody who asks: a method, what is asked for, and more headers.
type Asker<'s> = Box<dyn Fn(&str, &str, &str, &str) -> Reply + 's>;

/// An app password's session.
fn by_password(server: &Server) -> Asker<'_> {
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        JSON,
        &json!({"identifier": HANDLE, "password": server.app_password}).to_string(),
    );
    let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    Box::new(move |method, target, headers, body| {
        let headers = format!("Authorization: Bearer {token}\r\n{headers}");
        request(server, method, &format!("/xrpc/{target}"), &headers, body)
    })
}

/// An app that was approved for `scope`.
fn by_oauth<'s>(server: &'s Server, seed: u8, scope: &str) -> Asker<'s> {
    let client = Client::public(seed);
    let access = client.sign_in(server, scope).access;
    Box::new(move |method, target, headers, body| {
        client.call(server, &access, method, target, headers, body)
    })
}

/// The age in what an app was given, if it was given one.
fn age(reply: &Reply) -> Option<bool> {
    let all = reply.json()["preferences"].as_array().cloned();
    let ages: Vec<Value> = all
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p["$type"] == "app.bsky.actor.defs#declaredAgePref")
        .collect();
    assert!(ages.len() <= 1, "{ages:?}");
    ages.first().map(|p| p["isOverAge18"] == true)
}

#[test]
fn no_answer_and_no_service_is_given_the_date() {
    let (server, heard) = start("review40-nobody");
    let nobody: Asker<'_> = Box::new(|method, target, headers, body| {
        request(&server, method, &format!("/xrpc/{target}"), headers, body)
    });
    let everything = "atproto transition:generic transition:email transition:chat.bsky \
                      repo:* blob:*/* account:email account:status identity:*";
    let askers = [
        ("nobody", nobody),
        ("an app password", by_password(&server)),
        ("OAuth", by_oauth(&server, 3, everything)),
        ("OAuth for little", by_oauth(&server, 4, "atproto")),
    ];
    let bodies = [
        json!({}),
        // Everything that a method might want, and a date of its own.
        json!({
            "repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self",
            "record": {"$type": "app.bsky.actor.profile"}, "writes": [],
            "preferences": [{"$type": "app.bsky.actor.defs#personalDetailsPref"}],
        }),
    ];
    let query = format!(
        "did={DID}&repo={DID}&actor={DID}&handle={HANDLE}&uri=at://{DID}&\
         collection=app.bsky.actor.defs&rkey=self&aud=did:web:service.example.com&limit=5"
    );
    let mut asked = 0;
    for (who, ask) in &askers {
        for name in [
            "app.bsky.actor.getPreferences",
            "app.bsky.actor.putPreferences",
            "app.bsky.actor.getProfile",
            "com.atproto.admin.getAccountInfo",
            "com.atproto.identity.getRecommendedDidCredentials",
            "com.atproto.identity.resolveHandle",
            "com.atproto.repo.applyWrites",
            "com.atproto.repo.describeRepo",
            "com.atproto.repo.getRecord",
            "com.atproto.repo.listMissingBlobs",
            "com.atproto.repo.listRecords",
            "com.atproto.server.checkAccountStatus",
            "com.atproto.server.describeServer",
            "com.atproto.server.getServiceAuth",
            "com.atproto.server.getSession",
            "com.atproto.space.listSpaces",
            "com.atproto.sync.getBlocks",
            "com.atproto.sync.getCheckout",
            "com.atproto.sync.getLatestCommit",
            "com.atproto.sync.getRecord",
            "com.atproto.sync.getRepo",
            "com.atproto.sync.getRepoStatus",
            "com.atproto.sync.listBlobs",
            "com.atproto.sync.listRepos",
        ] {
            for service in [None, Some(APPVIEW), Some(OTHER)] {
                let proxy = service.map_or(String::new(), |s| format!("atproto-proxy: {s}\r\n"));
                let mut replies = vec![ask("GET", &format!("{name}?{query}"), &proxy, "")];
                for body in &bodies {
                    let headers = format!("{proxy}{JSON}");
                    replies.push(ask("POST", name, &headers, &body.to_string()));
                }
                for reply in replies {
                    asked += 1;
                    let all = String::from_utf8_lossy(&reply.body);
                    assert!(!all.contains(BORN), "{name} for {who}: {all}");
                    assert!(!all.contains("1977"), "{name} for {who}: {all}");
                }
            }
        }
    }
    assert_eq!(asked, 4 * 24 * 3 * 3);
    let sent: Vec<String> = heard.try_iter().collect();
    assert!(!sent.is_empty());
    assert!(!sent.iter().any(|s| s.contains("1977")), "{sent:?}");
}

#[test]
fn an_age_is_told_only_to_an_app_that_may_read_the_preferences() {
    let (server, heard) = start("review40-may-read");
    let get = "app.bsky.actor.getPreferences";
    let put = "app.bsky.actor.putPreferences";
    let may =
        |method: &str| format!("atproto rpc:{method}?aud=did:web:api.bsky.app%23bsky_appview");
    let cases = [
        ("atproto".to_owned(), false, false),
        ("atproto repo:* account:email".to_owned(), false, false),
        ("atproto transition:generic".to_owned(), true, true),
        (may(get), true, false),
        (may(put), false, true),
        (
            format!("atproto rpc:{get}?aud=did:web:service.example.com%23any"),
            false,
            false,
        ),
        (may("app.bsky.actor.getProfile"), false, false),
    ];
    for (n, (scope, reads, saves)) in cases.iter().enumerate() {
        let ask = by_oauth(&server, u8::try_from(n).unwrap() + 20, scope);
        // One of the sixteen that no service token is made for, and answered to all.
        let reply = ask("GET", "com.atproto.server.getSession", "", "");
        assert_eq!(reply.status, 200, "{}", reply.text());
        for service in ["", APPVIEW, OTHER] {
            let proxy = match service {
                "" => String::new(),
                service => format!("atproto-proxy: {service}\r\n"),
            };
            let reply = ask("GET", get, &proxy, "");
            let what = format!("{scope} for {service:?}: {} {}", reply.status, reply.text());
            let headers = format!("{proxy}{JSON}");
            let saved = ask("POST", put, &headers, "{\"preferences\":[]}");
            if service == OTHER {
                // Of another service an app has what that service keeps, if it may ask it,
                // and never what is kept here.
                assert_eq!(age(&reply), None, "{what}");
                assert!(!reply.text().contains("isOverAge"), "{what}");
                continue;
            }
            assert_eq!(reply.status == 200, *reads, "{what}");
            assert_eq!(age(&reply), reads.then_some(true), "{what}");
            assert!(*reads || !reply.text().contains("isOverAge"), "{what}");
            let what = format!("{scope} for {service:?}: {} {}", saved.status, saved.text());
            assert_eq!(saved.status == 200, *saves, "{what}");
        }
    }
    let reply = request(&server, "GET", &format!("/xrpc/{get}"), "", "");
    assert_eq!(reply.status, 401);
    assert!(
        heard
            .try_iter()
            .all(|sent| !sent.contains("isOverAge") && !sent.contains("1977"))
    );
}
