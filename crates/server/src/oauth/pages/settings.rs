//! What somebody can change of their account by themselves: its password, whether it is on,
//! its handle, the birth date, and for the owner of the box the line on the front page.
//!
//! Each change takes the account password again. The ticket that stands for it on the other
//! pages is not enough: whoever finds one of them open could take the account over.
//!
//! What is not here cannot be taken back, or needs something that no page has: deleting an
//! account, the keys of its DID, and bringing it here or away. That is done on the machine
//! this server is on.
//!
//! A new password is shown before it counts, and counts once it has been typed back. An
//! answer that is lost on its way then locks nobody out. Nothing is kept of it meanwhile:
//! it is worked out from the ticket of the page that shows it.

use super::html::{Html, crumbs};
use super::places::{Age, Let, Place, by_password, enter, go, sign_in};
use super::{
    Field, Stop, Wrong, check, field, form, garbled, host_of, how_it_is, name_of, say_wrong,
    theirs, tidy,
};
use crate::age::{self, Day};
use crate::identity::{
    Asked, End, Halt, Present, may_be_named, names, renamed, told, unended, web_address,
};
use crate::moving::{has_repo, settling_in};
use crate::oauth::{Call, Office, unix_micros};
use crate::respond::{Response, log};
use solarpds_repo::plc;
use solarpds_store::{Error, Settled, Store, USUAL_LINE, account_password};
use solarpds_syntax::Handle;
use std::time::{Duration, Instant};

/// Its address.
const HERE: &str = "/account/settings";

/// For how long others are asked whom a handle leads to, all in all.
const LOOKUP: Duration = Duration::from_secs(10);

/// What can be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    /// A new password is made and shown.
    Password,
    /// The new password has been typed back, and counts from now on.
    Count,
    /// The account is switched off.
    Off,
    /// It is switched on again.
    On,
    /// It has another handle.
    Handle,
    /// Its birth date.
    Born,
    /// The line on the front page.
    Line,
}

impl What {
    const ALL: [What; 7] = [
        What::Password,
        What::Count,
        What::Off,
        What::On,
        What::Handle,
        What::Born,
        What::Line,
    ];

    /// What a form calls it.
    fn name(self) -> &'static str {
        match self {
            What::Password => "password",
            What::Count => "count",
            What::Off => "off",
            What::On => "on",
            What::Handle => "handle",
            What::Born => "born",
            What::Line => "line",
        }
    }

    /// What the log says of an account that has done it.
    fn done(self) -> &'static str {
        match self {
            What::Password => "was shown a new password",
            What::Count => "has a new account password",
            What::Off => "was switched off",
            What::On => "was switched on",
            What::Handle => "has its handle as it was asked for",
            What::Born => "has another birth date, or none",
            What::Line => "changed the line on the front page",
        }
    }
}

/// Why something was not done, where that is said, and what had been typed there.
struct Refused<'a> {
    what: What,
    wrong: Wrong,
    typed: &'a str,
}

/// What came of a change.
enum Came {
    /// It was made, and this is said of it.
    Made(String),
    /// Nothing was changed, for this reason. It is about what was typed, unless the store or
    /// another server said no.
    Not(String),
    /// There is something else to show.
    Shown(Response),
}

