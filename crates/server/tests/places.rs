//! The places somebody goes to in a browser: the front door, their account, the apps
//! signed in to it and its app passwords. They are read and pressed as a browser would,
//! over real connections. How they look was tried in a real one by hand.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    Client, DID, HANDLE, HOST, ORIGIN, Reply, Server, add_account, claims, connect, form, now,
    read_reply, request, start,
};
use serde_json::json;
use solarpds_drisl::{from_json, sha256};
use solarpds_repo::token::base64url;
use solarpds_store::{AppPassword, PowerState, Seen, Store};
use std::io::Write;

/// What a browser sends with a form.
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://pds.test\r\nSec-Fetch-Site: same-origin\r\nAccept: text/html,*/*;q=0.8\r\n";
/// What it sends when it opens an address.
const OPENS: &str = "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n";
/// Another account, in the tests that have two.
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";
/// The places of an account.
const PLACES: [&str; 4] = [
    "/account",
    "/account/apps",
    "/account/passwords",
    "/account/settings",
];
/// Where the app passwords are.
const PASSWORDS: &str = "/account/passwords";

fn open(server: &Server, path: &str) -> Reply {
    request(server, "GET", path, OPENS, "")
}

fn send(server: &Server, path: &str, fields: &[(&str, &str)]) -> Reply {
    request(server, "POST", path, FORM, &form(fields))
}

/// Signs the account's owner in, on the way to a place.
fn enter(server: &Server, path: &str) -> Reply {
    let who = [("handle", HANDLE), ("password", &*server.password)];
    send(server, path, &who)
}

/// What is on a page, without its style sheet.
fn body(reply: &Reply) -> String {
    let text = reply.text();
    text.split_once("</style></head>").expect("a page").1.into()
}

/// The value of the first field or button with this name.
fn value(text: &str, name: &str) -> String {
    let at = text
        .find(&format!("name=\"{name}\""))
        .unwrap_or_else(|| panic!("no {name} in {text}"));
    let tag = &text[at..at + text[at..].find('>').unwrap()];
    let from = tag.find("value=\"").expect("a value") + 7;
    tag[from..from + tag[from..].find('"').unwrap()].to_owned()
}

/// Makes a second account, and gives its password.
fn another(store: &Store) -> String {
    add_account(store, OTHER, "other.test");
    let other = store.account(OTHER).unwrap().unwrap();
    store
        .set_account_password(&other, false, now() * 1_000_000)
        .unwrap()
}

/// The account's app passwords, as the store has them.
fn kept(server: &Server) -> Vec<AppPassword> {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store.app_passwords(&account).unwrap()
}

/// Opens a session as an app does that asks for a password itself.
fn session(server: &Server, password: &str) -> Reply {
    let who = json!({"identifier": HANDLE, "password": password}).to_string();
    let json = "Content-Type: application/json\r\n";
    let path = "/xrpc/com.atproto.server.createSession";
    request(server, "POST", path, json, &who)
}

/// Makes an app password from the page, and gives the answer.
fn make(server: &Server, name: &str, password: &str) -> Reply {
    let fields = [("new", name), ("handle", HANDLE), ("password", password)];
    send(server, PASSWORDS, &fields)
}

#[test]
fn each_place_asks_first_and_opens_with_the_password_and_then_with_the_ticket() {
    let server = start("places-enter");
    for (path, title, is_there) in [
        (
            "/account",
            "Account of owner.test",
            "<li><b>DID</b><code>did:plc:oooo",
        ),
        (
            "/account/apps",
            "Apps signed in to owner.test",
            "<h2>With an app password</h2>",
        ),
        (
            PASSWORDS,
            "App passwords of owner.test",
            "<li><b>phone</b><span>Made on ",
        ),
        (
            "/account/settings",
            "Settings of owner.test",
            "<summary>A new account password</summary>",
        ),
    ] {
        let asks = open(&server, path);
        assert_eq!(asks.status, 200, "{path}");
        assert!(asks.text().contains("<title>Sign in (pds.test)</title>"));
        let text = body(&asks);
        assert!(text.contains(&format!("<form method=\"post\" action=\"{path}\">")));
        // The only account here is filled in, and nothing more is said of it.
        assert_eq!(value(&text, "handle"), HANDLE);
        for said in [is_there, "name=\"ticket\"", DID, "phone", "Nothing was"] {
            assert!(!text.contains(said), "{said}");
        }

        let page = enter(&server, path);
        assert_eq!(page.status, 200, "{}", page.text());
        assert!(!page.text().contains(&server.password));
        assert!(page.text().contains(&format!("<title>{title} (")));
        let text = body(&page);
        assert!(text.contains(is_there), "{text}");
        // One place is the one that this is, and the others are buttons of its form.
        assert_eq!(text.matches("aria-current=\"page\"").count(), 1);
        for other in PLACES {
            let button = format!("<button form=\"f\" formaction=\"{other}\">");
            assert_eq!(text.contains(&button), other != path, "{path} {other}");
        }
        assert_eq!(text.matches("id=\"f\"").count(), 1);

        // Whatever is pressed there brings the ticket.
        let (did, ticket) = (value(&text, "handle"), value(&text, "ticket"));
        assert_eq!(did, DID);
        for next in PLACES {
            let page = send(&server, next, &[("handle", &did), ("ticket", &ticket)]);
            assert_eq!(page.status, 200, "{next}");
            assert_eq!(value(&body(&page), "ticket"), ticket);
        }
    }
}

