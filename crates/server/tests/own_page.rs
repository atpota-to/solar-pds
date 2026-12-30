//! The page of somebody's own, which anybody can open once it is switched on: what is on it
//! and what is not, its feed, its pictures, and that nobody is told of one that is off. Asked
//! for as a browser and as a feed reader would, over real connections.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    DID, HANDLE, HOST, ORIGIN, Reply, Server, add_account, connect, now, read_reply, request, start,
};
use serde_json::json;
use solarpds_drisl::{Cid, from_json};
use solarpds_store::{PowerState, RecordWrite};
use solarpds_syntax::Tid;
use std::io::Write as _;

/// What a browser says it takes when somebody opens an address.
const OPENS: &str = "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n";
/// Somebody else, who has an account here in some tests.
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";
/// Where the page is.
const PAGE: &str = "/@owner.test";

fn open(server: &Server, path: &str) -> Reply {
    request(server, "GET", path, OPENS, "")
}

/// Opens the root of another name that leads to the same server.
fn open_at(server: &Server, host: &str, path: &str) -> Reply {
    let mut stream = connect(server);
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\n{OPENS}\r\n").unwrap();
    read_reply(&mut stream, false)
}

/// What is on a page, without its style sheets.
fn body(reply: &Reply) -> String {
    let text = reply.text();
    text.split_once("</style></head>").expect("a page").1.into()
}

/// What stands between two marks in a text, the first time.
fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let (_, rest) = text.split_once(from).expect("the first mark");
    rest.split_once(to).expect("the second mark").0
}

fn switch(server: &Server, did: &str, on: bool) {
    let store = server.store();
    let account = store.account(did).unwrap().unwrap();
    store.set_page(&account, on).unwrap();
}

/// The key of the post that was written as number `n`, a minute after the one before it.
fn key(n: u64) -> String {
    let start = (now() - 100_000) * 1_000_000;
    // The same for all of a test, however long it takes.
    let start = start - start % 100_000_000_000;
    Tid::from_parts(start + n * 60_000_000, 0)
        .unwrap()
        .to_string()
}

/// A record as the store has it, from JSON.
fn stored(record: &serde_json::Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    let record = from_json(record.to_string().as_bytes()).unwrap();
    assert!(record.encode(&mut bytes));
    bytes
}

/// Writes a record of the first account, given as JSON.
fn put(server: &Server, collection: &str, rkey: &str, record: &serde_json::Value) {
    let write = RecordWrite::Create {
        collection,
        rkey,
        record: &stored(record),
    };
    let at = now() * 1_000_000;
    server.store().write(DID, &[write], at).unwrap();
}

/// Puts another record in the place of one.
fn change(server: &Server, collection: &str, rkey: &str, record: &serde_json::Value) {
    let write = RecordWrite::Update {
        collection,
        rkey,
        record: &stored(record),
    };
    let at = now() * 1_000_000;
    server.store().write(DID, &[write], at).unwrap();
}

/// Writes the posts with these numbers, all the same but for their keys, a hundred at once.
fn posts(server: &Server, numbers: std::ops::RangeInclusive<u64>, record: &serde_json::Value) {
    let record = stored(record);
    let keys: Vec<String> = numbers.map(key).collect();
    for keys in keys.chunks(100) {
        let create = |rkey| RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey,
            record: &record,
        };
        let writes: Vec<_> = keys.iter().map(|rkey| create(rkey)).collect();
        let at = now() * 1_000_000;
        server.store().write(DID, &writes, at).unwrap();
    }
}

/// Writes post number `n`, with this besides its words.
fn post(server: &Server, n: u64, words: &str, more: serde_json::Value) {
    let mut record = json!({
        "$type": "app.bsky.feed.post",
        "text": words,
        "createdAt": "2026-03-09T10:11:12.000Z",
    });
    for (name, value) in more.as_object().unwrap() {
        record[name] = value.clone();
    }
    put(server, "app.bsky.feed.post", &key(n), &record);
}

/// Takes in a picture, and gives what a record says of it.
fn picture(server: &Server, bytes: &[u8], mime: &str) -> (String, serde_json::Value) {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let at = now() * 1_000_000;
    store
        .upload_blob(&account, &mut &bytes[..], mime, at)
        .unwrap();
    let cid = Cid::of_raw(bytes).to_string();
    let blob =
        json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": mime, "size": bytes.len()});
    (cid, blob)
}

/// The first bytes of a PNG file: nobody here looks further.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n a picture of a panel";

