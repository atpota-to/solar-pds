//! Codes of an authenticator app beside the account password, over real connections: how they
//! are switched on and off, where one is asked for and where not, and what comes of a wrong
//! one, one that was used, and too many of them.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Reply, Server, add_account, form, now, request, start};
use solarpds_oauth::codes::{STEP_SECS, code};
use solarpds_store::Codes;

/// What a browser sends with a form.
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://pds.test\r\nSec-Fetch-Site: same-origin\r\nAccept: text/html,*/*;q=0.8\r\n";
/// The key of the app, where a test does not switch codes on by the page.
const KEY: [u8; 20] = [0x42; 20];
/// Another account, in the tests that have two.
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";

fn send(server: &Server, at: &str, fields: &[(&str, &str)]) -> Reply {
    request(server, "POST", at, FORM, &form(fields))
}

/// What is on a page, without its style sheet.
fn body(reply: &Reply) -> String {
    let text = reply.text();
    text.split_once("</style></head>").expect("a page").1.into()
}

/// The value of the first field with this name.
fn value(text: &str, name: &str) -> String {
    let at = text
        .find(&format!("name=\"{name}\""))
        .unwrap_or_else(|| panic!("no {name} in {text}"));
    let tag = &text[at..at + text[at..].find('>').unwrap()];
    let from = tag.find("value=\"").expect("a value") + 7;
    tag[from..from + tag[from..].find('"').unwrap()].to_owned()
}

/// What the app shows so many steps from now.
fn shows(key: &[u8; 20], ahead: i64) -> String {
    let step = (now() / STEP_SECS).checked_add_signed(ahead).unwrap();
    format!("{:06}", code(key, step).unwrap())
}

/// Waits for the next step if there is little left of this one, for a test that would go
/// wrong if it ended meanwhile.
fn early_in_a_step() {
    let left = STEP_SECS - now() % STEP_SECS;
    if left < 6 {
        std::thread::sleep(std::time::Duration::from_secs(left));
    }
}

/// Six digits that are the code of no step near this one.
fn wrong_code() -> String {
    let near: Vec<String> = (-3..=3).map(|ahead| shows(&KEY, ahead)).collect();
    let wrong = (0..8).map(|n| format!("{n:06}"));
    wrong.into_iter().find(|n| !near.contains(n)).unwrap()
}

/// Has an account sign in with [`KEY`], as if no code had been used yet.
fn with_codes(server: &Server, did: &str) {
    let store = server.store();
    let account = store.account(did).unwrap().unwrap();
    let codes = Codes { key: KEY, used: 0 };
    store.set_codes(&account, Some(&codes)).unwrap();
}

fn codes(server: &Server) -> Option<Codes> {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store.codes(&account).unwrap()
}

/// Signs in at a place, with this code.
fn sign_in(server: &Server, at: &str, code: &str) -> Reply {
    let who = [("handle", HANDLE), ("password", &*server.password)];
    send(server, at, &[&who[..], &[("code", code)]].concat())
}

/// Reads the key that somebody would type, or its app would find in the address.
fn read_key(typed: &str) -> [u8; 20] {
    let letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let bits: String = typed
        .chars()
        .filter(|c| *c != ' ')
        .map(|c| format!("{:05b}", letters.find(c).unwrap()))
        .collect();
    let bytes: Vec<u8> = (0..20)
        .map(|n| u8::from_str_radix(&bits[n * 8..n * 8 + 8], 2).unwrap())
        .collect();
    bytes.try_into().unwrap()
}

