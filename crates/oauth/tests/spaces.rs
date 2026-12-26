//! `space:` scopes against the reference's answers, in
//! `tests/vectors/spaces/scopes.json`: what counts as one, its normal form,
//! what each lets through, which scope a refusal names, and what a type's
//! declaration and a permission set come to.
//!
//! Where this differs on purpose the case is listed here with the reason, and
//! a case that is listed and does not differ is a mistake too.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::value;
use serde_json::{Value, json};
use solarpds_oauth::include::PermissionSet;
use solarpds_oauth::scope::{
    Action, ListError, MAX_GRANTED_LEN, Permissions, Scope, SpaceNeed, SpaceTarget, check_list,
    needed_space,
};
use solarpds_oauth::space_type::{SpaceType, TypeError, declared, needed};
use solarpds_syntax::SpaceRef;

/// Someone signed in, who keeps none of the spaces that are asked about.
const ME: &str = "did:plc:mmmmmmmmmmmmmmmmmmmmmmmm";
/// Who keeps most of them.
const KEEPER: &str = "did:plc:abcdefghijklmnopqrstuvwx";

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/spaces/scopes.json"
    );
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn cases<'v>(vectors: &'v Value, name: &str) -> &'v Vec<Value> {
    let cases = vectors[name].as_array().unwrap();
    assert_eq!(cases.len(), vectors["counts"][name], "{name}");
    cases
}

/// A scope in its normal form, or nothing if it is not one for spaces.
fn normal(text: &str) -> Option<String> {
    match Scope::parse(text) {
        scope @ Scope::Space(_) => Some(scope.canonical()),
        Scope::Unknown(_) => None,
        other => panic!("{text}: {other:?}"),
    }
}

/// Whether the reference takes this for the DID of someone who could keep a
/// space, and this server does not: only the two kinds atproto accounts have
/// are taken, a `did:plc` as the directory writes them and a `did:web` that is
/// a plain host name.
fn keeps_nothing(case: &Value) -> bool {
    let authority = case["parsed"]["authority"].as_str().unwrap_or_default();
    let is_web = |host: &str| {
        host == "localhost"
            || host.starts_with("localhost%3A")
            || (host.contains('.') && !host.contains([':', '%']))
    };
    authority.starts_with("did:")
        && !authority.strip_prefix("did:web:").is_some_and(is_web)
        && !authority
            .strip_prefix("did:plc:")
            .is_some_and(|id| id.len() == 24 && !id.contains(|c: char| c.is_ascii_uppercase()))
}

#[test]
fn a_scope_for_spaces_is_read_and_written_as_the_reference_does() {
    /// One more `?` than there should be, which the reference loses.
    const TWO_MARKS: &str = "space:net.example.rooms??action=read";
    /// A DID with a port. The reference leaves the `%` it should have
    /// escaped, and its normal form reads back as another DID.
    const PORT: &str = "space:net.example.rooms?authority=did:web:localhost%253A8080";
    let vectors = vectors();
    let (mut read, mut otherwise) = (0, Vec::new());
    for case in cases(&vectors, "syntax") {
        let text = case["scope"].as_str().unwrap();
        let theirs = case["normalized"].as_str();
        assert_eq!(case["valid"], theirs.is_some(), "{text}");
        let ours = normal(text);
        if keeps_nothing(case) || text == TWO_MARKS {
            assert!(theirs.is_some(), "{text}");
            assert_eq!(ours, None, "{text}");
            otherwise.push(text);
            continue;
        }
        if text == PORT {
            assert_ne!(ours.as_deref(), theirs);
            assert_eq!(ours.as_deref(), Some(text));
            otherwise.push(text);
        } else {
            assert_eq!(ours.as_deref(), theirs, "{text}");
        }
        // The normal form is a scope, and is its own normal form.
        if let Some(ours) = ours {
            read += 1;
            assert_eq!(normal(&ours).as_ref(), Some(&ours), "{text}");
            assert_eq!(check_list(&ours), Ok(()), "{text}");
        }
    }
    assert_eq!(read + otherwise.len() - 1, 115);
    assert_eq!(otherwise.len(), 10, "{otherwise:#?}");
}

