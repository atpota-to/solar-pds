//! What somebody can change of their account by themselves: its password, whether it is on,
//! its handle, the birth date, sign-in codes, whether it has a page that anybody can open, and
//! for the owner of the box the line on the front page.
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
//! it is worked out from the ticket of the page that shows it, and from something random in
//! its form. The key for an authenticator app is shown in the same way.

use super::codes::{self, check_code};
use super::html::{Html, crumbs};
use super::own::{is_for_signed_in, path_of};
use super::places::{Age, Let, Place, by_password, enter, go, sign_in, ticket};
use super::{
    Field, Stop, Wrong, check, field, form, garbled, host_of, how_it_is, name_of, named, say_wrong,
    theirs, tidy,
};
use crate::age::{self, Day};
use crate::identity::{
    self, Asked, End, Halt, may_be_named, ready_after, renamed, told, unended, web_address,
};
use crate::moving::{has_repo, settling_in};
use crate::oauth::{Call, Office, unix_micros};
use crate::respond::{Response, log};
use solarpds_store::{
    Account, Codes, Done, Error, Maker, Settled, Store, USUAL_LINE, account_password, random,
};
use solarpds_syntax::Handle;
use std::time::{Duration, Instant};

/// Its address.
const HERE: &str = "/account/settings";

/// For how long others are asked whom a handle leads to, all in all.
const LOOKUP: Duration = Duration::from_secs(10);

/// What the field for a code has where one is needed.
const CODE_REQUIRED: &str = "inputmode=\"numeric\" autocomplete=\"one-time-code\" required";

/// What is said to whoever has an authenticator app here and shows another.
const HAS_CODES: &str =
    "Codes are on already. To use another app for them, switch them off first and on again";

/// What is said of a page that is switched on and not shown.
const FOR_SIGNED_IN: &str = "Your profile asks apps not to show you to people who are not signed in, and this server keeps to that as well. In the Bluesky app that is switched in the settings, under privacy and security.";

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
    /// There is a page of its own that anybody can open.
    Page,
    /// There is none any more.
    NoPage,
    /// The line on the front page.
    Line,
    /// A key for an authenticator app is made and shown.
    Key,
    /// The app has shown a code made with it, and codes are asked for from now on.
    Codes,
    /// None are any more.
    NoCodes,
}

impl What {
    const ALL: [What; 12] = [
        What::Password,
        What::Count,
        What::Off,
        What::On,
        What::Handle,
        What::Born,
        What::Page,
        What::NoPage,
        What::Line,
        What::Key,
        What::Codes,
        What::NoCodes,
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
            What::Page => "page",
            What::NoPage => "no-page",
            What::Line => "line",
            What::Key => "key",
            What::Codes => "codes",
            What::NoCodes => "no-codes",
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
            What::Page => "has a page that anybody can open",
            What::NoPage => "has no page any more",
            What::Line => "changed the line on the front page",
            What::Key => "was shown a key for sign-in codes",
            What::Codes => "signs in with codes as well from now on",
            What::NoCodes => "signs in without codes from now on",
        }
    }
}

/// What is said first of what was refused.
const NOTHING: &str = "Nothing was changed.";

/// And of what was begun, and is not as it was asked for.
const NOT_YET: &str = "It is not done yet.";

