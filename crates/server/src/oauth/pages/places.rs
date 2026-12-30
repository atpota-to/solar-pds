//! Getting in, and going about: who someone is on the pages of their account, and how
//! that goes along from one place to the next.
//!
//! Whoever comes to a place by its address is asked for the account password. The page
//! they get then carries a ticket that stands for it, and so does whatever they press
//! there, so that ending four apps does not take the password four times. There is no
//! cookie. The ticket is made with a secret this server had anew when it started, and is
//! worth nothing once the password is changed, or sign-in codes are switched on or off. How
//! old it may be is for the place to say: see [`Age`].

use super::codes::check_code;
use super::html::{Frame, Html, Who, closed, crumbs, page, typed};
use super::{
    Field, Stop, Wrong, anybodys, check, field, form, name_of, named, only_account, power, theirs,
    tidy, who_fields, wrong_first,
};
use crate::oauth::{Call, Office, unix_micros};
use crate::respond::Response;
use solarpds_drisl::sha256;
use solarpds_oauth::tokens::TICKET_SECS;
use solarpds_store::{Account, Error, Store};

/// How long a ticket is good for where [`Age::Week`] is taken, in seconds.
const WEEK_SECS: u64 = 7 * 24 * 60 * 60;

/// A place that is somebody's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::oauth) enum Place {
    /// The account.
    Account,
    /// The apps signed in to it.
    Apps,
    /// Its app passwords.
    Passwords,
    /// What can be changed of it.
    Settings,
    /// The battery and the panel, for the owner of the box.
    Power,
    /// The server itself, for the owner of the box.
    TheBox,
}

impl Place {
    /// Its address.
    fn at(self) -> &'static str {
        match self {
            Place::Account => "/account",
            Place::Apps => "/account/apps",
            Place::Passwords => "/account/passwords",
            Place::Settings => "/account/settings",
            Place::Power => "/power",
            Place::TheBox => "/box",
        }
    }

    /// What someone signs in for who comes to it.
    fn what_for(self) -> &'static str {
        match self {
            Place::Account => "To see your account on this server.",
            Place::Apps => "To see the apps signed in to your account.",
            Place::Passwords => "To see the app passwords of your account.",
            Place::Settings => "To change your account on this server.",
            Place::Power => "To see the power of this server. That is for its owner.",
            Place::TheBox => "To see how this server is. That is for its owner.",
        }
    }
}

/// How old a ticket may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Age {
    /// Where anything can be changed, or is shown of the account.
    TenMinutes,
    /// Where there is only something to look at, in a tab that stays open.
    Week,
}

/// Somebody who has shown who they are.
pub(super) struct Let {
    /// Their account.
    pub account: Account,
    /// What stands for their password from here on. It goes nowhere but into the form of
    /// a page: see [`go`].
    pub ticket: String,
    /// Whether the box is theirs.
    pub owner: bool,
}

/// Asks whoever comes to a place by its address who they are.
pub(in crate::oauth) fn ask_who(office: Office<'_>, place: Place) -> Response {
    let asked = || -> Result<Response, Stop> {
        let app = office.app();
        let store = app.store();
        let only = only_account(store)?;
        let name = only.as_ref().map_or("", name_of);
        Ok(sign_in(office, store, place, name, Html::new(), None))
    };
    asked().unwrap_or_else(|stop| stop.page(office))
}

/// Answers a form that was sent to a place: with what `then` makes of it, if whoever sent
/// it has shown who they are, or with the page that asks. `then` is given the store, the
/// form and who it is.
pub(super) fn visit(
    office: Office<'_>,
    call: &Call,
    body: &[u8],
    (place, age): (Place, Age),
    then: &dyn Fn(&Store, &str, &Let) -> Result<Response, Stop>,
) -> Response {
    let answered = || {
        let form = form(office, call, body)?;
        let app = office.app();
        let store = app.store();
        match enter(office, store, form, place, age)? {
            Ok(who) => then(store, form, &who),
            Err(asks) => Ok(asks),
        }
    };
    // By here the store is let go, which the page of a stop takes for a moment.
    answered().unwrap_or_else(|stop: Stop| stop.page(office))
}

