//! What a person sees: the page that asks whether an app may use their
//! account, and the places where they look after it.
//!
//! There is no script, no cookie and nothing kept between one page and the
//! next: what a form needs to know again is in the form. Every approval
//! takes the account's password, and that password works on these pages and
//! nowhere else.
//!
//! - [`asking`] is the page that asks.
//! - [`places`] is how someone gets in and goes about, and the places are
//!   [`account`], [`apps`], the list of the apps they let in, [`passwords`], for the
//!   apps that ask for a password themselves, and [`settings`], where the account is
//!   changed.
//! - [`codes`] is what a sign-in takes besides the password, for whoever has switched that
//!   on, and [`qr`] draws the key for it.
//! - [`power`] is what is shown of the battery and the panel, and [`the_box`] of the
//!   machine and the server, to the owner of the box. How full the battery is, is in the
//!   bar for everybody.
//! - [`door`] is what anybody sees who opens the server's address.
//! - [`own`](mod@own) is a page of somebody's own with their posts, for anybody, if they have
//!   switched it on, and [`post`] is what is shown of a post.
//! - [`html`] is what all of them are made of.
//!
//! What goes wrong is told on a page too. An app is sent an error only once
//! the request has been opened and its address found on the app's own list:
//! until then there is nobody to trust with one.

mod account;
mod apps;
mod asking;
mod codes;
mod door;
mod html;
mod own;
mod passwords;
mod places;
mod post;
mod power;
mod qr;
mod settings;
mod the_box;

pub(super) use account::account;
pub(super) use apps::sessions;
pub(super) use asking::{ask, decide};
pub(super) use codes::Tries;
pub(crate) use door::{front_door, not_found};
pub(crate) use own::own;
pub(super) use passwords::passwords;
pub(super) use places::{Place, ask_who};
pub(super) use power::power;
pub(super) use settings::settings;
pub(super) use the_box::the_box;

use super::{Call, Fault, Office, unix_micros};
use crate::identity::elsewhere;
use crate::respond::{App, Response};
use html::{Frame, Html, Who, cut, page};
use places::Let;
use solarpds_oauth::params::BodyKind;
use solarpds_store::{Account, PasswordShape, Power, Store, password_shape};
use solarpds_syntax::is_unseen;
use std::borrow::Cow;

/// The most of a handle or a DID that is looked at, in characters. No DID is
/// longer.
const MAX_NAME: usize = 2048;

/// A page that says why there is not the page that was wanted. It is handed on from one
/// function to the next, so what it says is behind one pointer.
struct Stop(Box<Says>);

/// What such a page says.
struct Says {
    /// The status it is answered with.
    status: u16,
    /// What has happened, in a few words.
    title: &'static str,
    /// The rest of it, in paragraphs.
    says: Vec<Cow<'static, str>>,
    /// Where to go on this server, if that may help, and what is there.
    link: Option<(String, &'static str)>,
}

impl Stop {
    /// A page with this status and title, which says one thing.
    fn new(status: u16, title: &'static str, says: &'static str) -> Stop {
        Stop(Box::new(Says {
            status,
            title,
            says: vec![says.into()],
            link: None,
        }))
    }

    /// Something went wrong here, whatever was asked.
    fn ours() -> Stop {
        Stop::new(
            500,
            "Something went wrong here",
            "This server could not do that, and its log says why. Load this page again to try \
             once more.",
        )
    }

