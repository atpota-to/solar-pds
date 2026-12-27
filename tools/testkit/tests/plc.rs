//! The PLC directory of the tests: what it takes and what it refuses, with the words of
//! the reference directory, `@did-plc/server`. `tools/compare-plc.sh` holds that they are
//! its words, by asking both.

use serde_json::{Value as Json, json};
use solarpds_drisl::{Value, from_json, from_plain_json};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_testkit::plc::{
    Answer, Directory, How, Ledger, Refusal, WINDOW_MS, in_base58, json as sent,
};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const HOUR: Duration = Duration::from_secs(60 * 60);
const MISORDERED: &str = "Operations not correctly ordered";

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap()
}

/// What a DID is with these rotation keys, the first of which ranks highest.
fn state(keys: &[u8], pds: &str) -> State {
    let keys = keys.iter().map(|n| key(*n).public().to_did_key()).collect();
    State::new(keys, &key(99).public(), "alice.example.com", pds)
}

/// An operation that has a DID be this, after that one, signed with a key.
fn after(prev: &Value, state: &State, by: u8) -> Value {
    plc::sign(&state.operation(plc::cid(prev).as_ref()), &key(by)).unwrap()
}

/// A DID with the rotation keys 1, 2 and 3, in a directory that has nothing else.
fn begun() -> (Ledger, String, Value) {
    let genesis = plc::sign(&state(&[1, 2, 3], "one").operation(None), &key(1)).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let mut ledger = Ledger::default();
    ledger.take(&did, &genesis).unwrap();
    (ledger, did, genesis)
}

/// Holds that an operation is refused with a 400 and this message, and that nothing has
/// changed.
#[track_caller]
fn refused(ledger: &mut Ledger, did: &str, op: &Value, why: &str) {
    let before = ledger.all().to_vec();
    let refusal = ledger.take(did, op).unwrap_err();
    assert_eq!((refusal.status, refusal.message.as_str()), (400, why));
    assert_eq!(ledger.all(), before);
}

fn text(op: &Value) -> String {
    String::from_utf8(sent(op)).unwrap()
}

/// What is said of one that is signed by none who may sign it.
fn not_signed(op: &Value) -> String {
    format!("Invalid signature on op: {}", text(op))
}

/// The same operation with a field changed, and the signature it had.
fn changed(op: &Value, field: &str, to: &Json) -> Value {
    let mut op: Json = serde_json::from_slice(&sent(op)).unwrap();
    op[field] = to.clone();
    from_json(op.to_string().as_bytes()).unwrap()
}

/// The reference reads an operation as plain JSON and a CID in more ways than one. Whoever
/// means harm can send what is written so, and it has to be there for the tests as well.
#[test]
fn an_operation_that_is_written_oddly_is_taken() {
    let (mut ledger, did, genesis) = begun();
    let odd = |change: fn(&mut Json)| {
        let op = state(&[2], "two").operation(plc::cid(&genesis).as_ref());
        let mut op: Json = serde_json::from_slice(&sent(&op)).unwrap();
        change(&mut op);
        let op = from_plain_json(op.to_string().as_bytes()).unwrap();
        plc::sign(&op, &key(3)).unwrap()
    };
    let cid = plc::cid(&genesis).unwrap();
    let base58 = in_base58(&cid);
    assert!(base58.starts_with("zdpu") && base58.len() == 49, "{base58}");
    let written = plc::sign(&changed(&genesis, "prev", &json!(base58)), &key(3)).unwrap();
    let link = odd(|op| op["services"]["$link"] = json!({"type": "Any", "endpoint": "x"}));
    let bytes = odd(|op| {
        op["verificationMethods"] = json!({"$bytes": op["rotationKeys"][0]});
    });
    for op in [written, link, bytes] {
        let mut ledger = ledger.clone();
        let answer = ledger.answer("POST", &format!("/{did}"), &sent(&op));
        assert_eq!(answer.status, 200, "{}", text(&op));
        assert_eq!(ledger.log(&did), [genesis.clone(), op]);
    }
    // Half of a pair is what stands for it in UTF-8, and is signed as that.
    let half = odd(|op| op["alsoKnownAs"] = json!(["at://\u{fffd}"]));
    let body = text(&half).replace('\u{fffd}', "\\ud83d");
    let answer = ledger.answer("POST", &format!("/{did}"), body.as_bytes());
    assert_eq!(answer.status, 200, "{body}");
}

