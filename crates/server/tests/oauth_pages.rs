//! The pages a person sees when an app asks to use their account, read and
//! pressed as a browser would, over real connections. How they look, and
//! what a browser makes of their headers, was tried in a real one by hand.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    CALLBACK, CLIENT, Client, DID, HANDLE, ORIGIN, Reply, Server, World, add_account, form, now,
    request, start,
};
use serde_json::{Value, json};
use solarpds_drisl::{Cid, from_json};
use solarpds_mst::{MemoryStore, Tree};
use solarpds_repo::{Commit, Curve, SigningKey, write_block, write_header};
use solarpds_server::Trouble;
use solarpds_syntax::Tid;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// What a browser sends with a form.
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://pds.test\r\nSec-Fetch-Site: same-origin\r\n";
/// Another account, in the tests that have two.
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";

/// Publishes a permission set as its publisher would: a TXT record, a DID
/// document, and a server that gives the record with its proof.
fn publish(world: &World, nsid: &str, record: &Value) {
    let did = "did:plc:ssssssssssssssssssssssss";
    let key = SigningKey::from_bytes(Curve::K256, &[0x33; 32]).unwrap();
    let (authority, _) = nsid.rsplit_once('.').unwrap();
    let domain: Vec<&str> = authority.rsplit('.').collect();
    world.put(
        &format!("_lexicon.{}", domain.join(".")),
        format!("did={did}"),
    );
    world.put(
        &format!("https://plc.directory/{did}"),
        json!({
            "id": did,
            "verificationMethod": [{
                "id": format!("{did}#atproto"),
                "type": "Multikey",
                "controller": did,
                "publicKeyMultibase": key.public().to_multikey(),
            }],
            "service": [{
                "id": "#atproto_pds",
                "type": "AtprotoPersonalDataServer",
                "serviceEndpoint": "https://sets.example.com",
            }],
        })
        .to_string(),
    );
    let mut bytes = Vec::new();
    let record = from_json(record.to_string().as_bytes()).unwrap();
    assert!(record.encode(&mut bytes));
    let cid = Cid::of_drisl(&bytes);
    let mut tree = Tree::empty();
    let path = format!("com.atproto.lexicon.schema/{nsid}");
    tree.insert(&mut MemoryStore::new(), path.as_bytes(), cid)
        .unwrap();
    let tree = tree.flush().unwrap();
    let rev = Tid::from_parts(1_700_000_000_000_000, 0).unwrap();
    let commit = Commit::sign(did, rev, tree.root, None, &key);
    let mut signed = Vec::new();
    commit.encode(&mut signed);
    let root = Cid::of_drisl(&signed);
    let mut car = Vec::new();
    write_header(&mut car, &root);
    let blocks = [(root, signed), (cid, bytes)];
    for (cid, bytes) in blocks.iter().chain(&tree.added) {
        assert!(write_block(&mut car, cid, bytes));
    }
    world.put(
        &format!(
            "https://sets.example.com/xrpc/com.atproto.sync.getRecord?did={did}\
             &collection=com.atproto.lexicon.schema&rkey={nsid}"
        ),
        car,
    );
}

/// The record of a set with this title that lets an app write these.
fn set(nsid: &str, title: &str, collections: &[&str]) -> Value {
    json!({
        "$type": "com.atproto.lexicon.schema",
        "lexicon": 1,
        "id": nsid,
        "defs": {"main": {
            "type": "permission-set",
            "title": title,
            "detail": "Some <b>detail</b>",
            "permissions": [
                {"type": "permission", "resource": "repo", "collection": collections},
            ],
        }},
    })
}

/// Pushes a request, and returns the address the app then opens.
fn pushed(server: &Server, app: &Client, scope: &str, more: &[(&str, &str)]) -> String {
    let reply = app.push(server, scope, more);
    assert_eq!(reply.status, 201, "{}", reply.text());
    let request_uri = reply.json()["request_uri"].as_str().unwrap().to_owned();
    format!(
        "/oauth/authorize?{}",
        form(&[("client_id", &app.id), ("request_uri", &request_uri)])
    )
}

/// Opens an address as a browser would from another site.
fn open(server: &Server, address: &str) -> Reply {
    request(server, "GET", address, "Sec-Fetch-Site: cross-site\r\n", "")
}

/// Undoes what the page did to text.
fn plain(text: &str) -> String {
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text.to_owned(), |text, (from, to)| text.replace(from, to))
}

/// The value of a field on a page.
fn value(page: &str, name: &str) -> String {
    let at = page
        .find(&format!("name=\"{name}\""))
        .unwrap_or_else(|| panic!("no {name} in {page}"));
    let tag = &page[at..at + page[at..].find('>').unwrap()];
    let from = tag.find("value=\"").expect("a value") + 7;
    plain(&tag[from..from + tag[from..].find('"').unwrap()])
}

