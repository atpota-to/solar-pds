//! Scopes against the reference's answers, in `tests/vectors/oauth`: what
//! counts as a scope, its normal form, what a list allows, and which scope a
//! refusal names.
//!
//! Where this differs on purpose the case is listed here with what this
//! answers and why, and a case that is listed and does not differ is a
//! mistake too.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde_json::Value;
use solarpds_oauth::include::sets_asked;
use solarpds_oauth::scope::{
    AccountAction, AccountAttr, Action, IdentityAttr, ListError, MAX_GRANTED_LEN, MAX_LIST_LEN,
    MAX_LIST_SCOPES, Permissions, Scope, SpaceNeed, SpaceTarget, check_list, grant, needed_account,
    needed_blob, needed_identity, needed_repo, needed_rpc, needed_space,
};

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/oauth/scopes.json"
    );
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn cases(vectors: &Value, name: &str) -> Vec<Value> {
    let cases = vectors[name].as_array().unwrap().clone();
    assert_eq!(cases.len(), vectors["counts"][name], "{name}");
    cases
}

/// The scopes this reads otherwise than the reference, with what it makes of
/// each. `None` is a scope it does not take.
const READ_OTHERWISE: &[(&str, Option<&str>)] = &[
    // The reference leaves a `%` it should have escaped, so its normal form
    // reads back as another service, or as no scope at all.
    (
        "rpc:app.bsky.feed.getFeed?aud=did:web:localhost%253A8080%23svc",
        Some("rpc:app.bsky.feed.getFeed?aud=did:web:localhost%253A8080%23svc"),
    ),
    (
        "rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a%2526b",
        Some("rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a%2526b"),
    ),
    // The same with a `+` after the `?`, which reads back as a space.
    (
        "blob?accept=image/svg%2Bxml&accept=video/mp4",
        Some("blob?accept=image/svg%2Bxml&accept=video/mp4"),
    ),
    (
        "rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a%2Bb",
        Some("rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a%2Bb"),
    ),
    // One type twice is one type, whatever its capitals. The reference sees
    // that too late to write it after the colon.
    (
        "blob?accept=IMAGE/PNG&accept=image/png",
        Some("blob:image/png"),
    ),
    // Managing takes in reading, so naming both says nothing more.
    (
        "account:email?action=read&action=manage",
        Some("account:email?action=manage"),
    ),
    (
        "account:email?action=manage&action=read",
        Some("account:email?action=manage"),
    ),
    // No media type has a character outside ASCII, and one that turns text
    // around could make the page lie.
    ("blob:image/caf%C3%A9", None),
    // An encoding that is not one. The reference takes the `%` as it stands,
    // and fails on its own normal form of this one.
    ("blob?accept=image/%zz", None),
    // Hosts at which no account's service can be.
    ("rpc:app.bsky.feed.getFeed?aud=did:web:single%23svc", None),
    (
        "rpc:app.bsky.feed.getFeed?aud=did:web:127.0.0.1%23svc",
        None,
    ),
    (
        "rpc:app.bsky.feed.getFeed?aud=did:web:a_b.example.com%23svc",
        None,
    ),
    // A kind of DID no account has, so no space can be kept by it.
    ("space:net.example.rooms?authority=did:key:abc", None),
];

#[test]
fn a_scope_is_read_and_written_as_the_reference_does() {
    let mut otherwise = 0;
    for case in cases(&vectors(), "syntax") {
        let text = case["scope"].as_str().unwrap();
        let theirs = case["normalized"].as_str();
        assert_eq!(case["valid"], theirs.is_some(), "{text}");
        let scope = Scope::parse(text);
        let ours = match &scope {
            Scope::Unknown(kept) => {
                assert_eq!(*kept, text);
                None
            }
            known => Some(known.canonical()),
        };
        let want = if let Some((_, want)) = READ_OTHERWISE.iter().find(|(t, _)| *t == text) {
            assert_ne!(*want, theirs, "{text} is listed and does not differ");
            otherwise += 1;
            *want
        } else {
            theirs
        };
        assert_eq!(ours.as_deref(), want, "{text}");
        // The normal form is a scope, and is its own normal form.
        if let Some(ours) = ours {
            let again = Scope::parse(&ours);
            assert!(!matches!(again, Scope::Unknown(_)), "{text}: {ours}");
            assert_eq!(again.canonical(), ours, "{text}");
        }
    }
    assert_eq!(otherwise, READ_OTHERWISE.len());
}

