//! An account's own app writes to its repo in a space and reads it back:
//! what each answer says, what is refused and by which name, and that what
//! was refused left nothing behind.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{NOTE, Own, POST, note};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_store::PowerState;
use solarpds_store::space::Owed;
use space_support::mover::{ALL, META, REPO, archive, bring, bytes, earlier, kept};
use space_support::oauth::{Client, Reply, now, read_reply, thumbprint};
use space_support::{Person, Server, World, by_members, patience, start};
use std::io::Write;
use std::net::TcpStream;

/// The keys an object has, in order.
fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

/// Ann on a server of her own, and a space of somebody on none.
fn ann() -> (Server, Person, String) {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let kay = Person::new("kay", "far.test");
    kay.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let space = kay.space("main");
    (server, ann, space)
}

/// Takes a file in for someone, and gives the reference to it that goes in a
/// record.
fn upload(server: &Server, person: &Person, file: &[u8], mime: &str) -> Value {
    let account = server.account(person);
    server
        .store()
        .upload_blob(&account, &mut &file[..], mime, now() * 1_000_000)
        .unwrap();
    json!({
        "$type": "blob",
        "ref": {"$link": Cid::of_raw(file).to_string()},
        "mimeType": mime,
        "size": file.len(),
    })
}

#[test]
fn a_record_is_written_read_changed_and_taken_out() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);

    // One that says no name for itself is given one, and its type too.
    let made = own.post(
        "createRecord",
        json!({"collection": NOTE, "record": {"text": "one"}}),
    );
    assert_eq!(made.status, 200, "{}", made.text());
    assert_eq!(made.header("content-type"), Some("application/json"));
    let made = made.json();
    assert_eq!(keys(&made), ["cid", "uri", "validationStatus"]);
    assert_eq!(made["validationStatus"], "unknown");
    let uri = made["uri"].as_str().unwrap();
    let rkey = uri
        .strip_prefix(&format!("{space}/{}/{NOTE}/", ann.did))
        .unwrap();
    assert_eq!(rkey.len(), 13, "{rkey}");

    let named = [("collection", NOTE), ("rkey", rkey)];
    let read = own.get("getRecord", &named).json();
    assert_eq!(
        read,
        json!({"uri": uri, "cid": made["cid"], "value": note("one")})
    );
    // The CID is that of the record as it is kept.
    let mut bytes = Vec::new();
    let kept = solarpds_drisl::from_json(note("one").to_string().as_bytes()).unwrap();
    assert!(kept.encode(&mut bytes));
    assert_eq!(made["cid"], Cid::of_drisl(&bytes).to_string());

    // Written over, and one written where there was none.
    let first = own.commit();
    let over = own.put(rkey, "two");
    assert_eq!(over["uri"], uri);
    assert_ne!(over["cid"], made["cid"]);
    let new = own.put("new", "three");
    assert_eq!(new["uri"], format!("{space}/{}/{NOTE}/new", ann.did));
    let second = own.commit();
    assert!(second["rev"].as_str() > first["rev"].as_str());
    assert_ne!(second["data"], first["data"]);
    assert_eq!(own.get("getRecord", &named).json()["value"], note("two"));

    // The same once more is a commit all the same: it is how someone who was
    // taken out of a space's writers comes back.
    assert_eq!(own.put(rkey, "two"), over);
    let same = own.commit();
    assert!(same["rev"].as_str() > second["rev"].as_str());
    assert_eq!(same["data"], second["data"]);

    // Taken out, which is nothing to do the second time.
    let there = json!({"collection": NOTE, "rkey": rkey});
    let gone = own.post("deleteRecord", there.clone());
    assert_eq!((gone.status, gone.text()), (200, "{}".into()));
    assert_eq!(gone.header("content-type"), Some("application/json"));
    let missing = own.get("getRecord", &named);
    assert_eq!(missing.error(), (400, "RecordNotFound".into()));
    let third = own.commit();
    assert!(third["rev"].as_str() > second["rev"].as_str());
    let again = own.post("deleteRecord", there);
    assert_eq!((again.status, again.text()), (200, "{}".into()));
    assert_eq!(own.commit(), third);
    assert_eq!(own.records().len(), 1);
}

#[test]
fn a_record_already_there_is_not_made_again() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    own.put("one", "first");
    let before = own.commit();
    let again = own.post(
        "createRecord",
        json!({"collection": NOTE, "rkey": "one", "record": note("second")}),
    );
    assert_eq!(again.error(), (400, "RecordAlreadyExists".into()));
    assert_eq!(own.commit(), before);
}

