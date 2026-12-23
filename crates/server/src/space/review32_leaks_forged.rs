//! What somebody can learn who forges signatures in the name of another: every
//! way there is to have this server judge one, at every age that makes what is
//! kept of that other count for something else, and with the directory well,
//! away or ill, or with the share of whoever asks used up. The whole of each
//! answer and the questions it cost are held beside those for a person of whom
//! nothing was ever known here.

use super::caller::tests::{Here, start};
use super::sync::tests::{authorize_from, sent};
use crate::oauth_support::{Reply, now};
use crate::space_support::syncer::{Mac, Syncer, base64};
use crate::space_support::{Ill, Person, World};
use serde_json::{Value, json};
use solarpds_repo::Curve;
use solarpds_syntax::Tid;
use std::sync::Arc;

/// Where word of a write goes.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";
/// Where word of credentials taken back goes.
const REVOKED: &str = "com.atproto.space.notifyCredentialsRevoked";

/// The header line that says which network a request is from.
pub(super) fn network(n: usize) -> String {
    format!("X-Forwarded-For: 20.{}.{}.1\r\n", n / 256, n % 256)
}

/// The status of an answer, its headers and its text.
pub(super) type Whole = (u16, Vec<String>, String);

/// Everything there is to see of an answer but the time of day, with the name
/// of whoever it is about taken out.
pub(super) fn whole(reply: &Reply, who: &Person) -> Whole {
    let mut headers: Vec<String> = reply
        .headers
        .iter()
        .map(|(name, value)| format!("{}: {value}", name.to_ascii_lowercase()))
        .filter(|line| !line.starts_with("date:"))
        .collect();
    headers.sort();
    (
        reply.status,
        headers,
        String::from_utf8_lossy(&reply.body).replace(&who.did, "whom"),
    )
}

/// Has this server judge a signature of `who`, from this network, for nothing
/// that is here. `more` is put over what the token says.
type Way = fn(&Here, usize, &Person, &Person, Value) -> Reply;

/// Every way there is. A credential is judged alike whatever it is shown for.
const WAYS: [(&str, Way); 4] = [
    ("asks to be let in", |here, from, ann, who, more| {
        let space = ann.space("never");
        let token = sent(who, &space, more);
        authorize_from(here, from, &space, json!({"delegationToken": token}))
    }),
    ("word of a write", |here, from, ann, who, more| {
        let token = who.service_token(&ann.did, UPDATE, more);
        let body = json!({
            "space": ann.space("never"),
            "repo": who.did,
            "repoRev": Tid::from_parts(now() * 1_000_000, 1).unwrap().to_string(),
            "data": {"$bytes": base64(&[7; 32]).trim_end_matches('=')},
        });
        let headers = format!("Content-Type: application/json\r\n{}{token}", network(from));
        here.server.ask("POST", UPDATE, &headers, &body.to_string())
    }),
    ("word of credentials", |here, from, ann, who, more| {
        let token = who.service_token(&ann.did, REVOKED, more);
        let body = json!({"space": who.space("theirs"), "credentials": ["one"]});
        let headers = format!("Content-Type: application/json\r\n{}{token}", network(from));
        here.server
            .ask("POST", REVOKED, &headers, &body.to_string())
    }),
    ("a credential for a repo", |here, from, ann, who, more| {
        let space = who.space("theirs");
        let mut syncer = Syncer::new(1);
        syncer.forge(who, &space, more);
        let headers = format!(
            "{}{}{}",
            network(from),
            syncer.headers(&ann.did),
            syncer.accept(Mac::Commit)
        );
        let method = "com.atproto.space.getLatestCommit";
        let target = format!("{method}?space={space}&repo={}", ann.did);
        here.server.ask("GET", &target, &headers, "")
    }),
];

/// How the directory is when the forged ones come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Directory {
    /// It answers.
    Well,
    /// It answers, and whoever is asked for has another key by now.
    NewKey,
    /// It cannot be reached.
    Down,
    /// It says this to everything.
    Says(u16),
    /// Whoever asks has used up what their own network may ask.
    UsedUp,
}

/// Uses up what a network may have asked of the directory, with names that
/// nobody has.
pub(super) fn use_up(here: &Here, from: usize) {
    use crate::oauth::{Errand, Missing, NoTurn, Wanted};
    let address = format!("20.{}.{}.0", from / 256, from % 256)
        .parse()
        .unwrap();
    let ask = |n: usize| {
        let mut errand = Errand::for_spaces(&here.memory, Some(address));
        let url = format!("https://plc.directory/did:plc:{n:0>24}");
        errand.get(&url, Wanted::Identity)
    };
    let mut last = None;
    for n in 0..=300 {
        last = Some(ask(n));
    }
    assert!(
        matches!(last, Some(Err(Missing::NoTurn(NoTurn::TooOften)))),
        "{last:?}"
    );
}

/// The same for the turns in which anybody else is asked.
fn use_up_turns(here: &Here, from: usize) {
    use crate::oauth::{Errand, NoTurn};
    let address = format!("20.{}.{}.0", from / 256, from % 256)
        .parse()
        .unwrap();
    let mut last = None;
    for _ in 0..=30 {
        let mut errand = Errand::for_spaces(&here.memory, Some(address));
        last = errand.begin().err();
    }
    assert!(matches!(last, Some(NoTurn::TooOften)), "{last:?}");
}

