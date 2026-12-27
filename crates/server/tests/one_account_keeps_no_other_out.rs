//! One account against another on the same server. Mal has an account there
//! too, and no more than that. What Mal's own apps do, however often, keeps
//! nobody else's out, and has nobody else's proof forgotten: only Mal's.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    Client, ORIGIN, Server, Tokens, add_account, coordinates, now, request, start, thumbprint,
};
use serde_json::json;
use solarpds_oauth::tokens::SessionId;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Approved, ClientKey, NewSession};
use solarpds_testkit::run::is_emulated;
use std::time::{Duration, Instant};

const MAL: &str = "did:plc:mmmmmmmmmmmmmmmmmmmmmmmm";

/// An app at an address of its own, with a key of its own if it is to have one.
fn app(n: u8, keyed: bool) -> Client {
    let mut app = if keyed {
        Client::keyed(n)
    } else {
        Client::public(n)
    };
    app.id = format!("https://app.example.com/{n}.json");
    app.key = SigningKey::from_bytes(Curve::P256, &[n; 32]).unwrap();
    app
}

/// Signs Mal in to an app, as the page would with Mal's own password.
fn mal_signs_in(server: &Server, app: &Client, scope: &str) -> Tokens {
    app.publish(&server.world, scope);
    let store = server.store();
    let account = store.account(MAL).unwrap().unwrap();
    let password = store
        .set_account_password(&account, true, now() * 1_000_000)
        .unwrap();
    let hash = store
        .check_account_password(&account, &password)
        .unwrap()
        .unwrap();
    let now = store.oauth_now(now() * 1_000_000).unwrap();
    let key = app.signs.as_ref().map(|(kid, key)| {
        let (x, y) = coordinates(key);
        ClientKey {
            id: kid.clone(),
            x,
            y,
        }
    });
    let new = NewSession {
        client_id: &app.id,
        client_key: key.as_ref(),
        dpop_jkt: Some(&thumbprint(&app.key)),
        asked: scope,
        scope,
        redirect_uri: &app.redirect_uri,
        challenge: &app.challenge(),
        refreshes: true,
        expires: solarpds_oauth::session::session_end(now, key.is_some()),
    };
    let Approved::Made(id) = store.approve(&account, &hash, &new, now).unwrap() else {
        panic!("not approved");
    };
    let code = server.kept().code(&SessionId::from_bytes(id));
    app.exchange(server, &code).tokens()
}

/// Eight web apps that Mal wrote and signs in to, and 64 refreshes of each in
/// two minutes, were enough for no web app of anybody else's to refresh.
#[test]
fn mals_web_apps_do_not_keep_the_owners_from_refreshing() {
    let server = start("oauth-crowd-assertions");
    add_account(&server.store(), MAL, "mal.test");
    let owners = app(100, true);
    owners.publish(&server.world, "atproto");
    let tokens = owners.sign_in(&server, "atproto");
    let mut sent = 0;
    for n in 1..=8 {
        let mals = app(n, true);
        let tokens = mal_signs_in(&server, &mals, "atproto");
        // The same token again and again: within the minute it is a second
        // request of a client whose answer was lost.
        for _ in 0..70 {
            sent += 1;
            if mals.refresh(&server, &tokens.refresh).status != 200 {
                break;
            }
        }
    }
    // There is room for 512 of what apps sign to say who they are, and the
    // owner's app has signed one.
    assert!(sent >= 511, "{sent}");
    let reply = owners.refresh(&server, &tokens.refresh);
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// Four apps of Mal's of any kind, and 2,048 requests of each in two minutes,
/// were enough for no app of anybody else's to be answered at all.
#[test]
fn mals_apps_do_not_keep_the_owners_out() {
    let server = start("oauth-crowd-proofs");
    add_account(&server.store(), MAL, "mal.test");
    let owners = app(100, false);
    owners.publish(&server.world, "atproto");
    let tokens = owners.sign_in(&server, "atproto");
    let target = "com.atproto.server.getSession";
    let get = |app: &Client, access: &str| app.call(&server, access, "GET", target, "", "").status;
    assert_eq!(get(&owners, &tokens.access), 200);
    // One request of the owner's, as somebody on the way might keep it.
    let path = format!("/xrpc/{target}");
    let proof = owners.proof(
        "GET",
        &format!("{ORIGIN}{path}"),
        Some(&tokens.access),
        json!({}),
    );
    let kept = format!("Authorization: DPoP {}\r\nDPoP: {proof}\r\n", tokens.access);
    let send_kept = || request(&server, "GET", &path, &kept, "");
    assert_eq!(send_kept().status, 200);

    let apps: Vec<(Client, Tokens)> = (1..=5)
        .map(|n| {
            let app = app(n, false);
            let tokens = mal_signs_in(&server, &app, "atproto");
            (app, tokens)
        })
        .collect();
    let flood = |(app, tokens): (Client, Tokens)| {
        let mut last = 200;
        let taken = (0..2100).take_while(|_| {
            last = app
                .call(&server, &tokens.access, "GET", target, "", "")
                .status;
            last == 200
        });
        (taken.count(), last)
    };
    let began = Instant::now();
    let sent: Vec<(usize, u16)> = std::thread::scope(|scope| {
        let all: Vec<_> = apps
            .into_iter()
            .map(|one| scope.spawn(|| flood(one)))
            .collect();
        all.into_iter().map(|one| one.join().unwrap()).collect()
    });
    // An emulator beside other programs may be too slow for that many in the two minutes that
    // each is remembered for, and then there is room all the time.
    let is_too_slow = is_emulated() && began.elapsed() > Duration::from_secs(100);
    if !is_too_slow {
        // Between them they had all the room that was left, and then no more.
        let all: usize = sent.iter().map(|(count, _)| count).sum();
        assert!((8100..=8192).contains(&all), "{sent:?}");
        assert!(sent.iter().all(|(_, last)| *last == 429), "{sent:?}");
    }
    for _ in 0..50 {
        assert_eq!(get(&owners, &tokens.access), 200);
    }
    if is_too_slow {
        eprintln!("not tried in full: this took {:?}", began.elapsed());
        return;
    }
    // What the owner's app used is still known to have been used.
    assert_eq!(send_kept().error(), (401, "invalid_dpop_proof".into()));
}
