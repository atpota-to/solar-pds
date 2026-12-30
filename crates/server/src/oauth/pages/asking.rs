//! The page that asks a person whether an app may use their account, and
//! what follows from what they press.
//!
//! The request came here through their browser, sealed, so it is known to be
//! what this server took in minutes ago. What it does not say is whether it
//! still holds: the app may have taken an address off its list since, and a
//! permission set may have grown. So both are looked at again when the page
//! is made, and again when Allow is pressed. Mostly that is from memory.
//!
//! The page has to let someone who is being tricked see it. The name of
//! whoever asks comes first and is large, and it is the one thing an app
//! cannot make up: the host its own document is on. The name and the picture
//! it would like to be shown with are not on the page. What it wants is said
//! in this server's words, and what a publisher says of a permission set or a
//! type of space is set apart, with a line beside it.

use super::codes::check_code;
use super::html::{Frame, Html, Who, cut, go_to, page};
use super::{
    Field, Stop, Wrong, check, field, form, host_of, name_of, named, only_account, power, tidy,
    who_fields, wrong_first,
};
use crate::oauth::outside::Errand;
use crate::oauth::sets::{self, Granted, NotGranted};
use crate::oauth::{Call, Fault, Memory, Office, clients, unix_micros};
use crate::respond::Response;
use solarpds_oauth::client::{ClientId, answer_url};
use solarpds_oauth::include::dns_name;
use solarpds_oauth::jwk::Key;
use solarpds_oauth::params::{AuthorizationRequest, Prompt, ResponseMode};
use solarpds_oauth::request::Request;
use solarpds_oauth::scope::words::describe;
use solarpds_oauth::scope::{Action, ManageOp, Scope, SpaceScope};
use solarpds_oauth::session::session_end;
use solarpds_oauth::space_type::SpaceType;
use solarpds_oauth::tokens::SessionId;
use solarpds_store::{Account, Approved, ClientKey, NewSession, Store};

/// How long an app's id may be and still be on the page where everyone sees
/// it, in characters. A longer one is folded away: whoever wrote it chose
/// what is in it, and could push the rest of the page off the screen.
const SHORT_ID: usize = 200;

/// How many accounts are looked at to say whether spaces are switched on for
/// all of them, where it is not known who will sign in.
const LOOKED_AT: usize = 20;

/// Shows the page.
pub(in crate::oauth) fn ask(office: Office<'_>, call: &Call) -> Response {
    let asked = || {
        let query = call.query.as_deref().unwrap_or_default();
        let mut asking = Asking::open(office.memory, query)?;
        asking.check_unused(office)?;
        let granted = match asking.judge(office, call)? {
            Judged::Fine(granted) => granted,
            Judged::Answered(response) => return Ok(response),
        };
        asking.page(office, &granted, None, None)
    };
    asked().unwrap_or_else(|stop: Stop| stop.page(office))
}

/// Does what was pressed.
pub(in crate::oauth) fn decide(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let decided = || {
        let form = form(office, call, body)?;
        let mut asking = Asking::open(office.memory, form)?;
        match &*field(form, "action")? {
            "allow" => allow(office, call, form, &mut asking),
            // It takes no password, and so writes nothing: a stranger could
            // press it. The request can still be allowed until its time is
            // up, by whoever has the password.
            "deny" => {
                asking.check_unused(office)?;
                asking.judge_client(office, call)?;
                asking.refuse(office, "access_denied", "The request was denied")
            }
            _ => Err(super::garbled()),
        }
    };
    decided().unwrap_or_else(|stop: Stop| stop.page(office))
}