/// Whether each operation that was ever taken for a DID is undone.
fn undone(ledger: &Ledger, did: &str) -> Vec<bool> {
    ledger.audit(did).map(|there| there.nullified).collect()
}

#[test]
fn a_first_operation_makes_the_did_that_its_hash_is() {
    let mut ledger = Ledger::default();
    let genesis = plc::sign(&state(&[1, 2], "one").operation(None), &key(2)).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();

    let other = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    let refusal = ledger.take(other, &genesis).unwrap_err();
    let begins = format!("Hash of genesis operation does not match DID identifier: {did}");
    assert_eq!(refusal.status, 400);
    assert!(refusal.message.starts_with(&begins), "{}", refusal.message);
    // It says all of the hash and not only the part that a DID has.
    assert_eq!(refusal.message.len(), begins.len() + 28);

    let by_another = plc::sign(&state(&[1, 2], "one").operation(None), &key(3)).unwrap();
    let its = plc::did_for_genesis(&by_another).unwrap();
    refused(&mut ledger, &its, &by_another, &not_signed(&by_another));

    let follows = after(&genesis, &state(&[1], "one"), 1);
    let its = plc::did_for_genesis(&follows).unwrap();
    let why = "Improperly formatted operation, expected null prev on create: [object Object]";
    refused(&mut ledger, &its, &follows, why);

    let end = plc::sign(&plc::tombstone(&plc::cid(&genesis).unwrap()), &key(1)).unwrap();
    refused(&mut ledger, &did, &end, MISORDERED);
    let why = "Improperly formatted did: too short";
    refused(&mut ledger, "did:plc:short", &genesis, why);

    assert_eq!(ledger.take(&did, &genesis), Ok(()));
    assert_eq!(ledger.log(&did), [genesis]);
}

#[test]
fn an_operation_has_one_to_five_rotation_keys_and_all_of_its_keys_are_keys() {
    let (mut ledger, did, genesis) = begun();
    let with = |keys: &[u8]| after(&genesis, &state(keys, "two"), 1);
    let too_many = "Improperly formatted operation, too many rotation keys: [object Object]";
    let none = "Improperly formatted operation, need at least one rotation key: [object Object]";
    refused(&mut ledger, &did, &with(&[1, 2, 3, 4, 5, 6]), too_many);
    refused(&mut ledger, &did, &with(&[]), none);

    // An Ed25519 key, which this directory does not know, among either kind of keys.
    let ed25519 = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
    let mut rotates = state(&[1], "two");
    rotates.rotation_keys.push(ed25519.into());
    let mut names = state(&[1], "two");
    let method = ("another".to_owned(), ed25519.to_owned());
    names.verification_methods.push(method);
    for state in [rotates, names] {
        let why = format!("Unsupported key type {ed25519}: Error: Unsupported key type");
        refused(&mut ledger, &did, &after(&genesis, &state, 1), &why);
    }

    // A test can ask what a directory would take that has more room.
    let six = with(&[1, 2, 3, 4, 5, 6]);
    ledger.most_keys = 10;
    ledger.take(&did, &six).unwrap();
    ledger.most_keys = 5;
    ledger
        .take(&did, &after(&six, &state(&[1, 2, 3, 4, 5], "two"), 6))
        .unwrap();
}