/// One thing that is asked for wrongly, how it is refused, and what the words
/// say of it.
type Wrong = (Value, (u16, &'static str), &'static str);

#[test]
fn what_is_asked_for_wrongly_is_refused_by_name_and_nothing_is_written() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    own.put("one", "there");
    let before = own.commit();
    let ben = Person::new("ben", "home.test");
    let invalid = (400, "InvalidRequest");
    let forbidden = (403, "Forbidden");

    // What every write has to say, and how it is said.
    let of_all: [Wrong; 9] = [
        (json!({"space": null}), invalid, "space"),
        (json!({"space": 7}), invalid, "space"),
        (json!({"space": "at://nonsense"}), invalid, "space"),
        (
            json!({"space": format!("{space}/{}/{NOTE}/one", ann.did)}),
            invalid,
            "space",
        ),
        (json!({"repo": null}), invalid, "repo"),
        (json!({"repo": ann.handle}), invalid, "repo"),
        (json!({"repo": [ann.did]}), invalid, "repo"),
        (json!({"repo": ben.did}), forbidden, "repo"),
        // What is wrong with its form is said before whose it is.
        (json!({"repo": ben.did, "space": "x"}), invalid, "space"),
    ];
    let whole = |method: &str| match method {
        "applyWrites" => json!({"writes": []}),
        "clearRecords" => json!({}),
        _ => json!({"collection": NOTE, "rkey": "two", "record": note("two")}),
    };
    for method in [
        "createRecord",
        "putRecord",
        "deleteRecord",
        "applyWrites",
        "clearRecords",
    ] {
        for (more, how, about) in &of_all {
            let mut input = whole(method);
            space_support::put_over(&mut input, json!({"space": space, "repo": ann.did}));
            space_support::put_over(&mut input, more.clone());
            let name = format!("com.atproto.space.{method}");
            let refused = own.session.post(&name, &input);
            assert_eq!(refused.error(), (how.0, how.1.into()), "{method}: {more}");
            let said = refused.json()["message"].as_str().unwrap().to_owned();
            assert!(said.contains(about), "{method}: {more}: {said}");
        }
    }

    // What one record has to say.
    let of_one: [Wrong; 8] = [
        (json!({"collection": null}), invalid, "collection"),
        (json!({"collection": "notes"}), invalid, "collection"),
        (json!({"rkey": ""}), invalid, "rkey"),
        (json!({"rkey": "a/b"}), invalid, "rkey"),
        (json!({"rkey": ".."}), invalid, "rkey"),
        (json!({"rkey": 5}), invalid, "rkey"),
        (
            json!({"collection": "com.atproto.space.policy"}),
            invalid,
            "configuration",
        ),
        (
            json!({"collection": "com.atproto.memberspace.member"}),
            invalid,
            "configuration",
        ),
    ];
    // What a record itself is refused for.
    let deep = (0..200).fold(json!(1), |inner, _| json!([inner]));
    let old = json!({"cid": Cid::of_raw(b"x").to_string(), "mimeType": "image/png"});
    let of_a_record: [Wrong; 11] = [
        (json!({"record": null}), invalid, "record"),
        (json!({"record": "text"}), invalid, "record"),
        (json!({"record": [note("x")]}), invalid, "record"),
        (json!({"record": {"$type": POST}}), invalid, "$type"),
        (json!({"record": {"$type": 1}}), invalid, "$type"),
        (json!({"record": {"half": 0.5}}), invalid, ""),
        (json!({"record": {"deep": deep}}), invalid, ""),
        (json!({"record": {"$link": "x"}}), invalid, ""),
        (json!({"record": {"old": [old]}}), invalid, "Legacy"),
        (json!({"validate": "yes"}), invalid, "validate"),
        (json!({"validate": true}), invalid, "Unknown lexicon"),
    ];
    for method in ["createRecord", "putRecord", "deleteRecord"] {
        let both = if method == "deleteRecord" {
            &[][..]
        } else {
            &of_a_record[..]
        };
        for (more, how, about) in of_one.iter().chain(both) {
            let mut input = whole(method);
            space_support::put_over(&mut input, more.clone());
            let refused = own.post(method, input);
            assert_eq!(refused.error(), (how.0, how.1.into()), "{method}: {more}");
            let said = refused.json()["message"].as_str().unwrap().to_owned();
            assert!(said.contains(about), "{method}: {more}: {said}");
        }
    }
    for method in ["putRecord", "deleteRecord"] {
        let mut input = whole(method);
        input.as_object_mut().unwrap().remove("rkey");
        assert_eq!(own.post(method, input).error(), (400, invalid.1.into()));
    }

    // A body that is no object, or no JSON.
    for body in ["[]", "7", "{\"space\":", "\u{feff}{}"] {
        let kind = "Content-Type: application/json\r\n";
        let path = "/xrpc/com.atproto.space.putRecord";
        let refused = own.session.call("POST", path, kind, body);
        assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{body}");
    }
    assert_eq!(own.commit(), before);
}

#[test]
fn a_record_is_held_to_its_lexicon_as_a_public_one_is() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    let good = json!({"text": "hello", "createdAt": "2026-12-01T10:00:00Z"});
    let write = |record: &Value, validate: Value| {
        let mut input = json!({"collection": POST, "record": record});
        space_support::put_over(&mut input, json!({"validate": validate}));
        own.post("createRecord", input)
    };
    for (validate, status) in [
        (json!(null), json!("valid")),
        (json!(true), json!("valid")),
        (json!(false), json!(null)),
    ] {
        let written = write(&good, validate.clone());
        assert_eq!(written.status, 200, "{validate}: {}", written.text());
        assert_eq!(written.json()["validationStatus"], status, "{validate}");
        assert_eq!(
            written.json().get("validationStatus").is_some(),
            status != json!(null)
        );
    }
    let bad = json!({"text": 5, "createdAt": "2026-12-01T10:00:00Z"});
    for validate in [json!(null), json!(true)] {
        let refused = write(&bad, validate);
        assert_eq!(refused.error(), (400, "InvalidRequest".into()));
    }
    assert_eq!(write(&bad, json!(false)).status, 200);
    // A link to a record in a space is one that a record may have.
    let reply = json!({
        "text": "yes",
        "createdAt": "2026-12-01T10:00:00Z",
        "embed": {
            "$type": "app.bsky.embed.record",
            "record": {
                "uri": format!("{space}/{}/{POST}/one", ann.did),
                "cid": Cid::of_drisl(b"x").to_string(),
            },
        },
    });
    let written = write(&reply, json!(true));
    assert_eq!(written.status, 200, "{}", written.text());
}

