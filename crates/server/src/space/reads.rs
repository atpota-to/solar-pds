//! Reading a repo in a space: by the account whose it is, or by anyone the
//! space's authority has given a credential.
//!
//! What came with a credential is checked here, before anything is said of
//! whether the account has a repo in that space at all, and so is how a MAC
//! was asked for. Each question is refused in this order: for its form, for
//! who asks, for want of a scope, for the MAC, for a cursor nobody here made,
//! and last for what is not there.
//!
//! What an answer says of a repo is read inside one [`Store::snapshot`], the
//! commit or the record that a MAC is over with the rest, so that no write
//! can come between two parts of it. A listing is cut as [`super::page`] has
//! it. A whole repo is for [`super::whole`].

use super::caller::{Reader, reader};
use super::mac::mac;
use super::page::Page;
use super::{Call, Caller, Given, Office};
use crate::respond::{Body, Failure, JSON, Params, Response, field, internal, invalid, named};
use crate::respond::{safe_mime, with};
use solarpds_drisl::{Cid, to_json};
use solarpds_lexicon::formats;
use solarpds_oauth::scope::SpaceNeed;
use solarpds_space::{Commit, Profile, record_header};
use solarpds_store::Store;
use solarpds_store::space::{SpaceHead, SpaceOp};
use solarpds_syntax::{Did, Nsid, RecordKey, RepoPath, SpaceRef, Tid};
use std::borrow::Cow;
use std::fs::File;
use std::sync::Arc;

/// The space and the repo that a question names.
pub(super) struct Named<'q> {
    /// The space.
    space: Cow<'q, str>,
    /// Whose repo in it.
    repo: Cow<'q, str>,
}

impl<'q> Named<'q> {
    /// Those of a question, which has to have both.
    pub(super) fn of(params: &Params<'q>) -> Result<Named<'q>, Failure> {
        let named = Named {
            space: params.required("space")?,
            repo: params.required("repo")?,
        };
        named.both()?;
        Ok(named)
    }

    /// The two.
    pub(super) fn both(&self) -> Result<(SpaceRef<'_>, Did<'_>), Failure> {
        let repo = Did::new(&self.repo).map_err(|_| invalid("repo must be a DID"))?;
        Ok((space_named(&self.space)?, repo))
    }
}

/// The space of this name, if it is the name of one.
pub(super) fn space_named(name: &str) -> Result<SpaceRef<'_>, Failure> {
    SpaceRef::new(name)
        .map_err(|_| invalid("space must be the name of a space: at:space/did/type/key"))
}

/// Who is reading `repo` in `space`, once it is known that they may. An app of
/// the account's own has to have been let read what the account wrote there.
pub(super) fn let_read<'c>(
    office: Office<'_>,
    call: &Call,
    caller: &'c Caller,
    space: SpaceRef<'_>,
    repo: Did<'_>,
) -> Result<Reader<'c>, Failure> {
    let reader = reader(office, call, caller, space, repo)?;
    if let Reader::Account(auth) = &reader {
        auth.may_space(space, SpaceNeed::ReadSelf)?;
    }
    Ok(reader)
}

/// The refusal of a repo whose account is here and has never written in the
/// space.
pub(super) fn never_written(space: SpaceRef<'_>) -> Failure {
    let message = format!("Could not find repo for space: {space}");
    named("RepoNotFound", message)
}

/// The commit that a repo stands at.
pub(super) fn commit_of<'a>(space: SpaceRef<'a>, repo: Did<'a>, head: &SpaceHead) -> Commit<'a> {
    Commit {
        repo,
        space,
        rev: head.rev,
        data: head.data,
    }
}

/// Adds the field `commit` to an answer.
fn commit_field(out: &mut Vec<u8>, commit: &Commit<'_>) -> Result<(), Failure> {
    let mut drisl = Vec::with_capacity(256);
    if !commit.json().encode(&mut drisl) {
        return Err(internal("a commit in a space could not be encoded"));
    }
    out.extend_from_slice(b"\"commit\":");
    to_json(&drisl, out).map_err(internal)
}