#[test]
fn codes_are_switched_on_with_the_first_one_and_off_with_another() {
    early_in_a_step();
    let server = start("codes-on");
    let page = sign_in(&server, "/account/settings", "");
    assert_eq!(page.status, 200, "{}", page.text());
    // Nobody here has codes, so none are spoken of where people sign in.
    let front = request(&server, "GET", "/account", "", "");
    assert!(!front.text().contains("authenticator"));

    let ticket = value(&body(&page), "ticket");
    let press = |ticket: &str, what: &str, more: &[(&str, &str)]| {
        let who = [("handle", DID), ("ticket", ticket), ("do", what)];
        send(&server, "/account/settings", &[&who[..], more].concat())
    };
    // The key is shown for the password, and not for the ticket.
    let page = press(&ticket, "key", &[("password", "aaaaa-aaaaa-aaaaa-aaaaa")]);
    assert_eq!(page.status, 400);
    assert!(!page.text().contains("otpauth:"));
    let page = press(&ticket, "key", &[("password", &server.password)]);
    let text = body(&page);
    assert_eq!(page.status, 200, "{text}");
    let (_, typed) = text.split_once("<pre>").unwrap();
    let key = read_key(typed.split_once("</pre>").unwrap().0);
    let (_, link) = text.split_once("<a href=\"otpauth://totp/").unwrap();
    let link = link.split_once('"').unwrap().0;
    let secret = link.split_once("?secret=").unwrap().1;
    let (secret, issuer) = secret.split_once("&amp;issuer=").unwrap();
    assert_eq!((read_key(secret), issuer), (key, "pds.test"));
    assert!(link.starts_with(&format!("{HANDLE}?")), "{link}");
    assert!(text.contains("<path fill=\"#000\" fill-opacity=\"1\" d=\"M"));
    // Nothing is kept of it until the app has shown a code.
    assert!(codes(&server).is_none());

    let (ticket, offer) = (value(&text, "ticket"), value(&text, "offer"));
    let good = shows(&key, 0);
    for wrong in ["", "12345", "000000 ", &server.password] {
        if wrong.trim() == good {
            continue;
        }
        let page = press(&ticket, "codes", &[("new", wrong), ("offer", &offer)]);
        let text = body(&page);
        assert_eq!(page.status, 400, "{text}");
        assert!(text.contains("That is not the code for now."), "{text}");
        // The same key is there again, for somebody who has put it in the app already.
        assert_eq!(value(&text, "ticket"), ticket);
        assert!(text.contains(secret), "{text}");
        assert!(codes(&server).is_none());
    }
    // Whoever has the ticket alone could not have seen it.
    for offer in ["", &*ticket] {
        let page = press(&ticket, "codes", &[("new", &good), ("offer", offer)]);
        assert_eq!(page.status, 400);
        assert!(!page.text().contains(secret));
        assert!(codes(&server).is_none());
    }

    let page = press(&ticket, "codes", &[("new", &good), ("offer", &offer)]);
    let text = body(&page);
    assert_eq!(page.status, 200, "{text}");
    assert!(text.contains("role=\"status\">Codes are on."), "{text}");
    assert!(codes(&server).unwrap().key == key);
    let after = value(&text, "ticket");
    // Pressed twice, it is on all the same. What stood for the password alone is worth nothing.
    let page = press(&ticket, "codes", &[("new", &good), ("offer", &offer)]);
    let text = body(&page);
    assert!(text.contains("role=\"status\">Codes are on already. Sign in with the next one"));
    assert!(!text.contains("name=\"ticket\""), "{text}");
    let password = ("password", &*server.password);
    for (what, more) in [
        ("", &[][..]),
        ("key", &[password]),
        ("password", &[password]),
    ] {
        let page = press(&ticket, what, more);
        let text = body(&page);
        assert_eq!(page.status, 400, "{text}");
        assert!(text.contains("Type the password again."), "{text}");
        assert!(!text.contains("name=\"ticket\""), "{text}");
    }
    // Not for whoever has another key, or none, and says so of somebody.
    let page = press(&ticket, "codes", &[("new", &good), ("offer", &ticket)]);
    assert!(!body(&page).contains("Codes are on already."));
    let ticket = after;
    // Another app does not take its place.
    let page = press(&ticket, "key", &[("password", &server.password)]);
    assert_eq!(page.status, 400);
    assert!(body(&page).contains("Codes are on already. To use another app"));

    // It was used to switch them on, and is not good for a sign-in.
    let page = sign_in(&server, "/account", &good);
    assert_eq!(page.status, 400);
    assert!(body(&page).contains("That code was used already."));

    // Off again takes the password and a code.
    with_codes(&server, DID);
    // The key is another one now, as after a new password and a new app.
    assert_eq!(press(&ticket, "", &[]).status, 400);
    let page = sign_in(&server, "/account/settings", &shows(&KEY, -1));
    let ticket = value(&body(&page), "ticket");
    for (typed, says) in [
        ("", "Type the code that your authenticator app shows"),
        (&*wrong_code(), "That is not the code for now."),
    ] {
        let page = press(&ticket, "no-codes", &[password, ("new", typed)]);
        let text = body(&page);
        assert_eq!(page.status, 400, "{text}");
        assert!(text.contains(says), "{text}");
        assert!(codes(&server).is_some());
    }
    let new = shows(&KEY, 0);
    let page = press(
        &ticket,
        "no-codes",
        &[("password", "aaaaa-aaaaa-aaaaa-aaaaa"), ("new", &new)],
    );
    assert_eq!(page.status, 400);
    assert!(codes(&server).is_some());
    let page = press(&ticket, "no-codes", &[password, ("new", &new)]);
    assert!(
        body(&page).contains("role=\"status\">Codes are off."),
        "{}",
        page.text()
    );
    assert!(codes(&server).is_none());
    assert_eq!(sign_in(&server, "/account", "").status, 200);
    // The page goes on, and the one before does not. The second press of that button says so.
    let after = value(&body(&page), "ticket");
    assert_eq!(press(&after, "", &[]).status, 200);
    assert_eq!(press(&ticket, "", &[]).status, 400);
    let page = press(&ticket, "no-codes", &[password, ("new", &new)]);
    let text = body(&page);
    assert!(
        text.contains("role=\"status\">Codes are off already."),
        "{text}"
    );
}

