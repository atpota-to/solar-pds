//! Permission sets written out, against what the reference makes of the same
//! ones: small ones made to try a rule each, and real ones as their
//! publishers have them.
//!
//! The one difference is that the permissions for spaces are left out, since
//! this server has none.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde_json::{Value, json};
use solarpds_oauth::include::{Include, PermissionSet, SetError, dns_name, sets_asked};
use solarpds_oauth::scope::{MAX_GRANTED_LEN, Scope};

const VECTORS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/vectors/oauth");

fn read(file: &str) -> Value {
    serde_json::from_slice(&std::fs::read(format!("{VECTORS}/{file}")).unwrap()).unwrap()
}

/// A document as the server has it, in the data model.
fn document(json: &Value) -> solarpds_drisl::Value {
    solarpds_drisl::from_json(&serde_json::to_vec(json).unwrap()).unwrap()
}

fn include(scope: &str) -> Include<'_> {
    match Scope::parse(scope) {
        Scope::Include(include) => include,
        other => panic!("{scope}: {other:?}"),
    }
}

/// The scopes of a vector, but for the ones for spaces.
fn without_spaces(scopes: &Value) -> Vec<&str> {
    scopes
        .as_array()
        .unwrap()
        .iter()
        .map(|scope| scope.as_str().unwrap())
        .filter(|scope| !scope.starts_with("space:"))
        .collect()
}

/// What a set comes to, a scope for each permission given.
fn expand(set: &PermissionSet, include: &Include<'_>) -> Vec<String> {
    let list = set.expand(include.aud.as_deref()).unwrap();
    let scopes: Vec<String> = list
        .split(' ')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    for scope in &scopes {
        // Each is a scope, already in its normal form.
        let read = Scope::parse(scope);
        assert!(matches!(read, Scope::Repo { .. } | Scope::Rpc { .. }));
        assert_eq!(read.canonical(), *scope);
    }
    scopes
}

#[test]
fn a_set_comes_to_what_the_reference_says() {
    let vectors = read("scopes.json");
    let cases = vectors["includes"].as_array().unwrap();
    assert_eq!(cases.len(), vectors["counts"]["includes"]);
    for case in cases {
        let include = include(case["include"].as_str().unwrap());
        let doc = json!({
            "$type": "com.atproto.lexicon.schema",
            "lexicon": 1,
            "id": include.nsid,
            "defs": { "main": case["permissionSet"] },
        });
        let set = PermissionSet::read(&include.nsid, &document(&doc)).unwrap();
        assert_eq!(
            expand(&set, &include),
            without_spaces(&case["scopes"]),
            "{case}"
        );
    }
}

#[test]
fn the_sets_people_publish_come_to_what_the_reference_says() {
    let expected = read("permission-sets/_expected-expansions.json");
    let cases = expected["cases"].as_array().unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for case in cases {
        let name = case["set"].as_str().unwrap();
        seen.insert(format!("{name}.json"));
        let record = read(&format!("permission-sets/{name}.json"));
        let main = &record["value"]["defs"]["main"];
        let document = document(&record["value"]);
        // The file is what the publisher signed for, byte for byte.
        let mut bytes = Vec::new();
        assert!(document.encode(&mut bytes));
        assert_eq!(
            solarpds_drisl::Cid::of_drisl(&bytes).to_string(),
            record["cid"]
        );
        let set = PermissionSet::read(name, &document).unwrap();
        assert_eq!(set.title.as_deref(), main["title"].as_str(), "{name}");
        assert_eq!(set.detail.as_deref(), main["detail"].as_str(), "{name}");
        let scope = case["scope"].as_str().unwrap();
        assert_eq!(Scope::parse(scope).canonical(), case["normalized"]);
        assert_eq!(
            expand(&set, &include(scope)),
            without_spaces(&case["scopes"]),
            "{scope}"
        );
    }
    // Every set in the folder has been read.
    for file in std::fs::read_dir(format!("{VECTORS}/permission-sets")).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        assert!(name.starts_with('_') || seen.contains(&name), "{name}");
    }
}