/// Lets the app in, if the password is right and what it is given is what
/// was on the page.
fn allow(
    office: Office<'_>,
    call: &Call,
    form: &str,
    asking: &mut Asking,
) -> Result<Response, Stop> {
    let granted = match asking.judge(office, call)? {
        Judged::Fine(granted) => granted,
        Judged::Answered(response) => return Ok(response),
    };
    let typed = tidy(&field(form, "handle")?);
    let shown = field(form, "shown")?;
    if !office
        .memory
        .start
        .was_shown(&shown, &asking.request_uri, &granted.scope)
    {
        let changed = "What this app would be given has changed since this page was made. No app \
                       was let in. Look at it again before you do.";
        return asking.page(office, &granted, Some(&typed), Some(Problem::Page(changed)));
    }

    // Everything that could go wrong with the answer goes wrong here, before
    // anything is written, so that a request is not used up by an approval
    // the app was never told of.
    asking.answer(office, &[("code", "")])?;

    let settled = {
        let app = office.app();
        let store = app.store();
        match asking.hinted(store)? {
            Some(hinted) if named(store, &typed)?.as_ref() != Some(&hinted) => {
                Err(Problem::Typed(Wrong::new(
                    Field::Handle,
                    "The app asked for this account and no other. To use another, go back to the \
                     app.",
                )))
            }
            _ => match check(store, &typed, &field(form, "password")?)? {
                Err(wrong) => Err(Problem::Typed(wrong)),
                // The page can only say so once it is known whose account it
                // is to be, and that may be by now.
                Ok((account, _))
                    if store.account_status(&account)?.is_some()
                        && *field(form, "off")? != *account.did =>
                {
                    Err(Problem::Page(
                        "This account is switched off, which changes what an app can do. No app \
                         was let in. Read what it says above the buttons, and type the password \
                         again if you still want to.",
                    ))
                }
                Ok((account, hash)) => {
                    match check_code(office, store, &account, &field(form, "code")?, form)? {
                        Err(wrong) => Err(Problem::Typed(wrong)),
                        Ok(()) => {
                            let now = office.memory.time(store)?;
                            let key = asking.request.client_key.as_ref().map(|key| ClientKey {
                                id: key.kid.clone(),
                                x: key.x.clone(),
                                y: key.y.clone(),
                            });
                            let new = NewSession {
                                client_id: &asking.client_id,
                                client_key: key.as_ref(),
                                dpop_jkt: asking.request.jkt.as_deref(),
                                asked: &asking.scope,
                                scope: &granted.scope,
                                redirect_uri: &asking.request.redirect_uri,
                                challenge: &asking.request.challenge,
                                refreshes: asking.request.may_refresh,
                                expires: session_end(now, key.is_some()),
                            };
                            Ok(store.approve(&account, &hash, &new, now)?)
                        }
                    }
                }
            },
        }
    };
    match settled {
        // Pressed twice, a browser drops the answer to the first and waits
        // for the second, which has to be as good.
        Ok(Approved::Made(id) | Approved::Again(id)) => {
            let code = office.memory.kept.code(&SessionId::from_bytes(id));
            asking.answer(office, &[("code", &code)])
        }
        Ok(Approved::Used) => Err(used()),
        Ok(Approved::WrongPassword) => {
            let wrong = Wrong::new(
                Field::Password,
                "The account password was changed a moment ago. Type the new one.",
            );
            asking.page(office, &granted, Some(&typed), Some(Problem::Typed(wrong)))
        }
        Err(problem) => asking.page(office, &granted, Some(&typed), Some(problem)),
    }
}

/// What is said of a request that has let an app in already.
fn used() -> Stop {
    let mut stop = Stop::new(
        400,
        "This has been answered already",
        "An app was let in with this page before, and each page does that once. If the app has \
         not noticed, go back to it and start again.",
    );
    stop.0
        .says
        .push("If it was not you who let it in, you can end it here:".into());
    stop.0.link = Some(("/account/apps".into(), "The apps you have let in"));
    stop
}

/// What came of looking at a request again.
enum Judged {
    /// It still holds, and this is what the app would be given.
    Fine(Granted),
    /// The app wanted no page, and has been told that it takes one.
    Answered(Response),
}

/// Why the page is shown again.
enum Problem {
    /// Something typed was wrong.
    Typed(Wrong),
    /// Something else happened, which concerns no field.
    Page(&'static str),
}

/// A request that has been opened, and is in time.
struct Asking {
    /// The app's id.
    client_id: String,
    /// The request as the app was given it, for the form to bring again.
    request_uri: String,
    /// What it holds.
    request: Request,
    /// The scopes the app asks for, as it wrote them. They are in its own
    /// list, so this is empty until [`Asking::judge`] has read that.
    scope: String,
}

impl Asking {
    /// Opens the request in a query or a form.
    fn open(memory: &Memory, from: &str) -> Result<Asking, Stop> {
        let client_id = field(from, "client_id")?.into_owned();
        let request_uri = field(from, "request_uri")?.into_owned();
        if client_id.is_empty() || request_uri.is_empty() {
            return Err(Stop::new(
                400,
                "Nothing is being asked",
                "This is the page where you let an app use your account. It is of use only when \
                 an app sends you here, so start from the app.",
            ));
        }
        let request = Request::open(&memory.start, &client_id, &request_uri);
        let request = request.ok_or_else(|| {
            Stop::new(
                400,
                "This request is not one of this server's",
                "It was changed on the way here, or the server has started again since it was \
                 made. Go back to the app and start again.",
            )
        })?;
        if request.is_over(memory.now_ms() / 1000) {
            return Err(Stop::new(
                400,
                "This request is too old",
                "A page like this is good for five minutes. If you have not let the app in yet, go \
                 back to it and start again.",
            ));
        }
        Ok(Asking {
            client_id,
            request_uri,
            request,
            scope: String::new(),
        })
    }

