//! A space's state as an archive, held to what the reference PDS makes of each
//! when an account moves to it, and to what it writes when one moves away.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Rng, damage, hex, unhex, value, vectors};
use solarpds_drisl::Value;
use solarpds_space::meta::{self, AllTakenOut, Entry, MetaError, Reader, TakenOut, Writer};
use solarpds_space::star::{self, Item, LIMITS, StarError};
use solarpds_space::{Member, Policy, PolicyError};
use solarpds_syntax::{Did, SpaceRef, Tid};

const SPACE: &str = "at:space/did:plc:ewvi7nxzyoun6zhxrhs64oiz/com.example.group/3kbcq3p7ad400";

/// One who writes: their DID, their repo's revision, its digest, the space's.
type Wrote = (String, Tid, [u8; 32], Tid);

/// All of a space's state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    space: String,
    policy: Policy,
    members: Vec<(String, Member)>,
    writers: Vec<Wrote>,
    taken_out: Vec<(String, Tid, Tid, u64)>,
}

/// Reads an archive that comes in pieces of this size.
fn read(bytes: &[u8], size: usize) -> Result<State, MetaError> {
    let mut reader = Reader::new();
    let (mut space, mut policy, mut ended) = (None, None, false);
    let (mut members, mut writers) = (Vec::new(), Vec::new());
    let mut taken_out = Vec::new();
    for piece in bytes.chunks(size) {
        reader.feed(piece);
        while let Some(entry) = reader.next()? {
            assert!(!ended, "something came after the end");
            match entry {
                Entry::Space(this) => assert!(space.replace(this.to_string()).is_none()),
                Entry::Policy(this) => {
                    assert!(space.is_some() && policy.replace(this).is_none());
                }
                Entry::Member { did, member } => {
                    assert!(matches!(policy, Some(Policy::Member { .. })) && writers.is_empty());
                    assert!(Did::new(&did).is_ok());
                    members.push((did, member));
                }
                Entry::Writer(this) => {
                    assert!(policy.is_some());
                    let did = this.did.to_string();
                    writers.push((did, this.repo_rev, this.data, this.space_rev));
                }
                Entry::TakenOut {
                    did,
                    repo_rev,
                    space_rev,
                    when,
                } => {
                    assert!(policy.is_some() && members.is_empty() && writers.is_empty());
                    taken_out.push((did, repo_rev, space_rev, when));
                }
                Entry::End => ended = true,
            }
        }
    }
    reader.finish()?;
    assert!(ended);
    Ok(State {
        space: space.unwrap(),
        policy: policy.unwrap(),
        members,
        writers,
        taken_out,
    })
}

/// Writes an archive of what is here, in the order it is in.
fn written(state: &State) -> Vec<u8> {
    let mut out = Vec::new();
    let space = SpaceRef::new(&state.space).unwrap();
    let mut taken_out = AllTakenOut::new();
    for (did, repo_rev, space_rev, when) in &state.taken_out {
        let one = TakenOut {
            did: Did::new(did).unwrap(),
            repo_rev: *repo_rev,
            space_rev: *space_rev,
            when: *when,
        };
        assert!(taken_out.add(&one));
    }
    if state.taken_out.is_empty() {
        // The reference has no word for nobody.
        meta::head(space, &state.policy, &mut out);
    } else {
        meta::head_with(space, &state.policy, &taken_out, &mut out);
    }
    for (did, member) in &state.members {
        meta::member(Did::new(did).unwrap(), *member, &mut out);
    }
    for (did, repo_rev, data, space_rev) in &state.writers {
        let writer = Writer {
            did: Did::new(did).unwrap(),
            repo_rev: *repo_rev,
            data: *data,
            space_rev: *space_rev,
        };
        meta::writer(&writer, &mut out);
    }
    meta::end(&mut out);
    out
}

/// What the reference takes and this refuses.
const STRICTER: [(&str, MetaError); 3] = [
    // The digest of a set hash is 32 bytes long. One that is not would have to
    // be kept as something else than a digest.
    ("writer has empty data", MetaError::Writer),
    // A space's name has no fragment.
    ("space has a fragment", MetaError::Metadata),
    // The reference writes a member's port with a plain colon, and reads it
    // either way, so that one member could be there twice.
    ("a member under a key with %3A", MetaError::State),
];

