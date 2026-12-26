//! Writing to a repo in a space: an account here changes what it has there.
//!
//! Only the account's own sessions write, and only to its own repo. Each of
//! these goes the same way: the body is read with the store free, and then
//! the store is taken once, for all the rest, so that what is looked at is
//! still so when it is written. What is asked is refused in this order: for
//! its form, for being about someone else's repo, for a collection only the
//! server writes, for want of a scope, for what a record holds, and last for
//! what is or is not in the repo.
//!
//! Whether there is such a space at all is not asked, but of a space that is
//! the account's own. A repo in a space whose authority is elsewhere, or is
//! not one of its own, is written to all the same, and the space's authority
//! says when it is told whether it counts.

use super::host::spaces_off;
use super::notifier::News;
use super::{Call, Caller, Given, Office};
use crate::oauth::unix_micros;
use crate::respond::budget::{CREATE, DELETE, To, UPDATE, batch_points};
use crate::respond::procedure::{deactivated, next_rkey, read_then, record_field, validate_field};
use crate::respond::{
    App, Auth, Failure, JSON, Response, failed, field, internal, invalid, named, with,
    writes_closed,
};
use solarpds_drisl::{Cid, Value};
use solarpds_oauth::scope::{Action, SpaceNeed};
use solarpds_space::reserved;
use solarpds_store::space::{
    MAX_SPACE_RECORD, MAX_SPACE_WRITES, SpaceCommitted, SpaceError, SpaceWrite,
};
use solarpds_store::{BlobDifference, WriteError};
use solarpds_syntax::{Did, Nsid, RecordKey, RepoPath, SpaceRef};
use std::sync::MutexGuard;
use std::time::Duration;

/// How long the first write to a space waits for word of it to be taken, also
/// that of someone who has left it and comes back. An app asks the space's host
/// right after someone joins whether they have, and would be told no if the word
/// were still on its way.
const FIRST_WAITS: Duration = Duration::from_secs(3);

/// What taking everything out costs, as at the reference: it is one commit,
/// whatever there was.
const CLEAR: u64 = 1;

/// What the kinds of write in a batch are called, up to their last word.
const BATCH: &str = "com.atproto.space.applyWrites#";

/// Writes a new record.
pub(super) fn create_record(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    counted((office, call), caller, given, |_| CREATE, create)
}

/// Writes a record, in the place of the one that is there if there is one.
pub(super) fn put_record(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    counted((office, call), caller, given, |_| UPDATE, put)
}

/// Takes a record out. One that is not there is out already: nothing is
/// written then, and nobody told.
pub(super) fn delete_record(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    counted((office, call), caller, given, |_| DELETE, delete)
}

/// Makes several changes at once, or none of them.
pub(super) fn apply_writes(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    counted((office, call), caller, given, batch_points, apply)
}

/// Takes every record out that people wrote. In a repo of a space's own
/// authority, what its policy and its members are published as stays.
pub(super) fn clear_records(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    counted((office, call), caller, given, |_| CLEAR, clear)
}