/// As much as for a public record. The store itself would take a record of 1 MiB, which no
/// body can bring.
#[test]
fn a_write_can_be_a_million_bytes_long_and_no_longer() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    let put = |record: &Value| json!({"repo": ann.did, "space": space, "collection": NOTE, "rkey": "big", "record": record});
    let room = 1_000_000 - put(&note("")).to_string().len();
    let largest = note(&"a".repeat(room));
    let over = note(&"a".repeat(room + 1));
    let one = json!({
        "$type": "com.atproto.space.applyWrites#create",
        "collection": NOTE,
        "value": over,
    });
    let batch = json!({"repo": ann.did, "space": space, "writes": [one]});
    for (method, input) in [("putRecord", put(&over)), ("applyWrites", batch)] {
        let name = format!("com.atproto.space.{method}");
        let refused = own.session.post(&name, &input);
        assert_eq!(refused.error(), (413, "PayloadTooLarge".into()), "{method}");
        assert_eq!(
            refused.json()["message"],
            "the body is larger than 1000000 bytes"
        );
    }
    assert_eq!(own.commit(), Value::Null);
    let written = own
        .session
        .post("com.atproto.space.putRecord", &put(&largest));
    assert_eq!(written.status, 200, "{}", written.text());
    // And it is read back whole, on a page of its own.
    own.put("small", "beside it");
    let page = own.get("listRecords", &[]).json();
    assert_eq!(page["records"].as_array().unwrap().len(), 1);
    let cursor = page["cursor"].as_str().unwrap();
    let page = own.get("listRecords", &[("cursor", cursor)]).json();
    assert_eq!(page["records"][0]["value"], largest);
}

#[test]
fn a_batch_is_all_written_or_none_of_it_and_says_what_became_of_each() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    let kind = |name: &str| format!("com.atproto.space.applyWrites#{name}");
    let create = |rkey: Option<&str>, text: &str| {
        let mut one = json!({"$type": kind("create"), "collection": NOTE, "value": {"text": text}});
        if let Some(rkey) = rkey {
            one["rkey"] = json!(rkey);
        }
        one
    };
    let update = |rkey: &str, text: &str| json!({"$type": kind("update"), "collection": NOTE, "rkey": rkey, "value": note(text)});
    let delete = |rkey: &str| json!({"$type": kind("delete"), "collection": NOTE, "rkey": rkey});
    let apply = |writes: Value| own.post("applyWrites", json!({"writes": writes}));

    // Nothing to do is done at once, and makes no repo.
    let nothing = apply(json!([]));
    assert_eq!(
        (nothing.status, nothing.text()),
        (200, r#"{"results":[]}"#.into())
    );
    assert_eq!(own.commit(), Value::Null);

    let done = apply(json!([
        create(Some("a"), "a"),
        create(None, "b"),
        create(None, "c"),
        update("a", "a, again"),
        create(Some("d"), "d"),
        delete("d"),
    ]));
    assert_eq!(done.status, 200, "{}", done.text());
    let done = done.json();
    assert_eq!(keys(&done), ["results"]);
    let results = done["results"].as_array().unwrap();
    let kinds: Vec<&str> = results
        .iter()
        .map(|one| one["$type"].as_str().unwrap().split_once('#').unwrap().1)
        .collect();
    let [c, u, d] = ["createResult", "updateResult", "deleteResult"];
    assert_eq!(kinds, [c, c, c, u, c, d]);
    for (i, one) in results.iter().enumerate() {
        let want: &[&str] = if kinds[i] == d {
            &["$type"]
        } else {
            &["$type", "cid", "uri", "validationStatus"]
        };
        assert_eq!(keys(one), want);
    }
    // Two that were given no name have one each.
    assert_ne!(results[1]["uri"], results[2]["uri"]);
    let there = own.records();
    assert_eq!(there.len(), 3);
    let a = there.iter().find(|(path, _)| path.ends_with("/a")).unwrap();
    assert_eq!(results[3]["cid"], a.1);
    // It is one commit, with what was done in the order it was asked for.
    let commit = own.commit();
    let ops = own.get("listRepoOps", &[]).json();
    let ops = ops["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 6);
    assert!(ops.iter().all(|op| op["rev"] == commit["rev"]));
    assert_eq!(ops[3]["prev"], results[0]["cid"]);
    assert_eq!(ops[5]["cid"], Value::Null);

    // One that cannot be done, and none is.
    let invalid = (400, "InvalidRequest");
    let policy = json!({
        "$type": kind("create"),
        "collection": "com.atproto.space.policy",
        "rkey": "self",
        "value": {},
    });
    for (bad, how) in [
        (create(Some("a"), "x"), (400, "RecordAlreadyExists")),
        (update("none", "x"), (400, "RecordNotFound")),
        (delete("none"), (400, "RecordNotFound")),
        (policy, invalid),
        (json!({"$type": kind("move"), "collection": NOTE}), invalid),
        (json!({"collection": NOTE, "value": {}}), invalid),
        (
            json!({"$type": "com.atproto.repo.applyWrites#delete", "collection": NOTE, "rkey": "a"}),
            invalid,
        ),
        (
            json!({"$type": kind("update"), "collection": NOTE, "value": {}}),
            invalid,
        ),
        (
            json!({"$type": kind("create"), "collection": NOTE}),
            invalid,
        ),
        (
            json!({"$type": kind("create"), "collection": NOTE, "record": {}}),
            invalid,
        ),
        (json!("delete"), invalid),
        (json!(null), invalid),
    ] {
        let refused = apply(json!([create(Some("new"), "new"), bad.clone()]));
        assert_eq!(refused.error(), (how.0, how.1.into()), "{bad}");
    }
    for writes in [json!(null), json!({}), json!("all")] {
        let refused = own.post("applyWrites", json!({"writes": writes}));
        assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{writes}");
    }
    assert_eq!(own.commit(), commit);

    // As many as a public repo takes, and no more.
    let many = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| create(Some(&format!("m{i:03}")), "m"))
            .collect()
    };
    let refused = apply(json!(many(201)));
    assert_eq!(refused.error(), (400, "InvalidRequest".into()));
    assert_eq!(refused.json()["message"], "Too many writes. Max: 200");
    assert_eq!(own.commit(), commit);
    let done = apply(json!(many(200))).json();
    assert_eq!(done["results"].as_array().unwrap().len(), 200);
    assert_eq!(own.records().len(), 203);
}

