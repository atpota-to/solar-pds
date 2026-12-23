//! Review 31, whoever is let in a little: a credential that was taken back
//! opens the repo of a writer here all the same, if word of it was addressed
//! to somebody else who lives here.
//!
//! The proposal has the space's authority tell each repo host, and the host
//! refuse such a credential from then on for that space. Word of it is for an
//! account here, since a service token has to be for somebody, and an
//! authority that tells each server once names any one of those it knows there.
//! That one may have no repo in the space, or none any more. The reference
//! keeps it whichever account is named.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use space_support::oauth::now;
use space_support::syncer::{Mac, Syncer};
use space_support::{Person, World, start};

/// How word of it comes.
const REVOKED: &str = "com.atproto.space.notifyCredentialsRevoked";

/// What a credential reads of Ben's once it was taken back by word to `named`,
/// Ben himself or his neighbour Cat, who has nothing in the space.
fn read_after_word_to(named: &str) -> u16 {
    let world = World::new();
    let ann = Person::new("ann", "away.test");
    ann.publish(&world);
    let ben = Person::new("ben", "home.test");
    let cat = Person::new("cat", "home.test");
    let home = start(&world, "home.test", &[&ben, &cat]);
    let space = ann.space("ours");
    let record = json!({"$type": "com.example.note", "text": "not for whoever took it"});
    home.write(&ben, &space, "com.example.note/one", &record);

    let mut syncer = Syncer::new(1);
    let life = json!({"jti": "stolen", "iat": now() - 60, "exp": now() + 3000});
    syncer.forge(&ann, &space, life);
    let target = format!(
        "com.atproto.space.getRecord?space={space}&repo={}&collection=com.example.note&rkey=one",
        ben.did
    );
    let before = syncer.read(&home, &ben, &target, Some(Mac::Record));
    assert_eq!(before.status, 200, "{}", before.text());

    let audience = if named == "ben" { &ben } else { &cat };
    let token = ann.service_token(&audience.did, REVOKED, json!({}));
    let reply = home.ask(
        "POST",
        REVOKED,
        &format!("Content-Type: application/json\r\n{token}"),
        &json!({"space": space, "credentials": ["stolen"]}).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    syncer.read(&home, &ben, &target, Some(Mac::Record)).status
}

#[test]
fn a_credential_taken_back_by_word_to_a_neighbour_reads_nobodys_repo_here() {
    assert_eq!(read_after_word_to("cat"), 401);
}

/// The control.
#[test]
fn a_credential_taken_back_by_word_to_the_writer_does_not_read_his_repo() {
    assert_eq!(read_after_word_to("ben"), 401);
}
