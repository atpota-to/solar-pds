//! Apps, as this server learns of them: the document at an app's id and the
//! keys it has elsewhere, what an app is told when they are no good, and
//! how much a stranger can have asked of other servers.
//!
//! What depends on minutes going by is tried beside the code that counts
//! them, in `src/oauth/outside_tests.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    CALLBACK, CLIENT, Client, DID, Reply, Server, form, jwk, request, start, unique,
};
use serde_json::{Value, json};
use solarpds_server::Trouble;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Asks to begin a sign-in as the app called `id`, with these header lines
/// besides.
fn ask_with(server: &Server, id: &str, headers: &str, more: &[(&str, &str)]) -> Reply {
    let challenge = "c".repeat(43);
    let mut fields = vec![
        ("client_id", id),
        ("response_type", "code"),
        ("redirect_uri", CALLBACK),
        ("scope", "atproto"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ];
    fields.extend_from_slice(more);
    let headers = format!("{headers}Content-Type: application/x-www-form-urlencoded\r\n");
    request(server, "POST", "/oauth/par", &headers, &form(&fields))
}

/// The same from an address, as the proxy in front of a server tells it.
fn ask_from(server: &Server, id: &str, from: &str) -> Reply {
    ask_with(server, id, &format!("X-Forwarded-For: {from}\r\n"), &[])
}

/// The same from a network nobody else has asked from.
fn ask(server: &Server, id: &str) -> Reply {
    ask_from(server, id, &elsewhere())
}

/// An address in a network of its own.
fn elsewhere() -> String {
    static NETWORK: AtomicU32 = AtomicU32::new(0);
    let network = NETWORK.fetch_add(1, Ordering::SeqCst);
    format!("198.18.{network}.1")
}

/// The id of an app nobody has asked about yet, since what is wrong with one
/// is remembered for a minute.
fn fresh() -> String {
    format!("https://app.example.com/{}.json", unique())
}

/// The document of the app called `id`.
fn document(id: &str) -> Value {
    let mut document = Client::public(1).document("atproto");
    document["client_id"] = json!(id);
    document
}

/// Checks that an app was refused, and what it was told.
fn refused(reply: &Reply, why: &str) {
    let told = json!({"error": "invalid_client_metadata", "error_description": why});
    assert_eq!(reply.json(), told);
    assert_eq!(reply.status, 400);
}

#[test]
fn an_apps_document_is_read_once_for_everyone() {
    let server = start("clients-once");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    for _ in 0..3 {
        let reply = ask(&server, CLIENT);
        assert_eq!(reply.status, 201, "{}", reply.text());
    }
    assert_eq!(server.world.asked(), [CLIENT]);
    // And for all that follows, a sign-in and a refresh.
    let tokens = app.sign_in(&server, "atproto");
    app.refresh(&server, &tokens.refresh).tokens();
    assert_eq!(server.world.asked(), [""; 0]);
}

#[test]
fn a_document_that_is_no_good_is_refused_and_not_read_again_at_once() {
    let server = start("clients-bad");
    let not_json = "the client's metadata document is not JSON this server can read: it \
                    takes no fractions, and no name twice";
    let id = fresh();
    let twice = document(&id).to_string().replacen(
        '{',
        r#"{"redirect_uris":["https://evil.example.org/callback"],"#,
        1,
    );
    let deep = format!("{}{}", "[".repeat(16_000), "]".repeat(16_000));
    for body in ["", "<html></html>", "{", r#"{"a":1.5}"#, &twice, &deep] {
        let id = fresh();
        server.world.put(&id, body);
        refused(&ask(&server, &id), not_json);
        assert_eq!(server.world.asked(), [&*id]);
        // Put right, and still refused, with nothing asked.
        server.world.put(&id, document(&id).to_string());
        refused(&ask(&server, &id), not_json);
        assert_eq!(server.world.asked(), [""; 0]);
    }
    for body in ["[]", "null", "\"text\"", "7"] {
        let id = fresh();
        server.world.put(&id, body);
        let reply = ask(&server, &id);
        assert_eq!(reply.error(), (400, "invalid_client_metadata".into()));
        assert_eq!(server.world.asked(), [&*id]);
    }
    let could_not = "the client's metadata document could not be read";
    let redirected =
        format!("{could_not}: its server answered 302, and redirects are not followed");
    let missing = format!("{could_not}: its server answered 404");
    let large = format!("{could_not}: it is too large");
    for (why, told) in [
        (Trouble::Status(302), &*redirected),
        (Trouble::Status(404), &missing),
        (Trouble::Unfit("it is too large"), &large),
        // What is behind a name is for the owner's log.
        (
            Trouble::Unreachable("192.168.1.7:443: connection refused".into()),
            "the client's metadata document could not be reached: this server asks over TLS 1.3 \
         only, on port 443, at public addresses, and does not wait long",
        ),
    ] {
        let id = fresh();
        server.world.fail(&id, why);
        refused(&ask(&server, &id), told);
        refused(&ask(&server, &id), told);
        assert_eq!(server.world.asked(), [&*id]);
    }
}

#[test]
fn a_document_speaks_for_the_id_it_was_found_at_and_no_other() {
    let server = start("clients-other-id");
    let id = fresh();
    server.world.put(&id, document(CLIENT).to_string());
    let reply = ask(&server, &id);
    assert_eq!(reply.error(), (400, "invalid_client_metadata".into()));
    assert_eq!(server.world.asked(), [&*id]);

    // Ways to write an id that lead to the same place. Those that could be
    // another way to say the same are refused, with nobody asked.
    for id in [
        "https://APP.example.com/client.json",
        "HTTPS://app.example.com/client.json",
        "https://app.example.com./client.json",
        "https://app.example.com:443/client.json",
        "https://them@app.example.com/client.json",
        "https://app.example.com/client.json#x",
        "https://app.example.com/../client.json",
        "https://app.example.com/x/%2e%2e/client.json",
        " https://app.example.com/client.json",
        "https://127.0.0.1/client.json",
        "https://[::1]/client.json",
        "https://nas.local/client.json",
        "http://app.example.com/client.json",
    ] {
        let reply = ask(&server, id);
        assert_eq!(reply.status, 400, "{id}: {}", reply.text());
        assert_eq!(server.world.asked(), [""; 0], "{id}");
    }
    // The rest are other apps, which that server would have to answer for.
    // It gives the same document to all, and that is not theirs.
    let app = document(CLIENT).to_string();
    for id in [
        "https://app.example.com/client%2Ejson",
        "https://app.example.com/CLIENT.json",
        "https://app.example.com/client.json?",
        "https://app.example.com/client.json?x=1",
        "https://app.example.com//client.json",
    ] {
        server.world.put(id, app.clone());
        let reply = ask(&server, id);
        assert_eq!(reply.status, 400, "{id}: {}", reply.text());
    }
    // None of it is held against the app itself.
    server.world.asked();
    server.world.put(CLIENT, app);
    assert_eq!(ask(&server, CLIENT).status, 201);
    assert_eq!(server.world.asked(), [CLIENT]);
}

#[test]
fn an_app_under_development_is_never_looked_up() {
    let server = start("clients-loopback");
    let own = "http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%2Fcallback";
    for (id, redirect) in [
        ("http://localhost", "http://127.0.0.1:8080/"),
        ("http://localhost/", "http://[::1]:8080/"),
        (own, "http://127.0.0.1:9/callback"),
    ] {
        let headers = format!("X-Forwarded-For: {}\r\n", elsewhere());
        let body = form(&[
            ("client_id", id),
            ("response_type", "code"),
            ("redirect_uri", redirect),
            ("scope", "atproto"),
            ("code_challenge", &"c".repeat(43)),
            ("code_challenge_method", "S256"),
        ]);
        let headers = format!("{headers}Content-Type: application/x-www-form-urlencoded\r\n");
        let reply = request(&server, "POST", "/oauth/par", &headers, &body);
        assert_eq!(reply.status, 201, "{id}: {}", reply.text());
    }
    for id in [
        "http://localhost:8080",
        "http://localhost/client.json",
        "http://localhost.example.com/client.json",
        "http://127.0.0.1/client.json",
        "https://localhost/client.json",
        "http://localhost?jwks_uri=https%3A%2F%2Fapp.example.com%2Fkeys",
    ] {
        assert_eq!(ask(&server, id).status, 400, "{id}");
    }
    assert_eq!(server.world.asked(), [""; 0]);
    // Nor does it take any of what a network may have asked.
    for _ in 0..40 {
        let reply = ask_with(
            &server,
            "http://localhost",
            "X-Forwarded-For: 192.0.2.1\r\n",
            &[],
        );
        assert_ne!(reply.status, 429);
    }
}

/// Where the keys of an app are, when they are not in its document.
const KEYS: &str = "https://keys.example.org/jwks.json";

/// The document of an app whose keys are at `keys`.
fn with_keys_at(app: &Client, keys: &str) -> String {
    let mut document = app.document("atproto");
    document.as_object_mut().unwrap().remove("jwks");
    document["jwks_uri"] = json!(keys);
    document.to_string()
}

/// The key set of an app, as it would be at that address.
fn key_set(app: &Client) -> Value {
    let (id, key) = app.signs.as_ref().unwrap();
    let mut key = jwk(key);
    key["kid"] = json!(id);
    json!({"keys": [key]})
}

#[test]
fn an_apps_keys_can_be_in_its_document_or_elsewhere() {
    let server = start("clients-keys");
    let world = &server.world;
    let app = Client::keyed(1);
    app.publish(world, "atproto");
    let reply = app.push(&server, "atproto", &[]);
    assert_eq!(reply.status, 201, "{}", reply.text());
    assert_eq!(world.asked(), [CLIENT]);

    let app = Client {
        id: fresh(),
        ..Client::keyed(2)
    };
    world.put(&app.id, with_keys_at(&app, KEYS));
    world.put(KEYS, key_set(&app).to_string());
    for _ in 0..2 {
        let reply = app.push(&server, "atproto", &[]);
        assert_eq!(reply.status, 201, "{}", reply.text());
    }
    // One turn, two questions, and then none.
    assert_eq!(world.asked(), [&app.id, KEYS]);
    // An app that has a key has to use it, wherever it is.
    let reply = ask(&server, &app.id);
    assert_eq!(reply.error().0, 400, "{}", reply.text());
    let other = Client {
        id: app.id.clone(),
        ..Client::keyed(3)
    };
    let reply = other.push(&server, "atproto", &[]);
    assert!(matches!(reply.status, 400 | 401), "{}", reply.text());
}

/// An app that signs in without a key may list one, for what it says to those
/// who keep spaces. It is not asked for it, nothing it sends of one is looked
/// at, and a list with something wrong in it keeps nobody from signing in.
#[test]
fn an_app_that_signs_in_without_a_key_is_not_asked_for_one_that_it_lists() {
    let server = start("clients-keys-unasked");
    let world = &server.world;
    let set = key_set(&Client::keyed(2));
    for listed in [
        json!({"jwks": set}),
        json!({"jwks": {"keys": []}}),
        json!({"jwks": {"keys": {}}}),
        json!({"jwks": {"keys": [{"kty": "RSA"}, 7, null]}}),
        json!({"jwks": "nonsense"}),
        json!({"jwks_uri": KEYS}),
    ] {
        let app = Client {
            id: fresh(),
            ..Client::public(1)
        };
        let mut document = app.document("atproto");
        for (name, value) in listed.as_object().unwrap() {
            document[name] = value.clone();
        }
        world.put(&app.id, document.to_string());
        world.asked();
        let assertion = [
            (
                "client_assertion_type",
                "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
            ),
            ("client_assertion", "nonsense"),
        ];
        for more in [&[][..], &assertion] {
            let reply = app.push(&server, "atproto", more);
            assert_eq!(reply.status, 201, "{listed}: {}", reply.text());
        }
        let tokens = app.sign_in(&server, "atproto");
        app.refresh(&server, &tokens.refresh).tokens();
        assert_eq!(world.asked(), [&*app.id], "{listed}");
    }
}

#[test]
fn keys_that_cannot_be_had_are_told_of_as_the_document_is() {
    let server = start("clients-keys-bad");
    let world = &server.world;
    let app_with = |keys: &str| {
        let app = Client {
            id: fresh(),
            ..Client::keyed(1)
        };
        world.put(&app.id, with_keys_at(&app, keys));
        app
    };
    let could_not = "the client's keys could not be read: its server answered 301, \
                     and redirects are not followed";
    world.fail(KEYS, Trouble::Status(301));
    refused(&app_with(KEYS).push(&server, "atproto", &[]), could_not);
    world.fail(KEYS, Trouble::Unreachable("10.1.2.3: no route".into()));
    let unreachable = "the client's keys could not be reached: this server asks over TLS 1.3 \
         only, on port 443, at public addresses, and does not wait long";
    refused(&app_with(KEYS).push(&server, "atproto", &[]), unreachable);
    for (body, why) in [
        (
            "<html>",
            "the client's key set is not JSON this server can read: it takes no fractions, and no \
             name twice",
        ),
        ("{}", "the client's key set has no list of keys"),
        ("[]", "the client's key set has no list of keys"),
        (r#"{"keys":{}}"#, "the client's key set has no list of keys"),
    ] {
        world.put(KEYS, body);
        refused(&app_with(KEYS).push(&server, "atproto", &[]), why);
    }
    // A set with no key in it that can be used is a set, and none of what
    // is signed is signed by it.
    world.put(KEYS, r#"{"keys":[{"kty":"RSA"},7,null]}"#);
    let reply = app_with(KEYS).push(&server, "atproto", &[]);
    assert!(matches!(reply.status, 400 | 401), "{}", reply.text());
    // An address nothing may be asked at is seen in the document.
    world.asked();
    for keys in [
        "http://keys.example.org/jwks.json",
        "https://192.168.1.7/jwks.json",
        "https://[fd00::1]/jwks.json",
        "https://localhost/jwks.json",
        "file:///etc/passwd",
        "",
    ] {
        let app = app_with(keys);
        let reply = app.push(&server, "atproto", &[]);
        assert_eq!(reply.error(), (400, "invalid_client_metadata".into()));
        assert_eq!(world.asked(), [&*app.id], "{keys}");
    }
}

/// Uses up what may be asked for in five minutes from one address, about
/// apps that are not there, and checks that it was all there was.
fn use_up(server: &Server, headers: &str) {
    for _ in 0..30 {
        assert_eq!(ask_with(server, &fresh(), headers, &[]).status, 400);
    }
    let reply = ask_with(server, &fresh(), headers, &[]);
    assert_eq!(reply.error(), (429, "temporarily_unavailable".into()));
    assert_eq!(reply.header("retry-after"), Some("300"));
}

#[test]
fn a_network_is_held_to_its_share_and_others_are_not() {
    let server = start("clients-share");
    let world = &server.world;
    Client::public(1).publish(world, "atproto");
    let from = |ip: &str| format!("X-Forwarded-For: {ip}\r\n");
    use_up(&server, &from("192.0.2.1"));
    world.asked();
    // Its neighbours are the same network.
    let refused = |ip: &str| {
        let status = ask_from(&server, &fresh(), ip).status;
        assert_eq!(status, 429, "{ip}");
        assert_eq!(world.asked(), [""; 0]);
    };
    let had = |ip: &str| {
        let status = ask_from(&server, &fresh(), ip).status;
        assert_eq!(status, 400, "{ip}");
        assert_eq!(world.asked().len(), 1);
    };
    refused("192.0.2.254");
    refused("::ffff:192.0.2.7");
    refused("192.0.2.9:4711");
    had("192.0.3.1");
    // What has been read already is there for anyone.
    had("192.0.3.2");
    assert_eq!(ask_from(&server, CLIENT, "192.0.4.1").status, 201);
    assert_eq!(ask_from(&server, CLIENT, "192.0.2.1").status, 201);
    world.asked();

    // A network of the sixth version is a /48.
    use_up(&server, &from("2001:db8:1::1"));
    world.asked();
    refused("2001:db8:1:ffff::2");
    refused("[2001:db8:1:5::9]:443");
    had("2001:db8:2::1");
}

#[test]
fn a_stranger_cannot_pass_for_another_network() {
    let server = start("clients-forged");
    // The proxy adds the address it was reached from after whatever the
    // stranger wrote, on a line of its own or on theirs.
    use_up(&server, "X-Forwarded-For: 192.0.2.1\r\n");
    for (n, headers) in [
        "X-Forwarded-For: 203.0.113.9, 192.0.2.1\r\n",
        "X-Forwarded-For: 203.0.113.9\r\nX-Forwarded-For: 192.0.2.1\r\n",
        "X-Forwarded-For: 203.0.113.9, 192.0.2.1, 10.0.0.2\r\n",
        "X-Forwarded-For: junk, , 192.0.2.1\r\n",
        "Forwarded: for=203.0.113.9\r\nX-Real-IP: 203.0.113.9\r\nX-Forwarded-For: 192.0.2.1\r\n",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            ask_with(&server, &fresh(), headers, &[]).status,
            429,
            "{n}: {headers}"
        );
    }
    // And cannot use up another's share by giving its address.
    assert_eq!(ask_from(&server, &fresh(), "203.0.113.9").status, 400);
}

#[test]
fn behind_a_proxy_that_does_not_say_who_asks_everyone_is_one_network() {
    let server = start("clients-no-header");
    use_up(&server, "");
    for headers in [
        "",
        "X-Forwarded-For: 10.0.0.1\r\n",
        "X-Forwarded-For: unknown\r\n",
        "X-Forwarded-For:\r\n",
        "X-Real-IP: 203.0.113.9\r\n",
    ] {
        let status = ask_with(&server, &fresh(), headers, &[]).status;
        assert_eq!(status, 429, "{headers}");
    }
    // Those whose network can be told are not in it.
    assert_eq!(ask(&server, &fresh()).status, 400);
}

#[test]
fn strangers_wait_for_slow_servers_and_the_owner_and_their_apps_do_not() {
    let mut server = start("clients-slow");
    // An app with a key that the owner is signed in to, whose document was
    // last looked at a day ago: it is due to be read again.
    let mine = Client::keyed(1);
    mine.publish(&server.world, "atproto");
    let tokens = mine.sign_in(&server, "atproto");
    rusqlite::Connection::open(&server.path)
        .unwrap()
        .execute(
            "UPDATE oauth_session SET key_checked = key_checked - 86400000000",
            [],
        )
        .unwrap();
    server.restart();
    let server = server;
    let world = &server.world;
    world.asked();

    world.delay_ms.store(3_000, Ordering::SeqCst);
    let began = Instant::now();
    std::thread::scope(|scope| {
        // Eight have a turn each and eight wait for one. Four more are told
        // at once.
        let crowd: Vec<_> = (0..20)
            .map(|_| {
                scope.spawn(|| {
                    let reply = ask(&server, &fresh());
                    (reply, began.elapsed())
                })
            })
            .collect();
        let mut asked = 0;
        while asked < 8 {
            asked += world.asked().len();
            assert!(began.elapsed() < Duration::from_secs(2), "nobody asks");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The store is there for anyone who does not ask for these.
        let target = format!("/xrpc/com.atproto.sync.getLatestCommit?did={DID}");
        let other = Instant::now();
        assert_ne!(request(&server, "GET", &target, "", "").status, 503);
        assert!(other.elapsed() < Duration::from_secs(1));
        // And the owner's app gets the turn that is kept for who has a
        // session, though its document is as slow to come as theirs.
        let asked = Instant::now();
        let reply = mine.refresh(&server, &tokens.refresh);
        assert_eq!(reply.status, 200, "{}", reply.text());
        assert!(world.asked().contains(&mine.id));
        assert!(asked.elapsed() < Duration::from_secs(5));

        let (mut at_once, mut read) = (0, 0);
        for one in crowd {
            let (reply, after) = one.join().unwrap();
            if reply.status == 400 {
                read += 1;
                continue;
            }
            assert_eq!(reply.error(), (503, "temporarily_unavailable".into()));
            assert_eq!(reply.header("retry-after"), Some("60"));
            assert!(after < Duration::from_secs(3), "{after:?}");
            at_once += 1;
        }
        // Eight at first, and eight when they were done at three seconds.
        assert_eq!((at_once, read), (4, 16));
    });
    // Every turn has been given back.
    world.delay_ms.store(0, Ordering::SeqCst);
    for _ in 0..5 {
        assert_eq!(ask(&server, &fresh()).status, 400);
    }
}