#[test]
fn a_set_is_looked_for_at_one_name() {
    for (nsid, name) in [
        ("app.bsky.authFullApp", Some("_lexicon.bsky.app")),
        ("app.bsky.feed.authX", Some("_lexicon.feed.bsky.app")),
        (
            "com.example.a.b.c.authX",
            Some("_lexicon.c.b.a.example.com"),
        ),
        ("app.bsky", None),
        ("", None),
        ("app.bsky.*", None),
        ("app..bsky.x", None),
    ] {
        assert_eq!(dns_name(nsid).as_deref(), name, "{nsid}");
    }
    // An NSID can be longer than any name the DNS holds.
    let part = "a".repeat(61);
    let long = |parts: usize| format!("{}x", format!("{part}.").repeat(parts));
    assert!(dns_name(&long(3)).is_some());
    assert_eq!(dns_name(&long(4)), None);
}

#[test]
fn only_so_many_sets_are_looked_up_for_one_request() {
    let of = |count: usize| {
        let sets: Vec<String> = (0..count).map(|n| format!("include:a.b.set{n}")).collect();
        format!("atproto {}", sets.join(" "))
    };
    assert_eq!(sets_asked(&of(8)).unwrap().len(), 8);
    assert!(sets_asked(&of(9)).is_err());
    // The same one again is not one more. For another service it is.
    let again = "atproto include:a.b.set include:a.b.set include?nsid=a.b.set repo:* \
                 include:a.b.set?aud=did:web:example.com%23x include:nonsense";
    let sets = sets_asked(again).unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!((&*sets[0].nsid, sets[0].aud.as_deref()), ("a.b.set", None));
    assert_eq!(sets[1].aud.as_deref(), Some("did:web:example.com#x"));
}

/// A set `com.example.auth` with these permissions.
fn set_of(permissions: Value) -> Result<PermissionSet, SetError> {
    let doc = json!({
        "$type": "com.atproto.lexicon.schema",
        "lexicon": 1,
        "id": "com.example.auth",
        "defs": { "main": { "type": "permission-set", "permissions": permissions } },
    });
    PermissionSet::read("com.example.auth", &document(&doc))
}

#[test]
fn a_set_can_only_be_so_long() {
    let one = |n: usize| json!({ "type": "permission", "resource": "repo", "collection": [format!("com.example.c{n}")] });
    assert!(set_of((0..64).map(one).collect()).is_ok());
    assert_eq!(set_of((0..65).map(one).collect()), Err(SetError::TooLong));
    let names: Vec<String> = (0..1000).map(|n| format!("com.example.c{n}")).collect();
    let wide = json!([{ "type": "permission", "resource": "repo", "collection": names }]);
    assert_eq!(set_of(wide), Err(SetError::TooLong));

    // An `aud` goes in once for each permission that needs it, so a short
    // request and a short set could come to far more than both.
    let calls: Value = (0..64)
        .map(|n| json!({ "type": "permission", "resource": "rpc", "lxm": [format!("com.example.c{n}")], "inheritAud": true }))
        .collect();
    let set = set_of(calls).unwrap();
    assert!(set.expand(Some("did:web:example.com#svc")).unwrap().len() < MAX_GRANTED_LEN / 2);
    let long = format!("did:web:example.com#{}", "a".repeat(4000));
    assert_eq!(set.expand(Some(&long)), Err(SetError::TooLong));
    assert_eq!(set.expand(None).unwrap(), "");
}

#[test]
fn the_official_permission_set_is_read() {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/atproto-interop-tests/",
        "lexicon/catalog/permission-set.json"
    );
    let mut doc: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    // The file is a lexicon as it is written, and this is what makes a
    // record of one.
    doc["$type"] = json!("com.atproto.lexicon.schema");
    let id = doc["id"].as_str().unwrap().to_owned();
    let set = PermissionSet::read(&id, &document(&doc)).unwrap();
    assert_eq!(set.title.as_deref(), Some("Example for Moderation"));
    assert_eq!(set.detail.as_deref(), Some("Create moderation reports"));
    // It is a good set that comes to nothing, here as in the reference: all
    // it names is outside `example.lexicon`, and a set may give only what is
    // under its own name.
    for scope in [
        format!("include:{id}"),
        format!("include:{id}?aud=did:web:example.com%23svc"),
    ] {
        assert_eq!(expand(&set, &include(&scope)), [""; 0], "{scope}");
    }
}