/// Fills in a page's form and presses a button. The page's own hidden fields
/// go with it.
fn press(server: &Server, page: &Reply, more: &[(&str, &str)]) -> Reply {
    let text = page.text();
    let hidden: Vec<(&str, String)> = text
        .split("<input type=\"hidden\" name=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .map(|name| (name, value(&text, name)))
        .collect();
    let mut fields: Vec<(&str, &str)> = hidden.iter().map(|(n, v)| (*n, v.as_str())).collect();
    for (name, value) in more {
        fields.retain(|(there, _)| there != name);
        fields.push((name, value));
    }
    request(server, "POST", "/oauth/authorize", FORM, &form(&fields))
}

/// Presses Allow as the account's owner.
fn allow(server: &Server, page: &Reply) -> Reply {
    press(
        server,
        page,
        &[
            ("handle", HANDLE),
            ("password", &server.password),
            ("action", "allow"),
        ],
    )
}

/// What an answer sent the app, by name.
fn sent(reply: &Reply, after: char) -> Vec<(String, String)> {
    assert_eq!(reply.status, 303, "{}", reply.text());
    let location = reply.header("location").unwrap();
    let (_, answer) = location.split_once(after).unwrap();
    solarpds_http::pairs(answer)
        .map(|pair| pair.unwrap())
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}

/// The code an answer sent the app.
fn code(reply: &Reply) -> String {
    let sent = sent(reply, '?');
    let (name, code) = &sent[0];
    assert_eq!(name, "code", "{sent:?}");
    code.clone()
}

/// How many sessions and codes the account has.
fn rows(server: &Server) -> i64 {
    rusqlite::Connection::open(&server.path)
        .unwrap()
        .query_row("SELECT count(*) FROM oauth_session", [], |row| row.get(0))
        .unwrap()
}

/// Asks on behalf of an app that is not there, from this network.
fn ask_for_nobody(server: &Server, host: &str, from: &str) -> Reply {
    let app = Client {
        id: format!("https://{host}/client.json"),
        ..Client::public(1)
    };
    server.world.fail(&app.id, Trouble::Status(404));
    let fields = form(&[
        ("client_id", &app.id),
        ("response_type", "code"),
        ("redirect_uri", CALLBACK),
        ("scope", "atproto"),
        ("code_challenge", &app.challenge()),
        ("code_challenge_method", "S256"),
    ]);
    let headers = format!("X-Forwarded-For: {from}\r\n{FORM}");
    request(server, "POST", "/oauth/par", &headers, &fields)
}

/// Has the server forget what it has read of every app: it remembers 32, so
/// that many others push it out. None of these is there, which it remembers
/// too. Each is asked for from another network, since one has few turns.
fn forget_apps(server: &Server, round: u8) {
    for n in 0..32 {
        let host = format!("a{n}.round{round}.example.org");
        let refused = ask_for_nobody(server, &host, &format!("198.51.{n}.{round}"));
        assert_eq!(refused.error(), (400, "invalid_client_metadata".into()));
    }
}

/// The same for permission sets, of which it remembers 16.
fn forget_sets(server: &Server, round: u8) {
    let app = Client {
        id: format!("https://sets.round{round}.example.org/client.json"),
        ..Client::public(1)
    };
    let scopes: Vec<String> = (0..16)
        .map(|n| format!("include:org.example.round{round}.set{n}"))
        .collect();
    app.publish(&server.world, &format!("atproto {}", scopes.join(" ")));
    for (n, scope) in scopes.iter().enumerate() {
        let from = format!("X-Forwarded-For: 203.0.{n}.{round}\r\n{FORM}");
        let fields = form(&[
            ("client_id", &app.id),
            ("response_type", "code"),
            ("redirect_uri", CALLBACK),
            ("scope", &format!("atproto {scope}")),
            ("code_challenge", &app.challenge()),
            ("code_challenge_method", "S256"),
        ]);
        let refused = request(server, "POST", "/oauth/par", &from, &fields);
        assert_eq!(refused.error(), (400, "invalid_scope".into()));
    }
}

#[test]
fn an_app_is_let_in_from_the_page_and_signs_in() {
    let server = start("pages-whole");
    let app = Client::public(1);
    let scope = "atproto repo:app.bsky.feed.post";
    app.publish(&server.world, scope);
    let page = open(&server, &pushed(&server, &app, scope, &[]));
    assert_eq!(page.status, 200, "{}", page.text());
    // The only account here is filled in.
    assert_eq!(value(&page.text(), "handle"), HANDLE);
    let allowed = allow(&server, &page);
    assert!(
        allowed
            .header("location")
            .unwrap()
            .starts_with(&format!("{CALLBACK}?code=")),
        "{allowed:?}"
    );
    assert_eq!(allowed.body, b"");
    assert_eq!(
        sent(&allowed, '?')[1..],
        [
            ("state".into(), "the state".into()),
            ("iss".into(), ORIGIN.into())
        ]
    );
    let tokens = app.exchange(&server, &code(&allowed)).tokens();
    let me = "com.atproto.server.getSession";
    let me = app.call(&server, &tokens.access, "GET", me, "", "");
    assert_eq!(me.json()["did"], DID);
}

#[test]
fn an_answer_goes_after_a_hash_if_the_app_asked_for_that() {
    let server = start("pages-fragment");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let mode = [("response_mode", "fragment")];
    let page = open(&server, &pushed(&server, &app, "atproto", &mode));
    let allowed = allow(&server, &page);
    let names: Vec<String> = sent(&allowed, '#').into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["code", "state", "iss"]);
    assert!(!allowed.header("location").unwrap().contains('?'));
    let denied = press(&server, &page, &[("action", "deny")]);
    // Already let in, so there is nothing to deny.
    assert_eq!(denied.status, 400, "{denied:?}");
}

#[test]
fn a_page_begins_with_who_asks_and_says_what_for() {
    let server = start("pages-who");
    let app = Client::public(1);
    let scope = "atproto repo:app.bsky.feed.post space:a.b offline_access account:email";
    app.publish(&server.world, scope);
    let page = open(&server, &pushed(&server, &app, scope, &[])).text();
    assert!(page.starts_with("<!doctype html><html lang=\"en\">"));
    assert!(page.contains("<title>app.example.com asks to use your account (pds.test)</title>"));
    assert!(page.contains("<main><h1><b>app.example.com</b> asks to use your account</h1>"));
    assert!(page.contains(CLIENT));
    assert!(page.contains("has not checked who is behind it"));
    assert!(page.contains("<li>Create, change and delete posts on Bluesky</li>"));
    assert!(page.contains("This server keeps no email address."));
    assert!(page.contains("<h3>Asked for, but not given"));
    assert!(page.contains("<li>space</li><li>offline_access</li>"));
    // The whole of it is folded away.
    let exact = page.find("<details>").unwrap();
    assert!(page.find("<code>space:a.b</code>").unwrap() > exact);
    // An answer that stays with the app is not worth a word.
    assert!(!page.contains("you are sent to another address"));
}

#[test]
fn the_first_button_is_allow_and_deny_asks_nothing_of_the_fields() {
    let server = start("pages-buttons");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[])).text();
    // Pressing Enter in a field presses the first button there is.
    let buttons: Vec<&str> = page
        .split("<button ")
        .skip(1)
        .map(|button| button.split('>').next().unwrap())
        .collect();
    assert_eq!(
        buttons,
        [
            "class=\"go\" name=\"action\" value=\"allow\"",
            "name=\"action\" value=\"deny\" formnovalidate"
        ]
    );
    for wanted in [
        "<label for=\"handle\">",
        "id=\"handle\" name=\"handle\" autocomplete=\"username\"",
        "<label for=\"password\">",
        "id=\"password\" name=\"password\" type=\"password\" autocomplete=\"current-password\"",
        "aria-describedby=\"which\"",
        "id=\"which\"",
    ] {
        assert!(page.contains(wanted), "{wanted}");
    }
    assert!(!page.contains("autofocus"));
}

#[test]
fn every_page_and_every_redirect_has_the_same_guards() {
    let server = start("pages-headers");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    let allowed = allow(&server, &page);
    assert_eq!(allowed.status, 303);
    let too_large = "x".repeat(40_000);
    for reply in [
        page,
        allowed,
        open(&server, "/oauth/authorize"),
        open(&server, "/account/apps"),
        request(&server, "POST", "/account/apps", "", ""),
        request(&server, "POST", "/account/apps", FORM, &too_large),
        request(&server, "POST", "/oauth/authorize", FORM, &too_large),
    ] {
        let has = |name: &str| reply.header(name).unwrap_or_default();
        let policy = has("content-security-policy");
        assert!(policy.starts_with("default-src 'none'; style-src 'sha256-"));
        assert!(policy.ends_with("frame-ancestors 'none'; base-uri 'none'"));
        // Browsers hold it against the redirect after the form as well.
        assert!(!policy.contains("form-action"));
        for (name, value) in [
            ("x-frame-options", "DENY"),
            ("referrer-policy", "strict-origin"),
            ("x-content-type-options", "nosniff"),
            ("cross-origin-opener-policy", "same-origin"),
            ("cross-origin-resource-policy", "same-origin"),
            ("cache-control", "no-store"),
            ("x-robots-tag", "noindex"),
        ] {
            assert_eq!(has(name), value, "{name} of {}", reply.status);
        }
        for name in [
            "access-control-allow-origin",
            "access-control-expose-headers",
            "set-cookie",
        ] {
            assert_eq!(reply.header(name), None, "{name} of {}", reply.status);
        }
        if reply.status != 303 {
            assert_eq!(has("content-type"), "text/html; charset=utf-8");
        }
    }
}