/// A question of the vectors: the spaces it is about, and what is wanted
/// there.
fn question(asked: &Value) -> (SpaceTarget<'_>, SpaceNeed<'_>) {
    let text = |name: &str| asked[name].as_str().unwrap();
    let action = |name: &str| match name {
        "create" => Action::Create,
        "update" => Action::Update,
        "delete" => Action::Delete,
        other => panic!("{other}"),
    };
    let need = match asked["action"].as_str() {
        Some("read") => SpaceNeed::Read,
        Some("read_self") => SpaceNeed::ReadSelf,
        Some(other) => SpaceNeed::Record(action(other), text("collection")),
        None => SpaceNeed::Manage(action(text("manage"))),
    };
    let space = SpaceTarget {
        kind: text("spaceType"),
        authority: text("authority"),
        skey: text("skey"),
    };
    (space, need)
}

#[test]
fn a_list_lets_through_what_the_reference_lets_through() {
    let vectors = vectors();
    let mut answers = 0;
    for case in cases(&vectors, "grants") {
        let scopes = case["scopes"].as_str().unwrap();
        let may = Permissions::new(scopes.into());
        for (name, want) in [("allowed", true), ("refused", false)] {
            for asked in case[name].as_array().unwrap() {
                let asked = asked.as_str().unwrap();
                let (space, need) = question(&vectors["requests"][asked]);
                assert_eq!(may.space(ME, space, need), want, "{asked} by {scopes}");
                answers += 1;
            }
        }
    }
    assert_eq!(answers, vectors["counts"]["answers"]);
}

#[test]
fn a_refusal_names_the_narrowest_scope_that_would_have_done() {
    let vectors = vectors();
    let needs = vectors["needed"].as_object().unwrap();
    assert_eq!(needs.len(), vectors["counts"]["requests"]);
    for (asked, theirs) in needs {
        let (space, need) = question(&vectors["requests"][asked]);
        let ours = needed_space(space, need);
        assert_eq!(ours, *theirs, "{asked}");
        // It is in its normal form, and is enough.
        assert_eq!(normal(&ours).as_ref(), Some(&ours));
        assert!(Permissions::new(ours).space(ME, space, need), "{asked}");
    }
}

#[test]
fn self_is_whoever_signed_in_and_nobody_else() {
    let space = "at:space/did:plc:abcdefghijklmnopqrstuvwx/net.example.rooms/main";
    let space = SpaceRef::new(space).unwrap();
    let write = SpaceNeed::Record(Action::Create, "net.example.a");
    for scope in [
        "space:net.example.rooms?collection=net.example.a",
        "space:net.example.rooms?authority=self&skey=main&collection=*",
    ] {
        let may = Permissions::new(scope.into());
        assert!(may.space(KEEPER, space, write), "{scope}");
        assert!(may.space(KEEPER, space, SpaceNeed::Read), "{scope}");
        assert!(!may.space(ME, space, write), "{scope}");
        assert!(!may.space(ME, space, SpaceNeed::ReadSelf), "{scope}");
        // A list of everyone's is not a list of one's own.
        let all = SpaceTarget::listed(Some("net.example.rooms"), None);
        assert!(!may.space(KEEPER, all, SpaceNeed::ReadSelf), "{scope}");
    }
    let own = Permissions::new("space:net.example.rooms".into());
    let listed = SpaceTarget::listed(Some("net.example.rooms"), Some(KEEPER));
    assert!(own.space(KEEPER, listed, SpaceNeed::ReadSelf));
    assert!(!own.space(ME, listed, SpaceNeed::ReadSelf));
}

/// What an app was given before there were spaces here has no scope for them
/// in it, whatever it asked for then.
#[test]
fn no_other_scope_reaches_into_a_space() {
    let vectors = vectors();
    let everything = "atproto transition:generic transition:email transition:chat.bsky repo:* \
                      blob:*/* account:repo?action=manage account:status?action=manage identity:* \
                      rpc:*?aud=did:web:example.com%23svc rpc:com.atproto.space.getRecord?aud=* \
                      rpc:com.atproto.space.createRecord?aud=*";
    for scope in everything.split(' ') {
        assert!(!matches!(Scope::parse(scope), Scope::Unknown(_)), "{scope}");
    }
    let may = Permissions::new(everything.into());
    for (name, asked) in vectors["requests"].as_object().unwrap() {
        let (space, need) = question(asked);
        for me in [ME, KEEPER] {
            assert!(!may.space(me, space, need), "{name}");
        }
    }
}

