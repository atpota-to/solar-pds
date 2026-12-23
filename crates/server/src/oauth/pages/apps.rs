//! The page that lists the apps an account's owner has let in, and ends
//! them.
//!
//! It asks for the account password first. What it shows then carries a
//! ticket that stands for the password for ten minutes, so that ending four
//! apps does not take it four times. The ticket is made with a secret this
//! server had anew when it started, and is worth nothing once the password
//! is changed.

use super::html::{Html, cut, page};
use super::{
    Field, Stop, Wrong, check, field, form, host, name_of, named, only_account, tidy, who_fields,
    wrong_first,
};
use crate::oauth::{Call, Office, hold};
use crate::respond::Response;
use solarpds_oauth::client::ClientId;
use solarpds_oauth::scope::Scope;
use solarpds_oauth::scope::words::describe;
use solarpds_oauth::tokens::SessionId;
use solarpds_store::{Account, OauthSession, Store};

/// How much of an app's id is shown, in characters. There may be 200 apps on
/// the page, and the id of one under development can be 8 KiB.
const ID_SHOWN: usize = 200;
/// How much of each list of scopes is shown, in characters. The command
/// line has all of it, and one can be 32 KiB.
const SCOPES_SHOWN: usize = 400;

/// Asks who it is.
pub(in crate::oauth) fn account(office: Office<'_>, _: &Call) -> Response {
    let only = only_account(office.app().store());
    match only {
        Ok(only) => sign_in(office, only.as_ref().map_or("", name_of), None),
        Err(error) => Stop::from(error).page(office),
    }
}

/// Shows the list, once it has ended what it was asked to.
pub(in crate::oauth) fn sessions(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let listed = || {
        let form = form(office, call, body)?;
        let name = tidy(&field(form, "handle")?);
        let ticket = field(form, "ticket")?;
        let end = field(form, "end")?;
        // By a clock that nobody sets, since the ticket is of no use to the
        // next start of this server and need mean nothing to it.
        let now_secs = office.memory.now_ms() / 1000;
        let start = &office.memory.start;

        let app = office.app();
        let store = app.store();
        let (account, ticket) = if ticket.is_empty() {
            match check(store, &name, &field(form, "password")?)? {
                Ok((account, hash)) => {
                    let ticket = start.ticket(account.id, &hash, now_secs);
                    (account, ticket)
                }
                Err(wrong) => return Ok(sign_in(office, &name, Some(&wrong))),
            }
        } else {
            let account = named(store, &name)?;
            let good = match &account {
                Some(account) => start.read_ticket(&ticket, now_secs, |id| {
                    if id == account.id {
                        store.account_password_hash(account)
                    } else {
                        Ok(None)
                    }
                })?,
                None => None,
            };
            match account {
                Some(account) if good.is_some() => (account, ticket.into_owned()),
                account => {
                    let wrong = Wrong::new(
                        Field::Password,
                        "It is over ten minutes since you typed the password, or something has \
                         changed since. Type it again.",
                    );
                    // The list's own form has the DID, which few would know
                    // for theirs in a field that asks for a handle.
                    let name = account.as_ref().map_or(&*name, name_of);
                    return Ok(sign_in(office, name, Some(&wrong)));
                }
            }
        };
        let done = ended(office, store, &account, &end)?;
        list(office, store, &account, &ticket, done.as_deref())
    };
    listed().unwrap_or_else(|stop: Stop| stop.page(office))
}

/// Ends what was asked for: one session by its id, all of them, or none.
/// Returns what to say of it.
fn ended(
    office: Office<'_>,
    store: &Store,
    account: &Account,
    end: &str,
) -> Result<Option<String>, Stop> {
    let seen = &office.memory.seen;
    if end.is_empty() {
        return Ok(None);
    }
    if end == "all" {
        for id in store.end_oauth_sessions(account)? {
            hold(seen).forget(&SessionId::from_bytes(id));
        }
        return Ok(Some("Every app is signed out.".into()));
    }
    let Some(id) = SessionId::parse(end) else {
        return Err(super::garbled());
    };
    let there = store.oauth_session(id.as_bytes())?;
    let was_there = store.end_oauth_session(account, id.as_bytes())?;
    if was_there {
        // Another account's goes on, and what is remembered of it is how a
        // refresh token that was stolen from it is told from a late one.
        hold(seen).forget(&id);
    }
    Ok(Some(match there.filter(|_| was_there) {
        Some(session) => format!("{} is signed out.", called(&session)),
        None => "That app was signed out already.".into(),
    }))
}