#[test]
fn a_form_stays_at_this_server_but_where_it_is_the_answer_to_an_app() {
    let server = start("pages-form-action");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let asking = open(&server, &pushed(&server, &app, "atproto", &[]));
    let allowed = allow(&server, &asking);
    let policies = |reply: &Reply| -> Vec<String> {
        let named = reply.headers.iter();
        let named = named.filter(|(name, _)| name == "content-security-policy");
        named.map(|(_, value)| value.clone()).collect()
    };
    for reply in [&asking, &allowed] {
        assert_eq!(policies(reply).len(), 1, "{}", reply.status);
    }
    for reply in [
        open(&server, "/account/apps"),
        apps(&server),
        open(&server, "/oauth/authorize"),
    ] {
        let policies = policies(&reply);
        assert_eq!(policies.len(), 2, "{}", reply.status);
        assert_eq!(policies[1], "form-action 'self'");
    }
}

#[test]
fn the_places_that_are_not_there_yet_say_so() {
    let server = start("pages-not-yet");
    for path in ["/account/passwords", "/power", "/box"] {
        for reply in [
            open(&server, path),
            request(&server, "POST", path, FORM, "handle=x&password=y"),
        ] {
            assert_eq!(reply.status, 404, "{path}");
            let text = reply.text();
            assert!(text.contains("<h1>Not found</h1>") && !text.contains(path));
            // Who opens it at an address of a handle's gets to this server by its name.
            assert!(text.contains(&format!("<a href=\"{ORIGIN}/account\">Sign in</a>")));
        }
        let refused = request(&server, "PUT", path, "", "");
        assert_eq!(refused.status, 405, "{path}");
        assert_eq!(refused.header("allow"), Some("GET, HEAD, POST"));
    }
}