#[test]
fn nobody_is_told_of_a_page_that_is_not_on() {
    let server = start("own-off");
    post(&server, 1, "Hello from the garden.", json!({}));
    add_account(&server.store(), OTHER, "bo.test");
    let nobody = open(&server, "/@nobody.test");
    assert_eq!(nobody.status, 404);
    let same = |path: &str| {
        let page = open(&server, path);
        assert_eq!((page.status, page.text()), (404, nobody.text()), "{path}");
        assert_eq!(page.header("cache-control"), Some("no-store"));
        // A program gets what it gets at any address where nothing is.
        let reply = request(&server, "GET", path, "", "");
        assert_eq!(reply.error(), (404, "NotFound".into()), "{path}");
    };
    let all = |of: &str| {
        for part in ["", "/", "/feed", &format!("/post/{}", key(1)), "/picture/x"] {
            same(&format!("{of}{part}"));
        }
    };
    all(PAGE);
    all(&format!("/@{DID}"));
    assert!(!body(&open(&server, "/")).contains("Pages here"));
    // At the address of the handle there is the front door, as ever.
    let door = open(&server, "/").text();
    assert_eq!(open_at(&server, HANDLE, "/").text(), door);

    // Somebody else has theirs on, and that says nothing of this one.
    switch(&server, OTHER, true);
    assert_eq!(open(&server, "/@bo.test").status, 200);
    all(PAGE);
    let door = body(&open(&server, "/"));
    assert_eq!(door.matches("/@").count(), 1, "{door}");

    // One that is switched on goes with its account.
    switch(&server, DID, true);
    assert_eq!(open(&server, PAGE).status, 200);
    let store = server.store();
    store.deactivate(DID, now() * 1_000_000).unwrap();
    all(PAGE);
    assert!(!body(&open(&server, "/")).contains("owner.test"));
    store.activate(DID, now() * 1_000_000).unwrap();
    assert_eq!(open(&server, PAGE).status, 200);
    // Nothing else is there, whatever is asked for below it.
    for part in ["/feed/x", "/post", "/post/", "/post/a/b", "/x", "/picture/"] {
        assert_eq!(
            open(&server, &format!("{PAGE}{part}")).status,
            404,
            "{part}"
        );
    }
    let posted = request(&server, "POST", PAGE, OPENS, "");
    assert_eq!(posted.status, 405);
}

