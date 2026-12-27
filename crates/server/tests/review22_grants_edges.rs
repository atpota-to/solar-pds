//! Review of 58add5f. Nothing was found wrong here: these are the limits at
//! their edges, and what an app that writes its own list can do with them.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
mod review22_grants_support;

use oauth_support::{Client, form, start};
use review22_grants_support::{allow, app, code, open, pushed};

/// A list of this many scopes.
fn list(many: usize) -> String {
    let rest: Vec<String> = (1..many)
        .map(|n| format!("repo:com.example.c{n:03}"))
        .collect();
    format!("atproto {}", rest.join(" "))
}

#[test]
fn the_last_hundred_of_256_scopes_are_given_as_they_were_asked_and_one_more_is_too_many() {
    let server = start("review22-grants-256");
    let app = Client {
        id: "https://many.example.com/client.json".into(),
        ..app()
    };
    let list = list(256);
    app.publish(&server.world, &list);
    let listed: Vec<&str> = list.split(' ').collect();
    // Backwards, so the first is at the last place a byte can say.
    let backwards = |many: usize| -> String {
        let last = listed.iter().rev().take(many - 1);
        last.chain(["atproto"].iter())
            .copied()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let refused = app.push(&server, &backwards(101), &[]);
    assert_eq!(refused.error(), (400, "invalid_request".into()));
    let asked = backwards(100);
    let page = open(&server, &pushed(&server, &app, &asked, &[]));
    assert_eq!(page.status, 200, "{}", page.text());
    let given = app.exchange(&server, &code(&allow(&server, &page))).json();
    assert_eq!(given["scope"], asked.as_str());

    let app = Client {
        id: "https://more.example.com/client.json".into(),
        ..review22_grants_support::app()
    };
    app.publish(&server.world, &self::list(257));
    let refused = app.push(&server, "atproto", &[]);
    assert_eq!(refused.error(), (400, "invalid_client_metadata".into()));
}

#[test]
fn a_scope_asked_for_twice_is_given_once_and_one_not_in_the_list_is_refused() {
    let server = start("review22-grants-twice");
    let app = app();
    app.publish(
        &server.world,
        "atproto repo:com.example.a repo:com.example.b",
    );
    let asked = "repo:com.example.b atproto repo:com.example.b atproto";
    let page = open(&server, &pushed(&server, &app, asked, &[]));
    let given = app.exchange(&server, &code(&allow(&server, &page))).json();
    assert_eq!(given["scope"], "repo:com.example.b atproto");
    for asked in ["atproto repo:com.example.c", "atproto repo:com.example"] {
        let refused = app.push(&server, asked, &[]);
        assert_eq!(refused.error(), (400, "invalid_scope".into()), "{asked}");
    }
}

#[test]
fn every_address_an_app_is_given_opens_up_to_the_last_byte_there_may_be() {
    let server = start("review22-grants-address");
    let mut longest = 0;
    let mut refused = 0;
    for pad in 7_000..7_400 {
        // Each scope is under the length one may have, and none is asked for.
        let rest: Vec<String> = (0..60)
            .map(|n| "y".repeat(pad / 60 + usize::from(n < pad % 60)) + &format!("{n:02}"))
            .collect();
        let app = Client {
            id: format!(
                "http://localhost?redirect_uri=http://127.0.0.1/&scope=atproto+{}",
                rest.join("+")
            ),
            redirect_uri: "http://127.0.0.1/".into(),
            ..app()
        };
        let answer = app.push(&server, "atproto", &[]);
        if answer.status != 201 {
            assert_eq!(answer.error(), (400, "invalid_request".into()));
            refused += 1;
            continue;
        }
        assert_eq!(refused, 0, "a longer one was taken than one refused");
        let request_uri = answer.json()["request_uri"].as_str().unwrap().to_owned();
        let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
        let address = format!("/oauth/authorize?{query}");
        longest = address.len();
        if longest > 7_990 {
            assert_eq!(open(&server, &address).status, 200, "{longest}");
        }
    }
    assert_eq!(longest, 8_000);
    assert!(refused > 0);
}
