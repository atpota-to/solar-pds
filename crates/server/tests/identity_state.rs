//! What a DID has to say for an account to be at a server, which operation is to be followed
//! by one that has it back, and what a look at a DID finds.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod identity_support;

use identity_support::did::{
    HANDLE, HERE, HOUR as HOUR_MICROS, THERE, a_key, away, come_here, did_key, follow, name_key,
    see,
};
use identity_support::{Home, Plc, call, next};
use solarpds_drisl::{Value, from_json};
use solarpds_repo::plc::{self, Service, State};
use solarpds_repo::{PublicKey, SigningKey};
use solarpds_server::identity::{End, Follow, Part, Settling, canonical, to_follow};
use solarpds_server::plc_directory;
use solarpds_store::{By, Here, PowerState, Settled};
use solarpds_testkit::plc::{Answer, How, Ledger, WINDOW_MS, json};
use std::time::Duration;

const HOUR: Duration = Duration::from_secs(3600);
const NAME: &str = "other.example.org";

/// Keys that a server has for an account.
struct Keys {
    signing: PublicKey,
    spaces: PublicKey,
    rotation: Vec<String>,
}

impl Keys {
    fn new() -> Keys {
        Keys {
            signing: a_key(70).public(),
            spaces: a_key(71).public(),
            rotation: vec![did_key(&a_key(72)), did_key(&a_key(73))],
        }
    }

    fn part(&self) -> Part<'_> {
        Part {
            address: "https://New.Example.net/",
            signing: &self.signing,
            spaces: Some(&self.spaces),
            rotation: &self.rotation,
            handle: None,
        }
    }
}

/// What a DID with a few things of its owner's says.
fn some_state() -> State {
    let mut state = State::new(
        vec![did_key(&a_key(1)), did_key(&a_key(2))],
        &a_key(3).public(),
        HANDLE,
        HERE,
    );
    state
        .also_known_as
        .insert(0, "https://me.example.com".into());
    state.also_known_as.push("at://second.example.org".into());
    state
        .verification_methods
        .push(("label".into(), did_key(&a_key(4))));
    state.services.push((
        "chat".into(),
        Service {
            kind: "Chat".into(),
            endpoint: "https://chat.example.com".into(),
        },
    ));
    canonical(&state)
}

#[test]
fn a_part_is_put_in_and_all_else_stays() {
    let (state, keys) = (some_state(), Keys::new());
    let named = |state: &State, name: &str| {
        let mut methods = state.verification_methods.iter();
        methods.find(|(n, _)| n == name).map(|(_, key)| key.clone())
    };
    let wanted = keys.part().put_in(&state);
    assert_eq!(wanted.pds(), Some("https://new.example.net"));
    assert_eq!(wanted.signing_key(), Some(&*keys.signing.to_did_key()));
    assert_eq!(
        named(&wanted, "atproto_kem"),
        Some(keys.spaces.to_did_key())
    );
    assert_eq!(named(&wanted, "label"), named(&state, "label"));
    assert_eq!(wanted.rotation_keys, keys.rotation);
    assert_eq!(wanted.also_known_as, state.also_known_as);
    assert_eq!(wanted.services.len(), 2);
    assert_eq!(canonical(&wanted), wanted);
    keys.part().check(&wanted, &state).unwrap();
    // The same once more changes nothing.
    assert_eq!(keys.part().put_in(&wanted), wanted);

    // A handle comes first, in the place of the one that was. No key is there twice.
    let twice = [&keys.rotation[..], &keys.rotation[..1]].concat();
    let part = Part {
        handle: Some(NAME),
        spaces: None,
        rotation: &twice,
        ..keys.part()
    };
    let other = part.put_in(&wanted);
    assert_eq!(
        other.also_known_as,
        [
            "at://other.example.org",
            "https://me.example.com",
            "at://second.example.org"
        ]
    );
    assert_eq!(other.handle(), Some(NAME));
    assert_eq!(other.rotation_keys, keys.rotation);
    assert_eq!(named(&other, "atproto_kem"), None);
    let second = Part {
        handle: Some("second.example.org"),
        ..keys.part()
    };
    assert_eq!(
        second.put_in(&wanted).also_known_as,
        ["at://second.example.org", "https://me.example.com"]
    );
}