#[test]
fn an_operation_follows_one_that_stands_and_has_a_key_of_its() {
    let (mut ledger, did, genesis) = begun();
    let two = state(&[4], "two");
    let of_nothing = plc::sign(&two.operation(None), &key(1)).unwrap();
    refused(&mut ledger, &did, &of_nothing, MISORDERED);
    refused(&mut ledger, &did, &after(&of_nothing, &two, 1), MISORDERED);

    // Key 4 is one of the operation's own, and not of the one before.
    let by_the_new = after(&genesis, &two, 4);
    refused(&mut ledger, &did, &by_the_new, &not_signed(&by_the_new));
    // Any of the three that are there will do.
    let second = after(&genesis, &two, 3);
    ledger.take(&did, &second).unwrap();
    // And then it is only key 4 that does.
    let by_the_old = after(&second, &state(&[1], "three"), 1);
    refused(&mut ledger, &did, &by_the_old, &not_signed(&by_the_old));
    // Changed after it was signed, or with a signature that is written another way.
    let third = after(&second, &state(&[1], "three"), 4);
    let names = changed(&third, "alsoKnownAs", &json!(["at://mallory.example.com"]));
    refused(&mut ledger, &did, &names, &not_signed(&names));
    let Some(Value::Text(sig)) = third.get("sig") else {
        panic!("no signature");
    };
    let padded = changed(&third, "sig", &json!(format!("{sig}==")));
    refused(&mut ledger, &did, &padded, &not_signed(&padded));

    ledger.take(&did, &third).unwrap();
    assert_eq!(ledger.log(&did), [genesis, second, third]);
    assert_eq!(ledger.state(&did), Some(state(&[1], "three")));
}

#[test]
fn what_it_has_already_it_does_not_take_again() {
    let (mut ledger, did, genesis) = begun();
    refused(&mut ledger, &did, &genesis, MISORDERED);
    // As it would undo itself, it is refused for its signature: by the key that ranks
    // highest, by another, and when it has been undone.
    let first = after(&genesis, &state(&[1, 2, 3], "two"), 1);
    let other = after(&genesis, &state(&[1, 2, 3], "three"), 3);
    ledger.take(&did, &other).unwrap();
    refused(&mut ledger, &did, &other, &not_signed(&other));
    ledger.take(&did, &first).unwrap();
    refused(&mut ledger, &did, &first, &not_signed(&first));
    refused(&mut ledger, &did, &other, &not_signed(&other));
    assert_eq!(undone(&ledger, &did), [false, true, false]);
}

#[test]
fn a_key_that_ranks_higher_undoes_what_a_lower_one_signed() {
    let (mut ledger, did, genesis) = begun();
    // Key 2 has the account moved away, and the new server goes on from there.
    let moved = after(&genesis, &state(&[4], "two"), 2);
    let later = after(&moved, &state(&[4], "three"), 4);
    ledger.take(&did, &moved).unwrap();
    ledger.take(&did, &later).unwrap();

    // Neither the one that ranks below it nor the same nor the new server's undoes that.
    for by in [3, 2, 4] {
        let back = after(&genesis, &state(&[1, 2, 3], "home"), by);
        refused(&mut ledger, &did, &back, &not_signed(&back));
    }
    let back = after(&genesis, &state(&[1, 2, 3], "home"), 1);
    ledger.take(&did, &back).unwrap();
    // Both are gone from the plain log, and are still in the other.
    assert_eq!(undone(&ledger, &did), [false, true, true, false]);
    assert_eq!(ledger.log(&did), [genesis.clone(), back.clone()]);
    assert_eq!(ledger.state(&did).unwrap().pds(), Some("https://home"));
    // Nothing follows what was undone.
    let on = after(&later, &state(&[4], "four"), 4);
    refused(&mut ledger, &did, &on, MISORDERED);
    ledger
        .take(&did, &after(&back, &state(&[1], "home"), 3))
        .unwrap();
}