/// Why something was not done, where that is said, and what had been typed there.
struct Refused<'a> {
    what: What,
    /// What is said first.
    head: &'static str,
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
    /// It was begun, and this is left to do.
    Begun(String),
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
            if let Some(says) = is_so_already(office, store, (what, form), typed)? {
                let mut top = Html::new();
                top.fill("<p class=\"care\" role=\"status\">\u{1}</p>", &[says]);
                let name = tidy(&field(form, "handle")?);
                return Ok(sign_in(office, store, Place::Settings, &name, top, None));
            }
            match enter(office, store, form, Place::Settings, Age::TenMinutes)? {
                Ok(who) => who,
                Err(asks) => return Ok(asks),
            }
        };
        let Some(what) = what else {
            return all(office, &who, 200, Html::new(), None);
        };
        // Whoever types something back was shown it for the password.
        if !matches!(what, What::Count | What::Codes) {
            let password = field(form, "password")?;
            let app = office.app();
            match by_password(office, app.store(), &who.account.did, &password, None)? {
                Ok(shown) => who = shown,
                Err(wrong) => {
                    drop(app);
                    let head = NOTHING;
                    let refused = Refused {
                        what,
                        head,
                        wrong,
                        typed,
                    };
                    return not_done(office, &who, refused);
                }
            }
        }
        let keep = !field(form, "keep")?.is_empty();
        let offer = field(form, "offer")?;
        let (head, why) = match change(office, &mut who, (what, &offer), typed, keep)? {
            Came::Shown(page) => return Ok(page),
            Came::Made(says) => {
                let mut top = Html::new();
                top.fill("<p class=\"care\" role=\"status\">\u{1}</p>", &[&says]);
                return all(office, &who, 200, top, None);
            }
            Came::Not(why) => (NOTHING, why),
            Came::Begun(why) => (NOT_YET, why),
        };
        let refused = Refused {
            what,
            head,
            wrong: Wrong::new(Field::New, format!("{}.", unended(&why))),
            // A code is of no use a second time, or half a minute later.
            typed: if what == What::NoCodes { "" } else { typed },
        };
        not_done(office, &who, refused)
    };
    answered().unwrap_or_else(|stop: Stop| stop.page(office))
}

/// Writes what was not done, and why, for the head of a page.
fn refusal(html: &mut Html, head: &str, wrong: &Wrong) {
    html.fill(
        "<p class=\"bad\" role=\"alert\"><strong>\u{1}</strong> \u{1}</p>",
        &[head, &wrong.says],
    );
}

/// The page with why something was not done at its head and where it belongs.
fn not_done(office: Office<'_>, who: &Let, refused: Refused<'_>) -> Result<Response, Stop> {
    let mut top = Html::new();
    refusal(&mut top, refused.head, &refused.wrong);
    all(office, who, 400, top, Some(&refused))
}

/// What is said to whoever has done something already that ended the ticket of the page it was
/// done on: the button was pressed twice, or the first answer was lost. They show that they are
/// the same with what they send, but no more than that, so they sign in as anywhere else.
fn is_so_already(
    office: Office<'_>,
    store: &Store,
    (what, form): (Option<What>, &str),
    typed: &str,
) -> Result<Option<&'static str>, Stop> {
    let name = tidy(&field(form, "handle")?);
    let key = |account: &Account| Ok::<_, Error>(store.codes(account)?.map(|codes| codes.key));
    // What the page showed whose button it is.
    let shown = |what: What| {
        let (ticket, offer) = (field(form, "ticket")?, field(form, "offer")?);
        let start = &office.memory.start;
        Ok::<_, Stop>(start.read_offer(what.name(), &ticket, &offer))
    };
    Ok(match what {
        Some(What::Count) => {
            let new = shown(What::Count)?.and_then(|bits| bits.first_chunk().map(account_password));
            // And not the old one, which is typed where the new one belongs.
            let is_new = new.is_some_and(|new| typed.eq_ignore_ascii_case(&new));
            (is_new && check(store, &name, typed)?.is_ok())
                .then_some("The new password counts already. Sign in with it.")
        }
        Some(What::Codes) => {
            let shown = shown(What::Codes)?;
            let account = named(store, &name)?;
            let key = account.as_ref().map(key).transpose()?.flatten();
            let is_on = key.is_some_and(|key| shown.is_some_and(|bits| bits.starts_with(&key)));
            is_on.then_some("Codes are on already. Sign in with the next one that the app shows.")
        }
        Some(What::NoCodes) => match check(store, &name, &field(form, "password")?)? {
            Ok((account, _)) if key(&account)?.is_none() => {
                Some("Codes are off already. The account password is enough to sign in here.")
            }
            _ => None,
        },
        _ => None,
    })
}