    /// Refuses a request that has let an app in already. Without this,
    /// someone who goes back a page would find their password again only to
    /// be told so after.
    ///
    /// That is asked of the account that the page is going to be for, if it
    /// can be known. Where there are several, somebody else may have used the
    /// same request for theirs, and this person is told what is so of their own
    /// once they have said who they are.
    fn check_unused(&self, office: Office<'_>) -> Result<(), Stop> {
        let app = office.app();
        let store = app.store();
        let account = match self.hinted(store)? {
            Some(account) => Some(account),
            None => only_account(store)?,
        };
        if let Some(account) = account
            && store.oauth_challenge_used(&account, &self.request.challenge)?
        {
            return Err(used());
        }
        Ok(())
    }

    /// Looks again at whether the app may have this request answered where
    /// it says, and what it comes to.
    fn judge(&mut self, office: Office<'_>, call: &Call) -> Result<Judged, Stop> {
        let mut errand = Errand::new(office.memory, call.from);
        self.judge_with(office, &mut errand)?;
        if self.request.prompt_none {
            // Nothing is remembered of anyone here, so they always have to
            // be asked.
            let refused = self.refuse(office, "login_required", "The person has to be asked")?;
            return Ok(Judged::Answered(refused));
        }
        sets::grant(&mut errand, &self.scope)
            .map(Judged::Fine)
            .map_err(|why| self.no_set(office, why))
    }

    /// Looks again at whether the app may have this request answered where
    /// it says.
    fn judge_client(&mut self, office: Office<'_>, call: &Call) -> Result<(), Stop> {
        self.judge_with(office, &mut Errand::new(office.memory, call.from))
    }

    /// The same, on an errand that may have more to do.
    fn judge_with(&mut self, office: Office<'_>, errand: &mut Errand<'_>) -> Result<(), Stop> {
        let asked = |scope| AuthorizationRequest {
            redirect_uri: self.request.redirect_uri.clone(),
            scope,
            state: None,
            response_mode: ResponseMode::Query,
            code_challenge: String::new(),
            dpop_jkt: None,
            login_hint: None,
            prompt: self.request.prompt_none.then_some(Prompt::None),
        };
        let key = self.request.client_key.as_ref();
        let key = key.map(|key| (key.kid.clone(), Key::from_coordinates(&key.x, &key.y)));
        let judged = clients::judged(errand, &self.client_id, |app| {
            let scope = self.request.scope.text(&app.client.scope).ok_or_else(|| {
                Fault::new(
                    400,
                    "invalid_scope",
                    "what it asked for is not where it was in the list in the client's document",
                )
            })?;
            let asked = asked(scope);
            app.client.check(&asked)?;
            let same = match (&key, &app.keys) {
                (None, None) => true,
                (Some((kid, Ok(key))), Some(keys)) => {
                    keys.iter().any(|(id, there)| id == kid && there == key)
                }
                _ => false,
            };
            same.then_some(asked.scope).ok_or_else(|| {
                Fault::new(
                    400,
                    "invalid_client",
                    "the key that signed this request is not among the client's any more",
                )
            })
        })
        .map_err(|why| self.no_app(office, why))?;
        self.scope = judged.1;
        Ok(())
    }

    /// What is said when the app cannot be judged, or is found wanting.
    fn no_app(&self, office: Office<'_>, why: Fault) -> Stop {
        if why.status == 500 {
            return Stop::ours();
        }
        if matches!(why.status, 429 | 503) || why.code == "invalid_client_metadata" {
            return self.later(
                office,
                &why,
                "Before it asks you, this server reads what the app says of itself on its own \
                 site, and that could not be read just now. No app was let in.",
            );
        }
        let mut stop = Stop::new(
            400,
            "The app has changed",
            "What the app says of itself on its own site is not what it was when it sent you \
             here. No app was let in. Go back to the app and start again.",
        );
        stop.0.says.push(for_the_app(&why).into());
        stop
    }