#[test]
fn a_ticket_is_no_good_to_another_account_nor_after_a_new_password() {
    let server = start("places-ticket");
    let store = server.store();
    let theirs = another(&store);
    let ticket = value(&body(&enter(&server, "/account")), "ticket");
    for path in PLACES {
        for (handle, ticket) in [(OTHER, &*ticket), (DID, "x")] {
            let refused = send(&server, path, &[("handle", handle), ("ticket", ticket)]);
            assert_eq!(refused.status, 400, "{path}");
            let text = body(&refused);
            assert!(text.contains("Type the password again."), "{text}");
            // Nothing was pressed, so it says nothing of that.
            assert!(!text.contains("Nothing was changed.") && !text.contains("name=\"ticket\""));
        }
    }
    for (path, pressed) in [("/account/apps", "end"), (PASSWORDS, "revoke")] {
        let fields = [("handle", OTHER), ("ticket", &ticket), (pressed, "all")];
        let text = body(&send(&server, path, &fields));
        assert!(text.contains("<strong>Nothing was changed.</strong> Type the password"));
    }
    // Of somebody else's account there is nothing to be had with one's own.
    let page = send(
        &server,
        PASSWORDS,
        &[("handle", "other.test"), ("password", &theirs)],
    );
    let text = body(&page);
    assert!(text.contains("<p>None.</p>") && !text.contains("phone"));
    let made = kept(&server)[0].created.to_string();
    let theirs = value(&text, "ticket");
    let fields = [("handle", OTHER), ("ticket", &theirs), ("revoke", &made)];
    let text = body(&send(&server, PASSWORDS, &fields));
    assert!(text.contains("That app password was revoked already."));
    assert_eq!(kept(&server).len(), 1);

    let owner = store.account(DID).unwrap().unwrap();
    store
        .set_account_password(&owner, true, now() * 1_000_000)
        .unwrap();
    for path in PLACES {
        let refused = send(&server, path, &[("handle", DID), ("ticket", &ticket)]);
        assert_eq!(refused.status, 400, "{path}");
    }
}

#[test]
fn a_form_from_another_site_does_nothing_at_any_place() {
    let server = start("places-elsewhere");
    let made = kept(&server)[0].created.to_string();
    let fields = form(&[
        ("handle", HANDLE),
        ("password", &server.password),
        ("revoke", &made),
    ]);
    let making = form(&[
        ("new", "mine"),
        ("handle", HANDLE),
        ("password", &server.password),
    ]);
    for path in PLACES {
        for fields in [&fields, &making] {
            let kind = "Content-Type: application/x-www-form-urlencoded\r\n";
            for from in [
                "Origin: https://evil.example\r\n",
                "Origin: https://owner.test\r\nSec-Fetch-Site: cross-site\r\n",
                "Origin: null\r\n",
            ] {
                let refused = request(&server, "POST", path, &format!("{kind}{from}"), fields);
                assert_eq!(refused.status, 403, "{path} {from}");
            }
        }
    }
    let names: Vec<String> = kept(&server).into_iter().map(|one| one.name).collect();
    assert_eq!(names, ["phone"]);
}

#[test]
fn neither_an_app_password_nor_an_apps_token_opens_a_place() {
    let server = start("places-not-these");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, "atproto transition:generic");
    let session = session(&server, &server.app_password).json();
    let access = session["accessJwt"].as_str().unwrap();
    for path in PLACES {
        let page = send(
            &server,
            path,
            &[("handle", HANDLE), ("password", &server.app_password)],
        );
        assert_eq!(page.status, 400, "{path}");
        assert!(body(&page).contains("That is an app password"));
        for token in [
            format!("Authorization: Bearer {access}\r\n"),
            format!("Authorization: DPoP {}\r\n", tokens.access),
        ] {
            for fields in [
                form(&[("handle", HANDLE)]),
                form(&[("handle", HANDLE), ("ticket", access)]),
            ] {
                let page = request(&server, "POST", path, &format!("{FORM}{token}"), &fields);
                assert_eq!(page.status, 400, "{path}");
                assert!(!body(&page).contains("name=\"ticket\""));
            }
        }
    }
    let making = make(&server, "another", &server.app_password);
    assert_eq!(making.status, 400);
    assert_eq!(kept(&server).len(), 1);
}