#[test]
fn what_the_old_server_signed_is_checked_and_a_key_that_it_left_in_is_named() {
    let keys = Keys::new();
    let good = keys.part().put_in(&some_state());
    let check = |change: &dyn Fn(&mut State)| {
        let mut state = good.clone();
        change(&mut state);
        keys.part().check(&state, &some_state())
    };
    // The owner's key need not be in it, and the order is not looked at.
    check(&|state| state.rotation_keys.reverse()).unwrap();
    check(&|state| drop(state.rotation_keys.remove(0))).unwrap();
    // Nor need anything else stay that it has now.
    check(&|state| {
        state
            .verification_methods
            .retain(|(name, _)| name != "label")
    })
    .unwrap();
    let extra = did_key(&a_key(9));
    for (why, change) in [
        (
            "does not name this server",
            &(|state: &mut State| state.services.clear()) as &dyn Fn(&mut State),
        ),
        ("does not name this server", &|state| {
            for (_, service) in &mut state.services {
                service.endpoint = THERE.replace("new", "old");
            }
        }),
        // No app would find the account at this one.
        ("not as one that has accounts", &|state| {
            for (_, service) in &mut state.services {
                service.kind = "AtprotoLabeler".into();
            }
        }),
        ("does not name the keys", &|state| {
            name_key(state, &a_key(9).public());
        }),
        ("does not name the keys", &|state| {
            state
                .verification_methods
                .retain(|(name, _)| name != "atproto_kem");
        }),
        // One that it has now, with somebody else's key.
        ("called label", &|state| {
            for (name, key) in &mut state.verification_methods {
                if name == "label" {
                    *key = did_key(&a_key(9));
                }
            }
        }),
        ("this server's rotation key", &|state| {
            state.rotation_keys.pop();
        }),
        (extra.as_str(), &|state| {
            state.rotation_keys.insert(0, did_key(&a_key(9)));
        }),
        (keys.rotation[0].as_str(), &|state| {
            let key = state.rotation_keys[0].clone();
            state.rotation_keys.push(key);
        }),
    ] {
        let said = check(change).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
}

#[test]
fn a_did_web_is_told_what_to_publish_and_where() {
    let (did, keys) = ("did:web:me.example.org", Keys::new());
    let part = Part {
        handle: Some(NAME),
        ..keys.part()
    };
    let parsed = |text: &str| from_json(text.as_bytes()).unwrap();
    let says = |document: &Value| {
        let service = document.get("service");
        let Some(Value::Array(services)) = service else {
            panic!();
        };
        let at = services.iter().find_map(|service| {
            let is_it =
                matches!(service.get("id"), Some(Value::Text(id)) if id.ends_with("#atproto_pds"));
            is_it.then(|| service.get("serviceEndpoint").cloned().unwrap())
        });
        assert_eq!(at, Some(Value::Text("https://new.example.net".into())));
        assert_eq!(
            solarpds_repo::atproto_key(document),
            Some(keys.signing.clone())
        );
        assert_eq!(
            solarpds_repo::document_key(document, "#atproto_kem"),
            Some(keys.spaces.clone())
        );
        services.len()
    };
    // None is there yet.
    let (url, text) = part.document(did, None).unwrap();
    assert_eq!(url, "https://me.example.org/.well-known/did.json");
    let first = parsed(&text);
    assert_eq!(says(&first), 1);
    assert_eq!(first.get("id"), Some(&Value::Text(did.into())));
    assert!(
        text.contains("\n  \"id\": \"did:web:me.example.org\""),
        "{text}"
    );
    // Nobody is told of rotation keys, which such a DID has not got.
    assert!(!text.contains("rotation") && !text.contains(&keys.rotation[1][8..]));

    // One is there, with things of its owner's, written another way than is done here.
    let present = parsed(
        r##"{"@context":["https://www.w3.org/ns/did/v1"],"id":"did:web:me.example.org",
        "note":"say \"[{,:}]\" \\","empty":[],"none":{},
        "alsoKnownAs":["https://me.example.com","at://me.example.org"],
        "verificationMethod":[
          {"id":"#atproto","type":"Multikey","controller":"did:web:me.example.org","publicKeyMultibase":"zOld"},
          {"id":"did:web:me.example.org#mine","type":"Other"}],
        "service":[
          {"id":"did:web:me.example.org#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.example.com"},
          {"id":"#chat","type":"Chat","serviceEndpoint":"https://chat.example.com"}]}"##,
    );
    let (_, text) = part.document(did, Some(&present)).unwrap();
    let document = parsed(&text);
    assert_eq!(says(&document), 2);
    for same in ["@context", "note", "empty", "none", "id"] {
        assert_eq!(document.get(same), present.get(same), "{same}");
    }
    let names = ["at://other.example.org", "https://me.example.com"];
    let names = names.map(|name| Value::Text(name.into()));
    assert_eq!(
        document.get("alsoKnownAs"),
        Some(&Value::Array(names.into()))
    );
    let Some(Value::Array(methods)) = document.get("verificationMethod") else {
        panic!();
    };
    assert_eq!(methods.len(), 3);
    // What is published so is as it should be, and once more is the same.
    let again = part.document(did, Some(&document)).unwrap().1;
    assert_eq!(again, text);
    // Without a key for spaces there, the one that is here goes.
    let without = Part {
        spaces: None,
        ..part
    };
    let (_, text) = without.document(did, Some(&document)).unwrap();
    assert!(!text.contains("atproto_kem"), "{text}");
    // A DID that is no domain has no document that anybody could find.
    assert_eq!(part.document("did:web:example.org:me", None), None);
}