#[test]
fn it_has_the_profile_and_the_posts_and_nothing_that_was_said_to_others() {
    let server = start("own-posts");
    let (cid, blob) = picture(&server, PNG, "image/png");
    let (face, avatar) = picture(&server, b"\xff\xd8\xff a face", "image/jpeg");
    let profile = json!({
        "$type": "app.bsky.actor.profile",
        "displayName": "Ada <b>&\n of the \u{202e}garden",
        "description": "First line.\nSecond \"line\".",
        "avatar": avatar,
    });
    put(&server, "app.bsky.actor.profile", "self", &profile);
    let uri = |did: &str, n: u64| json!({"uri": format!("at://{did}/app.bsky.feed.post/{}", key(n)), "cid": cid});
    post(&server, 1, "The oldest.", json!({}));
    let answer = json!({"reply": {"root": uri(OTHER, 1), "parent": uri(OTHER, 1)}});
    post(&server, 2, "Said to somebody else.", answer);
    let answer = json!({"reply": {"root": uri(OTHER, 1), "parent": uri(DID, 2)}});
    post(&server, 3, "And one more thing to them.", answer);
    let thread = json!({"reply": {"root": uri(DID, 1), "parent": uri(DID, 1)}});
    post(&server, 4, "The oldest goes on.", thread);
    // A joined emoji is before the link, so its place is counted in bytes.
    let words = "\u{1f469}\u{200d}\u{1f33e} See <example> and @bo.\nThen #sun";
    let at = |part: &str| {
        let from = words.find(part).unwrap();
        json!({"byteStart": from, "byteEnd": from + part.len()})
    };
    let link = |to: &str| json!([{"$type": "app.bsky.richtext.facet#link", "uri": to}]);
    let facets = json!({"facets": [
        {"index": at("@bo"), "features": [{"$type": "app.bsky.richtext.facet#mention", "did": OTHER}]},
        {"index": at("<example>"), "features": link("https://example.com/?a=1&b=\"2\"")},
        // Over one that is there, past the end, the wrong way round, inside of a letter, and
        // where a browser is not to be led.
        {"index": at("example"), "features": link("https://over.example/")},
        {"index": {"byteStart": 5, "byteEnd": 9999}, "features": link("https://past.example/")},
        {"index": {"byteStart": 9, "byteEnd": 4}, "features": link("https://back.example/")},
        {"index": {"byteStart": 1, "byteEnd": 3}, "features": link("https://inside.example/")},
        {"index": at("Then"), "features": link("javascript:alert(1)")},
        {"index": at("#sun"), "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "sun"}]},
    ]});
    post(&server, 5, words, facets);
    let pictures = json!({"embed": {"$type": "app.bsky.embed.images", "images": [
        {"alt": "A panel, \"tilted\"", "image": blob, "aspectRatio": {"width": 4, "height": 3}},
        {"alt": "", "image": blob, "aspectRatio": {"width": 0, "height": -1}},
        {"alt": "It has no picture"},
    ]}});
    post(&server, 6, "", pictures);
    let gallery = json!({"embed": {"$type": "app.bsky.embed.recordWithMedia",
    "record": {"$type": "app.bsky.embed.record", "record": uri(OTHER, 9)},
    "media": {"$type": "app.bsky.embed.gallery", "items": [
        {"$type": "app.bsky.embed.gallery#image", "alt": "In a gallery", "image": blob},
    ]}}});
    post(&server, 7, "Two in one.", gallery);
    let card = json!({"embed": {"$type": "app.bsky.embed.external", "external": {
        "uri": "https://example.com/post", "title": "On <panels>", "description": "How they tilt.",
    }}});
    post(&server, 8, "Read this.", card);
    let (_, film) = picture(&server, b"a film", "video/mp4");
    let video =
        json!({"embed": {"$type": "app.bsky.embed.video", "alt": "Clouds go by", "video": film}});
    post(&server, 9, "It moves.", video);
    post(
        &server,
        10,
        "Written at no time.",
        json!({"createdAt": "yesterday"}),
    );

    switch(&server, DID, true);
    let page = open(&server, PAGE);
    assert_eq!(page.status, 200);
    let text = body(&page);
    for part in [
        "<h1 dir=\"auto\" lang=\"\">Ada &lt;b&gt;&amp; of the garden</h1><code>@owner.test</code>",
        "<p dir=\"auto\" lang=\"\">First line.<br>Second &quot;line&quot;.</p>",
        &format!("<img src=\"{PAGE}/picture/{face}\" alt=\"\">"),
        "<p dir=\"auto\" lang=\"\">\u{1f469}\u{200d}\u{1f33e} See <a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\">&lt;example&gt;</a> and ",
        &format!("<a href=\"https://bsky.app/profile/{OTHER}\">@bo</a>.<br>Then #sun</p>"),
        &format!(
            "<img src=\"{PAGE}/picture/{cid}\" lang=\"\" alt=\"A panel, &quot;tilted&quot;\" loading=\"lazy\" width=\"4\" height=\"3\">"
        ),
        "lang=\"en\" alt=\"A picture without a description\" loading=\"lazy\"></a>",
        "alt=\"In a gallery\" loading=\"lazy\"></a>",
        &format!(
            "<a href=\"https://bsky.app/profile/{OTHER}/post/{}\">The post that this one quotes</a>",
            key(9)
        ),
        "<a href=\"https://example.com/post\" dir=\"auto\" lang=\"\">On &lt;panels&gt;</a><br><span dir=\"auto\" lang=\"\">How they tilt.</span></p>",
        &format!(
            "<a href=\"https://bsky.app/profile/{DID}/post/{}\">A video, on Bluesky</a><br><span dir=\"auto\" lang=\"\">Clouds go by</span>",
            key(9)
        ),
        &format!(
            "<a href=\"{PAGE}/post/{}\"><time datetime=\"2026-03-09T10:11:12.000Z\">9\u{a0}Mar\u{a0}2026</time></a>",
            key(1)
        ),
        &format!("<a href=\"{ORIGIN}/\">pds.test</a>"),
    ] {
        assert!(text.contains(part), "no {part} in {text}");
    }
    for part in [
        "somebody else",
        "more thing",
        "over.example",
        "past.example",
        "back.example",
        "inside.example",
        "javascript",
        "yesterday",
        "It has no picture",
        "\u{202e}",
        "Older posts",
        "<script",
        " style=",
        "\u{1}",
    ] {
        assert!(!text.contains(part), "{part} in {text}");
    }
    let place = |words: &str| text.find(words).unwrap();
    assert!(place("no time") < place("It moves") && place("goes on") < place("The oldest.<"));
    assert_eq!(text.matches("<article>").count(), 8);

    // One of them alone, which is what others can link to.
    let one = open(&server, &format!("{PAGE}/post/{}", key(4)));
    assert_eq!(one.status, 200);
    assert!(
        one.text()
            .contains("<title>Ada &lt;b&gt;&amp; of the garden: The oldest goes on.")
    );
    assert_eq!(body(&one).matches("<article>").count(), 1);
    let whose = format!(
        "<h1 dir=\"auto\" lang=\"\"><a href=\"{PAGE}\">Ada &lt;b&gt;&amp; of the garden</a></h1><code>@owner.test</code>"
    );
    assert!(body(&one).contains(&whose));
    // Not one that is an answer to others, nor one that is not there.
    for n in [2, 3, 11] {
        assert_eq!(
            open(&server, &format!("{PAGE}/post/{}", key(n))).status,
            404
        );
    }
    let old = open(&server, &format!("{PAGE}?before={}", key(4)));
    assert!(body(&old).contains("The oldest.") && !body(&old).contains("goes on"));
    assert!(!body(&old).contains("First line."));
    let none = open(&server, &format!("{PAGE}?before={}", key(1)));
    assert!(body(&none).contains("There is nothing older to show here."));
    // What is no key is as if nothing had been said.
    assert_eq!(body(&open(&server, &format!("{PAGE}?before=a%2Fb"))), text);
}

#[test]
fn a_page_runs_nothing_and_can_be_kept_for_a_while() {
    let server = start("own-headers");
    post(&server, 1, "Hello.", json!({}));
    switch(&server, DID, true);
    let by_did = format!("/@{DID}");
    let one = format!("{PAGE}/post/{}", key(1));
    for path in [PAGE, "/%40owner.test", "/@OWNER.test/", &by_did, &one] {
        let page = open(&server, path);
        assert_eq!(page.status, 200, "{path}");
        let policies: Vec<&str> = page
            .headers
            .iter()
            .filter(|(name, _)| name == "content-security-policy")
            .map(|(_, value)| &**value)
            .collect();
        assert_eq!(policies.len(), 2);
        assert_eq!(policies[1], "form-action 'self'");
        assert!(policies[0].starts_with("default-src 'none'; style-src 'sha256-"));
        assert!(policies[0].ends_with("; img-src 'self'; frame-ancestors 'none'; base-uri 'none'"));
        for (name, value) in [
            ("x-frame-options", "DENY"),
            ("x-content-type-options", "nosniff"),
            ("cache-control", "public, max-age=300"),
            ("x-robots-tag", "noindex"),
        ] {
            assert_eq!(page.header(name), Some(value), "{name}");
        }
        assert_eq!(page.header("set-cookie"), None);
        assert_eq!(page.header("pragma"), None);
        let feed = "<link rel=\"alternate\" type=\"application/atom+xml\" href=\"/@did:plc:oooooooooooooooooooooooo/feed\">";
        assert!(page.text().contains(feed), "{path}");
        let head = request(&server, "HEAD", path, OPENS, "");
        let length = page.body.len().to_string();
        assert_eq!(head.header("content-length"), Some(&*length));
    }
    let robots = request(&server, "GET", "/robots.txt", "", "");
    assert_eq!(
        robots.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    assert!(robots.text().contains("Disallow: /*?before=\n"));
}

#[test]
fn the_older_ones_are_on_the_next_pages_and_a_long_row_of_answers_ends_none() {
    let server = start("own-older");
    let to = json!({"uri": format!("at://{OTHER}/app.bsky.feed.post/{}", key(1)), "cid": "x"});
    let answer = json!({"reply": {"root": to, "parent": to}});
    for n in 1..=25 {
        post(&server, n, &format!("Number {n}."), json!({}));
    }
    let mut said = answer;
    said["$type"] = "app.bsky.feed.post".into();
    said["text"] = "An answer.".into();
    said["createdAt"] = "2026-03-09T10:11:12.000Z".into();
    posts(&server, 26..=540, &said);
    for n in 541..=542 {
        post(&server, n, &format!("Number {n}."), json!({}));
    }
    switch(&server, DID, true);
    let mut path = PAGE.to_owned();
    let mut had = Vec::new();
    let mut pages = Vec::new();
    loop {
        let text = body(&open(&server, &path));
        let before = had.len();
        for article in text.split("<article>").skip(1) {
            had.push(between(article, "Number ", ".").parse::<u64>().unwrap());
        }
        pages.push(had.len() - before);
        let Some((_, next)) = text.split_once("<a class=\"b\" href=\"") else {
            break;
        };
        assert!(next.contains("\">Older posts</a>"));
        path = next.split_once('"').unwrap().0.to_owned();
    }
    // The first ends where enough were looked at, the second is full, and then the rest.
    assert_eq!(pages, [2, 20, 5]);
    let all: Vec<u64> = [542, 541].into_iter().chain((1..=25).rev()).collect();
    assert_eq!(had, all);

    // Of somebody who has said nothing but answers of late, it does not say that there is
    // nothing.
    posts(&server, 543..=1050, &said);
    let text = body(&open(&server, PAGE));
    assert!(text.contains("The newest are answers to others") && text.contains("Older posts"));
}

#[test]
fn what_asks_not_to_be_shown_to_everybody_is_not() {
    let server = start("own-labels");
    let (_, blob) = picture(&server, PNG, "image/png");
    let labels = |label: &str| json!({"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": label}]});
    let pictures =
        json!({"$type": "app.bsky.embed.images", "images": [{"alt": "What it is", "image": blob}]});
    let more = json!({"labels": labels("graphic-media"), "embed": pictures});
    post(&server, 1, "With a warning.", more);
    let more = json!({"labels": labels("!no-unauthenticated"), "embed": pictures});
    post(&server, 2, "For some alone.", more);
    let mut profile = json!({
        "$type": "app.bsky.actor.profile",
        "displayName": "Ada",
        "avatar": blob,
        "labels": labels("sexual"),
    });
    put(&server, "app.bsky.actor.profile", "self", &profile);
    switch(&server, DID, true);
    let text = body(&open(&server, PAGE));
    assert!(text.contains(
        "With a warning.</p><p class=\"set\">What goes with this post has a content warning"
    ));
    let feed = open(&server, &format!("{PAGE}/feed")).text();
    for text in [&text, &feed] {
        for part in ["<img", "&lt;img", "What it is", "For some alone"] {
            assert!(!text.contains(part), "{part}");
        }
    }
    assert_eq!(
        open(&server, &format!("{PAGE}/post/{}", key(2))).status,
        404
    );

    // Whoever asks that of the whole account has no page, though it is on.
    profile["labels"] = labels("!no-unauthenticated");
    change(&server, "app.bsky.actor.profile", "self", &profile);
    let nobody = open(&server, "/@nobody.test").text();
    for part in ["", "/feed", &format!("/post/{}", key(1))] {
        let page = open(&server, &format!("{PAGE}{part}"));
        assert_eq!((page.status, page.text()), (404, nobody.clone()));
    }
    assert!(!body(&open(&server, "/")).contains("Pages here"));
    assert_eq!(
        open_at(&server, HANDLE, "/").text(),
        open(&server, "/").text()
    );
}