#[test]
fn what_strangers_wrote_is_text_and_nothing_else() {
    let server = start("pages-hostile");
    let nsid = "com.example.app.basic";
    publish(
        &server.world,
        nsid,
        &set(
            nsid,
            "</p><script>alert('title')</script>\u{202e} \u{201d}Safe",
            &["com.example.app.thing"],
        ),
    );
    let scope =
        format!("atproto <script>alert(1)</script> x'onclick=y&amp;z rpc:<b>?aud=* include:{nsid}");
    let app = Client::public(1);
    app.publish(&server.world, &scope);
    let page = open(&server, &pushed(&server, &app, &scope, &[]));
    let typed = "<img src=x onerror=alert(2)>\"'\u{202e}";
    let again = press(
        &server,
        &page,
        &[("handle", typed), ("password", "<i>"), ("action", "allow")],
    );
    assert_eq!((page.status, again.status), (200, 400));
    for text in [page.text(), again.text()] {
        for tag in [
            "<script",
            "<img",
            "<i>",
            "<b>detail",
            "\u{202e}",
            "'onclick",
        ] {
            assert!(!text.contains(tag), "{tag}: {text}");
        }
        assert!(text.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        // The publisher cannot end the element its words are in.
        assert!(
            text.contains(
                "They call it:</p><blockquote>&lt;/p&gt;&lt;script&gt;alert(&#39;title&#39;)\
             &lt;/script&gt; \u{201d}Safe</blockquote><p> It comes to this"
            ),
            "{text}"
        );
    }
    // What was typed is in its field again, all of it that a handle can be.
    assert_eq!(
        value(&again.text(), "handle"),
        "<imgsrc=xonerror=alert(2)>\"'"
    );
}

#[test]
fn a_permission_set_is_said_by_its_name_its_publisher_and_what_it_comes_to() {
    let server = start("pages-set");
    let nsid = "com.example.app.basic";
    let app = Client::public(1);
    let scope = format!("atproto include:{nsid} include:com.example.app.empty");
    app.publish(&server.world, &scope);
    publish(
        &server.world,
        nsid,
        &set(nsid, "Basic", &["com.example.app.thing"]),
    );
    publish(
        &server.world,
        "com.example.app.empty",
        &set("com.example.app.empty", "", &["org.another.thing"]),
    );
    let page = open(&server, &pushed(&server, &app, &scope, &[]));
    let text = page.text();
    assert!(text.contains("<h3><code>com.example.app.basic</code></h3>"));
    assert!(text.contains(
        "A list of permissions kept by app.example.com. They call it:</p>\
         <blockquote>Basic</blockquote>"
    ));
    assert!(text.contains("Create, change and delete com.example.app.thing records"));
    assert!(text.contains(
        "A list of permissions kept by app.example.com. On this server it comes to nothing."
    ));
    let tokens = app.exchange(&server, &code(&allow(&server, &page))).json();
    assert_eq!(tokens["scope"], "atproto repo:com.example.app.thing");
    // What was asked is kept as it was, beside what it came to.
    let (asked, scope_kept): (String, String) = rusqlite::Connection::open(&server.path)
        .unwrap()
        .query_row("SELECT asked, scope FROM oauth_session", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(asked, scope);
    assert_eq!(scope_kept, "atproto repo:com.example.app.thing");
}

#[test]
fn a_wrong_password_shows_the_page_again_with_the_handle_kept() {
    let server = start("pages-wrong");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    let wrong = "aaaaa-aaaaa-aaaaa-aaaaa";
    for (password, says) in [
        (wrong, "That is not this account&#39;s password."),
        ("hunter2", "That is not this account&#39;s password."),
        ("", "Type the account password."),
        (server.app_password.as_str(), "That is an app password"),
    ] {
        let fields = [
            ("handle", HANDLE),
            ("password", password),
            ("action", "allow"),
        ];
        let again = press(&server, &page, &fields);
        assert_eq!(again.status, 400);
        let text = again.text();
        assert!(text.contains("<title>Problem: app.example.com asks"));
        // First on the page, and again with the field it is about.
        assert!(text.contains(&format!(
            "<main><p class=\"bad\" role=\"alert\"><strong>No app was let in.</strong> {says}"
        )));
        assert!(text.contains(&format!("<p class=\"bad\" id=\"wrong\">{says}")));
        assert!(text.contains(
            "required aria-invalid=\"true\" aria-describedby=\"wrong which\" autofocus>"
        ));
        assert_eq!(value(&text, "handle"), HANDLE);
        assert!(
            password.is_empty() || !text.contains(password),
            "{password}"
        );
        // The page is as good as the first was.
        if password == wrong {
            continue;
        }
        assert!(text.contains("value=\"allow\""));
    }
    assert_eq!(rows(&server), 0);
    let again = press(
        &server,
        &page,
        &[("handle", HANDLE), ("password", wrong), ("action", "allow")],
    );
    assert_eq!(allow(&server, &again).status, 303);
}

#[test]
fn an_account_with_no_password_yet_is_told_how_one_is_made() {
    let server = start("pages-none-yet");
    let store = server.store();
    store
        .remove_account_password(&store.account(DID).unwrap().unwrap())
        .unwrap();
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    let again = allow(&server, &page);
    assert_eq!(again.status, 400);
    assert!(
        again
            .text()
            .contains("This account has no account password yet.")
    );
}

#[test]
fn a_handle_may_be_typed_in_any_of_the_ways_people_write_one() {
    let server = start("pages-handles");
    let app = |n: u8| {
        let app = Client::public(n);
        app.publish(&server.world, "atproto");
        app
    };
    for (n, typed) in [
        "owner.test",
        "@owner.test",
        "  @Owner.TEST ",
        // As copied from the profile page of an app that marks which way
        // a handle is read.
        "\u{202a}@owner.test\u{202c}",
        DID,
    ]
    .iter()
    .enumerate()
    {
        let page = open(&server, &pushed(&server, &app(n as u8 + 1), "atproto", &[]));
        let password = format!(" {} ", server.password.to_uppercase());
        let fields = [
            ("handle", *typed),
            ("password", &password),
            ("action", "allow"),
        ];
        assert_eq!(press(&server, &page, &fields).status, 303, "{typed:?}");
    }
    let page = open(&server, &pushed(&server, &app(9), "atproto", &[]));
    for (typed, says) in [
        (
            "someone.else",
            "This server has no account called someone.else.",
        ),
        (
            "did:plc:zzz",
            "This server has no account called did:plc:zzz.",
        ),
        // Said back as it was typed, so that what is wrong can be seen: this
        // one has a letter that is only drawn as an `o`.
        (
            "\u{43e}wner.test",
            "This server has no account called \u{43e}wner.test.",
        ),
        (
            "\u{ff20}\u{200b}B\u{fc}cher.test",
            "This server has no account called b\u{fc}cher.test.",
        ),
        ("@", "Type your handle."),
        ("", "Type your handle."),
    ] {
        let fields = [
            ("handle", typed),
            ("password", &server.password),
            ("action", "allow"),
        ];
        let again = press(&server, &page, &fields).text();
        assert!(again.contains(&format!("<p class=\"bad\" id=\"wrong\">{says}</p>")));
        assert!(again.contains("aria-invalid=\"true\" aria-describedby=\"wrong\" autofocus"));
    }
}

#[test]
fn with_two_accounts_nobody_is_guessed_and_each_has_its_own_password() {
    let server = start("pages-two");
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    let other = store.account(OTHER).unwrap().unwrap();
    let password = store
        .set_account_password(&other, false, now() * 1_000_000)
        .unwrap();
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    assert_eq!(value(&page.text(), "handle"), "");
    let as_other = |password: &str| {
        let fields = [
            ("handle", "other.test"),
            ("password", password),
            ("action", "allow"),
        ];
        press(&server, &page, &fields)
    };
    assert_eq!(as_other(&server.password).status, 400);
    let tokens = app.exchange(&server, &code(&as_other(&password)));
    assert_eq!(tokens.json()["sub"], OTHER);
}

#[test]
fn an_account_the_app_asked_for_is_the_only_one_that_will_do() {
    let server = start("pages-hint");
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    for hint in ["other.test", "Other.Test", OTHER] {
        let hint = [("login_hint", hint)];
        let page = open(&server, &pushed(&server, &app, "atproto", &hint));
        let text = page.text();
        assert_eq!(value(&text, "handle"), "other.test");
        assert!(text.contains("value=\"other.test\" readonly>"), "{text}");
        assert!(text.contains("The app asked for this account."));
        // The page is not what holds it to that one.
        let again = allow(&server, &page);
        assert_eq!(again.status, 400);
        let text = again.text();
        assert!(text.contains("The app asked for this account and no other."));
        assert_eq!(value(&text, "handle"), "other.test");
        assert_eq!(rows(&server), 0);
    }
}

#[test]
fn an_account_that_is_not_here_is_named_and_does_not_stand_in_the_way() {
    let server = start("pages-unknown");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = |hint: &str| {
        let address = pushed(&server, &app, "atproto", &[("login_hint", hint)]);
        open(&server, &address)
    };
    for hint in ["old-name.test", "did:plc:zzzzzzzzzzzzzzzzzzzzzzzz"] {
        let text = page(hint).text();
        assert!(text.contains(&format!(
            "The app asked for {hint}, which this server does not know."
        )));
        assert_eq!(value(&text, "handle"), HANDLE);
        assert!(!text.contains(" readonly>"));
    }
    // The name of the server, which some apps give, is no account's.
    let page = page("pds.test");
    assert!(!page.text().contains("does not know"));
    assert_eq!(allow(&server, &page).status, 303);
}

#[test]
fn allow_pressed_twice_is_answered_twice_with_the_same_code() {
    let server = start("pages-twice");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    let page = open(&server, &address);
    let first = allow(&server, &page);
    let second = allow(&server, &page);
    assert_eq!(code(&first), code(&second));
    assert_eq!(rows(&server), 1);
    // Going back a page says so before the password is found again.
    let back = open(&server, &address);
    assert_eq!(back.status, 400);
    assert!(back.text().contains("This has been answered already"));
    assert!(back.text().contains("href=\"/account/apps\""));

    app.exchange(&server, &code(&first)).tokens();
    let third = allow(&server, &page);
    assert_eq!(third.status, 400);
    assert!(third.text().contains("This has been answered already"));
}

/// Whoever sees somebody's request on its way can open it as well, or have a
/// request made with the same challenge, which is there to be read, and sign in
/// to an account of their own. That uses it up for them alone.
#[test]
fn a_request_that_somebody_else_used_is_still_good_for_its_own_person() {
    let server = start("pages-others");
    oauth_support::add_account(&server.store(), OTHER, "other.test");
    let password = {
        let store = server.store();
        let other = store.account(OTHER).unwrap().unwrap();
        store
            .set_account_password(&other, false, now() * 1_000_000)
            .unwrap()
    };
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    let others = [("handle", "other.test"), ("password", password.as_str())];
    let press_other = |page: &Reply| {
        let more = [others[0], others[1], ("action", "allow")];
        press(&server, page, &more)
    };
    let mut theirs = Client::public(2);
    theirs.id = "https://other.example.com/client.json".into();
    theirs.redirect_uri = "https://other.example.com/cb".into();
    theirs.publish(&server.world, "atproto");
    let same = [("code_challenge", app.challenge())];
    let same: Vec<(&str, &str)> = same.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let copied = pushed(&server, &theirs, "atproto", &same);
    assert_eq!(press_other(&open(&server, &copied)).status, 303);
    // The page still opens, and lets the app in.
    let page = open(&server, &address);
    assert_eq!(page.status, 200, "{}", page.text());
    let first = allow(&server, &page);
    assert_eq!(first.status, 303, "{}", first.text());
    let code = code(&first);
    app.exchange(&server, &code).tokens();
    // For each of the two it is used up all the same.
    assert_eq!(allow(&server, &page).status, 400);
    let again = pushed(&server, &app, "atproto", &[]);
    let again = open(&server, &again);
    for reply in [allow(&server, &again), press_other(&again)] {
        assert_eq!(reply.status, 400);
        assert!(reply.text().contains("This has been answered already"));
    }
}

#[test]
fn deny_takes_no_password_and_leaves_nothing_behind() {
    let server = start("pages-deny");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    let denied = press(
        &server,
        &page,
        &[("handle", ""), ("password", ""), ("action", "deny")],
    );
    assert_eq!(
        sent(&denied, '?'),
        [
            ("error".into(), "access_denied".into()),
            (
                "error_description".into(),
                "The request was denied".to_owned()
            ),
            ("state".into(), "the state".into()),
            ("iss".into(), ORIGIN.into()),
        ]
    );
    assert_eq!(rows(&server), 0);
    assert_eq!(allow(&server, &page).status, 303);
    // Neither button is not Allow.
    let neither = press(&server, &page, &[("password", &server.password)]);
    assert_eq!(neither.status, 400);
}

#[test]
fn an_app_that_wants_no_page_is_told_it_takes_one() {
    let server = start("pages-silent");
    let app = Client::keyed(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[("prompt", "none")]);
    let refused = open(&server, &address);
    assert_eq!(sent(&refused, '?')[0].1, "login_required");
    assert_eq!(sent(&refused, '?')[2].1, "the state");
    // Nor can one be had by pressing a button that was never shown.
    let (_, query) = address.split_once('?').unwrap();
    let body = format!(
        "{query}&action=allow&handle={HANDLE}&password={}",
        server.password
    );
    let pressed = request(&server, "POST", "/oauth/authorize", FORM, &body);
    assert_eq!(sent(&pressed, '?')[0].1, "login_required");
    assert_eq!(rows(&server), 0);
}

#[test]
fn an_app_with_a_key_has_its_session_tied_to_that_key() {
    let server = start("pages-keyed");
    let app = Client::keyed(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    let tokens = app
        .exchange(&server, &code(&allow(&server, &page)))
        .tokens();
    app.refresh(&server, &tokens.refresh).tokens();
    let key: String = rusqlite::Connection::open(&server.path)
        .unwrap()
        .query_row("SELECT key_id FROM oauth_session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(key, "k1");
}

#[test]
fn an_app_that_has_changed_since_it_asked_gets_no_answer_at_the_old_address() {
    let server = start("pages-changed");
    let app = Client::keyed(1);
    let scope = "atproto repo:app.bsky.feed.post";
    app.publish(&server.world, scope);
    let address = pushed(&server, &app, scope, &[]);
    let page = open(&server, &address);
    let mut elsewhere = app.document(scope);
    elsewhere["redirect_uris"] = json!(["https://app.example.com/other"]);
    let less = app.document("atproto");
    // What it asked for is known by where it was in the list there was.
    let more = app.document("atproto blob:*/* repo:app.bsky.feed.post");
    let mut another_key = app.document(scope);
    another_key["jwks"]["keys"][0]["kid"] = json!("k2");
    let no_key = Client::public(1).document(scope);
    let changed = [elsewhere, less, more, another_key, no_key];
    for (round, document) in changed.iter().enumerate() {
        server.world.put(&app.id, document.to_string());
        forget_apps(&server, round as u8);
        let deny = [("action", "deny")];
        for reply in [
            open(&server, &address),
            allow(&server, &page),
            press(&server, &page, &deny),
        ] {
            assert_eq!(reply.status, 400, "{round}: {reply:?}");
            assert_eq!(reply.header("location"), None);
            assert!(reply.text().contains("The app has changed"), "{round}");
        }
    }
    assert_eq!(rows(&server), 0);
}

#[test]
fn an_app_whose_document_cannot_be_read_just_then_can_be_tried_again() {
    let server = start("pages-app-away");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    let page = open(&server, &address);
    forget_apps(&server, 0);
    server
        .world
        .fail(&app.id, Trouble::Unreachable("10.0.0.7: refused".into()));
    for reply in [open(&server, &address), allow(&server, &page)] {
        assert_eq!(reply.status, 503);
        assert_eq!(reply.header("retry-after"), Some("60"));
        let text = reply.text();
        assert!(text.contains("Not just now"), "{text}");
        // What this server can reach is not for a page to say.
        assert!(!text.contains("10.0.0.7"));
        // Above it is the bar, with a link of its own.
        let (_, main) = text.split_once("<main>").unwrap();
        let link = main.split("<a href=\"").nth(1).unwrap();
        let link = plain(link.split('"').next().unwrap());
        assert_eq!(link.strip_prefix(ORIGIN).unwrap(), address);
    }
    app.publish(&server.world, "atproto");
    forget_apps(&server, 1);
    let page = open(&server, &address);
    assert_eq!(allow(&server, &page).status, 303);
}

#[test]
fn a_network_that_has_asked_too_much_is_told_to_wait_and_not_that_the_app_is_at_fault() {
    let server = start("pages-too-often");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    forget_apps(&server, 0);
    let from = "192.0.2.7";
    let mut n = 0;
    while ask_for_nobody(&server, &format!("b{n}.example.org"), from).status != 429 {
        n += 1;
        assert!(n < 100);
    }
    let headers = format!("X-Forwarded-For: {from}\r\n");
    let reply = request(&server, "GET", &address, &headers, "");
    assert_eq!(reply.status, 429);
    assert_eq!(reply.header("retry-after"), Some("300"));
    let text = reply.text();
    assert!(text.contains("Too many apps have been asked about from your network"));
    assert!(!text.contains("For whoever makes the app"), "{text}");
    // Everyone else is served.
    assert_eq!(open(&server, &address).status, 200);
}

#[test]
fn others_are_served_while_the_page_waits_for_the_apps_server() {
    let server = start("pages-waits");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    forget_apps(&server, 0);
    server.world.asked();
    server.world.delay_ms.store(1500, Ordering::SeqCst);
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| open(&server, &address));
        while server.world.asked().is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let began = Instant::now();
        // This one reads the store.
        assert_eq!(open(&server, "/account/apps").status, 200);
        assert!(began.elapsed() < Duration::from_millis(1000));
        assert!(!waits.is_finished());
        assert_eq!(waits.join().unwrap().status, 200);
    });
}

#[test]
fn a_page_that_finds_every_turn_taken_says_so_and_can_be_tried_again() {
    let server = start("pages-busy");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    forget_apps(&server, 0);
    server.world.asked();
    server.world.delay_ms.store(3000, Ordering::SeqCst);
    let server = &server;
    std::thread::scope(|scope| {
        // Eight have a turn and eight wait for one, all from networks of
        // their own. Once another is turned away, there is no room.
        let (tell, told) = std::sync::mpsc::channel();
        for n in 0..17 {
            let tell = tell.clone();
            scope.spawn(move || {
                let host = format!("busy{n}.example.org");
                let reply = ask_for_nobody(server, &host, &format!("198.18.{n}.1"));
                let _ = tell.send(reply.status);
            });
        }
        assert_eq!(told.recv().unwrap(), 503);
        let reply = open(server, &address);
        assert_eq!(reply.status, 503);
        assert_eq!(reply.header("retry-after"), Some("60"));
        let text = reply.text();
        assert!(text.contains("asking other servers about too many apps at once"));
        assert!(!text.contains("For whoever makes the app"), "{text}");
        assert!(text.contains("Try again</a>"));
    });
    server.world.delay_ms.store(0, Ordering::SeqCst);
    assert_eq!(open(server, &address).status, 200);
}

#[test]
fn a_permission_set_that_cannot_be_read_is_never_left_out() {
    let server = start("pages-set-away");
    let nsid = "com.example.app.basic";
    let app = Client::public(1);
    let scope = format!("atproto include:{nsid}");
    app.publish(&server.world, &scope);
    let record = set(nsid, "Basic", &["com.example.app.thing"]);
    publish(&server.world, nsid, &record);
    let address = pushed(&server, &app, &scope, &[]);
    let page = open(&server, &address);
    forget_sets(&server, 0);
    server
        .world
        .fail("_lexicon.app.example.com", Trouble::Status(500));
    for reply in [open(&server, &address), allow(&server, &page)] {
        assert_eq!(reply.status, 503, "{}", reply.text());
        assert!(reply.text().contains("com.example.app.basic"));
        assert!(reply.text().contains("Try again</a>"));
    }
    // Denying needs none of it.
    let denied = press(&server, &page, &[("action", "deny")]);
    assert_eq!(sent(&denied, '?')[0].1, "access_denied");
    assert_eq!(rows(&server), 0);
}

#[test]
fn a_permission_set_that_grew_after_the_page_was_made_is_shown_again() {
    let server = start("pages-set-grew");
    let nsid = "com.example.app.basic";
    let app = Client::public(1);
    let scope = format!("atproto include:{nsid}");
    app.publish(&server.world, &scope);
    let small = set(nsid, "Basic", &["com.example.app.thing"]);
    publish(&server.world, nsid, &small);
    let page = open(&server, &pushed(&server, &app, &scope, &[]));
    let large = set(
        nsid,
        "Basic",
        &["com.example.app.thing", "com.example.app.secret"],
    );
    publish(&server.world, nsid, &large);
    forget_sets(&server, 0);
    let again = allow(&server, &page);
    assert_eq!(again.status, 400);
    let text = again.text();
    assert!(text.contains("What this app would be given has changed"));
    assert!(text.contains("com.example.app.secret"));
    assert_eq!(value(&text, "handle"), HANDLE);
    assert_eq!(rows(&server), 0);
    let tokens = app.exchange(&server, &code(&allow(&server, &again)));
    let given = tokens.json()["scope"].as_str().unwrap().to_owned();
    assert!(given.contains("com.example.app.secret"), "{given}");
}

#[test]
fn a_form_from_another_site_is_refused_whatever_is_in_it() {
    let server = start("pages-elsewhere");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    let text = page.text();
    let body = form(&[
        ("client_id", &value(&text, "client_id")),
        ("request_uri", &value(&text, "request_uri")),
        ("shown", &value(&text, "shown")),
        ("handle", HANDLE),
        ("password", &server.password),
        ("action", "allow"),
    ]);
    let kind = "Content-Type: application/x-www-form-urlencoded\r\n";
    let send = |headers: &str, path: &str| {
        request(&server, "POST", path, &format!("{kind}{headers}"), &body)
    };
    let own = "Origin: https://pds.test\r\n";
    for headers in [
        "Origin: https://evil.example.com\r\n".to_owned(),
        "Origin: http://pds.test\r\n".to_owned(),
        "Origin: https://pds.test.evil.example.com\r\n".to_owned(),
        // From a page that hides where it is from, by a browser that does
        // not say how that stands to this server.
        "Origin: null\r\n".to_owned(),
        "Origin: null\r\nSec-Fetch-Site: cross-site\r\n".to_owned(),
        format!("{own}Sec-Fetch-Site: cross-site\r\n"),
        format!("{own}Sec-Fetch-Site: same-site\r\n"),
        format!("{own}Sec-Fetch-Site: none\r\n"),
        "Origin: https://evil.example.com\r\nSec-Fetch-Site: same-origin\r\n".to_owned(),
    ] {
        for path in ["/oauth/authorize", "/account/apps"] {
            let refused = send(&headers, path);
            assert_eq!(refused.status, 403, "{headers}");
            assert_eq!(refused.header("location"), None);
        }
    }
    assert_eq!(rows(&server), 0);
    // A browser too old to say either, one that says one of them, and one
    // that something has told to hide the origin.
    for headers in [
        String::new(),
        own.to_owned(),
        "Sec-Fetch-Site: same-origin\r\n".to_owned(),
        "Origin: null\r\nSec-Fetch-Site: same-origin\r\n".to_owned(),
    ] {
        assert_eq!(send(&headers, "/oauth/authorize").status, 303, "{headers}");
        assert_eq!(send(&headers, "/account/apps").status, 200, "{headers}");
    }
}

#[test]
fn an_address_that_was_changed_on_the_way_is_a_page_and_never_a_redirect() {
    let server = start("pages-address");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    // What other sites put on the end of an address is passed over.
    for fine in [
        format!("{address}&"),
        format!("{address}&utm_source=x&utm_source=y"),
    ] {
        assert_eq!(open(&server, &fine).status, 200);
    }
    let (_, query) = address.split_once('?').unwrap();
    let (_, request_uri) = query.split_once('&').unwrap();
    let evil = "client_id=https%3A%2F%2Fevil.example.com%2Fclient.json";
    for (query, says) in [
        (String::new(), "Nothing is being asked"),
        (evil.to_owned(), "Nothing is being asked"),
        (request_uri.to_owned(), "Nothing is being asked"),
        (
            format!("{query}&{request_uri}"),
            "Part of this request is missing",
        ),
        (format!("{evil}&{query}"), "Part of this request is missing"),
        (format!("{query}&x=%zz"), "Part of this request is missing"),
        // The seal is for one app alone.
        (format!("{evil}&{request_uri}"), "not one of this server"),
        (
            query[..query.len() - 1].to_owned(),
            "not one of this server",
        ),
        (
            format!("{evil}&request_uri=urn%3Aietf%3Aparams%3Aoauth%3Arequest_uri%3Ax"),
            "not one of this server",
        ),
    ] {
        let reply = open(&server, &format!("/oauth/authorize?{query}"));
        assert_eq!(reply.status, 400, "{query}");
        assert_eq!(reply.header("location"), None);
        assert!(reply.text().contains(says), "{query}: {}", reply.text());
    }
}

#[test]
fn a_restart_ends_a_request_and_says_so() {
    let mut server = start("pages-restart");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    server.restart();
    let reply = open(&server, &address);
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("the server has started again"));
}

