//! Hearing from other servers that something has changed. What is said here
//! is signed by the account it is about, or by the space's authority, whose
//! server sends it.
//!
//! Word that a repo has changed is taken by [`accept`], which is the one way
//! into a space's set of writers but for a commit made here. The notifier
//! comes the same way with what it hears when it asks, and with a repo here
//! that an app has to be asked about.
//!
//! Whoever sends word has shown that they have an account somewhere, and no
//! more. So a space that is not here and one that is not for them come to the
//! same answer.

use super::managed::access;
use super::memory::short;
use super::notifier::News;
use super::{Call, Caller, Given, Office, caller, passing};
use crate::busy;
use crate::oauth::{Errand, Missing, hold};
use crate::respond::procedure::nothing;
use crate::respond::{Failure, Response, internal, invalid, named};
use solarpds_drisl::{Value, from_json};
use solarpds_space::{Access, Decision, Member, Policy};
use solarpds_store::space::{Bound, Hosted, SpaceError};
use solarpds_store::{Error, Store};
use solarpds_syntax::{Did, SpaceRef, Tid};

/// The most credentials one notice may take back.
const MOST_AT_ONCE: usize = 100;

/// How often a space is looked at again because its policy was changed while
/// an app was asked under the last one.
const TRIES: usize = 3;

/// A body longer than this is taken apart one at a time: see
/// [`crate::oauth::Memory::parsing`].
const LONG: usize = 1024;

/// How long whoever took back more credentials than are kept has to wait, in
/// seconds: until the first of them have ended by themselves.
const UNTIL_FORGOTTEN: u64 = 3600;

/// Someone who writes in a space kept here has written.
///
/// Every refusal from the look at the space on is the one that a space gets
/// which is not here.
pub(super) fn repo_update(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let body = body(office, call, given)?;
    let word = form(office, call, word(&body))?;
    let notice = caller::repo_notice(office, call, word.space, word.repo, word.rev)?;
    let hosted = notice.hosted.as_ref().ok_or_else(caller::no_space)?;
    let mut errand = office.errand(call);
    let known = Some((hosted.clone(), notice.member));
    match accept(office, &mut errand, &word, known) {
        Ok(()) => Ok(nothing()),
        Err(Refused::No) => Err(caller::no_space()),
        Err(Refused::Future) => Err(named("FutureRev", "Repo revision is in the future".into())),
        // An app that cannot be asked has not said no. To say so for it would
        // be the end of this word for the server that sends it.
        Err(Refused::App(why)) => Err(passing(&why).unwrap_or_else(|| {
            Failure::new(
                503,
                "ServiceUnavailable",
                "whoever says who may write there gave no answer that this server can go by: try \
                 again later",
            )
        })),
        Err(Refused::Here(why)) => Err(why),
    }
}

/// A space's authority takes back credentials it gave. While writes are
/// closed, or the disk takes nothing, they are remembered until the server
/// stops, and the answer is to say it again later.
pub(super) fn credentials_revoked(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let body = body(office, call, given)?;
    let (space, jtis) = form(office, call, taken_back(&body))?;
    let has_repo = caller::revocation_notice(office, call, space)?;
    let (by, space, memory) = (space.authority(), space.as_str(), office.memory);
    if !has_repo {
        // No credential for that space opens anything here yet. It may once
        // somebody here has written there.
        let spaces = &memory.spaces;
        return if spaces.revoke_ahead(by.as_str(), space, &jtis, memory.now_ms()) {
            Ok(nothing())
        } else {
            Err(too_many_taken_back())
        };
    }
    let kept = {
        let app = office.app();
        let store = app.store();
        let open = store.power().is_ok_and(|power| power.state.writes_open());
        match store.space_revoke(space, &jtis, memory.spaces.now_micros()) {
            Err(SpaceError::TooMany(Bound::Revoked)) if open => {
                return Err(too_many_taken_back());
            }
            kept => kept,
        }
    };
    let Err(why) = kept else {
        return Ok(nothing());
    };
    // They are refused from here on all the same.
    if !memory.spaces.revoke(space, &jtis, memory.now_ms()) {
        return Err(too_many_taken_back());
    }
    if !matches!(
        why,
        SpaceError::Store(Error::WritesClosed) | SpaceError::TooMany(_)
    ) {
        let line = format!("writing down that credentials were taken back: {why}");
        office.notifier.say(memory.now_ms(), &line);
    }
    Err(Failure::new(
        503,
        "ServiceUnavailable",
        "the credentials are refused from now on, and that cannot be written down just now: say \
         it again later",
    ))
}