#[test]
fn while_power_is_saved_the_pictures_are_links() {
    let server = start("own-thrifty");
    let (cid, blob) = picture(&server, PNG, "image/png");
    let profile = json!({"$type": "app.bsky.actor.profile", "avatar": blob});
    put(&server, "app.bsky.actor.profile", "self", &profile);
    let pictures = json!({"embed": {"$type": "app.bsky.embed.images", "images": [{"alt": "A panel", "image": blob}]}});
    post(&server, 1, "Look.", pictures);
    switch(&server, DID, true);
    assert_eq!(body(&open(&server, PAGE)).matches("<img").count(), 2);
    for state in [PowerState::Thrifty, PowerState::Asleep] {
        let store = server.store();
        store.set_power(state, None, now() * 1_000_000).unwrap();
        let text = body(&open(&server, PAGE));
        assert!(!text.contains("<img"), "{text}");
        assert!(text.contains("This server is saving power"));
        let link = format!(
            "<a href=\"{PAGE}/picture/{cid}\">A picture</a>, which is not loaded, to save power.<br><span dir=\"auto\" lang=\"\">A panel</span></p>"
        );
        assert!(text.contains(&link), "{text}");
        assert_eq!(open(&server, &format!("{PAGE}/picture/{cid}")).status, 200);
    }
}

