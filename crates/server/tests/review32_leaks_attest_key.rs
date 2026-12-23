//! An app that signs in without a key may list one, by which it is known to
//! whoever keeps a space. That key is no key to sign in with: it keeps no
//! session alive that was tied to a key the app has given up, and whoever has
//! it alone gets nothing with it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, Server, start};
use serde_json::{Value, json};

/// The document of an app that signs in without a key and lists the one that
/// it has.
fn keyless(app: &Client) -> Value {
    let mut document = app.document("atproto");
    document["token_endpoint_auth_method"] = json!("none");
    let fields = document.as_object_mut().unwrap();
    fields.remove("token_endpoint_auth_signing_alg");
    assert!(fields.contains_key("jwks"));
    document
}

/// Has it be time to look whether the key of every session is still there.
fn is_time_to_look(server: &Server) {
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let changed = db
        .execute(
            "UPDATE oauth_session SET key_checked = key_checked - ?1",
            [7 * 3_600_000_000_i64],
        )
        .unwrap();
    assert!(changed > 0);
}

/// An app signed somebody in with its key, and its document says since that it
/// signs in without. The key is listed there still, for spaces alone. To keep
/// a session by it would be to take it for the key it was: the session ends,
/// as it does where the document lists none.
#[test]
fn a_session_is_not_kept_by_a_key_that_is_listed_for_spaces() {
    for (listed, signs) in [(true, false), (false, false), (true, true)] {
        let mut server = start(&format!("attest-key-{listed}-{signs}"));
        let app = Client::keyed(1);
        app.publish(&server.world, "atproto");
        let first = app.sign_in(&server, "atproto");
        let second = app.refresh(&server, &first.refresh).tokens();
        let mut document = match signs {
            true => app.document("atproto"),
            false => keyless(&app),
        };
        if !listed {
            document.as_object_mut().unwrap().remove("jwks");
        }
        server.world.put(&app.id, document.to_string());
        is_time_to_look(&server);
        server.restart();
        let reply = app.refresh(&server, &second.refresh);
        if signs {
            // Nothing has changed, and so nothing ends.
            assert_eq!(reply.status, 200, "{}", reply.text());
            continue;
        }
        assert_eq!(
            reply.error(),
            (400, "invalid_grant".into()),
            "listed: {listed}: {}",
            reply.text()
        );
    }
}

/// Whoever signs in to an app without a key is asked for none, whether it
/// lists one or not, and one that is brought all the same changes nothing: the
/// tokens are tied to the key of the session as ever.
#[test]
fn a_key_that_is_brought_to_an_app_without_one_changes_nothing() {
    let mut seen = Vec::new();
    for listed in [true, false] {
        for brought in [true, false] {
            let server = start(&format!("attest-brought-{listed}-{brought}"));
            let keyed = Client::keyed(1);
            let mut document = keyless(&keyed);
            if !listed {
                document.as_object_mut().unwrap().remove("jwks");
            }
            let app = if brought { keyed } else { Client::public(1) };
            server.world.put(&app.id, document.to_string());
            let pushed = app.push(&server, "atproto", &[]);
            let tokens = Client {
                signs: None,
                ..Client::public(1)
            }
            .sign_in(&server, "atproto");
            let refreshed = app.refresh(&server, &tokens.refresh);
            // Another key for the session, and the app's own beside it.
            let thief = Client {
                signs: app.signs.clone(),
                ..Client::public(9)
            };
            let stolen = thief.refresh(&server, &tokens.refresh);
            seen.push((
                (listed, brought),
                (pushed.status, pushed.error().1),
                (refreshed.status, refreshed.error().1),
                (stolen.status, stolen.error().1),
            ));
        }
    }
    println!("{seen:#?}");
    let without = |n: usize| (&seen[n].1, &seen[n].2, &seen[n].3);
    assert_eq!(without(0), without(2), "listed or not, with a key brought");
    assert_eq!(without(1), without(3), "listed or not, with none");
    assert_eq!(seen[1].1.0, 201);
    assert_eq!(seen[1].2.0, 200);
    assert_ne!(seen[0].3.0, 200);
    assert_ne!(seen[1].3.0, 200);
}
