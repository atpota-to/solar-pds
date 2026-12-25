//! Rules about looking people up that no other test holds: each of these
//! passes, and fails if the one line it is about is broken.

use super::*;
use crate::space_support::Ill;
use std::time::{Duration, Instant};

/// A document that did not come because the time went on something else says
/// nothing about whose it is, so the next who asks looks again. Were it kept,
/// a request that begins with a slow server and then names somebody else would
/// have them taken for unreachable by everyone for a while.
#[test]
fn a_document_there_was_no_time_for_is_not_remembered_as_one_that_does_not_come() {
    let here = here(&[]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&here.world);
    here.world
        .make("plc.directory", Ill::Slow(Duration::from_secs(1)));
    let office = Office::new(&here.app, &here.memory, &here.notifier);
    let until = Instant::now() + Duration::from_millis(50);
    let mut errand = Errand::own(&here.memory, until);
    let did = Did::new(&ben.did).unwrap();
    assert!(identity(office, &mut errand, did, false).is_err());
    here.world.heal("plc.directory");
    assert!(here.who(&ben.did, false).is_ok());
}

/// Of the services in a document those with a name of more than 128 bytes are
/// not kept: a stranger says how long a name is.
#[test]
fn a_service_with_a_long_name_is_not_kept() {
    let service = |id: String| json!({"id": id, "serviceEndpoint": "https://a.test"});
    let (fits, long) = ("a".repeat(127), "a".repeat(128));
    let document = json!({"service": [service(format!("#{fits}")), service(format!("#{long}"))]});
    let document = from_json(document.to_string().as_bytes()).unwrap();
    assert_eq!(services(&document, "did:plc:x").len(), 1);
}

/// Who people are takes so many bytes in all and no more, by what their
/// documents come to and not by how many there are: five hundred documents of
/// strangers could be made to come to megabytes.
#[test]
fn large_documents_push_each_other_out_before_there_are_many() {
    let here = here(&[]);
    let at = format!("https://{}.test", "a".repeat(490));
    let did = |n: usize| {
        format!("did:plc:{n:0>24}")
            .replace('0', "a")
            .replace('1', "b")
    };
    let dids: Vec<String> = (0..1000)
        .map(did)
        .filter(|did| did.bytes().all(|b| !matches!(b, b'8' | b'9')))
        .take(2 * MOST_BYTES / (16 * at.len()))
        .collect();
    assert!(dids.len() < MOST / 4);
    for did in &dids {
        let services: Vec<Json> = (0..16)
            .map(|n| json!({"id": format!("#{n}"), "serviceEndpoint": at}))
            .collect();
        let document = json!({"id": did, "service": services}).to_string();
        let at = here.memory.directory.document(did).unwrap();
        here.world.put(at.url(), document);
        assert_eq!(here.who(did, false).unwrap().services.len(), 16);
    }
    let kept = |did: &String| {
        let mut identities = hold(&here.memory.spaces.identities);
        identities.known.find(did, u64::MAX, 0).is_some()
    };
    let kept = dids.iter().filter(|did| kept(did)).count();
    assert!((1..=MOST_BYTES / (16 * at.len())).contains(&kept), "{kept}");
}
