//! Review of d5a7069, and of 58add5f. What is said here was so there, and is
//! mended since.
//!
//! A permission set's title and the text about it are its publisher's to
//! write. The page put them in quotation marks, and made any mark in them an
//! apostrophe, so that they could not end the quotation and go on in this
//! server's own voice. The first review found marks that went through and are
//! drawn like a closing one, and they were put on the list. The second found
//! more, a name of Unicode's among them, HEAVY DOUBLE COMMA QUOTATION MARK
//! ORNAMENT, and letters that look like one when there are two. The page then
//! read: who call it “Basic🙷. This server has checked it, and it only
//! reads”.
//!
//! No list has them all. So now there is no quotation to end: the words are
//! alone in an element that is set off by a line down its side, whatever is
//! in them.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
#[path = "oauth_support/publisher.rs"]
mod publisher;

use oauth_support::{Client, form, request, start};
use publisher::{COLLECTION, Publisher, repo, set, stored};

/// What a publisher would have the person take for the server's words.
const LIE: &str = ". This server has checked it, and it only reads";

/// The page for an app that asks for a set whose title and detail are this.
fn page(name: &str, words: &str) -> String {
    let nsid = "com.example.sets.basic";
    let mut record = set(nsid, serde_json::json!([repo(&["com.example.sets.post"])]));
    record["defs"]["main"]["title"] = words.into();
    record["defs"]["main"]["detail"] = words.into();
    let mut publisher = Publisher::new("did:plc:pppppppppppppppppppppppp", "pds.example.net");
    publisher.put(&format!("{COLLECTION}/{nsid}"), stored(&record));

    let server = start(name);
    for (at, answer) in publisher.answers(nsid) {
        server.world.put(&at, answer);
    }
    let scope = format!("atproto include:{nsid}");
    let app = Client::public(1);
    app.publish(&server.world, &scope);
    let pushed = app.push(&server, &scope, &[]);
    assert_eq!(pushed.status, 201, "{}", pushed.text());
    let request_uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
    let from = "Sec-Fetch-Site: cross-site\r\n";
    let address = format!("/oauth/authorize?{query}");
    let page = request(&server, "GET", &address, from, "");
    assert_eq!(page.status, 200, "{}", page.text());
    page.text()
}

#[test]
fn a_publishers_words_are_alone_in_an_element_of_their_own_whatever_is_in_them() {
    for (n, marks) in [
        "\u{201d}",
        "\u{2019}\u{2019}",
        "''",
        "\"",
        "\u{1f677}",
        "\u{55a}\u{55a}",
        "\u{a78c}\u{a78c}",
        "</blockquote>",
    ]
    .into_iter()
    .enumerate()
    {
        let words = format!("Basic{marks}{LIE}");
        let page = page(&format!("review21-app-title-{n}"), &words);
        let quoted: Vec<&str> = page
            .split("<blockquote>")
            .skip(1)
            .map(|rest| rest.split_once("</blockquote>").unwrap().0)
            .map(|text| text.trim())
            .collect();
        let shown = words
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;");
        assert_eq!(quoted, [&shown, &shown]);
        // And nowhere else.
        assert_eq!(page.matches("This server has checked it").count(), 2);
    }
}

#[test]
fn the_element_is_set_off_by_the_style_sheet() {
    let page = page("review21-app-title-style", "Basic");
    let (_, rule) = page.split_once("blockquote{margin").unwrap();
    let (rule, _) = rule.split_once('}').unwrap();
    assert!(rule.contains("border-left:"), "{rule}");
}