/// What an app is told that was not let do something.
fn lacks(space: &str, collection: &str, action: &str) -> (u16, String, String) {
    let parts: Vec<&str> = space.split('/').collect();
    let (authority, kind, skey) = (parts[1], parts[2], parts[3]);
    (
        403,
        "ScopeMissingError".into(),
        format!(
            "Missing required scope \"space:{kind}?authority={authority}&skey={skey}\
             &collection={collection}&action={action}\""
        ),
    )
}

/// A refusal with its words.
fn told(reply: &Reply) -> (u16, String, String) {
    let (status, name) = reply.error();
    let words = reply.json()["message"].as_str().unwrap_or_default().into();
    (status, name, words)
}

#[test]
fn an_app_writes_no_more_than_it_was_let() {
    let (server, ann, space) = ann();
    let (adds, changes, removes, all) = (
        Client::public(2),
        Client::public(3),
        Client::public(4),
        Client::public(5),
    );
    let only = |action: &str| {
        format!("atproto space:com.example.room?authority=*&collection={NOTE}&action={action}")
    };
    let adds = Own::with(&server, &ann, &adds, &space, &only("create"));
    let changes = Own::with(&server, &ann, &changes, &space, &only("update"));
    let removes = Own::with(&server, &ann, &removes, &space, &only("delete"));
    let all = Own::of(&server, &ann, &all, &space);
    let at = |rkey: &str| json!({"collection": NOTE, "rkey": rkey, "record": note(rkey)});
    let lacks = |action: &str| lacks(&space, NOTE, action);

    assert_eq!(adds.post("createRecord", at("one")).status, 200);
    assert_eq!(adds.post("putRecord", at("two")).status, 200);
    // To put a record is to make it or to change it, and takes what it comes
    // to.
    assert_eq!(told(&adds.post("putRecord", at("two"))), lacks("update"));
    assert_eq!(changes.post("putRecord", at("two")).status, 200);
    assert_eq!(told(&changes.post("putRecord", at("new"))), lacks("create"));
    assert_eq!(
        told(&changes.post("createRecord", at("new"))),
        lacks("create")
    );
    for own in [&adds, &changes] {
        assert_eq!(told(&own.post("deleteRecord", at("one"))), lacks("delete"));
        // Also if there is nothing to take out.
        assert_eq!(told(&own.post("deleteRecord", at("none"))), lacks("delete"));
    }
    assert_eq!(told(&removes.post("putRecord", at("one"))), lacks("update"));

    // What is no record at all is said to be none before that.
    for (method, more) in [
        (
            "createRecord",
            json!({"collection": NOTE, "record": "words"}),
        ),
        (
            "putRecord",
            json!({"collection": NOTE, "rkey": "new", "record": [1]}),
        ),
        (
            "applyWrites",
            json!({"writes": [{
                "$type": "com.atproto.space.applyWrites#create",
                "collection": NOTE, "value": null,
            }]}),
        ),
    ] {
        let refused = removes.post(method, more);
        assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{method}");
    }

    // Each write of a batch is looked at, and what a record is refused for
    // comes before what an app may not do.
    let kind = |name: &str| format!("com.atproto.space.applyWrites#{name}");
    let create = json!({"$type": kind("create"), "collection": NOTE, "rkey": "b", "value": {}});
    let delete = json!({"$type": kind("delete"), "collection": NOTE, "rkey": "one"});
    let apply = |own: &Own<'_>, writes: Value| own.post("applyWrites", json!({"writes": writes}));
    assert_eq!(
        told(&apply(&adds, json!([create, delete]))),
        lacks("delete")
    );
    assert_eq!(
        told(&apply(&removes, json!([delete, create]))),
        lacks("create")
    );
    let bad = json!({"$type": kind("create"), "collection": NOTE, "value": {"$type": "x.y.z"}});
    let refused = apply(&removes, json!([create, bad]));
    assert_eq!(refused.error(), (400, "InvalidRequest".into()));
    // A collection only the server writes is refused for that, whatever an
    // app may do.
    let refused = removes.post(
        "createRecord",
        json!({"collection": "com.atproto.space.policy", "rkey": "self", "record": {}}),
    );
    assert_eq!(refused.error(), (400, "InvalidRequest".into()));

    // Another collection, and another space, are other questions.
    let other = json!({"collection": "com.example.vote", "record": {}});
    assert_eq!(
        told(&adds.post("createRecord", other)),
        self::lacks(&space, "com.example.vote", "create")
    );
    let hall = Client::public(6);
    let elsewhere = space.replace("com.example.room", "com.example.hall");
    let there = Own {
        space: elsewhere.clone(),
        ..Own::with(&server, &ann, &hall, &space, &only("create"))
    };
    assert_eq!(
        told(&there.post("createRecord", at("one"))),
        self::lacks(&elsewhere, NOTE, "create")
    );
    assert_eq!(
        all.records()
            .iter()
            .map(|(path, _)| path.as_str())
            .collect::<Vec<_>>(),
        [format!("{NOTE}/two"), format!("{NOTE}/one")]
    );
    assert_eq!(removes.post("deleteRecord", at("one")).status, 200);
}