    /// What is said when a permission set cannot be read, or what a type of
    /// space is for. The app is not offered to the person without it: it
    /// would believe it had been given what it asked for.
    fn no_set(&self, office: Office<'_>, why: NotGranted) -> Stop {
        let says = match why {
            NotGranted::List(_) => None,
            NotGranted::Set(..) => Some(
                "Part of what the app asks for is a list that someone else keeps, and that could \
                 not be read just now. No app was let in.",
            ),
            NotGranted::Type(..) => Some(
                "The app asks to write in spaces of a certain type. What is written there is in a \
                 list that someone else keeps, and that could not be read just now. No app was let \
                 in.",
            ),
        };
        let why = Fault::from(why);
        if let Some(says) = says {
            return self.later(office, &why, says);
        }
        let mut stop = Stop::new(
            400,
            "The app asks for too much at once",
            "No app was let in. Whoever makes the app has to ask for less.",
        );
        stop.0.says.push(for_the_app(&why).into());
        stop
    }

    /// A page that says to try again, with a link that does. `says` is for
    /// when others are at fault, and not for when this server has too much
    /// to ask of them.
    fn later(&self, office: Office<'_>, why: &Fault, says: &'static str) -> Stop {
        const TITLE: &str = "Not just now";
        if why.status == 429 {
            // The count that is over goes back to nothing in five minutes at
            // most, and so does this request.
            return Stop::new(
                429,
                TITLE,
                "Too many apps have been asked about from your network in the last few minutes. \
                 No app was let in. Wait five minutes, then go back to the app and start again.",
            );
        }
        let mut stop = if why.status == 503 {
            Stop::new(
                503,
                TITLE,
                "This server is asking other servers about too many apps at once. No app was let \
                 in.",
            )
        } else {
            let mut stop = Stop::new(503, TITLE, says);
            stop.0.says.push(for_the_app(why).into());
            stop
        };
        stop.0.says.push(
            "Wait a minute, then try again. This page is good for five minutes from when the app \
             sent you here."
                .into(),
        );
        let again = answer_url(
            &format!("{}/oauth/authorize", office.memory.origin),
            ResponseMode::Query,
            &[
                ("client_id", &self.client_id),
                ("request_uri", &self.request_uri),
            ],
        );
        stop.0.link = again.map(|again| (again, "Try again"));
        stop
    }

    /// Sends the browser back to the app with `answer`, and what goes with
    /// every one: the app's own text, by which it knows which of its requests
    /// this is, and the name of this server, so that it cannot be led to take
    /// one server's answer for another's.
    fn answer(&self, office: Office<'_>, answer: &[(&str, &str)]) -> Result<Response, Stop> {
        let mut pairs = answer.to_vec();
        if let Some(state) = &self.request.state {
            pairs.push(("state", state));
        }
        pairs.push(("iss", &office.memory.origin));
        let mode = if self.request.fragment {
            ResponseMode::Fragment
        } else {
            ResponseMode::Query
        };
        let url = answer_url(&self.request.redirect_uri, mode, &pairs);
        url.map(go_to).ok_or_else(|| {
            let _ = Fault::ours("an app's address is not fit to be sent to");
            Stop::ours()
        })
    }

    /// Sends the browser back to the app without what it wanted.
    fn refuse(
        &self,
        office: Office<'_>,
        error: &'static str,
        description: &'static str,
    ) -> Result<Response, Stop> {
        self.answer(
            office,
            &[("error", error), ("error_description", description)],
        )
    }

    /// The account here that the app asked for, if it asked for one. Whoever
    /// signs in must be that one: the app would take them for it.
    fn hinted(
        &self,
        store: &solarpds_store::Store,
    ) -> Result<Option<Account>, solarpds_store::Error> {
        match &self.request.login_hint {
            Some(hint) => named(store, hint),
            None => Ok(None),
        }
    }