/// What writes a place of the box: see [`owners`].
type Shown<'a> =
    dyn Fn(&mut Html, &Store, &power::Now, &dyn Fn(&mut Html)) -> Result<(), Stop> + 'a;

/// Answers a form that was sent to a place of the box: with what `write` has to say, if it
/// is the owner who sent it, or with a page that says whom it is for.
///
/// `title` is what the place is called. `write` is given the store, the time with as much
/// of what was read of the battery as `span` says, and what writes the form that reads the
/// page again.
pub(super) fn owners(
    office: Office<'_>,
    call: &Call,
    body: &[u8],
    (place, span): (Place, power::Span),
    title: &'static str,
    write: &Shown<'_>,
) -> Response {
    // Nothing there can be changed: all there is to press shows the same again.
    let place_of = (place, Age::Week);
    visit(office, call, body, place_of, &|store, form, who| {
        let origin = &office.memory.origin;
        let word = title.to_ascii_lowercase();
        let mut html = Html::new();
        if !who.owner {
            // Nothing of the box was read yet but whose it is.
            crumbs(&mut html, origin, &word);
            not_yours(&mut html, place, who, store.owner()?.is_some());
            let title = "Problem: This page is for the owner";
            return theirs(office, store, who, 403, title, "", html);
        }
        let power = store.power()?;
        let ahead = crate::clock::is_ahead();
        let now = power::read(store, unix_micros(), span)?;
        closed(&mut html, &power, ahead);
        crumbs(&mut html, origin, &word);
        html.put("<h1>").put(title).put("</h1>");
        let is_own = !field(form, "tab")?.is_empty();
        write(&mut html, store, &now, &|html| {
            again(html, place, who, is_own);
        })?;
        let frame = Frame {
            origin,
            title,
            here: place.at(),
            power: Some(&power),
            ahead,
            who: Who::Account(who),
            now: &now,
            places: true,
            feed: None,
        };
        Ok(page(200, &frame, html))
    })
}

/// Writes the form that reads a place of the box again: in the tab it is in, if it has one
/// of its own, or else in a new one, which is never sent the password.
fn again(html: &mut Html, place: Place, who: &Let, is_own: bool) {
    let (button, says) = if is_own {
        (
            "<input type=\"hidden\" name=\"tab\" value=\"own\"><p><button class=\"b\">Read again</button></p>",
            "<p class=\"soft\">This page does not change by itself.</p>",
        )
    } else {
        (
            "<p><button class=\"b\" formtarget=\"_blank\" name=\"tab\" value=\"own\">Keep open in a tab of its own</button></p>",
            "<p class=\"soft\">That tab can be read again for seven days. Then close this one: it still knows your password.</p>",
        )
    };
    go(html, place.at(), who, |html| _ = html.put(button));
    html.put(says);
}

/// Writes what somebody is told who is not the owner of the box, at a place of it.
/// `is_named`: whether somebody else is.
fn not_yours(html: &mut Html, place: Place, who: &Let, is_named: bool) {
    let me = name_of(&who.account);
    html.put("<h1>This page is for the owner</h1><p>")
        .put(if place == Place::Power {
            "The power this server draws and gets, hour by hour, is"
        } else {
            "What this server runs on and who has an account here is"
        })
        .put(" shown to one account only, and ");
    if is_named {
        // And no line that would take it from them.
        html.fill("that is not \u{1}.</p>", &[me]);
    } else {
        html.put("none is named yet. Whoever runs this server can name yours:</p>");
        named_by(html, me);
    }
    go(html, "/account", who, |html| {
        html.put("<p><button class=\"b\">Back to your account</button></p>");
    });
}

