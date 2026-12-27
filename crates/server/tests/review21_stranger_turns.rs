//! Signing in to an app that is new here needs the server to read the app's
//! document from elsewhere, which takes a turn. There were three turns, so
//! three networks that each kept one, with servers slow to answer, kept the
//! owner from signing in to any app the server had not read of lately.
//!
//! There are eight now, and what one network's take together is limited, so
//! that it needs some twenty. With enough of them it can still be done.
//! `a_networks_turns_take_a_hundred_seconds_at_most_in_five_minutes` in
//! `outside_tests.rs` has the limit.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{CALLBACK, Client, Reply, Server, form, request, start, unique};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Begins a sign-in as the app `id`, from the network `net`.
fn ask(server: &Server, id: &str, net: u32) -> Reply {
    let challenge = "c".repeat(43);
    let fields = [
        ("client_id", id),
        ("response_type", "code"),
        ("redirect_uri", CALLBACK),
        ("scope", "atproto"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ];
    let headers = format!(
        "X-Forwarded-For: 198.18.{net}.1\r\nContent-Type: application/x-www-form-urlencoded\r\n",
    );
    request(server, "POST", "/oauth/par", &headers, &form(&fields))
}

/// The id of an app nobody has asked about yet.
fn fresh() -> String {
    format!("https://app.example.com/{}.json", unique())
}

#[test]
fn the_owner_can_sign_in_to_a_new_app_while_three_networks_hold_a_turn_each() {
    let server = start("stranger-turns");
    let world = &server.world;
    let app = Client {
        id: fresh(),
        ..Client::public(1)
    };
    app.publish(world, "atproto");
    // Longer than the five seconds one waits for a turn, so that a turn a
    // stranger has is theirs for as long as the owner tries.
    world.delay_ms.store(12_000, Ordering::SeqCst);
    let at = &server;
    std::thread::scope(|scope| {
        for net in 0..3 {
            scope.spawn(move || ask(at, &fresh(), net));
        }
        // A turn is taken before anything is asked for, and the stand-in
        // for the internet notes what that is.
        let began = Instant::now();
        let mut held = 0;
        while held < 3 {
            held += world.asked().len();
            assert!(began.elapsed() < Duration::from_secs(5), "nobody asks");
            std::thread::sleep(Duration::from_millis(20));
        }
        // Answers are quick from here on, but for those on their way.
        world.delay_ms.store(0, Ordering::SeqCst);
        let reply = ask(at, &app.id, 100);
        assert_eq!(reply.status, 201, "{}", reply.text());
    });
}

/// The control: with no crowd holding the turns, the owner signs in to a new
/// app without trouble.
#[test]
fn the_owner_signs_in_to_a_new_app_when_no_crowd_holds_the_turns() {
    let server = start("stranger-turns-calm");
    let app = Client {
        id: fresh(),
        ..Client::public(1)
    };
    app.publish(&server.world, "atproto");
    assert_eq!(ask(&server, &app.id, 100).status, 201);
}
