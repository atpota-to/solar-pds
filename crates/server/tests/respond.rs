//! What each request is answered with, checked without a socket in sight.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::{Repo, TempDir};
use serde_json::Value as Json;
use solarpds_drisl::{Cid, Encoder};
use solarpds_http::{Head, Length, parse, write_head};
use solarpds_mst::MemoryStore;
use solarpds_repo::{CarReader, Commit};
use solarpds_server::{App, Body, Config, Response, respond};
use solarpds_store::{ImportOptions, MAX_BLOB_LEN, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::json_to_value;
use std::collections::BTreeMap;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const XRPC: &str = "/xrpc/com.atproto";

fn app_with(dir: &TempDir, repos: &[&Repo]) -> App {
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    for repo in repos {
        store
            .import_repo(&mut &repo.car()[..], &ImportOptions::default())
            .unwrap();
    }
    App::new(
        store,
        Config {
            hostname: "pds.test".into(),
        },
    )
    .unwrap()
}

fn send(app: &App, method: &str, target: &str, headers: &str) -> Response {
    let bytes = format!("{method} {target} HTTP/1.1\r\nHost: pds.test\r\n{headers}\r\n");
    let (request, _) = parse(bytes.as_bytes(), 16 * 1024)
        .unwrap_or_else(|e| panic!("{target}: {e}"))
        .unwrap();
    let response = respond(app, &request);
    // Whatever it is, it can be put on the wire.
    let headers: Vec<(&str, &str)> = response
        .headers
        .iter()
        .map(|(n, v)| (*n, v.as_ref()))
        .collect();
    let head = Head {
        status: response.status,
        length: Length::Known(0),
        keep_alive: true,
        date: None,
        headers: &headers,
    };
    assert!(write_head(&mut Vec::new(), &head), "{target}: {headers:?}");
    // And anyone may read it.
    assert_eq!(header(&response, "access-control-allow-origin"), Some("*"));
    response
}

fn get(app: &App, target: &str) -> Response {
    send(app, "GET", target, "")
}

fn header<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.as_ref())
}

fn bytes(response: &Response) -> &[u8] {
    match &response.body {
        Body::Bytes(bytes) => bytes,
        Body::File(..) => panic!("an open file where bytes were expected"),
        Body::Repo(_) => panic!("a repo export where bytes were expected"),
        Body::Blob(..) => panic!("a blob where bytes were expected"),
        Body::Length(_) => panic!("a length where bytes were expected"),
        Body::Subscribe { .. } => panic!("a subscription where bytes were expected"),
    }
}

fn json(response: &Response) -> Json {
    assert_eq!(header(response, "content-type"), Some("application/json"));
    serde_json::from_slice(bytes(response))
        .unwrap_or_else(|e| panic!("{e}: {:?}", String::from_utf8_lossy(bytes(response))))
}

/// Checks a refusal: its status, its error name, and that it says something.
fn refused(response: &Response, status: u16, error: &str) -> String {
    assert_eq!(
        response.status,
        status,
        "{:?}",
        String::from_utf8_lossy(bytes(response))
    );
    let body = json(response);
    assert_eq!(body["error"], error);
    let message = body["message"].as_str().unwrap().to_owned();
    assert!(!message.is_empty());
    assert_eq!(body.as_object().unwrap().len(), 2);
    message
}

#[test]
fn the_server_describes_itself() {
    let dir = TempDir::new("describe");
    let app = app_with(&dir, &[]);
    let response = get(&app, "/xrpc/com.atproto.server.describeServer");
    assert_eq!(response.status, 200);
    let body = json(&response);
    assert_eq!(body["did"], "did:web:pds.test");
    assert_eq!(body["availableUserDomains"], Json::Array(vec![]));
    assert_eq!(body["inviteCodeRequired"], true);
    assert_eq!(body["blobUploadLimit"], MAX_BLOB_LEN);

    let health = get(&app, "/xrpc/_health");
    assert_eq!(json(&health)["version"], env!("CARGO_PKG_VERSION"));

    let front = get(&app, "/");
    assert_eq!(front.status, 200);
    assert!(
        header(&front, "content-type")
            .unwrap()
            .starts_with("text/plain")
    );
    assert!(
        std::str::from_utf8(bytes(&front))
            .unwrap()
            .contains("atproto")
    );
}