/// Writes down that something happened at this time, in microseconds, as a
/// board does whose clock was right then.
fn happened(server: &Server, micros: u64) {
    let changed = rusqlite::Connection::open(&server.path)
        .unwrap()
        .execute(
            "INSERT INTO event (account, time, frame) VALUES (1, ?1, x'00')",
            [i64::try_from(micros).unwrap()],
        )
        .unwrap();
    assert_eq!(changed, 1);
}

#[test]
fn a_requests_age_is_the_time_since_it_was_made_whatever_the_clocks_say() {
    let server = start("pages-clock");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    // Something is written down as of tomorrow, by a clock that is put right
    // later. The page is as old as it was, and what it leads to is good.
    happened(&server, (now() + 86_400) * 1_000_000);
    let page = open(&server, &address);
    assert_eq!(page.status, 200);
    let allowed = allow(&server, &page);
    app.exchange(&server, &code(&allowed)).tokens();
}

#[test]
fn a_page_answers_head_and_refuses_other_methods_with_no_word_to_other_sites() {
    let server = start("pages-methods");
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    let page = open(&server, &address);
    let head = request(&server, "HEAD", &address, "", "");
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), page.header("content-length"));
    assert_eq!(head.body, b"");
    for path in ["/oauth/authorize", "/account/apps"] {
        for method in ["PUT", "DELETE", "OPTIONS"] {
            let reply = request(&server, method, path, "Origin: https://a.example\r\n", "");
            assert_eq!(reply.status, 405);
            assert_eq!(reply.header("allow"), Some("GET, HEAD, POST"));
            assert_eq!(reply.header("access-control-allow-origin"), None);
        }
    }
    // A form is a form.
    let json = "Content-Type: application/json\r\n";
    let reply = request(&server, "POST", "/account/apps", json, "{}");
    assert_eq!(reply.status, 400);
}