/// Reads what is asked, takes what it costs by `points` off what the account
/// may write in an hour, and has `change` make it. The answer says what is left,
/// whatever else it says; or, if writes were closed after this one was let in,
/// when to come back: its body was still on its way when the server began to
/// wind down.
fn counted(
    (office, call): (Office<'_>, &Call),
    caller: &Caller,
    given: Given<'_>,
    points: impl FnOnce(&Value) -> u64,
    change: impl FnOnce(Writer<'_, '_>, &Value) -> Changed,
) -> Result<Response, Failure> {
    let Given::Json(sent) = given else {
        return Err(internal("a write in a space came with no JSON"));
    };
    let (turn, body, writer) = read_then(sent, || begin(office, caller));
    let (writer, body) = (writer?, body?);
    // An app that may write in no space is told by `change` what it lacks, in
    // the words the reference has, and uses up nothing of what there is.
    let left = if writer.auth.may_write_in_spaces() {
        let (account, points) = (&writer.auth.account, points(&body));
        let budget = writer.app.budget();
        Some(budget.spend(account, To::Space, points, sent.len())?)
    } else {
        None
    };
    let changed = change(writer, &body);
    // Whoever writes next need not wait for another server.
    drop(body);
    drop(turn);
    let answered = changed.map(|(response, first)| {
        if let Some(repo) = first {
            office.notifier.poke_and_wait(repo, FIRST_WAITS);
        }
        response
    });
    match (answered, left) {
        (Err(failure), _) if failure.may_be_closed() => {
            writes_closed(&office.app(), call.name).ok_or(failure)
        }
        (answered, Some(left)) => left.on(answered),
        (answered, None) => answered,
    }
}

/// What came of a write: the answer, and what [`Writer::tell`] returned.
type Changed = Result<(Response, Option<i64>), Failure>;

/// Someone who writes, with the store in hand.
struct Writer<'o, 'c> {
    /// Where the store and whoever tells others are.
    office: Office<'o>,
    /// Whose session it is.
    auth: &'c Auth,
    /// The store. It is not let go of until the write is done, so that what
    /// is looked at is still so when it is written.
    app: MutexGuard<'o, App>,
}

/// Takes the store and sees who asks. The session may have been ended while the
/// body was coming, and the account put to sleep: either is said before anything
/// that is wrong with the body.
fn begin<'o, 'c>(office: Office<'o>, caller: &'c Caller) -> Result<Writer<'o, 'c>, Failure> {
    let Caller::Account(auth) = caller else {
        return Err(internal("a stranger was let in to write in a space"));
    };
    let app = office.app();
    auth.still_there(&app)?;
    if app.store().account_status(&auth.account)?.is_some() {
        return Err(deactivated());
    }
    Ok(Writer { office, auth, app })
}

impl Writer<'_, '_> {
    /// Checks that `repo` is the account's own. Nobody writes to another's,
    /// whatever they have agreed to between them.
    fn owns(&self, repo: Did<'_>) -> Result<(), Failure> {
        if repo.as_str() == self.auth.account.did {
            Ok(())
        } else {
            Err(Failure::new(
                403,
                "Forbidden",
                "repo must match authenticated user",
            ))
        }
    }

    /// Checks that the person agreed to this app doing `action` to a record
    /// of `collection` in `space`, and that it is one people write.
    fn may(
        &self,
        space: SpaceRef<'_>,
        action: Action,
        collection: Nsid<'_>,
    ) -> Result<(), Failure> {
        written_by_people(collection)?;
        self.auth
            .may_space(space, SpaceNeed::Record(action, collection.as_str()))
    }

    /// Whether the account has a record at `path` in `space`.
    fn has(&self, space: SpaceRef<'_>, path: RepoPath<'_>) -> Result<bool, Failure> {
        let store = self.app.store();
        let Some(head) = store.space_head(&self.auth.account, space)? else {
            return Ok(false);
        };
        Ok(store.space_record(&head, path)?.is_some())
    }

    /// Writes to the account's repo in `space`. `None` if there was nothing
    /// to write.
    fn write(
        &self,
        space: SpaceRef<'_>,
        writes: &[SpaceWrite<'_>],
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        self.app
            .store()
            .space_write(&self.auth.account, space, writes, unix_micros())
    }

    /// The refusal of a write by the store.
    fn refused(&self, writes: &[SpaceWrite<'_>], why: SpaceError) -> Failure {
        let path = |i: usize| {
            writes
                .get(i)
                .map_or_else(String::new, |write| write.path().to_string())
        };
        match why {
            SpaceError::NoSpace => super::caller::no_space(),
            SpaceError::NoRecord(i) => named(
                "RecordNotFound",
                format!("There is no record at {}.", path(i)),
            ),
            SpaceError::RecordExists(i) => named(
                "RecordAlreadyExists",
                format!("There is a record at {} already.", path(i)),
            ),
            SpaceError::SpacesOff => spaces_off(self.office, &self.auth.account.did),
            // A reserved collection was refused before this by name, and too
            // many writes by number. The others are bounds of the store's own.
            SpaceError::Reserved(_) | SpaceError::TooMany(_) => invalid(why.to_string()),
            SpaceError::Write(why) => match why {
                WriteError::Deactivated => deactivated(),
                WriteError::BlobNotFound(..) => named("BlobNotFound", why.to_string()),
                WriteError::BlobDiffers(_, _, BlobDifference::Type { .. }) => {
                    named("InvalidMimeType", why.to_string())
                }
                WriteError::BlobDiffers(_, _, BlobDifference::Size { .. }) => {
                    named("InvalidSize", why.to_string())
                }
                WriteError::InvalidRecord(..) => invalid(why.to_string()),
                WriteError::Store(why) => why.into(),
                why => internal(why),
            },
            SpaceError::Store(why) => why.into(),
            why => internal(why),
        }
    }

    /// Lets the store go, and has those who are to hear of a commit told of
    /// it. It is on the disk by then. Returns the repo's number if word of it
    /// is to be waited for, up to [`FIRST_WAITS`], before the write is
    /// answered.
    ///
    /// Who listens to a space of an account here is told with the store in
    /// hand, so that of two writes at the same moment the first step is told
    /// of first.
    fn tell(self, space: SpaceRef<'_>, done: Option<&SpaceCommitted>) -> Option<i64> {
        let Writer { office, auth, app } = self;
        let done = done?;
        if let Some(step) = done.step {
            let news = News::Wrote {
                did: auth.account.did.clone(),
                rev: done.rev,
                data: done.data,
            };
            office.notifier.changed(space.as_str(), news, step);
        }
        drop(app);
        // Someone elsewhere has yet to hear: the space's host or, for a space
        // of an account here that leaves it to an app who may write, that app.
        if !done.told && !done.first {
            office.notifier.poke();
        }
        (!done.told && done.first).then_some(done.repo)
    }
}

/// A record that is to be written.
struct Record {
    /// It, as canonical DRISL.
    bytes: Vec<u8>,
    /// What checking it against its lexicon found, if it was checked.
    status: Option<&'static str>,
}

impl Record {
    /// The record `holder` has by this name, for this place in a repo. It is
    /// checked as one for a public repo is, and by two rules more: one of the
    /// old kind of reference to a blob is refused, since nobody could tell
    /// whose blob it is, and so is one too large for a reader to take.
    fn of(
        app: &App,
        holder: &Value,
        name: &str,
        (collection, rkey): (Nsid<'_>, &str),
        validate: Option<bool>,
    ) -> Result<Record, Failure> {
        let at = (collection.as_str(), rkey);
        let (bytes, status) = record_field(app, holder, name, at, validate)?;
        if bytes.len() > MAX_SPACE_RECORD {
            return Err(invalid(format!(
                "Record too large: {} bytes, max {MAX_SPACE_RECORD}",
                bytes.len()
            )));
        }
        if let Some(cid) = holder.get(name).and_then(old_blob) {
            return Err(invalid(format!("Legacy blobs are not allowed ({cid})")));
        }
        Ok(Record { bytes, status })
    }
}

/// The CID of the first reference to a blob of the old kind in a value, which
/// is a map of `cid` and `mimeType` and nothing else.
fn old_blob(value: &Value) -> Option<&str> {
    // As deep as JSON is let be, which was seen to when it was read.
    match value {
        Value::Array(items) => items.iter().find_map(old_blob),
        Value::Map(map) => {
            if map.len() == 2
                && let Some(Value::Text(cid)) = map.get("cid")
                && let Some(Value::Text(mime)) = map.get("mimeType")
                && !mime.is_empty()
                && solarpds_lexicon::formats::cid(cid)
            {
                return Some(cid);
            }
            map.values().find_map(old_blob)
        }
        _ => None,
    }
}

/// A field of a body that is text, or `None` if it is not there. Anything
/// else in its place is refused, and not taken for nothing: a client that
/// gave a number for a record key did not ask for one to be made up.
fn words<'v>(value: &'v Value, name: &str) -> Result<Option<&'v str>, Failure> {
    match value.get(name) {
        None => Ok(None),
        Some(Value::Text(text)) => Ok(Some(text)),
        Some(_) => Err(invalid(format!("{name} must be a string"))),
    }
}

/// The same, which has to be there.
fn required<'v>(value: &'v Value, name: &str) -> Result<&'v str, Failure> {
    words(value, name)?.ok_or_else(|| invalid(format!("{name} is required")))
}

