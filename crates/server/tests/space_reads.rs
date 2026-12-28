//! A repo in a space is read, by its owner's app and by someone with a
//! credential: page after page while it changes, with a MAC that a reader
//! checks for itself, and its blobs.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{Mirror, NOTE, Own, POST, Visit, commit_header, note, pages};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_space::Commit;
use solarpds_syntax::SpaceRef;
use space_support::oauth::{Client, Reply, now};
use space_support::syncer::{Mac, Syncer};
use space_support::{Over, Person, Server, World, start};
use std::sync::atomic::{AtomicBool, Ordering};

/// Ann, who has a repo in a space of Kay's, whose host is somewhere else.
struct Scene {
    /// Ann's server.
    server: Server,
    /// Ann.
    ann: Person,
    /// Kay, who signs credentials.
    kay: Person,
    /// The space.
    space: String,
}

impl Scene {
    /// Sets it up.
    fn new() -> Scene {
        let world = World::new();
        let ann = Person::new("ann", "home.test");
        let kay = Person::new("kay", "far.test");
        kay.publish(&world);
        let server = start(&world, "home.test", &[&ann]);
        let space = kay.space("main");
        Scene {
            server,
            ann,
            kay,
            space,
        }
    }

    /// Someone with a credential for the space, with keys of their own.
    fn visit(&self, seed: u8) -> Visit<'_> {
        let mut syncer = Syncer::new(seed);
        syncer.forge(&self.kay, &self.space, json!({}));
        Visit {
            syncer,
            server: &self.server,
            author: &self.ann,
            space: self.space.clone(),
        }
    }

    /// Takes a file in for Ann, and gives the reference to it.
    fn upload(&self, file: &[u8], mime: &str) -> Value {
        let account = self.server.account(&self.ann);
        self.server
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
}

/// What a listing of records calls one.
fn path(record: &Value) -> String {
    format!(
        "{}/{}",
        record["collection"].as_str().unwrap(),
        record["rkey"].as_str().unwrap()
    )
}

