//! Moving: a repo or a space taken in from another server, or given to one.
//!
//! An archive goes to a file that has no name as it comes, with nothing held
//! but one piece of it, and is only looked at once all of it is here. It is
//! read over a connection of its own to the store, so that others are answered
//! meanwhile: a repo is staged a little at a time and put in its place by one
//! short transaction, and what is kept of a space is small enough for one.
//!
//! All of this works for an account that is not active, whether or not its
//! spaces are on: when an account moves, its identity still names the other
//! server. One that is active and whose spaces are not on is refused with an
//! archive what it is refused in any other way.

use super::caller::no_space;
use super::host::spaces_off;
use super::notifier::News;
use super::{Call, Caller, Given, Office};
use crate::moving::takes;
use crate::oauth::{hold, unix_micros};
use crate::respond::procedure::nothing;
use crate::respond::{Auth, Body, Failure, Response, internal, invalid, named};
use solarpds_oauth::scope::{Action, ManageOp, SpaceNeed};
use solarpds_space::meta::{Entry, MetaError, Reader};
use solarpds_space::{Policy, PolicyError, star};
use solarpds_store::space::{
    Bound, MAX_MEMBERS, MAX_SPACES, MAX_UNHEARD, MAX_WRITERS, SpaceError, archive_head,
    archive_whole,
};
use solarpds_store::{Account, Error, Store};
use solarpds_syntax::SpaceRef;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How many archives are taken in at once. Each can have as much of the disk
/// as the largest may, for as long as whoever sends it takes.
const MOST: usize = 4;

/// How many of those can be for one account, so that no app of one person's
/// keeps everyone else from moving in.
const MOST_EACH: usize = 2;

/// How much of an archive is held at once on its way to or from a file, in
/// bytes.
const PIECE: usize = 32 * 1024;

/// How much of what comes through a door is counted there at once, in bytes. Each time is a
/// write to the store, which waits for the disk.
const COUNTED_EACH: u64 = 8 * 1024 * 1024;

/// How long it takes at the most, while something comes, until that is counted.
const COUNTED_EVERY: Duration = Duration::from_secs(10);

/// How large an archive that is given out can be and still be put together in
/// memory, in bytes. Nearly all of them are smaller, and then none is kept from
/// leaving by a disk that is full.
const IN_MEMORY: usize = 256 * 1024;

/// The type of an archive.
const STAR: &str = "application/vnd.dasl.star";

/// Whose archives are being taken in, by the accounts' numbers.
#[derive(Debug, Default)]
pub(crate) struct Intakes(Mutex<Vec<i64>>);

/// One of the places for taking an archive in, until it is dropped.
struct Intake<'a> {
    /// All of them.
    all: &'a Intakes,
    /// The account's number.
    account: i64,
}

impl Intakes {
    /// None.
    pub(crate) const fn new() -> Intakes {
        Intakes(Mutex::new(Vec::new()))
    }

    /// Takes a place for an account, or says that it has to wait for one.
    fn begin(&self, account: i64) -> Result<Intake<'_>, Failure> {
        let mut all = hold(&self.0);
        let own = all.iter().filter(|one| **one == account).count();
        if own >= MOST_EACH || all.len() >= MOST {
            return Err(Failure::new(
                503,
                "ServiceUnavailable",
                "This server is taking in as many archives as it can at once. Try again shortly.",
            ));
        }
        all.push(account);
        Ok(Intake { all: self, account })
    }
}

impl Drop for Intake<'_> {
    fn drop(&mut self) {
        let mut all = hold(&self.all.0);
        if let Some(at) = all.iter().position(|one| *one == self.account) {
            all.swap_remove(at);
        }
    }
}

