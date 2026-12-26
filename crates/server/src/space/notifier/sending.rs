//! Telling one server one thing, and what its answer comes to.
//!
//! What is to be told is read again from the store just before, since the
//! account may have gone meanwhile or the repo may have moved on, and what it
//! is signed with is good for a minute. Then the store is let go, and nothing
//! is held while the other server is waited for.
//!
//! An answer is one of three things. Most mean that the other server has
//! heard, whether it liked it or not, and nothing more is said of that
//! revision. Some may pass: then the store writes down that it has failed
//! once more. And what a server answers that does not know such notices is no
//! answer to this one: it stays owed, and is not said again until there is
//! more to say.
//!
//! Of what may pass it matters who said it. A server that calls the error by
//! a name has looked at what it was told, and there is something about this
//! repo or this space: the app that manages the space is not there, or the
//! writer's document cannot be read just now. It says nothing of the other
//! spaces there, and everything else is told to it as before. An error with
//! no name comes from whatever stands in front of a server that is not there,
//! and is the same to everybody. That is no answer, and the server is left
//! alone.

use super::desk::{End, Task, name};
use super::hosts::{HOUR_MS, MINUTE_MS, growing};
use super::updates::{Listener, Update};
use super::{News, asking};
use crate::busy::{self, to_write};
use crate::oauth::{Ask, Errand, Missing, Told, Trouble};
use crate::respond::service_token;
use crate::space::identities::{forget_failure, identity, origin};
use crate::space::managed::{self, place};
use crate::space::notify::{Refused, Word, accept};
use crate::space::{Office, may_pass};
use solarpds_drisl::{Key, Map, Value, from_json, to_json};
use solarpds_fetch::printable;
use solarpds_space::Policy;
use solarpds_store::space::{Outcome, Owed};
use solarpds_store::{Error, Store};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::time::{Duration, Instant};

/// How long everything about one job may take: finding out where somebody is,
/// and telling them.
pub(super) const WHOLE: Duration = Duration::from_secs(15);

/// How long one server has to answer, as long as the reference gives it.
pub(super) const PATIENCE: Duration = Duration::from_secs(10);

/// How long a space's host has to answer. It may have to ask the app that
/// manages the space first, and wait for that as long as anybody does. If it
/// were given up on before it can say that the app is not there, it would be
/// taken to be down itself, for all the spaces it has.
const HOST_PATIENCE: Duration = Duration::from_secs(13);
const _: () = assert!(
    HOST_PATIENCE.as_secs() > managed::PATIENCE.as_secs()
        && HOST_PATIENCE.as_secs() < WHOLE.as_secs()
);

/// How far ahead of its own clock a server lets a revision be, in
/// microseconds: five minutes.
const AHEAD_MICROS: u64 = 5 * 60 * 1_000_000;

/// The longest name of an error that goes to the log, in characters.
const MAX_ERROR: usize = 64;

/// The method a space's host is told with.
const REPO_UPDATE: &str = "com.atproto.space.notifyRepoUpdate";
/// The method a listener is.
const SPACE_UPDATE: &str = "com.atproto.space.notifySpaceUpdate";

/// Does one job from the desk, and says what came of it.
pub(super) fn one(office: Office<'_>, job: u64) -> End {
    let task = office.notifier.state().desk.take(job);
    match task {
        None => End::Nothing,
        Some(Task::Live(listener, update)) => live(office, &listener, &update),
        Some(Task::Far(writer)) => asking::ask(office, job, &writer),
        Some(Task::Owed(owed)) => match &owed {
            Owed::Repo { .. } => repo(office, job, &owed),
            Owed::Judge { .. } => judge(office, job, &owed),
            Owed::Listener { .. } => listener(office, job, &owed),
        },
    }
}

/// What an answer comes to, for something that is owed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// It was taken.
    Taken,
    /// The revision is too far ahead of the other server's clock.
    TooNew,
    /// The server does not believe who it is from. It may have looked at an old
    /// document of theirs, or either clock may be wrong: what a notice is signed
    /// with is good for a minute. So it says nothing of the notice.
    Unsigned,
    /// It was refused, by a server that may have looked at an old document of
    /// the sender's, or be doing so.
    Barred,
    /// It was refused, and would be again.
    Refused,
    /// The server knows no such notice, or says that it is somewhere else.
    NotThere,
    /// It may be taken later: after so many seconds, if the server said. This
    /// one is there, and has nothing against anything else it is told.
    NotNow(Option<u64>),
    /// The same, since this repo has been spoken of too often.
    TooMuch(Option<u64>),
    /// Nobody is there to take anything, or nobody that knows what this is.
    /// It may be otherwise later: after so many seconds, if they said.
    Later(Option<u64>),
}

