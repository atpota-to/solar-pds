//! The app passwords of an account: which there are, taking one away, and making one.
//!
//! An app password is for an app that asks for a password itself, and is good until it is
//! taken away. So making one takes the account password each time. The ticket that stands
//! for that on the other pages is not enough: whoever finds one of them open could give
//! themselves a way in that stays.
//!
//! If the password is wrong, the answer has the fields again and nothing of the account.
//! Whoever sent it has shown nothing yet.

use super::apps::signed_in;
use super::html::{Html, crumbs, day};
use super::places::{Age, Let, Place, by_password, enter, go, is_theirs};
use super::{
    Field, Stop, Wrong, anybodys, field, form, garbled, name_of, named, theirs, tidy, who_fields,
    wrong_first,
};
use crate::oauth::{Call, Office, unix_micros};
use crate::respond::{Response, log};
use solarpds_store::{Error, MAX_APP_PASSWORDS, Store};
use solarpds_syntax::is_unseen;

/// Its address.
const HERE: &str = "/account/passwords";
/// How long a name may be, in characters, as the store has it.
const MOST_NAME: usize = 64;
/// What is said where there are [`MAX_APP_PASSWORDS`] already.
const TOO_MANY: &str = "This account has 100, and that is the most. Revoke one first.";
/// What is said first when none was made.
const NONE_MADE: &str = "No app password was made.";

/// Shows them, once it has taken away or made what it was asked to.
pub(in crate::oauth) fn passwords(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let answered = || {
        let form = form(office, call, body)?;
        let new = solarpds_http::single(form, "new").map_err(|_| garbled())?;
        let app = office.app();
        let store = app.store();
        if let Some(name) = new {
            return make(office, store, form, &name);
        }
        let who = match enter(office, store, form, Place::Passwords, Age::TenMinutes)? {
            Ok(who) => who,
            Err(asks) => return Ok(asks),
        };
        let mut top = Html::new();
        let made = field(form, "revoke")?;
        if !made.is_empty() {
            // By the time it was made, since a name may have what nobody can type.
            let made = made.parse().map_err(|_| garbled())?;
            match store.revoke_app_password_made(&who.account, made)? {
                Some(name) => top.fill(
                    "<p class=\"care\" role=\"status\">\u{1} is revoked, and what it had open is ended.</p>",
                    &[&name],
                ),
                None => top.put(
                    "<p class=\"care\" role=\"status\">That app password was revoked already.</p>",
                ),
            };
        }
        list(office, store, &who, (200, top), (&New::default(), None))
    };
    answered().unwrap_or_else(|stop: Stop| stop.page(office))
}

/// Makes one, if the account password came with the name, and shows it. This is the only
/// time that anybody sees it.
fn make(office: Office<'_>, store: &Store, form: &str, name: &str) -> Result<Response, Stop> {
    let name: String = name.chars().filter(|&c| !is_unseen(c)).collect();
    let name: String = name.trim().chars().take(MOST_NAME).collect();
    let handle = tidy(&field(form, "handle")?);
    // Whoever has the ticket had a code when they signed in.
    let ticket = field(form, "ticket")?;
    let is_theirs = match named(store, &handle)? {
        Some(account) => is_theirs(office, store, &account, &ticket, Age::TenMinutes)?,
        None => false,
    };
    let codes_in = (!is_theirs).then_some(form);
    let messages = !field(form, "messages")?.is_empty();
    let new = New {
        name: &name,
        messages,
    };
    let who = match by_password(office, store, &handle, &field(form, "password")?, codes_in)? {
        Ok(who) => who,
        Err(wrong) => return again(office, store, &handle, &new, &wrong),
    };
    let password = match store.create_app_password(&who.account, &name, messages, unix_micros()) {
        Ok(password) => password,
        Err(Error::TooMany) => {
            let mut top = Html::new();
            top.fill(
                "<p class=\"bad\" role=\"alert\"><strong>\u{1}</strong> \u{1}</p>",
                &[NONE_MADE, TOO_MANY],
            );
            return list(office, store, &who, (400, top), (&New::default(), None));
        }
        Err(problem) => {
            // The same goes for a button that was pressed twice. The browser shows the second
            // answer, and the first had the password.
            let is_second = matches!(problem, Error::NameTaken(_));
            let says = match problem {
                Error::NameTaken(name) => {
                    format!("There is one called {name} already. Give this one another name.")
                }
                Error::BadName => "Type a name for it, so that you know it again.".into(),
                other => return Err(other.into()),
            };
            let wrong = Wrong::new(Field::New, says);
            let mut top = Html::new();
            if is_second {
                wrong_first(&mut top, Some("No second one was made."), Some(&wrong));
                top.put("<p>If you have just made it and did not see its password, revoke it and make it again.</p>");
            } else {
                wrong_first(&mut top, Some(NONE_MADE), Some(&wrong));
            }
            return list(office, store, &who, (400, top), (&new, Some(&wrong)));
        }
    };
    log(format_args!("{}", noted(&name, &who.account.did)));
    let mut html = Html::new();
    crumbs(&mut html, &office.memory.origin, "app passwords");
    html.fill(
        "<h1>\u{1}</h1><p>Your new app password. Type it into the app, or copy it:</p><p class=\"care\"><b class=\"n\">\u{1}</b></p><p><strong>It is shown this once.</strong> This server keeps only what it needs to know it again, so if it is lost, revoke it and make another.</p>",
        &[&name, &password],
    );
    html.put(if messages {
        "<p>An app that has it can read your private messages and send some in your name.</p>"
    } else {
        "<p>It does what most apps need, and cannot read private messages.</p>"
    });
    go(&mut html, HERE, &who, |html| {
        html.put("<p><button class=\"b\">Done, back to App passwords</button></p>");
    });
    theirs(office, store, &who, 200, &title(&who), HERE, html)
}