/// Writes the line that makes this account the owner of the box, for whoever runs the
/// server. Where the store is, is not told to somebody who is not that yet: only where the
/// guide has it.
pub(super) fn named_by(html: &mut Html, me: &str) {
    typed(html, "owner", None).fill(
        " \u{1}</pre><p class=\"soft\"><code>&lt;store&gt;</code> is this server&#39;s own file. Set up by the guide, it is <code>/var/lib/solarpds/store.db</code>, and the line begins with <code>sudo -u solarpds</code>.</p>",
        &[me],
    );
}

/// Who sent a form: by the ticket in it, or by the password if it has none. If neither is
/// good, the page that asks again.
pub(super) fn enter(
    office: Office<'_>,
    store: &Store,
    form: &str,
    place: Place,
    age: Age,
) -> Result<Result<Box<Let>, Response>, Stop> {
    let name = tidy(&field(form, "handle")?);
    let ticket = field(form, "ticket")?;
    if ticket.is_empty() {
        let who = by_password(office, store, &name, &field(form, "password")?, Some(form))?;
        return Ok(who.map_err(|wrong| {
            let mut top = Html::new();
            wrong_first(&mut top, None, Some(&wrong));
            sign_in(office, store, place, &name, top, Some(&wrong))
        }));
    }
    let account = named(store, &name)?;
    let is_good = match &account {
        Some(account) => is_theirs(office, store, account, &ticket, age)?,
        None => false,
    };
    match account {
        Some(account) if is_good => Ok(Ok(Box::new(Let {
            owner: is_owner(store, &account)?,
            account,
            ticket: ticket.into_owned(),
        }))),
        account => {
            let wrong = Wrong::new(
                Field::Password,
                match age {
                    Age::TenMinutes => {
                        "Type the password again. It is asked for after ten minutes, and when the \
                         server has started again."
                    }
                    Age::Week => {
                        "Type the password again. It is asked for after seven days, and when the \
                         server has started again."
                    }
                },
            );
            // Whoever pressed a button that ends something has to know that it did not.
            let mut pressed = false;
            for button in ["end", "revoke", "do"] {
                pressed |= !field(form, button)?.is_empty();
            }
            let nothing_done = pressed.then_some("Nothing was changed.");
            let mut top = Html::new();
            wrong_first(&mut top, nothing_done, Some(&wrong));
            // A page's own form has the DID, which few would know
            // for theirs in a field that asks for a handle.
            let name = account.as_ref().map_or(&*name, name_of);
            Ok(Err(sign_in(office, store, place, name, top, Some(&wrong))))
        }
    }
}

/// Whether a ticket is good, and stands for the password of this account.
pub(super) fn is_theirs(
    office: Office<'_>,
    store: &Store,
    account: &Account,
    ticket: &str,
    age: Age,
) -> Result<bool, Stop> {
    // By a clock that nobody sets, since the ticket is of no use to the
    // next start of this server and need mean nothing to it.
    let now_secs = office.memory.now_ms() / 1000;
    // It says when it was made, and is read as if it were so much earlier now.
    let by = match age {
        Age::TenMinutes => now_secs,
        Age::Week => now_secs.saturating_sub(WEEK_SECS - TICKET_SECS),
    };
    let good = office.memory.start.read_ticket(ticket, by, |id| {
        if id == account.id {
            behind(store, account)
        } else {
            Ok(None)
        }
    })?;
    Ok(good.is_some())
}

/// What a ticket is good with: the account password as the store has it, and the key of the
/// sign-in codes where there is one. So a ticket ends with a new password, and also when codes
/// are switched on or off.
fn behind(store: &Store, account: &Account) -> Result<Option<[u8; 32]>, Error> {
    let hash = store.account_password_hash(account)?;
    Ok(match (hash, store.codes(account)?) {
        (Some(hash), Some(codes)) => Some(sha256(&[&hash[..], &codes.key].concat())),
        (hash, _) => hash,
    })
}