#[test]
fn what_came_more_than_72_hours_ago_stays() {
    let (mut ledger, did, genesis) = begun();
    let came = ledger.audit(&did).next().unwrap().came_ms + 1000;
    let moved = after(&genesis, &state(&[1, 4], "two"), 3);
    let later = after(&moved, &state(&[1, 4], "three"), 4);
    ledger.take_at(&did, &moved, came).unwrap();
    // It is the first of those that are undone whose time counts.
    ledger.take_at(&did, &later, came + WINDOW_MS).unwrap();
    let back = after(&genesis, &state(&[1], "home"), 1);
    let refusal = ledger
        .take_at(&did, &back, came + WINDOW_MS + 1)
        .unwrap_err();
    let why = "Recovery operation occured outside of the allowed 72 hr recovery window. Time \
               lapsed: 259200001";
    assert_eq!((refusal.status, refusal.message.as_str()), (400, why));
    // The later one alone can still be undone, and at the last moment both.
    let mut other = ledger.clone();
    let instead = after(&moved, &state(&[1], "home"), 1);
    other.take_at(&did, &instead, came + WINDOW_MS + 1).unwrap();
    assert_eq!(undone(&other, &did), [false, false, true, false]);
    ledger.take_at(&did, &back, came + WINDOW_MS).unwrap();
    assert_eq!(undone(&ledger, &did), [false, true, true, false]);

    // The same with its clock moved on in the middle of a test.
    let (mut ledger, did, genesis) = begun();
    ledger.take(&did, &moved).unwrap();
    ledger.go_on(71 * HOUR);
    ledger.clone().take(&did, &back).unwrap();
    ledger.go_on(2 * HOUR);
    let refusal = ledger.take(&did, &back).unwrap_err();
    assert!(refusal.message.starts_with(why.rsplit_once(' ').unwrap().0));
    assert_eq!(ledger.log(&did), [genesis, moved]);
}

#[test]
fn a_did_that_was_ended_is_followed_by_nothing_and_can_be_brought_back() {
    let (mut ledger, did, genesis) = begun();
    let end = plc::sign(&plc::tombstone(&plc::cid(&genesis).unwrap()), &key(2)).unwrap();
    ledger.take(&did, &end).unwrap();
    assert_eq!(ledger.state(&did), None);
    let on = after(&end, &state(&[1], "two"), 1);
    refused(&mut ledger, &did, &on, MISORDERED);
    for what in ["", "/data"] {
        let answer = ledger.answer("GET", &format!("/{did}{what}"), b"");
        assert_eq!(
            answer,
            Answer::refusal(404, &format!("DID not available: {did}"))
        );
    }
    assert_eq!(
        ledger.answer("GET", &format!("/{did}/log"), b"").status,
        200
    );

    ledger
        .take(&did, &after(&genesis, &state(&[1], "two"), 1))
        .unwrap();
    assert_eq!(ledger.state(&did).unwrap().pds(), Some("https://two"));
}

/// Some DIDs began with an operation of another form, which is not taken any more.
#[test]
fn a_did_from_the_first_days_goes_on_with_the_operations_of_today() {
    let op = json!({
        "type": "create",
        "signingKey": key(1).public().to_did_key(),
        "recoveryKey": key(2).public().to_did_key(),
        "handle": "alice.example.com",
        "service": "https://one",
        "prev": null,
    });
    let op = from_json(op.to_string().as_bytes()).unwrap();
    let genesis = plc::sign(&op, &key(1)).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let mut ledger = Ledger::default();
    let why = format!("Not a valid operation: {}", text(&genesis));
    refused(&mut ledger, &did, &genesis, &why);
    ledger.begin_as_in_the_first_days(&did, &genesis);
    assert_eq!(ledger.log(&did), std::slice::from_ref(&genesis));
    assert_eq!(ledger.state(&did).unwrap().pds(), Some("https://one"));
    // The recovery key ranks above the one that signs.
    let lower = after(&genesis, &state(&[1], "two"), 1);
    let higher = after(&genesis, &state(&[2], "three"), 2);
    ledger.take(&did, &lower).unwrap();
    ledger.take(&did, &higher).unwrap();
    assert_eq!(ledger.log(&did), [genesis, higher]);
}

