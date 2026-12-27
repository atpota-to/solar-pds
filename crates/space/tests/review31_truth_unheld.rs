//! Rules of this crate that no other test holds: each of these passes, and
//! fails if the one line it is about is taken out.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_space::star::{self, Item, LIMITS, Reader, StarError};
use solarpds_space::{Access, Apps, Decision, Member, Policy};
use solarpds_syntax::Did;

const AUTHORITY: &str = "did:plc:ewvi7nxzyoun6zhxrhs64oiz";

/// A small archive with one pair, up to its end.
fn archive() -> Vec<u8> {
    let mut out = Vec::new();
    // A map with a `$type` of one letter.
    star::head(b"\xa1\x65$type\x61x", &mut out);
    star::pair(b"key", b"value", &mut out);
    star::end(&mut out);
    out
}

/// Something behind the end of an archive is an error for whoever asks what
/// comes next, and also for whoever stops at the end and asks no more.
#[test]
fn what_comes_behind_the_end_is_refused_twice_over() {
    let to_the_end = |bytes: &[u8]| {
        let mut reader = Reader::new(LIMITS);
        reader.feed(bytes);
        while reader.next().unwrap().unwrap() != Item::End {}
        reader
    };
    let mut more = archive();
    more.push(0);
    assert_eq!(to_the_end(&archive()).next(), Ok(None));
    assert_eq!(to_the_end(&archive()).finish(), Ok(()));
    assert_eq!(to_the_end(&more).next(), Err(StarError::Malformed));
    assert_eq!(to_the_end(&more).finish(), Err(StarError::Malformed));
}

/// What a list says of somebody says nothing of whoever has not said who they
/// are, though it is handed over with them.
#[test]
fn who_has_not_said_who_they_are_is_on_no_list() {
    let policy = Policy::Member {
        public_read: false,
        public_write: false,
        apps: Apps::Any,
        publish_policy: false,
        publish_members: false,
    };
    let all = Member {
        read: true,
        write: true,
    };
    let authority = Did::new(AUTHORITY).unwrap();
    for access in [Access::Read, Access::Write] {
        let may = policy.may(authority, None, Some(all), access);
        assert_eq!(may, Decision::No, "{access:?}");
    }
}