    /// The page itself. It takes the store for a moment, so nobody calls this who has it
    /// in hand: they would wait for themselves.
    fn page(self, office: Office<'_>) -> Response {
        let Says {
            status,
            title,
            says,
            link,
        } = *self.0;
        let mut main = Html::new();
        main.put("<h1>").say(title).put("</h1>");
        for says in &says {
            main.put("<p>").say(says).put("</p>");
        }
        if let Some((to, what)) = &link {
            main.put("<p><a href=\"")
                .say(to)
                .put("\">")
                .put(what)
                .put("</a></p>");
        }
        // Where the store could not answer just now it is not asked again, which could
        // take as long as it did the first time. The page has no state then.
        let power = (status < 500)
            .then(|| office.app().store().power().ok())
            .flatten();
        let title = format!("Problem: {title}");
        let origin = &office.memory.origin;
        anybodys(origin, power.as_ref(), status, &title, "", main)
    }
}

impl From<solarpds_store::Error> for Stop {
    fn from(error: solarpds_store::Error) -> Stop {
        if error.is_busy() {
            // Another program has it, such as an import from the command
            // line, which ends.
            return Stop::new(
                503,
                "Not just now",
                "Another program is using this server's store. Nothing was changed: wait a minute \
                 and load this page again.",
            );
        }
        // Only for the log, which this writes to.
        let _ = Fault::from(error);
        Stop::ours()
    }
}

/// A page that anybody may see, in its frame: of an account it has at most a link to the page
/// that its owner has switched on, and of the box its state and how full its battery is.
/// `power` is both, as the store has them, if they could be read.
/// `here` is the address of the place that the page is, if it is one.
///
/// It takes the server's address and not the [`Office`], since the front door is drawn
/// with the store in hand.
fn anybodys(
    origin: &str,
    power: Option<&Power>,
    status: u16,
    title: &str,
    here: &'static str,
    main: Html,
) -> Response {
    let frame = Frame {
        origin,
        title,
        here,
        power,
        ahead: crate::clock::is_ahead(),
        who: Who::Nobody,
        now: &power::Now::at(unix_micros()),
        places: true,
        feed: None,
    };
    page(status, &frame, main)
}

/// A page of somebody's own that anybody may see, in its frame. `feed` is the address of the feed
/// that goes with it.
fn anybodys_own(app: &App, title: &str, feed: &str, main: Html) -> Response {
    let power = app.store().power().ok();
    let frame = Frame {
        origin: &app.oauth().origin,
        title,
        here: "",
        power: power.as_ref(),
        ahead: crate::clock::is_ahead(),
        who: Who::Nobody,
        now: &power::Now::at(unix_micros()),
        places: true,
        feed: Some(feed),
    };
    page(200, &frame, main)
}

/// A page for somebody who has signed in, in its frame, which has today's figures if they are the owner
/// of the box.
fn theirs(
    office: Office<'_>,
    store: &Store,
    who: &Let,
    status: u16,
    title: &str,
    here: &'static str,
    main: Html,
) -> Result<Response, Stop> {
    let span = if who.owner {
        power::Span::Today
    } else {
        power::Span::None
    };
    let frame = Frame {
        origin: &office.memory.origin,
        title,
        here,
        power: Some(&store.power()?),
        ahead: crate::clock::is_ahead(),
        who: Who::Account(who),
        now: &power::read(store, unix_micros(), span)?,
        places: true,
        feed: None,
    };
    Ok(page(status, &frame, main))
}

/// The name of the server that is at `origin`.
fn host_of(origin: &str) -> &str {
    origin.strip_prefix("https://").unwrap_or(origin)
}

/// How an account is, in a few words without a full stop, and whether there is any use in
/// switching it on or off here.
fn how_it_is(
    store: &Store,
    did: &str,
    is_active: bool,
    here: &str,
) -> Result<(String, bool), solarpds_store::Error> {
    if is_active {
        // As while a tool copies it to another server.
        let no = store.no_writes(did, unix_micros())?;
        let but = no.map(|why| format!("Active, but {why}"));
        return Ok((but.unwrap_or_else(|| "Active".to_owned()), true));
    }
    Ok(match elsewhere(store, did, here)? {
        Some(there) => (there, false),
        None => ("Switched off".to_owned(), true),
    })
}

/// Refuses a form that another site sent.
///
/// It would do that site no good without the password, and is refused all the
/// same. A browser that says how the page a form was on stands to this
/// server is believed, since no page can make it say otherwise. It may hide
/// that page's origin behind `null` and still say that it was this server's:
/// all it takes is an extension, or a proxy in front, that puts a stricter
/// `Referrer-Policy` in the place of the page's own. Where the browser does
/// not say, `null` is what a page made to hide where it is from would send.
fn own_form(office: Office<'_>, call: &Call) -> Result<(), Stop> {
    let origin = call.origin.as_deref();
    let ours = origin.is_none_or(|origin| origin == office.memory.origin);
    let fine = match call.fetch_site.as_deref() {
        Some(site) => site == "same-origin" && (ours || origin == Some("null")),
        None => ours,
    };
    if fine {
        Ok(())
    } else {
        Err(Stop::new(
            403,
            "That did not come from this server",
            "Another page sent it here, and nothing was done with it. If you were letting an app \
             in, go back to the app and start again.",
        ))
    }
}

/// The form in a request's body, still encoded.
fn form<'a>(office: Office<'_>, call: &Call, body: &'a [u8]) -> Result<&'a str, Stop> {
    own_form(office, call)?;
    let kind = call.content_type.as_deref().and_then(BodyKind::of);
    std::str::from_utf8(body)
        .ok()
        .filter(|_| kind == Some(BodyKind::Form))
        .ok_or_else(garbled)
}

/// What a query or a form has under this name, which is nothing if it is not
/// there. Under two it could be read two ways, and is refused.
///
/// This is not [`solarpds_oauth::params::Params`], which takes no value over
/// 8 KiB: a request can be longer.
fn field<'a>(form: &'a str, name: &str) -> Result<Cow<'a, str>, Stop> {
    solarpds_http::single(form, name)
        .map(Option::unwrap_or_default)
        .map_err(|_| garbled())
}