#[test]
fn a_list_in_normal_form_is_the_references() {
    for case in cases(&vectors(), "lists") {
        let list = case["scope"].as_str().unwrap();
        let mut ours: Vec<String> = list
            .split(' ')
            .map(Scope::parse)
            .filter(|scope| !matches!(scope, Scope::Unknown(_)))
            .map(|scope| scope.canonical())
            .collect();
        ours.sort_unstable();
        assert_eq!(ours.join(" "), case["normalized"], "{list}");
    }
}

fn action(name: &Value) -> Action {
    match name.as_str().unwrap() {
        "create" => Action::Create,
        "update" => Action::Update,
        "delete" => Action::Delete,
        other => panic!("{other}"),
    }
}

/// Who is signed in, where that matters. They keep no space that is asked
/// about.
const ME: &str = "did:plc:mmmmmmmmmmmmmmmmmmmmmmmm";

/// What this answers to the question of a case, and the scope it names as
/// missing.
fn answer(scopes: &str, case: &Value) -> (bool, String) {
    let may = Permissions::new(scopes.into());
    let question = &case["question"];
    let text = |key: &str| question[key].as_str().unwrap();
    match case["resource"].as_str().unwrap() {
        "repo" => {
            let (action, collection) = (action(&question["action"]), text("collection"));
            (
                may.repo(action, collection),
                needed_repo(action, collection),
            )
        }
        "rpc" => (
            may.rpc(text("aud"), text("lxm")),
            needed_rpc(text("aud"), text("lxm")),
        ),
        "blob" => (may.blob(text("mime")), needed_blob(text("mime"))),
        "account" => {
            let attr = match text("attr") {
                "email" => AccountAttr::Email,
                "repo" => AccountAttr::Repo,
                "status" => AccountAttr::Status,
                other => panic!("{other}"),
            };
            let action = match text("action") {
                "read" => AccountAction::Read,
                "manage" => AccountAction::Manage,
                other => panic!("{other}"),
            };
            (may.account(attr, action), needed_account(attr, action))
        }
        "identity" => {
            let attr = match text("attr") {
                "handle" => IdentityAttr::Handle,
                "*" => IdentityAttr::All,
                other => panic!("{other}"),
            };
            (may.identity(attr), needed_identity(attr))
        }
        "space" => {
            let space = SpaceTarget {
                kind: text("spaceType"),
                authority: text("authority"),
                skey: text("skey"),
            };
            let need = match question["action"].as_str() {
                Some("read") => SpaceNeed::Read,
                Some("read_self") => SpaceNeed::ReadSelf,
                Some(_) => SpaceNeed::Record(action(&question["action"]), text("collection")),
                None => SpaceNeed::Manage(action(&question["manage"])),
            };
            (may.space(ME, space, need), needed_space(space, need))
        }
        other => panic!("{other}"),
    }
}

/// The questions this answers otherwise than the reference: the scopes, the
/// method or the media type asked about, and what it answers.
const ANSWERED_OTHERWISE: &[(&str, &str, bool)] = &[
    // The start of moving an account to another server is not for this
    // scope: see `Permissions::rpc`.
    (
        "atproto transition:generic",
        "com.atproto.server.createAccount",
        false,
    ),
    // Every method of the service that has the private messages is those: it
    // takes this scope, where the reference has the other do for it.
    ("atproto transition:chat.bsky", "*", true),
    // The front of a method's name is a domain name, the same in capitals.
    // In capitals, private messages are still private messages.
    (
        "atproto transition:generic",
        "CHAT.BSKY.convo.listConvos",
        false,
    ),
    (
        "atproto transition:generic",
        "Chat.bsky.convo.listConvos",
        false,
    ),
    (
        "atproto transition:chat.bsky",
        "CHAT.BSKY.convo.listConvos",
        true,
    ),
    // Media types are the same in capitals. The reference writes them small
    // in its normal form, and so changes what the scope allows.
    ("atproto blob:image/*", "IMAGE/PNG", true),
    ("atproto blob:image/png", "image/PNG", true),
    ("atproto blob:IMAGE/PNG", "image/png", true),
    ("atproto blob:Image/*", "image/png", true),
    // One bad scope makes the reference fail on the whole list. Here it is
    // an unknown one, and the others stand.
    (
        "atproto repo:%zz repo:app.bsky.feed.post",
        "app.bsky.feed.post",
        true,
    ),
];

