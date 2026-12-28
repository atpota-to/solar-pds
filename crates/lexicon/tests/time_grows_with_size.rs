//! Checking a record takes time in proportion to its size, whatever it holds.
//!
//! A record may be a million bytes, and it is checked while everybody else waits
//! for the store. A check that compares each part of a string with all the
//! parts before it takes milliseconds for a post and minutes for a record of
//! that size, so one small request would stop the server. Here every string
//! format, and every kind of field a known lexicon has, is given the longest
//! way round that is known for it, at one size and at eight times that size.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solarpds_drisl::from_json;
use solarpds_lexicon::{Catalog, builtin, formats};
use std::fmt::Write as _;
use std::hint::black_box;
use std::time::{Duration, Instant};

/// The format or the lexicon that something is checked by, what is long about
/// it, and what makes one of about that many bytes.
type Case<'a> = (&'a str, &'a str, &'a dyn Fn(usize) -> String);

/// The smaller size, in bytes.
const SIZE: usize = 16 * 1024;

/// How many times that the larger one is.
const TIMES: usize = 8;

/// How much longer than its share the larger may take: a check of every part
/// against every other takes eight times its share.
const SLACK: u32 = 3;

/// The shortest of three tries at `run`, made `times` times without a stop.
fn took(times: usize, run: &dyn Fn()) -> Duration {
    (0..3)
        .map(|_| {
            let began = Instant::now();
            for _ in 0..times {
                run();
            }
            began.elapsed()
        })
        .min()
        .unwrap()
}

/// Checks that `check` takes no longer than its share for what `make` gives at
/// the larger size.
///
/// The larger one is held against as many runs of the smaller as have the same
/// size together. On a busy machine whatever takes long is stopped now and then
/// to let others go on, and what is over in a moment is not: one short run
/// against one long one would tell how busy the machine is. A few tries are
/// given all the same.
fn holds<T>(what: &str, make: impl Fn(usize) -> T, check: impl Fn(&T)) {
    let (small, large) = (make(SIZE), make(SIZE * TIMES));
    let mut last = (Duration::ZERO, Duration::ZERO);
    for _ in 0..5 {
        let times = (took(TIMES, &|| check(&small)), took(1, &|| check(&large)));
        // What takes next to no time cannot be measured, and does no harm.
        if times.1 <= times.0.max(Duration::from_micros(160)) * SLACK {
            return;
        }
        last = times;
    }
    panic!(
        "{what}: {TIMES} times {SIZE} bytes take {:?}, and as many in one take {:?}",
        last.0, last.1
    );
}

/// `head`, then `piece` as often as there is room, each with its number.
fn many(size: usize, head: &str, piece: impl Fn(usize) -> String, tail: &str) -> String {
    let mut out = head.to_owned();
    let mut n = 0;
    while out.len() < size {
        out.push_str(&piece(n));
        n += 1;
    }
    out.push_str(tail);
    out
}

#[test]
fn a_string_of_any_format_is_checked_in_time_that_grows_with_its_length() {
    // Each is the longest way round for its format: the check gets to its end,
    // or as far as it can.
    let long: &[Case<'_>] = &[
        ("language", "variants that all differ", &|size| {
            many(size, "en", |n| format!("-{n:05x}"), "")
        }),
        ("language", "short variants that all differ", &|size| {
            many(size, "en", |n| format!("-{}{:03x}", n % 10, n / 10), "")
        }),
        ("language", "an extension of many parts", &|size| {
            many(size, "en-a", |_| "-aa".into(), "")
        }),
        ("language", "many extensions", &|size| {
            many(size, "en", |n| format!("-{}-aa", n % 10), "")
        }),
        ("language", "a long private part", &|size| {
            many(size, "x", |_| "-a".into(), "")
        }),
        ("datetime", "a long fraction", &|size| {
            many(size, "2026-12-24T00:00:00.", |_| "0".into(), "Z")
        }),
        ("uri", "a long path", &|size| {
            many(size, "https://a", |_| "/a".into(), "")
        }),
        ("at-uri", "a long record key", &|size| {
            many(size, "at://did:web:a/a.b.c/", |_| "a".into(), "")
        }),
        ("did", "a long name", &|size| {
            many(size, "did:web:a", |_| ".a".into(), "")
        }),
        ("handle", "many labels", &|size| {
            many(size, "a", |_| ".a".into(), "")
        }),
        ("at-identifier", "many labels", &|size| {
            many(size, "a", |_| ".a".into(), "")
        }),
        ("nsid", "many segments", &|size| {
            many(size, "a", |_| ".a".into(), "")
        }),
        ("cid", "a long hash", &|size| {
            many(size, "b", |_| "a".into(), "")
        }),
        ("tid", "a long one", &|size| {
            many(size, "3", |_| "k".into(), "")
        }),
        ("record-key", "a long one", &|size| {
            many(size, "a", |_| "a".into(), "")
        }),
        ("space-ref", "a long one", &|size| {
            many(size, "at:space/", |_| "a/".into(), "")
        }),
    ];
    for (format, what, make) in long {
        holds(&format!("{format}, {what}"), make, |text| {
            black_box(formats::check(format, text));
        });
    }
}

/// A post with more fields in it.
fn post(more: &str) -> String {
    format!(
        r#"{{"$type":"app.bsky.feed.post","createdAt":"2026-12-24T00:00:00Z","text":""{more}}}"#
    )
}