#[test]
fn records_go_by_from_the_last_to_the_first_and_each_page_says_where_it_ended() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    // Nobody wrote anything, and that is no refusal.
    let nothing = own.get("listRecords", &[]);
    assert_eq!(
        (nothing.status, nothing.text()),
        (200, r#"{"records":[]}"#.into())
    );

    for n in 0..5 {
        own.put(&format!("n{n}"), &format!("note {n}"));
    }
    let vote = json!({"collection": "com.example.vote", "rkey": "v", "record": {}});
    assert_eq!(own.post("putRecord", vote).status, 200);
    let page = own.get("listRecords", &[("limit", "2")]).json();
    let last = format!("{}/{}/{NOTE}/n4", scene.space, scene.ann.did);
    assert_eq!(page["cursor"], last);
    assert_eq!(page["records"][0]["collection"], "com.example.vote");
    let cid = own.records()[1].1.clone();
    assert_eq!(
        page["records"][1],
        json!({"collection": NOTE, "rkey": "n4", "cid": cid, "value": note("note 4")})
    );
    let page = own
        .get(
            "listRecords",
            &[("limit", "2"), ("cursor", &last), ("excludeValues", "true")],
        )
        .json();
    assert_eq!(
        page["records"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["cid", "collection", "rkey"]
    );
    assert_eq!(page["records"][0]["rkey"], "n3");

    // One collection of the two, and one there is not.
    let of = |collection: &str| {
        let page = own.get("listRecords", &[("collection", collection), ("limit", "5")]);
        page.json()["records"].as_array().unwrap().len()
    };
    assert_eq!((of(NOTE), of("com.example.vote")), (5, 1));
    assert_eq!((of("com.example.not"), of("com.example.no")), (0, 0));
    // A page that is just full says there may be more, and the next has none.
    let page = own.get("listRecords", &[("limit", "6")]).json();
    let cursor = page["cursor"].as_str().unwrap();
    let end = own.get("listRecords", &[("cursor", cursor)]);
    assert_eq!(end.text(), r#"{"records":[]}"#);
}

#[test]
fn whoever_goes_through_the_pages_while_someone_writes_misses_nothing_that_stayed() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let visit = scene.visit(3);
    for n in 0..60 {
        own.put(&format!("n{n:02}"), &format!("{n}"));
    }
    let start = own.records();

    // From the last to the first, while records are put in on both sides of
    // where the reader is, and taken out from right under them.
    let seen = pages(
        "records",
        |cursor| {
            let mut more = vec![("limit", "7")];
            more.extend(cursor.map(|cursor| ("cursor", cursor)));
            visit.get("listRecords", &more, None)
        },
        |n| {
            let Some(at) = 60usize.checked_sub(7 * (n + 1)) else {
                return;
            };
            // The one the cursor names goes.
            let gone = json!({"collection": NOTE, "rkey": format!("n{at:02}")});
            assert_eq!(own.post("deleteRecord", gone).status, 200);
            own.put(&format!("n{at:02}z"), "after the place, and not to be seen");
            own.put(&format!("m{n}"), "before all of them");
        },
    );
    let names: Vec<String> = seen.iter().map(path).collect();
    assert!(names.windows(2).all(|two| two[0] > two[1]), "{names:?}");
    for (path, _) in &start {
        assert!(names.contains(path), "{path} was passed over");
    }
    assert!(!names.iter().any(|path| path.ends_with('z')), "{names:?}");
    assert!(names.contains(&format!("{NOTE}/m0")));

    // The same by the log, from the first to the last: whoever does what it
    // says has what the repo has, however much was written on the way.
    let mut mirror = Mirror::default();
    let last = std::cell::RefCell::new(Value::Null);
    let ops = pages(
        "ops",
        |cursor| {
            let mut more = vec![("limit", "9")];
            more.extend(cursor.map(|cursor| ("cursor", cursor)));
            let page = visit.get("listRepoOps", &more, Some(Mac::Commit));
            *last.borrow_mut() = page.json()["commit"].clone();
            page
        },
        |n| {
            if n < 5 {
                own.put(&format!("late{n}"), "written on the way");
                own.put(&format!("n{n:02}"), "changed on the way");
            }
        },
    );
    ops.iter().for_each(|op| mirror.apply(op));
    let last = last.into_inner();
    assert_eq!(last, own.commit());
    assert_eq!(mirror.data(), last["data"]);
    assert_eq!(
        mirror.records.into_iter().rev().collect::<Vec<_>>(),
        own.records()
    );
    let revs: Vec<&str> = ops.iter().map(|op| op["rev"].as_str().unwrap()).collect();
    assert!(revs.is_sorted());
}

#[test]
fn a_page_ends_at_a_quarter_of_a_mebibyte_and_has_one_entry_at_least() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let long = "x".repeat(100_000);
    for n in 0..5 {
        own.put(&format!("n{n}"), &long);
    }
    own.put("m", &"y".repeat(600_000));
    let most = 256 * 1024;
    for (method, list) in [("listRecords", "records"), ("listRepoOps", "ops")] {
        let sizes = std::cell::RefCell::new(Vec::new());
        let all = pages(
            list,
            |cursor| {
                let cursor: Vec<_> = cursor.map(|c| ("cursor", c)).into_iter().collect();
                let page = own.get(method, &cursor);
                let entries = page.json()[list].as_array().unwrap().len();
                sizes.borrow_mut().push((entries, page.body.len()));
                page
            },
            |_| {},
        );
        assert_eq!(all.len(), 6, "{method}");
        let sizes = sizes.into_inner();
        for (entries, length) in &sizes {
            assert!(
                *entries <= 1 || *length < most + 1024,
                "{method}: {sizes:?}"
            );
        }
        assert!(sizes.contains(&(2, sizes[0].1)), "{method}: {sizes:?}");
    }
}

#[test]
fn a_page_has_as_many_as_the_method_says_if_nobody_says_how_many() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let files: Vec<Value> = (0..501)
        .map(|n| scene.upload(format!("file {n}").as_bytes(), "text/plain"))
        .collect();
    let writes: Vec<Value> = (0..101)
        .map(|n| {
            let files = if n == 0 { &files[..] } else { &[] };
            json!({
                "$type": "com.atproto.space.applyWrites#create",
                "collection": NOTE, "rkey": format!("n{n}"), "value": {"files": files},
            })
        })
        .collect();
    let made = own.post("applyWrites", json!({"writes": writes}));
    assert_eq!(made.status, 200, "{}", made.text());
    for (method, list, many) in [
        ("listRecords", "records", 50),
        ("listRepoOps", "ops", 100),
        ("listBlobs", "cids", 500),
    ] {
        let page = own.get(method, &[("excludeValues", "true")]).json();
        assert_eq!(page[list].as_array().unwrap().len(), many, "{method}");
        assert!(page["cursor"].is_string(), "{method}");
        // It goes on from there to the end, and there is no more of it then.
        let more = [("cursor", page["cursor"].as_str().unwrap())];
        let rest = own.get(method, &[more[0], ("limit", "1000")]).json();
        let all = if method == "listBlobs" { 501 } else { 101 };
        let left = rest[list].as_array().unwrap().len();
        assert_eq!(left, all - many, "{method}");
        assert!(rest.get("cursor").is_none(), "{method}");
    }

    // One here already, and as many again of Kay's as a page has.
    for n in 0..50 {
        let space = scene.kay.space(&format!("s{n}"));
        let path = format!("{NOTE}/one");
        scene.server.write(&scene.ann, &space, &path, &note("one"));
    }
    let list = |more: &str| {
        let list = format!("com.atproto.space.listSpaces{more}");
        own.session.get(&list).json()
    };
    let page = list("");
    assert_eq!(page["spaces"].as_array().unwrap().len(), 50);
    assert_eq!(page["cursor"], page["spaces"][49]["space"]);
    let whole = list("?limit=100");
    assert_eq!(whole["spaces"].as_array().unwrap().len(), 51);
    assert!(whole.get("cursor").is_none());
}

