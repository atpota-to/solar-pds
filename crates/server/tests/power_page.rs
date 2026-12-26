//! The battery and the panel in a browser, over real connections: that whoever is named as
//! the owner of the box sees them, and that nobody else is told anything of them. What the
//! page says of which figures is tried where it is written.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{DID, HANDLE, Reply, Server, add_account, form, now, request, start};
use solarpds_store::readings::Reading;
use solarpds_store::{PowerState, Store};

/// What a browser sends with a form.
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://pds.test\r\nSec-Fetch-Site: same-origin\r\nAccept: text/html,*/*;q=0.8\r\n";
/// What it sends when it opens an address.
const OPENS: &str = "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n";
/// Another account.
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";
/// A half-hour zone, which is on no page by chance.
const ZONE: i32 = 5 * 3_600 + 1_800;

/// Every page that somebody can come to by its address.
const OPEN: [&str; 6] = [
    "/",
    "/nothing/there",
    "/account",
    "/account/apps",
    "/account/passwords",
    "/power",
];
/// Every place that takes a form.
const PLACES: [&str; 4] = ["/account", "/account/apps", "/account/passwords", "/power"];

fn open(server: &Server, path: &str) -> Reply {
    request(server, "GET", path, OPENS, "")
}

fn send(server: &Server, path: &str, fields: &[(&str, &str)]) -> Reply {
    request(server, "POST", path, FORM, &form(fields))
}

/// What is on a page, without its style sheet.
fn body(reply: &Reply) -> String {
    let text = reply.text();
    let at = text.find("</style></head>").unwrap_or(0);
    text[at..].to_owned()
}

/// The ticket that a page carries.
fn ticket(page: &str) -> String {
    let (_, after) = page.split_once("name=\"ticket\" value=\"").expect(page);
    after.split_once('"').unwrap().0.to_owned()
}

fn name_owner(store: &Store, did: Option<&str>) {
    let account = did.map(|did| store.account(did).unwrap().unwrap());
    store.set_owner(account.as_ref()).unwrap();
}

/// Keeps a reading every ten minutes of the last two days, with figures that are nowhere
/// else on a page.
fn readings(store: &Store) {
    for n in (0..288).rev() {
        let reading = Reading {
            battery: Some(73),
            sun: Some(191_000),
            draw: Some(37_000),
            capacity: Some(613_000),
            zone: Some(ZONE),
            measured_secs: Some(600),
        };
        let at = (now() - n * 600) * 1_000_000;
        store.keep_reading(&reading, at).unwrap();
    }
}

/// Whether anything on a page says something of the battery, of the sun, of the zone the
/// box is in, or of where its store is.
fn tells(server: &Server, page: &str) -> bool {
    let path = server.path.to_string_lossy().into_owned();
    [
        "73%",
        "191\u{a0}W",
        "191.0",
        "37\u{a0}W",
        "of 613",
        "UTC+",
        "Sun in",
        "Drawn",
        "<aside",
        "<svg",
        "class=\"m\"",
        &path,
    ]
    .iter()
    .any(|told| page.contains(told))
}

#[test]
fn the_owner_sees_the_battery_and_can_keep_the_page_in_a_tab() {
    let server = start("power-owner");
    let store = server.store();
    name_owner(&store, Some(DID));

    let refused = request(&server, "PUT", "/power", "", "");
    assert_eq!(refused.status, 405);
    assert_eq!(refused.header("allow"), Some("GET, HEAD, POST"));

    let who = [("handle", HANDLE), ("password", &*server.password)];
    // There is something to say before anything was ever read, with the line that gives a
    // first reading, whole.
    let page = send(&server, "/power", &who);
    assert_eq!(page.status, 200, "{}", page.text());
    let text = body(&page);
    let line = format!("<pre>solarpds power {} <span>", server.path.display());
    assert!(text.contains("Nobody has told this server"), "{text}");
    assert!(text.contains(&line), "{text}");
    assert!(
        !text.contains("<aside") && !text.contains("class=\"m\""),
        "{text}"
    );

    readings(&store);
    let page = send(&server, "/power", &who);
    assert_eq!(page.status, 200, "{}", page.text());
    assert!(!page.text().contains(&server.password));
    assert!(page.text().contains("<title>Power (pds.test)</title>"));
    let text = body(&page);
    for said in [
        "/ <b>power</b></code></p><h1>Power</h1><p>Battery 73%, read just now. 191\u{a0}W comes in from the sun and about 37\u{a0}W is drawn.",
        "<h2>The last 24 hours</h2><svg ",
        "<h2>Day by day</h2>",
        "<span>73%, just now</span><time>",
        "</strong> UTC+5:30</time>",
        "<code>447\u{a0}Wh of 613</code>",
        "<b aria-current=\"page\">Power</b><button form=\"f\" formaction=\"/box\">The box</button>",
        "<button class=\"b\" formtarget=\"_blank\" name=\"tab\" value=\"own\">Keep open in a tab of its own</button></p></form><p class=\"soft\">That tab can be read again for seven days. Then close this one",
    ] {
        assert!(text.contains(said), "no {said} in {text}");
    }
    assert!(tells(&server, &text));
    assert_eq!(text.matches("id=\"f\"").count(), 1);

    // The tab of its own is asked for with the ticket and not the password, and reads
    // itself again with the same.
    let ticket = ticket(&text);
    let own = [("handle", DID), ("ticket", &*ticket), ("tab", "own")];
    let text = body(&send(&server, "/power", &own));
    for said in [
        "<input type=\"hidden\" name=\"tab\" value=\"own\"><p><button class=\"b\">Read again</button></p></form><p class=\"soft\">This page does not change by itself.</p>",
        "Battery 73%",
        &*ticket,
    ] {
        assert!(text.contains(said), "no {said} in {text}");
    }
    assert!(!text.contains("Keep open"), "{text}");
    // Another page of theirs has today's figures at the side.
    let text = body(&send(&server, "/account", &own));
    assert!(text.contains("<aside><h2>Today</h2>"), "{text}");

    // It says it first when nothing can be written.
    store
        .set_power(PowerState::Asleep, None, now() * 1_000_000)
        .unwrap();
    let text = body(&send(&server, "/power", &own));
    assert!(
        text.contains("<main><p class=\"shut\"><strong>Asleep."),
        "{text}"
    );
}

