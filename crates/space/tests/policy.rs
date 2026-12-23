//! The policies of spaces, held to what the reference PDS keeps of each and to
//! whom it lets do what.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Rng, damage, hex, value, vectors};
use solarpds_drisl::{Value, from_json, to_json};
use solarpds_space::{
    Access, Apps, Decision, Member, Policy, PolicyError, member_rkey, reserved, rkey_member,
};
use solarpds_syntax::{Did, Nsid};

const AUTHORITY: &str = "did:plc:ewvi7nxzyoun6zhxrhs64oiz";

fn encoded(value: &Value) -> String {
    let mut out = Vec::new();
    assert!(value.encode(&mut out));
    hex(&out)
}

fn read(json: &serde_json::Value) -> Policy {
    Policy::read(&value(json)).unwrap()
}

#[test]
fn a_policy_is_kept_as_the_reference_keeps_it() {
    let (mut kept, mut unknown, mut invalid) = (0, 0, 0);
    for case in vectors("policies.json")["policies"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let policy = Policy::read(&value(&case["policy"]));
        if case["accepted"] == true {
            let policy = policy.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(policy.json(), value(&case["value"]), "{name}");
            assert_eq!(
                policy.record().is_some(),
                case["publishes_policy"],
                "{name}"
            );
            assert_eq!(
                policy.publishes_members(),
                case["publishes_members"],
                "{name}"
            );
            if let Some(record) = policy.record() {
                assert_eq!(encoded(&record), case["record"].as_str().unwrap(), "{name}");
            }
            // What was written is what is read.
            assert_eq!(Policy::read(&policy.json()), Ok(policy), "{name}");
            kept += 1;
        } else if case["code"] == "UnsupportedPolicy" {
            assert_eq!(policy, Err(PolicyError::Unsupported), "{name}");
            unknown += 1;
        } else {
            let Err(PolicyError::Invalid(why)) = policy else {
                panic!("{name}: {policy:?}");
            };
            // What no lexicon can say of it is said in the reference's words.
            let theirs = case["message"].as_str().unwrap();
            if theirs.starts_with("managingApp") {
                assert_eq!(why, theirs, "{name}");
            }
            invalid += 1;
        }
    }
    assert_eq!((kept, unknown, invalid), (20, 5, 33));
}

#[test]
fn each_may_do_what_the_reference_lets_them() {
    let file = vectors("policies.json");
    let cases = file["who"].as_array().unwrap();
    for case in cases {
        let listed = case.get("listed").map(|listed| Member {
            read: listed["read"].as_bool().unwrap(),
            write: listed["write"].as_bool().unwrap(),
        });
        let who = case["repo"].as_str().map(|did| Did::new(did).unwrap());
        let access = match case["access"].as_str().unwrap() {
            "read" => Access::Read,
            _ => Access::Write,
        };
        let want = match case["answer"].as_str().unwrap() {
            "yes" => Decision::Yes,
            "no" => Decision::No,
            _ => Decision::AskManagingApp,
        };
        let authority = Did::new(AUTHORITY).unwrap();
        let answer = read(&case["value"]).may(authority, who, listed, access);
        assert_eq!(answer, want, "{case}");
    }
    assert_eq!(cases.len(), 84);
}

#[test]
fn only_the_apps_that_are_listed_may_read_where_there_is_a_list() {
    let file = vectors("policies.json");
    let cases = file["apps"].as_array().unwrap();
    for case in cases {
        let may = read(&case["value"]).app_may(case["client"].as_str());
        assert_eq!(may, case["may"], "{case}");
    }
    assert_eq!(cases.len(), 25);
}

#[test]
fn a_member_is_named_and_written_as_the_reference_does_it() {
    let file = vectors("policies.json");
    let cases = file["members"].as_array().unwrap();
    for case in cases {
        let did = Did::new(case["did"].as_str().unwrap()).unwrap();
        let key = format!("com.atproto.memberspace.member/{}", member_rkey(did));
        assert_eq!(key, case["key"].as_str().unwrap());
        let back = rkey_member(key.split_once('/').unwrap().1);
        assert_eq!(back, case["back"].as_str().unwrap());
        let member = Member {
            read: true,
            write: false,
        };
        assert_eq!(encoded(&member.record()), case["record"].as_str().unwrap());
        assert_eq!(Member::read(&member.record()), Some(member));
    }
    assert_eq!(cases.len(), 6);
    // What begins as a port and is none stays as it is.
    for same in ["did:web::1", "did:web:a:", "did:web:a:1x", "did:web:a:1:2"] {
        assert_eq!(rkey_member(same), same);
    }
}

#[test]
fn what_a_space_publishes_of_itself_nobody_else_may_write() {
    for case in vectors("policies.json")["reserved"].as_array().unwrap() {
        let collection = Nsid::new(case["collection"].as_str().unwrap()).unwrap();
        assert_eq!(reserved(collection), case["accepted"] == false, "{case}");
    }
}

#[test]
fn a_policy_of_another_type_is_told_from_one_that_says_something_else() {
    let member = |publish_members| Policy::Member {
        public_read: false,
        public_write: false,
        apps: Apps::Any,
        publish_policy: false,
        publish_members,
    };
    let managed = Policy::Managed {
        app: "did:web:example.com#a".into(),
        publish_policy: false,
    };
    assert!(member(true).same_type(&member(false)));
    assert!(!member(true).same_type(&managed));
    assert!(!Policy::Personal.same_type(&managed));
}

#[test]
fn little_of_a_long_name_is_said_back() {
    let json = format!(
        r#"{{"$type":"com.atproto.managedspace.policy","managingApp":"{}"}}"#,
        "é".repeat(100_000)
    );
    let refused = Policy::read(&from_json(json.as_bytes()).unwrap()).unwrap_err();
    assert!(refused.to_string().len() < 500);
}

#[test]
fn a_damaged_policy_is_refused_or_reads_back_as_it_is_kept() {
    let whole = br#"{"$type":"com.atproto.memberspace.policy","publicRead":true,"publicWrite":false,"allowedApps":["https://a.example/b","https://c.example"],"publishPolicy":true}"#;
    let mut rng = Rng::new(11);
    let mut kept = 0;
    for _ in 0..20_000 {
        let bytes = damage(&mut rng, whole, b"{}[]\",:truefalsn01");
        if let Ok(value) = from_json(&bytes)
            && let Ok(policy) = Policy::read(&value)
        {
            let (mut drisl, mut json) = (Vec::new(), Vec::new());
            assert!(policy.json().encode(&mut drisl));
            to_json(&drisl, &mut json).unwrap();
            assert_eq!(Policy::read(&from_json(&json).unwrap()), Ok(policy));
            kept += 1;
        }
    }
    assert!(kept > 100, "{kept}");
}