/// Shows what can be changed, once it has changed what it was asked to.
pub(in crate::oauth) fn settings(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let answered = || {
        let form = form(office, call, body)?;
        let asked = field(form, "do")?;
        let what = What::ALL.into_iter().find(|what| what.name() == asked);
        if what.is_none() && !asked.is_empty() {
            return Err(garbled());
        }
        let typed = field(form, "new")?;
        let typed = typed.trim();
        let mut who = {
            let app = office.app();
            let store = app.store();
            if what == Some(What::Count)
                && check(store, &tidy(&field(form, "handle")?), typed)?.is_ok()
            {
                return Ok(counts_already(office, store, &field(form, "handle")?));
            }
            match enter(office, store, form, Place::Settings, Age::TenMinutes)? {
                Ok(who) => who,
                Err(asks) => return Ok(asks),
            }
        };
        let Some(what) = what else {
            return all(office, &who, 200, Html::new(), None);
        };
        // Whoever types back a new password was shown it for the old one.
        if what != What::Count {
            let password = field(form, "password")?;
            let app = office.app();
            match by_password(office, app.store(), &who.account.did, &password)? {
                Ok(shown) => who = shown,
                Err(wrong) => {
                    drop(app);
                    return not_done(office, &who, Refused { what, wrong, typed });
                }
            }
        }
        let keep = !field(form, "keep")?.is_empty();
        let start = &office.memory.start;
        let is_seen = start.was_shown(&field(form, "seen")?, &who.ticket, what.name());
        match change(office, &mut who, what, (typed, is_seen), keep)? {
            Came::Shown(page) => Ok(page),
            Came::Made(says) => {
                let mut top = Html::new();
                top.fill("<p class=\"care\" role=\"status\">\u{1}</p>", &[&says]);
                all(office, &who, 200, top, None)
            }
            Came::Not(why) => {
                let wrong = Wrong::new(Field::New, format!("{}.", unended(&why)));
                not_done(office, &who, Refused { what, wrong, typed })
            }
        }
    };
    answered().unwrap_or_else(|stop: Stop| stop.page(office))
}

/// Writes that nothing was done, and why, for the head of a page.
fn nothing_changed(html: &mut Html, wrong: &Wrong) {
    html.fill(
        "<p class=\"bad\" role=\"alert\"><strong>Nothing was changed.</strong> \u{1}</p>",
        &[&wrong.says],
    );
}

/// The page with why something was not done at its head and where it belongs.
fn not_done(office: Office<'_>, who: &Let, refused: Refused<'_>) -> Result<Response, Stop> {
    let mut top = Html::new();
    nothing_changed(&mut top, &refused.wrong);
    all(office, who, 400, top, Some(&refused))
}

/// What is said to whoever types a new password back that counts already: the button was
/// pressed twice, or the first answer was lost. They have shown no more than a password, so
/// they sign in with it as anywhere else.
fn counts_already(office: Office<'_>, store: &Store, handle: &str) -> Response {
    let mut top = Html::new();
    top.put(
        "<p class=\"care\" role=\"status\">The new password counts already. Sign in with it.</p>",
    );
    sign_in(office, store, Place::Settings, &tidy(handle), top, None)
}

/// Makes one change, or says why not. Whoever asked for it has shown that they may.
fn change(
    office: Office<'_>,
    who: &mut Box<Let>,
    what: What,
    (typed, is_seen): (&str, bool),
    keep: bool,
) -> Result<Came, Stop> {
    let did = who.account.did.clone();
    let came = match what {
        What::Password => return Ok(Came::Shown(proposed(office, who, keep, None)?)),
        What::Count => count(office, who, (typed, is_seen), keep)?,
        What::Off => {
            let app = office.app();
            let done = app.store().deactivate(&did, unix_micros());
            app.events().poke();
            said(done.map(|()| {
                "The account is switched off. Relays have been told, and no record can be written."
            }))?
        }
        What::On => switch_on(office, who)?,
        What::Handle => rename(office, who, typed)?,
        What::Born => born(office, who, typed)?,
        What::Line if who.owner => {
            let line = Some(typed).filter(|line| !line.is_empty());
            let done = office.app().store().set_front_line(line);
            match done {
                Err(Error::BadLine) => Came::Not(
                    "The line has 1 to 300 characters, and none that cannot be seen".into(),
                ),
                done => said(done.map(|()| match line {
                    Some(_) => "The front page has your line.",
                    None => "The front page has its usual line again.",
                }))?,
            }
        }
        What::Line => return Err(garbled()),
    };
    if matches!(came, Came::Made(_)) {
        // Whoever runs the server can see there that somebody did, if it was not whom they
        // think.
        log(format_args!(
            "{did} {}, on the page of its settings",
            what.done()
        ));
        // The handle, the state and the password that the page shows are the new ones.
        let app = office.app();
        if let Some(account) = app.store().account(&did)? {
            who.account = account;
        }
    }
    Ok(came)
}