/// The space and the repo a body names, which each of these has to.
fn target(body: &Value) -> Result<(SpaceRef<'_>, Did<'_>), Failure> {
    let space = SpaceRef::new(required(body, "space")?)
        .map_err(|_| invalid("space must be the name of a space, as at:space/did/type/key"))?;
    let repo = Did::new(required(body, "repo")?).map_err(|_| invalid("repo must be a DID"))?;
    Ok((space, repo))
}

/// The collection that a write names.
fn collection(value: &Value) -> Result<Nsid<'_>, Failure> {
    Nsid::new(required(value, "collection")?)
        .map_err(|_| invalid("collection must be a valid NSID"))
}

/// The record key that a write names, if it does.
fn rkey(value: &Value) -> Result<Option<&str>, Failure> {
    let rkey = words(value, "rkey")?;
    if rkey.is_some_and(|rkey| RecordKey::new(rkey).is_err()) {
        return Err(invalid("rkey must be a valid record key"));
    }
    Ok(rkey)
}

/// The record key that a write names, which it has to.
fn rkey_there(value: &Value) -> Result<&str, Failure> {
    rkey(value)?.ok_or_else(|| invalid("rkey is required"))
}

/// Checks that `value` has a record by this name, whatever is in it.
fn has_record(value: &Value, name: &str) -> Result<(), Failure> {
    match value.get(name) {
        Some(Value::Map(_)) => Ok(()),
        Some(_) => Err(invalid(format!("{name} must be an object"))),
        None => Err(invalid(format!("{name} is required"))),
    }
}