/// A token for another server is a way into the spaces there.
#[test]
fn only_a_scope_that_names_them_gets_tokens_for_methods_of_spaces() {
    let host = "did:web:pds.example.com#atproto_pds";
    let generic = Permissions::new("atproto transition:generic transition:chat.bsky".into());
    let every = Permissions::new("atproto rpc:*?aud=did:web:pds.example.com%23atproto_pds".into());
    let named = Permissions::new("atproto rpc:com.atproto.space.getRecord?aud=*".into());
    for lxm in [
        "com.atproto.space.getRecord",
        "COM.ATPROTO.Space.getRecord",
        "com.atproto.memberspace.getMembers",
        "com.atproto.managedspace.x",
        "com.atproto.personalspace.createSpace",
        "com.atproto.space.",
    ] {
        assert!(!generic.rpc(host, lxm), "{lxm}");
        assert!(every.rpc(host, lxm), "{lxm}");
        assert_eq!(
            named.rpc(host, lxm),
            lxm == "com.atproto.space.getRecord",
            "{lxm}"
        );
    }
    for lxm in [
        "com.atproto.spaces.x",
        "com.atproto.space",
        "com.atproto.repo.getRecord",
    ] {
        assert!(generic.rpc(host, lxm), "{lxm}");
    }
}

/// The lexicon document of a type of space that lists these.
fn declaration(nsid: &str, main: &Value) -> solarpds_drisl::Value {
    value(&json!({
        "$type": "com.atproto.lexicon.schema",
        "lexicon": 1,
        "id": nsid,
        "defs": {"main": main},
    }))
}

/// A type of space that lists these collections.
fn space_type(nsid: &str, collections: &Value) -> SpaceType {
    let main = json!({"type": "space", "key": "any", "collections": collections});
    SpaceType::read(nsid, &declaration(nsid, &main)).unwrap()
}

#[test]
fn a_types_collections_go_into_the_scopes_that_leave_them_open() {
    /// Scopes that let an app write nothing. The reference writes the
    /// collections into these too, where they say nothing, and has to find the
    /// declaration first. Here they are left as they are.
    const ONLY_READ: [&str; 2] = [
        "space:net.example.rooms?action=read",
        "space:net.example.rooms?action=read_self",
    ];
    let vectors = vectors();
    for case in cases(&vectors, "issued") {
        let scope = case["scope"].as_str().unwrap();
        let types = [space_type("net.example.rooms", &case["declared"])];
        let ours = declared(scope, &types).unwrap();
        // The reference writes the account in for `self` as well, which here
        // is asked about when the scope is used.
        let user = case["user"].as_str().unwrap();
        let theirs = case["issued"].as_str().unwrap();
        let theirs = theirs.replace(&format!("authority={user}"), "authority=self");
        if ONLY_READ.contains(&scope) {
            assert_eq!(ours, scope);
            assert_ne!(normal(&ours), normal(&theirs), "{case}");
        } else {
            assert_eq!(normal(&ours), normal(&theirs), "{case}");
        }
    }
}

#[test]
fn only_a_scope_that_would_write_needs_its_types_declaration() {
    for (list, want) in [
        ("atproto space:a.b.c", &["a.b.c"][..]),
        ("space:a.b.c?action=create", &["a.b.c"]),
        (
            "space:a.b.c?action=read&action=delete&authority=*",
            &["a.b.c"],
        ),
        ("space:a.b.c?manage=create", &["a.b.c"]),
        (
            "space:a.b.c space:a.b.d space:a.b.c?authority=*",
            &["a.b.c", "a.b.d"],
        ),
        ("space:a.b.c?action=read", &[]),
        ("space:a.b.c?action=read_self&manage=create", &[]),
        ("space:a.b.c?collection=a.b.d", &[]),
        ("space:*", &[]),
        ("space:*?authority=*", &[]),
        ("space:a.b.c?bad=1 repo:a.b.c include:a.b.c", &[]),
    ] {
        assert_eq!(needed([list], 8).unwrap(), want, "{list}");
    }
    // Those of several lists are counted together.
    let lists = ["space:a.b.c space:a.b.d", "space:a.b.d space:a.b.e"];
    assert_eq!(needed(lists, 3).unwrap().len(), 3);
    assert_eq!(needed(lists, 2), Err(ListError::TooLong));
}