/// Adds a field that is a CID or null.
fn cid_field(out: &mut Vec<u8>, name: &str, cid: Option<&Cid>) {
    match cid {
        Some(cid) => field(out, name, &cid.to_string()),
        None => {
            out.push(b'"');
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b"\":null");
        }
    }
}

/// Adds the fields that say where a record is, from its path.
fn place_fields(out: &mut Vec<u8>, path: &str) -> Result<(), Failure> {
    let (collection, rkey) = path
        .split_once('/')
        .ok_or_else(|| internal("a record in a space has no whole path"))?;
    field(out, "collection", collection);
    out.push(b',');
    field(out, "rkey", rkey);
    Ok(())
}

/// Adds the field `value`: a record as it is kept.
fn value_field(out: &mut Vec<u8>, record: &[u8]) -> Result<(), Failure> {
    out.extend_from_slice(b"\"value\":");
    to_json(record, out).map_err(internal)
}

/// One record.
pub(super) fn get_record(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let asked = Named::of(&params)?;
    let (space, repo) = asked.both()?;
    let collection = params.required("collection")?;
    Nsid::new(&collection).map_err(|_| invalid("collection must be a valid NSID"))?;
    let rkey = params.required("rkey")?;
    RecordKey::new(&rkey).map_err(|_| invalid("rkey must be a valid record key"))?;
    let path = format!("{collection}/{rkey}");
    let path = RepoPath::new(&path)
        .map_err(|_| invalid("collection and rkey are not a record's place"))?;

    let reader = let_read(office, call, caller, space, repo)?;
    let mac = mac(office, call, &reader, Profile::Record)?;
    let uri = format!("{space}/{repo}/{path}");
    let record = office.app().store().snapshot(|store| {
        let Some(head) = store.space_head(reader.account(), space)? else {
            return Ok(None);
        };
        Ok::<_, Failure>(store.space_record(&head, path)?)
    })?;
    let record =
        record.ok_or_else(|| named("RecordNotFound", format!("Could not locate record: {uri}")))?;

    let mut out = b"{".to_vec();
    field(&mut out, "uri", &uri);
    out.push(b',');
    field(&mut out, "cid", &record.cid.to_string());
    out.push(b',');
    value_field(&mut out, &record.bytes)?;
    out.push(b'}');
    let mut response = with(200, JSON, out);
    if let Some(mac) = mac {
        mac.sign(&mut response, record_header(space, repo, path, &record.cid));
    }
    Ok(response)
}

/// Where a page of records goes on, in a repo whose records' names all begin
/// with `prefix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GoOn<'c> {
    /// With the last of them, which comes first.
    AtTheStart,
    /// After this path. There need be no record there, now or ever.
    After(&'c str),
    /// Nowhere: all of them have been.
    NoMore,
}

/// Where a cursor says to go on. It is a record's whole name, and need not be
/// one of this repo: then it comes before or after all of them. The names go
/// by from the last to the first.
fn records_from<'c>(cursor: Option<&'c str>, prefix: &str) -> Result<GoOn<'c>, Failure> {
    let Some(cursor) = cursor else {
        return Ok(GoOn::AtTheStart);
    };
    if !formats::at_uri(cursor) {
        return Err(bad_cursor());
    }
    Ok(match cursor.strip_prefix(prefix) {
        Some(path) => GoOn::After(path),
        None if cursor > prefix => GoOn::AtTheStart,
        None => GoOn::NoMore,
    })
}

/// The refusal of a cursor that no page of the listing ended with.
pub(super) fn bad_cursor() -> Failure {
    named("InvalidCursor", "Malformed cursor".into())
}