/// A DID in the strict directory, whose operations came so many hours ago.
struct Chain {
    ledger: Ledger,
    did: String,
}

impl Chain {
    /// Each is who signs, the rotation keys that it gives, and how many hours ago it came.
    /// One that gives none ends the DID.
    fn new(ops: &[(&SigningKey, &[&SigningKey], u64)]) -> Chain {
        let mut chain = Chain {
            ledger: Ledger::default(),
            did: String::new(),
        };
        let now = chain.ledger.now_ms();
        for (n, (by, keys, hours)) in ops.iter().enumerate() {
            let log = chain.ledger.log(&chain.did);
            let prev = log.last().map(|op| plc::cid(op).unwrap());
            let rotation = keys.iter().map(|key| did_key(key)).collect();
            let name = format!("n{n}.example.org");
            let state = State::new(rotation, &a_key(3).public(), &name, HERE);
            let op = match &prev {
                Some(prev) if keys.is_empty() => plc::tombstone(prev),
                _ => state.operation(prev.as_ref()),
            };
            let op = plc::sign(&op, by).unwrap();
            if n == 0 {
                chain.did = plc::did_for_genesis(&op).unwrap();
            }
            let came = now - hours * 3_600_000;
            chain.ledger.take_at(&chain.did, &op, came).unwrap();
        }
        chain
    }

    /// What is to be followed by one that this key signs, and whether the directory takes
    /// such a one. If none is to be, it takes none, whichever it follows.
    fn follow(&self, by: &SigningKey, not_after: Option<usize>) -> Option<Follow> {
        let log = self.ledger.log(&self.did);
        let seen = see(&self.did, &log);
        let now = self.ledger.now_ms();
        let ages: Vec<_> = self
            .ledger
            .audit(&self.did)
            .map(|taken| (taken.cid, Duration::from_millis(now - taken.came_ms)))
            .collect();
        let links = seen.chain.links();
        let not_after = not_after.map(|at| &links[at].cid);
        let found = to_follow(&log, links, &ages, &did_key(by), not_after);
        let is_taken = |after: usize| {
            let mut state = State::new(vec![did_key(by)], &a_key(5).public(), NAME, THERE);
            state.also_known_as.push("https://me.example.com".into());
            let op = follow(&log[..=after], by, &state);
            self.ledger.clone().take(&self.did, &op).is_ok()
        };
        match &found {
            Some(follow) => {
                assert!(is_taken(follow.after));
                assert_eq!(follow.after + 1 + follow.undone, log.len());
            }
            None if not_after.is_none() => assert!(!(0..log.len()).any(is_taken)),
            None => {}
        }
        // Without word of when they came nothing is undone.
        let without = to_follow(&log, links, &[], &did_key(by), not_after);
        assert!(without.is_none_or(|follow| follow.undone == 0));
        found
    }
}