/// A new ticket for whoever has shown that the account is theirs.
pub(super) fn ticket(office: Office<'_>, store: &Store, account: &Account) -> Result<String, Stop> {
    let behind = behind(store, account)?.ok_or_else(Stop::ours)?;
    let now_secs = office.memory.now_ms() / 1000;
    Ok(office.memory.start.ticket(account.id, &behind, now_secs))
}

/// Who has this handle and this account password, or what is wrong with the two. A ticket
/// that stands for the password is made on the way.
///
/// `form` is where the code of their authenticator app is, if they have one. It is left out
/// for somebody who has shown a good ticket already, for which they had to have a code.
pub(super) fn by_password(
    office: Office<'_>,
    store: &Store,
    name: &str,
    password: &str,
    form: Option<&str>,
) -> Result<Result<Box<Let>, Wrong>, Stop> {
    let (account, _) = match check(store, name, password)? {
        Ok(found) => found,
        Err(wrong) => return Ok(Err(wrong)),
    };
    if let Some(form) = form
        && let Err(wrong) = check_code(office, store, &account, &field(form, "code")?, form)?
    {
        return Ok(Err(wrong));
    }
    Ok(Ok(Box::new(Let {
        owner: is_owner(store, &account)?,
        ticket: ticket(office, store, &account)?,
        account,
    })))
}

/// Whether the box is this account's.
fn is_owner(store: &Store, account: &Account) -> Result<bool, Stop> {
    Ok(store.owner()?.is_some_and(|owner| owner.id == account.id))
}

/// The page that asks for the password, on the way to a place. `html` has what is said at
/// its head.
pub(super) fn sign_in(
    office: Office<'_>,
    store: &Store,
    place: Place,
    name: &str,
    mut html: Html,
    wrong: Option<&Wrong>,
) -> Response {
    let origin = &office.memory.origin;
    crumbs(&mut html, origin, "sign in");
    html.put("<h1>Sign in</h1><p>")
        .put(place.what_for())
        .put("</p><form method=\"post\" action=\"")
        .put(place.at())
        .put("\">");
    let codes = store.any_codes().unwrap_or(true);
    who_fields(&mut html, name, None, codes, wrong);
    html.put("<p><button class=\"go\">Sign in</button></p></form><p class=\"soft\">Accounts are made by whoever runs this server. They can make you a new password as well if you have lost yours. This server sends no e-mail.</p>");
    let (status, title) = match wrong {
        Some(_) => (400, "Problem: Sign in"),
        None => (200, "Sign in"),
    };
    let power = store.power().ok();
    anybodys(origin, power.as_ref(), status, title, place.at(), html)
}

/// Writes the one form of a page of somebody's own, with who they are and what stands for
/// their password, and in it whatever `more` writes, whose answer comes back.
///
/// It goes to `at`, and there has to be one on every page of theirs: the places beside it
/// are buttons of this form that send it to another address.
pub(super) fn go<T>(
    html: &mut Html,
    at: &'static str,
    who: &Let,
    more: impl FnOnce(&mut Html) -> T,
) -> T {
    who_goes(html, at, who);
    let answer = more(html);
    html.put("</form>");
    answer
}