#[test]
fn an_account_is_shown_with_its_records_and_the_way_to_its_settings() {
    let server = start("places-account");
    let store = server.store();
    let text = body(&enter(&server, "/account"));
    assert!(text.contains("<li><b>Handle</b><span>owner.test</span></li>"));
    assert!(text.contains("<li><b>Status</b><span>Active</span></li>"));
    // Nobody is named as the owner, so nobody is told where the store is; and whoever is
    // alone here is told how the owner is named.
    let path = server.path.to_str().unwrap();
    assert!(!text.contains(path), "{text}");
    let settings = "<button class=\"b\" formaction=\"/account/settings\">Settings</button>";
    assert!(text.contains(settings), "{text}");
    assert!(text.contains("<pre>solarpds owner &lt;store&gt; owner.test</pre><p class=\"soft\">"));
    assert!(text.contains("/var/lib/solarpds/store.db"), "{text}");

    let (_, link) = text.split_once("<a href=\"/xrpc/").unwrap();
    let (link, rest) = link.split_once('"').unwrap();
    assert!(rest.starts_with(" download=\"owner.test.car\">"), "{rest}");
    let records = open(&server, &format!("/xrpc/{link}"));
    assert_eq!(records.status, 200);
    assert_eq!(
        records.header("content-type"),
        Some("application/vnd.ipld.car")
    );

    let account = store.account(DID).unwrap().unwrap();
    store.set_owner(Some(&account)).unwrap();
    let text = body(&enter(&server, "/account"));
    assert!(!text.contains("solarpds owner"), "{text}");
    assert!(text.contains("formaction=\"/power\""));

    // With two accounts nobody can tell whose box it is.
    store.set_owner(None).unwrap();
    another(&store);
    let text = body(&enter(&server, "/account"));
    assert!(!text.contains("solarpds owner"), "{text}");

    // It is active while it is copied to another server, and yet nothing can be written.
    store.set_owner(Some(&account)).unwrap();
    let run = [7; 16];
    store
        .hold_writes(DID, &run, false, now() * 1_000_000)
        .unwrap();
    let text = body(&enter(&server, "/account"));
    let copied = "<span>Active, but this account is being copied to another server, and nothing";
    assert!(text.contains(copied), "{text}");
    let text = body(&enter(&server, "/box"));
    let copied = "<br>Active, but this account is being copied to another server, and nothing";
    assert!(text.contains(copied), "{text}");
    store.set_owner(None).unwrap();
    store.let_writes(DID, &run).unwrap();

    store.deactivate(DID, now() * 1_000_000).unwrap();
    let text = body(&enter(&server, "/account"));
    assert!(text.contains("<span>Switched off. Relays have been told"));
    assert!(!text.contains("getRepo"), "{text}");
    let text = body(&enter(&server, "/account/settings"));
    assert!(text.contains("<summary>Switch the account on</summary>"));
}

/// Whoever has moved looks here once more, and hears where their account is.
#[test]
fn an_account_that_lives_elsewhere_is_not_said_to_be_switched_off() {
    let mut server = start("places-moved-away");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store.set_owner(Some(&account)).unwrap();
    store.deactivate(DID, now() * 1_000_000).unwrap();
    // It has left, and whoever found that out noted it.
    let document = from_json(json!({"id": DID}).to_string().as_bytes()).unwrap();
    let there = Some("https://new.example.net");
    let seen = Seen::of_document(&document, there, None).unwrap();
    let time = now() * 1_000_000;
    let before = store.before(DID).unwrap();
    store.left(&before, &seen, time).unwrap();
    // The password has gone with it, and whoever runs the server may make another.
    let text = body(&enter(&server, "/account"));
    assert!(
        text.contains("This account is not active on this server, and has no password here."),
        "{text}"
    );
    server.password = store.set_account_password(&account, false, time).unwrap();

    let text = body(&enter(&server, "/account"));
    assert!(
        text.contains("<span>Lives at new.example.net now. "),
        "{text}"
    );
    for wrong in ["Hosted on", "Switched off", "solarpds activate"] {
        assert!(!text.contains(wrong), "{wrong} in {text}");
    }
    let text = body(&enter(&server, "/account/settings"));
    assert!(!text.contains("Switch the account"), "{text}");
    let text = body(&enter(&server, "/box"));
    assert!(
        text.contains("<br>Lives at new.example.net now. "),
        "{text}"
    );
}

