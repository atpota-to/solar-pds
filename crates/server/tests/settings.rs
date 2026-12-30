//! The page where somebody changes their account by themselves, read and pressed as a browser
//! would, over real connections: the password, the switch, the birth date, the front page's
//! line, and every reason for which nothing is changed. What takes a PLC directory is in the
//! command line's `settings.rs`: these have none, and may not ask the real one.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Reply, Server, add_account, form, now, request, start};
use solarpds_drisl::Value;
use solarpds_server::Trouble;
use solarpds_server::age;
use solarpds_store::{PowerState, USUAL_LINE};

/// What a browser sends with a form.
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://pds.test\r\nSec-Fetch-Site: same-origin\r\nAccept: text/html,*/*;q=0.8\r\n";
/// The page.
const HERE: &str = "/account/settings";
/// Another account, in the tests that have two.
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";

fn send(server: &Server, fields: &[(&str, &str)]) -> Reply {
    request(server, "POST", HERE, FORM, &form(fields))
}

/// Signs the account in, and gives the ticket of the page.
fn ticket(server: &Server) -> String {
    let page = send(
        server,
        &[("handle", HANDLE), ("password", &server.password)],
    );
    assert_eq!(page.status, 200, "{}", page.text());
    value(&body(&page), "ticket")
}

/// Presses the button of a change, with the password typed again.
fn change(server: &Server, what: &str, more: &[(&str, &str)]) -> Reply {
    let ticket = ticket(server);
    let mut fields = vec![
        ("handle", DID),
        ("ticket", &*ticket),
        ("do", what),
        ("password", &server.password),
    ];
    fields.extend(more);
    send(server, &fields)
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

/// The password that a page shows, its ticket, and what says that it showed it.
fn shown(page: &Reply) -> (String, String, String) {
    let text = body(page);
    let (_, rest) = text.split_once("<b class=\"n\">").expect("a password");
    let password = rest.split_once('<').unwrap().0.to_owned();
    (password, value(&text, "ticket"), value(&text, "offer"))
}

/// What was said of a change that was made.
#[track_caller]
fn made(page: &Reply) -> String {
    let text = body(page);
    assert_eq!(page.status, 200, "{text}");
    let (_, says) = text
        .split_once("<p class=\"care\" role=\"status\">")
        .unwrap_or_else(|| panic!("nothing was made: {text}"));
    says.split_once("</p>").unwrap().0.to_owned()
}

/// Why a change was not made.
#[track_caller]
fn refused(page: &Reply) -> String {
    let text = body(page);
    assert_eq!(page.status, 400, "{text}");
    let (_, says) = text
        .split_once("<strong>Nothing was changed.</strong> ")
        .unwrap_or_else(|| panic!("{text}"));
    says.split_once("</p>").unwrap().0.to_owned()
}

/// Whether this is the account's password now.
fn is_password(server: &Server, password: &str) -> bool {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store
        .check_account_password(&account, password)
        .unwrap()
        .is_some()
}

#[test]
fn a_new_password_is_shown_first_and_counts_once_it_is_typed_back() {
    let server = start("settings-password");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, "atproto");
    let page = change(&server, "password", &[]);
    assert_eq!(page.status, 200, "{}", page.text());
    let (new, ticket, offer) = shown(&page);
    assert_eq!(new.len(), 23, "{new}");
    assert_ne!(new, server.password);
    // Its answer may be lost: nothing has changed until it is typed back.
    assert!(is_password(&server, &server.password) && !is_password(&server, &new));

    let who = [("handle", DID), ("ticket", &*ticket), ("do", "count")];
    for wrong in ["", "aaaaa-aaaaa-aaaaa-aaaaa", &server.password[1..]] {
        let page = send(
            &server,
            &[&who[..], &[("new", wrong), ("offer", &offer)]].concat(),
        );
        assert!(refused(&page).starts_with("That is not the new password"));
        assert!(page.text().contains(&new));
        assert!(is_password(&server, &server.password));
        // Whoever has the ticket and was not shown it does not see it now, and cannot have
        // it count either.
        for (offer, typed) in [("", wrong), (&*ticket, wrong), ("", &*new)] {
            let page = send(
                &server,
                &[&who[..], &[("new", typed), ("offer", offer)]].concat(),
            );
            assert_eq!(page.status, 400);
            assert!(!page.text().contains(&new));
            assert!(is_password(&server, &server.password));
        }
    }

    // Nor does the old one, for which there is no field on that page.
    let old = [("new", &*server.password), ("offer", &offer)];
    let page = send(&server, &[&who[..], &old].concat());
    let text = body(&page);
    assert_eq!(page.status, 400, "{text}");
    assert!(text.contains("and the old one still counts"), "{text}");

    let typed = format!("  {} ", new.to_uppercase());
    let page = send(
        &server,
        &[&who[..], &[("new", &typed), ("offer", &offer)]].concat(),
    );
    assert!(made(&page).starts_with("The new password counts from now on"));
    assert!(is_password(&server, &new) && !is_password(&server, &server.password));
    // The page goes on with a ticket for the new one, and the old one's is worth nothing.
    let anew = value(&body(&page), "ticket");
    assert_eq!(
        send(&server, &[("handle", DID), ("ticket", &anew)]).status,
        200
    );
    assert_eq!(
        send(&server, &[("handle", DID), ("ticket", &ticket)]).status,
        400
    );
    assert_eq!(app.refresh(&server, &tokens.refresh).status, 400);

    // Pressed twice, it says that it is done, and lets nobody in.
    let again = [("new", &*new), ("offer", &offer)];
    let page = send(&server, &[&who[..], &again].concat());
    let text = body(&page);
    assert_eq!(page.status, 200);
    assert!(
        text.contains("The new password counts already. Sign in with it."),
        "{text}"
    );
    assert!(!text.contains("name=\"ticket\""), "{text}");
}

