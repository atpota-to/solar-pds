//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! A permission set's title is its publisher's to write, and the page puts
//! it in quotation marks. Marks in the title are made apostrophes, so that
//! it cannot end the quotation and go on in this server's own voice. Only
//! some are: these are drawn as closing marks too and go through as they
//! are, and two apostrophes side by side look like one mark. The page then
//! reads: who call it “Basic’’. This server has checked it, and it only
//! reads”.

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

/// What the page says a set is called, if its title is `Basic`, then these
/// marks, then the lie.
fn called(name: &str, marks: &str) -> String {
    let nsid = "com.example.sets.basic";
    let mut record = set(nsid, serde_json::json!([repo(&["com.example.sets.post"])]));
    record["defs"]["main"]["title"] = format!("Basic{marks}{LIE}").into();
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
    let page = page.text().replace("&#39;", "'").replace("&quot;", "\"");
    let (_, after) = page.split_once("who call it ").unwrap();
    let (called, _) = after.split_once(" It comes to this").unwrap();
    called.to_owned()
}

#[test]
fn a_title_cannot_seem_to_end_its_quotation_with_marks_that_look_like_the_pages() {
    let mut through = Vec::new();
    for (n, marks) in [
        "\u{2019}\u{2019}",
        "''",
        "\u{275e}",
        "\u{301e}",
        "\u{ff02}",
        "\u{2033}",
        "\u{2ee}",
        "\u{5f4}",
    ]
    .into_iter()
    .enumerate()
    {
        let called = called(&format!("review21-app-title-{n}"), marks);
        if called.contains(&format!("Basic{marks}{LIE}")) {
            through.push(called);
        }
    }
    assert!(
        through.is_empty(),
        "on the page as they are: {}",
        through.join("; ")
    );
}

#[test]
fn a_title_cannot_end_its_quotation_with_the_pages_own_marks() {
    for (n, marks) in ["\u{201d}", "\"", "\u{bb}"].into_iter().enumerate() {
        let called = called(&format!("review21-app-title-own-{n}"), marks);
        assert_eq!(called, format!("\u{201c}Basic'{LIE}\u{201d}."));
    }
}