#[test]
fn every_other_scope_stays_as_it_was_written() {
    let types = [
        space_type("a.b.c", &json!(["x.y.b", "x.y.a", "x.y.b"])),
        space_type("a.b.d", &json!([])),
    ];
    let asked = "atproto space:a.b.c?skey=%61 repo?collection=x.y.z space:a.b.c?action=read \
                 space?spaceType=a.b.c&manage=create space:a.b.c?collection=x.y.z space:a.b.d \
                 space:a.b.e nonsense";
    assert_eq!(
        declared(asked, &types).unwrap(),
        "atproto space:a.b.c?skey=a&collection=x.y.a&collection=x.y.b repo?collection=x.y.z \
         space:a.b.c?action=read space:a.b.c?collection=x.y.a&collection=x.y.b&manage=create \
         space:a.b.c?collection=x.y.z space:a.b.d space:a.b.e nonsense"
    );
    // One that lists nothing, or that was not read, gives no leave to write.
    let given = Permissions::new(declared("space:a.b.d space:a.b.e", &types).unwrap());
    for kind in ["a.b.d", "a.b.e"] {
        let space = SpaceTarget {
            kind,
            authority: ME,
            skey: "self",
        };
        assert!(given.space(ME, space, SpaceNeed::Read));
        for collection in ["x.y.a", "*"] {
            let write = SpaceNeed::Record(Action::Create, collection);
            assert!(!given.space(ME, space, write), "{kind} {collection}");
        }
    }
}

#[test]
fn what_types_list_comes_to_no_more_than_is_ever_given() {
    let names: Vec<String> = (0..250).map(|n| format!("com.example.c{n}")).collect();
    let types = [space_type("a.b.c", &json!(names))];
    let one = declared("space:a.b.c", &types).unwrap();
    assert!(one.len() > MAX_GRANTED_LEN / 5);
    let list = |count: usize| {
        let scopes: Vec<String> = (0..count)
            .map(|n| format!("space:a.b.c?skey={n}"))
            .collect();
        declared(&scopes.join(" "), &types)
    };
    assert!(list(4).unwrap().len() <= MAX_GRANTED_LEN);
    assert_eq!(list(5), Err(ListError::TooLong));
}

#[test]
fn a_declaration_is_read_whole_or_not_at_all() {
    let read = |main: &Value| SpaceType::read("a.b.c", &declaration("a.b.c", main));
    let good = json!({"type": "space", "key": "tid", "collections": ["a.b.d", "x.y.z"]});
    let with = |name: &str, value: Value| {
        let mut main = good.clone();
        main[name] = value;
        main
    };
    for main in [
        good.clone(),
        with("key", json!("any")),
        with("key", json!("nsid")),
        with("key", json!("literal:self")),
        with("collections", json!([])),
        with("description", json!(7)),
        with("somethingNew", json!({"a": 1})),
        with("title:lang", json!({"fr": "Salons"})),
    ] {
        let kind = read(&main).unwrap();
        assert_eq!((&*kind.nsid, kind.title), ("a.b.c", None), "{main}");
    }
    for main in [
        json!({"type": "space", "collections": []}),
        json!({"type": "space", "key": "any"}),
        with("type", json!("record")),
        with("key", json!("literal:")),
        with("key", json!("literal:a/b")),
        with("key", json!("record")),
        with("key", json!(7)),
        with("collections", json!("a.b.d")),
        with("collections", json!(["a.b.d", "*"])),
        with("collections", json!(["a.b.d", 7])),
        with("collections", json!(["a.b"])),
        json!("space"),
    ] {
        assert_eq!(read(&main), Err(TypeError::NotAType), "{main}");
    }
    let many: Vec<String> = (0..600).map(|n| format!("a.b.c{n}")).collect();
    assert_eq!(
        read(&with("collections", json!(many))),
        Err(TypeError::TooLong)
    );
    assert_eq!(
        SpaceType::read("a.b.d", &declaration("a.b.c", &good)),
        Err(TypeError::WrongDocument)
    );
    let no_main = json!({"$type": "com.atproto.lexicon.schema", "lexicon": 1, "id": "a.b.c"});
    assert_eq!(
        SpaceType::read("a.b.c", &value(&no_main)),
        Err(TypeError::NotAType)
    );
}

#[test]
fn a_types_title_is_cut_to_what_can_be_shown_and_never_refused() {
    let titled = |title: Value| {
        let main = json!({"type": "space", "key": "any", "collections": [], "title": title});
        let read = SpaceType::read("a.b.c", &declaration("a.b.c", &main));
        read.unwrap().title
    };
    assert_eq!(
        titled(json!(" Photo\nalbums ")).as_deref(),
        Some("Photo albums")
    );
    assert_eq!(
        titled(json!("Safe\u{202e}evil")).as_deref(),
        Some("Safeevil")
    );
    let long = titled(json!("\u{65e5}".repeat(70))).unwrap();
    assert_eq!(long.chars().count(), 65);
    assert!(long.ends_with('\u{2026}'));
    for nothing in [json!(""), json!(" \u{200b}"), json!(7)] {
        assert_eq!(titled(nothing), None);
    }
}