/// `piece` as often as there is room, with commas between.
fn list(size: usize, piece: impl Fn(usize) -> String) -> String {
    let mut out = String::new();
    let mut n = 0;
    while out.len() < size {
        let comma = if n > 0 { "," } else { "" };
        write!(out, "{comma}{}", piece(n)).unwrap();
        n += 1;
    }
    out
}

/// What a labeller says of itself, with descriptions made of `piece`: the only
/// known field in which graphemes are counted in a text of 100 kilobytes.
fn labeller(size: usize, piece: &str) -> String {
    let one = |_| {
        let text = piece.repeat((size / 4).min(99_000) / piece.len());
        format!(r#"{{"lang":"en","name":"n","description":"{text}"}}"#)
    };
    format!(
        r#"{{"$type":"app.bsky.labeler.service","createdAt":"2026-12-24T00:00:00Z","policies":{{"labelValues":[],"labelValueDefinitions":[{{"identifier":"a","severity":"alert","blurs":"none","locales":[{}]}}]}}}}"#,
        list(size, one)
    )
}

#[test]
fn a_record_is_checked_in_time_that_grows_with_its_size() {
    let catalog = builtin();
    let facet = |features: &str| {
        format!(r#"{{"index":{{"byteStart":0,"byteEnd":0}},"features":[{features}]}}"#)
    };
    let tag = r##"{"$type":"app.bsky.richtext.facet#tag","tag":"a"}"##;
    let records: &[Case<'_>] = &[
        ("app.bsky.feed.post", "many languages", &|size| {
            post(&format!(
                r#","langs":[{}]"#,
                list(size, |_| "\"en\"".into())
            ))
        }),
        (
            "app.bsky.feed.post",
            "a language of many variants",
            &|size| {
                let tag = many(size, "en", |n| format!("-{n:05x}"), "");
                post(&format!(r#","langs":["{tag}"]"#))
            },
        ),
        ("app.bsky.feed.post", "many facets", &|size| {
            post(&format!(r#","facets":[{}]"#, list(size, |_| facet(""))))
        }),
        ("app.bsky.feed.post", "a facet of many features", &|size| {
            let features = list(size, |_| tag.into());
            post(&format!(r#","facets":[{}]"#, facet(&features)))
        }),
        ("app.bsky.feed.post", "fields nobody knows", &|size| {
            post(&many(size, "", |n| format!(r#","x{n:07}":0"#), ""))
        }),
        (
            "app.bsky.feed.post",
            "an embed nobody knows, deep",
            &|size| {
                let deep = list(size, |_| format!("{}{}", "[".repeat(25), "]".repeat(25)));
                post(&format!(r#","embed":{{"$type":"a.b.c","x":[{deep}]}}"#))
            },
        ),
        ("app.bsky.feed.threadgate", "many hidden replies", &|size| {
            let reply = r#""at://did:web:a.example/app.bsky.feed.post/3kaaaaaaaaaa2""#;
            format!(
                r#"{{"$type":"app.bsky.feed.threadgate","createdAt":"2026-12-24T00:00:00Z","post":{reply},"hiddenReplies":[{}]}}"#,
                list(size, |_| reply.into())
            )
        }),
        ("app.bsky.labeler.service", "a text of flags", &|size| {
            labeller(size, "\u{1F1E6}")
        }),
        (
            "app.bsky.labeler.service",
            "a text of joined faces",
            &|size| labeller(size, "\u{1F468}\u{200D}"),
        ),
        ("app.bsky.labeler.service", "a text of accents", &|size| {
            labeller(size, "\u{0301}")
        }),
        (
            "app.bsky.labeler.service",
            "a text of joined letters",
            &|size| labeller(size, "\u{0915}\u{094D}"),
        ),
        (
            "app.bsky.labeler.service",
            "a text of prepended marks",
            &|size| labeller(size, "\u{0600}"),
        ),
    ];
    for (collection, what, make) in records {
        let make = |size| from_json(make(size).as_bytes()).expect(what);
        holds(&format!("{collection}, {what}"), make, |record| {
            let _ = black_box(catalog.validate_record(collection, "3kaaaaaaaaaa2", record));
        });
    }
}

#[test]
fn a_nested_record_is_checked_in_time_that_grows_with_its_size() {
    // No known lexicon refers to itself; one added to the catalog may.
    let mut catalog = Catalog::default();
    let tree = r##"{"lexicon":1,"id":"com.example.tree","defs":{
        "main":{"type":"record","key":"any","record":{"type":"object","properties":{
            "branch":{"type":"ref","ref":"#branch"}}}},
        "branch":{"type":"object","properties":{
            "all":{"type":"array","items":{"type":"union","refs":["#leaf","#branch"]}}}},
        "leaf":{"type":"object","properties":{"n":{"type":"integer"}}}}}"##;
    catalog.add_json(tree.as_bytes()).unwrap();
    let leaf = r##"{"$type":"com.example.tree#leaf","n":1}"##;
    let make = |size: usize| {
        let mut all = list(size, |_| leaf.into());
        // Each branch is two levels, and JSON may have 32.
        for _ in 0..12 {
            all = format!(r##"{{"$type":"com.example.tree#branch","all":[{all}]}}"##);
        }
        let json = format!(r#"{{"$type":"com.example.tree","branch":{all}}}"#);
        from_json(json.as_bytes()).unwrap()
    };
    holds("a tree of branches", make, |record| {
        catalog
            .validate_record("com.example.tree", "a", record)
            .unwrap();
    });
}
