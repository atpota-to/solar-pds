//! The apps that can use an account: those its owner let in, with a button that ends each,
//! and those that came in with an app password.

use super::html::{Html, crumbs, cut, day};
use super::places::{Age, Let, Place, go, visit};
use super::power::{Said, tell};
use super::{Stop, field, name_of, theirs};
use crate::oauth::{Call, Office, hold, unix_micros};
use crate::respond::Response;
use crate::respond::procedure::REFRESH_SECS;
use solarpds_oauth::client::ClientId;
use solarpds_oauth::scope::Scope;
use solarpds_oauth::scope::words::describe;
use solarpds_oauth::tokens::SessionId;
use solarpds_store::{Account, OauthSession, PasswordSessions, Store};

/// Its address.
const HERE: &str = "/account/apps";
/// How much of an app's id is shown, in characters. There may be 200 apps on
/// the page, and the id of one under development can be 8 KiB.
const ID_SHOWN: usize = 200;
/// How much of each list of scopes is shown, in characters. The command
/// line has all of it, and one can be 32 KiB.
const SCOPES_SHOWN: usize = 400;

/// Shows the list, once it has ended what it was asked to.
pub(in crate::oauth) fn sessions(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let place = (Place::Apps, Age::TenMinutes);
    visit(office, call, body, place, &|store, form, who| {
        let done = ended(office, store, &who.account, &field(form, "end")?)?;
        list(office, store, who, done.as_deref())
    })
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
        // What came in with an app password goes on, and whoever has lost a phone has to know.
        let more = if store
            .app_password_sessions(account, unix_micros())?
            .is_empty()
        {
            ""
        } else {
            " What signed in with an app password is not: revoke the app password to end that."
        };
        return Ok(Some(format!("Every app you let in is signed out.{more}")));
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

/// The page with the list. `done` is what was just done from it.
fn list(
    office: Office<'_>,
    store: &Store,
    who: &Let,
    done: Option<&str>,
) -> Result<Response, Stop> {
    let account = &who.account;
    let mut html = Html::new();
    if let Some(done) = done {
        html.fill("<p class=\"care\" role=\"status\">\u{1}</p>", &[done]);
    }
    crumbs(&mut html, &office.memory.origin, "apps");
    html.put("<h1>Apps</h1><p>Apps you let in on this server. Signing one out ends it at once. To use it again, you let it in again.</p>");
    let time = office.memory.time(store)?;
    // One form with a button for each: whichever is pressed is the only one
    // that is sent.
    go(&mut html, HERE, who, |html| {
        let mut count = 0usize;
        store.list_oauth_sessions(account, time, |session| {
            if count == 0 {
                html.put("<ul class=\"f\">");
            }
            count += 1;
            entry(html, session, &account.did);
        })?;
        html.put(if count == 0 { "<p>None.</p>" } else { "</ul>" });
        if count > 1 {
            html.put("<p><button class=\"b\" name=\"end\" value=\"all\">Sign out of all of them</button></p>");
        }
        Ok::<(), Stop>(())
    })?;
    html.put("<h2>With an app password</h2><p>This server knows these only by the name you gave the app password.</p>");
    let phones = store.app_password_sessions(account, unix_micros())?;
    if phones.is_empty() {
        html.put("<p>None.</p>");
    } else {
        html.put("<ul class=\"f g\">");
        for open in &phones {
            html.fill("<li><b>\u{1}</b><span>", &[&open.name]);
            signed_in(&mut html, open);
            html.put("</span></li>");
        }
        html.put("</ul><p><button form=\"f\" formaction=\"/account/passwords\">To end these, revoke the app password</button></p>");
    }
    let title = format!("Apps signed in to {}", name_of(account));
    theirs(office, store, who, 200, &title, HERE, html)
}

/// Writes how many are signed in with an app password, and when the last of them was heard
/// of: whatever is signed in comes for a new token every few hours that it is used, and
/// that is good for as long from then on.
pub(super) fn signed_in(html: &mut Html, open: &PasswordSessions) {
    let often = match open.sessions {
        1 => "once",
        2 => "twice",
        more => &format!("{more} times"),
    };
    let renewed = open.expires.saturating_sub(REFRESH_SECS * 1_000_000);
    html.fill(
        "Signed in \u{1}, last renewed on \u{1}.",
        &[often, &day(renewed)],
    );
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
    // With the time of day: the same app may have come in twice on one, and only one of the
    // two is on the phone that was lost.
    let secs = i64::try_from(session.created / 1_000_000).unwrap_or(0);
    let at = [Said::Text(&signed_in), Said::Clock(secs)];
    html.put("<li><h2>")
        .say(who)
        .put("</h2><p class=\"soft\"><code>")
        .say(&cut(&session.client_id, ID_SHOWN))
        .put("</code></p>");
    tell(html, "<p>Signed in on \u{1}, \u{1} UTC", &at);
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
    html.put("</details><button name=\"end\" value=\"")
        .say(&SessionId::from_bytes(session.id).to_string())
        .put("\" aria-label=\"Sign out of ")
        .say(who);
    let says = ", signed in on \u{1}, \u{1} UTC\">Sign out</button></li>";
    tell(html, says, &at);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::oauth::Memory;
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
}