/// Whoever watches the server hears that its store cannot be read, and of nothing else
/// that they did not hear before.
#[test]
fn health_asks_the_store() {
    let dir = TempDir::new("health");
    let app = app_with(&dir, &[]);
    let version = env!("CARGO_PKG_VERSION");
    let is_well = || {
        let health = get(&app, "/xrpc/_health");
        let said = std::str::from_utf8(bytes(&health)).unwrap();
        match health.status {
            200 => assert_eq!(said, format!("{{\"version\":\"{version}\"}}")),
            503 => assert_eq!(
                said,
                format!("{{\"version\":\"{version}\",\"error\":\"Service Unavailable\"}}")
            ),
            other => panic!("{other}: {said}"),
        }
        assert_eq!(header(&health, "content-type"), Some("application/json"));
        health.status == 200
    };
    assert!(is_well());
    let other = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    other
        .execute_batch("ALTER TABLE power RENAME TO elsewhere")
        .unwrap();
    assert!(!is_well());
    refused(&get(&app, "/xrpc/_status"), 500, "InternalServerError");
    other
        .execute_batch("ALTER TABLE elsewhere RENAME TO power")
        .unwrap();
    assert!(is_well());

    // A file that is cut short, as by a card that is failing. What was read of it before is
    // still in memory, and is good until somebody writes.
    other
        .execute_batch("CREATE TABLE another (one); PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.file("s.db"))
        .unwrap();
    file.set_len(5000).unwrap();
    assert!(!is_well());
}

#[test]
fn a_host_name_that_could_not_be_in_a_did_is_refused() {
    for hostname in [
        "",
        "a b",
        "pds.test/",
        "pds.test:2583",
        "caf\u{e9}.test",
        "a\r\nb",
    ] {
        let dir = TempDir::new("hostname");
        let store = Store::open(&dir.file("s.db")).unwrap();
        let config = Config {
            hostname: hostname.into(),
        };
        assert!(App::new(store, config).is_err(), "{hostname:?}");
    }
}

#[test]
fn every_record_can_be_fetched() {
    let dir = TempDir::new("get-record");
    let repo = Repo::build(DID, 300, 11);
    let app = app_with(&dir, &[&repo]);
    for (path, (cid, stored)) in &repo.records {
        let (collection, rkey) = path.split_once('/').unwrap();
        // The DID's colons encoded, as a careful client sends them.
        let target = format!(
            "{XRPC}.repo.getRecord?repo={}&collection={collection}&rkey={rkey}",
            DID.replace(':', "%3A")
        );
        let response = get(&app, &target);
        assert_eq!(response.status, 200, "{path}");
        let body = json(&response);
        assert_eq!(body["uri"], format!("at://{DID}/{path}"));
        assert_eq!(body["cid"], cid.to_string());
        assert_eq!(body.as_object().unwrap().len(), 3);
        // The value, turned back into the binary form, is the stored record.
        let mut again = Vec::new();
        assert!(json_to_value(&body["value"]).unwrap().encode(&mut again));
        assert_eq!(&again, stored, "{path}");

        // Asking for the version it is gives the same; any other, nothing.
        let same = get(&app, &format!("{target}&cid={cid}"));
        assert_eq!(bytes(&same), bytes(&response));
        let other = get(&app, &format!("{target}&cid={}", repo.commit_cid));
        refused(&other, 400, "RecordNotFound");
    }
}

#[test]
fn a_record_that_is_not_there() {
    let dir = TempDir::new("no-record");
    let repo = Repo::build(DID, 20, 12);
    let app = app_with(&dir, &[&repo]);
    let at = |repo: &str, collection: &str, rkey: &str| {
        format!("{XRPC}.repo.getRecord?repo={repo}&collection={collection}&rkey={rkey}")
    };
    for target in [
        at(DID, "app.bsky.feed.post", "3jzfcijpj2z2a"),
        at(DID, "app.bsky.feed.nothing", "self"),
        at(DID, "app.bsky.actor.profile", "selfish"),
        // An account that is not here, and a handle, which is not yet a way
        // to find one.
        at(
            "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb",
            "app.bsky.actor.profile",
            "self",
        ),
        at("alice.test", "app.bsky.actor.profile", "self"),
    ] {
        let message = refused(&get(&app, &target), 400, "RecordNotFound");
        assert!(message.contains("at://"), "{message}");
    }
    for (target, about) in [
        (
            format!("{XRPC}.repo.getRecord?collection=a.b.c&rkey=x"),
            "repo",
        ),
        (
            format!("{XRPC}.repo.getRecord?repo={DID}&rkey=x"),
            "collection",
        ),
        (
            format!("{XRPC}.repo.getRecord?repo={DID}&collection=a.b.c"),
            "rkey",
        ),
        (at("not%20a%20did", "a.b.c", "x"), "repo"),
        (at("did:plc:", "a.b.c", "x"), "repo"),
        (at(DID, "notansid", "x"), "collection"),
        (at(DID, "a.b.c", "has%2Fslash"), "rkey"),
        (at(DID, "a.b.c", ".."), "rkey"),
        (at(DID, "a.b.c", "x") + "&cid=notacid", "cid"),
        (at(DID, "a.b.c", "x") + "&rkey=y", "rkey"),
        (at(DID, "a.b.c", "x") + "&repo=%ff", "encoded"),
    ] {
        let message = refused(&get(&app, &target), 400, "InvalidRequest");
        assert!(message.contains(about), "{target}: {message}");
    }
}

/// Follows a listing page by page. Returns the record keys in the order
/// they came, and how many pages it took.
fn list(app: &App, did: &str, collection: &str, extra: &str) -> (Vec<String>, usize) {
    let (mut keys, mut pages) = (Vec::new(), 0);
    let mut cursor: Option<String> = None;
    loop {
        let mut target =
            format!("{XRPC}.repo.listRecords?repo={did}&collection={collection}{extra}");
        if let Some(cursor) = &cursor {
            target += &format!("&cursor={cursor}");
        }
        let response = get(app, &target);
        assert_eq!(response.status, 200, "{target}");
        let body = json(&response);
        pages += 1;
        for record in body["records"].as_array().unwrap() {
            let uri = record["uri"].as_str().unwrap();
            let rkey = uri.rsplit('/').next().unwrap();
            assert_eq!(uri, format!("at://{did}/{collection}/{rkey}"));
            assert!(record["cid"].is_string() && record["value"].is_object());
            keys.push(rkey.to_owned());
        }
        match body.get("cursor") {
            Some(next) => {
                // A cursor is the key of the last record on its page.
                assert_eq!(next.as_str(), keys.last().map(String::as_str));
                cursor = Some(next.as_str().unwrap().to_owned());
            }
            None => return (keys, pages),
        }
        assert!(pages < 10_000);
    }
}

#[test]
fn listings_page_through_a_collection() {
    let dir = TempDir::new("list");
    let repo = Repo::build(DID, 400, 13);
    let app = app_with(&dir, &[&repo]);
    let collection = "app.bsky.feed.like";
    let mut rising: Vec<String> = repo
        .records
        .keys()
        .filter_map(|path| path.strip_prefix("app.bsky.feed.like/"))
        .map(str::to_owned)
        .collect();
    rising.sort();
    let mut falling = rising.clone();
    falling.reverse();
    assert!(rising.len() > 100);

    // Newest first unless asked otherwise.
    assert_eq!(list(&app, DID, collection, "&limit=7").0, falling);
    assert_eq!(
        list(&app, DID, collection, "&limit=7&reverse=false").0,
        falling
    );
    assert_eq!(
        list(&app, DID, collection, "&limit=7&reverse=true").0,
        rising
    );
    // The default page is 50 and the largest 100.
    let (keys, pages) = list(&app, DID, collection, "");
    assert_eq!((keys, pages), (falling.clone(), rising.len() / 50 + 1));
    assert_eq!(
        list(&app, DID, collection, "&limit=100").1,
        rising.len() / 100 + 1
    );
    assert_eq!(list(&app, DID, collection, "&limit=1").0, falling);

    // A page holds what the single-record call would give for each.
    let page = json(&get(
        &app,
        &format!("{XRPC}.repo.listRecords?repo={DID}&collection={collection}&limit=3"),
    ));
    for record in page["records"].as_array().unwrap() {
        let rkey = record["uri"].as_str().unwrap().rsplit('/').next().unwrap();
        let one = json(&get(
            &app,
            &format!("{XRPC}.repo.getRecord?repo={DID}&collection={collection}&rkey={rkey}"),
        ));
        assert_eq!(&one, record);
    }

    // Nothing there is an empty list, not an error.
    let none = json(&get(
        &app,
        &format!("{XRPC}.repo.listRecords?repo={DID}&collection=app.bsky.feed.nothing"),
    ));
    assert_eq!(none, serde_json::json!({ "records": [] }));
    // A cursor past the end, or one that is no key at all, likewise.
    for cursor in ["2222222222222", "%00", "zzzzzzzzzzzzzzzz&reverse=true"] {
        let target =
            format!("{XRPC}.repo.listRecords?repo={DID}&collection={collection}&cursor={cursor}");
        assert_eq!(
            json(&get(&app, &target))["records"],
            Json::Array(vec![]),
            "{cursor}"
        );
    }
}

/// An empty value is the same as none, as the reference implementation
/// reads it. Asked with nothing in it, every parameter that may be left out
/// gives what leaving it out gives; one that may not is still missing.
#[test]
fn an_empty_parameter_is_no_parameter() {
    let dir = TempDir::new("empty-params");
    let repo = Repo::build(DID, 120, 16);
    let app = app_with(&dir, &[&repo]);
    let (path, _) = repo.records.iter().nth(3).unwrap();
    let (collection, rkey) = path.split_once('/').unwrap();
    let list = format!("{XRPC}.repo.listRecords?repo={DID}&collection={collection}&limit=5");
    let record = format!("{XRPC}.repo.getRecord?repo={DID}&collection={collection}&rkey={rkey}");
    for (plain, empty) in [
        (list.clone(), format!("{list}&cursor=")),
        (list.clone(), format!("{list}&reverse=")),
        (
            list.replace("&limit=5", ""),
            list.replace("&limit=5", "&limit="),
        ),
        (record.clone(), format!("{record}&cid=")),
        (
            format!("{XRPC}.sync.listRepos"),
            format!("{XRPC}.sync.listRepos?cursor=&limit="),
        ),
    ] {
        let (plain, empty) = (get(&app, &plain), get(&app, &empty));
        assert_eq!(plain.status, 200);
        assert_eq!(bytes(&plain), bytes(&empty));
    }
    let repo_target = format!("{XRPC}.sync.getRepo?did={DID}");
    assert_eq!(
        drain(&app, get(&app, &format!("{repo_target}&since="))),
        drain(&app, get(&app, &repo_target))
    );
    for target in [
        format!("{XRPC}.sync.getRepo?did="),
        format!("{XRPC}.repo.getRecord?repo={DID}&collection={collection}&rkey="),
    ] {
        let message = refused(&get(&app, &target), 400, "InvalidRequest");
        assert!(message.contains("needs a"), "{target}: {message}");
    }
}

#[test]
fn a_listing_that_cannot_be_given() {
    let dir = TempDir::new("list-refused");
    let repo = Repo::build(DID, 20, 14);
    let app = app_with(&dir, &[&repo]);
    let base = format!("{XRPC}.repo.listRecords?repo={DID}&collection=app.bsky.feed.like");
    for (extra, about) in [
        ("&limit=0", "less than 1"),
        ("&limit=101", "greater than 100"),
        ("&limit=99999999999999999999", "whole number"),
        ("&limit=-1", "whole number"),
        ("&limit=1.5", "whole number"),
        ("&limit=ten", "whole number"),
        ("&limit=%2B5", "whole number"),
        ("&limit=5&limit=5", "more than once"),
        ("&reverse=yes", "true or false"),
        ("&reverse=1", "true or false"),
        ("&reverse=TRUE", "true or false"),
        ("&cursor=a&cursor=b", "more than once"),
    ] {
        let message = refused(&get(&app, &format!("{base}{extra}")), 400, "InvalidRequest");
        assert!(message.contains(about), "{extra}: {message}");
    }
    let unknown = format!(
        "{XRPC}.repo.listRecords?repo=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb&collection=app.bsky.feed.like"
    );
    let message = refused(&get(&app, &unknown), 400, "InvalidRequest");
    assert!(message.contains("Could not find repo"), "{message}");
}

/// A hundred large records would make a hundred megabytes of JSON. The page
/// stops when it is big enough, and nothing is lost by that: the cursor
/// carries on from where it stopped.
#[test]
fn a_listing_of_large_records_stays_small() {
    let dir = TempDir::new("list-large");
    let mut records = BTreeMap::new();
    for n in 0..60u64 {
        // Each one different, so each has its own CID.
        let mut bytes = Vec::new();
        Encoder::new(&mut bytes)
            .map(3)
            .text("n")
            .int(n as i64)
            .text("text")
            .text(&"x".repeat(100_000))
            .text("$type")
            .text("app.bsky.feed.post");
        let rkey = Tid::from_parts(1_700_000_000_000_000 + n, 0).unwrap();
        records.insert(
            format!("app.bsky.feed.post/{rkey}"),
            (Cid::of_drisl(&bytes), bytes),
        );
    }
    let repo = Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_800_000_000_000_000, 0).unwrap(),
    );
    let app = app_with(&dir, &[&repo]);
    let target =
        format!("{XRPC}.repo.listRecords?repo={DID}&collection=app.bsky.feed.post&limit=100");
    let first = get(&app, &target);
    let size = bytes(&first).len();
    assert!(size < 1_200_000, "{size}");
    let page = json(&first);
    assert!(page["records"].as_array().unwrap().len() < 20);
    assert!(page["cursor"].is_string());
    // Every record still turns up exactly once.
    let (keys, pages) = list(&app, DID, "app.bsky.feed.post", "&limit=100");
    assert_eq!(keys.len(), 60);
    assert!(pages >= 6, "{pages}");
    let mut sorted = keys.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 60);
}