#[test]
fn a_sets_permissions_for_spaces_come_to_what_the_reference_says() {
    let vectors = vectors();
    for case in cases(&vectors, "sets") {
        let scope = case["include"].as_str().unwrap();
        let Scope::Include(include) = Scope::parse(scope) else {
            panic!("{scope}");
        };
        let document = json!({
            "$type": "com.atproto.lexicon.schema",
            "lexicon": 1,
            "id": include.nsid,
            "defs": {"main": case["permissionSet"]},
        });
        let set = PermissionSet::read(&include.nsid, &value(&document)).unwrap();
        let theirs: Vec<&str> = case["scopes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|scope| scope.as_str().unwrap())
            .collect();
        assert_eq!(
            set.expand(include.aud.as_deref()).unwrap(),
            theirs.join(" "),
            "{case}"
        );
    }
}

/// What simcluster.net asks for at each sign-in, as it asks for it.
const SIMCLUSTER: &str = include_str!("../../../tests/vectors/oauth/simcluster-scope.txt");

#[test]
fn a_real_apps_scopes_for_spaces_are_read_and_let_it_do_what_it_does() {
    let asked: Vec<&str> = SIMCLUSTER
        .trim_end()
        .split(' ')
        .filter(|scope| scope.starts_with("space:"))
        .collect();
    assert_eq!(asked.len(), 4);
    assert_eq!(needed(asked.iter().copied(), 8).unwrap(), [""; 0]);
    let may = Permissions::new(asked.join(" "));
    let group = "did:plc:abqp36iodrdpajuied3h3spq";
    let space = |kind, authority| SpaceTarget {
        kind,
        authority,
        skey: "self",
    };
    let rooms = space("net.simcluster.rooms", group);
    let settings = space("net.simcluster.settings", ME);
    let write = |collection| SpaceNeed::Record(Action::Create, collection);
    for (space, need, want) in [
        (rooms, SpaceNeed::Read, true),
        (rooms, write("net.simcluster.message"), true),
        (rooms, write("net.simcluster.question"), true),
        (rooms, write("net.simcluster.preferences"), false),
        (rooms, write("*"), false),
        (rooms, SpaceNeed::Manage(Action::Update), false),
        (settings, SpaceNeed::Manage(Action::Create), true),
        (settings, SpaceNeed::Manage(Action::Delete), false),
        (settings, write("net.simcluster.preferences"), true),
        (
            space("at.redth.forum", group),
            write("at.redth.forum.vote"),
            true,
        ),
        (space("at.redth.forum", ME), SpaceNeed::ReadSelf, false),
        (
            space("net.simcluster.settings", group),
            SpaceNeed::Read,
            false,
        ),
    ] {
        assert_eq!(may.space(ME, space, need), want, "{space:?} {need:?}");
    }
    // It names a key, and a list has spaces with any.
    let listed = SpaceTarget::listed(Some("net.simcluster.rooms"), Some(group));
    assert!(!may.space(ME, listed, SpaceNeed::ReadSelf));
}

#[test]
fn whether_an_app_may_do_something_to_any_record_at_all_is_a_question_of_its_own() {
    let space = SpaceTarget {
        kind: "net.example.rooms",
        authority: KEEPER,
        skey: "main",
    };
    let rooms = format!("space:net.example.rooms?authority={KEEPER}");
    for (more, want) in [
        ("&collection=net.example.a", true),
        ("&collection=*&action=delete", true),
        ("&collection=net.example.a&action=create", false),
        ("&skey=other&collection=*", false),
        // It lets an app write, and to nothing.
        ("", false),
        ("&action=delete", false),
        ("&action=read", false),
    ] {
        let may = Permissions::new(format!("atproto {rooms}{more}"));
        let need = SpaceNeed::SomeRecords(Action::Delete);
        assert_eq!(may.space(ME, space, need), want, "{more}");
    }
    assert_eq!(
        needed_space(space, SpaceNeed::SomeRecords(Action::Delete)),
        format!("{rooms}&skey=main&collection=*&action=delete")
    );
}