/// What came of asking the store. What somebody can do something about is told them. The
/// rest is this server's own trouble.
fn said(done: Result<impl Into<String>, Error>) -> Result<Came, Stop> {
    match done {
        Ok(says) => Ok(Came::Made(says.into())),
        Err(Error::WritesClosed) => Ok(Came::Not(
            "This server takes no writes just now. Its state is at the head of the page".into(),
        )),
        Err(
            why @ (Error::NoWrites(_)
            | Error::HandleTaken(_)
            | Error::Moved
            | Error::Behind
            | Error::OtherKey
            | Error::OnItsWay(_)),
        ) => Ok(Came::Not(why.to_string())),
        Err(why) => Err(why.into()),
    }
}

/// The same of an identity, which others are asked about.
fn halted(why: Halt) -> Result<Came, Stop> {
    match why {
        Halt::Unread(why) | Halt::Unfit(why) => Ok(Came::Not(why)),
        Halt::Store(why) => said(Err::<String, _>(why)),
    }
}

/// The password that whoever has this ticket is shown.
fn proposal(office: Office<'_>, who: &Let) -> String {
    let bits = office
        .memory
        .start
        .proposed(What::Count.name(), &who.ticket);
    account_password(bits.first_chunk().unwrap_or(&[0; 13]))
}

/// Writes the beginning of the form in which somebody types something back that they are
/// shown here. It has in it that they were: a ticket alone does not have it shown again.
fn begin_seen(html: &mut Html, office: Office<'_>, who: &Let, what: What) {
    begin(html, who, what);
    html.fill(
        "<input type=\"hidden\" name=\"seen\" value=\"\u{1}\">",
        &[&office.memory.start.shown(&who.ticket, what.name())],
    );
}

/// The page with a new password, which does not count yet. `wrong` is what is wrong with what
/// was typed back.
fn proposed(
    office: Office<'_>,
    who: &Let,
    keep: bool,
    wrong: Option<&Wrong>,
) -> Result<Response, Stop> {
    let mut html = Html::new();
    if let Some(wrong) = wrong {
        nothing_changed(&mut html, wrong);
    }
    crumbs(&mut html, &office.memory.origin, "settings");
    html.fill(
        "<h1>A new account password</h1><p>Write this down, or have your password manager keep it:</p><p class=\"care\"><b class=\"n\">\u{1}</b></p><p><strong>It does not count yet.</strong> The old one does until you have typed the new one here.</p>",
        &[&proposal(office, who)],
    );
    begin_seen(&mut html, office, who, What::Count);
    if keep {
        html.put("<input type=\"hidden\" name=\"keep\" value=\"yes\">");
    }
    html.put("<label for=\"new\">The new password</label>");
    let marked = say_wrong(&mut html, Field::New, wrong);
    html.put("<input id=\"new\" name=\"new\" autocomplete=\"new-password\" autocapitalize=\"none\" autocorrect=\"off\" spellcheck=\"false\" required")
        .put(marked)
        .put("><p><button class=\"go\">Use the new password</button></p></form>");
    go(&mut html, HERE, who, |html| {
        html.put("<p><button class=\"b\">Leave it as it was</button></p>");
    });
    let (status, title) = match wrong {
        None => (200, "A new account password"),
        Some(_) => (400, "Problem: A new account password"),
    };
    let app = office.app();
    theirs(office, app.store(), who, status, title, HERE, html)
}

/// Has the new password count, if it is what the page showed. `is_seen`: whether it is known
/// that whoever sent this was shown it.
fn count(
    office: Office<'_>,
    who: &mut Box<Let>,
    (typed, is_seen): (&str, bool),
    keep: bool,
) -> Result<Came, Stop> {
    let new = proposal(office, who);
    if !typed.eq_ignore_ascii_case(&new) {
        let says = "That is not the new password, and the old one still counts.";
        return Ok(if is_seen {
            let wrong = Wrong::new(Field::New, says);
            Came::Shown(proposed(office, who, keep, Some(&wrong))?)
        } else {
            Came::Not(says.into())
        });
    }
    let app = office.app();
    let store = app.store();
    store.set_account_password_to(&who.account, &new, keep, unix_micros())?;
    // What stood for the old one stands for nothing any more.
    let Ok(anew) = by_password(office, store, &who.account.did, &new)? else {
        return Err(Stop::ours());
    };
    *who = anew;
    Ok(Came::Made(format!(
        "The new password counts from now on, and the old one is worth nothing. {} App passwords \
         go on: if somebody else had the old password, revoke the ones you do not know.",
        if keep {
            "The apps you let in are still signed in."
        } else {
            "Every app you had let in is signed out."
        }
    )))
}