/// What is said of an address or a form that cannot be read.
fn garbled() -> Stop {
    Stop::new(
        400,
        "Part of this request is missing",
        "Something in it was lost or changed on the way here. Go back to the app and start again.",
    )
}

/// What someone typed or pasted for a handle, as handles are kept: in lower
/// case, without the `@` people write before one, and without the spaces and
/// the invisible characters that come along when one is copied from some
/// apps. A DID stays as it is, since two may differ in nothing but case.
///
/// Handles and DIDs are ASCII. A letter that is not is left where it is, so
/// that the page can say back what it was that no account is called.
fn tidy(typed: &str) -> String {
    let name: String = typed
        .chars()
        .filter(|&c| !c.is_whitespace() && !is_unseen(c))
        .take(MAX_NAME)
        .collect();
    let name = name.strip_prefix(['@', '\u{ff20}']).unwrap_or(&name);
    if name.starts_with("did:") {
        name.to_owned()
    } else {
        name.to_ascii_lowercase()
    }
}

/// The account here that a handle or a DID names.
fn named(store: &Store, name: &str) -> Result<Option<Account>, solarpds_store::Error> {
    if name.starts_with("did:") {
        store.account(name)
    } else {
        store.account_by_handle(name)
    }
}

/// What an account is called: its handle, or its DID if it has none yet.
fn name_of(account: &Account) -> &str {
    account.handle.as_deref().unwrap_or(&account.did)
}

/// The name of the only account here, if there is only one: whoever is on
/// this page is most likely its owner. It is no secret, since anyone may ask
/// a server for its accounts.
fn only_account(store: &Store) -> Result<Option<Account>, solarpds_store::Error> {
    let mut accounts = store.accounts_page(None, 2)?;
    Ok(accounts.pop().filter(|_| accounts.is_empty()))
}

/// A field that someone fills in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    /// The name of a new app password.
    New,
    /// The handle.
    Handle,
    /// The password.
    Password,
    /// The code from an authenticator app.
    Code,
}

/// What was wrong with what someone typed, for them to put right.
struct Wrong {
    /// Where.
    at: Field,
    /// How.
    says: Cow<'static, str>,
}

impl Wrong {
    /// This is wrong with this field.
    fn new(at: Field, says: impl Into<Cow<'static, str>>) -> Wrong {
        Wrong {
            at,
            says: says.into(),
        }
    }
}

/// Finds the account called `name` and checks its password. What comes back
/// with the account is what the store keeps of that password now.
///
/// Whether there is such an account is said plainly, since anyone may ask
/// that. So is what kind of password was given where another is wanted: most
/// people who are here have at least two, and may never have seen this one.
fn check(
    store: &Store,
    name: &str,
    password: &str,
) -> Result<Result<(Account, [u8; 32]), Wrong>, solarpds_store::Error> {
    if name.is_empty() {
        return Ok(Err(Wrong::new(Field::Handle, "Type your handle.")));
    }
    let Some(account) = named(store, name)? else {
        return Ok(Err(Wrong::new(
            Field::Handle,
            format!("This server has no account called {}.", cut(name, 100)),
        )));
    };
    let wrong = |says: &'static str| Ok(Err(Wrong::new(Field::Password, says)));
    if password.is_empty() {
        return wrong("Type the account password.");
    }
    if let Some(hash) = store.check_account_password(&account, password)? {
        return Ok(Ok((account, hash)));
    }
    if store.account_password_hash(&account)?.is_none() {
        // One that has moved away has none any more.
        if store.account_status(&account)?.is_some() {
            return wrong(
                "This account is not active on this server, and has no password here. If it has \
                 moved, sign in where it lives now. If not, whoever runs this server can make a \
                 password, with the command solarpds password.",
            );
        }
        return wrong(
            "This account has no account password yet. Whoever runs this server can make one, \
             with the command solarpds password.",
        );
    }
    wrong(match password_shape(password) {
        Some(PasswordShape::App) => {
            "That is an app password, which is for apps that ask for a password themselves. This \
             page needs the account password, which has four groups of five letters and numbers."
        }
        _ => {
            "That is not this account's password. The account password has four groups of five \
             letters and numbers, with a hyphen between them."
        }
    })
}

