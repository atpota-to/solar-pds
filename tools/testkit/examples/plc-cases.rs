//! What the PLC directory of the tests says to many requests, for
//! `tests/oracles/reference-ts/plc-replay.mjs` to put to the reference directory.
//! `tools/compare-plc.sh` runs both.
//!
//! Prints a JSON array. Each request has how far the clock is ahead when it is made, and
//! what was answered. Half of it is forty identities, each with a random history of good
//! operations and bad ones; the rest is every way that an operation can be put together
//! wrongly. The same seed, which can be given, makes the same history.

use serde_json::{Value as Json, json};
use solarpds_drisl::{Cid, Value, from_plain_json as from_json};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_testkit::Rng;
use solarpds_testkit::plc::{Ledger, in_base58, json as sent};
use std::time::Duration;

/// Everything that was asked, and what it was asked of.
#[derive(Default)]
struct Asked {
    ledger: Ledger,
    ahead: Duration,
    all: Vec<Json>,
}

impl Asked {
    fn ask(&mut self, method: &str, path: &str, body: &str) -> u16 {
        let answer = self.ledger.answer(method, path, body.as_bytes());
        self.all.push(json!({
            "aheadMs": u64::try_from(self.ahead.as_millis()).unwrap(),
            "method": method,
            "path": path,
            "body": body,
            "status": answer.status,
            "kind": answer.kind,
            "answer": String::from_utf8(answer.body).unwrap(),
        }));
        answer.status
    }

    fn post(&mut self, did: &str, op: &Value) -> bool {
        let body = String::from_utf8(sent(op)).unwrap();
        self.ask("POST", &format!("/{did}"), &body) == 200
    }

    /// Everything there is to read of a DID.
    fn read(&mut self, did: &str) {
        for what in ["", "/data", "/log", "/log/last", "/log/audit"] {
            self.ask("GET", &format!("/{did}{what}"), "");
        }
    }

    fn go_on(&mut self, by: Duration) {
        self.ledger.go_on(by);
        self.ahead += by;
    }
}

fn key(n: u8) -> SigningKey {
    let curve = if n.is_multiple_of(2) {
        Curve::K256
    } else {
        Curve::P256
    };
    SigningKey::from_bytes(curve, &[n + 1; 32]).unwrap()
}

fn state(keys: &[u8], n: usize) -> State {
    let keys = keys.iter().map(|k| key(*k).public().to_did_key()).collect();
    let pds = format!("https://pds{n}.example.com");
    State::new(keys, &key(7).public(), "someone.example.com", &pds)
}

/// One of these, by chance.
fn one<T: Clone>(rng: &mut Rng, of: &[T]) -> T {
    of[rng.index(of.len())].clone()
}

/// So many of the first seven keys, each once, in an order of chance.
fn some_keys(rng: &mut Rng, count: usize) -> Vec<u8> {
    let mut left: Vec<u8> = (0..7).collect();
    (0..count)
        .map(|_| left.remove(rng.index(left.len())))
        .collect()
}

/// One identity from its first operation on, by chance.
fn history(which: usize, rng: &mut Rng, asked: &mut Asked) {
    let count = 1 + rng.index(5);
    let keys = some_keys(rng, count);
    let genesis = state(&keys, 1000 * which).operation(None);
    let genesis = plc::sign(&genesis, &key(one(rng, &keys))).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    asked.read(&did);
    assert!(asked.post(&did, &genesis));
    // What was taken, with the keys it names.
    let mut taken = vec![(genesis, keys)];
    for n in 1..=16 {
        let hours = one(rng, &[0, 0, 0, 0, 1, 1, 30, 71, 73, 200]);
        asked.go_on(Duration::from_secs(hours * 60 * 60));
        if rng.below(8) == 0 {
            let (again, _) = one(rng, &taken);
            assert!(!asked.post(&did, &again), "the same was taken twice");
            continue;
        }
        let last = asked.ledger.log(&did).pop().unwrap();
        let (before, its) = match rng.below(5) {
            0 | 1 => taken.iter().find(|(op, _)| *op == last).unwrap().clone(),
            _ => one(rng, &taken),
        };
        let prev = match rng.below(20) {
            0 => None,
            1 => plc::cid(&plc::sign(&state(&[6], n).operation(None), &key(6)).unwrap()),
            _ => plc::cid(&before),
        };
        let count = match rng.below(20) {
            0 => 0,
            1 => 6,
            _ => 1 + rng.index(5),
        };
        let names = some_keys(rng, count);
        let op = match (rng.below(12), &prev) {
            (0, Some(prev)) => plc::tombstone(prev),
            _ => state(&names, n).operation(prev.as_ref()),
        };
        let by = match (rng.below(6), its.is_empty()) {
            (0, _) | (_, true) => one(rng, &[0, 1, 2, 3, 4, 5, 6]),
            // Lower keys go on and higher ones undo, as whoever has them would.
            (1..=3, _) if plc::cid(&before) == plc::cid(&last) => its[its.len() - 1],
            (1..=3, _) => its[0],
            _ => one(rng, &its),
        };
        let op = plc::sign(&op, &key(by)).unwrap();
        if asked.post(&did, &op) {
            taken.push((op, names));
        }
        asked.ask("GET", &format!("/{did}/log"), "");
    }
    asked.read(&did);
}