/// Reads a CAR file into its root and its blocks.
fn car(bytes: &[u8]) -> (Cid, Vec<(Cid, Vec<u8>)>) {
    let reader = CarReader::new(bytes).unwrap();
    assert_eq!(reader.roots().len(), 1);
    let root = reader.roots()[0];
    let blocks = reader
        .map(|block| {
            let (cid, data) = block.unwrap();
            assert!(cid.matches(data));
            (cid, data.to_vec())
        })
        .collect();
    (root, blocks)
}

/// The proof for a record is enough, with nothing else, to find the record
/// from the signed commit; and for a record that is not there, enough to
/// see that it is not.
#[test]
fn proofs_stand_on_their_own() {
    let dir = TempDir::new("proof");
    let repo = Repo::build(DID, 500, 15);
    let app = app_with(&dir, &[&repo]);
    let prove = |collection: &str, rkey: &str| {
        let response = get(
            &app,
            &format!("{XRPC}.sync.getRecord?did={DID}&collection={collection}&rkey={rkey}"),
        );
        assert_eq!(response.status, 200);
        assert_eq!(
            header(&response, "content-type"),
            Some("application/vnd.ipld.car")
        );
        let (root, blocks) = car(bytes(&response));
        assert_eq!(root, repo.commit_cid);
        assert_eq!(blocks[0].0, repo.commit_cid);
        let commit = Commit::decode(&blocks[0].1).unwrap();
        commit.verify(&repo.key.public()).unwrap();
        let mut held = MemoryStore::new();
        for (cid, data) in &blocks {
            held.put(*cid, data.clone());
        }
        let key = format!("{collection}/{rkey}");
        // With only these blocks: no "missing node" on the way.
        let found = solarpds_mst::get(&mut held, &commit.data, key.as_bytes()).unwrap();
        (found, held, blocks.len())
    };
    for (path, (cid, stored)) in repo.records.iter().step_by(7) {
        let (collection, rkey) = path.split_once('/').unwrap();
        let (found, held, count) = prove(collection, rkey);
        assert_eq!(found, Some(*cid), "{path}");
        assert_eq!(held.bytes(cid), Some(stored.as_slice()));
        // The commit, the record, and one node per layer of a small tree.
        assert!((3..=10).contains(&count), "{count} blocks for {path}");
    }
    for (collection, rkey) in [
        ("app.bsky.feed.post", "2222222222222"),
        ("app.bsky.feed.post", "zzzzzzzzzzzzz"),
        ("a.b.c", "self"),
        ("zz.zz.zz", "self"),
    ] {
        let (found, _, count) = prove(collection, rkey);
        assert_eq!(found, None);
        assert!((2..=9).contains(&count));
    }
    let missing = get(
        &app,
        &format!(
            "{XRPC}.sync.getRecord?did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb&collection=a.b.c&rkey=x"
        ),
    );
    refused(&missing, 400, "RepoNotFound");
    refused(
        &get(
            &app,
            &format!("{XRPC}.sync.getRecord?did={DID}&collection=a.b.c"),
        ),
        400,
        "InvalidRequest",
    );
}