#[test]
fn a_repo_is_cleared_of_what_an_app_may_take_out_or_not_at_all() {
    let (server, ann, space) = ann();
    let (app, few) = (Client::public(1), Client::public(2));
    let own = Own::of(&server, &ann, &app, &space);
    let some = Own::with(
        &server,
        &ann,
        &few,
        &space,
        &format!("atproto space:com.example.room?authority=*&collection={NOTE}&action=delete"),
    );
    // Nothing to clear, and nobody asks whether there is such a space.
    let nothing = own.post("clearRecords", json!({}));
    assert_eq!((nothing.status, nothing.text()), (200, "{}".into()));
    assert_eq!(own.commit(), Value::Null);

    own.put("one", "one");
    let vote = json!({"collection": "com.example.vote", "rkey": "v", "record": {}});
    assert_eq!(own.post("putRecord", vote).status, 200);
    let before = own.commit();
    assert_eq!(
        told(&some.post("clearRecords", json!({}))),
        lacks(&space, "com.example.vote", "delete")
    );
    assert_eq!(own.commit(), before);
    assert_eq!(own.records().len(), 2);

    let cleared = own.post("clearRecords", json!({}));
    assert_eq!((cleared.status, cleared.text()), (200, "{}".into()));
    let after = own.commit();
    assert!(after["rev"].as_str() > before["rev"].as_str());
    assert_eq!(own.records(), []);
    // The log is empty, and says so of a reader who was at any point of it.
    for since in [None, before["rev"].as_str()] {
        let since: Vec<(&str, &str)> = since.map(|rev| ("since", rev)).into_iter().collect();
        let ops = own.get("listRepoOps", &since).json();
        assert_eq!(ops, json!({"ops": [], "commit": after}));
    }
    // Once more is nothing to do.
    assert_eq!(own.post("clearRecords", json!({})).status, 200);
    assert_eq!(own.commit(), after);
    // And it goes on from there.
    own.put("two", "two");
    let since = [("since", after["rev"].as_str().unwrap())];
    let ops = own.get("listRepoOps", &since).json();
    assert_eq!(ops["ops"].as_array().unwrap().len(), 1);
}

#[test]
fn an_app_that_may_take_nothing_out_hears_the_same_whether_or_not_there_is_anything() {
    let (server, ann, space) = ann();
    let own = ann.space("own");
    server.keep_space(&ann, &own, &by_members(false, false), &[]);
    for space in [&space, &own] {
        server.write(&ann, space, &format!("{NOTE}/one"), &note("secret"));
    }
    // She has written in neither of these, and there is no such space of hers.
    let (never, none) = (space.replace("/main", "/nain"), ann.space("none"));
    let rooms = "space:com.example.room?authority=*";
    for (n, scope) in [
        "atproto",
        &format!("atproto {rooms}&action=read"),
        &format!("atproto {rooms}&collection={NOTE}&action=read&action=create&action=update"),
        // For spaces of another type, and in a space of somebody else's alone.
        "atproto space:com.example.hall?authority=*&collection=*",
        "atproto space:com.example.room?authority=did:web:other.test&collection=*",
        // A scope that names no collection lets an app write to none.
        &format!("atproto {rooms}&action=delete"),
    ]
    .into_iter()
    .enumerate()
    {
        let app = Client::public(n as u8 + 1);
        let mut little = Own::with(&server, &ann, &app, &space, scope);
        for space in [&space, &never, &own, &none] {
            little.space.clone_from(space);
            assert_eq!(
                told(&little.post("clearRecords", json!({}))),
                lacks(space, "*", "delete"),
                "{scope}"
            );
        }
    }
    let app = Client::public(9);
    let mut all = Own::of(&server, &ann, &app, &space);
    assert_eq!(all.records().len(), 1);
    all.space = own;
    assert_eq!(all.records().len(), 1);
}