/// Somebody changes their password because another has the old one, who can open the same
/// page in the same second.
#[test]
fn no_two_pages_show_the_same_new_password() {
    let server = start("settings-twice");
    let pages: Vec<_> = (0..20)
        .map(|_| shown(&change(&server, "password", &[])))
        .collect();
    let same = |a: usize, b: usize| pages[a].0 == pages[b].0;
    assert!((0..20).all(|a| (0..a).all(|b| !same(a, b))));
    // Some were made in one second, and have the same ticket.
    let pair = (1..20).find(|&n| pages[n].1 == pages[n - 1].1).unwrap();
    // What one page showed does not count with the offer of another.
    let (new, ticket, _) = &pages[pair];
    let fields = [
        ("handle", DID),
        ("ticket", ticket),
        ("do", "count"),
        ("new", new),
        ("offer", &pages[pair - 1].2),
    ];
    let says = refused(&send(&server, &fields));
    assert!(says.starts_with("That is not the new password"), "{says}");
    assert!(is_password(&server, &server.password));
}

#[test]
fn the_apps_stay_signed_in_if_that_is_asked_for() {
    let server = start("settings-keep");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, "atproto");
    let page = change(&server, "password", &[("keep", "yes")]);
    let (new, ticket, offer) = shown(&page);
    assert_eq!(value(&body(&page), "keep"), "yes");
    let page = send(
        &server,
        &[
            ("handle", DID),
            ("ticket", &ticket),
            ("do", "count"),
            ("new", &new),
            ("offer", &offer),
            ("keep", "yes"),
        ],
    );
    assert!(made(&page).contains("The apps you let in are still signed in."));
    assert_eq!(app.refresh(&server, &tokens.refresh).status, 200);
}

/// A page that somebody left open, or a ticket that got out some other way, changes nothing.
#[test]
fn nothing_is_changed_without_the_password_and_a_good_ticket() {
    let server = start("settings-ticket");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store.set_owner(Some(&account)).unwrap();
    add_account(&store, OTHER, "other.test");
    let other = store.account(OTHER).unwrap().unwrap();
    let theirs = store
        .set_account_password(&other, false, now() * 1_000_000)
        .unwrap();
    let ticket = ticket(&server);
    for what in ["password", "off", "on", "handle", "born", "line"] {
        for (password, says) in [
            ("", "Type the account password."),
            (&*theirs, "That is not this account&#39;s password."),
            (&*server.app_password, "That is an app password"),
        ] {
            let page = send(
                &server,
                &[
                    ("handle", DID),
                    ("ticket", &ticket),
                    ("do", what),
                    ("new", "1990-05-17"),
                    ("password", password),
                ],
            );
            assert!(
                refused(&page).starts_with(says),
                "{what}: {}",
                refused(&page)
            );
        }
        // With the password alone it does as well as a page that has just been opened.
        for (handle, ticket) in [(OTHER, &*ticket), (DID, "x")] {
            let fields = [
                ("handle", handle),
                ("ticket", ticket),
                ("do", what),
                ("new", "1990-05-17"),
                ("password", &*server.password),
            ];
            let page = send(&server, &fields);
            assert!(refused(&page).starts_with("Type the password again."));
            assert!(!page.text().contains("name=\"ticket\""));
        }
    }
    assert!(is_password(&server, &server.password));
    assert_eq!(store.account_status(&account).unwrap(), None);
    assert_eq!(store.front_line().unwrap(), USUAL_LINE);
    assert_eq!(store.preferences(&account).unwrap(), None);
    let page = change(&server, "everything", &[]);
    assert_eq!(page.status, 400);
}