#[test]
fn what_is_to_be_followed_is_taken_by_the_directory_and_can_be_undone_by_as_few_as_can_be() {
    let (r0, r, s, low) = (&a_key(20), &a_key(21), &a_key(22), &a_key(23));
    let found = |after, undone, above: &[&SigningKey]| {
        Some(Follow {
            after,
            undone,
            above: above.iter().map(|key| did_key(key)).collect(),
        })
    };
    // The owner has put a key above ours since: ours follows the last, which lists it.
    let chain = Chain::new(&[(s, &[s], 2000), (s, &[r, s], 1000)]);
    assert_eq!(chain.follow(s, None), found(1, 0, &[r]));
    // The same for a second key of the owner's.
    let chain = Chain::new(&[(s, &[r, s], 9000), (s, &[r0, r, s], 8000)]);
    assert_eq!(chain.follow(r, None), found(1, 0, &[r0]));
    // Ours was stolen a day ago, and the owner's was thrown out with it.
    let chain = Chain::new(&[(s, &[r, s], 2000), (s, &[low], 24)]);
    assert_eq!(chain.follow(r, None), found(0, 1, &[]));
    assert_eq!(chain.follow(s, None), None);
    // Whoever has it has done more since. It is the first of that that counts.
    let chain = Chain::new(&[(s, &[r, s], 2000), (s, &[low], 71), (low, &[low, r], 1)]);
    assert_eq!(chain.follow(r, None), found(0, 2, &[]));
    // Four days ago it is too late, but where it is listed it can still follow.
    let chain = Chain::new(&[(s, &[r, s], 2000), (s, &[low], 96), (low, &[low, r], 1)]);
    assert_eq!(chain.follow(r, None), found(2, 0, &[low]));
    let chain = Chain::new(&[(s, &[r, s], 2000), (s, &[low], 96)]);
    assert_eq!(chain.follow(r, None), None);
    // The last in which it is the first, and not one before.
    let chain = Chain::new(&[(s, &[r, s], 2000), (s, &[r, s], 60), (s, &[r, s], 50)]);
    assert_eq!(chain.follow(r, None), found(2, 0, &[]));
    // One that ended the DID is undone like any other.
    let chain = Chain::new(&[(s, &[r, s], 2000), (s, &[], 5)]);
    assert_eq!(chain.follow(r, None), found(0, 1, &[]));
    assert_eq!(chain.follow(s, None), None);
    // Its own operation nobody undoes with the same key.
    let chain = Chain::new(&[(s, &[r, s], 2000), (r, &[low], 5)]);
    assert_eq!(chain.follow(r, None), None);
    assert_eq!(chain.follow(&a_key(9), None), None);
    // It takes the place of one that follows the first: then it follows no later one.
    let chain = Chain::new(&[(s, &[r, s, low], 2000), (low, &[r, s, low], 5)]);
    assert_eq!(chain.follow(r, None), found(1, 0, &[]));
    assert_eq!(chain.follow(r, Some(0)), found(0, 1, &[]));
    let chain = Chain::new(&[(s, &[r, s, low], 2000), (low, &[r, s, low], 100)]);
    assert_eq!(chain.follow(r, Some(0)), None);
}

#[test]
fn an_operation_is_as_old_as_the_directory_says_and_not_this_machine() {
    let home = Home::new("state-ages");
    home.go_on(HOUR * 5);
    home.by_others(&home.owner, |state| call(state, NAME));
    home.by_others(&home.owner, away);
    home.go_on(HOUR * 80);
    let url = &home.plc.directory.url;
    let ages = plc_directory::ages(url, &home.did, None).unwrap();
    let hours: Vec<u64> = ages.iter().map(|(_, age)| age.as_secs() / 3600).collect();
    assert_eq!(hours, [85, 80, 80]);
    assert_eq!(ages[2].0, plc::cid(&home.log()[2]).unwrap());
    // One that does not say what time it is says nothing of an age.
    home.plc.twist(|_, _| How::Says(Answer::json(200, "[]")));
    assert_eq!(plc_directory::ages(url, &home.did, None).unwrap(), []);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bare = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        solarpds_testkit::plc::Asked::read(&mut stream).unwrap();
        Answer::json(200, "[]").send(&mut stream);
    });
    let why = plc_directory::ages(&bare, &home.did, None).unwrap_err();
    assert!(why.contains("what time it is"), "{why}");
    assert_eq!(WINDOW_MS, 72 * 3_600_000);
}

/// What a look finds.
fn look(home: &Home) -> Option<String> {
    let look = home.with(|s| s.look(&home.did, HERE)).unwrap();
    let known = home.store.known(&home.did).unwrap();
    assert_eq!(known.found, look.found);
    // Of a DID without an account nothing is kept but what is to be seen to.
    let is_kept = home.before().account != Here::No || look.found.is_some();
    assert_eq!(known.looked, is_kept.then(|| home.now.get()));
    look.found
}