#[test]
fn a_list_allows_what_the_reference_allows() {
    let mut otherwise = 0;
    for case in cases(&vectors(), "permissions") {
        let scopes = case["scopes"].as_str().unwrap();
        let (ours, needed) = answer(scopes, &case);
        let question = &case["question"];
        let about = ["lxm", "mime", "collection"]
            .iter()
            .find_map(|key| question[key].as_str());
        let listed = ANSWERED_OTHERWISE
            .iter()
            .find(|(s, what, _)| *s == scopes && Some(*what) == about);
        let want = match listed {
            Some((_, _, want)) => {
                assert_ne!(case["allowed"], *want, "{case} is listed, the same");
                otherwise += 1;
                *want
            }
            None => case["allowed"].as_bool().unwrap(),
        };
        assert_eq!(ours, want, "{case}");

        // The scope named as missing would have done, where it is one.
        if question["aud"] == "did:web:api.bsky.app%23bsky_appview" {
            // Not a service. The reference loses the escape here, as above.
            assert!(needed.ends_with("?aud=did:web:api.bsky.app%2523bsky_appview"));
            continue;
        }
        assert_eq!(needed, case["needed"], "{case}");
        if !matches!(Scope::parse(&needed), Scope::Unknown(_)) && !needed.ends_with("/*") {
            assert!(answer(&needed, &case).0, "{case}");
        }
        // The same scopes in their normal form allow the same.
        let normal: Vec<String> = scopes
            .split(' ')
            .map(|scope| Scope::parse(scope).canonical())
            .collect();
        assert_eq!(answer(&normal.join(" "), &case).0, ours, "{case}");
    }
    assert_eq!(otherwise, ANSWERED_OTHERWISE.len());
}

#[test]
fn moving_an_account_needs_a_scope_that_names_it() {
    let method = "com.atproto.server.createAccount";
    let generic = Permissions::new("atproto transition:generic".into());
    assert!(!generic.rpc("did:web:example.com", method));
    assert!(!generic.rpc("did:web:example.com", "COM.atproto.server.createaccount"));
    assert!(generic.rpc("did:web:example.com", "com.atproto.server.createAccountX"));
    let named = Permissions::new(format!("atproto transition:generic rpc:{method}?aud=*"));
    assert!(named.rpc("did:web:example.com", method));
}

/// What simcluster.net asks for at each sign-in, as it asks for it.
const SIMCLUSTER: &str = include_str!("../../../tests/vectors/oauth/simcluster-scope.txt");

#[test]
fn a_real_apps_list_is_taken_and_its_set_written_out_where_it_stood() {
    let asked = SIMCLUSTER.trim_end();
    assert_eq!(check_list(asked), Ok(()));
    let set = "repo:org.atgrp.thing rpc:org.atgrp.call?aud=*";
    let given = grant(asked, &[set.into()]).unwrap();
    let want: Vec<&str> = asked
        .split(' ')
        .map(|scope| {
            if scope.starts_with("include:") {
                set
            } else {
                scope
            }
        })
        .collect();
    assert_eq!(given, want.join(" "));
    let may = Permissions::new(given);
    assert!(may.rpc("did:web:canopy.site#atgrp", "org.atgrp.internal.getGroup"));
    assert!(may.repo(Action::Create, "org.atgrp.thing"));
    assert!(may.blob("image/png"));
    assert!(!may.blob("video/mp4"));
    // It may write messages in the group's rooms, and not in the open.
    let rooms = SpaceTarget {
        kind: "net.simcluster.rooms",
        authority: "did:plc:abqp36iodrdpajuied3h3spq",
        skey: "self",
    };
    let write = SpaceNeed::Record(Action::Create, "net.simcluster.message");
    assert!(may.space(ME, rooms, write));
    assert!(!may.repo(Action::Create, "net.simcluster.message"));
}