#[test]
fn an_operation_has_its_record_with_it_while_that_is_what_is_there() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let first = own.put("a", "one");
    let one = own.commit();
    let second = own.put("a", "two");
    own.put("b", "gone");
    let there = json!({"collection": NOTE, "rkey": "b"});
    assert_eq!(own.post("deleteRecord", there).status, 200);
    let answer = own.get("listRepoOps", &[]).json();
    assert!(answer.get("cursor").is_none());
    assert_eq!(answer["commit"], own.commit());
    let ops = answer["ops"].as_array().unwrap();
    assert_eq!(
        ops[0],
        json!({
            "rev": one["rev"], "collection": NOTE, "rkey": "a",
            "cid": first["cid"], "prev": null,
        })
    );
    assert_eq!(ops[1]["value"], note("two"));
    assert_eq!(
        (&ops[1]["cid"], &ops[1]["prev"]),
        (&second["cid"], &first["cid"])
    );
    assert!(ops[2].get("value").is_none());
    assert_eq!(
        (&ops[3]["cid"], &ops[3]["prev"]),
        (&Value::Null, &ops[2]["cid"])
    );
    let bare = own.get("listRepoOps", &[("excludeValues", "true")]).json();
    assert!(bare["ops"][1].get("value").is_none());

    // After a revision is after all of it, and after the last is nothing.
    let after = |since: &str| {
        let answer = own.get("listRepoOps", &[("since", since)]).json();
        answer["ops"].as_array().unwrap().len()
    };
    assert_eq!(after(one["rev"].as_str().unwrap()), 3);
    assert_eq!(after(answer["commit"]["rev"].as_str().unwrap()), 0);
    assert_eq!(after("jzzzzzzzzzzzz"), 0);

    // Of a cursor and a revision, whichever is later counts.
    let from = |cursor: &str, since: &str| {
        let more = [("cursor", cursor), ("since", since)];
        let answer = own.get("listRepoOps", &more).json();
        answer["ops"].as_array().unwrap().len()
    };
    let revs: Vec<&str> = ops.iter().map(|op| op["rev"].as_str().unwrap()).collect();
    assert_eq!(from(&format!("{}/0", revs[0]), revs[2]), 1);
    assert_eq!(from(&format!("{}/0", revs[2]), revs[0]), 1);
    assert_eq!(from(&format!("{}/0", revs[1]), revs[1]), 2);
}

/// A method, what it is asked, and the name of the refusal.
type Wrong<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);