#[test]
fn a_feed_is_sent_again_only_when_there_is_something_new() {
    let server = start("own-feed");
    let (cid, blob) = picture(&server, PNG, "image/png");
    let profile = json!({"$type": "app.bsky.actor.profile", "displayName": "Ada\n& <co>"});
    put(&server, "app.bsky.actor.profile", "self", &profile);
    for n in 1..=22 {
        post(
            &server,
            n,
            &format!("Number {n}.\nMore & <more>."),
            json!({}),
        );
    }
    let pictures = json!({"embed": {"$type": "app.bsky.embed.images", "images": [{"alt": "A \"panel\"", "image": blob}]}});
    post(&server, 23, "", pictures);
    switch(&server, DID, true);
    let at = format!("{PAGE}/feed");
    // A feed reader does not say that it takes pages.
    let ask = |headers: &str| request(&server, "GET", &at, headers, "");
    let feed = ask("");
    assert_eq!(feed.status, 200);
    let kind = "application/atom+xml; charset=utf-8";
    assert_eq!(feed.header("content-type"), Some(kind));
    assert_eq!(feed.header("cache-control"), Some("public, max-age=300"));
    let text = feed.text();
    let head = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>Ada &amp; &lt;co&gt;</title><author><name>Ada &amp; &lt;co&gt;</name></author><id>{ORIGIN}/@{DID}</id><link href=\"{ORIGIN}{PAGE}\"/><link rel=\"self\" type=\"application/atom+xml\" href=\"{ORIGIN}/@{DID}/feed\"/><entry><title>A post without words</title><id>{ORIGIN}/@{DID}/post/{}</id><link href=\"{ORIGIN}/@{DID}/post/{}\"/>",
        key(23),
        key(23)
    );
    assert!(text.starts_with(&head), "{text}");
    let image = format!(
        "&lt;img src=&quot;{ORIGIN}/@{DID}/picture/{cid}&quot; lang=&quot;&quot; alt=&quot;A &amp;quot;panel&amp;quot;&quot;"
    );
    assert!(text.contains(&image), "{text}");
    assert!(text.contains("<title>Number 22.</title>"));
    assert!(text.contains("&lt;p dir=&quot;auto&quot; lang=&quot;&quot;&gt;Number 22.&lt;br&gt;More &amp;amp; &amp;lt;more&amp;gt;.&lt;/p&gt;</content></entry>"));
    assert!(text.ends_with("</entry><updated>2026-03-09T10:11:12.000Z</updated></feed>\n"));
    assert_eq!(text.matches("<entry>").count(), 20);
    // No tag but its own is in it.
    assert!(!text.contains("<br>") && !text.contains("<p "));

    let tag = feed.header("etag").unwrap().to_owned();
    // What is no post changes nothing for whoever follows them.
    let like = json!({"$type": "app.bsky.feed.like", "createdAt": "2026-03-09T10:11:12.000Z"});
    put(&server, "app.bsky.feed.like", &key(1), &like);
    let two = format!("\"x\"\r\nIf-None-Match: {tag}");
    for had in [
        &tag,
        &format!("W/{tag}"),
        &format!("\"x\", {tag}"),
        &two,
        "*",
    ] {
        let same = ask(&format!("If-None-Match: {had}\r\n"));
        assert_eq!((same.status, same.body.len()), (304, 0), "{had}");
        assert_eq!(same.header("etag"), Some(&*tag));
    }
    assert_eq!(ask("If-None-Match: \"x\"\r\n").status, 200);
    let had = format!("If-None-Match: {tag}\r\n");
    post(&server, 24, "News.", json!({}));
    let next = ask(&had);
    assert_eq!(next.status, 200);
    assert!(next.text().contains("<title>News.</title>"));

    // Under another handle the posts are the same ones to a reader.
    let ids = |text: &str| -> Vec<String> {
        let parts = text.split("<id>").skip(1);
        parts
            .map(|part| part.split_once('<').unwrap().0.to_owned())
            .collect()
    };
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let doc = store.did_doc(&account).unwrap().unwrap();
    store
        .set_identity(DID, Some("ada.example.com"), &doc, now() * 1_000_000)
        .unwrap();
    assert_eq!(ask("").status, 404);
    for at in ["ada.example.com", DID] {
        let moved = request(&server, "GET", &format!("/@{at}/feed"), "", "").text();
        assert_eq!(ids(&moved), ids(&next.text()), "{at}");
        assert!(!moved.contains("owner.test"), "{at}");
    }
}