/// What an answer with this status comes to. `error` is what its body calls
/// the error.
fn verdict(told: &Told) -> Verdict {
    match told.status {
        200..=299 => Verdict::Taken,
        300..=399 | 501 => Verdict::NotThere,
        400 if error(told).as_deref() == Some("FutureRev") => Verdict::TooNew,
        401 => Verdict::Unsigned,
        403 => Verdict::Barred,
        status if may_pass(status) => match (status, is_there(told)) {
            (_, false) => Verdict::Later(told.retry_after),
            // How often is counted for each writer, by the reference too.
            (429, true) => Verdict::TooMuch(told.retry_after),
            (_, true) => Verdict::NotNow(told.retry_after),
        },
        400..=499 => Verdict::Refused,
        // It speaks no HTTP that anyone could go by.
        _ => Verdict::Later(None),
    }
}

/// What the body of an answer calls the error.
fn error(told: &Told) -> Option<String> {
    match from_json(&told.body).ok()?.get("error")? {
        Value::Text(error) => Some(error.clone()),
        _ => None,
    }
}

/// Whether an answer comes from the server that was asked, and not from what
/// stands in front of it and says that it is not there: every server that
/// speaks XRPC gives its errors names.
pub(super) fn is_there(told: &Told) -> bool {
    error(told).is_some()
}

/// A line for the log about an answer.
fn line(place: &str, about: &str, told: &Told) -> String {
    let error = error(told).unwrap_or_default();
    let error = printable(error.as_bytes(), MAX_ERROR);
    let error = if error.is_empty() {
        error
    } else {
        format!(" ({error})")
    };
    format!(
        "{place} would not take {about}: it answered {}{error}",
        told.status
    )
}

/// What it comes to that nothing was answered.
fn unanswered(why: &Missing) -> End {
    match why {
        Missing::Theirs(_) => End::Failed(None),
        Missing::NoTurn(_) => End::Ours,
    }
}

/// Says that something on this side went wrong.
fn ours(office: Office<'_>, doing: &str, why: impl std::fmt::Display) -> End {
    let now_ms = office.memory.now_ms();
    office.notifier.say(now_ms, &format!("{doing}: {why}"));
    End::Ours
}

/// Writes down what came of telling somebody something. Returns whether that
/// could be done: it cannot when the disk is full, or when another program
/// keeps the store to itself for too long.
fn write(office: Office<'_>, owed: &Owed, outcome: Outcome) -> bool {
    let is_new = office.notifier.state().is_new(office.memory.now_ms());
    let outcome = match outcome {
        Outcome::Again if is_new => Outcome::TooSoon,
        other => other,
    };
    let written = {
        let app = to_write(office.mutex(), busy::OWN);
        let now = office.memory.spaces.now_micros();
        app.and_then(|app| app.store().space_outcome(owed, outcome, now))
    };
    if let Err(why) = written {
        ours(office, "writing down what another server was told", why);
        return false;
    }
    true
}

/// Writes down that there is nothing more to tell somebody of this, and gives
/// what it comes to. If it cannot be written the store goes on saying that it
/// is owed, and the same notice would go for ever. So it waits then until
/// there is something else to say, or until the server starts or wakes.
fn settle(office: Office<'_>, owed: &Owed, outcome: Outcome) -> End {
    if write(office, owed, outcome) {
        End::Answered
    } else {
        End::Held(None)
    }
}

