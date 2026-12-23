//! Review 31, whoever is let in a little: a credential that was taken back
//! opens the repo of a writer here all the same, if that writer had written
//! nothing yet when word of it came.
//!
//! The space's authority tells the server of each writer it knows of which
//! credentials no longer count, by the account's DID, and is answered 200.
//! For an account with no repo in the space that word is thrown away, since
//! there is nothing yet that a credential could open. A first record can
//! follow a moment later, and a credential can last an hour. The authority was
//! told that all is well, and has no reason to say it again.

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

#[test]
fn a_credential_taken_back_before_the_first_record_does_not_read_it() {
    let world = World::new();
    // Ann keeps the space elsewhere, and Ben lives here.
    let ann = Person::new("ann", "away.test");
    ann.publish(&world);
    let ben = Person::new("ben", "home.test");
    let home = start(&world, "home.test", &[&ben]);
    let space = ann.space("ours");

    // Somebody has a credential of the hour that the proposal allows, and Ann
    // takes it back.
    let mut syncer = Syncer::new(1);
    let life = json!({"jti": "stolen", "iat": now() - 60, "exp": now() + 3000});
    syncer.forge(&ann, &space, life);
    let token = ann.service_token(&ben.did, REVOKED, json!({}));
    let reply = home.ask(
        "POST",
        REVOKED,
        &format!("Content-Type: application/json\r\n{token}"),
        &json!({"space": space, "credentials": ["stolen"]}).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.text());

    // Ben writes his first record in it.
    let record = json!({"$type": "com.example.note", "text": "not for whoever took it"});
    home.write(&ben, &space, "com.example.note/one", &record);

    let target = format!(
        "com.atproto.space.getRecord?space={space}&repo={}&collection=com.example.note&rkey=one",
        ben.did
    );
    let read = syncer.read(&home, &ben, &target, Some(Mac::Record));
    assert_eq!(
        read.status,
        401,
        "whoever has the credential that was taken back is given {}",
        read.text()
    );
}