    /// Makes the page. `typed` is the handle that was in it before, and
    /// `problem` why it is shown again.
    fn page(
        &self,
        office: Office<'_>,
        granted: &Granted,
        typed: Option<&str>,
        problem: Option<Problem>,
    ) -> Result<Response, Stop> {
        let (hinted, only, account, off, shut, state, codes) = {
            let app = office.app();
            let store = app.store();
            let hinted = self.hinted(store)?;
            // The one that can sign in here, if no other can.
            let only = match &hinted {
                Some(hinted) => Some(hinted.clone()),
                None => only_account(store)?,
            };
            let account = match typed.filter(|_| hinted.is_none()) {
                Some(typed) => named(store, typed)?,
                None => only.clone(),
            };
            let off = match &account {
                Some(account) => store.account_status(account)?.is_some(),
                None => false,
            };
            let me = only.as_ref().map(|only| &*only.did);
            let shut = if !off && writes_elsewhere(&granted.scope, me) {
                Shut::look(store, account.as_ref())?
            } else {
                Shut::Nobody
            };
            let state = store.power()?;
            (
                hinted.is_some(),
                only,
                account,
                off,
                shut,
                state,
                store.any_codes()?,
            )
        };
        let me = only.as_ref().map(|only| &*only.did);
        let name = match (&account, typed) {
            (_, Some(typed)) if !hinted => typed,
            (Some(account), _) => name_of(account),
            (None, _) => "",
        };
        let (wrong, notice) = match &problem {
            Some(Problem::Typed(wrong)) => (Some(wrong), None),
            Some(Problem::Page(notice)) => (None, Some(*notice)),
            None => (None, None),
        };

        let mut html = Html::new();
        wrong_first(&mut html, Some("No app was let in."), wrong);
        if let Some(notice) = notice {
            html.put("<p class=\"bad\" role=\"alert\">")
                .put(notice)
                .put("</p>");
        }
        let who = self.who_asks(&mut html);
        self.wants(&mut html, granted, me);

        // The name is not in the heading, which is in capitals: it is there to be
        // compared letter by letter.
        html.fill(
            "<h2>Your answer</h2><p>Let <b>\u{1}</b> use your account?</p>",
            &[self.called()],
        );
        // Pressing Enter in a field presses the first button there is, so
        // that is Allow. Deny asks nothing of the fields.
        html.put("<form method=\"post\" action=\"/oauth/authorize\"><input type=\"hidden\" name=\"client_id\" value=\"")
            .say(&self.client_id)
            .put("\"><input type=\"hidden\" name=\"request_uri\" value=\"")
            .say(&self.request_uri)
            .put("\"><input type=\"hidden\" name=\"shown\" value=\"")
            .say(&office.memory.start.shown(&self.request_uri, &granted.scope))
            .put("\">");
        // Some apps give the name of the server where a handle should be.
        let unknown = self.request.login_hint.as_deref().filter(|hint| {
            let server = hint.strip_prefix("did:web:").unwrap_or(hint);
            !hinted && server != host_of(&office.memory.origin)
        });
        if let Some(hint) = unknown {
            html.put("<p class=\"care\">The app asked for ")
                .say(&cut(hint, 300))
                .put(", which this server does not know.</p>");
        }
        let fixed = hinted.then_some("<p class=\"soft\">The app asked for this account. To use another, go back to the app.</p>");
        who_fields(&mut html, name, fixed, codes, wrong);
        if let Some(account) = account.as_ref().filter(|_| off) {
            html.put("<p class=\"care\">This account is switched off on this server. An app that signs in to it can read every record and file in it, whatever it asks for. It cannot change the records until the account is switched on again")
                .put(if brings_copies(&granted.scope) {
                    ", except that it can replace what you have in a space, or who is in one, with a copy it brings"
                } else {
                    ""
                })
                .put(".</p><input type=\"hidden\" name=\"off\" value=\"")
                .say(&account.did)
                .put("\">");
        }
        shut.say(&mut html);
        // The app chose the address, and how large the window is if it is
        // one of its own. This is beside the buttons, wherever the page was
        // opened, so who asks is here again, and the one warning that is of
        // use only after them.
        html.put("<p>Allow lets in <b>")
            .say(self.called())
            .put("</b>. What it could do then is said above.");
        if let Goes::Device(_) = Goes::of(&self.request.redirect_uri) {
            html.put(" <strong>Never copy the address you are sent to into another page.</strong>");
        }
        html.put("</p>");
        html.put("<p><button class=\"go\" name=\"action\" value=\"allow\">Allow</button><button name=\"action\" value=\"deny\" formnovalidate>Deny</button></p></form><p class=\"soft\">If nothing happens after Allow, go back to the app.</p><footer><a href=\"/account/apps\">See the apps you have let in, and sign out of them</a></footer>");
        let title = if problem.is_some() {
            format!("Problem: {who} asks to use your account")
        } else {
            format!("{who} asks to use your account")
        };
        let status = if problem.is_some() { 400 } else { 200 };
        let frame = Frame {
            origin: &office.memory.origin,
            title: &title,
            here: "",
            power: Some(&state),
            ahead: crate::clock::is_ahead(),
            who: Who::Nobody,
            now: &power::Now::at(unix_micros()),
            places: false,
            feed: None,
        };
        Ok(page(status, &frame, html))
    }