#[test]
fn what_a_question_says_wrongly_is_refused_by_name() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let visit = scene.visit(3);
    own.put("one", "one");
    let uri = format!("{}/{}/{NOTE}/one", scene.space, scene.ann.did);
    let one = [("collection", NOTE), ("rkey", "one")];
    let cid = Cid::of_raw(b"x").to_string();
    let questions: [(&str, Vec<(&str, &str)>); 7] = [
        ("getRecord", one.to_vec()),
        ("listRecords", vec![]),
        ("getLatestCommit", vec![]),
        ("listRepoOps", vec![]),
        ("getRepo", vec![]),
        ("listBlobs", vec![]),
        ("getBlob", vec![("cid", &cid)]),
    ];
    let refused = |reply: Reply, name: &str, what: &str| {
        assert_eq!(reply.error(), (400, name.into()), "{what}");
    };
    // The space and the repo, of every method, which come before who asks.
    for (method, more) in &questions {
        let ask = |space: Option<&str>, repo: Option<&str>| {
            let mut all: Vec<(&str, &str)> = Vec::new();
            all.extend(space.map(|space| ("space", space)));
            all.extend(repo.map(|repo| ("repo", repo)));
            all.extend(more);
            own.session.get(&home::target(method, &all))
        };
        let (space, did) = (scene.space.as_str(), scene.ann.did.as_str());
        assert_ne!(ask(Some(space), Some(did)).error().1, "InvalidRequest");
        for (space, repo) in [
            (None, Some(did)),
            (Some(space), None),
            (Some("at://nonsense"), Some(did)),
            (Some(&*uri), Some(did)),
            (Some(space), Some("ann.home.test")),
            (Some(space), Some("")),
            (Some(""), Some(did)),
        ] {
            let what = format!("{method}: {space:?} {repo:?}");
            refused(ask(space, repo), "InvalidRequest", &what);
        }
    }
    // What each has of its own.
    let invalid = "InvalidRequest";
    let cursor = "InvalidCursor";
    let far = format!("{}/9", "2222222222222");
    let wrong: [Wrong; 30] = [
        ("getRecord", &[("collection", NOTE)], invalid),
        ("getRecord", &[("rkey", "one")], invalid),
        (
            "getRecord",
            &[("collection", "notes"), ("rkey", "one")],
            invalid,
        ),
        (
            "getRecord",
            &[("collection", NOTE), ("rkey", "a/b")],
            invalid,
        ),
        (
            "getRecord",
            &[("collection", NOTE), ("rkey", "two")],
            "RecordNotFound",
        ),
        ("listRecords", &[("limit", "0")], invalid),
        ("listRecords", &[("limit", "1001")], invalid),
        ("listRecords", &[("limit", "-1")], invalid),
        ("listRecords", &[("limit", "ten")], invalid),
        ("listRecords", &[("limit", "99999999999999999999")], invalid),
        ("listRecords", &[("collection", "notes")], invalid),
        ("listRecords", &[("excludeValues", "perhaps")], invalid),
        ("listRecords", &[("cursor", "one")], cursor),
        ("listRecords", &[("cursor", "at:space/x")], cursor),
        ("listRepoOps", &[("limit", "0")], invalid),
        ("listRepoOps", &[("limit", "1001")], invalid),
        ("listRepoOps", &[("since", "yesterday")], invalid),
        ("listRepoOps", &[("cursor", "x/0")], cursor),
        ("listRepoOps", &[("cursor", "3jzfcijpj2z2a")], cursor),
        ("listRepoOps", &[("cursor", "3jzfcijpj2z2a/")], cursor),
        ("listRepoOps", &[("cursor", "3jzfcijpj2z2a/+1")], cursor),
        ("listRepoOps", &[("cursor", "3jzfcijpj2z2a/-1")], cursor),
        (
            "listRepoOps",
            &[("cursor", "3jzfcijpj2z2a/99999999999")],
            cursor,
        ),
        ("listRepoOps", &[("cursor", "3jzfcijpj2z2a/1/1")], cursor),
        ("listBlobs", &[("limit", "0")], invalid),
        ("listBlobs", &[("limit", "1001")], invalid),
        ("listBlobs", &[("cursor", "picture")], invalid),
        ("getBlob", &[], invalid),
        ("getBlob", &[("cid", "picture")], invalid),
        ("getBlob", &[("cid", &cid)], "BlobNotFound"),
    ];
    for (method, more, name) in wrong {
        refused(own.get(method, more), name, &format!("{method}: {more:?}"));
        let mac = match method {
            "getRecord" => Some(Mac::Record),
            "listRepoOps" => Some(Mac::Commit),
            _ => None,
        };
        refused(
            visit.get(method, more, mac),
            name,
            &format!("{method}: {more:?}"),
        );
    }

    // A cursor someone made up, which is well formed, goes on from where it
    // would be if there were such a thing.
    let from = |method: &str, cursor: &str, list: &str| {
        let page = own.get(method, &[("cursor", cursor)]).json();
        page[list].as_array().unwrap().len()
    };
    let after = format!("{}/{}/{NOTE}/two", scene.space, scene.ann.did);
    assert_eq!(from("listRecords", &after, "records"), 1);
    assert_eq!(from("listRecords", &uri, "records"), 0);
    // Said and left empty, it is as if it was not said.
    assert_eq!(from("listRecords", "", "records"), 1);
    assert_eq!(from("listRepoOps", "", "ops"), 1);
    // One of another repo or space comes after all of these or before them.
    let elsewhere = |did: &str| format!("at:space/{did}/com.example.room/main/{did}/{NOTE}/one");
    let above = elsewhere("did:web:zz.test");
    assert_eq!(from("listRecords", &above, "records"), 1);
    let below = elsewhere("did:plc:222222222222222222222222");
    assert_eq!(from("listRecords", &below, "records"), 0);
    assert_eq!(from("listRepoOps", &far, "ops"), 1);
    assert_eq!(from("listRepoOps", "jzzzzzzzzzzzz/0", "ops"), 0);
    assert_eq!(from("listBlobs", &cid, "cids"), 0);
}