/// The records, a page at a time, from the last by name to the first.
pub(super) fn list_records(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let asked = Named::of(&params)?;
    let (space, repo) = asked.both()?;
    let collection = params.optional("collection")?;
    let collection = match &collection {
        Some(name) => {
            Some(Nsid::new(name).map_err(|_| invalid("collection must be a valid NSID"))?)
        }
        None => None,
    };
    let limit = params.integer("limit", 1, 1000, 50)?;
    let values = !params.boolean("excludeValues")?;
    let cursor = params.optional("cursor")?;

    let reader = let_read(office, call, caller, space, repo)?;
    let prefix = format!("{space}/{repo}/");
    let from = records_from(cursor.as_deref(), &prefix)?;
    let mut page = Page::new("records", limit);
    office.app().store().snapshot(|store| {
        let after = match from {
            GoOn::AtTheStart => None,
            GoOn::After(path) => Some(path),
            GoOn::NoMore => return Ok(()),
        };
        // Someone who has never written there has no records there.
        let Some(head) = store.space_head(reader.account(), space)? else {
            return Ok(());
        };
        let mut each = |path: &str, cid: &Cid, record: &[u8]| {
            page.add(format!("{prefix}{path}"), |out| {
                out.push(b'{');
                place_fields(out, path)?;
                out.push(b',');
                field(out, "cid", &cid.to_string());
                if values {
                    out.push(b',');
                    value_field(out, record)?;
                }
                out.push(b'}');
                Ok(())
            })
        };
        store.space_records(&head, collection, after, false, values, &mut each)?;
        Ok::<_, Failure>(())
    })?;
    let mut out = page.end()?;
    out.push(b'}');
    Ok(with(200, JSON, out))
}

/// What the repo is at, signed if a MAC is asked for.
pub(super) fn get_latest_commit(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let asked = Named::of(&params)?;
    let (space, repo) = asked.both()?;

    let reader = let_read(office, call, caller, space, repo)?;
    let mac = mac(office, call, &reader, Profile::Commit)?;
    let head = office
        .app()
        .store()
        .space_head(reader.account(), space)?
        .ok_or_else(|| never_written(space))?;

    let commit = commit_of(space, repo, &head);
    let mut out = b"{".to_vec();
    commit_field(&mut out, &commit)?;
    out.push(b'}');
    let mut response = with(200, JSON, out);
    if let Some(mac) = mac {
        mac.sign(&mut response, commit.header());
    }
    Ok(response)
}

/// Where a page of operations goes on: a revision, and a position in it.
fn ops_from(cursor: &str) -> Option<(Tid, u32)> {
    let (rev, idx) = cursor.split_once('/')?;
    let digits = !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit());
    Some((Tid::parse(rev).ok()?, idx.parse().ok().filter(|_| digits)?))
}

/// Adds an operation. Its record goes with it if that is what the repo still
/// has there: one that was changed or taken out since is in the log by its
/// CID alone.
fn write_op(
    out: &mut Vec<u8>,
    (store, head): (&Store, &SpaceHead),
    op: &SpaceOp,
    values: bool,
) -> Result<(), Failure> {
    out.push(b'{');
    field(out, "rev", &op.rev.to_string());
    out.push(b',');
    place_fields(out, &op.path)?;
    out.push(b',');
    cid_field(out, "cid", op.cid.as_ref());
    out.push(b',');
    cid_field(out, "prev", op.prev.as_ref());
    if let Some(cid) = &op.cid
        && values
    {
        let path = RepoPath::new(&op.path).map_err(|e| internal(format_args!("a path: {e}")))?;
        let now = store.space_record(head, path)?;
        if let Some(record) = now.filter(|record| record.cid == *cid) {
            out.push(b',');
            value_field(out, &record.bytes)?;
        }
    }
    out.push(b'}');
    Ok(())
}

/// What has changed since a revision, a page at a time, in the order it was
/// done, and what the repo is at now.
///
/// If the log does not go back as far as is asked, there are no operations
/// and no cursor, and the commit says that something has changed all the
/// same: a reader then takes the whole repo.
pub(super) fn list_repo_ops(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let asked = Named::of(&params)?;
    let (space, repo) = asked.both()?;
    let since = match params.optional("since")? {
        Some(text) => Some(Tid::parse(&text).map_err(|_| invalid("since must be a valid TID"))?),
        None => None,
    };
    let limit = params.integer("limit", 1, 1000, 100)?;
    let values = !params.boolean("excludeValues")?;
    let cursor = params.optional("cursor")?;

    let reader = let_read(office, call, caller, space, repo)?;
    let mac = mac(office, call, &reader, Profile::Commit)?;
    let cursor = match cursor.as_deref() {
        Some(cursor) => Some(ops_from(cursor).ok_or_else(bad_cursor)?),
        None => None,
    };
    // Whichever is later. A whole revision is all of its operations.
    let after = cursor.max(since.map(|rev| (rev, u32::MAX)));

    let mut page = Page::new("ops", limit);
    let head = office.app().store().snapshot(|store| {
        let head = store
            .space_head(reader.account(), space)?
            .ok_or_else(|| never_written(space))?;
        store.space_ops(&head, after, &mut |op| {
            page.add(format!("{}/{}", op.rev, op.idx), |out| {
                write_op(out, (store, &head), &op, values)
            })
        })?;
        Ok::<_, Failure>(head)
    })?;

    let commit = commit_of(space, repo, &head);
    let mut out = page.end()?;
    out.push(b',');
    commit_field(&mut out, &commit)?;
    out.push(b'}');
    let mut response = with(200, JSON, out);
    if let Some(mac) = mac {
        mac.sign(&mut response, commit.header());
    }
    Ok(response)
}