/// The refusal of more credentials taken back than are kept of one space, or
/// of one authority where nobody here has a repo in it.
fn too_many_taken_back() -> Failure {
    Failure::new(
        429,
        "RateLimitExceeded",
        "more credentials have been taken back than are remembered here: say it again later",
    )
    .after(UNTIL_FORGOTTEN)
}

/// The body of a notice, read.
fn body(office: Office<'_>, call: &Call, given: Given<'_>) -> Result<Value, Failure> {
    let Given::Json(body) = given else {
        return Err(internal("a notice was handed on without its body"));
    };
    let read = {
        let _parsing = (body.len() > LONG).then(|| hold(&office.memory.parsing));
        from_json(body)
    };
    // That is over before a token is taken apart, which waits for the same.
    form(
        office,
        call,
        match read {
            Ok(value @ Value::Map(_)) => Ok(value),
            Ok(_) => Err(invalid("The body must be a JSON object.")),
            Err(why) => Err(invalid(format!("The body is not valid JSON: {why}"))),
        },
    )
}

/// What a body says, or why it is no such notice. Whoever has no service
/// token for this method is told that first: what the body of a notice looks
/// like is of no use to them.
fn form<T>(office: Office<'_>, call: &Call, read: Result<T, Failure>) -> Result<T, Failure> {
    read.or_else(|why| caller::is_notice(office, call).and(Err(why)))
}

/// A part of a body that is text.
fn text<'b>(body: &'b Value, name: &str) -> Option<&'b str> {
    match body.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// The space a body is about.
fn space(body: &Value) -> Result<SpaceRef<'_>, Failure> {
    text(body, "space")
        .and_then(|space| SpaceRef::new(space).ok())
        .ok_or_else(|| invalid("\"space\" must be the reference of a space."))
}

/// Word of a repo's head.
#[derive(Debug, Clone, Copy)]
pub(super) struct Word<'w> {
    /// The space the repo is in.
    pub space: SpaceRef<'w>,
    /// Whose repo it is.
    pub repo: Did<'w>,
    /// The revision it is at.
    pub rev: Tid,
    /// Its digest at that revision.
    pub data: [u8; 32],
}

/// The word in a notice.
fn word(body: &Value) -> Result<Word<'_>, Failure> {
    let repo = text(body, "repo")
        .and_then(|did| Did::new(did).ok())
        .ok_or_else(|| invalid("\"repo\" must be a DID."))?;
    let rev = text(body, "repoRev")
        .and_then(|rev| Tid::parse(rev).ok())
        .ok_or_else(|| invalid("\"repoRev\" must be a revision."))?;
    let data = match body.get("data") {
        Some(Value::Bytes(data)) => data.as_slice().try_into().ok(),
        _ => None,
    };
    Ok(Word {
        space: space(body)?,
        repo,
        rev,
        data: data.ok_or_else(|| invalid("\"data\" must be a digest, of 32 bytes."))?,
    })
}

/// What a notice of credentials taken back says: the space they are for, and
/// what each is called.
fn taken_back(body: &Value) -> Result<(SpaceRef<'_>, Vec<&str>), Failure> {
    let wrong = || {
        invalid(format!(
            "\"credentials\" must be a list of 1 to {MOST_AT_ONCE} ids, and none of them empty."
        ))
    };
    let Some(Value::Array(all)) = body.get("credentials") else {
        return Err(wrong());
    };
    if all.is_empty() || all.len() > MOST_AT_ONCE {
        return Err(wrong());
    }
    let jtis: Option<Vec<&str>> = all
        .iter()
        .map(|one| match one {
            Value::Text(id) if !id.is_empty() => Some(id.as_str()),
            _ => None,
        })
        .collect();
    Ok((space(body)?, jtis.ok_or_else(wrong)?))
}

/// Why word was not taken.
#[derive(Debug)]
pub(super) enum Refused {
    /// There is no such space here, or it is not for this writer.
    No,
    /// The revision is from too far in the future.
    Future,
    /// The app that says who may write gave no answer. That is not a no,
    /// whatever came instead.
    App(Missing),
    /// Something stands in the way on this side, and this is what to say.
    Here(Failure),
}

impl From<SpaceError> for Refused {
    fn from(why: SpaceError) -> Refused {
        match why {
            SpaceError::NoSpace
            | SpaceError::Deleted
            | SpaceError::MayNotWrite
            | SpaceError::TooMany(_) => Refused::No,
            SpaceError::FutureRev => Refused::Future,
            SpaceError::Store(why) => why.into(),
            other => Refused::Here(internal(other)),
        }
    }
}

impl From<Error> for Refused {
    fn from(why: Error) -> Refused {
        Refused::Here(why.into())
    }
}