#[test]
fn a_sign_in_takes_a_code_and_each_is_good_once() {
    early_in_a_step();
    let server = start("codes-sign-in");
    with_codes(&server, DID);
    let front = request(&server, "GET", "/account", "", "");
    assert!(front.text().contains("autocomplete=\"one-time-code\""));
    let before = shows(&KEY, -1);
    let page = sign_in(&server, "/account", "");
    let text = body(&page);
    assert_eq!(page.status, 400);
    assert!(
        text.contains("<a href=\"#code\">Go to the code</a>"),
        "{text}"
    );
    assert!(!text.contains("name=\"ticket\""), "{text}");
    // Without the password, nothing is said of a code.
    let guess = [
        ("handle", HANDLE),
        ("password", "aaaaa-aaaaa-aaaaa-aaaaa"),
        ("code", "123456"),
    ];
    let text = body(&send(&server, "/account", &guess));
    assert!(text.contains("That is not this account"), "{text}");
    assert!(!text.contains("the code for now"), "{text}");

    let good = shows(&KEY, 0);
    let spaced = format!("{} {}", &good[..3], &good[3..]);
    let page = sign_in(&server, "/account", &spaced);
    assert_eq!(page.status, 200, "{}", page.text());
    let ticket = value(&body(&page), "ticket");
    // A browser that sent the same form twice waits for the second answer.
    assert_eq!(sign_in(&server, "/account", &spaced).status, 200);
    // Anything else with the same code is somebody who saw it.
    for (at, code) in [
        ("/account", &good),
        ("/account/apps", &good),
        ("/account", &before),
    ] {
        let page = sign_in(&server, at, code);
        assert_eq!(page.status, 400);
        assert!(body(&page).contains("That code was used already."));
    }

    // Whoever is in types none on the pages they go to, and none for an app password.
    let who = [("handle", DID), ("ticket", &*ticket)];
    for at in ["/account/apps", "/account/passwords", "/account/settings"] {
        assert_eq!(send(&server, at, &who).status, 200);
    }
    let more = [("password", &*server.password), ("new", "my watch")];
    let page = send(&server, "/account/passwords", &[&who[..], &more].concat());
    assert!(body(&page).contains("<h1>my watch</h1>"), "{}", page.text());
    // The form of that page has the ticket itself.
    let page = send(&server, "/account/passwords", &who);
    let text = body(&page);
    let (_, fields) = text.split_once("<h2>A new one</h2>").unwrap();
    assert!(!value(fields, "ticket").is_empty());
    assert!(!fields.contains("one-time-code"));
    // Without one the password alone does not make a way in that stays.
    let more = [("handle", HANDLE), more[0], ("new", "another")];
    let page = send(&server, "/account/passwords", &more);
    let text = body(&page);
    assert_eq!(page.status, 400, "{text}");
    assert!(text.contains("No app password was made."), "{text}");
    assert!(text.contains("autocomplete=\"one-time-code\""), "{text}");
    with_codes(&server, DID);
    let code = shows(&KEY, 1);
    let page = send(
        &server,
        "/account/passwords",
        &[&more[..], &[("code", &code)]].concat(),
    );
    assert!(body(&page).contains("<h1>another</h1>"), "{}", page.text());
}