    /// The host the app's document is on, if it has one: the one part of what
    /// an app says of itself that it cannot make up.
    fn host(&self) -> Option<&str> {
        match ClientId::parse(&self.client_id) {
            Ok(ClientId::Discoverable(document)) => Some(document.host()),
            _ => None,
        }
    }

    /// What the app is called in the middle of a sentence.
    fn called(&self) -> &str {
        self.host()
            .unwrap_or("something that says it runs on this device")
    }

    /// Writes who asks, and where the answer goes if that is anywhere else.
    /// Returns what they are called.
    fn who_asks(&self, html: &mut Html) -> &str {
        let app = self.host();
        let who = app.unwrap_or("Something that says it runs on this device");
        html.put("<h1><b>").say(who);
        let to = Goes::of(&self.request.redirect_uri);
        match app {
            Some(_) => {
                html.put("</b> asks to use your account</h1><p>This server knows the app only by its address");
                if self.client_id.len() <= SHORT_ID {
                    html.put(", <code>").say(&self.client_id).put("</code>,");
                }
                html.put(" and has not checked who is behind it. Go on only if you have just tried to sign in there.</p>");
            }
            None => {
                html.put("</b> asks to use your account</h1>");
            }
        }
        match to {
            // What is sent there could be used by whoever is given it. A page
            // elsewhere can start this, and then ask for the address.
            Goes::Device(at) => {
                html.put("<p class=\"care\">This server cannot tell who is asking. Go on only if you started it yourself just now, in a program on this device. After you choose, you are sent to an address that begins <code>http://")
                    .say(at)
                    .put("</code>. <strong>Never copy that address into another page</strong>, whatever it tells you: it lets whoever has it into your account.</p>");
            }
            Goes::Site(site) if Some(site) != app => {
                html.put(
                    "<p class=\"care\">After you choose, you are sent to another address: <strong>",
                )
                .say(site)
                .put("</strong></p>");
            }
            Goes::Site(_) => {}
            Goes::Program(name) => {
                html.put(
                    "<p>After you choose, your device opens the program that answers to <code>",
                )
                .say(name)
                .put("</code>.</p>");
            }
        }
        who
    }