#[test]
fn what_only_shows_something_waits_for_no_other_program_that_writes() {
    let server = start("places-only-looks");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store.set_owner(Some(&account)).unwrap();
    let other = rusqlite::Connection::open(&server.path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    for path in ["/account", "/power", "/box"] {
        let page = enter(&server, path);
        assert_eq!(page.status, 200, "{path}: {}", page.text());
    }
    other.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn an_account_with_a_strange_did_and_no_handle_has_its_records_all_the_same() {
    let server = start("places-strange");
    let did = "did:web:Owner.example.com%3A8443";
    let store = server.store();
    let key = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::K256, &[9; 32]).unwrap();
    store.create_account(did, &key, now() * 1_000_000).unwrap();
    let account = store.account(did).unwrap().unwrap();
    let password = store
        .set_account_password(&account, false, now() * 1_000_000)
        .unwrap();
    let page = send(
        &server,
        "/account",
        &[("handle", did), ("password", &password)],
    );
    let text = body(&page);
    assert!(
        text.contains("<b>Handle</b><span>None yet</span>"),
        "{text}"
    );
    let (_, link) = text.split_once("<a href=\"/xrpc/").unwrap();
    let link = format!("/xrpc/{}", link.split('"').next().unwrap());
    assert_eq!(open(&server, &link).status, 200, "{link}");
}

#[test]
fn an_app_password_reads_private_messages_only_if_that_was_ticked() {
    let server = start("places-messages");
    let password = &*server.password;
    let fields = [("new", "chat"), ("messages", "yes"), ("handle", HANDLE)];
    let send = |password| {
        send(
            &server,
            PASSWORDS,
            &[&fields[..], &[("password", password)]].concat(),
        )
    };
    // It is still ticked on the page that asks for the password again.
    let page = send("aaaaa-aaaaa-aaaaa-aaaaa");
    assert_eq!(page.status, 400);
    let ticked = "name=\"messages\" value=\"yes\" checked>";
    assert!(body(&page).contains(ticked), "{}", body(&page));
    let page = send(password);
    let text = body(&page);
    assert_eq!(page.status, 200, "{text}");
    assert!(text.contains("can read your private messages and send some in your name"));
    let (_, made) = text.split_once("<b class=\"n\">").unwrap();
    let opened = session(&server, made.split('<').next().unwrap());
    let access = opened.json()["accessJwt"].as_str().unwrap().to_owned();
    assert_eq!(claims(&access)["scope"], "com.atproto.appPassPrivileged");
    let page = send(password);
    let text = body(&page);
    assert_eq!(page.status, 400);
    assert!(text.contains("It can read private messages."), "{text}");
    assert!(text.contains(ticked), "{text}");
}

#[test]
fn an_app_password_is_made_shown_once_used_and_revoked() {
    let server = start("places-password");
    let page = make(&server, "  my watch ", &server.password);
    assert_eq!(page.status, 200, "{}", page.text());
    let text = body(&page);
    assert!(text.contains("<h1>my watch</h1>"), "{text}");
    let (_, password) = text.split_once("<b class=\"n\">").unwrap();
    let password = password.split('<').next().unwrap();

    // It signs in as any other does, and not to private messages, which nobody asked for.
    assert!(text.contains("cannot read private messages"), "{text}");
    let opened = session(&server, password);
    assert_eq!(opened.status, 200);
    let access = opened.json()["accessJwt"].as_str().unwrap().to_owned();
    assert_eq!(claims(&access)["scope"], "com.atproto.appPass");
    assert!(!kept(&server).iter().any(|one| one.privileged));

    // The same form again, as when the page is read again, makes no other and does not
    // show it a second time.
    let again = make(&server, "my watch", &server.password);
    assert_eq!(again.status, 400);
    let text = body(&again);
    let says = "There is one called my watch already. Give this one another name.";
    // The same is answered to a button that was pressed twice, and then the first answer,
    // which had the password, was never seen.
    assert!(text.contains(&format!(
        "<strong>No second one was made.</strong> {says} <a href=\"#new\">Go to the name</a></p>\
         <p>If you have just made it and did not see its password, revoke it and make it again.</p>"
    )));
    assert!(text.contains(&format!("<p class=\"bad\" id=\"wrong\">{says}</p>")));
    assert!(!text.contains(password));
    assert_eq!(value(&text, "new"), "my watch");
    // The password was good, so the list is there, the newest first.
    let names: Vec<&str> = text
        .split("<li><b>")
        .skip(1)
        .map(|one| one.split('<').next().unwrap())
        .collect();
    assert_eq!(names, ["my watch", "phone"]);
    assert!(text.contains("Signed in once, last renewed on "));
    assert!(text.contains("Not signed in."));

    let (did, ticket) = (value(&text, "handle"), value(&text, "ticket"));
    let apps = send(
        &server,
        "/account/apps",
        &[("handle", &did), ("ticket", &ticket)],
    );
    let apps = body(&apps);
    assert!(apps.contains("<li><b>my watch</b><span>Signed in once, "));
    assert!(!apps.contains("<b>phone</b>"), "{apps}");

    let me = |access: &str| {
        let path = "/xrpc/com.atproto.server.getSession";
        let token = format!("Authorization: Bearer {access}\r\n");
        request(&server, "GET", path, &token, "").status
    };
    assert_eq!(me(&access), 200);
    let made = value(&text, "revoke");
    let fields = [("handle", &*did), ("ticket", &ticket), ("revoke", &made)];
    let text = body(&send(&server, PASSWORDS, &fields));
    assert!(
        text.contains("role=\"status\">my watch is revoked, and what it had open is ended.</p>")
    );
    assert_ne!(me(&access), 200);
    assert_ne!(session(&server, password).status, 200);
    assert_eq!(kept(&server).len(), 1);
    let text = body(&send(&server, PASSWORDS, &fields));
    assert!(text.contains("That app password was revoked already."));
    let fields = [("handle", &*did), ("ticket", &ticket), ("revoke", "phone")];
    assert_eq!(send(&server, PASSWORDS, &fields).status, 400);
}

#[test]
fn a_wrong_password_makes_none_and_shows_nothing_of_the_account() {
    let server = start("places-wrong");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store.set_owner(Some(&account)).unwrap();
    let reading = solarpds_store::readings::Reading {
        battery: Some(65),
        // Three digits in a row are in no time of the day, and there is one on the page.
        draw: Some(191_000),
        zone: Some(5_400),
        ..Default::default()
    };
    store.keep_reading(&reading, now() * 1_000_000).unwrap();
    let page = make(&server, "watch", "aaaaa-bbbbb-ccccc-ddddd");
    assert_eq!(page.status, 400);
    let text = body(&page);
    for said in [
        "ticket",
        "phone",
        DID,
        "Signed in as",
        "/power",
        "191",
        "UTC+",
    ] {
        assert!(!text.contains(said), "{said}: {text}");
    }
    assert!(text.contains("<strong>No app password was made.</strong> That is not this"));
    // What was typed is still there, and the handle is not to be changed by mistake.
    assert_eq!(value(&text, "new"), "watch");
    assert_eq!(value(&text, "handle"), HANDLE);
    assert!(text.contains(" readonly>"));

    // Nor does what stands for the password on other pages do for one.
    let ticket = value(&body(&enter(&server, PASSWORDS)), "ticket");
    let fields = [("new", "watch"), ("handle", DID), ("ticket", &ticket)];
    let text = body(&send(&server, PASSWORDS, &fields));
    assert!(text.contains("Type the account password."), "{text}");
    assert!(!text.contains("name=\"ticket\"") && !text.contains("phone"));
    // An account that is not there can be put right.
    let fields = [("new", "watch"), ("handle", "x.test"), ("password", "y")];
    let text = body(&send(&server, PASSWORDS, &fields));
    assert!(text.contains("no account called x.test") && !text.contains(" readonly"));
    assert_eq!(kept(&server).len(), 1);
}

#[test]
fn a_name_may_be_anything_and_is_only_ever_text() {
    let server = start("places-names");
    let marks = "Z\u{351}\u{352}\u{353}algo";
    let long = "<".repeat(64);
    for (typed, name) in [
        (&*long, &*long),
        ("\u{202e}wat\u{200b}ch\u{0}\n", "watch"),
        (marks, marks),
        (&"x".repeat(300), &"x".repeat(64)),
    ] {
        let page = make(&server, typed, &server.password);
        assert_eq!(page.status, 200, "{typed:?}");
        assert_eq!(kept(&server).pop().unwrap().name, name);
        assert!(!body(&page).contains("<<"));
    }
    for typed in ["", "  ", "\u{202e}\u{200b}"] {
        let page = make(&server, typed, &server.password);
        assert_eq!(page.status, 400);
        assert!(body(&page).contains("Type a name for it, so that you know it again."));
    }
    // One that was made at the command line can be of what nobody sees, and can be
    // revoked for all that.
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let made = now() * 1_000_000 + 5;
    store
        .create_app_password(&account, "\u{202e}\u{200b}", true, made)
        .unwrap();
    let text = body(&enter(&server, PASSWORDS));
    assert!(!text.contains('\u{202e}'));
    assert!(text.contains("It can read private messages."));
    let ticket = value(&text, "ticket");
    let made = made.to_string();
    assert!(text.contains(&format!("name=\"revoke\" value=\"{made}\"")));
    let fields = [("handle", DID), ("ticket", &ticket), ("revoke", &made)];
    assert!(body(&send(&server, PASSWORDS, &fields)).contains("is revoked"));
    assert!(!kept(&server).iter().any(|one| one.privileged));
}

#[test]
fn the_hundredth_app_password_is_the_last() {
    let server = start("places-hundred");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    for n in 0..98 {
        let made = now() * 1_000_000 + n;
        let name = format!("app {n}");
        store
            .create_app_password(&account, &name, false, made)
            .unwrap();
    }
    assert!(body(&enter(&server, PASSWORDS)).contains("name=\"new\""));
    assert_eq!(make(&server, "the last", &server.password).status, 200);
    let too_many = "This account has 100, and that is the most. Revoke one first.";
    let page = enter(&server, PASSWORDS);
    assert_eq!(page.status, 200);
    assert!(body(&page).contains(too_many) && !body(&page).contains("name=\"new\""));
    // In another tab the form may still be there.
    let page = make(&server, "one more", &server.password);
    assert_eq!(page.status, 400);
    let says = format!("<strong>No app password was made.</strong> {too_many}</p>");
    assert!(body(&page).contains(&says));
    assert_eq!(kept(&server).len(), 100);
}

#[test]
fn a_browser_is_shown_the_front_door_and_a_program_the_old_two_lines() {
    let server = start("places-door");
    let text =
        "This is an atproto personal data server.\n\nMost of what it serves is under /xrpc/\n";
    for accept in ["", "Accept: */*\r\n", "Accept: application/json\r\n"] {
        let reply = request(&server, "GET", "/", accept, "");
        assert_eq!((reply.status, &*reply.text()), (200, text), "{accept}");
        assert_eq!(
            reply.header("content-type"),
            Some("text/plain; charset=utf-8")
        );
        assert_eq!(reply.header("vary"), Some("Accept"));
    }
    let door = open(&server, "/");
    assert_eq!(door.status, 200);
    assert_eq!(door.header("vary"), Some("Accept"));
    assert_eq!(
        door.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    let page = body(&door);
    let usual = "<h1>pds.test</h1><p dir=\"auto\">A personal data server for atproto.</p>";
    assert!(page.contains(usual), "{page}");
    // Nobody has said how it is yet, so there is no date.
    assert!(page.contains("This server is <mark>awake</mark>. Writes are open."));
    // Who has an account here is not for the front door to say.
    assert!(!page.contains(HANDLE) && !page.contains(DID));
    let head = request(&server, "HEAD", "/", OPENS, "");
    assert_eq!(
        head.header("content-length"),
        Some(&*door.body.len().to_string())
    );

    let asleep = now() * 1_000_000;
    server
        .store()
        .set_power(PowerState::Asleep, None, asleep)
        .unwrap();
    let page = body(&open(&server, "/"));
    assert!(page.contains("<main><p class=\"shut\"><strong>Asleep.</strong> Writes are closed."));
    assert!(page.contains("This server has been <mark>asleep</mark> since "));
    assert!(page.contains(" UTC. Writes are closed.</p>"));
    let status = request(&server, "GET", "/xrpc/_status", "", "").json();
    let since = status["since"].as_str().unwrap();
    assert!(
        page.contains(&format!(", {} UTC.", &since[11..16])),
        "{since}"
    );
}

/// Whoever runs the server says what it is in their own words, and a server that runs shows
/// them from the next page on.
#[test]
fn the_front_door_has_the_line_that_it_is_given_and_no_other_open_page_has() {
    let server = start("places-line");
    let store = server.store();
    let line = "Runs on <b>sun</b> & a \"battery\", in Ada's garden.";
    let kept = "Runs on &lt;b&gt;sun&lt;/b&gt; &amp; a &quot;battery&quot;, in Ada&#39;s garden.";
    store.set_front_line(Some(line)).unwrap();
    let page = body(&open(&server, "/"));
    let there = format!("<h1>pds.test</h1><p dir=\"auto\">{kept}</p><h2>Right now</h2>");
    assert!(page.contains(&there), "{page}");
    assert!(!page.contains("A personal data server"), "{page}");
    // Nor a program that asks for the same address, nor whoever is asked for a password.
    let plain = request(&server, "GET", "/", "", "").text().to_owned();
    assert!(plain.starts_with("This is an atproto personal data server."));
    for path in ["/account", "/nothing/there"] {
        assert!(!body(&open(&server, path)).contains("garden"), "{path}");
    }

    let usual = "\"auto\">A personal data server for atproto.</p>";
    // A line that cannot be read does not keep the door shut, nor stand there as nothing.
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    conn.execute_batch("ALTER TABLE secret RENAME TO elsewhere")
        .unwrap();
    let door = open(&server, "/");
    assert_eq!(door.status, 200);
    assert!(body(&door).contains(usual), "{}", body(&door));
    conn.execute_batch("ALTER TABLE elsewhere RENAME TO secret")
        .unwrap();
    assert!(body(&open(&server, "/")).contains("garden"));

    store.set_front_line(None).unwrap();
    assert!(body(&open(&server, "/")).contains(usual));
}

#[test]
fn what_is_not_there_is_a_page_for_a_browser_and_says_no_address_back() {
    let server = start("places-not-found");
    for path in [
        "/profile/evil.example",
        "/account/nothing",
        "/oauth",
        "/index.html?x=<script>",
    ] {
        let page = open(&server, path);
        assert_eq!(page.status, 404, "{path}");
        let text = body(&page);
        assert!(text.contains("<main><h1>Not found</h1>"), "{text}");
        for part in ["evil", "nothing", "script>", "index"] {
            assert!(!text.contains(part), "{part}");
        }
        assert!(text.contains(&format!("<a href=\"{ORIGIN}/account\">Sign in</a>")));
    }
    let json = r#"{"error":"NotFound","message":"Not Found"}"#;
    for (path, headers) in [
        ("/profile/evil.example", ""),
        ("/profile/evil.example", "Accept: */*\r\n"),
        ("/.well-known/nothing", OPENS),
        ("/oauth/nothing", OPENS),
    ] {
        let reply = request(&server, "GET", path, headers, "");
        assert_eq!((reply.status, &*reply.text()), (404, json), "{path}");
        assert_eq!(reply.header("content-type"), Some("application/json"));
        assert_eq!(reply.header("vary"), None);
    }
    let method = open(&server, "/xrpc/com.atproto.sync.nothing");
    assert_ne!(method.status, 200);
    assert_eq!(method.header("content-type"), Some("application/json"));
    let other = request(&server, "PUT", "/profile", OPENS, "");
    assert_eq!(other.status, 405);
    assert_eq!(other.header("content-type"), Some("application/json"));
}

/// A password manager has one address at every site for whoever is to change a password.
/// Here that leads to the page where a new one is made, from the address of a
/// handle too.
#[test]
fn a_password_manager_finds_the_page_that_a_new_password_is_made_by() {
    const PATH: &str = "/.well-known/change-password";
    let server = start("places-change-password");
    for (method, host) in [("GET", HOST), ("HEAD", HOST), ("GET", HANDLE)] {
        let mut stream = connect(&server);
        write!(
            stream,
            "{method} {PATH} HTTP/1.1\r\nHost: {host}\r\n{OPENS}\r\n"
        )
        .unwrap();
        let reply = read_reply(&mut stream, method == "HEAD");
        assert_eq!(reply.status, 302, "{method} {host}");
        assert_eq!(
            reply.header("location"),
            Some(&*format!("{ORIGIN}/account/settings"))
        );
        assert_eq!(reply.text(), "");
    }
    let page = open(&server, "/account/settings");
    assert_eq!(page.status, 200);
    assert!(body(&page).contains("whoever runs this server"));
    let page = enter(&server, "/account/settings");
    assert!(body(&page).contains("<summary>A new account password</summary>"));
    // Nothing is sent there. And one that they ask for to learn whether a site says yes to
    // everything is not there.
    for method in ["POST", "PUT", "DELETE"] {
        let reply = request(&server, method, PATH, "", "");
        assert_eq!(reply.status, 405, "{method}");
        assert_eq!(reply.header("location"), None);
    }
    let nonsense =
        "/.well-known/resource-that-should-not-exist-whose-status-code-should-not-be-200";
    assert_eq!(open(&server, nonsense).status, 404);
}

/// The address of a handle leads to its server too, and a form that is sent from there is
/// refused.
#[test]
fn from_the_address_of_a_handle_the_links_lead_to_the_server_by_its_name() {
    let server = start("places-handle");
    for (path, status) in [("/", 200), ("/nothing", 404), ("/account", 200)] {
        let mut stream = connect(&server);
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: {HANDLE}\r\n{OPENS}\r\n"
        )
        .unwrap();
        let page = read_reply(&mut stream, false);
        assert_eq!(page.status, status, "{path}");
        let text = body(&page);
        // Where it is the place somebody is at already, there is no link to it.
        let links = text
            .matches(&format!("<a href=\"{ORIGIN}/account\">"))
            .count();
        let wanted = match path {
            "/" => 2,
            "/nothing" => 1,
            _ => 0,
        };
        assert_eq!(links, wanted, "{path}");
        assert!(!text.contains("<a href=\"/account"), "{path}");
        assert!(text.contains(&format!("<header><a href=\"{ORIGIN}/\">{HOST}</a>")));
    }
}

#[test]
fn every_page_has_the_guards_and_one_style_sheet_that_the_policy_knows() {
    let server = start("places-guards");
    let pages = [
        (200, open(&server, "/")),
        (404, open(&server, "/nothing")),
        (200, open(&server, "/account")),
        (200, enter(&server, "/account")),
        (200, enter(&server, "/account/apps")),
        (200, enter(&server, PASSWORDS)),
        (200, make(&server, "one", &server.password)),
        (400, make(&server, "one", &server.password)),
        (400, make(&server, "two", "no")),
        (
            403,
            request(
                &server,
                "POST",
                "/account",
                "Origin: https://a.test\r\n",
                "",
            ),
        ),
        (400, send(&server, PASSWORDS, &[("new", "a"), ("new", "b")])),
    ];
    for (status, page) in pages {
        assert_eq!(page.status, status, "{}", page.text());
        let policies: Vec<&str> = page
            .headers
            .iter()
            .filter(|(name, _)| name == "content-security-policy")
            .map(|(_, value)| &**value)
            .collect();
        assert_eq!(policies.len(), 2);
        assert_eq!(policies[1], "form-action 'self'");
        let text = page.text();
        assert_eq!(text.matches("<style").count(), 1);
        let (_, sheet) = text.split_once("<style>").unwrap();
        let (sheet, rest) = sheet.split_once("</style>").unwrap();
        let hash = base64url(&sha256(sheet.as_bytes()));
        let hash = hash.replace('-', "+").replace('_', "/");
        assert!(policies[0].contains(&format!("style-src 'sha256-{hash}='")));
        for (name, value) in [
            ("x-frame-options", "DENY"),
            ("referrer-policy", "strict-origin"),
            ("x-content-type-options", "nosniff"),
            ("cross-origin-opener-policy", "same-origin"),
            ("cross-origin-resource-policy", "same-origin"),
            ("cache-control", "no-store"),
            ("x-robots-tag", "noindex"),
        ] {
            assert_eq!(page.header(name), Some(value), "{name}");
        }
        for name in ["access-control-allow-origin", "set-cookie"] {
            assert_eq!(page.header(name), None, "{name}");
        }
        // Nothing that the policy would refuse, and no mark that was not filled in.
        for part in ["<script", "<img", " style=", " onclick=", "\u{1}"] {
            assert!(!rest.contains(part), "{part}");
        }
    }
}

/// Somebody who has lost a phone presses the one button that says all of them.
#[test]
fn signing_out_of_all_apps_says_which_go_on() {
    let server = start("places-all");
    Client::public(1).sign_in(&server, "atproto");
    let phone = session(&server, &server.app_password);
    assert_eq!(phone.status, 200);
    let ticket = value(&body(&enter(&server, "/account")), "ticket");
    let all = [("handle", DID), ("ticket", &*ticket), ("end", "all")];
    let text = body(&send(&server, "/account/apps", &all));
    assert!(
        text.contains(
            "role=\"status\">Every app you let in is signed out. What signed in with an app \
             password is not: revoke the app password to end that.</p>"
        ),
        "{text}"
    );
    assert!(text.contains("<li><b>phone</b><span>Signed in once"));
}

/// The same app on a phone that was lost and on one that was not.
#[test]
fn two_sessions_of_an_app_on_one_day_can_be_told_apart() {
    let server = start("places-same-app");
    for phone in 1..=2 {
        Client::public(phone).sign_in(&server, "atproto");
    }
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    let first = "UPDATE oauth_session SET created = created - 120000000
        WHERE id = (SELECT min(id) FROM oauth_session)";
    assert_eq!(conn.execute(first, []).unwrap(), 1);
    let text = body(&enter(&server, "/account/apps"));
    let after = |before: &str| {
        let said = text.split(before).skip(1);
        let said: Vec<&str> = said
            .map(|says| says.split(" UTC").next().unwrap())
            .collect();
        assert_eq!(said.len(), 2, "{before}: {text}");
        assert_ne!(said[0], said[1], "{text}");
        // Such as 26 Dec 2026, 13:42.
        assert!(
            said.iter()
                .all(|when| when.ends_with(|c: char| c.is_ascii_digit()))
        );
        assert!(said.iter().all(|when| when.len() < 24), "{said:?}");
    };
    after("<p>Signed in on ");
    after("aria-label=\"Sign out of app.example.com, signed in on ");
}

#[test]
fn all_of_it_works_while_the_server_sleeps() {
    let server = start("places-asleep");
    let app = Client::public(1);
    app.sign_in(&server, "atproto");
    let asleep = now() * 1_000_000;
    server
        .store()
        .set_power(PowerState::Asleep, None, asleep)
        .unwrap();
    let account = enter(&server, "/account");
    assert_eq!(account.status, 200);
    let text = body(&account);
    assert!(text.contains("<mark>asleep</mark><span>writes closed</span>"));
    let ticket = value(&text, "ticket");
    let page = make(&server, "at night", &server.password);
    assert_eq!(page.status, 200, "{}", page.text());
    let all = [("handle", DID), ("ticket", &*ticket), ("end", "all")];
    let text = body(&send(&server, "/account/apps", &all));
    assert!(text.contains("role=\"status\">Every app you let in is signed out.</p>"));
    let made = kept(&server)[0].created.to_string();
    let fields = [("handle", DID), ("ticket", &*ticket), ("revoke", &*made)];
    assert!(body(&send(&server, PASSWORDS, &fields)).contains("phone is revoked"));
    assert_eq!(open(&server, "/").status, 200);
    assert_eq!(open(&server, "/nothing").status, 404);
}