#[test]
fn five_wrong_codes_shut_that_account_and_no_other() {
    let server = start("codes-shut");
    add_account(&server.store(), OTHER, "other.test");
    let others = {
        let store = server.store();
        let account = store.account(OTHER).unwrap().unwrap();
        store
            .set_account_password(&account, true, now() * 1_000_000)
            .unwrap()
    };
    with_codes(&server, DID);
    with_codes(&server, OTHER);
    // Those of somebody who does not have the password do not count.
    let wrong = wrong_code();
    for _ in 0..7 {
        let guess = [
            ("handle", HANDLE),
            ("password", "aaaaa-aaaaa-aaaaa-aaaaa"),
            ("code", &wrong),
        ];
        assert_eq!(send(&server, "/account", &guess).status, 400);
        assert_eq!(sign_in(&server, "/account", "").status, 400);
    }
    for _ in 0..5 {
        let page = sign_in(&server, "/account", &wrong);
        assert!(body(&page).contains("That is not the code for now."));
    }
    let page = sign_in(&server, "/account", &shows(&KEY, 0));
    let text = body(&page);
    assert_eq!(page.status, 400);
    assert!(
        text.contains("There were 5 wrong codes, so none is looked at for another 60 min."),
        "{text}"
    );
    let code = shows(&KEY, 0);
    let other = [
        ("handle", "other.test"),
        ("password", &*others),
        ("code", &code),
    ];
    assert_eq!(send(&server, "/account", &other).status, 200);
    // A password made at the machine needs no code.
    let password = {
        let store = server.store();
        let account = store.account(DID).unwrap().unwrap();
        store
            .set_account_password(&account, true, now() * 1_000_000)
            .unwrap()
    };
    let new = [("handle", HANDLE), ("password", &*password)];
    let page = send(&server, "/account", &new);
    assert_eq!(page.status, 200);
    // What was wrong before is of no account for a new key.
    let who = [("handle", DID), ("ticket", &value(&body(&page), "ticket"))];
    let more = [("do", "key"), new[1]];
    let page = send(&server, "/account/settings", &[&who[..], &more].concat());
    let text = body(&page);
    let (_, typed) = text.split_once("<pre>").unwrap();
    let key = read_key(typed.split_once("</pre>").unwrap().0);
    let (ticket, offer) = (value(&text, "ticket"), value(&text, "offer"));
    let first = [
        ("handle", DID),
        ("ticket", &*ticket),
        ("do", "codes"),
        ("offer", &offer),
        ("new", &shows(&key, 0)),
    ];
    let page = send(&server, "/account/settings", &first);
    assert!(body(&page).contains("Codes are on."), "{}", page.text());
    let code = shows(&key, 1);
    let page = send(
        &server,
        "/account",
        &[&new[..], &[("code", &code)]].concat(),
    );
    assert_eq!(page.status, 200, "{}", page.text());
}

