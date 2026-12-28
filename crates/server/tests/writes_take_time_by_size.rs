//! A write takes time in proportion to its size, whatever is in it, from its
//! first byte to its commit. Everybody else waits for the store meanwhile, and
//! a body may be a million bytes. What checking a record against its lexicon
//! takes is tried more closely in `crates/lexicon/tests/time_grows_with_size.rs`;
//! here are the ways a whole request can be made slow.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use space_support::{Person, World, by_members, start};
use std::time::{Duration, Instant};

/// The smaller size, in bytes, and how many times that the larger one is.
const SIZE: usize = 100_000;
const TIMES: usize = 8;

/// How much longer than its share the larger may take. Each piece compared with
/// every other would take eight times its share.
const SLACK: u32 = 3;

/// How often each is tried, as the machine may be busy.
const TRIES: usize = 4;

/// Stands for the account in a body.
const WHO: &str = "did:plc:whoeverwritesthiswrites";

/// A method, what is in the body, and the body of a size.
type Shape<'a> = (&'a str, &'a str, &'a dyn Fn(usize) -> String);

/// `piece` as often as there is room, with commas between.
fn list(size: usize, piece: impl Fn(usize) -> String) -> String {
    let mut out = String::new();
    let mut n = 0;
    while out.len() < size {
        if n > 0 {
            out.push(',');
        }
        out.push_str(&piece(n));
        n += 1;
    }
    out
}

#[test]
fn a_write_of_any_shape_takes_time_that_grows_with_its_size() {
    let world = World::new();
    // Somebody else for each try: all of them once are about half of what an account may write
    // in an hour, nearly all of that the batches.
    let people: Vec<Person> = (0..TRIES)
        .map(|n| Person::new(&format!("ann{n}"), "one.test"))
        .collect();
    let server = start(&world, "one.test", &people.iter().collect::<Vec<_>>());
    let mut blob = json!(null);
    let auths: Vec<String> = people
        .iter()
        .map(|person| {
            let auth = server.app_password(person);
            server.keep_space(person, &person.space("den"), &by_members(false, false), &[]);
            let upload = format!("{auth}Content-Type: a/b\r\n");
            let sent = server.ask("POST", "com.atproto.repo.uploadBlob", &upload, "hello");
            // The same for everybody.
            blob = sent.json()["blob"].clone();
            auth
        })
        .collect();
    let did = WHO;
    let old = format!(r#"{{"cid":{},"mimeType":"a/b"}}"#, blob["ref"]["$link"]);

    let record = |inner: String| {
        format!(r#"{{"repo":"{did}","collection":"com.example.thing","record":{{"x":[{inner}]}}}}"#)
    };
    let post = |more: String| {
        format!(
            r#"{{"repo":"{did}","collection":"app.bsky.feed.post","record":{{"text":"","createdAt":"2026-12-24T00:00:00Z"{more}}}}}"#
        )
    };
    // As many writes as a batch may have, each of a kind of its own and with a
    // key as long as may be, so that whatever is looked for is looked for in
    // the longest list there is.
    let batch = |size: usize| {
        let write = |n: usize| {
            let much = list(size / 200, |_| "[[]]".into());
            format!(
                r#"{{"$type":"com.atproto.repo.applyWrites#create","collection":"com.example.kind{n}","rkey":"{}{n:03}{size}","value":{{"x":[{much}]}}}}"#,
                "k".repeat(480)
            )
        };
        let all: Vec<String> = (0..200).map(write).collect();
        format!(r#"{{"repo":"{did}","writes":[{}]}}"#, all.join(","))
    };
    let create = "com.atproto.repo.createRecord";
    let writes: &[Shape<'_>] = &[
        (create, "lists in lists", &|size| {
            let deep = format!("{}{}", "[".repeat(26), "]".repeat(26));
            record(list(size, |_| deep.clone()))
        }),
        (create, "many fields", &|size| {
            let fields = list(size, |n| format!(r#""{n:07}":0"#));
            record(format!("{{{fields}}}"))
        }),
        (create, "one blob many times", &|size| {
            record(list(size, |_| blob.to_string()))
        }),
        (create, "one blob many times, the old way", &|size| {
            record(list(size, |_| old.clone()))
        }),
        (create, "a language of many variants", &|size| {
            let variants = list(size, |n| format!("{n:05x}")).replace(',', "-");
            post(format!(r#","langs":["en-{variants}"]"#))
        }),
        (create, "many facets", &|size| {
            let facet = r#"{"index":{"byteStart":0,"byteEnd":0},"features":[]}"#;
            post(format!(
                r#","facets":[{}]"#,
                list(size, |_| facet.to_owned())
            ))
        }),
        (
            "com.atproto.repo.putRecord",
            "many small numbers",
            &|size| {
                record(list(size, |_| "0".into()))
                    .replace(r#""record""#, r#""rkey":"one","record""#)
            },
        ),
        ("com.atproto.repo.applyWrites", "a whole batch", &batch),
        ("app.bsky.actor.putPreferences", "many of them", &|size| {
            let one = |_| r#"{"$type":"app.bsky.a"}"#.to_owned();
            format!(r#"{{"preferences":[{}]}}"#, list(size, one))
        }),
    ];
    for (method, what, make) in writes {
        let took = |n: usize, size: usize| {
            let headers = format!("{}Content-Type: application/json\r\n", auths[n]);
            let body = make(size).replacen(WHO, &people[n].did, 1);
            let began = Instant::now();
            let reply = server.ask("POST", method, &headers, &body);
            let took = began.elapsed();
            // The same batch a second time is refused where it would be made.
            assert!(
                [200, 400].contains(&reply.status),
                "{what}: {}",
                reply.text()
            );
            took
        };
        let best = |n, size| (0..2).map(|_| took(n, size)).min().unwrap();
        let mut last = (Duration::ZERO, Duration::ZERO);
        let holds = (0..TRIES).any(|n| {
            last = (best(n, SIZE), best(n, SIZE * TIMES));
            last.1 <= last.0 * TIMES as u32 * SLACK
        });
        assert!(
            holds,
            "{method}, {what}: {SIZE} bytes take {:?}, and {TIMES} times as many take {:?}",
            last.0, last.1
        );
    }
}