/// Takes in a repo from an archive, in the place of what is there.
///
/// It takes leave to do anything at all in the space, whatever is in the
/// archive, since all that the account has there is replaced.
pub(super) fn import_repo(
    office: Office<'_>,
    _: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let auth = account(caller)?;
    let _place = office.memory.spaces.intakes.begin(auth.account.id)?;
    let mut file = receive(office, auth, given)?;
    let head = archive_head(&mut file).map_err(repo_refused)?;
    let space = reference(&head.space)?;
    if let Err(refused) = may_replace(office, auth, space, &head.did) {
        // Whoever sends a bad archive is told that, whatever else is wrong.
        rewind(&mut file)?;
        archive_whole(&mut file).map_err(repo_refused)?;
        return Err(refused);
    }

    let mut store = office.app().store().another()?;
    let mut again = true;
    let done = loop {
        rewind(&mut file)?;
        let mut input = WhileThere {
            file: &mut file,
            office,
            auth,
            ended: None,
        };
        let done = store.space_import_repo(&auth.account, space, &mut input, unix_micros());
        if let Some(ended) = input.ended {
            return Err(ended);
        }
        match done {
            // Written to meanwhile: what was written goes, as it would have a
            // moment before.
            Err(SpaceError::Overtaken) if again => again = false,
            other => break other.map_err(repo_refused)?,
        }
    };
    match done.step {
        Some(step) => {
            let news = News::Wrote {
                did: auth.account.did.clone(),
                rev: done.rev,
                data: done.data,
            };
            office.notifier.changed(space.as_str(), news, step);
        }
        None => office.notifier.poke(),
    }
    Ok(nothing())
}

/// Takes in what is kept of a space, its policy with its members and writers,
/// in the place of what is there. This is how a space comes to be here.
pub(super) fn import_space_meta(
    office: Office<'_>,
    _: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let auth = account(caller)?;
    let _place = office.memory.spaces.intakes.begin(auth.account.id)?;
    let mut file = receive(office, auth, given)?;
    let (space, policy) = read_meta(&mut file).map_err(meta_refused)?;
    let space = reference(&space)?;
    auth.may_space(space, SpaceNeed::Manage(ManageOp::Create))?;
    own(auth, space)?;
    auth.may_space(space, SpaceNeed::Manage(ManageOp::Update))?;
    let Some(policy) = policy else {
        return Err(unsupported());
    };

    rewind(&mut file)?;
    let store = {
        let app = office.app();
        auth.still_there(&app)?;
        if nobody_could_check(app.store(), &auth.account, Some(&policy))? {
            None
        } else {
            Some(app.store().another()?)
        }
    };
    let store = store.ok_or_else(|| spaces_off(office, &auth.account.did))?;
    let changed = store
        .space_meta_import(&auth.account, space, &mut file, unix_micros())
        .map_err(meta_refused)?;
    let did = auth.account.did.as_str();
    office.notifier.all_changed(space.as_str(), did, &changed);
    // Others here who write in it may be judged anew.
    office.notifier.poke();
    Ok(nothing())
}

/// Gives what is kept of a space, its policy with its members and writers.
pub(super) fn export_space_meta(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let auth = account(caller)?;
    let params = call.params();
    let space = params.required("space")?;
    let space = SpaceRef::new(&space)
        .map_err(|_| invalid("The space parameter is not a reference to a space."))?;
    auth.may_space(space, SpaceNeed::ReadSelf)?;
    own(auth, space)?;

    let store = office.app().store().another()?;
    let hosted = store.hosted_space(space)?.ok_or_else(no_space)?;
    // For a move that this program makes later. What is asked for is given whether or
    // not that can be kept, as it cannot while nothing may be written.
    let _ = store.space_settings_given(&hosted.account, space);
    let mut out = Held {
        store: &store,
        bytes: Vec::new(),
        file: None,
        len: 0,
    };
    store
        .space_meta_export(&hosted, &mut out)
        .map_err(meta_refused)?;
    Ok(Response {
        status: 200,
        headers: vec![
            ("content-type", STAR.into()),
            ("access-control-allow-origin", "*".into()),
        ],
        body: out.body()?,
    })
}

/// The account that asks. The table lets nobody else ask these.
fn account(caller: &Caller) -> Result<&Auth, Failure> {
    match caller {
        Caller::Account(auth) => Ok(auth),
        Caller::Stranger => Err(internal("a stranger was let in to move an account")),
    }
}

/// A space's reference that has been found to be one.
fn reference(space: &str) -> Result<SpaceRef<'_>, Failure> {
    SpaceRef::new(space).map_err(|_| internal("an archive was read that names no space"))
}

/// Refuses whoever is not the authority of a space.
fn own(auth: &Auth, space: SpaceRef<'_>) -> Result<(), Failure> {
    if space.authority().as_str() == auth.account.did {
        Ok(())
    } else {
        Err(not_the_authority())
    }
}