#[test]
fn an_archive_is_taken_in_as_the_reference_takes_it_in() {
    let (mut good, mut refused, mut stricter) = (0, 0, 0);
    for case in vectors("policies.json")["archives"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let bytes = unhex(case["hex"].as_str().unwrap());
        let ours = read(&bytes, bytes.len());
        for size in [1, 7, 100] {
            assert_eq!(read(&bytes, size), ours, "{name}");
        }
        if case["accepted"] == true {
            if let Some((_, want)) = STRICTER.iter().find(|(n, _)| *n == name) {
                assert_eq!(ours.as_ref(), Err(want), "{name}");
                stricter += 1;
                continue;
            }
            let ours = ours.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(ours, state(&case["value"]), "{name}");
            // What the reference wrote, or would have, is written here too.
            if name.starts_with("written: ") {
                assert_eq!(hex(&written(&ours)), case["hex"], "{name}");
            }
            assert_eq!(read(&written(&ours), 50), Ok(ours), "{name}");
            good += 1;
            continue;
        }
        let ours = ours.expect_err(name);
        let message = case["message"].as_str().unwrap();
        let of = |starts: &[&str]| starts.iter().any(|start| message.starts_with(start));
        let as_theirs = match &ours {
            MetaError::Policy(PolicyError::Unsupported) => case["code"] == "UnsupportedPolicy",
            MetaError::Policy(_) => of(&[
                "Invalid policy",
                "invalid cbor at policy",
                "value at policy",
            ]),
            // Without a policy nothing can be said of what comes in its place.
            MetaError::NoPolicy => of(&["missing policy", "section out of order at policy"]),
            MetaError::OutOfOrder => of(&["section out of order", "duplicate or out-of-order key"]),
            // Each key of these is under `a`, which is no DID to begin with.
            MetaError::State if name == "state out of order" || name == "state key twice" => {
                of(&["duplicate or out-of-order key"])
            }
            MetaError::State => of(&["Unrecognized policy state", "Invalid member at"]),
            MetaError::Writer => of(&["invalid DID in writer key", "invalid writer"]),
            MetaError::Metadata => of(&["invalid space meta archive metadata"]),
            MetaError::Star(_) => false,
        };
        assert!(as_theirs, "{name}: {ours:?} for {message}");
        refused += 1;
    }
    assert_eq!((good, refused, stricter), (9, 31, 3));
}