/// Takes all of a repo export out of the store, as the listener would.
fn drain(app: &App, response: Response) -> Vec<u8> {
    assert_eq!(response.status, 200);
    assert_eq!(
        header(&response, "content-type"),
        Some("application/vnd.ipld.car")
    );
    let Body::Repo(mut export) = response.body else {
        panic!("not a repo export");
    };
    let mut out = Vec::new();
    while app
        .store()
        .export_next(&mut export, &mut out, 10_000)
        .unwrap()
    {}
    out
}

#[test]
fn a_repo_is_served_whole_or_since_a_revision() {
    let dir = TempDir::new("get-repo");
    let repo = Repo::build(DID, 300, 16);
    let app = app_with(&dir, &[&repo]);
    let mut whole = Vec::new();
    app.store().export_repo(DID, &mut whole).unwrap();
    let base = format!("{XRPC}.sync.getRepo?did={DID}");
    assert_eq!(drain(&app, get(&app, &base)), whole);
    let (root, blocks) = car(&whole);
    assert_eq!(root, repo.commit_cid);
    assert_eq!(blocks.len(), repo.blocks().len());

    // Since a revision before the repo's own: everything. Since its own:
    // the commit alone.
    assert_eq!(
        drain(&app, get(&app, &format!("{base}&since=2222222222222"))),
        whole
    );
    let newest = drain(
        &app,
        get(&app, &format!("{base}&since={}", repo.commit.rev)),
    );
    let (root, blocks) = car(&newest);
    assert_eq!((root, blocks.len()), (repo.commit_cid, 1));

    refused(
        &get(&app, &format!("{base}&since=yesterday")),
        400,
        "InvalidRequest",
    );
    refused(
        &get(&app, &format!("{XRPC}.sync.getRepo")),
        400,
        "InvalidRequest",
    );
    refused(
        &get(&app, &format!("{XRPC}.sync.getRepo?did=nope")),
        400,
        "InvalidRequest",
    );
    let message = refused(
        &get(
            &app,
            &format!("{XRPC}.sync.getRepo?did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"),
        ),
        400,
        "RepoNotFound",
    );
    assert!(message.contains("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"));
}