/// Whether the caller may put an archive of the repo of `did` in the place of
/// what they have in this space. The store is let go of before this is answered:
/// whoever is refused has all of the archive read after it.
fn may_replace(
    office: Office<'_>,
    auth: &Auth,
    space: SpaceRef<'_>,
    did: &str,
) -> Result<(), Failure> {
    if did != auth.account.did {
        return Err(named(
            "RepoMismatch",
            "The archive is of another account's repo.".into(),
        ));
    }
    auth.may_space(space, SpaceNeed::Read)?;
    for action in [Action::Create, Action::Update, Action::Delete] {
        auth.may_space(space, SpaceNeed::Record(action, "*"))?;
    }
    let off = {
        let app = office.app();
        let store = app.store();
        let hosted = if own(auth, space).is_ok() {
            Some(store.hosted_space(space)?.ok_or_else(no_space)?)
        } else {
            None
        };
        let policy = match &hosted {
            Some(hosted) => Some(hosted.policy().ok_or_else(no_space)?),
            None => None,
        };
        nobody_could_check(store, &auth.account, policy)?
    };
    if off {
        return Err(spaces_off(office, &auth.account.did));
    }
    Ok(())
}

/// Whether others would read what an account has in a space, and could not check
/// it: the store refuses then what is written there, and takes an archive as it
/// is told. One that is not active is moving, and is asked nothing. `policy` is
/// the space's, if it is one of the account's own.
fn nobody_could_check(
    store: &Store,
    account: &Account,
    policy: Option<&Policy>,
) -> Result<bool, Failure> {
    Ok(policy != Some(&Policy::Personal)
        && store.account_status(account)?.is_none()
        && !store.spaces_on(account)?)
}

/// Puts a body in a file as it comes, to its end, and gives the file at its
/// start. The store is not held meanwhile.
///
/// What came through a door is counted there as it comes, since it is on the disk by then
/// whether or not the rest follows. If the door was closed, no more is read.
pub(crate) fn receive(office: Office<'_>, auth: &Auth, given: Given<'_>) -> Result<File, Failure> {
    let Given::Body(body) = given else {
        return Err(internal("an archive was not given as it comes"));
    };
    let mut file = office.app().store().scratch()?;
    let mut piece = vec![0; PIECE];
    let (mut uncounted, mut counted) = (0, Instant::now());
    loop {
        let came = match body.read(&mut piece) {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            came => came,
        };
        let n = *came.as_ref().unwrap_or(&0);
        let all = piece.get(..n).unwrap_or_default();
        file.write_all(all).map_err(Error::Io)?;
        uncounted += n as u64;
        if n == 0 || uncounted >= COUNTED_EACH || counted.elapsed() >= COUNTED_EVERY {
            takes(&*office.app_to_write()?, auth, uncounted)?;
            (uncounted, counted) = (0, Instant::now());
        }
        match came {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return Err(invalid("The archive did not come whole.")),
        }
    }
    rewind(&mut file)?;
    Ok(file)
}

/// Goes back to the start of a file.
pub(crate) fn rewind(file: &mut File) -> Result<(), Failure> {
    Ok(file.rewind().map_err(Error::Io)?)
}

/// An archive of a repo, read for as long as the session it came with is there.
/// It is asked at the archive's end, right before what was read of it takes the
/// place of the repo, since that can be minutes after it was asked first.
struct WhileThere<'a> {
    /// The archive.
    file: &'a mut File,
    /// Where to ask.
    office: Office<'a>,
    /// The session.
    auth: &'a Auth,
    /// What to say if it has ended.
    ended: Option<Failure>,
}

impl Read for WhileThere<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(out)?;
        if n == 0
            && let Err(ended) = self.auth.still_there(&self.office.app())
        {
            self.ended = Some(ended);
            return Err(io::Error::other("the session has ended"));
        }
        Ok(n)
    }
}

/// Reads an archive of what is kept of a space to its end, and says which space
/// that is and what its policy is, if it is one that is known here. Of one that
/// is not, no more can be said than that the archive is whole.
fn read_meta(file: &mut File) -> Result<(String, Option<Policy>), SpaceError> {
    let (mut space, mut policy, mut known) = (String::new(), None, true);
    let mut reader = Reader::new();
    let mut rest = star::Reader::in_any_order(star::LIMITS);
    let star = |e| SpaceError::Meta(MetaError::Star(e));
    let mut piece = vec![0; PIECE];
    loop {
        let n = file.read(&mut piece).map_err(Error::Io)?;
        if n == 0 {
            break;
        }
        let came = piece.get(..n).unwrap_or_default();
        reader.feed(came);
        while known {
            match reader.next() {
                Ok(Some(Entry::Space(named))) => space = named.as_str().to_owned(),
                Ok(Some(Entry::Policy(read))) => policy = Some(read),
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(MetaError::Policy(PolicyError::Unsupported)) => known = false,
                Err(e) => return Err(SpaceError::Meta(e)),
            }
        }
        rest.feed(came);
        while rest.next().map_err(star)?.is_some() {}
    }
    rest.finish().map_err(star)?;
    if known {
        reader.finish().map_err(SpaceError::Meta)?;
    }
    Ok((space, policy.filter(|_| known)))
}