/// Refuses a collection that only this server writes, from what a space's
/// authority has set.
fn written_by_people(collection: Nsid<'_>) -> Result<(), Failure> {
    if reserved(collection) {
        Err(invalid(format!(
            "{collection} records are published by the PDS from a space's configuration and \
             cannot be written directly"
        )))
    } else {
        Ok(())
    }
}

/// A record's path from its two halves, each of which has been checked. They
/// can still be too long together.
fn path_of(path: &str) -> Result<RepoPath<'_>, Failure> {
    RepoPath::new(path).map_err(|_| invalid("collection and rkey are not a record's place"))
}

/// Adds to `out` what is said of a record that was written: its URI, its CID
/// and what checking it against its lexicon found.
fn written(
    out: &mut Vec<u8>,
    (space, did, path): (SpaceRef<'_>, &str, &str),
    cid: Option<&Cid>,
    status: Option<&str>,
) -> Result<(), Failure> {
    let cid = cid.ok_or_else(|| internal("a record in a space was written and has no CID"))?;
    field(out, "uri", &format!("{space}/{did}/{path}"));
    out.push(b',');
    field(out, "cid", &cid.to_string());
    if let Some(status) = status {
        out.push(b',');
        field(out, "validationStatus", status);
    }
    Ok(())
}

/// The answer to a write that was made, unless something could not be said of
/// it. Word of it goes out all the same, so that is no error to stop at.
fn answer(said: Result<(), Failure>, out: Vec<u8>) -> Response {
    said.map_or_else(|why| failed(&why), |()| with(200, JSON, out))
}

/// The answer to a write of one record.
fn one_written(
    writer: Writer<'_, '_>,
    space: SpaceRef<'_>,
    path: &str,
    status: Option<&str>,
    done: Option<&SpaceCommitted>,
) -> Changed {
    let cid = done.and_then(|done| done.cids.first()?.as_ref());
    let mut out = b"{".to_vec();
    let did = &writer.auth.account.did;
    let said = written(&mut out, (space, did, path), cid, status);
    out.push(b'}');
    let first = writer.tell(space, done);
    Ok((answer(said, out), first))
}

/// The answer to a write that has nothing to say, which is an empty object
/// and not an empty body.
fn done() -> Response {
    with(200, JSON, b"{}".to_vec())
}

/// [`create_record`], but for what it costs.
fn create(writer: Writer<'_, '_>, body: &Value) -> Changed {
    let (space, repo) = target(body)?;
    let collection = collection(body)?;
    let rkey = rkey(body)?.map_or_else(next_rkey, str::to_owned);
    let validate = validate_field(body)?;
    has_record(body, "record")?;

    writer.owns(repo)?;
    writer.may(space, Action::Create, collection)?;
    let at = (collection, rkey.as_str());
    let record = Record::of(&writer.app, body, "record", at, validate)?;
    let path = format!("{collection}/{rkey}");
    let writes = [SpaceWrite::Create {
        path: path_of(&path)?,
        record: &record.bytes,
    }];
    let done = writer
        .write(space, &writes)
        .map_err(|why| writer.refused(&writes, why))?;
    one_written(writer, space, &path, record.status, done.as_ref())
}

/// [`put_record`], but for what it costs.
fn put(writer: Writer<'_, '_>, body: &Value) -> Changed {
    let (space, repo) = target(body)?;
    let collection = collection(body)?;
    let rkey = rkey_there(body)?;
    let validate = validate_field(body)?;
    has_record(body, "record")?;

    writer.owns(repo)?;
    written_by_people(collection)?;
    let path = format!("{collection}/{rkey}");
    let place = path_of(&path)?;
    let mut again = true;
    loop {
        // An app that may only change what is there is asked for no more than
        // that where there is something, and one that may only add likewise.
        let there = writer.has(space, place)?;
        let action = if there {
            Action::Update
        } else {
            Action::Create
        };
        writer.may(space, action, collection)?;
        let record = Record::of(&writer.app, body, "record", (collection, rkey), validate)?;
        let bytes = &record.bytes;
        let writes = [if there {
            SpaceWrite::Update {
                path: place,
                record: bytes,
            }
        } else {
            SpaceWrite::Create {
                path: place,
                record: bytes,
            }
        }];
        match writer.write(space, &writes) {
            Ok(done) => return one_written(writer, space, &path, record.status, done.as_ref()),
            // The command line has a store of its own open on the same file,
            // and may have made or taken away the record since the look.
            Err(SpaceError::NoRecord(_) | SpaceError::RecordExists(_)) if again => again = false,
            Err(why) => return Err(writer.refused(&writes, why)),
        }
    }
}

/// [`delete_record`], but for what it costs.
fn delete(writer: Writer<'_, '_>, body: &Value) -> Changed {
    let (space, repo) = target(body)?;
    let collection = collection(body)?;
    let rkey = rkey_there(body)?;

    writer.owns(repo)?;
    writer.may(space, Action::Delete, collection)?;
    let path = format!("{collection}/{rkey}");
    let writes = [SpaceWrite::Delete {
        path: path_of(&path)?,
        or_nothing: true,
    }];
    let first = match writer.write(space, &writes) {
        Ok(done) => writer.tell(space, done.as_ref()),
        // No space, and so no record in it.
        Err(SpaceError::NoSpace) => None,
        Err(why) => return Err(writer.refused(&writes, why)),
    };
    Ok((done(), first))
}

/// One write of a batch as it was asked for.
struct Asked<'v> {
    /// What it does.
    action: Action,
    /// The collection.
    collection: Nsid<'v>,
    /// The record key, made up here if none was given.
    rkey: String,
    /// What was asked, with the record in it if there is one.
    holder: &'v Value,
}

