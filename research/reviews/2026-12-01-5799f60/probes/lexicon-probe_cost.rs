//! Probe, not a finding: how long the lexicon check of the largest post a
//! write may carry takes (the server takes a write body of up to 2 MiB),
//! and of 200 such checks, as one applyWrites of 200 small posts asks.
//! Prints times; asserts nothing.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solarpds_drisl::{Value, from_json};
use solarpds_lexicon::builtin;
use std::time::Instant;

#[test]
fn check_costs() {
    let catalog = builtin();
    // Facets have no limit on their number; each feature list neither.
    let facet = r#"{"index":{"byteStart":0,"byteEnd":2},"features":[{"$type":"app.bsky.richtext.facet#tag","tag":"x"},{"$type":"app.bsky.richtext.facet#link","uri":"https://example.com/"}]}"#;
    let mut json = String::from(
        r#"{"$type":"app.bsky.feed.post","text":"hi","createdAt":"2026-12-01T00:00:00.000Z","facets":["#,
    );
    let mut n = 0;
    while json.len() + facet.len() + 4 < 2 * 1024 * 1024 {
        if n > 0 {
            json.push(',');
        }
        json.push_str(facet);
        n += 1;
    }
    json.push_str("]}");
    let record: Value = from_json(json.as_bytes()).unwrap();
    let began = Instant::now();
    let got = catalog.validate_record("app.bsky.feed.post", "3kaaaaaaaaaa2", &record);
    eprintln!(
        "a post of {} bytes with {n} facets: checked in {:?} ({got:?})",
        json.len(),
        began.elapsed()
    );

    // 200 small posts, each checked on its own, as applyWrites does: each
    // check reads the documents it needs again.
    let small: Value = from_json(
        br#"{"$type":"app.bsky.feed.post","text":"hello","createdAt":"2026-12-01T00:00:00.000Z","embed":{"$type":"app.bsky.embed.recordWithMedia","record":{"record":{"uri":"at://did:plc:ewvi7nxzyoun6zhxrhs64oiz/app.bsky.feed.post/3kaaaaaaaaaa2","cid":"bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"}},"media":{"$type":"app.bsky.embed.images","images":[{"alt":"","image":{"$type":"blob","ref":{"$link":"bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"},"mimeType":"image/png","size":10}}]}},"labels":{"$type":"com.atproto.label.defs#selfLabels","values":[{"val":"x"}]}}"#,
    )
    .unwrap();
    let began = Instant::now();
    for _ in 0..200 {
        catalog
            .validate_record("app.bsky.feed.post", "3kaaaaaaaaaa2", &small)
            .unwrap();
    }
    eprintln!("200 posts with a quote and an image: checked in {:?}", began.elapsed());

    // applyWrites here has no limit on the number of writes (the reference
    // refuses more than 200); a 2 MiB body holds about 16,000 of these.
    let tiny: Value =
        from_json(br#"{"$type":"app.bsky.feed.post","text":"","createdAt":"2026-12-01T00:00:00Z"}"#)
            .unwrap();
    let began = Instant::now();
    for _ in 0..16_000 {
        catalog
            .validate_record("app.bsky.feed.post", "3kaaaaaaaaaa2", &tiny)
            .unwrap();
    }
    eprintln!("16,000 minimal posts: checked in {:?}", began.elapsed());
}