#[test]
fn a_repo_that_nobody_wrote_to_is_not_found_where_there_is_a_commit_to_say() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let visit = scene.visit(3);
    for method in ["getLatestCommit", "listRepoOps", "getRepo"] {
        for reply in [
            own.get(method, &[]),
            visit.get(method, &[], Some(Mac::Commit)),
        ] {
            assert_eq!(reply.error(), (400, "RepoNotFound".into()), "{method}");
            assert_eq!(
                reply.json()["message"],
                format!("Could not find repo for space: {}", scene.space)
            );
            assert!(reply.header(Mac::Commit.header()).is_none(), "{method}");
        }
    }
    for (method, list) in [("listRecords", "records"), ("listBlobs", "cids")] {
        for reply in [own.get(method, &[]), visit.get(method, &[], None)] {
            assert_eq!(reply.text(), format!("{{\"{list}\":[]}}"));
        }
    }
    let one = [("collection", NOTE), ("rkey", "one")];
    let missing = visit.get("getRecord", &one, Some(Mac::Record));
    assert_eq!(missing.error(), (400, "RecordNotFound".into()));
}

#[test]
fn a_reader_checks_for_itself_that_each_answer_is_the_authors() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let visit = scene.visit(3);
    let written = own.put("one", "one");
    own.put("two", "two");
    let check = |reply: &Reply, mac: Mac| {
        assert_eq!(reply.status, 200, "{}", reply.text());
        let vary = reply.header("vary").unwrap().to_ascii_lowercase();
        assert!(vary.contains("accept-signature"), "{vary}");
        visit.syncer.check(reply, &scene.ann, mac).unwrap()
    };

    let commit = own.commit();
    let latest = visit.get("getLatestCommit", &[], Some(Mac::Commit));
    assert_eq!(latest.json(), json!({"commit": commit}));
    assert_eq!(check(&latest, Mac::Commit), commit_header(&commit));

    let ops = visit.get("listRepoOps", &[("limit", "1")], Some(Mac::Commit));
    assert_eq!(ops.json()["commit"], commit);
    assert_eq!(check(&ops, Mac::Commit), commit_header(&commit));

    let whole = visit.get("getRepo", &[], Some(Mac::Commit));
    assert_eq!(
        whole.header("content-type"),
        Some("application/vnd.dasl.star")
    );
    assert_eq!(check(&whole, Mac::Commit), commit_header(&commit));
    let (mirror, meta) = Mirror::of_archive(&whole.body);
    assert_eq!(mirror.data(), commit["data"]);
    let meta = Commit::from_star_meta(&meta).unwrap();
    assert_eq!(meta.header(), commit_header(&commit));

    let one = [("collection", NOTE), ("rkey", "one")];
    let record = visit.get("getRecord", &one, Some(Mac::Record));
    assert_eq!(
        check(&record, Mac::Record),
        format!(
            "uri=\"{}/{}/{NOTE}/one\", cid=\"{}\"",
            scene.space,
            scene.ann.did,
            written["cid"].as_str().unwrap()
        )
    );

    // One with a credential has to ask for one, and the account's own app may
    // ask or not. Another reader's is not this one's.
    let other = scene.visit(4);
    for (method, more, mac) in [
        ("getLatestCommit", &[][..], Mac::Commit),
        ("listRepoOps", &[], Mac::Commit),
        ("getRepo", &[], Mac::Commit),
        ("getRecord", &one[..], Mac::Record),
    ] {
        let refused = visit.get(method, more, None);
        assert_eq!(refused.error(), (400, "InvalidSpaceMac".into()), "{method}");
        let plain = own.get(method, more);
        assert_eq!(plain.status, 200, "{method}");
        assert!(plain.header("signature").is_none(), "{method}");
        assert!(plain.header(mac.header()).is_none(), "{method}");
        let path = format!("/xrpc/{}", own.target(method, more));
        let asked = own
            .session
            .call("GET", &path, &visit.syncer.accept(mac), "");
        check(&asked, mac);
        assert_eq!(asked.body, plain.body, "{method}");
        let theirs = other.get(method, more, Some(mac));
        assert!(visit.syncer.check(&theirs, &scene.ann, mac).is_err());
        assert!(other.syncer.check(&theirs, &scene.ann, mac).is_ok());
        // One that is asked for the wrong way is refused.
        let wrong = match mac {
            Mac::Commit => Mac::Record,
            Mac::Record => Mac::Commit,
        };
        let refused = visit.get(method, more, Some(wrong));
        assert_eq!(refused.error(), (400, "InvalidSpaceMac".into()), "{method}");
    }
    // Before a cursor that is wrong, and before there is nothing to find.
    let both = visit.get("listRepoOps", &[("cursor", "x")], Some(Mac::Record));
    assert_eq!(both.error(), (400, "InvalidSpaceMac".into()));
    let none = [("collection", NOTE), ("rkey", "none")];
    let both = visit.get("getRecord", &none, Some(Mac::Commit));
    assert_eq!(both.error(), (400, "InvalidSpaceMac".into()));
}