#[test]
fn a_form_from_another_site_changes_nothing() {
    let server = start("settings-elsewhere");
    let ticket = ticket(&server);
    let fields = form(&[
        ("handle", DID),
        ("ticket", &ticket),
        ("do", "off"),
        ("password", &server.password),
    ]);
    let kind = "Content-Type: application/x-www-form-urlencoded\r\n";
    for from in [
        "Origin: https://evil.example\r\n",
        "Origin: https://owner.test\r\nSec-Fetch-Site: cross-site\r\n",
        "Origin: null\r\n",
    ] {
        let page = request(&server, "POST", HERE, &format!("{kind}{from}"), &fields);
        assert_eq!(page.status, 403, "{from}");
    }
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.account_status(&account).unwrap(), None);
}

/// What is wrong is said at the head and beside the field, and the part of the page that it
/// is about is open.
#[test]
fn what_is_wrong_is_said_where_it_belongs() {
    let server = start("settings-wrong");
    let page = change(&server, "handle", &[("new", "no handle")]);
    let text = body(&page);
    assert!(refused(&page).starts_with("That is not a handle."));
    assert_eq!(text.matches("<details open>").count(), 1);
    let (_, open) = text.split_once("<details open>").unwrap();
    let (open, _) = open.split_once("</details>").unwrap();
    assert!(open.starts_with("<summary>Handle</summary>"), "{open}");
    assert!(open.contains("value=\"no handle\""), "{open}");
    assert_eq!(text.matches("id=\"wrong\"").count(), 1);
    assert_eq!(text.matches("autofocus").count(), 1);
    // No two fields go by one name for a label.
    let mut ids: Vec<&str> = text
        .split(" id=\"")
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect();
    let all = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all, "{ids:?}");
}

#[test]
fn a_handle_that_does_not_lead_to_the_account_is_refused_before_the_directory_is_asked() {
    let server = start("settings-handle");
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    server.world.asked();
    let page = change(&server, "handle", &[("new", "@Other.test ")]);
    assert_eq!(
        refused(&page),
        "another account already has the handle other.test."
    );
    assert_eq!(server.world.asked(), [""; 0]);

    // Nobody has said anything of it yet. The host has no page either.
    let texts = "_atproto.new.example.org";
    let host = "https://new.example.org/.well-known/atproto-did";
    server.world.put(texts, "");
    server.world.fail(host, Trouble::Status(404));
    let page = change(&server, "handle", &[("new", "new.example.org")]);
    let says = refused(&page);
    assert!(
        says.starts_with("new.example.org leads to nobody yet. Where"),
        "{says}"
    );
    assert!(says.contains(&format!("_atproto.new.example.org that says did={DID} ")));
    assert_eq!(server.world.asked(), [texts, host]);

    // A domain that has no host at all is no other case for whoever sets it up.
    server
        .world
        .fail(host, Trouble::Unreachable("no such name".into()));
    let page = change(&server, "handle", &[("new", "new.example.org")]);
    let says = refused(&page);
    assert!(
        says.contains("leads to nobody yet, as far as could be found out"),
        "{says}"
    );
    assert!(says.contains(&format!("did={DID}")), "{says}");

    for (at, says) in [(texts, format!("did={OTHER}")), (host, OTHER.to_owned())] {
        server.world.put(texts, "");
        server.world.put(at, says);
        let page = change(&server, "handle", &[("new", "new.example.org")]);
        let says = refused(&page);
        assert!(says.contains(&format!("leads to {OTHER}")), "{says}");
    }
    let asked = server.world.asked();
    assert!(!asked.iter().any(|at| at.contains("plc")), "{asked:?}");
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(account.handle.as_deref(), Some(HANDLE));
}