/// A DID that begins as those of the first days do. Such an operation is not taken any
/// more, and is put into both directories.
fn first_days(asked: &mut Asked) {
    let named = |n: u8| json!(key(n).public().to_did_key());
    let op = json!({
        "type": "create",
        "signingKey": named(1),
        "recoveryKey": named(0),
        "handle": "early.example.com",
        "service": "pds.example.com",
        "prev": null,
    });
    let op = from_json(op.to_string().as_bytes()).unwrap();
    let op = plc::sign(&op, &key(1)).unwrap();
    let did = plc::did_for_genesis(&op).unwrap();
    asked.post(&did, &op);
    asked.ledger.begin_as_in_the_first_days(&did, &op);
    asked
        .all
        .push(json!({"begins": did, "op": serde_json::from_slice::<Json>(&sent(&op)).unwrap()}));
    asked.read(&did);
    let next = |by: u8| {
        let op = state(&[0, 1], 500).operation(plc::cid(&op).as_ref());
        plc::sign(&op, &key(by)).unwrap()
    };
    // The recovery key ranks above the one that it signs with.
    assert!(!asked.post(&did, &next(2)));
    assert!(asked.post(&did, &next(1)));
    assert!(!asked.post(&did, &next(1)));
    assert!(asked.post(&did, &next(0)));
    asked.read(&did);
}

/// A change to an operation before it is signed, or after.
type Change = fn(&mut Json);