#[test]
fn a_picture_is_shown_and_nothing_else_is() {
    let server = start("own-pictures");
    let (cid, blob) = picture(&server, PNG, "image/png");
    let (drawing, svg) = picture(&server, b"<svg onload='x'/>", "image/svg+xml");
    let (page, html) = picture(&server, b"<script>x</script>", "text/html");
    let (unused, _) = picture(&server, b"\x89PNG not in any post", "image/png");
    let images: Vec<_> = [&blob, &svg, &html]
        .into_iter()
        .map(|image| json!({"alt": "x", "image": image}))
        .collect();
    let pictures = json!({"embed": {"$type": "app.bsky.embed.images", "images": images}});
    post(&server, 1, "Look.", pictures);
    let path = |cid: &str| format!("{PAGE}/picture/{cid}");
    assert_eq!(open(&server, &path(&cid)).status, 404);
    switch(&server, DID, true);
    let shown = open(&server, &path(&cid));
    assert_eq!((shown.status, &*shown.body), (200, PNG));
    let tag = format!("\"{cid}\"");
    for (name, value) in [
        ("content-type", "image/png"),
        ("x-content-type-options", "nosniff"),
        ("cache-control", "public, max-age=86400, immutable"),
        ("cross-origin-resource-policy", "cross-origin"),
        ("content-security-policy", "default-src 'none'; sandbox"),
        ("etag", &tag),
        ("x-robots-tag", "noindex"),
    ] {
        assert_eq!(shown.header(name), Some(value), "{name}");
    }
    let had = format!("If-None-Match: {tag}\r\n");
    let same = request(&server, "GET", &path(&cid), &had, "");
    assert_eq!((same.status, same.body.len()), (304, 0));
    for cid in [&*drawing, &page, &unused, "x", ""] {
        let none = open(&server, &path(cid));
        assert_eq!(none.status, 404, "{cid}");
    }
    // Nor through the page of somebody else.
    add_account(&server.store(), OTHER, "bo.test");
    switch(&server, OTHER, true);
    assert_eq!(
        open(&server, &format!("/@bo.test/picture/{cid}")).status,
        404
    );
}

/// A handle whose name leads to this server is an address to give away.
#[test]
fn it_is_at_the_address_of_the_handle_as_well() {
    let server = start("own-handle");
    post(&server, 1, "Hello.", json!({}));
    switch(&server, DID, true);
    let page = open(&server, PAGE).text();
    for host in [HANDLE, "OWNER.test", "owner.test:8080"] {
        let there = open_at(&server, host, "/");
        assert_eq!((there.status, there.text()), (200, page.clone()), "{host}");
        assert_eq!(there.header("vary"), Some("Accept"));
    }
    // What a program gets there is what it always got.
    let mut stream = connect(&server);
    write!(stream, "GET / HTTP/1.1\r\nHost: {HANDLE}\r\n\r\n").unwrap();
    let plain = read_reply(&mut stream, false).text();
    assert!(plain.starts_with("This is an atproto personal data server."));
    for host in ["nobody.test", "127.0.0.1", HOST] {
        assert!(
            body(&open_at(&server, host, "/")).contains("<h1>pds.test</h1>"),
            "{host}"
        );
    }
    let link = format!(
        "<h2>Pages here</h2><ul><li dir=\"auto\"><a href=\"{ORIGIN}{PAGE}\">owner.test <code>@owner.test</code></a></li></ul>"
    );
    assert!(body(&open(&server, "/")).contains(&link));

    // Whoever has the server's own name for a handle does not take the front door with it.
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let doc = store.did_doc(&account).unwrap().unwrap();
    store
        .set_identity(DID, Some(HOST), &doc, now() * 1_000_000)
        .unwrap();
    assert!(body(&open(&server, "/")).contains("<h1>pds.test</h1><p dir=\"auto\">A personal"));
    assert_eq!(open(&server, "/@pds.test").status, 200);
}