/// Whoever publishes the document of a `did:web` says there which handle it has.
#[test]
fn of_a_did_web_the_page_says_where_its_handle_is() {
    let server = start("settings-web");
    let store = server.store();
    let did = "did:web:ada.example.org";
    add_account(&store, did, "ada.example.org");
    let account = store.account(did).unwrap().unwrap();
    let password = store
        .set_account_password(&account, false, now() * 1_000_000)
        .unwrap();
    let page = send(&server, &[("handle", did), ("password", &password)]);
    let text = body(&page);
    assert!(
        text.contains("https://ada.example.org/.well-known/did.json"),
        "{text}"
    );
    assert!(!text.contains("value=\"handle\""), "{text}");
}

#[test]
fn an_account_is_switched_off_here_and_records_are_refused_until_it_is_on() {
    let server = start("settings-off");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let page = change(&server, "off", &[]);
    assert!(made(&page).starts_with("The account is switched off."));
    assert_eq!(
        store.account_status(&account).unwrap().as_deref(),
        Some("deactivated")
    );
    let text = body(&page);
    assert!(
        text.contains("<summary>Switch the account on</summary>"),
        "{text}"
    );
    assert!(!text.contains("<summary>Switch the account off</summary>"));
    // What needs an account that is on is not there meanwhile.
    assert!(!text.contains("<summary>Handle</summary>"), "{text}");
    let says = refused(&change(&server, "handle", &[("new", "a.pds.test")]));
    assert_eq!(says, "Switch the account on first.");
}

#[test]
fn nothing_that_is_a_write_is_done_while_writes_are_closed_and_a_password_is() {
    let server = start("settings-asleep");
    let store = server.store();
    store
        .set_power(PowerState::Asleep, None, now() * 1_000_000)
        .unwrap();
    for what in ["off", "born"] {
        let says = refused(&change(&server, what, &[("new", "1990-05-17")]));
        assert!(
            says.starts_with("This server takes no writes just now."),
            "{says}"
        );
    }
    let (new, ticket, offer) = shown(&change(&server, "password", &[]));
    let fields = [
        ("handle", DID),
        ("ticket", &*ticket),
        ("do", "count"),
        ("new", &*new),
        ("offer", &*offer),
    ];
    made(&send(&server, &fields));
    assert!(is_password(&server, &new));
}

#[test]
fn a_birth_date_is_kept_and_taken_out_and_never_shown() {
    let server = start("settings-born");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let born = || {
        let kept = store.preferences(&account).unwrap();
        let kept = age::list(kept.as_deref()).unwrap();
        age::birth_date(&kept).map(|day| day.to_string())
    };
    for (typed, says) in [
        ("17.5.1990", "is not a day: give the birth date as"),
        ("2990-05-17", "has not come yet"),
        ("1790-05-17", "years ago"),
    ] {
        let page = change(&server, "born", &[("new", typed)]);
        assert!(refused(&page).contains(says), "{typed}");
        assert_eq!(born(), None);
    }
    // What else an app keeps there stays.
    let mine = Value::Array(vec![Value::Map(
        [("$type".into(), Value::Text("app.example#mine".into()))]
            .into_iter()
            .collect(),
    )]);
    let mut bytes = Vec::new();
    assert!(mine.encode(&mut bytes));
    store.set_preferences(&account, &bytes).unwrap();
    let page = change(&server, "born", &[("new", "1990-05-17")]);
    assert!(made(&page).starts_with("Your birth date is kept."));
    assert_eq!(born().as_deref(), Some("1990-05-17"));
    assert!(!page.text().contains("1990"), "{}", page.text());
    assert!(body(&page).contains("One is kept."));
    let page = change(&server, "born", &[]);
    assert!(made(&page).starts_with("No birth date is kept"));
    assert_eq!(born(), None);
    assert_eq!(store.preferences(&account).unwrap(), Some(bytes));
}

#[test]
fn only_the_owner_of_the_box_changes_the_line_on_its_front_page() {
    let server = start("settings-line");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let page = change(&server, "line", &[("new", "Mine now")]);
    assert_eq!(page.status, 400);
    assert_eq!(store.front_line().unwrap(), USUAL_LINE);
    assert!(!body(&change(&server, "", &[])).contains("front page"));

    store.set_owner(Some(&account)).unwrap();
    let page = change(&server, "line", &[("new", " Ada's <box> ")]);
    made(&page);
    assert_eq!(store.front_line().unwrap(), "Ada's <box>");
    assert!(body(&page).contains("value=\"Ada&#39;s &lt;box&gt;\""));
    let long = "x".repeat(301);
    for wrong in [&*long, "a\nb", "a\u{202e}b"] {
        let says = refused(&change(&server, "line", &[("new", wrong)]));
        assert!(
            says.starts_with("The line has 1 to 300 characters"),
            "{says}"
        );
    }
    made(&change(&server, "line", &[("new", "  ")]));
    assert_eq!(store.front_line().unwrap(), USUAL_LINE);
}