/// An archive on its way out: in memory while it is small, and from then on in
/// a file.
struct Held<'a> {
    /// Beside which the file is made.
    store: &'a Store,
    /// What there is, if it is not in a file.
    bytes: Vec<u8>,
    /// The file.
    file: Option<File>,
    /// How many bytes there are.
    len: u64,
}

impl Write for Held<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.file.is_none() && self.bytes.len() + bytes.len() > IN_MEMORY {
            let mut file = self.store.scratch().map_err(|e| match e {
                Error::Io(e) => e,
                e => io::Error::other(e),
            })?;
            file.write_all(&std::mem::take(&mut self.bytes))?;
            self.file = Some(file);
        }
        match &mut self.file {
            Some(file) => file.write_all(bytes)?,
            None => self.bytes.extend_from_slice(bytes),
        }
        self.len += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Held<'_> {
    /// All of it, as the body of an answer.
    fn body(self) -> Result<Body, Failure> {
        match self.file {
            None => Ok(Body::Bytes(self.bytes)),
            Some(file) => Ok(Body::File(Arc::new(file), self.len)),
        }
    }
}

/// The refusal of who is not a space's authority.
fn not_the_authority() -> Failure {
    named(
        "NotAuthorized",
        "Only the account whose space it is may do this.".into(),
    )
}

/// The refusal of a policy that nobody here could hold a space to.
fn unsupported() -> Failure {
    named("UnsupportedPolicy", PolicyError::Unsupported.to_string())
}

/// Why an archive of a repo was not taken in.
fn repo_refused(e: SpaceError) -> Failure {
    refused(e, "InvalidRepoFile")
}

/// Why an archive of a space was not taken in, or not made.
fn meta_refused(e: SpaceError) -> Failure {
    refused(e, "InvalidSpaceMeta")
}

/// The refusal for an error of the store, where `bad` is the name for an archive
/// that is no good.
fn refused(e: SpaceError, bad: &'static str) -> Failure {
    let busy = |message: &'static str| Failure::new(503, "ServiceUnavailable", message);
    match e {
        SpaceError::Store(e) => e.into(),
        SpaceError::Overtaken => busy(
            "The repo was written to while the archive was being taken in, and nothing was taken \
             from it. Try again once whatever writes to it is done.",
        ),
        SpaceError::NoSpace | SpaceError::Deleted => no_space(),
        SpaceError::NotTheAuthority => not_the_authority(),
        SpaceError::Meta(MetaError::Policy(PolicyError::Unsupported)) => unsupported(),
        SpaceError::Archive(e) => named(bad, e.to_string()),
        SpaceError::Meta(e) => named(bad, e.to_string()),
        SpaceError::FutureRev => named(
            bad,
            "The archive has a revision that is more than five minutes ahead of this server's \
             clock."
                .into(),
        ),
        SpaceError::TooMany(bound) => invalid(too_many(bound)),
        e => internal(e),
    }
}

/// What there would be too many of.
fn too_many(bound: Bound) -> String {
    match bound {
        Bound::Members => {
            format!("A space can have at most {MAX_MEMBERS} members here, and this has more.")
        }
        Bound::Writers => {
            format!("A space can have at most {MAX_WRITERS} writers here, and this has more.")
        }
        Bound::Spaces => {
            format!("An account can have at most {MAX_SPACES} spaces of its own here.")
        }
        Bound::Unheard => format!(
            "The account has {MAX_UNHEARD} repos in spaces whose servers have never answered. It \
             can have no more until one of them does."
        ),
        Bound::Writes | Bound::Listeners | Bound::Revoked => {
            "There is more in the archive than can be kept here.".into()
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
#[path = "moving_tests.rs"]
mod tests;