/// Some apps compare what they are given with what they asked for, letter by
/// letter.
#[test]
fn a_list_with_nothing_to_write_out_or_leave_out_is_given_back_as_it_was_written() {
    for asked in [
        "atproto",
        "transition:generic atproto",
        "repo:b.b.c atproto repo?action=create&collection=a.b.c repo:%2A blob:Image/PNG",
        "rpc:a.b.c?aud=did%3Aweb%3Aexample.com%23svc atproto repo:a.b.c repo?collection=a.b.c",
    ] {
        assert_eq!(grant(asked, &[]).unwrap(), asked);
    }
}

#[test]
fn each_set_is_written_out_where_it_was_first_asked_for() {
    let asked = "include:a.b.one atproto nonsense include?nsid=a.b.one repo:x.y.z include:a.b.two \
                 include:a.b.one repo:x.y.z include:a.b.one?aud=did:web:example.com%23x atproto";
    let sets = ["repo:a.b.x", "", "repo:a.b.y repo:x.y.z"].map(String::from);
    assert_eq!(sets_asked(asked).unwrap().len(), sets.len());
    assert_eq!(
        grant(asked, &sets).unwrap(),
        "repo:a.b.x atproto repo:x.y.z repo:a.b.y repo:x.y.z"
    );
    // One whose scopes were not handed in gives nothing.
    assert_eq!(
        grant(asked, &sets[..1]).unwrap(),
        "repo:a.b.x atproto repo:x.y.z"
    );
    assert_eq!(grant("include:a.b.one", &[String::new()]).unwrap(), "");
}

#[test]
fn a_list_that_is_not_one_is_refused() {
    for bad in [
        "",
        " ",
        " atproto",
        "atproto ",
        "atproto  repo:*",
        "atproto\trepo:*",
        "atproto\n",
        "atproto \"",
        "atproto a\\b",
        "atproto caf\u{e9}",
        "atproto \u{0}",
        "atproto \u{7f}",
    ] {
        assert_eq!(check_list(bad), Err(ListError::Malformed), "{bad:?}");
    }
    for good in ["atproto", "nonsense", "atproto a:!#[]~ space:x.y.z"] {
        assert_eq!(check_list(good), Ok(()), "{good:?}");
    }
}

#[test]
fn a_list_has_a_longest_length_and_a_most() {
    assert_eq!((MAX_LIST_SCOPES, MAX_LIST_LEN), (100, 8192));
    let most = vec!["a"; MAX_LIST_SCOPES].join(" ");
    assert_eq!(check_list(&most), Ok(()));
    assert_eq!(check_list(&(most + " a")), Err(ListError::TooLong));
    let longest = "a".repeat(MAX_LIST_LEN);
    assert_eq!(check_list(&longest), Ok(()));
    assert_eq!(check_list(&(longest + "a")), Err(ListError::TooLong));
    // What is given has its own, for the permission sets that come into it.
    let set = "repo:a.b.c ".repeat(1400).trim_end().to_owned();
    let sets = [set.clone(), set.clone(), set];
    let given = grant("atproto include:a.b.one include:a.b.two", &sets).unwrap();
    assert_eq!(given.len(), "atproto".len() + 2 * (1 + sets[0].len()));
    assert!(given.len() < MAX_GRANTED_LEN);
    assert_eq!(
        grant(
            "atproto include:a.b.one include:a.b.two include:a.b.six",
            &sets
        ),
        Err(ListError::TooLong)
    );
}

