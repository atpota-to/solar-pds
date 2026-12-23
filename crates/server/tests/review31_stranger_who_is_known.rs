//! Review of 5e56bf4. What a DID document says is kept for ten minutes. A
//! signature that the key in it does not check has the document read again,
//! once a minute for each account, and within that minute another such is
//! answered 503, since the key may have been changed. But when the document
//! was read just then, for the very signature that was no good, that is not
//! noted. So somebody who is new here is refused twice before the 503 comes,
//! and somebody whom this server has looked up in the last ten minutes once.
//!
//! Anybody can send a signature that is no good, in anybody's name, and see
//! which it is. A member's app asks for a credential every ten minutes with a
//! token of the member's, so while they read a space kept here a stranger who
//! asks about them hears 503 the second time, and of everybody else 400. The
//! same goes for whoever writes in one from elsewhere, and, at a server where
//! a member has their repo, for the authority of the space. It takes two
//! requests for each name, and one can go through a list of names. On a server
//! that has one group's space, that is a list of who is in the group.
//!
//! That is told by nothing else: every other refusal is in the same words for
//! a space that is there and one that is not, so that nobody learns of it. The
//! reference answers the same both times.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_repo::Curve;
use space_support::oauth::{Reply, now, sign, unique};
use space_support::syncer::Syncer;
use space_support::{Person, Server, World, alg, by_members, start};

/// A token by which `from` sends whoever has it to read `space`. It is from
/// two seconds hence, since one from the second a server started in may have
/// been used before.
fn sent(from: &Person, space: &str) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": from.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 62,
        "jti": unique(),
    });
    let header = json!({
        "typ": "atproto-space-delegation+jwt",
        "alg": alg(&from.key),
        "kid": "#atproto",
    });
    sign(&from.key, &header, &claims)
}

/// Brings a token of `from` for `space` to its host, from this address.
fn ask(server: &Server, from: &Person, space: &str, address: &str) -> Reply {
    let input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "delegationToken": sent(from, space),
    });
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {address}\r\n");
    let method = "com.atproto.space.authorizeSpaceSync";
    server.ask("POST", method, &headers, &input.to_string())
}

#[test]
fn a_stranger_cannot_tell_who_has_lately_read_a_space_kept_here() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let (ben, cat) = (
        Person::new("ben", "away.test"),
        Person::new("cat", "away.test"),
    );
    ben.publish(&world);
    cat.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let space = ann.space("members");
    let members = [(&ben, true, true)];
    server.keep_space(&ann, &space, &by_members(false, false), &members);
    let reads = ask(&server, &ben, &space, "203.0.113.9");
    assert_eq!(reads.status, 200, "{}", reads.text());

    // A stranger has the key of neither, and knows of no space.
    let nowhere = ann.space("never");
    let twice = |who: &Person| {
        let forged = who.with_key(Curve::K256, 9);
        [(); 2].map(|()| ask(&server, &forged, &nowhere, "20.0.0.1").error())
    };
    let (of_ben, of_cat) = (twice(&ben), twice(&cat));
    assert_eq!(of_ben, of_cat, "Ben has read here, and Cat has not");
}

#[test]
fn a_stranger_cannot_tell_of_whose_spaces_a_server_with_a_repo_has_lately_heard() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let (group, other) = (
        Person::new("group", "away.test"),
        Person::new("other", "away.test"),
    );
    group.publish(&world);
    other.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let method = |space: &str| {
        format!(
            "com.atproto.space.getLatestCommit?space={space}&repo={}",
            ann.did
        )
    };
    // Someone who keeps a copy of the group's space asks what Ann has in it.
    let space = group.space("rooms");
    server.write(
        &ann,
        &space,
        "com.example.note/1",
        &json!({"$type": "com.example.note"}),
    );
    let mut syncer = Syncer::new(1);
    syncer.forge(&group, &space, json!({}));
    let mac = Some(space_support::syncer::Mac::Commit);
    let reads = syncer.read(&server, &ann, &method(&space), mac);
    assert_eq!(reads.status, 200, "{}", reads.text());

    let twice = |who: &Person| {
        let forged = who.with_key(Curve::K256, 9);
        let nowhere = who.space("never");
        [(); 2].map(|()| {
            let mut stranger = Syncer::new(2);
            stranger.forge(&forged, &nowhere, json!({}));
            stranger.read(&server, &ann, &method(&nowhere), mac).error()
        })
    };
    let (of_group, of_other) = (twice(&group), twice(&other));
    assert_eq!(of_group, of_other, "Ann is in the group's space alone");
}