#[test]
fn what_has_not_the_shape_of_an_operation_is_said_back() {
    let (mut ledger, did, genesis) = begun();
    let good = after(&genesis, &state(&[1], "two"), 1);
    for (field, to) in [
        ("type", json!("create")),
        ("type", json!("something")),
        ("prev", json!(5)),
        ("sig", json!(null)),
        ("services", json!([])),
        ("alsoKnownAs", json!("at://alice.example.com")),
        ("rotationKeys", json!([1])),
        ("verificationMethods", json!({"atproto": {}})),
    ] {
        let bad = changed(&good, field, &to);
        refused(
            &mut ledger,
            &did,
            &bad,
            &format!("Not a valid operation: {}", text(&bad)),
        );
    }
    // What is no signature and what is no CID it trips over.
    for (field, to) in [("sig", "no base64"), ("prev", "no CID")] {
        let refusal = ledger
            .take(&did, &changed(&good, field, &json!(to)))
            .unwrap_err();
        let message = "Internal Server Error".to_owned();
        assert_eq!(
            refusal,
            Refusal {
                status: 500,
                message
            }
        );
    }
}

/// The status, the content type and the body of an answer over HTTP, or nothing if none
/// came.
fn ask(
    directory: &Directory,
    method: &str,
    path: &str,
    body: &[u8],
) -> Option<(u16, String, String)> {
    let mut stream = TcpStream::connect(directory.url.strip_prefix("http://").unwrap()).unwrap();
    let length = body.len();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: plc\r\nContent-Length: {length}\r\n\r\n"
    )
    .unwrap();
    stream.write_all(body).unwrap();
    let mut got = String::new();
    stream.read_to_string(&mut got).unwrap();
    let (head, body) = got.split_once("\r\n\r\n")?;
    let kind = head
        .lines()
        .find_map(|line| line.strip_prefix("content-type: "))?;
    let status = head.split(' ').nth(1)?.parse().ok()?;
    Some((status, kind.to_owned(), body.to_owned()))
}