#[test]
fn what_is_hosted_here() {
    let dir = TempDir::new("hosted");
    let dids = [
        "did:plc:cccccccccccccccccccccccc",
        "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
        "did:web:example.com",
        "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb",
    ];
    let repos: Vec<Repo> = dids
        .iter()
        .enumerate()
        .map(|(i, did)| Repo::build(did, 5, i as u64))
        .collect();
    let app = app_with(&dir, &repos.iter().collect::<Vec<_>>());
    for repo in &repos {
        let latest = json(&get(
            &app,
            &format!("{XRPC}.sync.getLatestCommit?did={}", repo.did),
        ));
        assert_eq!(
            latest,
            serde_json::json!({ "cid": repo.commit_cid.to_string(), "rev": repo.commit.rev.to_string() })
        );
        let status = json(&get(
            &app,
            &format!("{XRPC}.sync.getRepoStatus?did={}", repo.did),
        ));
        assert_eq!(
            status,
            serde_json::json!({ "did": repo.did, "active": true, "rev": repo.commit.rev.to_string() })
        );
    }
    for call in ["getLatestCommit", "getRepoStatus"] {
        let unknown = get(
            &app,
            &format!("{XRPC}.sync.{call}?did=did:plc:dddddddddddddddddddddddd"),
        );
        refused(&unknown, 400, "RepoNotFound");
        refused(
            &get(&app, &format!("{XRPC}.sync.{call}")),
            400,
            "InvalidRequest",
        );
    }

    // All of them, then two at a time.
    let all = json(&get(&app, &format!("{XRPC}.sync.listRepos")));
    let listed = all["repos"].as_array().unwrap();
    assert_eq!(listed.len(), 4);
    assert!(all.get("cursor").is_none());
    for entry in listed {
        let repo = repos.iter().find(|r| entry["did"] == r.did).unwrap();
        assert_eq!(
            entry,
            &serde_json::json!({
                "did": repo.did,
                "head": repo.commit_cid.to_string(),
                "rev": repo.commit.rev.to_string(),
                "active": true,
            })
        );
    }
    let mut seen = Vec::new();
    let mut cursor = String::new();
    for expected in [2, 2, 0] {
        let page = json(&get(
            &app,
            &format!("{XRPC}.sync.listRepos?limit=2{cursor}"),
        ));
        let repos = page["repos"].as_array().unwrap();
        assert_eq!(repos.len(), expected);
        seen.extend(repos.iter().map(|r| r["did"].as_str().unwrap().to_owned()));
        match page.get("cursor") {
            Some(next) => cursor = format!("&cursor={}", next.as_str().unwrap()),
            None => assert_eq!(expected, 0),
        }
    }
    let mut sorted: Vec<&str> = dids.to_vec();
    sorted.sort();
    assert_eq!(seen, sorted);
    refused(
        &get(&app, &format!("{XRPC}.sync.listRepos?limit=1001")),
        400,
        "InvalidRequest",
    );
    refused(
        &get(&app, &format!("{XRPC}.sync.listRepos?limit=0")),
        400,
        "InvalidRequest",
    );
}