/// Every way to put one together wrongly that was thought of, each as a first operation
/// and as one that follows.
fn malformed(asked: &mut Asked) {
    let before: &[Change] = &[
        |_| (),
        |op| op["more"] = json!("of it"),
        |op| op["prev"] = json!("not a CID"),
        |op| op["prev"] = json!(""),
        |op| op["prev"] = json!(5),
        |op| drop(op.as_object_mut().unwrap().remove("prev")),
        |op| drop(op.as_object_mut().unwrap().remove("type")),
        |op| drop(op.as_object_mut().unwrap().remove("services")),
        |op| drop(op.as_object_mut().unwrap().remove("alsoKnownAs")),
        |op| drop(op.as_object_mut().unwrap().remove("rotationKeys")),
        |op| drop(op.as_object_mut().unwrap().remove("verificationMethods")),
        |op| op["type"] = json!("create"),
        |op| op["type"] = json!("plc_tombstone"),
        |op| op["type"] = json!("something"),
        |op| op["services"] = json!({}),
        |op| op["services"] = json!([]),
        |op| op["services"]["atproto_pds"]["endpoint"] = json!(""),
        |op| op["services"]["atproto_pds"]["endpoint"] = json!(null),
        |op| op["services"]["atproto_pds"]["more"] = json!(true),
        |op| op["services"]["another"] = json!({"type": "Another", "endpoint": "nowhere"}),
        |op| op["alsoKnownAs"] = json!([]),
        |op| op["alsoKnownAs"] = json!(["at://one", "https://two", "at://one"]),
        |op| op["alsoKnownAs"] = json!([5]),
        |op| op["verificationMethods"] = json!({}),
        |op| {
            op["verificationMethods"]["other"] =
                json!("did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK")
        },
        |op| op["verificationMethods"]["other"] = json!("a key"),
        // What is something of its own in atproto's JSON is a name as any other here.
        |op| op["verificationMethods"] = json!({"$link": op["rotationKeys"][0]}),
        |op| op["verificationMethods"] = json!({"$bytes": op["rotationKeys"][0]}),
        |op| op["services"] = json!({"$link": {"type": "Another", "endpoint": "nowhere"}}),
        // The one before in other ways to write a CID.
        |op| {
            if let Some(prev) = op["prev"].as_str() {
                op["prev"] = json!(in_base58(&Cid::parse(prev).unwrap()));
            }
        },
        |op| {
            if let Some(prev) = op["prev"].as_str() {
                op["prev"] = json!(format!("{prev}="));
            }
        },
        |op| op["rotationKeys"] = json!([]),
        |op| {
            op["rotationKeys"] = json!("did:key:zQ3shXjHeiBuRCKmM36cuYnm7YEMzhGnCmCyW92sRJ9pribSF")
        },
        |op| {
            op["rotationKeys"]
                .as_array_mut()
                .unwrap()
                .push(json!("a key"))
        },
        |op| {
            op["rotationKeys"].as_array_mut().unwrap().push(json!(
                "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"
            ))
        },
        |op| {
            // The same key twice.
            let keys = op["rotationKeys"].as_array_mut().unwrap();
            keys.push(keys[0].clone());
        },
    ];
    let after: &[Change] = &[
        |op| drop(op.as_object_mut().unwrap().remove("sig")),
        |op| op["sig"] = json!(""),
        |op| op["sig"] = json!(5),
        |op| op["sig"] = json!("not base64 at all"),
        |op| op["sig"] = json!("c2hvcnQ"),
        |op| op["sig"] = json!("A".repeat(86)),
        |op| op["sig"] = json!(op["sig"].as_str().unwrap()[..80]),
        |op| op["alsoKnownAs"] = json!(["at://changed.example.com"]),
        |op| *op = json!([op]),
        |op| *op = json!({}),
    ];
    let read = |op: &Json| from_json(op.to_string().as_bytes()).unwrap();
    let written = |op: &Value| serde_json::from_slice::<Json>(&sent(op)).unwrap();
    let changes = before.iter().map(|change| (change, true));
    let changes = changes.chain(after.iter().map(|change| (change, false)));
    for (n, (change, is_before)) in changes.enumerate() {
        let made = |unsigned: Value| {
            let mut op = written(&unsigned);
            if is_before {
                change(&mut op);
            }
            let mut op = written(&plc::sign(&read(&op), &key(0)).unwrap());
            if !is_before {
                change(&mut op);
            }
            op.to_string()
        };
        // As a first one, for the DID that it makes.
        let first = made(state(&[0, 1], 100 + n).operation(None));
        let did = plc::did_for_genesis(&from_json(first.as_bytes()).unwrap());
        let did = did.unwrap_or_else(|| format!("did:plc:{}", "a".repeat(24)));
        asked.ask("POST", &format!("/{did}"), &first);
        asked.read(&did);
        // As a second, after a good first one.
        let genesis = state(&[0, 1], 200 + n).operation(None);
        let genesis = plc::sign(&genesis, &key(0)).unwrap();
        let did = plc::did_for_genesis(&genesis).unwrap();
        assert!(asked.post(&did, &genesis));
        let second = made(state(&[1], 300 + n).operation(plc::cid(&genesis).as_ref()));
        asked.ask("POST", &format!("/{did}"), &second);
        asked.read(&did);
    }

    // For another DID than it makes, and for what is none.
    let genesis = plc::sign(&state(&[0], 400).operation(None), &key(0)).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    for did in [
        "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
        "did:plc:short",
        &did[..31],
        &format!("{did}a"),
        "did:web:example.com",
        "did:web:a.longer.name.example.com",
        "nothing",
    ] {
        asked.post(did, &genesis);
        asked.read(did);
    }
    // More of the hash than is usual makes a DID there.
    let tombstone = plc::sign(&plc::tombstone(&plc::cid(&genesis).unwrap()), &key(0)).unwrap();
    asked.post(&did, &tombstone);
    assert!(asked.post(&did, &genesis));
    assert!(asked.post(&did, &tombstone));
    asked.post(&did, &tombstone);
    asked.read(&did);
}

fn main() {
    let seed = std::env::args().nth(1).map_or(1, |n| n.parse().unwrap());
    let mut rng = Rng::new(seed);
    let mut asked = Asked::default();
    for which in 1..=40 {
        history(which, &mut rng, &mut asked);
    }
    first_days(&mut asked);
    malformed(&mut asked);
    println!("{}", Json::Array(asked.all));
}