/// Makes one change, or says why not. Whoever asked for it has shown that they may.
fn change(
    office: Office<'_>,
    who: &mut Box<Let>,
    (what, sent): (What, &str),
    typed: &str,
    keep: bool,
) -> Result<Came, Stop> {
    let did = who.account.did.clone();
    let came = match what {
        What::Password => {
            let what = What::Count;
            let offer = offer(office, who, what)?;
            return Ok(Came::Shown(proposed(
                office,
                who,
                (what, &offer),
                keep,
                None,
            )?));
        }
        What::Key => {
            if office.app().store().codes(&who.account)?.is_some() {
                return Ok(Came::Not(HAS_CODES.into()));
            }
            let what = What::Codes;
            let offer = offer(office, who, what)?;
            return Ok(Came::Shown(proposed(
                office,
                who,
                (what, &offer),
                false,
                None,
            )?));
        }
        What::Codes => codes_on(office, who, sent, typed)?,
        What::NoCodes => codes_off(office, who, typed)?,
        What::Count => count(office, who, sent, typed, keep)?,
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
        What::Page | What::NoPage => page(office, who, what == What::Page)?,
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

/// The bits of what a page showed that had this offer in its form.
fn bits<const N: usize>(
    office: Office<'_>,
    who: &Let,
    what: What,
    offer: &str,
) -> Result<[u8; N], Stop> {
    let start = &office.memory.start;
    let bits = start.read_offer(what.name(), &who.ticket, offer);
    // No page of this server's has one that it does not know, for the ticket beside it.
    let bits = bits.and_then(|bits| bits.first_chunk().copied());
    bits.ok_or_else(garbled)
}

/// An offer for a page that shows something new.
fn offer(office: Office<'_>, who: &Let, what: What) -> Result<String, Stop> {
    let start = &office.memory.start;
    Ok(start.offer(what.name(), &who.ticket, &random()?))
}

/// The page with something new that does not count yet: a password for [`What::Count`], or a
/// key for [`What::Codes`]. `offer` says which it is, and `wrong` is what is wrong with what
/// was typed back.
fn proposed(
    office: Office<'_>,
    who: &Let,
    (what, offer): (What, &str),
    keep: bool,
    wrong: Option<&Wrong>,
) -> Result<Response, Stop> {
    let is_key = what == What::Codes;
    let origin = &office.memory.origin;
    let mut html = Html::new();
    if let Some(wrong) = wrong {
        refusal(&mut html, NOTHING, wrong);
    }
    crumbs(&mut html, origin, "settings");
    let title = if is_key {
        "Sign-in codes"
    } else {
        "A new account password"
    };
    html.put("<h1>").put(title).put("</h1>");
    let (label, kind, button) = if is_key {
        let name = name_of(&who.account);
        let key = bits(office, who, what, offer)?;
        codes::key(&mut html, &key, name, host_of(origin));
        html.put("<p><strong>Codes are not on yet.</strong> They are once you have typed the one that the app shows now. You have ten minutes for that.</p>");
        ("The code in the app", codes::CODE_INPUT, "Switch codes on")
    } else {
        let bits = bits(office, who, what, offer)?;
        html.fill(
            "<p>Write this down, or have your password manager keep it:</p><p class=\"care\"><b class=\"n\">\u{1}</b></p><p><strong>It does not count yet.</strong> The old one does until you have typed the new one here. You have ten minutes for that.</p>",
            &[&account_password(&bits)],
        );
        (
            "The new password",
            "autocomplete=\"new-password\" autocapitalize=\"none\" autocorrect=\"off\" spellcheck=\"false\"",
            "Use the new password",
        )
    };
    begin(&mut html, who, what);
    // Whoever has the ticket alone does not have it, and is shown nothing for it.
    html.fill(
        "<input type=\"hidden\" name=\"offer\" value=\"\u{1}\">",
        &[offer],
    );
    if keep {
        html.put("<input type=\"hidden\" name=\"keep\" value=\"yes\">");
    }
    html.put("<label for=\"new\">").put(label).put("</label>");
    let marked = say_wrong(&mut html, Field::New, wrong);
    html.put("<input id=\"new\" name=\"new\" required ")
        .put(kind)
        .put(marked)
        .put("><p><button class=\"go\">")
        .put(button)
        .put("</button></p></form>");
    go(&mut html, HERE, who, |html| {
        html.put("<p><button class=\"b\">Leave it as it was</button></p>");
    });
    let (status, title) = match wrong {
        None => (200, title.to_owned()),
        Some(_) => (400, format!("Problem: {title}")),
    };
    let app = office.app();
    theirs(office, app.store(), who, status, &title, HERE, html)
}

/// Has the account sign in with codes from now on, if what was typed is one of the key that
/// the page showed.
fn codes_on(office: Office<'_>, who: &mut Let, offer: &str, typed: &str) -> Result<Came, Stop> {
    let key = bits(office, who, What::Codes, offer)?;
    {
        let app = office.app();
        let store = app.store();
        match store.codes(&who.account)? {
            // By the first of two presses that came at once.
            Some(codes) if codes.key == key => {
                who.ticket = ticket(office, store, &who.account)?;
                return Ok(Came::Made("Codes are on already.".into()));
            }
            Some(_) => return Ok(Came::Not(HAS_CODES.into())),
            None => {}
        }
    }
    let used = match codes::has_key(&key, typed) {
        Ok(step) => step,
        Err(why) => {
            let wrong = Wrong::new(Field::New, why);
            let page = proposed(office, who, (What::Codes, offer), false, Some(&wrong))?;
            return Ok(Came::Shown(page));
        }
    };
    let app = office.app();
    let store = app.store();
    let codes = Codes { key, used };
    store.set_codes(&who.account, Some(&codes))?;
    codes::forget(office, &who.account);
    who.ticket = ticket(office, store, &who.account)?;
    Ok(Came::Made(
        "Codes are on. Whoever signs in here, or lets an app in, has to type one besides the \
         account password. If you lose the phone, whoever runs this server can make you a new \
         password, which switches codes off."
            .into(),
    ))
}

/// Has the account sign in without codes, if what was typed is one.
fn codes_off(office: Office<'_>, who: &mut Let, typed: &str) -> Result<Came, Stop> {
    let app = office.app();
    let store = app.store();
    // There is nothing else in this form that says which press of a button it is.
    if let Err(wrong) = check_code(office, store, &who.account, typed, typed)? {
        return Ok(Came::Not(wrong.says.into_owned()));
    }
    store.set_codes(&who.account, None)?;
    who.ticket = ticket(office, store, &who.account)?;
    Ok(Came::Made(
        "Codes are off. The account password is enough again to sign in here.".into(),
    ))
}

/// Has the new password count, if it is what the page showed that had this offer.
fn count(
    office: Office<'_>,
    who: &mut Box<Let>,
    offer: &str,
    typed: &str,
    keep: bool,
) -> Result<Came, Stop> {
    let new = account_password(&bits(office, who, What::Count, offer)?);
    if !typed.eq_ignore_ascii_case(&new) {
        let says = "That is not the new password, and the old one still counts.";
        let wrong = Wrong::new(Field::New, says);
        let page = proposed(office, who, (What::Count, offer), keep, Some(&wrong))?;
        return Ok(Came::Shown(page));
    }
    let app = office.app();
    let store = app.store();
    store.set_account_password_to(&who.account, &new, keep, unix_micros())?;
    // What stood for the old one stands for nothing any more.
    let Ok(anew) = by_password(office, store, &who.account.did, &new, None)? else {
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
    let (is_empty, has_come) = {
        let app = office.app();
        let store = app.store();
        let is_active = store.account_status(&who.account)?.is_none();
        let (how, can_switch) = how_it_is(store, did, is_active, origin)?;
        if !can_switch {
            return Ok(Came::Not(how));
        }
        // Whether the repo that is here is one that was brought and is as it was then.
        let has_come = store.known(did)?.import == Some(who.account.commit);
        (!has_repo(store, &who.account)?, has_come)
    };
    let done = settling_in(office.app, office.memory, |s| {
        // A new handle that the directory has not had yet. No other could be asked for while the
        // account is off.
        ready_after(s, did, None)?.map_err(Halt::Unfit)?;
        // One that is on its way here has its records elsewhere.
        if is_empty {
            let now = s.seen(did)?;
            if !identity::has_repo(office.app().store(), &now)? {
                return Err(Halt::Unfit(
                    "The records of this account have not come here yet, so it stays off".into(),
                ));
            }
            // If it is still there, that is said below.
            if now.before.is_named_by(&now.seen)
                && let Some(there) = identity::was_at(&now)
            {
                return Err(Halt::Unfit(format!(
                    "The account was at {there} in the meantime, and no records have come from \
                     there, so it stays off. Whoever runs this server can switch it on all the \
                     same, with `solarpds activate`"
                )));
            }
        }
        s.activate(did, origin)
    });
    office.app().events().poke();
    let now = match done {
        Ok(now) => now,
        Err(why) => return halted(why),
    };
    let mut says = String::from(
        "The account is switched on. Relays have been told, and records can be written again.",
    );
    if let Some(there) = identity::was_at(&now).filter(|_| !has_come) {
        says.push_str(&format!(
            " It was at {there} for a time, by what its identity says. If what you wrote there is \
             not here, whoever runs this server can bring your public posts with `solarpds \
             bring-posts`."
        ));
    }
    // A handle that was on its way has come with it, and somebody else may have that by now.
    if let Some(named) = &now.seen.handle
        && let app = office.app()
        && app
            .store()
            .account_by_handle(named)?
            .is_some_and(|other| other.did != did)
    {
        says.push_str(&format!(
            " Your identity says {named}, and another account here has that name. Ask for another \
             handle: until then nobody finds you by one."
        ));
    }
    Ok(Came::Made(says))
}

/// Gives the account another handle.
fn rename(office: Office<'_>, who: &mut Let, typed: &str) -> Result<Came, Stop> {
    let did = who.account.did.clone();
    let did = did.as_str();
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
    // What was asked for before goes first, and may have come to something by itself.
    let (is_other, is_kept) = {
        let app = office.app();
        app.events().poke();
        let was = who.account.handle.take();
        who.account = app.store().account(did)?.ok_or(Error::NoSuchAccount)?;
        let kept = app.store().before(did)?.operation;
        let is_kept = kept.is_some_and(|kept| kept.maker == Maker::PlcChange);
        (who.account.handle != was, is_kept)
    };
    let came = match done {
        Ok(End::Nothing) => Came::Made(format!("Your handle is {handle} already.")),
        Ok(End::Settled(ending)) => match ending.settled {
            Settled::Landed(Done {
                handle_left_out: Some(_),
            }) => Came::Begun(format!(
                "Your identity says {handle} now, but another account here was given that name \
                 at the same moment. Ask for another handle: until then nobody finds you by one"
            )),
            Settled::Landed(_) => Came::Made(format!(
                "Your handle is {handle} from now on. An app may show the old one until it has \
                 looked again."
            )),
            settled => {
                let told = told(did, &ending.operation, &settled, &ending.now.seen);
                match settled {
                    Settled::Dead { .. } => Came::Not(told),
                    _ => Came::Begun(told),
                }
            }
        },
        Ok(End::Refused(why)) => Came::Not(format!("The PLC directory said no: {why}")),
        Ok(End::Stays(why)) => {
            log(format_args!(
                "the new handle of {did} stays on its way: {why}"
            ));
            // What is said of an operation that is only on its way is for the machine.
            let why = match why.contains("solarpds") {
                true => String::new(),
                false => format!(" (its last answer: {})", unended(&why)),
            };
            Came::Begun(format!(
                "The new handle is on its way to the PLC directory, which does not show it \
                 yet{why}. Press the same again in a minute: that goes on with it"
            ))
        }
        Ok(End::LetGo(_)) => Came::Not("Nothing is on its way any more. Try again".into()),
        Err(Halt::Unread(why)) if is_kept => Came::Begun(format!(
            "A handle that was asked for before is on its way still, and the PLC directory cannot \
             be asked what became of it: {}. Press the same again in a minute",
            unended(&why)
        )),
        Err(why) => halted(why)?,
    };
    Ok(match (came, &who.account.handle) {
        (Came::Not(why), Some(is)) if is_other => {
            log(format_args!(
                "{did} is {is} now, by a change from before that was still on its way"
            ));
            Came::Begun(format!(
                "Your handle is {is} now, by a change from before that was still on its way. The \
                 new one was not taken: {why}"
            ))
        }
        (came, _) => came,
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

/// Switches the page that anybody can open on or off.
fn page(office: Office<'_>, who: &Let, on: bool) -> Result<Came, Stop> {
    let app = office.app();
    let store = app.store();
    let done = store.set_page(&who.account, on);
    if !on {
        return said(done.map(|()| "Your page is switched off. A browser that has it can show it for five minutes more."));
    }
    let is_unseen = is_for_signed_in(store, &who.account)?;
    let (at, host) = (path_of(&who.account), host_of(&office.memory.origin));
    said(done.map(|()| {
        if is_unseen {
            format!("Your page is switched on, but nobody sees it yet. {FOR_SIGNED_IN}")
        } else {
            format!("Your page is switched on. It is at {host}{at}.")
        }
    }))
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
    let is_unseen = is_for_signed_in(store, account)?;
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
    if store.codes(account)?.is_some() {
        let field = ("Code from the app", CODE_REQUIRED, "");
        change(What::NoCodes, "Sign-in codes", "Switch codes off", Some(field)).write(
            &mut html,
            who,
            refused,
            |html| {
                html.put("<p>They are on: signing in here and letting an app in take a code from your authenticator app. To use another app or phone, switch them off and on again. If you have lost the phone, whoever runs this server can make you a new password, which switches codes off.</p>");
            },
        );
    } else {
        change(What::Key, "Sign-in codes", "Show me the key", None).write(
            &mut html,
            who,
            refused,
            |html| {
                html.put("<p>With codes on, signing in here and letting an app in take six digits from an authenticator app on your phone besides the account password. Apps that ask for a password themselves go on with their app passwords, and never ask for a code.</p>");
            },
        );
    }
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
                "The document that you publish at \u{1} says which it is, and nobody else can change that. Once you have changed it, whoever runs this server has it taken over here with <code>solarpds announce</code>.</p></details></li>",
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
    if store.has_page(account)? {
        change(What::NoPage, "Your page", "Switch the page off", None).write(
            &mut html,
            who,
            refused,
            |html| {
                let at = path_of(account);
                html.fill(
                    "<p>It is switched on, at <a href=\"\u{1}\">\u{1}\u{1}</a>.</p>",
                    &[&at, host_of(origin), &at],
                );
                if is_unseen {
                    html.put("<p>Nobody sees it. ")
                        .put(FOR_SIGNED_IN)
                        .put("</p>");
                }
            },
        );
    } else if !is_off {
        change(What::Page, "A page of your own", "Switch the page on", None).write(
            &mut html,
            who,
            refused,
            |html| {
                html.fill("<p>Anybody can open it, at \u{1}\u{1}, and it can be followed in a feed reader. It has your profile, your posts and the pictures in them. Answers to others, likes and reposts are left out. All of that is public already, but a page is easier to find, and \u{1} links to it.</p><p>Whoever comes by takes some power. While this server saves power the page loads no pictures, and search engines are asked to stay away.</p>", &[host_of(origin), &path_of(account), host_of(origin)]);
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