/// Four forged signatures in a row, with what each came to and how many
/// questions it cost. The third comes half a minute after the second, and the
/// fourth more than a minute after the first.
fn four(
    world: &Arc<World>,
    here: &Here,
    (from, ask): (usize, Way),
    (ann, who): (&Person, &Person),
    made: Option<i64>,
) -> Vec<(Whole, usize)> {
    let forger = who.with_key(Curve::K256, 9);
    let mut all = Vec::new();
    for wait in [0, 5, 30_000, 45_000] {
        here.memory.skip_ms(wait);
        let more = match made {
            Some(from_now) => json!({"iat": now() as i64 + from_now}),
            None => json!({}),
        };
        world.asked();
        let answer = whole(&ask(here, from, ann, &forger, more), who);
        all.push((answer, world.asked().len()));
    }
    all
}

/// Puts somebody's document where it is looked for.
fn publish(world: &World, who: &Person) {
    let at = match who.did.strip_prefix("did:web:") {
        Some(name) => format!("https://{name}/.well-known/did.json"),
        None => who.at(),
    };
    world.put(&at, who.document().to_string());
}

/// Those who are in the directory.
#[test]
fn a_forger_learns_nothing_of_whom_this_server_knows_at_any_age_of_it() {
    nothing_is_learnt(&WAYS, false);
}

/// Those whose document is on a server of their own, which is asked in the
/// turns that strangers share.
#[test]
fn a_forger_learns_nothing_of_who_is_known_with_a_name_of_their_own() {
    nothing_is_learnt(&WAYS, true);
}

/// Holds what is said of somebody who is known, for each of these ways, each
/// age and each thing that can be the matter, beside what is said of somebody
/// who is not. With `web` each is known by the name of a server.
fn nothing_is_learnt(ways: &[(&str, Way)], web: bool) {
    let minutes = |n: u64| n * 60_000;
    // What is known is gone by for ten minutes without a question. For an hour
    // it stands while the directory is busy, and for a day while it is away.
    let ages = [minutes(5), minutes(30), minutes(12 * 60), minutes(25 * 60)];
    let directories = [
        Directory::Well,
        Directory::NewKey,
        Directory::Down,
        Directory::Says(404),
        Directory::Says(500),
        Directory::UsedUp,
    ];
    let mut wrong = Vec::new();
    let mut looked = 0;
    for &(name, ask) in ways {
        for directory in directories {
            // Whether it was made before what is known was read tells only where
            // what is read can be another key.
            let answers = matches!(directory, Directory::Well | Directory::NewKey);
            for made in [None, Some(-50)].into_iter().take(1 + usize::from(answers)) {
                // A server for each of these, and somebody for each age.
                let world = World::new();
                let ann = Person::new("ann", "home.test");
                let here = start(&world, "home.test", &[&ann]);
                for (at, age) in ages.into_iter().enumerate() {
                    let [known, not] = ["known", "not"].map(|kind| {
                        let name = format!("{kind}{at}");
                        let mut person = Person::new(&name, "away.test");
                        if web {
                            person.did = format!("did:web:{name}.test");
                        }
                        publish(&world, &person);
                        person
                    });
                    let hosts = match web {
                        true => [&known, &not].map(|who| who.did.replace("did:web:", "")),
                        false => ["plc.directory"; 2].map(str::to_owned),
                    };
                    let is_ill = |ill: Option<Ill>| {
                        for host in &hosts {
                            match ill {
                                Some(ill) => world.make(host, ill),
                                None => world.heal(host),
                            }
                        }
                    };
                    let use_up = if web { use_up_turns } else { use_up };
                    is_ill(None);
                    let good = ask(&here, 900 + at, &ann, &known, json!({}));
                    assert!([200, 400].contains(&good.status), "{}", good.text());
                    here.memory.skip_ms(age);
                    let from = 1 + at;
                    match directory {
                        Directory::Well => {}
                        Directory::NewKey => {
                            for person in [&known, &not] {
                                publish(&world, &person.with_key(Curve::P256, 3));
                            }
                        }
                        Directory::Down => is_ill(Some(Ill::Down)),
                        Directory::Says(status) => is_ill(Some(Ill::Says(status, None))),
                        Directory::UsedUp => use_up(&here, from),
                    }
                    let of_known = four(&world, &here, (from, ask), (&ann, &known), made);
                    if matches!(directory, Directory::UsedUp) {
                        // Time has gone by for the other.
                        here.memory.skip_ms(minutes(5));
                        use_up(&here, from);
                    }
                    let of_not = four(&world, &here, (from, ask), (&ann, &not), made);
                    looked += of_known.len();
                    if of_known != of_not {
                        let short = |all: &[(Whole, usize)]| -> Vec<_> {
                            all.iter()
                                .map(|((status, _, text), cost)| {
                                    (*status, *cost, text.chars().take(150).collect::<String>())
                                })
                                .collect()
                        };
                        wrong.push(format!(
                            "{name}, {directory:?}, age {} min, made {made:?}:\n  known {:?}\n  not   {:?}",
                            age / 60_000,
                            short(&of_known),
                            short(&of_not)
                        ));
                    }
                }
            }
        }
    }
    println!("{looked} answers were held beside another");
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