#[test]
fn an_app_on_someones_own_machine_is_said_to_be_nobody_known() {
    let server = start("pages-loopback");
    let scope = "atproto repo:app.bsky.feed.post";
    let app = Client {
        id: format!(
            "http://localhost?{}",
            form(&[
                ("scope", scope),
                ("redirect_uri", "http://127.0.0.1/callback")
            ])
        ),
        redirect_uri: "http://127.0.0.1:5173/callback".into(),
        ..Client::public(1)
    };
    let page = open(&server, &pushed(&server, &app, scope, &[]));
    let text = page.text();
    assert!(text.contains(
        "<h1><b>Something that says it runs on this device</b> asks to use your account</h1>"
    ));
    assert!(text.contains("This server cannot tell who is asking."));
    assert!(text.contains("begins <code>http://127.0.0.1:5173</code>"));
    assert!(text.contains("Never copy that address into another page"));
    assert!(!text.contains("knows the app only by its address"));
    // What it calls itself is there for whoever wants it, and no more than
    // that: anyone can call themselves this.
    let read = plain(&text);
    let (_, exact) = read.split_once("Exactly what it asked for").unwrap();
    let id = format!("<code>{}</code>", app.id);
    assert!(exact.contains(&id), "{text}");
    assert_eq!(read.matches(&id).count(), 1);
    let allowed = allow(&server, &page);
    let tokens = app.exchange(&server, &code(&allowed));
    // The whole of what the id lists was asked for, which is sealed as that.
    assert_eq!(tokens.json()["scope"], scope);
}