#[track_caller]
fn finds(home: &Home, what: &str) {
    let found = look(home).unwrap();
    assert!(found.contains(what), "{found}");
    assert!(!found.contains('\n'));
    // The same the next day: nobody may have seen it.
    home.now.set(home.now.get() + 24 * HOUR_MICROS);
    assert_eq!(look(home), Some(found));
}

#[test]
fn a_look_says_what_somebody_has_to_see_to() {
    let home = Home::new("state-look");
    assert_eq!(look(&home), None);
    // Its handle was changed by a tool of the owner's, or by somebody else.
    home.by_others(&home.owner, |state| call(state, NAME));
    finds(&home, "knows nothing of");
    home.post().unwrap();
    // It is with another server.
    home.by_others(&home.ours, away);
    finds(&home, "solarpds recover");
    let found = look(&home).unwrap();
    assert!(
        found.contains(THERE) && found.contains("solarpds deactivate"),
        "{found}"
    );
    assert!(
        home.post()
            .unwrap_err()
            .to_string()
            .contains("another server")
    );
    // The owner has done as was said.
    home.store.deactivate(&home.did, home.now.get()).unwrap();
    assert_eq!(look(&home), None);
}

/// Whoever changes the address along with the keys, or gives the DID back after it was away, or
/// changes something else later, does not hide with it that the keys are others. The owner has
/// 72 hours in which that can be undone.
#[test]
fn a_look_goes_on_telling_of_other_rotation_keys_whatever_else_is_changed() {
    let other_keys = "it has other rotation keys than before";
    let theirs = did_key(&a_key(42));
    let home = Home::new("state-look-keys");
    assert_eq!(look(&home), None);
    home.by_others(&home.ours, |state| {
        state.rotation_keys.insert(0, theirs.clone());
        state.services[0].1.endpoint = "https://evil.example.com".into();
    });
    finds(&home, other_keys);
    assert!(
        look(&home)
            .unwrap()
            .contains("solarpds plc change --hostname")
    );
    home.by_others(&home.ours, |state| {
        state.services[0].1.endpoint = HERE.into();
    });
    finds(&home, other_keys);
    // Nor does what is done from here without a word about the keys.
    home.with(|s| {
        s.carry_out(&home.did, By::SpacesOn, &mut |now| {
            let mut state = now.state.clone().unwrap();
            call(&mut state, NAME);
            Ok(Some(follow(&now.log, &home.ours, &state)))
        })
    })
    .unwrap();
    finds(&home, other_keys);
    // Whoever changes the DID with `plc change` was asked whether they are as they should be.
    home.with(|s| {
        s.carry_out(&home.did, By::PlcChange, &mut |now| {
            let mut state = now.state.clone().unwrap();
            call(&mut state, "third.example.org");
            Ok(Some(follow(&now.log, &home.ours, &state)))
        })
    })
    .unwrap();
    assert_eq!(look(&home), None);

    // Taken away and given back, while the account is active here.
    let home = Home::new("state-look-given-back");
    assert_eq!(look(&home), None);
    let was = home.state_now();
    home.by_others(&home.ours, away);
    finds(&home, "names another key");
    home.by_others(&home.ours, |state| {
        *state = was;
        state.rotation_keys[0] = theirs.clone();
    });
    finds(&home, other_keys);
}

/// Whoever has a rotation key can write what the directory takes and hardly anybody writes.
/// That must not leave this server without an answer of what became of the DID.
#[test]
fn an_operation_that_is_written_oddly_does_not_hide_what_was_done() {
    let home = Home::new("state-look-odd");
    assert_eq!(look(&home), None);
    home.by_others(&home.owner, |state| {
        away(state);
        state.verification_methods = vec![("$link".into(), did_key(&a_key(41)))];
    });
    finds(&home, "solarpds recover");

    // A text that has no form in UTF-8 is hashed as the one with the mark that stands for it.
    home.by_others(&home.owner, |state| {
        state.also_known_as = vec!["at://\u{fffd}".into()];
    });
    let said = json(&Value::Array(home.log()));
    let odd = String::from_utf8(said)
        .unwrap()
        .replace('\u{fffd}', "\\udfff");
    assert!(odd.contains("udfff"));
    home.plc
        .twist(move |_, _| How::Says(Answer::json(200, odd.clone())));
    finds(&home, "solarpds recover");
}