/// Switches the account on, if its DID says that it is here.
fn switch_on(office: Office<'_>, who: &Let) -> Result<Came, Stop> {
    let did = who.account.did.as_str();
    let origin = &office.memory.origin;
    let is_empty = {
        let app = office.app();
        let store = app.store();
        let is_active = store.account_status(&who.account)?.is_none();
        let (how, can_switch) = how_it_is(store, did, is_active, origin)?;
        if !can_switch {
            return Ok(Came::Not(how));
        }
        !has_repo(store, &who.account)?
    };
    let done = settling_in(office.app, office.memory, |s| {
        // One that is on its way here has its records elsewhere, and relays would take the
        // empty repo for all that there is.
        if is_empty {
            s.ask_anew();
            if !always_at(&*s.seen(did)?, origin) {
                return Err(Halt::Unfit(
                    "The records of this account have not come here yet, so it stays off".into(),
                ));
            }
        }
        s.activate(did, origin)
    });
    office.app().events().poke();
    match done {
        Ok(_) => Ok(Came::Made(
            "The account is switched on. Relays have been told, and records can be written again."
                .into(),
        )),
        Err(why) => halted(why),
    }
}

/// Whether a DID has never been at another server than the one at this address, as far as its
/// operations say.
fn always_at(now: &Present, address: &str) -> bool {
    let is_here = |op| plc::state_of(op).is_ok_and(|state| names(&state, address));
    !now.log.is_empty() && now.log.iter().all(is_here)
}

/// Gives the account another handle.
fn rename(office: Office<'_>, who: &Let, typed: &str) -> Result<Came, Stop> {
    let did = who.account.did.as_str();
    let origin = &office.memory.origin;
    let handle = tidy(typed);
    if Handle::new(&handle).is_err() {
        return Ok(Came::Not(
            "That is not a handle. One is a whole domain name, such as ada.example.org".into(),
        ));
    }
    {
        let app = office.app();
        let store = app.store();
        if store.account_status(&who.account)?.is_some() {
            return Ok(Came::Not("Switch the account on first".into()));
        }
        if let Some(other) = store.account_by_handle(&handle)?
            && other.did != did
        {
            return said(Err::<String, _>(Error::HandleTaken(handle)));
        }
    }
    let names = Asked {
        outside: &*office.memory.outside,
        until: Instant::now() + LOOKUP,
    };
    let directory = office.memory.directory.base();
    if let Err(why) = may_be_named(&names, directory, did, &handle, host_of(origin)) {
        return Ok(Came::Not(why));
    }
    let done = settling_in(office.app, office.memory, |s| {
        renamed(s, did, &handle, origin)
    });
    office.app().events().poke();
    Ok(match done {
        Ok(End::Nothing) => Came::Made(format!("Your handle is {handle} already.")),
        Ok(End::Settled(ending)) => match ending.settled {
            Settled::Landed(_) => Came::Made(format!(
                "Your handle is {handle} from now on. An app may show the old one until it has \
                 looked again."
            )),
            settled => Came::Not(told(did, &ending.operation, &settled, &ending.now.seen)),
        },
        Ok(End::Refused(why)) => Came::Not(format!("The PLC directory said no: {why}")),
        Ok(End::Stays(why)) => Came::Not(format!(
            "The new handle was sent to the PLC directory, which does not show it yet: {}. This \
             server looks again once a day, and the same again here goes on with it",
            unended(&why)
        )),
        Ok(End::LetGo(_)) => Came::Not("Nothing is on its way any more. Try again".into()),
        Err(why) => return halted(why),
    })
}