impl<'v> Asked<'v> {
    /// Reads one, as far as its form goes.
    fn read(holder: &'v Value) -> Result<Asked<'v>, Failure> {
        let kind = words(holder, "$type")?.and_then(|kind| kind.strip_prefix(BATCH));
        let action = match kind {
            Some("create") => Action::Create,
            Some("update") => Action::Update,
            Some("delete") => Action::Delete,
            _ => {
                return Err(invalid(
                    "each write must be a create, an update or a delete",
                ));
            }
        };
        let collection = collection(holder)?;
        let rkey = match rkey(holder)? {
            Some(rkey) => rkey.to_owned(),
            None if action == Action::Create => next_rkey(),
            None => return Err(invalid("rkey is required")),
        };
        if action != Action::Delete {
            has_record(holder, "value")?;
        }
        Ok(Asked {
            action,
            collection,
            rkey,
            holder,
        })
    }

    /// The name its result goes by.
    fn result(&self) -> String {
        let kind = match self.action {
            Action::Create => "createResult",
            Action::Update => "updateResult",
            Action::Delete => "deleteResult",
        };
        format!("{BATCH}{kind}")
    }
}

/// [`apply_writes`], but for what it costs.
fn apply(writer: Writer<'_, '_>, body: &Value) -> Changed {
    let (space, repo) = target(body)?;
    let validate = validate_field(body)?;
    let asked = match body.get("writes") {
        Some(Value::Array(writes)) => writes
            .iter()
            .map(Asked::read)
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(invalid("writes must be an array")),
        None => return Err(invalid("writes is required")),
    };

    writer.owns(repo)?;
    if asked.len() > MAX_SPACE_WRITES {
        return Err(invalid(format!("Too many writes. Max: {MAX_SPACE_WRITES}")));
    }
    // What is wrong with any record is said before what may not be done.
    let mut records = Vec::with_capacity(asked.len());
    for one in &asked {
        records.push(if one.action == Action::Delete {
            None
        } else {
            let at = (one.collection, one.rkey.as_str());
            Some(Record::of(&writer.app, one.holder, "value", at, validate)?)
        });
    }
    for one in &asked {
        writer.may(space, one.action, one.collection)?;
    }

    let paths: Vec<String> = asked
        .iter()
        .map(|one| format!("{}/{}", one.collection, one.rkey))
        .collect();
    let mut writes = Vec::with_capacity(asked.len());
    for ((one, path), record) in asked.iter().zip(&paths).zip(&records) {
        let path = path_of(path)?;
        writes.push(match (one.action, record) {
            (Action::Create, Some(Record { bytes, .. })) => SpaceWrite::Create {
                path,
                record: bytes,
            },
            (Action::Update, Some(Record { bytes, .. })) => SpaceWrite::Update {
                path,
                record: bytes,
            },
            _ => SpaceWrite::Delete {
                path,
                or_nothing: false,
            },
        });
    }
    // An empty batch writes nothing, and so does not ask whether the space is
    // there.
    let done = if writes.is_empty() {
        None
    } else {
        writer
            .write(space, &writes)
            .map_err(|why| writer.refused(&writes, why))?
    };

    let mut out = b"{\"results\":[".to_vec();
    let mut said = Ok(());
    let cids = done.as_ref().map_or(&[][..], |done| &done.cids);
    for (i, ((one, path), record)) in asked.iter().zip(&paths).zip(&records).enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.push(b'{');
        field(&mut out, "$type", &one.result());
        if let Some(record) = record {
            out.push(b',');
            let place = (space, writer.auth.account.did.as_str(), path.as_str());
            let cid = cids.get(i).and_then(Option::as_ref);
            said = said.and(written(&mut out, place, cid, record.status));
        }
        out.push(b'}');
    }
    out.extend_from_slice(b"]}");
    // The commit is made, so whoever is to hear of it does whatever else.
    let first = writer.tell(space, done.as_ref());
    Ok((answer(said, out), first))
}

/// [`clear_records`], but for what it costs.
fn clear(writer: Writer<'_, '_>, body: &Value) -> Changed {
    let (space, repo) = target(body)?;

    writer.owns(repo)?;
    let auth = writer.auth;
    // One that may take nothing out there is told so before anybody looks. What
    // it is told would say else whether the person has written there, and where.
    auth.may_space(space, SpaceNeed::SomeRecords(Action::Delete))?;
    let may = |collection: &str| {
        let need = SpaceNeed::Record(Action::Delete, collection);
        auth.may_space(space, need)
    };
    let cleared = writer.app.store().space_clear(
        &auth.account,
        space,
        &|collection| may(collection.as_str()).is_ok(),
        unix_micros(),
    );
    let first = match cleared {
        Ok(cleared) => writer.tell(space, cleared.as_ref()),
        Err(SpaceError::NoSpace) => None,
        Err(SpaceError::NotAllowed(collection)) => {
            may(&collection)?;
            return Err(internal("a collection may be cleared and may not"));
        }
        Err(why) => return Err(writer.refused(&[], why)),
    };
    Ok((done(), first))
}

#[cfg(test)]
#[path = "writes_tests.rs"]
mod tests;