/// Whoever wants a page that anybody can open switches it on here, and off again at any time.
#[test]
fn a_page_of_ones_own_is_switched_on_and_off_with_the_password() {
    let server = start("settings-page");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let ticket = ticket(&server);
    let who = [("handle", DID), ("ticket", &*ticket)];
    let settings = body(&send(&server, &who));
    assert!(
        settings.contains("<summary>A page of your own</summary>"),
        "{settings}"
    );
    assert!(settings.contains("Anybody can open it, at pds.test/@owner.test, and"));
    let wrong = [("do", "page"), ("password", "aaaaa-aaaaa-aaaaa-aaaaa")];
    let page = send(&server, &[&who[..], &wrong].concat());
    assert_ne!(page.status, 200);
    assert!(!store.has_page(&account).unwrap());

    // It can be done while writes are closed: it is nothing that others are told of.
    store
        .set_power(PowerState::Asleep, None, now() * 1_000_000)
        .unwrap();
    let says = made(&change(&server, "page", &[]));
    assert_eq!(
        says,
        "Your page is switched on. It is at pds.test/@owner.test."
    );
    assert!(store.has_page(&account).unwrap());
    let there = request(&server, "GET", "/@owner.test", "Accept: text/html\r\n", "");
    assert_eq!(there.status, 200);
    let settings = body(&send(&server, &who));
    let on = "<p>It is switched on, at <a href=\"/@owner.test\">pds.test/@owner.test</a>.</p>";
    assert!(settings.contains(on), "{settings}");
    assert!(!settings.contains("A page of your own"));
    let page = body(&request(&server, "POST", "/account", FORM, &form(&who)));
    assert!(
        page.contains("Anybody can read your posts at <a href=\"/@owner.test\">"),
        "{page}"
    );

    let says = made(&change(&server, "no-page", &[]));
    assert!(says.starts_with("Your page is switched off."), "{says}");
    assert!(!store.has_page(&account).unwrap());
    let there = request(&server, "GET", "/@owner.test", "Accept: text/html\r\n", "");
    assert_eq!(there.status, 404);
    store
        .set_power(PowerState::Awake, None, now() * 1_000_000)
        .unwrap();

    // Whoever asks apps not to show them to everybody is told that nobody sees it.
    let profile = r#"{"$type":"app.bsky.actor.profile","labels":{"$type":"com.atproto.label.defs#selfLabels","values":[{"val":"!no-unauthenticated"}]}}"#;
    let mut record = Vec::new();
    let profile = solarpds_drisl::from_json(profile.as_bytes()).unwrap();
    assert!(profile.encode(&mut record));
    let write = solarpds_store::RecordWrite::Create {
        collection: "app.bsky.actor.profile",
        rkey: "self",
        record: &record,
    };
    store.write(DID, &[write], now() * 1_000_000).unwrap();
    let says = made(&change(&server, "page", &[]));
    assert!(
        says.starts_with("Your page is switched on, but nobody sees it yet. Your profile asks")
    );
    let settings = body(&send(&server, &who));
    assert!(settings.contains("<p>Nobody sees it. Your profile asks apps"));
    made(&change(&server, "no-page", &[]));
    let settings = body(&send(&server, &who));
    assert!(settings.contains("<p>Nobody would see it as things are. Your profile asks apps"));
    made(&change(&server, "page", &[]));
    let page = body(&request(&server, "POST", "/account", FORM, &form(&who)));
    assert!(!page.contains("Anybody can read"), "{page}");

    // It can be switched off from an account that is off, and not on.
    store.deactivate(DID, now() * 1_000_000).unwrap();
    let settings = body(&send(&server, &who));
    assert!(settings.contains("value=\"no-page\""));
    assert!(settings.contains("<p>Nobody sees it. The account is off,"));
    made(&change(&server, "no-page", &[]));
    assert!(!body(&send(&server, &who)).contains("value=\"page\""));
}