/// What the log is told of one that was made: whoever runs the server can see there that
/// one was, if somebody else has a password. Nothing in the name can end the line.
fn noted(name: &str, did: &str) -> String {
    format!("an app password called {name:?} was made for {did}, on its page")
}

/// What the browser calls the page.
fn title(who: &Let) -> String {
    format!("App passwords of {}", name_of(&who.account))
}

/// What was typed for a new one.
#[derive(Default)]
struct New<'a> {
    name: &'a str,
    /// Whether it is to read private messages.
    messages: bool,
}

/// The page with all of them. `top` is the status and what is said at its head, and `new`
/// what was typed for one that was not made, and why it was not.
fn list(
    office: Office<'_>,
    store: &Store,
    who: &Let,
    (status, mut html): (u16, Html),
    (new, wrong): (&New<'_>, Option<&Wrong>),
) -> Result<Response, Stop> {
    let account = &who.account;
    let all = store.app_passwords(account)?;
    let sessions = store.app_password_sessions(account, unix_micros())?;
    crumbs(&mut html, &office.memory.origin, "app passwords");
    html.put("<h1>App passwords</h1><p>For apps that ask for a password themselves. Each is sixteen letters and numbers, shown once. Revoking one ends every session it opened, at once.</p>");
    // One form with a button for each, as on the page of apps.
    go(&mut html, HERE, who, |html| {
        if all.is_empty() {
            html.put("<p>None.</p>");
            return;
        }
        html.put("<ul class=\"f g\">");
        // The newest first: it is the one that somebody has come for.
        for one in all.iter().rev() {
            html.fill(
                "<li><b>\u{1}</b><span>Made on \u{1}. ",
                &[&one.name, &day(one.created)],
            );
            match sessions.iter().find(|open| open.name == one.name) {
                Some(open) => signed_in(html, open),
                None => {
                    html.put("Not signed in.");
                }
            }
            if one.privileged {
                html.put(" It can read private messages.");
            }
            html.fill(
                "</span><button name=\"revoke\" value=\"\u{1}\" aria-label=\"Revoke \u{1}\">Revoke</button></li>",
                &[&one.created.to_string(), &one.name],
            );
        }
        html.put("</ul>");
    });
    html.put("<h2>A new one</h2>");
    if all.len() < MAX_APP_PASSWORDS as usize {
        fields(
            &mut html,
            name_of(account),
            Some(&who.ticket),
            false,
            new,
            wrong,
        );
    } else {
        html.put("<p>").put(TOO_MANY).put("</p>");
    }
    let mut title = title(who);
    if status != 200 {
        title.insert_str(0, "Problem: ");
    }
    theirs(office, store, who, status, &title, HERE, html)
}

/// The page that asks for the password of whoever wanted to make one. It has what they
/// sent, and nothing else.
fn again(
    office: Office<'_>,
    store: &Store,
    handle: &str,
    new: &New<'_>,
    wrong: &Wrong,
) -> Result<Response, Stop> {
    let origin = &office.memory.origin;
    let mut html = Html::new();
    wrong_first(&mut html, Some(NONE_MADE), Some(wrong));
    crumbs(&mut html, origin, "app passwords");
    html.put("<h1>Make an app password</h1>");
    fields(
        &mut html,
        handle,
        None,
        store.any_codes()?,
        new,
        Some(wrong),
    );
    let title = "Problem: Make an app password";
    let power = store.power().ok();
    Ok(anybodys(origin, power.as_ref(), 400, title, "", html))
}

/// Writes the form that makes one. `ticket` is of whoever has signed in, and `codes` is
/// whether to ask for one from an authenticator app.
fn fields(
    html: &mut Html,
    handle: &str,
    ticket: Option<&str>,
    codes: bool,
    new: &New<'_>,
    wrong: Option<&Wrong>,
) {
    html.fill("<form method=\"post\" action=\"\u{1}\">", &[HERE]);
    if let Some(ticket) = ticket {
        html.fill(
            "<input type=\"hidden\" name=\"ticket\" value=\"\u{1}\">",
            &[ticket],
        );
    }
    html.put("<label for=\"new\">Name of the app</label>");
    let wrong_name = super::say_wrong(html, Field::New, wrong);
    html.fill(
        "<input id=\"new\" name=\"new\" maxlength=\"64\" autocomplete=\"off\" required value=\"\u{1}\"",
        &[new.name],
    )
    .put(wrong_name)
    .put("><label class=\"k\"><input type=\"checkbox\" name=\"messages\" value=\"yes\"")
    .put(if new.messages { " checked" } else { "" })
    .put(">Let it read and send private messages</label>");
    // It is for the account whose page this is. If there is none by that name after all,
    // it can be put right.
    let is_known = wrong.is_none_or(|wrong| wrong.at != Field::Handle);
    who_fields(html, handle, is_known.then_some(""), codes, wrong);
    html.put("<p class=\"soft\">Typed again, since an app password is a way in that stays.</p><p><button class=\"go\">Make an app password</button></p></form>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_end_the_line_in_the_log_or_start_another() {
        let line = noted("a\"b\nsolarpds: \u{1b}[2J", "did:web:ada.test");
        assert!(!line.chars().any(char::is_control), "{line}");
        assert_eq!(
            line,
            "an app password called \"a\\\"b\\nsolarpds: \\u{1b}[2J\" was made for \
             did:web:ada.test, on its page"
        );
    }

    #[test]
    fn how_many_there_may_be_is_said_as_the_store_has_it() {
        let says = format!("This account has {MAX_APP_PASSWORDS},");
        assert!(TOO_MANY.starts_with(&says), "{TOO_MANY}");
    }
}