/// Tells the host of a space elsewhere where a repo here is.
fn repo(office: Office<'_>, job: u64, owed: &Owed) -> End {
    let name = name(owed);
    let Ok(authority) = Did::new(&name) else {
        return End::Held(None);
    };
    let mut errand = Errand::own(office.memory, Instant::now() + WHOLE);
    let nowhere = || {
        write(office, owed, Outcome::Again);
        End::Nowhere
    };
    let Some(mut at) = whereabouts(office, &mut errand, authority, false) else {
        return nowhere();
    };
    loop {
        if let Some(end) = claim(office, job, &at) {
            return end;
        }
        let (now, refused, token) = match signed(office, job, owed, authority) {
            Ok(Some(ready)) => ready,
            Ok(None) => return End::Nothing,
            Err(end) => return end,
        };
        let Owed::Repo {
            space,
            did,
            rev,
            data,
            tries,
            ..
        } = &now
        else {
            // The space's authority has come here since.
            return End::Changed;
        };
        let body = object([
            ("space", text(space)),
            ("repo", text(did)),
            ("repoRev", text(&rev.to_string())),
            ("data", Value::Bytes(data.to_vec())),
        ]);
        let authorization = format!("Bearer {token}");
        let ask = (REPO_UPDATE, HOST_PATIENCE, Some(authorization.as_str()));
        let told = match post(&mut errand, &at, ask, &body) {
            Ok(told) => told,
            Err(why) => {
                let end = unanswered(&why);
                if let End::Failed(_) = end {
                    write(office, &now, Outcome::Again);
                }
                return end;
            }
        };
        let now_ms = office.memory.now_ms();
        let verdict = verdict(&told);
        match verdict {
            Verdict::Taken => return settle(office, &now, Outcome::Told),
            Verdict::Later(asked) => {
                write(office, &now, Outcome::Again);
                return End::Failed(asked);
            }
            Verdict::NotNow(asked) => {
                write(office, &now, Outcome::Again);
                return End::NotNow(asked);
            }
            Verdict::TooMuch(asked) => {
                write(office, &now, Outcome::Again);
                return End::TooMuch(asked);
            }
            Verdict::TooNew => {
                write(office, &now, Outcome::Again);
                let wait = until_past(*rev, office.memory.spaces.now_micros());
                let wait = wait.max(growing(MINUTE_MS, tries.saturating_add(1)));
                return End::Held(Some(now_ms.saturating_add(wait)));
            }
            Verdict::Unsigned | Verdict::Barred if !refused => return End::Refused,
            Verdict::Unsigned | Verdict::Barred | Verdict::Refused | Verdict::NotThere => {}
        }
        // Before a no is the last word: whoever said it may be the server they
        // have left.
        match whereabouts(office, &mut errand, authority, true) {
            None => return nowhere(),
            Some(new) if new != at => {
                office.notifier.state().desk.may_have_moved(&name);
                at = new;
            }
            Some(_) => {
                // It is said once of what is tried again and again.
                if verdict != Verdict::Unsigned || *tries == 0 {
                    let about = format!("word of a repo of {did} in {space}");
                    office.notifier.say(now_ms, &line(&at, &about, &told));
                }
                return match verdict {
                    Verdict::NotThere => End::Held(None),
                    Verdict::Unsigned => {
                        write(office, &now, Outcome::Again);
                        End::NotNow(None)
                    }
                    _ => settle(office, &now, Outcome::Refused),
                };
            }
        }
    }
}

/// How long it is, in milliseconds, until a revision is no more than five
/// minutes ahead.
fn until_past(rev: Tid, now_micros: u64) -> u64 {
    rev.timestamp_micros()
        .saturating_sub(AHEAD_MICROS)
        .saturating_sub(now_micros)
        .div_ceil(1000)
}

/// Where a space's host is, or `None` if that cannot be found out, or it is
/// this server, which is not asked anything over the network: the account was
/// here and is not active.
pub(super) fn whereabouts(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    did: Did<'_>,
    fresh: bool,
) -> Option<String> {
    let Ok(who) = identity(office, errand, did, fresh) else {
        // They may be here themselves in a moment.
        forget_failure(office.memory, did);
        return None;
    };
    let at = who.pds()?;
    (Some(&at) != origin(&office.memory.origin).as_ref()).then_some(at)
}

/// Asks the desk for a server: see `Desk::claim`.
pub(super) fn claim(office: Office<'_>, job: u64, at: &str) -> Option<End> {
    let now_ms = office.memory.now_ms();
    office.notifier.state().desk.claim(job, at, now_ms)
}

/// How something stands that is owed to a space's host, just before it is
/// told, whether it has been refused once like that, and what it is signed
/// with. `None` if it is owed no more.
fn signed(
    office: Office<'_>,
    job: u64,
    owed: &Owed,
    authority: Did<'_>,
) -> Result<Option<(Owed, bool, String)>, End> {
    let failed = |why: &dyn std::fmt::Display| ours(office, "signing a notice", why);
    let app = office.app();
    let Some(now) = still(office, app.store(), job, owed).map_err(|why| failed(&why))? else {
        return Ok(None);
    };
    let Owed::Repo { did, .. } = &now.0 else {
        return Err(End::Changed);
    };
    let account = match app.store().account(did) {
        Ok(Some(account)) => account,
        Ok(None) => return Ok(None),
        Err(why) => return Err(failed(&why)),
    };
    let audience = format!("{authority}#atproto_pds");
    let token = service_token(&app, &account, &audience, REPO_UPDATE);
    let token = token.map_err(|why| failed(&why.message))?;
    Ok(Some((now.0, now.1, token)))
}