#[test]
fn over_http_it_gives_what_there_is_to_read_of_a_did() {
    let directory = Directory::start();
    let genesis = plc::sign(&state(&[1, 2], "one").operation(None), &key(1)).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let get = |what: &str| ask(&directory, "GET", &format!("/{did}{what}"), b"").unwrap();
    let json_of = |body: &str| serde_json::from_str::<Json>(body).unwrap();
    let kind = "application/json; charset=utf-8";
    for what in ["", "/data", "/log", "/log/last", "/log/audit"] {
        let body = format!(r#"{{"message":"DID not registered: {did}"}}"#);
        assert_eq!(get(what), (404, kind.to_owned(), body));
    }
    let post = |op: &Value| ask(&directory, "POST", &format!("/{did}"), &sent(op)).unwrap();
    let ok = (200, "text/plain; charset=utf-8".to_owned(), "OK".to_owned());
    assert_eq!(post(&genesis), ok);
    let body = format!(r#"{{"message":"{MISORDERED}"}}"#);
    assert_eq!(post(&genesis), (400, kind.to_owned(), body));
    let lower = after(&genesis, &state(&[2], "two"), 2);
    let higher = after(&genesis, &state(&[1], "three"), 1);
    assert_eq!(post(&lower), ok);
    directory.ledger().go_on(HOUR);
    assert_eq!(post(&higher), ok);

    let as_json = |op: &Value| json_of(&text(op));
    let (_, kind, document) = get("");
    assert_eq!(kind, "application/did+ld+json; charset=utf-8");
    let document = json_of(&document);
    assert_eq!(
        (
            document["id"].as_str(),
            &document["service"][0]["serviceEndpoint"]
        ),
        (Some(&*did), &json!("https://three"))
    );
    assert_eq!(
        json_of(&get("/data").2)["rotationKeys"],
        as_json(&higher)["rotationKeys"]
    );
    assert_eq!(
        json_of(&get("/log").2),
        json!([as_json(&genesis), as_json(&higher)])
    );
    assert_eq!(json_of(&get("/log/last").2), as_json(&higher));
    let audit = json_of(&get("/log/audit").2);
    let audit = audit.as_array().unwrap();
    assert_eq!(audit.len(), 3);
    for (one, (op, nullified)) in
        audit
            .iter()
            .zip([(&genesis, false), (&lower, true), (&higher, false)])
    {
        assert_eq!(
            (&one["did"], &one["operation"]),
            (&json!(did), &as_json(op))
        );
        assert_eq!(one["cid"], json!(plc::cid(op).unwrap().to_string()));
        assert_eq!(one["nullified"], json!(nullified));
    }
    // An hour lies between them, and both are written as the time of a day is.
    let at = |n: usize| audit[n]["createdAt"].as_str().unwrap();
    assert_eq!((at(0).len(), &at(0)[10..11], &at(0)[23..]), (24, "T", "Z"));
    assert_ne!(at(1)[..13], at(2)[..13]);

    let answer = ask(&directory, "POST", &format!("/{did}"), &vec![b' '; 200_000]).unwrap();
    assert_eq!(answer.0, 413);
}

#[test]
fn a_test_can_have_it_be_late_lose_its_answers_and_be_ill() {
    let genesis = plc::sign(&state(&[1], "one").operation(None), &key(1)).unwrap();
    let did = plc::did_for_genesis(&genesis).unwrap();
    let path = format!("/{did}");
    let send = |directory: &Directory| ask(directory, "POST", &path, &sent(&genesis));

    let ill = Directory::start_with(|_, _| How::Says(Answer::refusal(503, "not now")));
    assert_eq!(send(&ill).unwrap().0, 503);
    assert!(ill.log(&did).is_empty());

    let lost = Directory::start_with(|there, asked| {
        there.take(asked.did(), &asked.op());
        How::HangsUp
    });
    assert_eq!(send(&lost), None);
    assert_eq!(lost.log(&did), std::slice::from_ref(&genesis));

    let odd = Directory::start_with(|_, _| How::DoesAndSays(Answer::timeout()));
    assert_eq!(send(&odd).unwrap().0, 504);
    assert_eq!(odd.log(&did), std::slice::from_ref(&genesis));

    let late = Directory::start_with(|there, asked| {
        there.take_later(asked, Duration::from_millis(200));
        How::Says(Answer::timeout())
    });
    assert_eq!(send(&late).unwrap().0, 504);
    assert!(late.log(&did).is_empty());
    let begun = Instant::now();
    while late.log(&did).is_empty() {
        assert!(begun.elapsed() < Duration::from_secs(10), "it never came");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(late.state(&did), state(&[1], "one"));
}

/// A test that has it take what no directory takes hears so, also if it does that in a
/// thread whose end nobody waits for.
#[test]
fn a_test_cannot_put_there_what_the_reference_would_refuse() {
    let directory = Directory::start();
    let (did, genesis) = {
        let (_, did, genesis) = begun();
        (did, genesis)
    };
    directory.take(&did, &genesis);
    let (there, whose) = (directory.clone(), did.clone());
    let bad = after(&genesis, &state(&[1], "two"), 9);
    let taken = std::thread::spawn(move || there.take(&whose, &bad)).join();
    let why = taken.unwrap_err();
    let why = why.downcast_ref::<String>().unwrap();
    assert!(why.contains("400: Invalid signature on op"), "{why}");
    std::thread::spawn(move || directory.log(&did))
        .join()
        .unwrap_err();
}
