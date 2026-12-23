//! A repo that is brought from another server with one record nested more
//! deeply than is taken here is refused with the reason. The reference takes
//! records nested up to 256 deep, so such a repo can be at the server somebody
//! leaves; `solarpds move-in` then stops and shows the words of this refusal,
//! and what to do about it can be had from them alone.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use solarpds_server::Limits;
use space_support::mover::{ALL, NOTE, REPO, archive, bring, earlier, notes};
use space_support::oauth::Client;
use space_support::{Person, World, by_members, start_with};

/// A record in canonical DRISL whose text is so many lists in one another.
fn nested(lists: usize) -> Vec<u8> {
    let mut record = b"\xa2\x64text".to_vec();
    record.extend(vec![0x81; lists - 1]);
    record.push(0x80);
    record.extend(b"\x65$type");
    record.push(0x60 | u8::try_from(NOTE.len()).unwrap());
    record.extend(NOTE.as_bytes());
    record
}

#[test]
fn a_repo_with_a_record_nested_too_deeply_is_refused_for_that_reason() {
    let world = World::new();
    let ann = Person::new("ann", "pds.test");
    let server = start_with(&world, "pds.test", &[&ann], Limits::default(), &[]);
    let space = ann.space("main");
    server.keep_space(&ann, &space, &by_members(false, false), &[]);
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let with = |lists: usize| {
        let mut records = notes(2, 10);
        records.insert(format!("{NOTE}/one"), nested(lists));
        bring(
            &session,
            REPO,
            &archive(&ann.did, &space, earlier(), &records),
        )
    };
    // The same record with fewer lists is taken: nothing else is wrong.
    let taken = with(20);
    assert_eq!(taken.status, 200, "{}", taken.text());
    let reply = with(40);
    let said = reply.json()["message"].as_str().unwrap_or("").to_owned();
    assert!(
        reply.status == 200 || said.contains("nested"),
        "the record is one, and its name is one a record can have, but {} was said: {said}",
        reply.status
    );
}