#[test]
fn requests_for_what_is_not_here() {
    let dir = TempDir::new("routing");
    let repo = Repo::build(DID, 5, 17);
    let app = app_with(&dir, &[&repo]);
    // Calls this server does not have, whichever way they are asked.
    for method in ["GET", "POST", "PUT"] {
        for target in [
            "/xrpc/com.atproto.server.createAccount",
            "/xrpc/app.bsky.feed.getTimeline?limit=5",
            "/xrpc/",
            "/xrpc/com.atproto.sync.getRepo/",
            "/xrpc/COM.ATPROTO.SYNC.GETREPO",
        ] {
            refused(&send(&app, method, target, ""), 501, "MethodNotImplemented");
        }
    }
    // A call it does have, asked the wrong way.
    let wrong = send(&app, "POST", &format!("{XRPC}.sync.getRepo?did={DID}"), "");
    let message = refused(&wrong, 400, "InvalidRequest");
    assert_eq!(message, "Incorrect HTTP method (POST) expected GET");
    // And a procedure asked for with GET.
    let wrong = send(&app, "GET", "/xrpc/com.atproto.server.createSession", "");
    let message = refused(&wrong, 400, "InvalidRequest");
    assert_eq!(message, "Incorrect HTTP method (GET) expected POST");
    // HEAD is GET without the body, which is the listener's doing; the
    // answer here is the same.
    let head = send(
        &app,
        "HEAD",
        &format!("{XRPC}.sync.getLatestCommit?did={DID}"),
        "",
    );
    let full = get(&app, &format!("{XRPC}.sync.getLatestCommit?did={DID}"));
    assert_eq!(bytes(&head), bytes(&full));

    for target in ["/nothing", "/xrpc", "/xrpcx/_health", "//"] {
        refused(&get(&app, target), 404, "NotFound");
    }
    let not_allowed = send(&app, "DELETE", "/", "");
    refused(&not_allowed, 405, "MethodNotAllowed");
    assert_eq!(header(&not_allowed, "allow"), Some("GET, HEAD, OPTIONS"));
}

#[test]
fn a_browser_is_told_it_may_ask() {
    let dir = TempDir::new("cors");
    let app = app_with(&dir, &[]);
    for target in [
        "/xrpc/com.atproto.repo.getRecord",
        "/xrpc/anything.at.all",
        "/",
        "*",
    ] {
        let response = send(
            &app,
            "OPTIONS",
            target,
            "Origin: https://app.example\r\nAccess-Control-Request-Method: POST\r\n\
             Access-Control-Request-Headers: authorization, content-type, atproto-proxy\r\n",
        );
        assert_eq!(response.status, 204);
        assert!(bytes(&response).is_empty());
        assert_eq!(
            header(&response, "access-control-allow-headers"),
            Some("authorization, content-type, atproto-proxy")
        );
        assert!(
            header(&response, "access-control-allow-methods")
                .unwrap()
                .contains("POST")
        );
        assert!(header(&response, "access-control-max-age").is_some());
    }
    // With no headers asked about, none are named. With some that could not
    // be sent back as they are, likewise.
    for headers in [
        "",
        "Access-Control-Request-Headers: caf\u{e9}\r\n",
        "Access-Control-Request-Headers:\r\n",
    ] {
        let response = send(&app, "OPTIONS", "/", headers);
        assert_eq!(response.status, 204);
        assert_eq!(header(&response, "access-control-allow-headers"), None);
    }
}

/// A proof is several reads: the commit, the tree on the way to the key,
/// and the record. Another connection committing between two of them must
/// not leave a proof that mixes two states of the repo.
#[test]
fn a_proof_is_read_from_one_moment() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let dir = TempDir::new("proof-race");
    // Two states of the same account. Every key is in both, with different
    // records, so each state's proof needs its own nodes and record.
    let one = Repo::build(DID, 60, 1);
    let mut records = BTreeMap::new();
    for (n, path) in one.records.keys().enumerate() {
        let bytes = common::record_bytes(&format!("the other state, {n}"));
        records.insert(path.clone(), (Cid::of_drisl(&bytes), bytes));
    }
    let two = Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_800_000_000_000_000, 0).unwrap(),
    );
    let app = app_with(&dir, &[&one]);
    let path = dir.file("s.db");

    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        let states: Vec<_> = [&one, &two]
            .iter()
            .map(|repo| {
                (
                    repo.commit_cid,
                    repo.commit_bytes.clone(),
                    repo.commit.data,
                    repo.nodes.clone(),
                    repo.records.clone(),
                )
            })
            .collect();
        std::thread::spawn(move || {
            let mut conn = rusqlite::Connection::open(&path).unwrap();
            conn.busy_timeout(Duration::from_secs(10)).unwrap();
            conn.pragma_update(None, "synchronous", "OFF").unwrap();
            let mut turn = 1;
            while !stop.load(Ordering::Relaxed) {
                let (commit, commit_bytes, data, nodes, records) = &states[turn % 2];
                turn += 1;
                let tx = conn.transaction().unwrap();
                tx.execute(
                    "UPDATE account SET commit_cid = ?1, commit_bytes = ?2, data_cid = ?3",
                    (
                        commit.as_bytes().as_slice(),
                        commit_bytes.as_slice(),
                        data.as_bytes().as_slice(),
                    ),
                )
                .unwrap();
                tx.execute("DELETE FROM node", []).unwrap();
                tx.execute("DELETE FROM record", []).unwrap();
                for (cid, bytes) in nodes {
                    tx.execute(
                        "INSERT INTO node (account, cid, bytes, rev) VALUES (1, ?1, ?2, 5)",
                        (cid.as_bytes().as_slice(), bytes.as_slice()),
                    )
                    .unwrap();
                }
                for (path, (cid, bytes)) in records {
                    let (collection, rkey) = path.split_once('/').unwrap();
                    tx.execute(
                        "INSERT INTO record (account, collection, rkey, cid, bytes, rev) \
                         VALUES (1, ?1, ?2, ?3, ?4, 5)",
                        (
                            collection,
                            rkey,
                            cid.as_bytes().as_slice(),
                            bytes.as_slice(),
                        ),
                    )
                    .unwrap();
                }
                tx.commit().unwrap();
            }
        })
    };

    let keys: Vec<&String> = one.records.keys().collect();
    let began = Instant::now();
    let mut asked = 0usize;
    let mut problem = None;
    while began.elapsed() < Duration::from_secs(3) && problem.is_none() {
        let (collection, rkey) = keys[asked % keys.len()].split_once('/').unwrap();
        asked += 1;
        let response = get(
            &app,
            &format!("{XRPC}.sync.getRecord?did={DID}&collection={collection}&rkey={rkey}"),
        );
        if response.status != 200 {
            problem = Some(format!(
                "status {} after {asked}: {}",
                response.status,
                String::from_utf8_lossy(bytes(&response))
            ));
            break;
        }
        let (root, blocks) = car(bytes(&response));
        let commit = Commit::decode(&blocks[0].1).unwrap();
        let mut held = MemoryStore::new();
        for (cid, data) in &blocks {
            held.put(*cid, data.clone());
        }
        let key = format!("{collection}/{rkey}");
        match solarpds_mst::get(&mut held, &commit.data, key.as_bytes()) {
            Ok(Some(cid)) if held.bytes(&cid).is_some() && root == blocks[0].0 => {}
            other => {
                problem = Some(format!(
                    "after {asked} proofs, one did not stand on its own blocks: {other:?}"
                ));
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    if let Some(problem) = problem {
        panic!("{problem}");
    }
    assert!(asked > 50, "only {asked} proofs in three seconds");
}

/// A DID document as the PLC directory serves one.
fn did_doc(did: &str, handle: &str, key: &str) -> String {
    format!(
        r##"{{"@context":["https://www.w3.org/ns/did/v1","https://w3id.org/security/multikey/v1"],
            "id":"{did}","alsoKnownAs":["at://{handle}"],
            "verificationMethod":[{{"id":"{did}#atproto","type":"Multikey","controller":"{did}",
              "publicKeyMultibase":"{key}"}}],
            "service":[{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer",
              "serviceEndpoint":"https://pds.test"}}]}}"##
    )
}