#[test]
fn an_answer_and_its_mac_are_of_one_moment_however_much_is_written() {
    let scene = Scene::new();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let app = Client::public(1);
            let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
            own.put("one", "at the start");
            // Not as fast as it could be, and no more than this: the server remembers 2,048
            // proofs of a session, and each write takes one. A reader that is slower than
            // that goes on with what is there.
            for n in 0..900 {
                if done.load(Ordering::SeqCst) {
                    return n;
                }
                std::thread::sleep(std::time::Duration::from_millis(4));
                own.put("one", &format!("{n}"));
                own.put(&format!("n{}", n % 7), &format!("{n}"));
            }
            900
        });
        let ends = Over(&done);
        let visit = scene.visit(3);
        space_support::until("nothing is written", || {
            visit.get("getLatestCommit", &[], Some(Mac::Commit)).status == 200
        });
        let one = [("collection", NOTE), ("rkey", "one")];
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..60 {
            let latest = visit.get("getLatestCommit", &[], Some(Mac::Commit));
            let over = visit
                .syncer
                .check(&latest, &scene.ann, Mac::Commit)
                .unwrap();
            assert_eq!(over, commit_header(&latest.json()["commit"]));
            seen.insert(over);

            // The log from the start comes to what the commit with it says.
            let ops = visit.get("listRepoOps", &[("limit", "1000")], Some(Mac::Commit));
            let over = visit.syncer.check(&ops, &scene.ann, Mac::Commit).unwrap();
            let ops = ops.json();
            assert_eq!(over, commit_header(&ops["commit"]));
            let mut mirror = Mirror::default();
            for op in ops["ops"].as_array().unwrap() {
                mirror.apply(op);
            }
            if ops.get("cursor").is_none() {
                assert_eq!(mirror.data(), ops["commit"]["data"]);
            }

            let whole = visit.get("getRepo", &[], Some(Mac::Commit));
            let over = visit.syncer.check(&whole, &scene.ann, Mac::Commit).unwrap();
            let (mirror, meta) = Mirror::of_archive(&whole.body);
            assert_eq!(over, Commit::from_star_meta(&meta).unwrap().header());
            let data = mirror.data();
            assert!(over.contains(data["$bytes"].as_str().unwrap()), "{over}");

            let record = visit.get("getRecord", &one, Some(Mac::Record));
            let over = visit
                .syncer
                .check(&record, &scene.ann, Mac::Record)
                .unwrap();
            let record = record.json();
            let mut bytes = Vec::new();
            let value = record["value"].to_string();
            assert!(
                solarpds_drisl::from_json(value.as_bytes())
                    .unwrap()
                    .encode(&mut bytes)
            );
            let cid = Cid::of_drisl(&bytes).to_string();
            assert_eq!(record["cid"], cid);
            assert!(over.contains(&cid), "{over}");
        }
        drop(ends);
        assert!(writer.join().unwrap() > 0);
        assert!(
            seen.len() > 5,
            "hardly anything was written: {}",
            seen.len()
        );
    });
}

#[test]
fn a_head_says_what_the_answer_would_and_sends_none_of_it() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let visit = scene.visit(3);
    let picture = scene.upload(b"a picture", "image/png");
    let record = json!({"$type": NOTE, "picture": picture});
    let more = json!({"collection": NOTE, "rkey": "one", "record": record});
    assert_eq!(own.post("putRecord", more).status, 200);
    let cid = picture["ref"]["$link"].as_str().unwrap();
    let one = [("collection", NOTE), ("rkey", "one")];
    for (method, more, mac) in [
        ("getRecord", &one[..], Some(Mac::Record)),
        ("getLatestCommit", &[], Some(Mac::Commit)),
        ("listRepoOps", &[], Some(Mac::Commit)),
        ("getRepo", &[], Some(Mac::Commit)),
        ("listRecords", &[], None),
        ("listBlobs", &[], None),
        ("getBlob", &[("cid", cid)], None),
        ("getBlob", &[("cid", "x")], None),
    ] {
        let whole = visit.get(method, more, mac);
        let mut headers = visit.syncer.headers(&scene.ann.did);
        if let Some(mac) = mac {
            headers += &visit.syncer.accept(mac);
        }
        let mut all = vec![
            ("space", scene.space.as_str()),
            ("repo", scene.ann.did.as_str()),
        ];
        all.extend_from_slice(more);
        let target = home::target(method, &all);
        let head = scene.server.ask("HEAD", &target, &headers, "");
        assert_eq!(head.status, whole.status, "{method}");
        assert_eq!(head.body, b"", "{method}");
        let without_date = |reply: &Reply| {
            let mut headers = reply.headers.clone();
            headers.retain(|(name, _)| name != "date");
            headers
        };
        assert_eq!(without_date(&head), without_date(&whole), "{method}");
        assert_eq!(
            head.header("content-length"),
            Some(&*whole.body.len().to_string()),
            "{method}"
        );
    }
}