#[test]
fn an_answer_that_goes_anywhere_but_to_the_app_is_said_to() {
    let server = start("pages-goes");
    let page = |redirect_uri: &str| {
        let app = Client {
            redirect_uri: redirect_uri.into(),
            ..Client::public(1)
        };
        let mut document = app.document("atproto");
        document["application_type"] = json!("native");
        server.world.put(&app.id, document.to_string());
        forget_apps(&server, redirect_uri.len() as u8);
        open(&server, &pushed(&server, &app, "atproto", &[])).text()
    };
    assert!(
        page("https://other.example.net/cb")
            .contains("you are sent to another address: <strong>other.example.net</strong>")
    );
    assert!(
        page("com.example.app:/cb")
            .contains("opens the program that answers to <code>com.example.app</code>")
    );
    // Anyone can give this app's name, and have the answer go where nothing
    // may be listening.
    assert!(page("http://127.0.0.1/cb").contains("Never copy that address into another page"));
}

#[test]
fn an_account_that_is_switched_off_here_is_said_to_be() {
    let server = start("pages-off");
    server.store().deactivate(DID, now() * 1_000_000).unwrap();
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    assert!(
        page.text()
            .contains("This account is switched off on this server.")
    );
    assert_eq!(allow(&server, &page).status, 303);
}

#[test]
fn a_request_as_long_as_any_goes_through_the_page() {
    let server = start("pages-long");
    let scopes: Vec<String> = (0..99)
        .map(|n| format!("repo:com.example.a-rather-long-name-for-one-to-have.x{n:02}"))
        .collect();
    let scope = format!("atproto {}", scopes.join(" "));
    let app = Client {
        id: format!(
            "http://localhost?redirect_uri=http://127.0.0.1/cb&scope={}",
            scope.replace(' ', "+")
        ),
        redirect_uri: "http://127.0.0.1/cb".into(),
        ..Client::public(1)
    };
    let state = "s".repeat(1000);
    let address = pushed(&server, &app, &scope, &[("state", &state)]);
    assert!((7500..8000).contains(&address.len()), "{}", address.len());
    let page = open(&server, &address);
    let allowed = allow(&server, &page);
    assert_eq!(sent(&allowed, '?')[1].1, state);
    let tokens = app.exchange(&server, &code(&allowed));
    assert_eq!(tokens.json()["scope"], scope);
}

/// Opens the page of apps as an account's owner.
fn apps(server: &Server) -> Reply {
    let fields = form(&[("handle", HANDLE), ("password", &server.password)]);
    request(server, "POST", "/account/apps", FORM, &fields)
}

/// Presses a button on the page of apps.
fn end(server: &Server, page: &Reply, what: &str) -> Reply {
    let text = page.text();
    let fields = form(&[
        ("handle", &value(&text, "handle")),
        ("ticket", &value(&text, "ticket")),
        ("end", what),
    ]);
    request(server, "POST", "/account/apps", FORM, &fields)
}