    /// Writes what the app could do. `me` is the account it is for, where
    /// that is known and can be no other.
    fn wants(&self, html: &mut Html, granted: &Granted, me: Option<&str>) {
        let asked: Vec<Scope<'_>> = granted.asked.split(' ').map(Scope::parse).collect();
        let (unknown, known): (Vec<_>, Vec<_>) = asked
            .into_iter()
            .filter(|scope| !matches!(scope, Scope::Include(_)))
            .partition(|scope| matches!(scope, Scope::Unknown(_)));
        html.put("<h2>What it could do</h2>");
        say_groups(html, &known, me, "<h3>", "</h3>");
        for set in &granted.sets {
            html.put("<section class=\"set\"><h3><code>")
                .say(&set.nsid)
                .put("</code></h3><p>A list of permissions");
            say_whose(html, &set.nsid, set.set.title.as_deref());
            if set.scopes.is_empty() {
                html.put(" On this server it comes to nothing.</p></section>");
                continue;
            }
            html.put(" It comes to this, even if they change the list later:</p>");
            let scopes: Vec<Scope<'_>> = set.scopes.split(' ').map(Scope::parse).collect();
            say_groups(html, &scopes, me, "<h4>", "</h4>");
            html.put("<details><summary>More about this list</summary>");
            if let Some(detail) = &set.set.detail {
                html.put("<p>They say of it:</p><blockquote>")
                    .say(detail)
                    .put("</blockquote>");
            }
            say_scopes(html, &set.scopes);
            html.put("</details></section>");
        }
        for kind in &granted.types {
            say_type(html, kind);
        }
        say_groups(html, &unknown, me, "<h3>", "</h3>");
        html.put("<details><summary>Exactly what it asked for</summary>");
        // One with no host has not been on the page yet: it is no name to
        // know anyone by, and is here for whoever wants to compare it.
        if self.client_id.len() > SHORT_ID || self.host().is_none() {
            html.put("<p>The app calls itself <code>")
                .say(&self.client_id)
                .put("</code></p>");
        }
        say_scopes(html, &self.scope);
        html.put("</details>");
    }
}

/// What went wrong in the words an app's author is told it in, for whoever
/// reads the page to pass on.
fn for_the_app(why: &Fault) -> String {
    format!("For whoever makes the app: {}.", why.description)
}

/// Writes who publishes a lexicon, going by its name, and what they call it.
/// The sentence before says what it is, and one after goes on from this.
fn say_whose(html: &mut Html, nsid: &str, title: Option<&str>) {
    let publisher = dns_name(nsid);
    let publisher = publisher
        .as_deref()
        .and_then(|name| name.strip_prefix("_lexicon."));
    if let Some(publisher) = publisher {
        html.put(" kept by ").say(publisher);
    }
    html.put(".");
    // In an element of its own, set off by a line beside it. Between
    // quotation marks it could seem to end them, and go on in the voice of
    // this server.
    if let Some(title) = title {
        html.put(" They call it:</p><blockquote>")
            .say(title)
            .put("</blockquote><p>");
    }
}

/// Writes that what is said above of the spaces of a type was read from its
/// declaration.
fn say_type(html: &mut Html, kind: &SpaceType) {
    html.put("<section class=\"set\"><h3><code>")
        .say(&kind.nsid)
        .put("</code></h3><p>A type of space, with a list of what goes in it,");
    say_whose(html, &kind.nsid, kind.title.as_deref());
    html.put(if kind.is_empty() {
        " The app asks to write what is on the list, and there is nothing on it, so that lets it \
         write nothing.</p></section>"
    } else {
        " The app asks to write what is on the list, which is said above. That stays as it is, even if \
         they change the list later.</p></section>"
    });
}

/// Whether a list of scopes lets an app put anything in a space that another
/// account keeps. `me` is whose session it would be, if that is known.
/// Taking away what was put there is always allowed, so it is not counted.
fn writes_elsewhere(granted: &str, me: Option<&str>) -> bool {
    granted.split(' ').any(|scope| {
        let Scope::Space(space) = Scope::parse(scope) else {
            return false;
        };
        let puts = space.writes.has(Action::Create) || space.writes.has(Action::Update);
        let elsewhere = space.authority != "self" && Some(&*space.authority) != me;
        puts && elsewhere && space.collections.iter().next().is_some()
    })
}

/// Whether a list of scopes may let an app put an archive in the place of what
/// is in a space, or of who is in one. That is done for an account that is
/// switched off too, or it could not be moved. It may be said of an app that
/// cannot, as where it takes two scopes that are for different spaces, and never
/// left out for one that can.
fn brings_copies(granted: &str) -> bool {
    let scopes = || {
        granted
            .split(' ')
            .filter_map(|scope| match Scope::parse(scope) {
                Scope::Space(space) => Some(space),
                _ => None,
            })
    };
    let all_kinds = |space: &SpaceScope<'_>| space.collections.iter().any(|name| name == "*");
    let replaces = scopes().any(|space| space.reads)
        && [Action::Create, Action::Update, Action::Delete]
            .into_iter()
            .all(|action| scopes().any(|space| space.writes.has(action) && all_kinds(&space)));
    let lets_in = [ManageOp::Create, ManageOp::Update]
        .into_iter()
        .all(|op| scopes().any(|space| space.manages.has(op)));
    replaces || lets_in
}

/// For whom spaces are not switched on here, among those who might sign in
/// with a page. This server lets such an account write in no space that
/// someone else keeps, and it would seem to be the app that does not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shut {
    /// Nobody, or the app has no need of it.
    Nobody,
    /// The account the page is for.
    Them,
    /// At least one of those it may turn out to be for.
    Some,
}

impl Shut {
    /// Finds out for `account`, or for any that could sign in if it is not
    /// known. One that is switched off can write nothing at all, which is
    /// said elsewhere.
    fn look(store: &Store, account: Option<&Account>) -> Result<Shut, solarpds_store::Error> {
        if let Some(account) = account {
            let on = store.spaces_on(account)?;
            return Ok(if on { Shut::Nobody } else { Shut::Them });
        }
        for account in store.accounts_page(None, LOOKED_AT)? {
            if store.account_status(&account)?.is_none() && !store.spaces_on(&account)? {
                return Ok(Shut::Some);
            }
        }
        Ok(Shut::Nobody)
    }