#[test]
fn a_blob_is_given_out_for_the_record_in_that_repo_that_names_it_and_no_other() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let visit = scene.visit(3);
    let page = "<script>alert(1)</script>".as_bytes();
    let blob = scene.upload(page, "text/html");
    let cid = blob["ref"]["$link"].as_str().unwrap().to_owned();
    let elsewhere = scene.kay.space("other");
    let app = Client::public(2);
    let other = Own::of(&scene.server, &scene.ann, &app, &elsewhere);
    let ask = |own: &Own<'_>| own.get("getBlob", &[("cid", &cid)]);
    let nowhere = |reply: Reply| {
        assert_eq!(reply.error(), (400, "BlobNotFound".into()));
        assert_eq!(reply.json()["message"], "Blob not found");
    };
    // Taken in, and named by nothing.
    nowhere(ask(&own));
    let put = |own: &Own<'_>| {
        let more = json!({"collection": NOTE, "rkey": "page", "record": {"page": blob}});
        assert_eq!(own.post("putRecord", more).status, 200);
    };
    put(&other);
    nowhere(ask(&own));
    nowhere(visit.get("getBlob", &[("cid", &cid)], None));
    put(&own);
    for reply in [ask(&own), visit.get("getBlob", &[("cid", &cid)], None)] {
        assert_eq!((reply.status, &reply.body[..]), (200, page));
        for (name, value) in [
            ("content-type", "text/html"),
            ("x-content-type-options", "nosniff"),
            ("content-security-policy", "default-src 'none'; sandbox"),
            (
                "content-disposition",
                &format!("attachment; filename=\"{cid}\""),
            ),
            ("access-control-allow-origin", "*"),
            ("cache-control", "private, no-store"),
        ] {
            assert_eq!(reply.header(name), Some(value), "{name}");
        }
    }
    // It is whole whatever part is asked for, as a public one is.
    let target = own.target("getBlob", &[("cid", &cid)]);
    let part = own.session.call(
        "GET",
        &format!("/xrpc/{target}"),
        "Range: bytes=0-3\r\n",
        "",
    );
    assert_eq!((part.status, &part.body[..]), (200, page));
    // Nobody has it as a public one.
    let public = format!("com.atproto.sync.getBlob?did={}&cid={cid}", scene.ann.did);
    nowhere(scene.server.ask("GET", &public, "", ""));
    // And it goes with the record.
    let gone = json!({"collection": NOTE, "rkey": "page"});
    assert_eq!(own.post("deleteRecord", gone).status, 200);
    nowhere(ask(&own));
    assert_eq!(ask(&other).status, 200);
}

#[test]
fn a_blob_whose_file_is_gone_is_not_found_and_one_cut_short_is_not_sent() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let files = ["one file", "another file"].map(|file| {
        let blob = scene.upload(file.as_bytes(), "text/plain");
        let cid = blob["ref"]["$link"].as_str().unwrap().to_owned();
        let more = json!({"collection": NOTE, "rkey": cid, "record": {"file": blob}});
        assert_eq!(own.post("putRecord", more).status, 200);
        let store = scene.server.store();
        let account = scene.server.account(&scene.ann);
        let space = SpaceRef::new(&scene.space).unwrap();
        let head = store.space_head(&account, space).unwrap().unwrap();
        let kept = store.space_blob(&head, &Cid::parse(&cid).unwrap()).unwrap();
        (cid, kept.unwrap().path)
    });
    let [gone, short] = &files;
    let ask = |cid: &str| own.get("getBlob", &[("cid", cid)]);
    assert_eq!(ask(&gone.0).text(), "one file");
    std::fs::remove_file(&gone.1).unwrap();
    assert_eq!(ask(&gone.0).error(), (400, "BlobNotFound".into()));
    std::fs::write(&short.1, "another").unwrap();
    let refused = ask(&short.0);
    assert_eq!(refused.error(), (500, "InternalServerError".into()));
    assert!(!refused.text().contains("another"));
}