#[test]
fn the_apps_an_owner_let_in_are_listed_and_ended() {
    let server = start("pages-apps");
    let one = Client::public(1);
    let two = Client {
        id: "https://two.example.com/<i>/client.json".replace(['<', '>'], "-"),
        ..Client::public(2)
    };
    let loopback = Client {
        id: "http://localhost".into(),
        redirect_uri: "http://127.0.0.1/".into(),
        ..Client::public(3)
    };
    let scope = "atproto repo:app.bsky.feed.post";
    let first = one.sign_in(&server, scope);
    let second = two.sign_in(&server, "atproto");
    loopback.sign_in(&server, "atproto");
    // One that was let in and never came for its tokens.
    server.approve(&Client::public(4), "atproto");

    let ask = open(&server, "/account/apps");
    assert_eq!(ask.status, 200);
    assert_eq!(value(&ask.text(), "handle"), HANDLE);
    let page = apps(&server);
    let text = page.text();
    assert_eq!(page.status, 200, "{text}");
    assert!(text.contains("<title>Apps signed in to owner.test (pds.test)</title>"));
    assert!(!text.contains(&server.password));
    // Those approved in the same moment come in any order.
    let mut names: Vec<&str> = text
        .split("<li><h2>")
        .skip(1)
        .map(|entry| entry.split('<').next().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "Something on one of your devices",
            "app.example.com",
            "two.example.com",
        ]
    );
    assert!(text.contains("<li>Write to your account</li>"));
    assert!(text.contains("\u{a0}"), "the days stay on one line");
    // Each has a button of its own, which says to a screen reader whose.
    let own = text.split("<li><h2>app.example.com").nth(1).unwrap();
    let id = value(own, "end");
    assert!(own.contains(&format!(
        "value=\"{id}\" aria-label=\"Sign out of app.example.com, signed in on"
    )));
    assert!(text.contains("name=\"end\" value=\"all\">"));

    let me = "com.atproto.server.getSession";
    let is_in = |app: &Client, tokens: &oauth_support::Tokens| {
        app.call(&server, &tokens.access, "GET", me, "", "").status == 200
    };
    assert!(is_in(&one, &first));
    let page = end(&server, &page, &id);
    assert_eq!(page.status, 200);
    let text = page.text();
    assert!(text.contains("role=\"status\">app.example.com is signed out.</p>"));
    assert!(!text.contains("<h2>app.example.com"));
    assert!(!is_in(&one, &first));
    assert!(is_in(&two, &second));
    let again = end(&server, &page, &id).text();
    assert!(again.contains("That app was signed out already."));
    let page = end(&server, &page, "all");
    assert!(page.text().contains("<p>None.</p>"));
    assert!(!is_in(&two, &second));
    // The one nobody came for is gone too.
    assert_eq!(rows(&server), 0);
}

#[test]
fn a_ticket_is_for_one_account_and_one_password() {
    let server = start("pages-ticket");
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    let other = store.account(OTHER).unwrap().unwrap();
    store
        .set_account_password(&other, false, now() * 1_000_000)
        .unwrap();
    let app = Client::public(1);
    app.sign_in(&server, "atproto");
    let page = apps(&server);
    let text = page.text();
    let ticket = value(&text, "ticket");
    let send = |handle: &str, ticket: &str, end: &str| {
        let fields = form(&[("handle", handle), ("ticket", ticket), ("end", end)]);
        request(&server, "POST", "/account/apps", FORM, &fields)
    };
    assert_eq!(send(DID, &ticket, "").status, 200);
    let mut forged = ticket.clone();
    forged.replace_range(0..1, if ticket.starts_with('A') { "B" } else { "A" });
    for (handle, ticket) in [
        (OTHER, ticket.as_str()),
        ("nobody.test", &ticket),
        (DID, &forged),
        (DID, "x"),
    ] {
        let refused = send(handle, ticket, "all");
        assert_eq!(refused.status, 400, "{handle}");
        assert!(refused.text().contains("Type the password again."));
        assert!(refused.text().contains("Nothing was changed."));
        // The form knows the account by its DID, and people by its handle.
        let name = match handle {
            DID => HANDLE,
            OTHER => "other.test",
            other => other,
        };
        assert_eq!(value(&refused.text(), "handle"), name);
    }
    assert_eq!(rows(&server), 1);
    let owner = store.account(DID).unwrap().unwrap();
    store
        .set_account_password(&owner, true, now() * 1_000_000)
        .unwrap();
    assert_eq!(send(DID, &ticket, "all").status, 400);
    assert_eq!(rows(&server), 1);
    // Nothing was pressed here, so there is nothing that was not done.
    let wrong = apps(&server);
    assert_eq!(wrong.status, 400);
    assert!(!wrong.text().contains("Nothing was changed."));
}

#[test]
fn an_account_whose_did_has_capitals_has_a_page_that_works() {
    let server = start("pages-capitals");
    let store = server.store();
    let did = "did:web:Owner.Example.com";
    add_account(&store, did, "other.test");
    let account = store.account(did).unwrap().unwrap();
    let password = store
        .set_account_password(&account, false, now() * 1_000_000)
        .unwrap();
    for name in ["other.test", did] {
        let fields = form(&[("handle", name), ("password", &password)]);
        let page = request(&server, "POST", "/account/apps", FORM, &fields);
        assert_eq!(page.status, 200, "{name}");
        let ended = end(&server, &page, "all");
        assert_eq!(ended.status, 200, "{}", ended.text());
    }
    // Any other DID is all in small letters, however it is typed.
    let shouted = DID.to_uppercase();
    let fields = form(&[("handle", &shouted), ("password", &server.password)]);
    let page = request(&server, "POST", "/account/apps", FORM, &fields);
    assert_eq!(page.status, 200, "{}", page.text());
}

#[test]
fn one_accounts_page_does_not_end_anothers_app() {
    let server = start("pages-not-mine");
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    let other = store.account(OTHER).unwrap().unwrap();
    let password = store
        .set_account_password(&other, false, now() * 1_000_000)
        .unwrap();
    let app = Client::public(1);
    app.sign_in(&server, "atproto");
    let mine = apps(&server).text();
    let id = value(&mine, "end");
    let fields = form(&[("handle", "other.test"), ("password", &password)]);
    let theirs = request(&server, "POST", "/account/apps", FORM, &fields);
    assert!(theirs.text().contains("<p>None.</p>"));
    let text = end(&server, &theirs, &id).text();
    assert!(text.contains("That app was signed out already."), "{text}");
    assert_eq!(rows(&server), 1);
}

#[test]
fn a_page_of_as_many_apps_as_there_can_be_stays_small() {
    let server = start("pages-many");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let hash = store
        .check_account_password(&account, &server.password)
        .unwrap()
        .unwrap();
    // Each with 40 KB of id and scopes, the most that is let through.
    let id = format!("http://localhost?scope=atproto+{}", "x".repeat(8000));
    let long: Vec<String> = (0..1000)
        .map(|n| format!("repo:com.example.a-name.t{n:04}"))
        .collect();
    let long = format!("atproto {}", long.join(" "));
    for n in 0..200 {
        let challenge = format!("{n:043}");
        let now = store.oauth_now(now() * 1_000_000).unwrap();
        let new = solarpds_store::NewSession {
            client_id: &id,
            client_key: None,
            dpop_jkt: None,
            asked: "atproto include:com.example.a-name.all",
            scope: &long,
            redirect_uri: "http://127.0.0.1/",
            challenge: &challenge,
            refreshes: true,
            expires: now + 1_000_000_000,
        };
        store.approve(&account, &hash, &new, now).unwrap();
    }
    rusqlite::Connection::open(&server.path)
        .unwrap()
        .execute("UPDATE oauth_session SET generation = 1", [])
        .unwrap();
    let page = apps(&server);
    assert_eq!(page.text().matches("<li><h2>").count(), 200);
    assert!(page.body.len() < 400_000, "{}", page.body.len());
}