/// The page that asks for the password.
fn sign_in(office: Office<'_>, name: &str, wrong: Option<&Wrong>) -> Response {
    let mut html = Html::new();
    wrong_first(&mut html, "Nothing was changed.", wrong);
    html.put("<h1>Apps signed in to your account</h1><p>See the apps you have let use your account, and end any of them.</p><form method=\"post\" action=\"/account\">");
    who_fields(&mut html, name, false, wrong);
    html.put("<div class=\"two\"><button class=\"go\">Show the apps</button></div></form>");
    let (status, title) = match wrong {
        Some(_) => (400, "Problem: Apps signed in to your account"),
        None => (200, "Apps signed in to your account"),
    };
    page(status, host(office), title, html)
}

/// The page with the list. `done` is what was just done from it.
fn list(
    office: Office<'_>,
    store: &Store,
    account: &Account,
    ticket: &str,
    done: Option<&str>,
) -> Result<Response, Stop> {
    let mut html = Html::new();
    if let Some(done) = done {
        html.put("<p class=\"care\" role=\"status\">")
            .say(done)
            .put("</p>");
    }
    html.put("<h1>Apps signed in to ")
        .say(name_of(account))
        .put("</h1>");
    // One form with a button for each: whichever is pressed is the only one
    // that is sent.
    html.put(
        "<form method=\"post\" action=\"/account\"><input type=\"hidden\" name=\"handle\" value=\"",
    )
    .say(&account.did)
    .put("\"><input type=\"hidden\" name=\"ticket\" value=\"")
    .say(ticket)
    .put("\"><ul class=\"apps\">");
    let mut count = 0usize;
    let now = office.memory.time(store)?;
    store.list_oauth_sessions(account, now, |session| {
        count += 1;
        entry(&mut html, session, &account.did);
    })?;
    html.put("</ul>");
    if count == 0 {
        html.put("<p>None.</p>");
    }
    if count > 1 {
        html.put("<h2>All of them</h2><p>To use any of them again, you let it in again.</p><p><button name=\"end\" value=\"all\">Sign out of all of them</button></p>");
    }
    html.put("</form><p class=\"soft\">Apps that sign in with an app password are not on this page. <code>solarpds app-password</code> lists those.</p>");
    let title = format!("Apps signed in to {}", name_of(account));
    Ok(page(200, host(office), &title, html))
}

/// What a session's app is called: the host of its id, the one part of it
/// that its maker could not choose freely.
fn called(session: &OauthSession) -> &str {
    match ClientId::parse(&session.client_id) {
        Ok(ClientId::Discoverable(document)) => document.host(),
        _ => "Something on one of your devices",
    }
}

/// Writes one session, of the account whose DID this is. It is read from the
/// store as this is called and gone after, so all that is kept of it is what
/// is written here.
fn entry(html: &mut Html, session: &OauthSession, me: &str) {
    let who = called(session);
    let (signed_in, renewed) = (day(session.created), day(session.refreshed));
    html.put("<li><h2>")
        .say(who)
        .put("</h2><p class=\"soft\"><code>")
        .say(&cut(&session.client_id, ID_SHOWN))
        .put("</code></p><p>Signed in on ")
        .say(&signed_in);
    if signed_in != renewed {
        html.put(", last renewed on ").say(&renewed);
    }
    html.put(".</p>");
    // What it was not given is no part of what it can do.
    let scopes: Vec<Scope<'_>> = session
        .scope
        .split(' ')
        .map(Scope::parse)
        .filter(|scope| match scope {
            Scope::Unknown(_) | Scope::Include(_) => false,
            Scope::Space(space) => space.gives(),
            _ => true,
        })
        .collect();
    html.put("<ul>");
    for group in describe(&scopes, Some(me)) {
        html.put("<li>").put(group.heading).put("</li>");
    }
    html.put("</ul><details><summary>What it asked for</summary><p><code>")
        .say(&cut(&session.asked, SCOPES_SHOWN))
        .put("</code></p>");
    if session.asked != session.scope {
        html.put("<p>Which came to:</p><p><code>")
            .say(&cut(&session.scope, SCOPES_SHOWN))
            .put("</code></p>");
    }
    html.put("</details><p><button name=\"end\" value=\"")
        .say(&SessionId::from_bytes(session.id).to_string())
        .put("\" aria-label=\"Sign out of ")
        .say(who)
        .put(", signed in on ")
        .say(&signed_in)
        .put("\">Sign out</button></p></li>");
}