#[test]
fn the_blobs_of_a_repo_go_by_from_the_first_to_the_last_while_someone_writes() {
    let scene = Scene::new();
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let put = |n: usize| {
        let blob = scene.upload(format!("file {n}").as_bytes(), "text/plain");
        let cid = blob["ref"]["$link"].clone();
        let more = json!({
            "collection": NOTE, "rkey": format!("f{n}"), "record": {"file": [blob, blob]},
        });
        assert_eq!(own.post("putRecord", more).status, 200);
        cid.as_str().unwrap().to_owned()
    };
    let first: Vec<String> = (0..20).map(put).collect();
    let late = std::cell::RefCell::new(Vec::new());
    let seen = pages(
        "cids",
        |cursor| {
            let mut more = vec![("limit", "3")];
            more.extend(cursor.map(|cursor| ("cursor", cursor)));
            own.get("listBlobs", &more)
        },
        |n| late.borrow_mut().push(put(100 + n)),
    );
    let seen: Vec<&str> = seen.iter().map(|cid| cid.as_str().unwrap()).collect();
    for cid in &first {
        assert_eq!(seen.iter().filter(|one| *one == cid).count(), 1, "{cid}");
    }
    let late = late.into_inner();
    for cid in &seen {
        assert!(first.iter().chain(&late).any(|one| one == cid), "{cid}");
    }
    let bytes: Vec<Cid> = seen.iter().map(|cid| Cid::parse(cid).unwrap()).collect();
    assert!(
        bytes
            .windows(2)
            .all(|two| two[0].as_bytes() < two[1].as_bytes())
    );
}

#[test]
fn nothing_of_a_space_is_anywhere_in_what_is_public() {
    let scene = Scene::new();
    let app = Client::public(1);
    let session = scene.server.sign_in(
        &scene.ann,
        &app,
        "atproto space:*?authority=*&collection=* repo:* blob:*/*",
    );
    let own = Own {
        session,
        did: scene.ann.did.clone(),
        space: scene.space.clone(),
    };
    let post =
        |text: &str| json!({"$type": POST, "text": text, "createdAt": "2026-12-01T10:00:00Z"});
    let public = json!({"repo": scene.ann.did, "collection": POST, "rkey": "3jzfcijpj2z2a", "record": post("to all")});
    let made = own.session.post("com.atproto.repo.putRecord", &public);
    assert_eq!(made.status, 200, "{}", made.text());
    let did = scene.ann.did.as_str();
    let ask = |target: &str| {
        let reply = scene.server.ask("GET", target, "", "");
        (reply.status, reply.body)
    };
    let blob = scene.upload(b"between us", "text/plain");
    let cid = blob["ref"]["$link"].as_str().unwrap();
    let questions = [
        format!("com.atproto.sync.getRepo?did={did}"),
        format!("com.atproto.sync.getLatestCommit?did={did}"),
        format!("com.atproto.sync.getRepoStatus?did={did}"),
        "com.atproto.sync.listRepos".into(),
        format!("com.atproto.sync.listBlobs?did={did}"),
        format!("com.atproto.sync.getBlob?did={did}&cid={cid}"),
        format!("com.atproto.sync.getRecord?did={did}&collection={POST}&rkey=3jzfcijpj2z2b"),
        format!("com.atproto.repo.describeRepo?repo={did}"),
        format!("com.atproto.repo.listRecords?repo={did}&collection={POST}"),
        format!("com.atproto.repo.listRecords?repo={did}&collection={NOTE}"),
        format!("com.atproto.repo.getRecord?repo={did}&collection={POST}&rkey=3jzfcijpj2z2b"),
    ];
    let before: Vec<_> = questions.iter().map(|q| ask(q)).collect();
    let missing = || own.session.get("com.atproto.repo.listMissingBlobs").text();
    let none_missing = missing();
    let seq = scene.server.store().event_range().unwrap();

    let mut secret = post("to a few");
    secret["file"] = blob.clone();
    let more = json!({"collection": POST, "rkey": "3jzfcijpj2z2b", "record": secret});
    assert_eq!(own.post("putRecord", more).status, 200);
    own.put("one", "one");
    let gone = json!({"collection": NOTE, "rkey": "one"});
    assert_eq!(own.post("deleteRecord", gone).status, 200);

    for (question, before) in questions.iter().zip(before) {
        assert_eq!(ask(question), before, "{question}");
    }
    assert_eq!(missing(), none_missing);
    // The firehose has nothing new to tell.
    assert_eq!(scene.server.store().event_range().unwrap(), seq);
}