fn set_identity(app: &App, did: &str, handle: Option<&str>, doc: &str) {
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    app.store().set_identity(did, handle, &bytes, 1).unwrap();
}

#[test]
fn a_repo_described_and_found_by_handle() {
    let dir = TempDir::new("describe-repo");
    let repo = Repo::build(DID, 40, 31);
    let app = app_with(&dir, &[&repo]);
    let describe = |repo: &str| get(&app, &format!("{XRPC}.repo.describeRepo?repo={repo}"));

    // Until the owner gives the document, there is nothing to describe.
    let message = refused(&describe(DID), 400, "InvalidRequest");
    assert!(message.contains("Could not resolve DID"), "{message}");
    refused(
        &describe("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"),
        400,
        "RepoNotFound",
    );
    refused(&describe("alice.test"), 400, "RepoNotFound");
    refused(&describe("not_a_handle"), 400, "InvalidRequest");

    let key = repo.key.public().to_multikey();
    let doc = did_doc(DID, "Alice.Test", &key);
    set_identity(&app, DID, Some("alice.test"), &doc);
    let mut collections: Vec<String> = repo
        .records
        .keys()
        .map(|path| path.split_once('/').unwrap().0.to_owned())
        .collect();
    collections.dedup();
    for asked in [DID, "alice.test", "ALICE.test"] {
        let body = json(&describe(asked));
        assert_eq!(body["handle"], "alice.test");
        assert_eq!(body["did"], DID);
        assert_eq!(body["didDoc"], serde_json::from_str::<Json>(&doc).unwrap());
        assert_eq!(body["collections"], serde_json::json!(collections));
        assert_eq!(body["handleIsCorrect"], true);
        assert_eq!(body.as_object().unwrap().len(), 5);
    }
    // A handle the document does not give is not correct.
    set_identity(&app, DID, Some("bob.test"), &doc);
    assert_eq!(json(&describe("bob.test"))["handleIsCorrect"], false);
    // No handle at all is the reference's placeholder.
    set_identity(&app, DID, None, &doc);
    let body = json(&describe(DID));
    assert_eq!(
        (body["handle"].as_str(), body["handleIsCorrect"].as_bool()),
        (Some("handle.invalid"), Some(false))
    );

    // A handle works wherever a repo is named, and what comes back names the
    // DID.
    set_identity(&app, DID, Some("alice.test"), &doc);
    let (path, (cid, _)) = repo.records.iter().next().unwrap();
    let (collection, rkey) = path.split_once('/').unwrap();
    let record = json(&get(
        &app,
        &format!("{XRPC}.repo.getRecord?repo=alice.test&collection={collection}&rkey={rkey}"),
    ));
    assert_eq!(record["uri"], format!("at://{DID}/{path}"));
    assert_eq!(record["cid"], cid.to_string());
    let page = json(&get(
        &app,
        &format!("{XRPC}.repo.listRecords?repo=alice.test&collection=app.bsky.feed.post&limit=2"),
    ));
    assert_eq!(page["records"].as_array().unwrap().len(), 2);
    assert!(
        page["records"][0]["uri"]
            .as_str()
            .unwrap()
            .starts_with(&format!("at://{DID}/"))
    );
    let missing = get(
        &app,
        &format!("{XRPC}.repo.getRecord?repo=nobody.test&collection={collection}&rkey={rkey}"),
    );
    refused(&missing, 400, "RecordNotFound");
}