/// The day of a time in microseconds, by UTC, such as `22 Dec 2026`. Its
/// parts stay on one line.
fn day(micros: u64) -> String {
    let mut date = Vec::new();
    solarpds_http::http_date(micros / 1_000_000, &mut date);
    let day = date.get(5..16).unwrap_or_default();
    String::from_utf8_lossy(day).replace(' ', "\u{a0}")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::oauth::Memory;
    use crate::oauth::unix_micros;
    use crate::respond::{App, Config};
    use solarpds_repo::{Curve, SigningKey};
    use solarpds_store::{Approved, NewSession};
    use std::sync::Mutex;

    #[test]
    fn what_is_remembered_of_a_session_goes_when_its_own_account_ends_it_and_not_before() {
        let dir = std::env::temp_dir().join(format!("solarpds-{}-pages-end", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("s.db")).unwrap();
        let now = unix_micros();
        let [owner, other] = ["did:web:owner.test", "did:web:other.test"].map(|did| {
            let key = SigningKey::from_bytes(Curve::K256, &[1; 32]).unwrap();
            store.create_account(did, &key, now).unwrap();
            store.account(did).unwrap().unwrap()
        });
        let password = store.set_account_password(&owner, false, now).unwrap();
        let hash = store.check_account_password(&owner, &password).unwrap();
        let new = NewSession {
            client_id: "https://app.example.com/client.json",
            client_key: None,
            dpop_jkt: None,
            asked: "atproto",
            scope: "atproto",
            redirect_uri: "https://app.example.com/cb",
            challenge: &"x".repeat(43),
            refreshes: true,
            expires: now + 1_000_000_000,
        };
        let made = store.approve(&owner, &hash.unwrap(), &new, now).unwrap();
        let Approved::Made(id) = made else {
            panic!("{made:?}");
        };
        let id = SessionId::from_bytes(id);
        let memory = Memory::new("pds.test", &[1; 32], &[2; 32]);
        let hostname = "pds.test".to_owned();
        let app = Mutex::new(App::new(store, Config { hostname }).unwrap());
        let office = Office::new(&app, &memory);

        memory.seen(&id, 2);
        for (account, known) in [(&other, 2), (&owner, 0)] {
            let app = office.app();
            let done = ended(office, app.store(), account, &id.to_string());
            assert!(done.is_ok_and(|says| says.is_some()));
            assert_eq!(hold(&memory.seen).recall(&id, 0).seen, known);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The list's own form carries a ticket in place of the password, so that
    /// ending a second app does not take it again. Ten minutes on it does.
    #[test]
    fn the_password_is_asked_for_again_after_ten_minutes() {
        let dir = std::env::temp_dir().join(format!("solarpds-{}-pages-ten", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("s.db")).unwrap();
        let (did, now) = ("did:web:owner.test", unix_micros());
        let key = SigningKey::from_bytes(Curve::K256, &[1; 32]).unwrap();
        store.create_account(did, &key, now).unwrap();
        let account = store.account(did).unwrap().unwrap();
        let password = store.set_account_password(&account, false, now).unwrap();
        let hostname = "pds.test".to_owned();
        let app = Mutex::new(App::new(store, Config { hostname }).unwrap());
        let mut memory = Memory::new("pds.test", &[1; 32], &[2; 32]);
        let call = Call {
            route: crate::oauth::Route::Account,
            method: crate::oauth::Method::Post,
            query: None,
            content_type: Some("application/x-www-form-urlencoded".into()),
            proofs: crate::oauth::Proofs::None,
            origin: None,
            fetch_site: None,
            from: None,
        };
        let send = |memory: &Memory, with: &str| {
            let body = format!("handle={did}&{with}");
            let answer = sessions(Office::new(&app, memory), &call, body.as_bytes());
            let crate::respond::Body::Bytes(page) = answer.body else {
                panic!("a page that is not bytes");
            };
            (answer.status, String::from_utf8(page).unwrap())
        };
        let (status, page) = send(&memory, &format!("password={password}"));
        assert_eq!(status, 200, "{page}");
        let ticket = page.split_once("name=\"ticket\" value=\"").unwrap().1;
        let ticket = format!("ticket={}", ticket.split_once('"').unwrap().0);
        memory.pass(std::time::Duration::from_secs(9 * 60));
        assert_eq!(send(&memory, &ticket).0, 200);
        memory.pass(std::time::Duration::from_secs(2 * 60));
        let (status, page) = send(&memory, &ticket);
        assert_eq!(status, 400, "{page}");
        assert!(page.contains("It is over ten minutes"), "{page}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_day_is_written_as_people_write_one() {
        assert_eq!(day(1_798_000_000_000_000), "23\u{a0}Dec\u{a0}2026");
        assert_eq!(day(0), "01\u{a0}Jan\u{a0}1970");
    }
}