/// The names of the blobs its records name, a page at a time.
pub(super) fn list_blobs(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let asked = Named::of(&params)?;
    let (space, repo) = asked.both()?;
    let limit = params.integer("limit", 1, 1000, 500)?;
    let cursor = params.optional("cursor")?;

    let reader = let_read(office, call, caller, space, repo)?;
    let after = match cursor.as_deref() {
        Some(cursor) => {
            Some(Cid::parse(cursor).map_err(|_| invalid("cursor must be a valid CID"))?)
        }
        None => None,
    };
    let mut page = Page::new("cids", limit);
    office.app().store().snapshot(|store| {
        if let Some(head) = store.space_head(reader.account(), space)? {
            store.space_blobs(&head, after.as_ref(), &mut |cid| {
                let cid = cid.to_string();
                page.add(cid.clone(), |out| {
                    out.push(b'"');
                    out.extend_from_slice(cid.as_bytes());
                    out.push(b'"');
                    Ok(())
                })
            })?;
        }
        Ok::<_, Failure>(())
    })?;
    let mut out = page.end()?;
    out.push(b'}');
    Ok(with(200, JSON, out))
}

/// One blob, whole, if a record of this very repo names it. Of any other this
/// says the same, whether the account has it for something else or nobody
/// has.
///
/// It is somebody's file and could be a page with a script in it, so a browser
/// is told to keep it as a file, to take it for what it says it is, and to run
/// nothing in it.
pub(super) fn get_blob(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let asked = Named::of(&params)?;
    let (space, repo) = asked.both()?;
    let cid = params.required("cid")?;
    if !formats::cid(&cid) {
        return Err(invalid("cid must be a valid CID"));
    }

    let reader = let_read(office, call, caller, space, repo)?;
    let not_there = || named("BlobNotFound", "Blob not found".into());
    // One with another hash than atproto's is the name of nothing here.
    let cid = Cid::parse(&cid).map_err(|_| not_there())?;
    let blob = office.app().store().snapshot(|store| {
        let Some(head) = store.space_head(reader.account(), space)? else {
            return Ok(None);
        };
        Ok::<_, Failure>(store.space_blob(&head, &cid)?)
    })?;
    let blob = blob.ok_or_else(not_there)?;
    // Opened before the answer begins, so that one that is not there is
    // refused like any other, and one deleted while it is being sent is sent
    // to its end.
    let file = match File::open(&blob.path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(not_there()),
        Err(e) => return Err(internal(format_args!("opening a blob: {e}"))),
    };
    let length = file
        .metadata()
        .map_err(|e| internal(format_args!("looking at a blob: {e}")))?
        .len();
    if length != blob.size {
        return Err(internal("a blob is not as long as when it was taken in"));
    }
    let kind = safe_mime(&blob.mime).unwrap_or("application/octet-stream");
    Ok(Response {
        status: 200,
        headers: vec![
            ("content-type", kind.to_owned().into()),
            ("access-control-allow-origin", "*".into()),
            ("x-content-type-options", "nosniff".into()),
            (
                "content-disposition",
                format!("attachment; filename=\"{cid}\"").into(),
            ),
            (
                "content-security-policy",
                "default-src 'none'; sandbox".into(),
            ),
        ],
        body: Body::File(Arc::new(file), blob.size),
    })
}