#[test]
fn the_handle_check() {
    let dir = TempDir::new("well-known");
    let repo = Repo::build(DID, 5, 32);
    let app = app_with(&dir, &[&repo]);
    let ask = |host: &str, method: &str| -> Response {
        let bytes = format!("{method} /.well-known/atproto-did HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let (request, _) = parse(bytes.as_bytes(), 16 * 1024).unwrap().unwrap();
        respond(&app, &request)
    };
    let not_found = |response: &Response| {
        assert_eq!(response.status, 404);
        assert_eq!(bytes(response), b"User not found");
    };
    not_found(&ask("alice.test", "GET"));
    set_identity(
        &app,
        DID,
        Some("alice.test"),
        &did_doc(DID, "alice.test", &repo.key.public().to_multikey()),
    );
    for host in ["alice.test", "ALICE.TEST", "alice.test:443"] {
        let response = ask(host, "GET");
        assert_eq!(response.status, 200, "{host}");
        assert_eq!(
            header(&response, "content-type"),
            Some("text/plain; charset=utf-8")
        );
        assert_eq!(bytes(&response), DID.as_bytes());
        assert_eq!(ask(host, "HEAD").status, 200);
    }
    for host in [
        "bob.test",
        "pds.test",
        "127.0.0.1",
        "alice.test:",
        "[::1]:80",
        "a_b.test",
    ] {
        not_found(&ask(host, "GET"));
    }
}

#[test]
fn blobs_are_listed_and_served() {
    let dir = TempDir::new("blobs-served");
    let blobs = vec![
        (b"\x89PNG small".to_vec(), "image/png"),
        (vec![7u8; 100_000], "image/jpeg\r\nx-evil: 1"),
        (b"third".to_vec(), "video/mp4"),
    ];
    let repo = Repo::build_with_blobs(DID, 20, 33, &blobs);
    let app = app_with(&dir, &[&repo]);
    let account = app.store().account(DID).unwrap().unwrap();
    let mut cids: Vec<Cid> = blobs.iter().map(|(b, _)| Cid::of_raw(b)).collect();
    cids.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let blob = |cid: &Cid| get(&app, &format!("{XRPC}.sync.getBlob?did={DID}&cid={cid}"));

    // Listed before any is here: this is what the repo needs.
    let listed = json(&get(&app, &format!("{XRPC}.sync.listBlobs?did={DID}")));
    let want: Vec<String> = cids.iter().map(Cid::to_string).collect();
    assert_eq!(listed, serde_json::json!({ "cids": want }));
    let first = json(&get(
        &app,
        &format!("{XRPC}.sync.listBlobs?did={DID}&limit=2"),
    ));
    assert_eq!(first["cids"], serde_json::json!(want[..2]));
    let rest = json(&get(
        &app,
        &format!(
            "{XRPC}.sync.listBlobs?did={DID}&limit=2&cursor={}",
            first["cursor"].as_str().unwrap()
        ),
    ));
    assert_eq!(rest, serde_json::json!({ "cids": want[2..] }));
    let since_head = get(
        &app,
        &format!("{XRPC}.sync.listBlobs?did={DID}&since={}", repo.commit.rev),
    );
    assert_eq!(json(&since_head), serde_json::json!({ "cids": [] }));

    for cid in &cids {
        refused(&blob(cid), 400, "BlobNotFound");
    }
    for (bytes, _) in &blobs {
        app.store().add_blob(&account, &mut &bytes[..]).unwrap();
    }
    for (bytes, mime) in &blobs {
        let cid = Cid::of_raw(bytes);
        let response = blob(&cid);
        assert_eq!(response.status, 200);
        let Body::Blob(path, size) = &response.body else {
            panic!("not a blob");
        };
        assert_eq!(std::fs::read(path).unwrap(), *bytes);
        assert_eq!(*size, bytes.len() as u64);
        // A type that could not be sent as it is goes as plain bytes.
        let sent = if mime.contains('\r') {
            "application/octet-stream"
        } else {
            mime
        };
        assert_eq!(header(&response, "content-type"), Some(sent));
        assert_eq!(
            header(&response, "content-disposition"),
            Some(format!("attachment; filename=\"{cid}\"").as_str())
        );
        assert_eq!(
            header(&response, "content-security-policy"),
            Some("default-src 'none'; sandbox")
        );
    }

    // Bytes that are here but that no record names are not served.
    refused(&blob(&Cid::of_raw(b"nobody's")), 400, "BlobNotFound");
    refused(
        &get(
            &app,
            &format!(
                "{XRPC}.sync.getBlob?did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb&cid={}",
                cids[0]
            ),
        ),
        400,
        "RepoNotFound",
    );
    for (target, about) in [
        (format!("{XRPC}.sync.getBlob?did={DID}&cid=nope"), "cid"),
        (format!("{XRPC}.sync.getBlob?did={DID}"), "cid"),
        (
            format!("{XRPC}.sync.listBlobs?did={DID}&cursor=nope"),
            "cursor",
        ),
        (
            format!("{XRPC}.sync.listBlobs?did={DID}&limit=1001"),
            "limit",
        ),
        (
            format!("{XRPC}.sync.listBlobs?did={DID}&since=soon"),
            "since",
        ),
    ] {
        let message = refused(&get(&app, &target), 400, "InvalidRequest");
        assert!(message.contains(about), "{target}: {message}");
    }
}