/// Keeps a birth date, or none.
fn born(office: Office<'_>, who: &Let, typed: &str) -> Result<Came, Stop> {
    let Some(today) = Day::at(unix_micros()) else {
        return Err(Stop::ours());
    };
    let day = match typed {
        "" => None,
        typed => match age::typed(typed, today) {
            Ok(day) => Some(day),
            Err(why) => return Ok(Came::Not(why)),
        },
    };
    let done = age::keep(office.app().store(), &who.account, day);
    Ok(match done {
        Ok(_) if day.is_some() => Came::Made(
            "Your birth date is kept. Apps are told only whether you are over 13, 16 and 18."
                .into(),
        ),
        Ok(_) => Came::Made("No birth date is kept of you any more.".into()),
        Err(why) => match why.downcast::<Error>() {
            Ok(why) => return said(Err::<String, _>(*why)),
            Err(why) => Came::Not(why.to_string()),
        },
    })
}

/// Writes the beginning of a form that changes something, with who it is.
fn begin(html: &mut Html, who: &Let, what: What) {
    html.fill(
        "<form method=\"post\" action=\"\u{1}\"><input type=\"hidden\" name=\"handle\" value=\"\u{1}\"><input type=\"hidden\" name=\"ticket\" value=\"\u{1}\"><input type=\"hidden\" name=\"do\" value=\"\u{1}\">",
        &[HERE, &who.account.did, &who.ticket, what.name()],
    );
}

/// A change on the page: a line that opens, and in it what there is to say, the field if it
/// takes one, and the password.
struct Change<'a> {
    what: What,
    /// What the line says.
    title: &'a str,
    /// What the button says.
    button: &'a str,
    /// What the field is called and what kind it is, with what it has in it already.
    field: Option<(&'static str, &'static str, &'a str)>,
}

impl Change<'_> {
    /// Writes it. `says` writes what comes before the field.
    fn write(
        self,
        html: &mut Html,
        who: &Let,
        refused: Option<&Refused<'_>>,
        says: impl FnOnce(&mut Html),
    ) {
        let name = self.what.name();
        // What was typed back was no password that this one could be told of apart from it.
        let refused = refused.filter(|refused| {
            refused.what == self.what || (refused.what, self.what) == (What::Count, What::Password)
        });
        html.put(if refused.is_some() {
            "<li><details open><summary>"
        } else {
            "<li><details><summary>"
        })
        .say(self.title)
        .put("</summary>");
        begin(html, who, self.what);
        says(html);
        let is_wrong = |at: Field| {
            refused
                .filter(|refused| (refused.wrong.at == Field::New) == (at == Field::New))
                .map(|refused| &refused.wrong)
        };
        // Beside the field that it is about, or else before them all.
        let mark = |html: &mut Html, wrong: Option<&Wrong>| {
            let Some(wrong) = wrong else {
                return "";
            };
            html.fill("<p class=\"bad\" id=\"wrong\">\u{1}</p>", &[&wrong.says]);
            " aria-invalid=\"true\" aria-describedby=\"wrong\" autofocus"
        };
        if let Some((label, kind, has)) = self.field {
            html.fill("<label for=\"\u{1}-new\">\u{1}</label>", &[name, label]);
            let marked = mark(html, is_wrong(Field::New));
            html.fill(
                "<input id=\"\u{1}-new\" name=\"new\" value=\"\u{1}\" ",
                &[name, refused.map_or(has, |refused| refused.typed)],
            )
            .put(kind)
            .put(marked)
            .put(">");
        } else {
            mark(html, is_wrong(Field::New));
        }
        html.fill(
            "<label for=\"\u{1}-password\">Account password</label>",
            &[name],
        );
        let marked = mark(html, is_wrong(Field::Password));
        html.fill(
            "<input id=\"\u{1}-password\" name=\"password\" type=\"password\" autocomplete=\"current-password\" required",
            &[name],
        )
        .put(marked)
        .put("><p><button class=\"go\">")
        .say(self.button)
        .put("</button></p></form></details></li>");
    }
}

