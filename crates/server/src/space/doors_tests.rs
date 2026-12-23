//! What strangers can take from others, and what they can learn, asked over
//! real connections. Whoever sends rubbish, or sends a great deal, is not to
//! take the place of what somebody needs who belongs in a space, and nobody is
//! to learn from an answer who is known here.

use super::caller::tests::{Here, start};
use crate::oauth_support::{Reply, now, sign, unique};
use crate::space_support::syncer::{Mac, Syncer};
use crate::space_support::{Ill, Person, World, alg};
use serde_json::json;
use solarpds_repo::Curve;
use solarpds_syntax::Tid;
use std::sync::Arc;
use std::time::Duration;

/// A minute, in milliseconds.
const MINUTE_MS: u64 = 60 * 1000;

/// The header line that says which network a request is from.
fn network(n: usize) -> String {
    format!("X-Forwarded-For: 20.{}.{}.1\r\n", n / 256, n % 256)
}

/// The revision a repo would have at this moment.
fn rev() -> String {
    Tid::from_parts(now() * 1_000_000, 1).unwrap().to_string()
}

/// What an answer says, with everything a stranger can see of it but the time.
fn whole(reply: &Reply) -> (u16, Option<String>, String) {
    let after = reply.header("retry-after").map(str::to_owned);
    (reply.status, after, reply.text())
}

/// A delegation token: `from` sends whoever has it to read `space`. It was
/// made in two seconds' time, since one from the second in which a server
/// started may have been used before.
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

/// Asks from a network to be let in to `space` with this besides.
fn authorize(here: &Here, from: usize, space: &str, more: serde_json::Value) -> Reply {
    let mut input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
    });
    crate::space_support::put_over(&mut input, more);
    let headers = format!("Content-Type: application/json\r\n{}", network(from));
    let method = "com.atproto.space.authorizeSpaceSync";
    here.server
        .ask("POST", method, &headers, &input.to_string())
}

/// Sends word from a network that a repo of `who` in `space` has changed.
fn tell(here: &Here, from: usize, who: &Person, space: &str) -> Reply {
    const METHOD: &str = "com.atproto.space.notifyRepoUpdate";
    let authority = space.split('/').nth(1).unwrap();
    let token = who.service_token(authority, METHOD, json!({}));
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": rev(),
        "data": {"$bytes": crate::space_support::syncer::base64(&[7; 32]).trim_end_matches('=')},
    });
    let headers = format!("Content-Type: application/json\r\n{}{token}", network(from));
    here.server.ask("POST", METHOD, &headers, &body.to_string())
}

/// Shows a credential for a space of `authority` that is signed with its key,
/// to read what `author` has in it.
fn show(here: &Here, from: usize, authority: &Person, author: &Person) -> Reply {
    let space = authority.space("room");
    let mut syncer = Syncer::new(1);
    syncer.forge(authority, &space, json!({}));
    let headers = format!(
        "{}{}{}",
        network(from),
        syncer.headers(&author.did),
        syncer.accept(Mac::Commit)
    );
    let target = format!(
        "com.atproto.space.getLatestCommit?space={space}&repo={}",
        author.did
    );
    here.server.ask("GET", &target, &headers, "")
}

/// Ann, whose server it is, and somebody whom it has looked up and somebody
/// whom it has not, both from elsewhere.
fn known_and_not(world: &Arc<World>) -> (Here, Person, [Person; 2]) {
    let ann = Person::new("ann", "home.test");
    let here = start(world, "home.test", &[&ann]);
    let away = ["ben", "cat"].map(|name| Person::new(name, "away.test"));
    for person in &away {
        person.publish(world);
    }
    (here, ann, away)
}

/// The three ways there are to have this server look at whether somebody
/// signed something, each in the name of `who` and for nothing that is here.
const WAYS: [fn(&Here, &Person, &Person) -> Reply; 3] = [
    |here, ann, who| {
        let space = ann.space("never");
        let token = sent(who, &space);
        authorize(here, 1, &space, json!({"delegationToken": token}))
    },
    |here, ann, who| tell(here, 1, who, &ann.space("never")),
    |here, ann, who| show(here, 1, who, ann),
];

/// Three forged signatures one after another get the same three answers, and
/// have as many documents read, whether the person is known here or not.
#[test]
fn forged_signatures_are_answered_alike_for_whoever_is_known_here_and_whoever_is_not() {
    for (way, ask) in WAYS.iter().enumerate() {
        for ill in [None, Some(Ill::Down), Some(Ill::Says(404, None))] {
            let world = World::new();
            let (here, ann, [ben, cat]) = known_and_not(&world);
            // Ben was here a moment ago, by the same way or another.
            let true_one = show(&here, 2, &ben, &ann);
            assert_eq!(true_one.error(), (400, "RepoNotFound".into()));
            assert_eq!(world.asked().len(), 1);
            if let Some(ill) = ill {
                world.make("plc.directory", ill);
            }
            let thrice = |who: &Person| {
                let forger = who.with_key(Curve::K256, 9);
                [(); 3].map(|()| {
                    std::thread::sleep(Duration::from_millis(5));
                    let answer = whole(&ask(&here, &ann, &forger));
                    let said = answer.2.replace(&who.did, "whom");
                    (answer.0, answer.1, said, world.asked().len())
                })
            };
            let (of_ben, of_cat) = (thrice(&ben), thrice(&cat));
            assert_eq!(of_ben, of_cat, "{way} {ill:?}");
            assert_eq!(of_ben.each_ref().map(|answer| answer.3), [1, 0, 0]);
            if ill.is_none() {
                let refused = if way == 0 { 400 } else { 401 };
                assert_eq!(of_ben.each_ref().map(|a| a.0), [refused, 503, 503]);
            }
        }
    }
}