/// Takes word of a repo's head into the set of writers of a space here, if
/// the space's policy lets its writer. Word that is known already is taken
/// too, and changes nothing. Those who listen to the space are told of what
/// changed.
///
/// `known` is the space and what its writer may do there, as they were looked
/// up once the word had come: a writer who is taken out after that stays out.
/// If it is `None` they are looked up now.
///
/// It is called with the store free, and asks the app that manages the space
/// if there is one.
pub(super) fn accept(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    word: &Word<'_>,
    known: Option<(Hosted, Option<Member>)>,
) -> Result<(), Refused> {
    let (mut hosted, mut member) = match known {
        Some(known) => known,
        None => look(office.app().store(), word)?.ok_or(Refused::No)?,
    };
    // Where the space was when the word came.
    let since = hosted.rev;
    for _ in 0..TRIES {
        let policy = hosted.policy().ok_or(Refused::No)?;
        let asked = may(office, errand, &hosted, policy, word, member)?;
        let written = busy::write(office.mutex(), busy::REQUEST, &mut |store| {
            if store.account_status(&hosted.account)?.is_some() {
                return Ok(None);
            }
            let now = office.memory.spaces.now_micros();
            let step = store.space_wrote(&hosted, asked, word.repo, word.rev, &word.data, now);
            Ok(Some(match step {
                Ok(None) => Ok(()),
                Ok(Some(step)) => {
                    let news = News::Wrote {
                        did: word.repo.as_str().into(),
                        rev: word.rev,
                        data: word.data,
                    };
                    // With the store in hand, so that steps are told of in
                    // the order they were made in.
                    office.notifier.changed(&hosted.uri, news, step);
                    Ok(())
                }
                Err(SpaceError::Store(why)) => return Err(why),
                Err(why) => Err(why),
            }))
        })?;
        match written {
            // It was turned off while the app was asked, by a command, which
            // is a program of its own.
            None => return Err(Refused::Here(caller::not_active())),
            Some(Ok(())) => return Ok(()),
            // It is no longer the policy that the app was asked under.
            Some(Err(SpaceError::NotJudged)) => {}
            Some(Err(why)) => {
                if let SpaceError::TooMany(_) = why {
                    let line = format!(
                        "word of a writer was turned away from {}: {why}",
                        word.space
                    );
                    office.notifier.say(office.memory.now_ms(), &line);
                }
                return Err(why.into());
            }
        }
        (hosted, member) = look(office.app().store(), word)?.ok_or(Refused::No)?;
        hosted.rev = since;
    }
    Err(Refused::Here(Failure::new(
        503,
        "ServiceUnavailable",
        "who may write there is being changed: try again soon",
    )))
}

/// The space a word is about, if it is here, and what its writer may do there
/// if they are on the list.
pub(super) fn look(
    store: &Store,
    word: &Word<'_>,
) -> Result<Option<(Hosted, Option<Member>)>, Error> {
    let Some(hosted) = store.hosted_space(word.space)? else {
        return Ok(None);
    };
    let member = store.space_member(&hosted, word.repo)?;
    Ok(Some((hosted, member)))
}

/// Whether someone may write, asked of the app if it is for that to say.
/// Gives the policy that was gone by.
///
/// A writer who may not is refused here, before the store is asked for its
/// turn to write: they cost no more than somebody who names a space that is
/// not here.
fn may<'p>(
    office: Office<'_>,
    errand: &mut Errand<'_>,
    hosted: &Hosted,
    policy: &'p Policy,
    word: &Word<'_>,
    member: Option<Member>,
) -> Result<Option<&'p Policy>, Refused> {
    match policy.may(
        word.space.authority(),
        Some(word.repo),
        member,
        Access::Write,
    ) {
        Decision::Yes => return Ok(None),
        Decision::No => return Err(Refused::No),
        Decision::AskManagingApp => {}
    }
    let Policy::Managed { app, .. } = policy else {
        return Err(Refused::No);
    };
    let (active, known) = {
        let server = office.app();
        let store = server.store();
        (
            store.account_status(&hosted.account)?.is_none(),
            store.space_knows(hosted, word.repo)?,
        )
    };
    if !active {
        // Nobody can ask in the name of an account that may be elsewhere.
        return Err(Refused::Here(caller::not_active()));
    }
    if known {
        errand.is_known(short(&[word.repo.as_str()]));
    }
    let writer = Some(word.repo.as_str());
    let says = access(office, errand, hosted, app, writer, None).map_err(Refused::App)?;
    if says.write {
        Ok(Some(policy))
    } else {
        Err(Refused::No)
    }
}

#[cfg(test)]
#[path = "notify_tests.rs"]
mod tests;