/// What the reference says it made of an archive.
fn state(json: &serde_json::Value) -> State {
    let text = |json: &serde_json::Value| json.as_str().unwrap().to_owned();
    let tid = |json: &serde_json::Value| Tid::parse(json.as_str().unwrap()).unwrap();
    let member = |m: &serde_json::Value| {
        let may = Member {
            read: m["read"].as_bool().unwrap(),
            write: m["write"].as_bool().unwrap(),
        };
        (text(&m["did"]), may)
    };
    let writer = |w: &serde_json::Value| {
        let data = unhex(w["data"].as_str().unwrap()).try_into().unwrap();
        (
            text(&w["did"]),
            tid(&w["repoRev"]),
            data,
            tid(&w["spaceRev"]),
        )
    };
    State {
        space: text(&json["space"]),
        policy: Policy::read(&value(&json["policy"])).unwrap(),
        members: json["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(member)
            .collect(),
        writers: json["writers"]
            .as_array()
            .unwrap()
            .iter()
            .map(writer)
            .collect(),
        taken_out: Vec::new(),
    }
}

/// An archive with this policy and these pairs after it.
fn with(policy: &Policy, pairs: &[(&[u8], &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    meta::head(SpaceRef::new(SPACE).unwrap(), policy, &mut out);
    for (key, value) in pairs {
        star::pair(key, value, &mut out);
    }
    star::end(&mut out);
    out
}

#[test]
fn what_a_policy_keeps_is_known_as_the_reference_knows_it() {
    let (mut good, mut refused) = (0, 0);
    for case in vectors("policies.json")["state"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let policy = Policy::read(&value(&case["policy"])).unwrap();
        let kept = unhex(case["state"].as_str().unwrap());
        let bytes = with(
            &policy,
            &[(case["key"].as_str().unwrap().as_bytes(), &kept)],
        );
        let ours = read(&bytes, bytes.len());
        if case["accepted"] == true {
            let (did, access) = (&case["value"]["did"], &case["value"]["access"]);
            let member = Member {
                read: access["read"].as_bool().unwrap(),
                write: access["write"].as_bool().unwrap(),
            };
            let want = [(did.as_str().unwrap().to_owned(), member)];
            assert_eq!(ours.unwrap().members, want, "{name}");
            good += 1;
        } else {
            assert_eq!(ours, Err(MetaError::State), "{name}");
            refused += 1;
        }
    }
    assert_eq!((good, refused), (4, 12));
}

/// A state with something in every section.
fn full() -> State {
    let all = vectors("policies.json");
    let all = all["archives"].as_array().unwrap();
    let name = "written: member, with members and writers";
    let full = all.iter().find(|case| case["name"] == name).unwrap();
    state(&full["value"])
}

#[test]
fn a_part_that_is_twice_or_out_of_its_place_is_refused() {
    let state = full();
    let whole = written(&state);
    let mut pairs = Vec::new();
    let mut reader = star::Reader::in_any_order(LIMITS);
    reader.feed(&whole);
    let mut head = Vec::new();
    while let Some(item) = reader.next().unwrap() {
        match item {
            Item::Meta(meta) => star::head(meta, &mut head),
            Item::Pair { key, value } => pairs.push((key.to_vec(), value.to_vec())),
            Item::End => {}
        }
    }
    let archive = |pairs: &[&(Vec<u8>, Vec<u8>)]| {
        let mut out = head.clone();
        for (key, value) in pairs {
            star::pair(key, value, &mut out);
        }
        star::end(&mut out);
        out
    };
    let all: Vec<_> = pairs.iter().collect();
    assert_eq!(archive(&all), whole);
    assert_eq!(all.len(), 1 + state.members.len() + state.writers.len());
    for from in 0..all.len() {
        // Without one, it is another good archive, unless that is the policy.
        let mut less = all.clone();
        let one = less.remove(from);
        assert_eq!(read(&archive(&less), 1000).is_ok(), from != 0, "{from}");
        // In every other place, and there twice, it is none.
        for to in 0..=less.len() {
            let mut moved = less.clone();
            moved.insert(to, one);
            let ours = read(&archive(&moved), 1000);
            assert_eq!(ours.is_ok(), from == to, "{from} to {to}");
        }
        for to in 0..=all.len() {
            let mut twice = all.clone();
            twice.insert(to, one);
            assert!(read(&archive(&twice), 1000).is_err(), "{from} at {to} too");
        }
    }
}

#[test]
fn an_archive_cut_short_anywhere_is_never_taken_for_whole() {
    let whole = written(&full());
    for len in 0..whole.len() {
        let cut = read(&whole[..len], 100);
        assert_eq!(cut, Err(MetaError::Star(StarError::CutShort)), "{len}");
    }
    assert_eq!(read(&whole, 100), Ok(full()));
    let longer = [&whole[..], &[0]].concat();
    let refused = Err(MetaError::Star(StarError::Malformed));
    assert_eq!(read(&longer, longer.len()), refused);
    assert_eq!(read(&longer, 1), refused);
}

#[test]
fn nothing_is_longer_than_a_repos_archive_may_have_it() {
    let policy = full().policy;
    let long = [b'a'; LIMITS.key + 1];
    let too_large = Err(MetaError::Star(StarError::TooLarge));
    assert_eq!(read(&with(&policy, &[(&long, b"")]), 1000), too_large);
    let long = vec![0; LIMITS.value + 1];
    assert_eq!(read(&with(&policy, &[(b"k", &long)]), 65_536), too_large);
}

/// Whatever policy is taken, its space can go to another server and come here.
#[test]
fn the_longest_policy_there_can_be_fits_an_archive() {
    // Each is as short as an id can be, or as long, and each takes three bytes
    // more on the list.
    for len in [3, 200, 8_192] {
        let app = format!("a:{}", "b".repeat(len - 2));
        let most = solarpds_space::MAX_APPS_LEN / (len + 3);
        let policy = |apps: usize| {
            let json = serde_json::json!({
                "$type": "com.atproto.memberspace.policy",
                "allowedApps": vec![&app; apps],
            });
            Policy::read(&value(&json))
        };
        let longest = policy(most).unwrap();
        let ours = read(&with(&longest, &[]), 1000).unwrap();
        assert_eq!(ours.policy, longest);
        assert!(matches!(policy(most + 1), Err(PolicyError::Invalid(_))));
    }
    let policy = |len: usize| {
        let app = "did:web:example.com#";
        let app = format!("{app}{}", "a".repeat(len - app.len()));
        let json = serde_json::json!({
            "$type": "com.atproto.managedspace.policy",
            "managingApp": app,
        });
        Policy::read(&value(&json))
    };
    let longest = policy(8_192).unwrap();
    let ours = read(&with(&longest, &[]), 1000).unwrap();
    assert_eq!(ours.policy, longest);
    assert!(matches!(policy(8_193), Err(PolicyError::Invalid(_))));
}

#[test]
fn a_policy_or_a_member_as_long_as_it_may_be_is_read_and_no_longer() {
    let key = format!("{}/did:web:example.com", solarpds_space::MEMBER_COLLECTION);
    let member = Member {
        read: true,
        write: false,
    };
    for (len, good) in [(meta::MAX_KEPT, true), (meta::MAX_KEPT + 1, false)] {
        for (kept, policy) in [(full().policy.json(), true), (member.record(), false)] {
            // One field more, which nobody knows, in the place where it goes.
            let Value::Map(mut kept) = kept else {
                panic!("it is an object");
            };
            let mut bytes = Vec::new();
            kept.insert("\u{7f}-long-field-name".into(), Value::Bytes(Vec::new()));
            assert!(Value::Map(kept.clone()).encode(&mut bytes));
            let more = len - bytes.len() - 2;
            let long = Value::Bytes(vec![0; more]);
            kept.insert("\u{7f}-long-field-name".into(), long);
            bytes.clear();
            assert!(Value::Map(kept).encode(&mut bytes));
            assert_eq!(bytes.len(), len);
            let whole = if policy {
                let mut out = Vec::new();
                let empty = with(&Policy::Personal, &[]);
                let mut reader = star::Reader::in_any_order(LIMITS);
                reader.feed(&empty);
                if let Ok(Some(Item::Meta(meta))) = reader.next() {
                    star::head(meta, &mut out);
                }
                star::pair(b"policy", &bytes, &mut out);
                star::end(&mut out);
                out
            } else {
                with(&full().policy, &[(key.as_bytes(), &bytes)])
            };
            let ours = read(&whole, 1000);
            if good {
                assert_eq!(ours.unwrap().members.len(), usize::from(!policy));
            } else {
                assert_eq!(ours, Err(MetaError::Star(StarError::TooLarge)));
            }
        }
    }
}

#[test]
fn after_an_error_it_gives_that_error() {
    let mut reader = Reader::new();
    reader.feed(&with(
        &Policy::Personal,
        &[(b"writer/x", b"\xa0"), (b"x", b"")],
    ));
    assert!(matches!(reader.next(), Ok(Some(Entry::Space(_)))));
    assert!(matches!(reader.next(), Ok(Some(Entry::Policy(_)))));
    for _ in 0..3 {
        assert_eq!(reader.next(), Err(MetaError::Writer));
        reader.feed(b"more");
    }
    assert_eq!(reader.finish(), Err(MetaError::Writer));
}

/// However an archive is damaged, what comes of it does not depend on how it is
/// fed, and what is taken is written again as something that says the same.
#[test]
fn a_damaged_archive_is_refused_or_is_another_good_one() {
    let mut whole = vec![written(&full())];
    for case in vectors("policies.json")["archives"].as_array().unwrap() {
        whole.push(unhex(case["hex"].as_str().unwrap()));
    }
    let mut rng = Rng::new(4);
    let (mut good, mut refused) = (0, 0);
    for _ in 0..30_000 {
        let from = &whole[rng.index(whole.len())];
        let bytes = damage(
            &mut rng,
            from,
            b"\x00\x01\x02\x7f\x80\xa0\xa1\xf4\xf5\xff/%:3Aa",
        );
        let ours = read(&bytes, bytes.len().max(1));
        let size = 1 + rng.index(100);
        assert_eq!(read(&bytes, size), ours, "{}", hex(&bytes));
        if let Ok(ours) = ours {
            assert_eq!(read(&written(&ours), 1000), Ok(ours));
            good += 1;
        } else {
            refused += 1;
        }
    }
    assert!(good > 100 && refused > 1_000, "{good} {refused}");
}

/// Who was taken out goes along in a field that is ours alone, so an archive
/// without anybody like that is just what it was. With it, it is read as it was
/// written, however it is fed.
#[test]
fn those_who_were_taken_out_go_along() {
    let tid = |micros: u64| Tid::from_parts(micros, 7).unwrap();
    let mut state = full();
    let without = written(&state);
    state.taken_out = vec![
        (
            "did:web:example.com%3A8443".into(),
            tid(9_000_000),
            tid(9_000_001),
            9_000_001,
        ),
        (
            "did:plc:ewvi7nxzyoun6zhxrhs64oiz".into(),
            tid(5),
            tid(8_000_000),
            7_000_000,
        ),
    ];
    let with = written(&state);
    assert_ne!(with, without);
    for size in [1, 7, with.len()] {
        assert_eq!(read(&with, size), Ok(state.clone()), "{size}");
    }
    // The other sections are untouched, and what is new is one field.
    let field = with.windows(meta::TAKEN_OUT.len());
    let at = field
        .into_iter()
        .position(|w| w == meta::TAKEN_OUT.as_bytes());
    assert!(at.is_some_and(|at| at < 300), "{at:?}");
    let policy = |bytes: &[u8]| bytes.windows(6).position(|w| w == b"policy").unwrap();
    assert_eq!(with[policy(&with)..], without[policy(&without)..]);
}

/// There is a limit to what the metadata may hold, at the reference too, so not
/// everybody may fit. An archive is always one that can be read.
#[test]
fn no_more_go_along_than_there_is_room_for() {
    let rev = Tid::from_parts(1_700_000_000_000_000, 0).unwrap();
    let longest = format!("did:web:{}", "a".repeat(solarpds_syntax::MAX_DID_LEN - 8));
    let (then, before) = (rev.timestamp_micros(), 1_600_000_000_000_000);
    for (did, when, least) in [
        ("did:plc:ewvi7nxzyoun6zhxrhs64oiz", then, 500),
        ("did:plc:ewvi7nxzyoun6zhxrhs64oiz", before, 430),
        (&longest, before, 20),
    ] {
        let one = TakenOut {
            did: Did::new(did).unwrap(),
            repo_rev: rev,
            space_rev: rev,
            when,
        };
        let mut all = AllTakenOut::new();
        let mut count = 0;
        while all.add(&one) {
            count += 1;
        }
        assert!(!all.add(&one), "one that did not fit is followed by none");
        let mut out = Vec::new();
        let space = SpaceRef::new(SPACE).unwrap();
        meta::head_with(space, &Policy::Personal, &all, &mut out);
        meta::end(&mut out);
        assert!(out.len() < 50_000, "{}", out.len());
        assert_eq!(read(&out, 1000).unwrap().taken_out.len(), count);
        assert!(count >= least, "{count}");
    }
}

/// What cannot be read of who was taken out is passed over, and whoever can be read is
/// not: the space itself is good without it.
#[test]
fn whoever_was_taken_out_is_said_as_far_as_it_reads() {
    let good = r#"{"did": "did:plc:ewvi7nxzyoun6zhxrhs64oiz",
        "repoRev": "3kbcq3p7ad422", "spaceRev": "3kbcq3p7ad424", "later": 1}"#;
    for (list, count) in [
        ("[]".to_owned(), 0),
        (format!("[{good}, {good}]"), 2),
        ("null".into(), 0),
        ("{}".into(), 0),
        ("[1]".into(), 0),
        (format!("[{good}, {{}}, 1, {good}]"), 2),
        (format!("[{}]", good.replace("did:plc:", "plc:")), 0),
        (format!("[{}]", good.replace("3kbcq3p7ad424", "3")), 0),
        (format!("[{}]", good.replace("repoRev", "repo")), 0),
        // The time is that of the revision then.
        (
            format!("[{}]", good.replace(r#""later": 1"#, r#""when": -1"#)),
            1,
        ),
    ] {
        let json = format!(
            r#"{{"$type": "atproto-space-meta", "ver": 1, "space": "{SPACE}", "{}": {list}}}"#,
            meta::TAKEN_OUT
        );
        let mut bytes = Vec::new();
        value(&serde_json::from_str(&json).unwrap()).encode(&mut bytes);
        let mut out = Vec::new();
        star::head(&bytes, &mut out);
        star::pair(
            b"policy",
            &{
                let mut policy = Vec::new();
                Policy::Personal.json().encode(&mut policy);
                policy
            },
            &mut out,
        );
        star::end(&mut out);
        let ours = read(&out, 100).unwrap();
        assert_eq!(ours.taken_out.len(), count, "{list}");
        for (_, _, space_rev, when) in &ours.taken_out {
            assert_eq!(*when, space_rev.timestamp_micros(), "{list}");
        }
        assert_eq!(ours.policy, Policy::Personal, "{list}");
    }
}

/// That nobody was taken out is something else than that it is not said.
#[test]
fn an_archive_that_names_nobody_says_that_nobody_was_taken_out() {
    let space = SpaceRef::new(SPACE).unwrap();
    let says = |bytes: &[u8]| {
        let mut reader = Reader::new();
        reader.feed(bytes);
        while reader.next().unwrap().is_some() {}
        let says = reader.names_taken_out();
        reader.finish().unwrap();
        says
    };
    let mut named = Vec::new();
    meta::head_with(space, &Policy::Personal, &AllTakenOut::new(), &mut named);
    meta::end(&mut named);
    assert!(says(&named));
    assert!(!says(&with(&Policy::Personal, &[])));
}