/// Pieces that scopes are made of, good and bad, for putting together at
/// random.
const KINDS: &[&str] = &[
    "repo", "rpc", "blob", "account", "identity", "include", "space", "atproto", "",
];
const NAMES: &[&str] = &[
    "collection=",
    "action=",
    "lxm=",
    "aud=",
    "accept=",
    "attr=",
    "nsid=",
    "spaceType=",
    "authority=",
    "skey=",
    "manage=",
    "%61ction=",
    "x=",
    "",
    "=",
];
const VALUES: &[&str] = &[
    "*",
    "%2A",
    "a.b.c",
    "a%2Eb.c",
    "a.b.d",
    "app.bsky.feed.post",
    "A.B.c",
    "a.b",
    "create",
    "update",
    "delete",
    "read",
    "read_self",
    "self",
    "manage",
    "email",
    "status",
    "handle",
    "repo",
    "*/*",
    "image/png",
    "image/*",
    "Image/PNG",
    "image/svg+xml",
    "image/svg%2Bxml",
    "video/mp4",
    "im*ge/*",
    "a/%25",
    "did:web:example.com%23svc",
    "did:web:example.com#svc",
    "did:web:example.com",
    "did:web:example.com%23~'!%252B%2B",
    "did:web:localhost%253A80%23svc",
    "did:plc:abcdefghijklmnopqrstuvwx%23a",
    "%C3%A9",
    "%FF",
    "%",
    "%zz",
    "",
];

#[test]
fn whatever_is_put_together_is_read_or_left_alone() {
    // Numbers that look random and are the same every time.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut known = 0;
    for _ in 0..200_000 {
        let mut text = String::from(KINDS[next(KINDS.len())]);
        if next(2) == 0 {
            text += ":";
            text += VALUES[next(VALUES.len())];
        }
        for at in 0..next(4) {
            text += if at == 0 { "?" } else { "&" };
            text += NAMES[next(NAMES.len())];
            text += VALUES[next(VALUES.len())];
        }
        let scope = Scope::parse(&text);
        let normal = scope.canonical();
        if matches!(scope, Scope::Unknown(_)) {
            assert_eq!(normal, text);
            continue;
        }
        known += 1;
        let again = Scope::parse(&normal);
        assert!(!matches!(again, Scope::Unknown(_)), "{text} as {normal}");
        assert_eq!(again.canonical(), normal, "{text}");
        assert_eq!(check_list(&normal), Ok(()), "{text}");
        let (as_written, as_normal) = (Permissions::new(text.clone()), Permissions::new(normal));
        for may in ["repo", "rpc", "blob", "account", "identity", "space"] {
            let ask = |list: &Permissions| match may {
                "repo" => {
                    list.repo(Action::Create, "a.b.c") as u8
                        | (list.repo(Action::Delete, "app.bsky.feed.post") as u8) << 1
                }
                "rpc" => {
                    list.rpc("did:web:example.com#svc", "a.b.c") as u8
                        | (list.rpc("did:web:example.com", "a.b.d") as u8) << 1
                        | (list.rpc("did:web:example.com#svc", "*") as u8) << 2
                }
                "blob" => list.blob("image/png") as u8 | (list.blob("video/mp4") as u8) << 1,
                "account" => {
                    list.account(AccountAttr::Email, AccountAction::Read) as u8
                        | (list.account(AccountAttr::Email, AccountAction::Manage) as u8) << 1
                }
                "space" => {
                    let own = SpaceTarget {
                        kind: "a.b.c",
                        authority: ME,
                        skey: "self",
                    };
                    let all = SpaceTarget::listed(None, None);
                    let write = SpaceNeed::Record(Action::Update, "a.b.d");
                    list.space(ME, own, SpaceNeed::ReadSelf) as u8
                        | (list.space(ME, own, write) as u8) << 1
                        | (list.space(ME, own, SpaceNeed::Manage(Action::Delete)) as u8) << 2
                        | (list.space(ME, all, SpaceNeed::Read) as u8) << 3
                }
                _ => {
                    list.identity(IdentityAttr::Handle) as u8
                        | (list.identity(IdentityAttr::All) as u8) << 1
                }
            };
            assert_eq!(ask(&as_written), ask(&as_normal), "{may} by {text}");
        }
    }
    assert!(known > 3_000, "only {known} were scopes");
}