#[test]
fn a_space_of_ones_own_has_to_be_there_to_be_written_in() {
    let (server, ann, _) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &ann.space("own"));
    let at = |rkey: &str| json!({"collection": NOTE, "rkey": rkey, "record": note(rkey)});
    for method in ["createRecord", "putRecord"] {
        let refused = own.post(method, at("one"));
        assert_eq!(refused.error(), (400, "SpaceNotFound".into()), "{method}");
    }
    let create = json!({
        "$type": "com.atproto.space.applyWrites#create",
        "collection": NOTE,
        "value": {},
    });
    let refused = own.post("applyWrites", json!({"writes": [create]}));
    assert_eq!(refused.error(), (400, "SpaceNotFound".into()));
    // There is nothing in it, and so nothing to take out of it.
    for (method, more, said) in [
        ("deleteRecord", at("one"), "{}"),
        ("clearRecords", json!({}), "{}"),
        ("applyWrites", json!({"writes": []}), "{\"results\":[]}"),
    ] {
        let done = own.post(method, more);
        assert_eq!((done.status, done.text()), (200, said.into()), "{method}");
    }
    assert_eq!(own.commit(), Value::Null);
    assert_eq!(own.records(), []);

    server.keep_space(&ann, &own.space, &by_members(false, false), &[]);
    own.put("one", "one");
    assert_eq!(own.records().len(), 1);
}

#[test]
fn what_a_space_publishes_of_itself_stays_when_its_authority_clears_the_rest() {
    let (server, ann, _) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &ann.space("own"));
    // Made by the store as `createSpace` has it made, with its policy
    // published.
    let store = server.store();
    let account = server.account(&ann);
    let policy = json!({
        "$type": "com.atproto.memberspace.policy",
        "publicRead": false,
        "publicWrite": false,
        "publishPolicy": true,
        "publishMembers": false,
    });
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    let policy = solarpds_space::Policy::read(&policy).unwrap();
    let space = solarpds_syntax::SpaceRef::new(&own.space).unwrap();
    store
        .space_create(&account, space, &policy, now() * 1_000_000)
        .unwrap();
    let published = own.records();
    assert_eq!(published.len(), 1);
    // An app that may take nothing out is told so, though nothing here is for
    // it to take out.
    let few = Client::public(2);
    let reads = Own::with(
        &server,
        &ann,
        &few,
        &own.space,
        "atproto space:*?authority=*&action=read",
    );
    assert_eq!(
        told(&reads.post("clearRecords", json!({}))),
        lacks(&own.space, "*", "delete")
    );
    own.put("one", "one");
    assert_eq!(own.post("clearRecords", json!({})).status, 200);
    assert_eq!(own.records(), published);
    // Nor can it be taken out by name.
    let (collection, rkey) = published[0].0.split_once('/').unwrap();
    for method in ["putRecord", "deleteRecord"] {
        let input = json!({"collection": collection, "rkey": rkey, "record": {}});
        let refused = own.post(method, input);
        assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{method}");
    }
    assert_eq!(own.records(), published);
}

#[test]
fn a_blob_that_a_record_in_a_space_names_has_to_be_here_and_as_it_says() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    let picture = upload(&server, &ann, b"a picture", "image/png");
    let put = |blob: &Value| {
        let record = json!({"$type": NOTE, "picture": blob});
        own.post(
            "putRecord",
            json!({"collection": NOTE, "rkey": "one", "record": record}),
        )
    };
    let over = |more: Value| {
        let mut blob = picture.clone();
        space_support::put_over(&mut blob, more);
        blob
    };
    let other = json!({"$link": Cid::of_raw(b"another").to_string()});
    for (bad, name) in [
        (over(json!({"ref": other})), "BlobNotFound"),
        (over(json!({"mimeType": "image/gif"})), "InvalidMimeType"),
        (over(json!({"size": 8})), "InvalidSize"),
        (over(json!({"size": null})), "InvalidRequest"),
        (over(json!({"alt": "x"})), "InvalidRequest"),
    ] {
        assert_eq!(put(&bad).error(), (400, name.into()), "{bad}");
    }
    assert_eq!(own.commit(), Value::Null);
    assert_eq!(put(&picture).status, 200);
    let cids = own.get("listBlobs", &[]).json();
    assert_eq!(cids, json!({"cids": [picture["ref"]["$link"]]}));
}