#[test]
fn whoever_is_not_the_owner_is_told_nothing_of_the_box() {
    let server = start("power-others");
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    let other = store.account(OTHER).unwrap().unwrap();
    let password = store
        .set_account_password(&other, false, now() * 1_000_000)
        .unwrap();
    readings(&store);

    // Nobody is named, then somebody else.
    for owner in [None, Some(DID)] {
        name_owner(&store, owner);
        for path in OPEN {
            let page = body(&open(&server, path));
            assert!(!tells(&server, &page), "{path}: {page}");
        }
        for path in PLACES {
            for wrong in ["", "aaaaa-aaaaa-aaaaa-aaaaa"] {
                let who = [("handle", HANDLE), ("password", wrong)];
                let page = send(&server, path, &who);
                assert_eq!(page.status, 400, "{path}");
                assert!(!tells(&server, &body(&page)), "{path}: {}", body(&page));
            }
            let who = [("handle", "other.test"), ("password", &*password)];
            let page = send(&server, path, &who);
            let text = body(&page);
            assert_eq!(page.status, if path == "/power" { 403 } else { 200 });
            assert!(!tells(&server, &text), "{path}: {text}");
            assert!(!text.contains(HANDLE) && !text.contains(DID), "{text}");
            // They are not shown a way there either.
            assert!(!text.contains("formaction=\"/power\""), "{text}");
            assert!(text.contains("</strong> UTC</time>"), "{text}");
        }
    }
    let who = [("handle", "other.test"), ("password", &*password)];
    let page = send(&server, "/power", &who);
    let title = "<title>Problem: This page is for the owner (pds.test)</title>";
    assert!(page.text().contains(title));
    let text = body(&page);
    for said in [
        "/ <b>power</b></code></p><h1>This page is for the owner</h1>",
        "and that is not other.test.",
        "<pre>solarpds owner &lt;store&gt; other.test</pre><form id=\"f\" method=\"post\" action=\"/account\">",
        "<p><button class=\"b\">Back to your account</button></p></form>",
    ] {
        assert!(text.contains(said), "no {said} in {text}");
    }
    // From there they come back to their account without the password.
    let back = [("handle", OTHER), ("ticket", &*ticket(&text))];
    assert_eq!(send(&server, "/account", &back).status, 200);
}

/// Whoever was the owner until a moment ago may have the page open in a tab.
#[test]
fn an_owner_who_is_no_longer_one_sees_no_more_of_it() {
    let server = start("power-was-owner");
    let store = server.store();
    name_owner(&store, Some(DID));
    readings(&store);
    let who = [("handle", HANDLE), ("password", &*server.password)];
    let ticket = ticket(&body(&send(&server, "/power", &who)));
    let own = [("handle", DID), ("ticket", &*ticket), ("tab", "own")];
    assert_eq!(send(&server, "/power", &own).status, 200);
    name_owner(&store, None);
    for path in PLACES {
        let page = send(&server, path, &own);
        assert_eq!(page.status, if path == "/power" { 403 } else { 200 });
        assert!(!tells(&server, &body(&page)), "{path}: {}", body(&page));
    }
}