/// A command reads the DID before the daily look does, and from then on it is known as it is.
/// So the command writes down what the look would have found, and the look goes on saying it.
#[test]
fn what_somebody_else_changed_is_found_by_whichever_reads_the_did_first() {
    let home = Home::new("state-look-first");
    assert_eq!(look(&home), None);
    home.by_others(&home.owner, |state| state.rotation_keys.truncate(1));
    home.with(|s| s.ready(&home.did)).unwrap();
    let known = home.store.known(&home.did).unwrap();
    let words = "knows nothing of, and it has other rotation keys than before";
    assert!(known.found.unwrap().contains(words));
    finds(&home, words);
    // What was sent from here is no news to anybody.
    home.with(|s| {
        s.carry_out(&home.did, By::PlcChange, &mut |now| {
            let is_done = now.seen.handle.as_deref() == Some(NAME);
            Ok((!is_done).then(|| {
                let mut state = now.state.clone().unwrap();
                call(&mut state, NAME);
                follow(&now.log, &home.owner, &state)
            }))
        })
    })
    .unwrap();
    home.with(|s| s.ready(&home.did)).unwrap();
    assert_eq!(home.store.known(&home.did).unwrap().found, None);
}

#[test]
fn a_look_tells_a_server_with_another_name_from_an_account_that_was_taken() {
    let home = Home::new("state-look-name");
    home.by_others(&home.owner, |state| {
        state.services[0].1.endpoint = "https://old.example.com".into();
    });
    finds(&home, "solarpds plc change --hostname");
    home.post().unwrap();
    // It says that for as long as it is so, and is active here all the same.
    home.store.deactivate(&home.did, home.now.get()).unwrap();
    finds(&home, "solarpds activate");
}

#[test]
fn a_look_says_that_a_did_was_ended() {
    let home = Home::new("state-look-ended");
    let prev = plc::cid(home.log().last().unwrap()).unwrap();
    let end = plc::sign(&plc::tombstone(&prev), &home.ours).unwrap();
    home.plc.directory.take(&home.did, &end);
    finds(&home, "has been ended");
    assert!(home.post().is_err());
}

/// A server that wakes looks before it takes writes, and may have been cut off right after new
/// keys were sent: that these are not in use here yet is nobody's theft.
#[test]
fn what_was_sent_from_here_is_no_alarm_while_writes_are_closed() {
    let home = Home::new("state-look-dawn");
    assert_eq!(look(&home), None);
    let keys = home.store.next_keys_or_new(&home.did).unwrap();
    let op = next(&home.plc.directory, &home.did, &home.ours, |state| {
        name_key(state, &keys.signing.public());
        state.rotation_keys[1] = did_key(&a_key(43));
    });
    home.with(|s| s.keep(&*s.seen(&home.did)?, &op, By::PlcChange))
        .unwrap();
    home.plc.directory.take(&home.did, &op);
    home.store
        .set_power(PowerState::Waking, None, home.now.get())
        .unwrap();
    assert_eq!(look(&home), None);
    // What somebody else does on top of it is.
    home.by_others(&home.owner, away);
    finds(&home, "names another key");
}

#[test]
fn only_an_answer_counts_as_a_look() {
    let home = Home::new("state-look-none");
    home.plc.twist(|_, _| How::Says(Answer::timeout()));
    home.with(|s| s.look(&home.did, HERE)).unwrap_err();
    let known = home.store.known(&home.did).unwrap();
    assert_eq!((known.looked, known.chain), (None, None));
}

/// Something that is on its way and was not sent.
fn on_its_way(home: &Home, change: impl Fn(&mut State)) {
    let op = next(&home.plc.directory, &home.did, &home.ours, change);
    home.with(|s| {
        let now = s.seen(&home.did).unwrap();
        s.keep(&now, &op, By::PlcChange).unwrap();
    });
}