/// An app that copies a space here brings its records first and their files after. A record
/// that calls a GIF a JPEG came so from the server before this one, and can be saved again.
#[test]
fn a_file_that_comes_after_its_record_is_what_both_call_it() {
    for says in ["Content-Type: image/jpeg\r\n", ""] {
        let (server, ann, _) = ann();
        let app = Client::public(1);
        let space = ann.space("own");
        let file = "GIF89a, and then a picture";
        let record = json!({"$type": NOTE, "picture": {
            "$type": "blob",
            "ref": {"$link": Cid::of_raw(file.as_bytes()).to_string()},
            "mimeType": "image/jpeg",
            "size": file.len(),
        }});
        let own = Own::with(&server, &ann, &app, &space, &format!("{ALL} blob:*/*"));
        let policy = json!({"$type": "com.atproto.personalspace.policy"});
        let made = bring(&own.session, META, &kept(&space, &policy, &[], &[]));
        assert_eq!(made.status, 200, "{}", made.text());
        let records = [(format!("{NOTE}/one"), bytes(&record))].into();
        let brought = archive(&ann.did, &space, earlier(), &records);
        let brought = bring(&own.session, REPO, &brought);
        assert_eq!(brought.status, 200, "{}", brought.text());

        let upload = "/xrpc/com.atproto.repo.uploadBlob";
        let sent = own.session.call("POST", upload, says, file);
        assert_eq!(sent.status, 200, "{}", sent.text());
        assert_eq!(sent.json()["blob"], record["picture"], "{says:?}");
        let more = json!({"collection": NOTE, "rkey": "one", "record": record});
        let saved = own.post("putRecord", more);
        assert_eq!(saved.status, 200, "{}", saved.text());
    }
}

#[test]
fn an_account_whose_spaces_are_not_on_is_told_who_can_turn_them_on() {
    let (server, ann, space) = ann();
    // Her document names no key for spaces, as one from before there were any.
    let mut document = ann.document();
    document["verificationMethod"].as_array_mut().unwrap().pop();
    let mut bytes = Vec::new();
    let document = solarpds_drisl::from_json(document.to_string().as_bytes()).unwrap();
    assert!(document.encode(&mut bytes));
    let turned_off = |document: &[u8]| {
        server
            .store()
            .set_identity(&ann.did, Some(&ann.handle), document, now() * 1_000_000)
            .unwrap();
    };
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    own.put("one", "while they were on");
    let before = own.commit();
    turned_off(&bytes);

    let at = |rkey: &str| json!({"collection": NOTE, "rkey": rkey, "record": note(rkey)});
    let create = json!({
        "$type": "com.atproto.space.applyWrites#create",
        "collection": NOTE,
        "value": {},
    });
    for (method, more) in [
        ("createRecord", at("two")),
        ("putRecord", at("one")),
        ("applyWrites", json!({"writes": [create]})),
    ] {
        let refused = own.post(method, more);
        assert_eq!(
            told(&refused),
            (
                400,
                "InvalidRequest".into(),
                "This account's spaces are not turned on: its identity names no key for them. \
                 Whoever runs the server can turn them on with `solarpds spaces on`."
                    .into()
            ),
            "{method}"
        );
    }
    assert_eq!(own.commit(), before);
    // What is there can be read by the one who wrote it, and taken out.
    assert_eq!(own.records().len(), 1);
    assert_eq!(own.post("deleteRecord", at("one")).status, 200);
    assert_eq!(own.records(), []);
    // And a space of one's own that nobody else reads needs no key.
    let other = Client::public(2);
    let diary = Own::of(&server, &ann, &other, &ann.space("diary"));
    let personal = json!({"$type": "com.atproto.personalspace.policy"});
    server.keep_space(&ann, &diary.space, &personal, &[]);
    diary.put("one", "for myself");
    assert_eq!(diary.records().len(), 1);
}

#[test]
fn a_deactivated_account_reads_its_own_and_writes_nothing() {
    let (server, ann, space) = ann();
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    own.put("one", "one");
    let before = own.commit();
    let other = Client::public(2);
    let other = Own::with(&server, &ann, &other, &space, "atproto");
    server.deactivate(&ann);
    let at = |rkey: &str| json!({"collection": NOTE, "rkey": rkey, "record": note(rkey)});
    // It is told so before anything else that is wrong with what it asks.
    for (method, more) in [
        ("createRecord", at("two")),
        ("putRecord", json!({"repo": "nonsense"})),
        ("deleteRecord", at("none")),
        ("applyWrites", json!({"writes": []})),
        ("clearRecords", json!({"space": null})),
    ] {
        let refused = own.post(method, more);
        assert_eq!(
            refused.error(),
            (401, "AccountDeactivated".into()),
            "{method}"
        );
    }
    let kind = "Content-Type: application/json\r\n";
    let path = "/xrpc/com.atproto.space.putRecord";
    let refused = own.session.call("POST", path, kind, "no JSON");
    assert_eq!(refused.error(), (401, "AccountDeactivated".into()));
    // Whatever the app may do.
    for own in [&own, &other] {
        let token = home::target("getDelegationToken", &[("space", &space)]);
        let refused = own.session.get(&token);
        assert_eq!(refused.error(), (401, "AccountDeactivated".into()));
    }

    assert_eq!(own.commit(), before);
    assert_eq!(own.records().len(), 1);
    let spaces = own.session.get("com.atproto.space.listSpaces").json();
    assert_eq!(spaces["spaces"][0]["space"], space);
}

/// A write whose body is still on its way.
struct Half {
    /// The connection.
    stream: TcpStream,
    /// What has not been sent yet.
    rest: Vec<u8>,
}