/// Writes the fields that say who someone is, with one for a code if `codes`. `fixed` is for
/// an account that was settled before they came here, and what there is to say of that.
/// The handle is there to be seen all the same, before the password: it is what
/// a password manager goes by.
fn who_fields(
    html: &mut Html,
    name: &str,
    fixed: Option<&'static str>,
    codes: bool,
    wrong: Option<&Wrong>,
) {
    html.put("<label for=\"handle\">Your handle</label>");
    let wrong_handle = say_wrong(html, Field::Handle, wrong);
    html.put("<input id=\"handle\" name=\"handle\" autocomplete=\"username\" autocapitalize=\"none\" autocorrect=\"off\" spellcheck=\"false\" required value=\"")
        .say(name)
        .put("\"")
        .put(wrong_handle)
        .put(if fixed.is_some() { " readonly" } else { "" })
        .put(">")
        .put(fixed.unwrap_or_default());
    html.put("<label for=\"password\">Account password</label>");
    let wrong_password = say_wrong(html, Field::Password, wrong);
    html.put("<input id=\"password\" name=\"password\" type=\"password\" autocomplete=\"current-password\" required")
        .put(if wrong_password.is_empty() {
            " aria-describedby=\"which\""
        } else {
            wrong_password
        })
        .put("><p class=\"soft\" id=\"which\">Four groups of five letters and numbers. Whoever runs this server makes the first one, with <code>solarpds password</code>. Not an app password.</p>");
    if codes {
        codes::code_field(html, wrong);
    }
}

/// Writes what is wrong with a field, before the field itself, and returns
/// what the field has to say of it. A screen reader reads it with the field,
/// and the cursor is there: the page can be long, and its fields are at the
/// foot.
fn say_wrong(html: &mut Html, field: Field, wrong: Option<&Wrong>) -> &'static str {
    let Some(wrong) = wrong.filter(|wrong| wrong.at == field) else {
        return "";
    };
    html.put("<p class=\"bad\" id=\"wrong\">")
        .say(&wrong.says)
        .put("</p>");
    match field {
        Field::New | Field::Handle => " aria-invalid=\"true\" aria-describedby=\"wrong\" autofocus",
        Field::Password => " aria-invalid=\"true\" aria-describedby=\"wrong which\" autofocus",
        Field::Code => " aria-invalid=\"true\" aria-describedby=\"wrong codes\" autofocus",
    }
}

/// Writes what is wrong at the head of a page, with a way to the field. What was
/// not done for that is said first, unless nothing was to be done.
fn wrong_first(html: &mut Html, nothing_done: Option<&'static str>, wrong: Option<&Wrong>) {
    if let Some(wrong) = wrong {
        html.put("<p class=\"bad\" role=\"alert\">");
        if let Some(nothing_done) = nothing_done {
            html.put("<strong>").put(nothing_done).put("</strong> ");
        }
        html.say(&wrong.says).put(match wrong.at {
            Field::New => " <a href=\"#new\">Go to the name</a></p>",
            Field::Handle => " <a href=\"#handle\">Go to the handle</a></p>",
            Field::Password => " <a href=\"#password\">Go to the password</a></p>",
            Field::Code => " <a href=\"#code\">Go to the code</a></p>",
        });
    }
}

/// Answers a form that the store could not be had for.
pub(super) fn no_store(office: Office<'_>, why: solarpds_store::Error) -> Response {
    Stop::from(why).page(office)
}

/// Answers a form that was too large to read.
pub(super) fn too_large(office: Office<'_>) -> Response {
    Stop::new(
        413,
        "That is too much at once",
        "What was sent here is larger than any form of this server's. Go back to the app and \
         start again.",
    )
    .page(office)
}