/// Records come from any app and from tools, and some are older than the rules for them.
#[test]
fn what_is_unlike_most_posts_is_not_left_out_without_a_word() {
    let server = start("own-unlike");
    let (cid, _) = picture(&server, PNG, "image/png");
    // As the first apps named a file.
    let first = json!({"cid": cid, "mimeType": "image/png"});
    let profile = json!({
        "$type": "app.bsky.actor.profile",
        "avatar": first,
        "displayName": "\u{2800}\u{200b} ",
        "labels": {"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "bot"}]},
    });
    put(&server, "app.bsky.actor.profile", "self", &profile);
    let images = |images: serde_json::Value| json!({"embed": {"$type": "app.bsky.embed.images", "images": images}});
    let alt = "Opening\nhours\t\u{1f469}\u{200d}\u{1f33e}";
    let mut old = images(json!([{"alt": alt, "image": first}]));
    old["langs"] = json!(["de"]);
    post(&server, 1, "Alt.", old);
    let (_, heic) = picture(&server, b"from a phone", "image/heic");
    post(
        &server,
        2,
        "",
        images(json!([{"alt": "Taken\nraw", "image": heic}])),
    );
    let shared =
        json!({"uri": format!("at://{OTHER}/app.bsky.graph.starterpack/{}", key(1)), "cid": cid});
    let shares = json!({"embed": {"$type": "app.bsky.embed.record", "record": shared}});
    post(&server, 3, "Look at this.", shares);
    let new = json!({"embed": {"$type": "app.example.embed.song"}});
    post(&server, 4, "Listen.", new);
    let flag = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}";
    // Nobody would see what is written with such letters after a flag that is none.
    let hidden = "\u{1f3f4}\u{e0068}\u{e0065}\u{e006c}\u{e006c}\u{e006f}\u{e007f}";
    let words = format!("one\ttwo {flag}\u{e0067} {hidden} \u{28ff}\u{2800}\u{28ff} a\u{e0067}");
    let more = json!({"createdAt": "2026-02-30T10:00:00Z", "langs": ["en", "de"]});
    post(&server, 5, &words, more);
    post(&server, 6, "\u{200b}", json!({"langs": ["\"><b>"]}));
    let arabic = json!({"embed": {"$type": "app.bsky.embed.external", "external": {
        "uri": "https://example.com/", "title": "\u{645}.", "description": "\u{645}\n\u{645}",
    }}});
    post(&server, 7, "Card.", arabic);
    let ends = "1\u{2028}2\u{2029}3\u{b}4\r5\u{85}6\u{c}7\r\n8\n9";
    post(&server, 8, ends, json!({}));
    post(&server, 9, "\u{ffff}\u{fffe}\u{fe0f}\u{1d173}", json!({}));
    let persian = "https://fa.example/\u{645}\u{6cc}\u{200c}\u{62e}";
    let link = json!([{"index": {"byteStart": 0, "byteEnd": 3}, "features": [
        {"$type": "app.bsky.richtext.facet#link", "uri": persian}]}]);
    let card = json!({"$type": "app.bsky.embed.external", "external": {
        "uri": persian, "title": "", "description": ""}});
    post(&server, 10, "Fa.", json!({"facets": link, "embed": card}));
    switch(&server, DID, true);
    let text = body(&open(&server, PAGE));
    let there = |n: u64| {
        format!(
            "<a href=\"https://bsky.app/profile/{DID}/post/{}\">",
            key(n)
        )
    };
    for part in [
        // A name that nobody can see is none.
        "<h1 dir=\"auto\" lang=\"\">owner.test</h1>",
        &format!("<img src=\"{PAGE}/picture/{cid}\" alt=\"\">"),
        "<p dir=\"auto\" lang=\"de\">Alt.</p>",
        "lang=\"de\" alt=\"Opening hours \u{1f469}\u{200d}\u{1f33e}\" loading",
        &format!(
            "{}A picture, on Bluesky</a><br><span dir=\"auto\" lang=\"\">Taken<br>raw</span></p>",
            there(2)
        ),
        &format!("{}What this post shares, on Bluesky</a>", there(3)),
        &format!("{}What this post shares, on Bluesky</a>", there(4)),
        &format!("lang=\"\">one two {flag} \u{1f3f4} \u{28ff}\u{2800}\u{28ff} a</p>"),
        "dir=\"auto\" lang=\"\">\u{645}.</a><br><span dir=\"auto\" lang=\"\">\u{645}<br>\u{645}</span></p>",
        "lang=\"\">1<br>2<br>3<br>4<br>5<br>6<br>7<br>8<br>9</p>",
        "<a href=\"https://fa.example/\u{645}\u{6cc}%E2%80%8C\u{62e}\">Fa.</a></p>",
        "<a href=\"https://fa.example/\u{645}\u{6cc}%E2%80%8C\u{62e}\" dir=",
    ] {
        assert!(text.contains(part), "no {part} in {text}");
    }
    assert!(!text.contains("30\u{a0}Feb") && !text.contains("<div class=\"p\"></div>"));
    let feed = request(&server, "GET", &format!("{PAGE}/feed"), "", "").text();
    assert!(
        !feed.contains("02-30")
            && !feed.contains("<title></title>")
            && !feed.contains("<name></name>")
    );
    assert_eq!(
        feed.matches("<title>A post without words</title>").count(),
        3
    );
    let title = open(&server, &format!("{PAGE}/post/{}", key(5))).text();
    assert!(
        title.contains(&format!("<title>owner.test: one two {flag}")),
        "{title}"
    );
    let door = body(&open(&server, "/"));
    assert!(
        door.contains("\">owner.test <code>@owner.test</code></a>"),
        "{door}"
    );
}