/// How something that is owed stands now, and whether it has been refused
/// once like that.
fn still(
    office: Office<'_>,
    store: &Store,
    job: u64,
    owed: &Owed,
) -> Result<Option<(Owed, bool)>, Error> {
    Ok(store.space_still_owed(owed)?.map(|now| {
        let refused = office.notifier.state().desk.renew(job, &now);
        (now, refused)
    }))
}

/// Has the space's own half here take the head of a repo that is here too:
/// an app is asked first if the space's policy leaves it to one.
fn judge(office: Office<'_>, job: u64, owed: &Owed) -> End {
    let mut errand = Errand::own(office.memory, Instant::now() + WHOLE);
    let app = match managed_by(office, owed) {
        Ok(app) => app,
        Err(why) => return ours(office, "looking up a space", why),
    };
    if let Some(app) = app {
        let Ok(at) = place(office, &mut errand, &app) else {
            // Somebody may ask to be let in by it in a moment.
            if let Ok(did) = Did::new(app.split('#').next().unwrap_or_default()) {
                forget_failure(office.memory, did);
            }
            write(office, owed, Outcome::Again);
            return End::Nowhere;
        };
        if let Some(end) = claim(office, job, &at) {
            return end;
        }
    }
    let now = still(office, office.app().store(), job, owed);
    let now = match now {
        Ok(Some((now, _))) => now,
        Ok(None) => return End::Nothing,
        Err(why) => return ours(office, "looking up a repo", why),
    };
    let Owed::Judge {
        space,
        did,
        rev,
        data,
        tries,
        ..
    } = &now
    else {
        return End::Changed;
    };
    let (Ok(space), Ok(repo)) = (SpaceRef::new(space), Did::new(did)) else {
        return End::Held(None);
    };
    let word = Word {
        space,
        repo,
        rev: *rev,
        data: *data,
    };
    match accept(office, &mut errand, &word, None) {
        Ok(()) => settle(office, &now, Outcome::Told),
        Err(Refused::No) => settle(office, &now, Outcome::Refused),
        Err(Refused::Future) => {
            write(office, &now, Outcome::Again);
            let wait = until_past(*rev, office.memory.spaces.now_micros());
            let wait = wait.max(growing(MINUTE_MS, tries.saturating_add(1)));
            End::Held(Some(office.memory.now_ms().saturating_add(wait)))
        }
        Err(Refused::App(why)) => {
            let end = match &why {
                // The app is there, and what it says of this one is no answer.
                Missing::Theirs(Trouble::Status(_) | Trouble::Unfit(_)) => End::NotNow(None),
                _ => unanswered(&why),
            };
            if let End::Failed(_) | End::NotNow(_) = end {
                write(office, &now, Outcome::Again);
            }
            end
        }
        Err(Refused::Here(why)) => ours(office, "judging a write", &why.message),
    }
}

/// The app that says who may write in the space something is owed to, if it
/// is not here to say.
fn managed_by(office: Office<'_>, owed: &Owed) -> Result<Option<String>, Error> {
    let Owed::Judge { space, .. } = owed else {
        return Ok(None);
    };
    let Ok(space) = SpaceRef::new(space) else {
        return Ok(None);
    };
    let hosted = office.app().store().hosted_space(space)?;
    Ok(match hosted.as_ref().and_then(|hosted| hosted.policy()) {
        Some(Policy::Managed { app, .. }) => Some(app.clone()),
        _ => None,
    })
}

/// Tells one who listened to a space that it has ended, or that they have to
/// ask again to go on hearing of it.
fn listener(office: Office<'_>, job: u64, owed: &Owed) -> End {
    let now = still(office, office.app().store(), job, owed);
    let now = match now {
        Ok(Some((now, _))) => now,
        Ok(None) => return End::Nothing,
        Err(why) => return ours(office, "looking up a listener", why),
    };
    let Owed::Listener {
        space,
        endpoint,
        token,
        deleted,
        space_rev,
        tries,
        ..
    } = &now
    else {
        return End::Changed;
    };
    let Some(at) = origin(endpoint) else {
        return settle(office, &now, Outcome::Refused);
    };
    let update = if *deleted {
        object([("$type", text(&format!("{SPACE_UPDATE}#spaceDeleted")))])
    } else {
        let mut said = vec![(
            "$type",
            text(&format!("{SPACE_UPDATE}#registrationExpired")),
        )];
        said.extend(space_rev.map(|rev| ("spaceRev", text(&rev.to_string()))));
        object(said)
    };
    let mut errand = Errand::own(office.memory, Instant::now() + PATIENCE);
    let body = said(space, token, update);
    let told = match post(&mut errand, &at, (SPACE_UPDATE, PATIENCE, None), &body) {
        Ok(told) => told,
        Err(why) => {
            let end = unanswered(&why);
            if let End::Failed(_) = end {
                write(office, &now, Outcome::Again);
            }
            return end;
        }
    };
    let now_ms = office.memory.now_ms();
    match verdict(&told) {
        Verdict::Taken => settle(office, &now, Outcome::Told),
        Verdict::Later(asked) => {
            write(office, &now, Outcome::Again);
            End::Failed(asked)
        }
        Verdict::NotNow(asked) | Verdict::TooMuch(asked) => {
            write(office, &now, Outcome::Again);
            End::NotNow(asked)
        }
        // There is no next step at which to try again, and it is not for
        // ever: the store gives up on it in the end.
        Verdict::NotThere => {
            write(office, &now, Outcome::Again);
            let wait = growing(MINUTE_MS, tries.saturating_add(1)).min(HOUR_MS);
            End::Held(Some(now_ms.saturating_add(wait)))
        }
        Verdict::TooNew | Verdict::Unsigned | Verdict::Barred | Verdict::Refused => {
            let about = format!("word about {space}");
            office.notifier.say(now_ms, &line(&at, &about, &told));
            settle(office, &now, Outcome::Refused)
        }
    }
}