    /// Says so, and who can do something about it.
    fn say(self, html: &mut Html) {
        let which = match self {
            Shut::Nobody => return,
            Shut::Them => "Spaces are not switched on for this account yet",
            Shut::Some => "Spaces are not switched on yet for every account on this server",
        };
        html.put("<p class=\"care\">")
            .put(which)
            .put(". The app asks to write in spaces that others keep. Until they are switched on this server refuses that, whatever you choose here. Whoever runs this server can switch them on, with <code>solarpds spaces on</code>.</p>");
    }
}

/// Writes what some scopes allow, under headings of this size. `me` is the
/// account they would be allowed it for, if that is known.
fn say_groups(
    html: &mut Html,
    scopes: &[Scope<'_>],
    me: Option<&str>,
    open: &'static str,
    close: &'static str,
) {
    for group in describe(scopes, me) {
        html.put(open).put(group.heading).put(close).put("<ul>");
        for item in &group.items {
            html.put("<li>").say(item).put("</li>");
        }
        html.put("</ul>");
        if let Some(note) = group.note {
            html.put(if group.grave {
                "<p class=\"care\">"
            } else {
                "<p class=\"soft\">"
            })
            .put(note)
            .put("</p>");
        }
    }
}

/// Writes a list of scopes as they are, one to a line.
fn say_scopes(html: &mut Html, scopes: &str) {
    html.put("<ul>");
    for scope in scopes.split(' ') {
        html.put("<li><code>").say(scope).put("</code></li>");
    }
    html.put("</ul>");
}

/// Where a redirect URI, which has been checked, sends a browser.
#[derive(Debug, PartialEq, Eq)]
enum Goes<'a> {
    /// To this site.
    Site(&'a str),
    /// To a program that listens on the person's own machine, here.
    Device(&'a str),
    /// To a program their device has for this scheme.
    Program(&'a str),
}

impl Goes<'_> {
    /// Where `uri` goes.
    fn of(uri: &str) -> Goes<'_> {
        let host = |rest: &'_ str| rest.find(['/', '?']).unwrap_or(rest.len());
        if let Some(rest) = uri.strip_prefix("https://") {
            Goes::Site(rest.get(..host(rest)).unwrap_or(rest))
        } else if let Some(rest) = uri.strip_prefix("http://") {
            // Only an address of this machine may be used without TLS.
            Goes::Device(rest.get(..host(rest)).unwrap_or(rest))
        } else {
            Goes::Program(uri.split(':').next().unwrap_or(uri))
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use solarpds_oauth::request::Asked;

    #[test]
    fn a_page_is_good_until_its_time_is_up_and_not_a_second_more() {
        let memory = Memory::new("pds.test", &[1; 32], &[2; 32]);
        let client_id = "https://app.example.com/client.json";
        let opened = |expires| {
            let request = Request {
                expires,
                redirect_uri: "https://app.example.com/cb".into(),
                scope: Asked::of("atproto", "atproto").unwrap(),
                state: None,
                fragment: false,
                challenge: "x".repeat(43),
                jkt: None,
                client_key: None,
                login_hint: None,
                prompt_none: false,
                may_refresh: true,
            };
            let sealed = request.seal(&memory.start, client_id);
            let mut form = String::new();
            for (name, value) in [("client_id", client_id), ("request_uri", &sealed)] {
                let url = answer_url("https://x.example", ResponseMode::Query, &[(name, value)]);
                form.push_str(url.unwrap().split_once('?').unwrap().1);
                form.push('&');
            }
            Asking::open(&memory, &form)
        };
        assert!(opened(memory.now_ms() / 1000 + 60).is_ok());
        let Err(stop) = opened(memory.now_ms() / 1000) else {
            panic!("it is over");
        };
        assert_eq!(
            (stop.0.status, stop.0.title),
            (400, "This request is too old")
        );
    }

    #[test]
    fn where_an_answer_goes_is_read_from_its_address() {
        for (uri, goes) in [
            ("https://app.example.com/cb", Goes::Site("app.example.com")),
            ("https://app.example.com?x=/", Goes::Site("app.example.com")),
            ("https://app.example.com", Goes::Site("app.example.com")),
            ("http://127.0.0.1:8080/cb", Goes::Device("127.0.0.1:8080")),
            ("http://[::1]/", Goes::Device("[::1]")),
            ("com.example.app:/cb", Goes::Program("com.example.app")),
        ] {
            assert_eq!(Goes::of(uri), goes, "{uri}");
        }
    }
}