/// Writes the beginning of that form, which is the same whatever comes in it.
fn who_goes(html: &mut Html, at: &'static str, who: &Let) {
    html.put("<form id=\"f\" method=\"post\" action=\"").put(at).fill(
        "\"><input type=\"hidden\" name=\"handle\" value=\"\u{1}\"><input type=\"hidden\" name=\"ticket\" value=\"\u{1}\">",
        &[&who.account.did, &who.ticket],
    );
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::oauth::{Memory, Method, Proofs, Route, answer};
    use crate::respond::{App, Body, Config};
    use solarpds_repo::{Curve, SigningKey};
    use std::sync::Mutex;

    const PLACES: [Place; 6] = [
        Place::Account,
        Place::Apps,
        Place::Passwords,
        Place::Settings,
        Place::Power,
        Place::TheBox,
    ];

    /// Runs a test with a server that has these accounts, and their passwords.
    fn with(name: &str, dids: &[&str], test: impl FnOnce(Office<'_>, &[String])) {
        let dir = std::env::temp_dir().join(format!("solarpds-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("s.db")).unwrap();
        let now = unix_micros();
        let passwords: Vec<String> = dids
            .iter()
            .map(|did| {
                let key = SigningKey::from_bytes(Curve::K256, &[1; 32]).unwrap();
                store.create_account(did, &key, now).unwrap();
                let account = store.account(did).unwrap().unwrap();
                store.set_account_password(&account, false, now).unwrap()
            })
            .collect();
        let hostname = "pds.test".to_owned();
        let app = Mutex::new(App::new(store, Config { hostname }).unwrap());
        let memory = Memory::new("pds.test", &[1; 32], &[2; 32]);
        test(Office::new(&app, &memory), &passwords);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Who a form is from, or the status and the text of the page that asks.
    fn come(office: Office<'_>, form: &str, age: Age) -> Result<Box<Let>, (u16, String)> {
        let app = office.app();
        let Ok(who) = enter(office, app.store(), form, Place::Power, age) else {
            panic!("{form} cannot be read");
        };
        who.map_err(|page| (page.status, text(page)))
    }

    fn text(page: Response) -> String {
        let Body::Bytes(bytes) = page.body else {
            panic!("a page that is not bytes");
        };
        String::from_utf8(bytes).unwrap()
    }

    /// Sends a form of one account to a place, and gives the status and the text of what
    /// it is answered with.
    fn send(office: Office<'_>, route: Route, with: &str) -> (u16, String) {
        let call = Call {
            route,
            method: Method::Post,
            query: None,
            content_type: Some("application/x-www-form-urlencoded".into()),
            proofs: Proofs::None,
            origin: None,
            fetch_site: None,
            from: None,
        };
        let body = format!("handle=did:web:ada.test&{with}");
        let page = answer(office, &call, body.as_bytes());
        (page.status, text(page))
    }

    #[test]
    fn every_place_asks_who_it_is_and_says_what_for() {
        with("places-ask", &["did:web:ada.test"], |office, _| {
            for place in PLACES {
                let page = ask_who(office, place);
                assert_eq!(page.status, 200);
                let page = text(page);
                assert!(page.contains(place.what_for()));
                let form = format!("<form method=\"post\" action=\"{}\">", place.at());
                assert!(page.contains(&form), "{page}");
                assert!(page.contains("value=\"did:web:ada.test\""));
                assert!(page.contains("Not signed in.") && !page.contains("ticket"));
            }
        });
    }

    #[test]
    fn a_ticket_is_good_for_as_long_as_the_place_says_and_the_password_lasts() {
        const DID: &str = "did:web:ada.test";
        with("places-age", &[DID], |office, passwords| {
            let password = passwords.first().unwrap();
            let who = come(
                office,
                &format!("handle={DID}&password={password}"),
                Age::Week,
            );
            let form = format!("handle={DID}&ticket={}", who.unwrap().ticket);
            let good = |age| come(office, &form, age).is_ok();
            let mut gone = 0;
            for (secs, ten, week) in [
                (0, true, true),
                (599, true, true),
                (601, false, true),
                (WEEK_SECS - 5, false, true),
                (WEEK_SECS + 1, false, false),
            ] {
                office.memory.skip_ms((secs - gone) * 1_000);
                gone = secs;
                assert_eq!(
                    (good(Age::TenMinutes), good(Age::Week)),
                    (ten, week),
                    "{secs}"
                );
            }
            for (age, says) in [
                (Age::TenMinutes, "It is asked for after ten minutes"),
                (Age::Week, "It is asked for after seven days"),
            ] {
                let (status, page) = come(office, &form, age).err().unwrap();
                assert_eq!(status, 400);
                assert!(page.contains(says) && !page.contains("ticket"), "{page}");
            }

            let who = come(
                office,
                &format!("handle={DID}&password={password}"),
                Age::Week,
            );
            let form = format!("handle={DID}&ticket={}", who.unwrap().ticket);
            assert!(come(office, &form, Age::Week).is_ok());
            {
                let app = office.app();
                let account = app.store().account(DID).unwrap().unwrap();
                let now = unix_micros();
                app.store()
                    .set_account_password(&account, true, now)
                    .unwrap();
            }
            assert!(come(office, &form, Age::Week).is_err());
        });
    }

    #[test]
    fn wrong_codes_shut_an_account_for_an_hour_and_a_form_is_one_press_for_ten_seconds() {
        use solarpds_oauth::codes::{STEP_SECS, code};
        const DID: &str = "did:web:ada.test";
        const KEY: [u8; 20] = [7; 20];
        with("places-codes", &[DID], |office, passwords| {
            let anew = || {
                let app = office.app();
                let account = app.store().account(DID).unwrap().unwrap();
                let codes = solarpds_store::Codes { key: KEY, used: 0 };
                app.store().set_codes(&account, Some(&codes)).unwrap();
            };
            let step = || unix_micros() / 1_000_000 / STEP_SECS;
            let near: Vec<u32> = (0..6)
                .map(|n| code(&KEY, step() + n - 2).unwrap())
                .collect();
            let wrong = (0..9).find(|n| !near.contains(n)).unwrap();
            let password = passwords.first().unwrap();
            let try_it = |code: u32| {
                let form = format!("handle={DID}&password={password}&code={code:06}");
                let came = come(office, &form, Age::TenMinutes);
                came.map(|_| ()).map_err(|(_, page)| page)
            };
            let shut = "There were 5 wrong codes, so none is looked at for another ";
            anew();
            let first = code(&KEY, step()).unwrap();
            assert!(try_it(first).is_ok());
            // The clock is not the one that codes go by, so it is the same code all along.
            office.memory.skip_ms(9_000);
            assert!(try_it(first).is_ok());
            office.memory.skip_ms(1_000);
            assert!(try_it(first).unwrap_err().contains("used already"));

            for _ in 0..5 {
                let page = try_it(wrong).unwrap_err();
                assert!(page.contains("not the code for now"), "{page}");
            }
            for (left, wait) in [("60 min.", 30), ("30 min.", 29), ("1 min.", 1)] {
                anew();
                let page = try_it(code(&KEY, step()).unwrap()).unwrap_err();
                assert!(page.contains(&format!("{shut}{left}")), "{left}: {page}");
                // What is typed meanwhile makes it no longer.
                assert!(try_it(wrong).unwrap_err().contains(shut));
                office.memory.skip_ms(wait * 60_000);
            }
            for _ in 0..4 {
                assert!(try_it(wrong).unwrap_err().contains("not the code for now"));
            }
            anew();
            assert!(try_it(code(&KEY, step()).unwrap()).is_ok());
            assert!(try_it(wrong).unwrap_err().contains("not the code for now"));
            assert!(try_it(wrong).unwrap_err().contains(shut));
        });
    }

    /// The form of a page carries a ticket in place of the password, so that ending a
    /// second app does not take it again. Ten minutes on it does, wherever anything can be
    /// changed or is shown of an account.
    #[test]
    fn the_places_of_an_account_ask_for_the_password_again_after_ten_minutes() {
        const DID: &str = "did:web:ada.test";
        with("places-ten", &[DID], |office, passwords| {
            for route in [
                Route::Account,
                Route::Apps,
                Route::Passwords,
                Route::Settings,
            ] {
                let send = |with: &str| send(office, route, with);
                let password = passwords.first().unwrap();
                let (status, page) = send(&format!("password={password}"));
                assert_eq!(status, 200, "{page}");
                let ticket = page.split_once("name=\"ticket\" value=\"").unwrap().1;
                let ticket = format!("ticket={}", ticket.split_once('"').unwrap().0);
                office.memory.skip_ms(9 * 60 * 1_000);
                assert_eq!(send(&ticket).0, 200, "{route:?}");
                office.memory.skip_ms(2 * 60 * 1_000);
                let (status, page) = send(&ticket);
                assert_eq!(status, 400, "{route:?}: {page}");
                assert!(page.contains("It is asked for after ten minutes"), "{page}");
            }
        });
    }

    /// Both are looked at in a tab that stays open, where nobody types anything. They are
    /// shown for as long as whoever opened it is named as the owner, and no longer.
    #[test]
    fn a_place_of_the_box_is_shown_for_seven_days_to_whoever_is_its_owner_by_then() {
        const DID: &str = "did:web:ada.test";
        let name = |office: Office<'_>, did| {
            let app = office.app();
            let account = app.store().account(did).unwrap();
            app.store().set_owner(account.as_ref()).unwrap();
        };
        with("places-week", &[DID], |office, passwords| {
            let see = |route| {
                name(office, DID);
                let password = passwords.first().unwrap();
                let (status, page) = send(office, route, &format!("password={password}"));
                assert_eq!(status, 200, "{page}");
                let ticket = page.split_once("name=\"ticket\" value=\"").unwrap().1;
                let ticket = format!("tab=own&ticket={}", ticket.split_once('"').unwrap().0);
                let send = || send(office, route, &ticket);
                // Within the first minutes of a server, and long after them.
                assert_eq!(send().0, 200, "{route:?}");
                office.memory.skip_ms(6 * 86_400 * 1_000);
                assert_eq!(send().0, 200, "{route:?}");

                name(office, "did:web:nobody.test");
                let (status, page) = send();
                assert_eq!(status, 403, "{route:?}: {page}");
                assert!(page.contains("This page is for the owner"), "{page}");

                name(office, DID);
                office.memory.skip_ms(2 * 86_400 * 1_000);
                let (status, page) = send();
                assert_eq!(status, 400, "{route:?}: {page}");
                assert!(page.contains("It is asked for after seven days"), "{page}");
            };
            see(Route::Power);
            see(Route::TheBox);
        });
    }

    #[test]
    fn the_owner_of_the_box_is_whoever_the_store_names_now() {
        let dids = ["did:web:ada.test", "did:web:bo.test"];
        with("places-owner", &dids, |office, passwords| {
            let forms: Vec<String> = dids
                .iter()
                .zip(passwords)
                .map(|(did, password)| {
                    let who = come(
                        office,
                        &format!("handle={did}&password={password}"),
                        Age::Week,
                    );
                    format!("handle={did}&ticket={}", who.unwrap().ticket)
                })
                .collect();
            for named in [
                None,
                Some("did:web:bo.test"),
                Some("did:web:ada.test"),
                None,
            ] {
                {
                    let app = office.app();
                    let account = named.map(|did| app.store().account(did).unwrap().unwrap());
                    app.store().set_owner(account.as_ref()).unwrap();
                }
                for (did, form) in dids.iter().zip(&forms) {
                    let who = come(office, form, Age::TenMinutes).unwrap();
                    assert_eq!(who.account.did, *did);
                    assert_eq!(who.owner, named == Some(*did), "{did} of {named:?}");
                }
            }
        });
    }

    #[test]
    fn the_form_of_a_page_has_who_it_is_and_what_the_page_puts_in() {
        with("places-form", &["did:web:ada.test"], |office, passwords| {
            let password = passwords.first().unwrap();
            let form = format!("handle=did:web:ada.test&password={password}");
            let mut who = come(office, &form, Age::TenMinutes).unwrap();
            who.ticket = "\"t".into();
            let mut html = Html::new();
            let answer = go(&mut html, "/power", &who, |html| {
                html.put("<button>Again</button>");
                7
            });
            assert_eq!(answer, 7);
            assert_eq!(
                html.text(),
                "<form id=\"f\" method=\"post\" action=\"/power\"><input type=\"hidden\" \
                 name=\"handle\" value=\"did:web:ada.test\"><input type=\"hidden\" \
                 name=\"ticket\" value=\"&quot;t\"><button>Again</button></form>"
            );
        });
    }
}