/// Tells one who listens to a space of one step.
fn live(office: Office<'_>, listener: &Listener, update: &Update) -> End {
    let there = {
        let app = office.app();
        let now = office.memory.spaces.now_micros();
        app.store().space_listeners(&listener.space, now)
    };
    let there = match there {
        Ok(there) => there,
        Err(why) => return ours(office, "looking up a listener", why),
    };
    let same = |(endpoint, token): &(String, String)| {
        *endpoint == listener.endpoint && *token == listener.token
    };
    let (true, Some(at)) = (there.iter().any(same), origin(&listener.endpoint)) else {
        return End::Nothing;
    };
    let step = {
        let (kind, did, repo) = match &*update.news {
            News::Wrote { did, rev, data } => ("repoWrite", did, Some((rev, data))),
            News::Removed { did } => ("repoRemoved", did, None),
        };
        let mut said = vec![
            ("$type", text(&format!("com.atproto.space.defs#{kind}"))),
            ("repo", text(did)),
            ("spaceRev", text(&update.rev.to_string())),
        ];
        if let Some((rev, data)) = repo {
            said.push(("repoRev", text(&rev.to_string())));
            said.push(("data", Value::Bytes(data.to_vec())));
        }
        said.extend(
            update
                .prev
                .map(|prev| ("prevSpaceRev", text(&prev.to_string()))),
        );
        object(said)
    };
    let mut errand = Errand::own(office.memory, Instant::now() + PATIENCE);
    let body = said(&listener.space, &listener.token, step);
    match post(&mut errand, &at, (SPACE_UPDATE, PATIENCE, None), &body) {
        Ok(told) if may_pass(told.status) => End::Unheard(told.retry_after),
        // Whatever they make of it, they are there.
        Ok(_) => End::Answered,
        Err(why) => unanswered(&why),
    }
}

/// What a listener is told, with the secret that says who tells them.
fn said(space: &str, token: &str, update: Value) -> Value {
    object([
        ("space", text(space)),
        ("token", text(token)),
        ("update", update),
    ])
}

/// Sends one notice: by which method, how long is waited for the answer, and
/// what it is signed with, if it is. Nobody has the store meanwhile, nor
/// anything else.
fn post(
    errand: &mut Errand<'_>,
    at: &str,
    (method, patience, authorization): (&str, Duration, Option<&str>),
    body: &Value,
) -> Result<Told, Missing> {
    let url = format!("{at}/xrpc/{method}");
    let ask = Ask {
        method: "POST",
        url: &url,
        authorization,
        headers: &[],
        json: &json(body),
    };
    errand.ask(&ask, patience).inspect_err(|missing| {
        if let Missing::Theirs(Trouble::Unreachable(why)) = missing {
            errand.unreachable(&url, why);
        }
    })
}

/// Some text.
fn text(text: &str) -> Value {
    Value::Text(text.into())
}

/// An object with these fields.
fn object(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let fields = fields.into_iter();
    Value::Map(Map::from_iter(fields.map(|(k, v)| (Key::from(k), v))))
}

/// An object as JSON. Everything there is in one here has a form in it.
fn json(value: &Value) -> Vec<u8> {
    let (mut bytes, mut json) = (Vec::new(), Vec::new());
    if value.encode(&mut bytes) && to_json(&bytes, &mut json).is_err() {
        json.clear();
    }
    json
}

#[cfg(test)]
#[path = "sending_tests.rs"]
mod tests;
