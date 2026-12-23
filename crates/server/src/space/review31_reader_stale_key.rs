//! Review 31, whoever is let in a little: somebody with a signing key that
//! its owner has changed goes on being believed for a day, and not for ten
//! minutes, if he first has this server look up as many strangers as his own
//! network may.
//!
//! What a DID's document said is gone by for ten minutes. After that it is
//! read again, and only if that cannot be done just now does what was known
//! serve on, up to a day old. But a network that has had its share of
//! look-ups is one more reason why it cannot be done just now, and that is
//! up to whoever asks. So the old server of an account that has moved away,
//! or a thief whose key has been put out of use, decides himself by how old a
//! document he is judged.
//!
//! It holds while nobody else, from another network, has the document read.

use super::caller::tests::start;
use crate::space_support::oauth::{now, sign, unique};
use crate::space_support::syncer::{Mac, Syncer};
use crate::space_support::{Person, World, alg, by_members};
use serde_json::json;
use solarpds_repo::Curve;

/// A minute, in milliseconds.
const MINUTE_MS: u64 = 60 * 1000;

/// Reads one record of Ben's with the thief's credential, from this address,
/// after having had so many strangers looked up from there. The thief has the
/// key that Ann had, and she changed it `ago` minutes ago. Gives the status
/// and the body.
fn read_with_the_old_key(strangers: usize, ago: u64) -> (u16, String) {
    let world = World::new();
    let ann = Person::new("ann", "away.test");
    ann.publish(&world);
    let ben = Person::new("ben", "home.test");
    let here = start(&world, "home.test", &[&ben]);
    let space = ann.space("ours");
    let record = json!({"$type": "com.example.note", "text": "for members"});
    here.server
        .write(&ben, &space, "com.example.note/one", &record);
    let read = |syncer: &Syncer, at: &str| {
        let headers = format!(
            "X-Forwarded-For: {at}\r\n{}{}",
            syncer.headers(&ben.did),
            syncer.accept(Mac::Record)
        );
        let target = format!(
            "com.atproto.space.getRecord?space={space}&repo={}&collection=com.example.note&rkey=one",
            ben.did
        );
        here.server.ask("GET", &target, &headers, "")
    };

    // An app of Ben's reads, so this server knows Ann's key.
    let mut app = Syncer::new(1);
    app.forge(&ann, &space, json!({}));
    assert_eq!(read(&app, "20.0.0.1").status, 200);

    // Then she changes it, and for a while nobody reads here.
    ann.with_key(Curve::K256, 77).publish(&world);
    here.memory.skip_ms(ago * MINUTE_MS);

    // The thief shows credentials for the spaces of people who are nobody.
    let mut thief = Syncer::new(2);
    for n in 0..strangers {
        let nobody = Person::new(&format!("nobody{n}"), "bad.test");
        thief.forge(&nobody, &nobody.space("none"), json!({}));
        let target = format!(
            "com.atproto.space.getLatestCommit?space={}&repo={}",
            nobody.space("none"),
            ben.did
        );
        let headers = format!(
            "X-Forwarded-For: 66.6.6.6\r\n{}{}",
            thief.headers(&ben.did),
            thief.accept(Mac::Commit)
        );
        let reply = here.server.ask("GET", &target, &headers, "");
        assert_ne!(reply.status, 200, "{}", reply.text());
    }

    // And then one that he has made just now, with the key Ann had.
    thief.forge(&ann, &space, json!({"iat": now() - 60}));
    let reply = read(&thief, "66.6.6.6");
    (reply.status, reply.text())
}

#[test]
fn a_key_that_was_changed_is_known_to_be_after_ten_minutes() {
    let (status, text) = read_with_the_old_key(0, 11);
    assert_eq!(status, 401, "{text}");
}

#[test]
fn whoever_uses_up_his_own_look_ups_is_not_judged_by_an_older_document() {
    let let_in: Vec<u64> = [11, 23 * 60]
        .into_iter()
        .filter(|ago| read_with_the_old_key(300, *ago).0 == 200)
        .collect();
    assert_eq!(
        let_in, [0u64; 0],
        "so many minutes after the key was changed whoever has the old one is given the record"
    );
}

/// Asks for a credential with the word of a member, Ben, signed with the key he
/// changed 23 hours ago, after so many strangers were looked up from the same
/// address. Gives the status. Whoever is let in by that is let in to every
/// space here that Ben may read.
fn authorize_with_a_members_old_key(strangers: usize) -> u16 {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let here = start(&world, "home.test", &[&ann]);
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let space = ann.space("ours");
    let members = [(&ben, true, true)];
    here.server
        .keep_space(&ann, &space, &by_members(false, false), &members);
    let ask = |from: &Person, space: &str, at: &str| {
        let claims = json!({
            "iss": from.did,
            "sub": space,
            "aud": format!("{}#atproto_pds", ann.did),
            "iat": now() + 2,
            "exp": now() + 62,
            "jti": unique(),
        });
        let header = json!({
            "typ": "atproto-space-delegation+jwt",
            "alg": alg(&from.key),
            "kid": "#atproto",
        });
        let input = json!({
            "space": space,
            "credentialKey": Syncer::new(3).credential_key(),
            "delegationToken": sign(&from.key, &header, &claims),
        });
        let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {at}\r\n");
        let method = "com.atproto.space.authorizeSpaceSync";
        here.server
            .ask("POST", method, &headers, &input.to_string())
    };
    assert_eq!(ask(&ben, &space, "20.0.0.1").status, 200);

    // Ben changes his key, or moves to another server, which changes it.
    ben.with_key(Curve::K256, 78).publish(&world);
    here.memory.skip_ms(23 * 60 * MINUTE_MS);
    for n in 0..strangers {
        let nobody = Person::new(&format!("nobody{n}"), "bad.test");
        ask(&nobody, &ann.space("none"), "66.6.6.6");
    }
    ask(&ben, &space, "66.6.6.6").status
}

#[test]
fn a_members_old_key_opens_nothing_when_it_was_changed_a_day_ago() {
    assert_eq!(authorize_with_a_members_old_key(0), 400);
}

#[test]
fn whoever_uses_up_his_own_look_ups_is_given_no_credential_by_a_members_old_key() {
    assert_ne!(
        authorize_with_a_members_old_key(300),
        200,
        "23 hours after the key was changed whoever has the old one is given a credential"
    );
}