#[test]
fn a_look_settles_first_and_what_was_sent_from_here_is_not_somebody_elses() {
    let home = Home::new("state-look-settles");
    assert_eq!(look(&home), None);
    let with = |act: &dyn Fn(&Settling<'_>)| home.with(|s| act(s));
    // It landed, and nobody was there to see it.
    on_its_way(&home, |state| call(state, NAME));
    let op = Value::decode(home.before().operation.unwrap().signed.bytes()).unwrap();
    with(&|s| {
        let look = s.look(&home.did, HERE).unwrap();
        let (_, settled, told) = look.settled.unwrap();
        assert_eq!((settled, look.found), (Settled::Waits, None));
        assert!(told.contains("The same command goes on with it"), "{told}");
    });
    home.plc.directory.take(&home.did, &op);
    with(&|s| {
        let look = s.look(&home.did, HERE).unwrap();
        assert!(matches!(look.settled.unwrap().1, Settled::Landed(_)));
        assert_eq!(look.found, None);
    });
    assert_eq!(home.account().handle.as_deref(), Some(NAME));

    // It was taken back, and the answer to that was lost.
    on_its_way(&home, |state| call(state, "third.example.org"));
    home.plc.twist(|_, asked| match asked.is_post() {
        true => How::DoesAndSays(Answer::timeout()),
        false => How::HangsUp,
    });
    let was = home.log().len();
    let kept = home.before().operation.unwrap();
    let back = home.with(|s| s.take_back(&home.did, true, None, false));
    assert!(
        back.is_err(),
        "nothing is taken back of what cannot be read"
    );
    let log = home.log();
    home.plc.twist(move |_, asked| match asked.is_post() {
        true => How::DoesAndSays(Answer::timeout()),
        false => How::Says(Answer::json(
            200,
            solarpds_testkit::plc::json(&Value::Array(log.clone())),
        )),
    });
    let back = home.with(|s| s.take_back(&home.did, true, None, false));
    assert!(matches!(back, Ok(End::Stays(_))));
    home.plc.usual();
    assert_eq!(home.log().len(), was + 1);
    with(&|s| {
        let look = s.look(&home.did, HERE).unwrap();
        assert!(matches!(look.settled.unwrap().1, Settled::Dead { .. }));
        assert_eq!(look.found, None);
    });
    assert_eq!(kept.signed.prev(), &plc::cid(&home.log()[was - 1]).unwrap());

    // Somebody with the same key has done something else in that very place.
    on_its_way(&home, |state| call(state, "third.example.org"));
    home.by_others(&home.ours, |state| call(state, "fourth.example.org"));
    with(&|s| {
        let look = s.look(&home.did, HERE).unwrap();
        assert!(matches!(look.settled.unwrap().1, Settled::Dead { .. }));
        assert!(look.found.unwrap().contains("knows nothing of"));
    });
}

#[test]
fn an_account_that_is_coming_in_or_has_left_is_nobodys_worry() {
    let plc = Plc::start();
    let home = Home::elsewhere("state-look-in", &plc);
    assert_eq!(look(&home), None);
    let keys = home.store.next_keys_or_new(&home.did).unwrap();
    home.store
        .create_account_with_kem(&home.did, &keys.signing, &keys.kem, home.now.get())
        .unwrap();
    home.store.deactivate(&home.did, home.now.get()).unwrap();
    assert_eq!(look(&home), None);
    // It has come, and nobody has said so here.
    let signing = home.before().signing.unwrap();
    home.by_others(&a_key(40), |state| come_here(state, &signing, &home.ours));
    finds(&home, "solarpds activate");
    // What brought it is no news to its owner either, and what is done to it later is.
    home.with(|s| s.activate(&home.did, HERE)).unwrap();
    assert_eq!(look(&home), None);
    home.by_others(&home.owner, |state| state.rotation_keys.truncate(1));
    finds(&home, "other rotation keys than before");
}

#[test]
fn of_a_deleted_account_it_is_asked_only_whether_its_did_names_this_server() {
    let home = Home::new("state-look-deleted");
    home.by_others(&home.owner, away);
    home.store.deactivate(&home.did, home.now.get()).unwrap();
    home.store
        .delete_account(&home.before(), false, home.now.get())
        .unwrap();
    home.store.clear_deleted().unwrap();
    assert_eq!(look(&home), None);
    home.by_others(&home.owner, |state| {
        state.services[0].1.endpoint = HERE.into()
    });
    finds(&home, "deleted here: solarpds recover");
    home.by_others(&home.owner, away);
    assert_eq!(look(&home), None);
}

#[test]
fn nothing_is_said_of_the_address_where_nobody_knows_this_servers() {
    let home = Home::new("state-look-no-address");
    assert_eq!(home.with(|s| s.look(&home.did, "")).unwrap().found, None);
    home.by_others(&home.owner, |state| {
        state.services[0].1.endpoint = "https://old.example.com".into();
    });
    let look = home.with(|s| s.look(&home.did, "")).unwrap();
    // But that somebody else changed it is.
    assert!(look.found.unwrap().contains("knows nothing of"));
}