/// What it cannot read, it cannot know to be meant for everybody.
#[test]
fn a_profile_that_is_too_large_to_read_is_not_taken_for_one_without_a_wish() {
    let server = start("own-large");
    post(&server, 1, "Hello.", json!({}));
    let labels = json!({"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "!no-unauthenticated"}]});
    let mut profile =
        json!({"$type": "app.bsky.actor.profile", "labels": labels, "other": "x".repeat(33_000)});
    put(&server, "app.bsky.actor.profile", "self", &profile);
    switch(&server, DID, true);
    for part in ["", "/feed"] {
        assert_eq!(
            open(&server, &format!("{PAGE}{part}")).status,
            404,
            "{part}"
        );
    }
    assert!(!body(&open(&server, "/")).contains("Pages here"));
    profile["labels"] = json!(null);
    profile["other"] = json!("x");
    change(&server, "app.bsky.actor.profile", "self", &profile);
    assert_eq!(open(&server, PAGE).status, 200);
}

/// Nobody else is answered while a page is read, so there is an end to what is read for one.
#[test]
fn a_page_ends_where_enough_was_read() {
    let server = start("own-read");
    post(&server, 1, "The oldest.", json!({}));
    let large = json!({"$type": "app.bsky.feed.post", "text": "x", "other": "x".repeat(600_000)});
    for n in 2..=5 {
        posts(&server, n..=n, &large);
    }
    switch(&server, DID, true);
    let mut path = PAGE.to_owned();
    for (n, which) in [(4, "The newest are"), (2, "The next ones are")] {
        let text = body(&open(&server, &path));
        let says = format!("<p>{which} answers to others, or posts that are not shown here.</p>");
        assert!(
            !text.contains("<article>") && text.contains(&says),
            "{text}"
        );
        path = format!("{PAGE}?before={}", key(n));
        assert!(
            text.contains(&format!("href=\"{path}\">Older posts")),
            "{text}"
        );
    }
    assert!(body(&open(&server, &path)).contains("The oldest."));
}

/// What the page does not show for its label is not to be had from it by another address, also
/// if the label came later than somebody's feed reader.
#[test]
fn a_picture_goes_when_its_post_is_hidden() {
    let server = start("own-picture-hidden");
    let labels = |label: &str| json!({"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": label}]});
    let (cid, blob) = picture(&server, PNG, "image/png");
    let embed = json!({"$type": "app.bsky.embed.images", "images": [{"alt": "x", "image": blob}]});
    let mut record = json!({"$type": "app.bsky.feed.post", "text": "Look.", "createdAt": "2026-03-09T10:11:12.000Z", "embed": embed});
    put(&server, "app.bsky.feed.post", &key(1), &record);
    switch(&server, DID, true);
    let status = || open(&server, &format!("{PAGE}/picture/{cid}")).status;
    assert_eq!(status(), 200);
    for label in ["porn", "!no-unauthenticated"] {
        record["labels"] = labels(label);
        change(&server, "app.bsky.feed.post", &key(1), &record);
        assert_eq!(status(), 404, "{label}");
    }
    // It is shown again with another post that has none, and as the picture of the account.
    post(&server, 2, "Again.", json!({"embed": embed}));
    assert_eq!(status(), 200);
    // Many have it since and are not shown, for that label or as answers.
    let to = json!({"uri": format!("at://{OTHER}/app.bsky.feed.post/{}", key(1)), "cid": cid});
    let mut answer = json!({"$type": "app.bsky.feed.post", "text": "This.", "embed": embed});
    answer["reply"] = json!({"root": to, "parent": to});
    posts(&server, 3..=40, &answer);
    posts(&server, 41..=80, &record);
    assert_eq!(status(), 200);
    assert!(body(&open(&server, PAGE)).contains(&format!("<img src=\"{PAGE}/picture/{cid}")));
    change(&server, "app.bsky.feed.post", &key(2), &record);
    assert_eq!(status(), 404);
    let mut profile = json!({"$type": "app.bsky.actor.profile", "avatar": blob});
    put(&server, "app.bsky.actor.profile", "self", &profile);
    assert_eq!(status(), 200);
    profile["labels"] = labels("porn");
    change(&server, "app.bsky.actor.profile", "self", &profile);
    assert_eq!(status(), 404);
}

/// A handle says whose words are at its address.
#[test]
fn at_the_address_of_a_handle_nobody_else_has_a_page() {
    let server = start("own-others");
    add_account(&server.store(), OTHER, "bo.test");
    post(&server, 1, "Hello.", json!({}));
    switch(&server, DID, true);
    let one = format!("{PAGE}/post/{}", key(1));
    for path in [PAGE, &one, &format!("/@{DID}")] {
        // Whether the other has a page or not.
        for on in [false, true] {
            switch(&server, OTHER, on);
            for host in ["bo.test", "bo.test.", "BO.test.:443"] {
                assert_eq!(open_at(&server, host, path).status, 404, "{host}{path}");
            }
        }
        for host in [HANDLE, HOST, "127.0.0.1", "nobody.test"] {
            assert_eq!(open_at(&server, host, path).status, 200, "{host}{path}");
        }
    }
    assert_eq!(open_at(&server, HANDLE, "/@bo.test").status, 404);
    let there = body(&open_at(&server, &format!("{HANDLE}."), "/"));
    assert!(there.contains("Hello."), "{there}");
    // Some programs write a DID in an address so.
    let encoded = DID.replace(':', "%3A");
    for path in [format!("/%40{encoded}"), format!("/@{encoded}/feed")] {
        assert_eq!(open(&server, &path).status, 200, "{path}");
    }
}

/// A store that cannot be read does not keep the front door shut, by whatever name it is asked.
#[test]
fn the_front_door_is_there_when_the_store_is_not() {
    let server = start("own-broken");
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    conn.execute_batch("ALTER TABLE secret RENAME TO elsewhere")
        .unwrap();
    for host in [HOST, HANDLE, "other.test"] {
        let door = open_at(&server, host, "/");
        assert_eq!(door.status, 200, "{host}");
        assert!(body(&door).contains("<h1>pds.test</h1>"), "{host}");
    }
}

/// Those that nobody is shown do not take the room of the others.
#[test]
fn the_front_door_names_fifty_pages_that_there_are() {
    let server = start("own-many");
    post(&server, 1, "Hello.", json!({}));
    switch(&server, DID, true);
    let named = || body(&open(&server, "/")).matches("<code>@").count();
    let others: Vec<String> = (10..=61)
        .map(|n| format!("did:plc:{}{n}", "a".repeat(22)))
        .collect();
    for (n, did) in others.iter().enumerate() {
        add_account(&server.store(), did, &format!("a{n}.test"));
        switch(&server, did, true);
        server.store().deactivate(did, now() * 1_000_000).unwrap();
    }
    assert_eq!(named(), 1);
    for did in &others {
        server.store().activate(did, now() * 1_000_000).unwrap();
    }
    assert_eq!(named(), 50);
}