/// A code is kept as used, for which the store has to be written. A page that only shows
/// something waits for it as those do on which something is changed.
#[test]
fn a_code_waits_while_another_program_writes() {
    early_in_a_step();
    let server = start("codes-wait");
    with_codes(&server, DID);
    let other = rusqlite::Connection::open(&server.path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let good = shows(&KEY, 0);
    std::thread::scope(|scope| {
        let page = scope.spawn(|| sign_in(&server, "/account", &good));
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!page.is_finished());
        // Nor does it hold up those that write nothing.
        assert_eq!(request(&server, "GET", "/account", "", "").status, 200);
        other.execute_batch("COMMIT").unwrap();
        let page = page.join().unwrap();
        assert_eq!(page.status, 200, "{}", page.text());
    });
}

#[test]
fn letting_an_app_in_takes_a_code_as_well() {
    let server = start("codes-allow");
    with_codes(&server, DID);
    let app = Client::public(1);
    app.publish(&server.world, "atproto");
    let reply = app.push(&server, "atproto", &[]);
    let request_uri = reply.json()["request_uri"].as_str().unwrap().to_owned();
    let asks = [("client_id", &*app.id), ("request_uri", &request_uri)];
    let address = format!("/oauth/authorize?{}", form(&asks));
    let page = request(&server, "GET", &address, "", "");
    let text = body(&page);
    assert!(text.contains("autocomplete=\"one-time-code\""), "{text}");
    let shown = value(&text, "shown");
    let allow = |code: &str| {
        let who = [
            ("shown", &*shown),
            ("handle", HANDLE),
            ("password", &server.password),
            ("code", code),
            ("action", "allow"),
        ];
        send(&server, "/oauth/authorize", &[&asks[..], &who].concat())
    };
    for (code, says) in [
        ("", "Type the code that your authenticator app shows"),
        (&*wrong_code(), "That is not the code for now."),
    ] {
        let page = allow(code);
        let text = body(&page);
        assert_eq!(page.status, 400);
        assert!(text.contains("No app was let in."), "{text}");
        assert!(text.contains(says), "{text}");
    }
    let good = shows(&KEY, 0);
    let first = allow(&good);
    assert_eq!(first.status, 303, "{}", first.text());
    // The answer to a second press is the first one's.
    let second = allow(&good);
    assert_eq!(second.header("location"), first.header("location"));
    assert!(codes(&server).unwrap().used >= now() / STEP_SECS - 1);
}

/// A new password is made without a code, so it is no way to more tries at one.
#[test]
fn a_new_password_from_the_page_gives_no_more_tries() {
    early_in_a_step();
    let server = start("codes-tries");
    with_codes(&server, DID);
    let page = sign_in(&server, "/account/settings", &shows(&KEY, 0));
    let ticket = value(&body(&page), "ticket");
    let press = |ticket: &str, what: &str, more: &[(&str, &str)]| {
        let who = [("handle", DID), ("ticket", ticket), ("do", what)];
        let page = send(&server, "/account/settings", &[&who[..], more].concat());
        body(&page)
    };
    let wrong = wrong_code();
    let old = ("password", &*server.password);
    for _ in 0..5 {
        press(&ticket, "no-codes", &[old, ("new", &wrong)]);
    }
    let shown = press(&ticket, "password", &[old]);
    let (_, new) = shown.split_once("<b class=\"n\">").unwrap();
    let new = new.split_once('<').unwrap().0;
    let offer = value(&shown, "offer");
    let page = press(&ticket, "count", &[("new", new), ("offer", &offer)]);
    assert!(
        page.contains("The new password counts from now on"),
        "{page}"
    );
    let ticket = value(&page, "ticket");
    let right = shows(&KEY, 1);
    let page = press(&ticket, "no-codes", &[("password", new), ("new", &right)]);
    assert!(page.contains("There were 5 wrong codes"), "{page}");
    assert!(codes(&server).is_some());
}