/// The page with all that can be changed. `html` has what is said at its head.
fn all(
    office: Office<'_>,
    who: &Let,
    status: u16,
    mut html: Html,
    refused: Option<&Refused<'_>>,
) -> Result<Response, Stop> {
    let origin = &office.memory.origin;
    let app = office.app();
    let store = app.store();
    let (account, did) = (&who.account, who.account.did.as_str());
    let is_off = store.account_status(account)?.is_some();
    let (_, can_switch) = how_it_is(store, did, !is_off, origin)?;
    crumbs(&mut html, origin, "settings");
    html.put("<h1>Settings</h1><p>Each change takes the account password again, so that whoever finds this page open can change nothing.</p><ul class=\"f\">");
    let change = |what, title, button, field| Change {
        what,
        title,
        button,
        field,
    };
    change(What::Password, "A new account password", "Make a new one", None).write(
        &mut html,
        who,
        refused,
        |html| {
            html.put("<p>This server makes it. You see it first, and it counts once you have typed it.</p><label class=\"k\"><input type=\"checkbox\" name=\"keep\" value=\"yes\">Leave the apps I let in signed in</label>");
        },
    );
    if !is_off && can_switch {
        let is_now = |html: &mut Html| {
            match account.handle.as_deref() {
                Some(now) => html.fill("<p>It is <strong>\u{1}</strong>. ", &[now]),
                None => html.put("<p>There is none yet. "),
            };
        };
        if let Some(address) = web_address(did) {
            html.put("<li><details><summary>Handle</summary>");
            is_now(&mut html);
            html.fill(
                "The document that you publish at \u{1} says which it is, and nobody else can change that. This server reads it when it starts and once a day.</p></details></li>",
                &[&address],
            );
        } else {
            let field = (
                "New handle",
                "autocapitalize=\"none\" autocorrect=\"off\" autocomplete=\"off\" spellcheck=\"false\" required",
                "",
            );
            change(What::Handle, "Handle", "Change the handle", Some(field)).write(
                &mut html,
                who,
                refused,
                |html| {
                    is_now(html);
                    html.fill(
                        "A new one can be any domain name of yours. Have it lead to your account first, by a DNS TXT record:</p><pre>_atproto.&lt;handle&gt; &quot;did=\u{1}&quot;</pre><p>A name below \u{1} needs no such record, but it has to lead to this server. The old handle is free for others once it is changed.</p>",
                        &[did, host_of(origin)],
                    );
                },
            );
        }
        let kept = store.preferences(account)?;
        let is_kept = age::list(kept.as_deref()).is_ok_and(|kept| !age::dated(&kept).is_empty());
        let field = ("Birth date", "type=\"date\" autocomplete=\"bday\"", "");
        change(What::Born, "Birth date", "Keep it", Some(field)).write(
            &mut html,
            who,
            refused,
            |html| {
                html.put("<p>The Bluesky app wants to know whether you are over 13, 16 and 18. This server tells it that and never the date. ")
                    .put(if is_kept {
                        "One is kept. A new one takes its place, and none at all takes it out."
                    } else {
                        "None is kept yet."
                    })
                    .put("</p>");
            },
        );
    }
    if can_switch {
        let (what, title, button, says) = if is_off {
            (
                What::On,
                "Switch the account on",
                "Switch it on",
                "Relays are told, and records can be written again. An account that lives on another server by now stays off.",
            )
        } else {
            (
                What::Off,
                "Switch the account off",
                "Switch it off",
                "Relays are told, and apps stop showing what you wrote. Nothing is deleted. No record can be written until the account is switched on again, which is done here as well.",
            )
        };
        change(what, title, button, None).write(&mut html, who, refused, |html| {
            html.put("<p>").put(says).put("</p>");
        });
    }
    if who.owner {
        let line = store.front_line()?;
        let own = if line == USUAL_LINE { "" } else { &*line };
        let field = ("Line", "maxlength=\"300\" autocomplete=\"off\"", own);
        change(What::Line, "The line on the front page", "Keep the line", Some(field)).write(
            &mut html,
            who,
            refused,
            |html| {
                html.fill(
                    "<p>What anybody reads under the name of this server. With nothing in it, it is the usual one: \u{1}</p>",
                    &[USUAL_LINE],
                );
            },
        );
    }
    html.put("</ul><p class=\"soft\">What cannot be taken back is done by whoever runs this server, on the machine itself: deleting an account, changing the keys of its DID, and moving it.</p>");
    go(&mut html, HERE, who, |_| {});
    let problem = if status == 200 { "" } else { "Problem: " };
    let title = format!("{problem}Settings of {}", name_of(account));
    theirs(office, store, who, status, &title, HERE, html)
}