impl Half {
    /// Begins to put a note at `rkey` and stops in the middle of it.
    fn of(own: &Own<'_>, rkey: &str) -> Half {
        let (session, method) = (&own.session, "com.atproto.space.putRecord");
        // A question first, so that the app has the server's nonce.
        own.commit();
        let url = format!("https://{}/xrpc/{method}", session.server.host);
        let proof = session
            .app
            .proof("POST", &url, Some(&session.access), json!({}));
        let body = json!({
            "space": own.space,
            "repo": own.did,
            "collection": NOTE,
            "rkey": rkey,
            "record": note("late"),
        })
        .to_string();
        let mut stream = TcpStream::connect(session.server.address).unwrap();
        stream.set_read_timeout(Some(patience())).unwrap();
        write!(
            stream,
            "POST /xrpc/{method} HTTP/1.1\r\nHost: {}\r\nAuthorization: DPoP {}\r\n\
             DPoP: {proof}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Expect: 100-continue\r\n\r\n",
            session.server.host,
            session.access,
            body.len()
        )
        .unwrap();
        // Told to go on, it has been let in and nothing of the body is read.
        let go_on = read_reply(&mut stream, true);
        assert_eq!(go_on.status, 100);
        let (first, rest) = body.as_bytes().split_at(body.len() / 2);
        stream.write_all(first).unwrap();
        Half {
            stream,
            rest: rest.to_vec(),
        }
    }

    /// Sends the rest, and gives the answer.
    fn end(mut self) -> Reply {
        self.stream.write_all(&self.rest).unwrap();
        read_reply(&mut self.stream, false)
    }
}

#[test]
fn what_ends_while_a_body_is_on_its_way_ends_the_write() {
    let (server, ann, space) = ann();
    let (app, other) = (Client::public(1), Client::public(2));
    let own = Own::of(&server, &ann, &app, &space);
    let watch = Own::of(&server, &ann, &other, &space);
    let store = server.store();
    let made = now() * 1_000_000;
    assert_eq!(Half::of(&own, "fine").end().status, 200);
    let before = watch.commit();

    // The server winds down, and says for how long.
    let half = Half::of(&own, "one");
    store
        .set_power(PowerState::WindingDown, Some(1234), made)
        .unwrap();
    let refused = half.end();
    assert_eq!(refused.error(), (503, "ServiceUnavailable".into()));
    assert_eq!(refused.header("retry-after"), Some("1234"));
    store.set_power(PowerState::Awake, None, made).unwrap();

    // The person ends the app's session.
    let half = Half::of(&own, "two");
    let account = server.account(&ann);
    let mut theirs = None;
    store
        .list_oauth_sessions(&account, made, |one| {
            if one.dpop_jkt.as_deref() == Some(&*thumbprint(&app.key)) {
                theirs = Some(one.id);
            }
        })
        .unwrap();
    assert!(store.end_oauth_session(&account, &theirs.unwrap()).unwrap());
    let refused = half.end();
    assert_eq!(refused.status, 401, "{}", refused.text());
    assert_eq!(watch.commit(), before);

    // The account goes to sleep.
    let half = Half::of(&watch, "three");
    server.deactivate(&ann);
    assert_eq!(half.end().error(), (401, "AccountDeactivated".into()));
    assert_eq!(watch.commit(), before);
}

#[test]
fn twenty_apps_that_write_at_once_make_twenty_commits_one_after_another() {
    let (server, ann, space) = ann();
    let apps: Vec<Client> = (1..=20).map(Client::public).collect();
    let given: Vec<String> = apps
        .iter()
        .map(|app| Own::of(&server, &ann, app, &space).session.access)
        .collect();
    let revs: Vec<String> = std::thread::scope(|scope| {
        let running: Vec<_> = given
            .iter()
            .enumerate()
            .map(|(i, access)| {
                let (server, ann, space) = (&server, &ann, &space);
                scope.spawn(move || {
                    // An app has its nonce in a cell, so each thread has one.
                    let app = Client::public(u8::try_from(i).unwrap() + 1);
                    let own = Own {
                        session: space_support::Session {
                            server,
                            app: &app,
                            access: access.clone(),
                        },
                        did: ann.did.clone(),
                        space: space.clone(),
                    };
                    own.put(&format!("n{i}"), "at once");
                    let commit = own.commit();
                    commit["rev"].as_str().unwrap().to_owned()
                })
            })
            .collect();
        running.into_iter().map(|one| one.join().unwrap()).collect()
    });
    assert_eq!(revs.len(), 20);
    let app = Client::public(99);
    let own = Own::of(&server, &ann, &app, &space);
    let ops = own.get("listRepoOps", &[]).json();
    let mut made: Vec<&str> = ops["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op["rev"].as_str().unwrap())
        .collect();
    assert_eq!(made.len(), 20);
    assert!(made.is_sorted());
    made.dedup();
    assert_eq!(made.len(), 20, "two had one revision");
    assert_eq!(own.commit()["rev"], made[19]);
    assert_eq!(own.records().len(), 20);
    // Word of all of it is owed to the space's host, or was given.
    for owed in server.store().space_owed(9).unwrap() {
        let Owed::Repo { rev, .. } = owed else {
            panic!("{owed:?}");
        };
        assert_eq!(rev.to_string(), made[19]);
    }
}
