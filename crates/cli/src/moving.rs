//! Moving an account between servers: in from another PDS, and out to one.
//!
//! As the account migration the reference describes, done by this program
//! on both ends that are its own. Moving in: sign in to the old server with
//! the account's password; copy the repo, its blobs and the preferences into
//! the store, the account deactivated; have the old server email a code,
//! and with it sign the `did:plc` operation that names this server, this
//! store's rotation key and a new signing key; check that operation, send
//! it to the PLC directory, activate the account here and deactivate it
//! there. Moving out is the same the other way, and needs no code: the
//! store's own rotation key signs the operation.

use crate::{CLOCK_LEEWAY_MICROS, USAGE, new_signing_key, now_micros, open};
use solarpds_drisl::{Cid, Key, Map, Value, from_json, json_string, to_json};
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{self, PDS_KIND, PDS_SERVICE, Service, State};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_store::{Account, BlobAdded, BlobError, ImportOptions, Store};
use solarpds_syntax::Tid;
use std::fs::File;
use std::io::Read;

/// The largest repo taken in or sent out, and the largest blob.
const MAX_TRANSFER: usize = if (usize::MAX as u64) < (4 << 30) {
    // A 32-bit system can count to one byte short of it.
    usize::MAX
} else {
    4 << 30
};
/// The largest JSON answer read from another server.
const MAX_JSON: usize = 4 * 1024 * 1024;

/// Another PDS, asked as a client.
struct Remote {
    base: String,
    access: Option<String>,
}

/// Percent-encodes a query value: anything but the unreserved characters.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~:".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A value as JSON.
fn json(value: &Value) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    if !value.encode(&mut bytes) {
        return Err("a value could not be written".into());
    }
    let mut out = Vec::new();
    to_json(&bytes, &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A map value from fixed keys.
fn object(entries: Vec<(&str, Value)>) -> Value {
    let entries = entries
        .into_iter()
        .map(|(k, v)| (Key(k.to_owned()), v))
        .collect();
    Value::Map(Map::from_entries(entries).unwrap_or_default())
}

fn text_of<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    match value.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

impl Remote {
    fn new(base: &str) -> Remote {
        Remote {
            base: base.trim_end_matches('/').to_owned(),
            access: None,
        }
    }

    fn url(&self, nsid: &str, query: &[(&str, &str)]) -> String {
        let mut url = format!("{}/xrpc/{nsid}", self.base);
        for (i, (name, value)) in query.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(name);
            url.push('=');
            url.push_str(&encode(value));
        }
        url
    }

    fn auth(&self, token: Option<&str>) -> Option<String> {
        token
            .or(self.access.as_deref())
            .map(|t| format!("Bearer {t}"))
    }

    /// What the server said when it refused, made safe to show.
    fn refused(&self, nsid: &str, status: u16, body: &[u8]) -> String {
        let said = from_json(body).ok();
        let shown = |text: &str| solarpds_fetch::printable(text.as_bytes(), 300);
        let error = said.as_ref().and_then(|v| text_of(v, "error")).map(shown);
        let message = said.as_ref().and_then(|v| text_of(v, "message")).map(shown);
        match (error, message) {
            (Some(e), Some(m)) => format!("{} refused {nsid}: {status} {e}: {m}", self.base),
            (Some(e), None) => format!("{} refused {nsid}: {status} {e}", self.base),
            _ => {
                let text = solarpds_fetch::printable(body, 200);
                format!("{} refused {nsid}: {status} {text}", self.base)
            }
        }
    }

    fn call(
        &self,
        method: &str,
        nsid: &str,
        query: &[(&str, &str)],
        body: Option<(&str, &[u8])>,
        token: Option<&str>,
    ) -> Result<Value, (u16, String)> {
        let auth = self.auth(token);
        let mut headers: Vec<(&str, &str)> = Vec::new();
        if let Some(auth) = &auth {
            headers.push(("authorization", auth));
        }
        if let Some((kind, _)) = body {
            headers.push(("content-type", kind));
        }
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_JSON,
            ..solarpds_fetch::Limits::default()
        };
        let answer = solarpds_fetch::request(
            method,
            &self.url(nsid, query),
            &headers,
            body.map_or(&[][..], |(_, b)| b),
            &limits,
        )
        .map_err(|e| (0, format!("asking {} for {nsid}: {e}", self.base)))?;
        if answer.status != 200 {
            return Err((
                answer.status,
                self.refused(nsid, answer.status, &answer.body),
            ));
        }
        if answer.body.is_empty() {
            return Ok(Value::Null);
        }
        from_json(&answer.body).map_err(|e| {
            (
                0,
                format!(
                    "{} answered {nsid} with JSON that could not be read: {e}",
                    self.base
                ),
            )
        })
    }

    fn get(&self, nsid: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        self.call("GET", nsid, query, None, None)
            .map_err(|(_, e)| e)
    }

    /// A procedure that takes no input, sent with no body.
    fn post_empty(&self, nsid: &str) -> Result<Value, String> {
        self.call("POST", nsid, &[], None, None).map_err(|(_, e)| e)
    }

    fn post(&self, nsid: &str, body: &Value) -> Result<Value, String> {
        let bytes = json(body)?;
        self.call("POST", nsid, &[], Some(("application/json", &bytes)), None)
            .map_err(|(_, e)| e)
    }

    /// Opens a GET whose answer is large, to be read as it comes.
    fn open(&self, nsid: &str, query: &[(&str, &str)]) -> Result<solarpds_fetch::Opened, String> {
        self.try_open(nsid, query)?
    }

    /// As `open`, with a refusal kept apart from a failure to ask: the
    /// outer error is the asking, the inner one the server's no.
    fn try_open(
        &self,
        nsid: &str,
        query: &[(&str, &str)],
    ) -> Result<Result<solarpds_fetch::Opened, String>, String> {
        let auth = self.auth(None);
        let headers: Vec<(&str, &str)> =
            auth.iter().map(|a| ("authorization", a.as_str())).collect();
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_TRANSFER,
            ..solarpds_fetch::Limits::default()
        };
        let mut opened =
            solarpds_fetch::open("GET", &self.url(nsid, query), &headers, None, &limits)
                .map_err(|e| format!("asking {} for {nsid}: {e}", self.base))?;
        if opened.status != 200 {
            let mut body = Vec::new();
            let _ = (&mut opened.body).take(64 * 1024).read_to_end(&mut body);
            return Ok(Err(self.refused(nsid, opened.status, &body)));
        }
        Ok(Ok(opened))
    }

    /// Sends a large body from a file, as it is read.
    fn send_file(
        &self,
        nsid: &str,
        kind: &str,
        file: &mut File,
        length: u64,
    ) -> Result<Value, String> {
        let auth = self.auth(None);
        let mut headers: Vec<(&str, &str)> = vec![("content-type", kind)];
        if let Some(auth) = &auth {
            headers.push(("authorization", auth));
        }
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_JSON,
            ..solarpds_fetch::Limits::default()
        };
        let opened = solarpds_fetch::open(
            "POST",
            &self.url(nsid, &[]),
            &headers,
            Some((file as &mut dyn Read, length)),
            &limits,
        )
        .map_err(|e| format!("sending {nsid} to {}: {e}", self.base))?;
        let status = opened.status;
        let mut body = opened.body;
        let mut bytes = Vec::new();
        body.read_to_end(&mut bytes)
            .map_err(|e| format!("reading {}'s answer to {nsid}: {e}", self.base))?;
        if status != 200 {
            return Err(self.refused(nsid, status, &bytes));
        }
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        from_json(&bytes).map_err(|e| e.to_string())
    }

    /// Signs in with a password, and keeps the access token.
    fn sign_in(&mut self, identifier: &str, password: &str) -> Result<Value, String> {
        let session = self.post(
            "com.atproto.server.createSession",
            &object(vec![
                ("identifier", Value::Text(identifier.to_owned())),
                ("password", Value::Text(password.to_owned())),
            ]),
        )?;
        self.access = Some(
            text_of(&session, "accessJwt")
                .ok_or("the session has no access token")?
                .to_owned(),
        );
        Ok(session)
    }
}

/// A state put in the order its operation reads back in, so that two can
/// be compared: the directory gives its maps in canonical order.
fn canonical(state: &State) -> State {
    plc::state_of(&state.operation(None)).unwrap_or_else(|_| state.clone())
}

/// What a DID is now, from the directory, checked; refused if tombstoned.
fn current(directory: &str, did: &str) -> Result<(State, Vec<Value>), String> {
    let (state, log) = plc_directory::state(directory, did)?;
    let state = state.ok_or_else(|| format!("{did} has been tombstoned"))?;
    Ok((state, log))
}

/// Sends an operation that follows `log` to the directory, after checking
/// that it does, and that it makes the DID `wanted`; then checks that the
/// directory gives it back so.
fn send_operation(
    directory: &str,
    did: &str,
    log: &[Value],
    op: Value,
    wanted: &State,
) -> Result<State, Stop> {
    let mut chain = log.to_vec();
    chain.push(op.clone());
    let made = plc::check_log(did, &chain)
        .map_err(|e| format!("the operation for {did} does not follow its chain: {e}"))?;
    if made.as_ref().map(canonical) != Some(canonical(wanted)) {
        return Err(format!("the operation for {did} does not say what was asked of it").into());
    }
    plc_directory::submit(directory, did, &op).map_err(|e| Stop {
        sent: match e {
            SubmitError::NotSent(_) | SubmitError::Refused(_) => Sent::No,
            SubmitError::Unknown(_) => Sent::Maybe,
        },
        why: e.to_string(),
    })?;
    // Taken: whatever reading it back finds, the directory said yes.
    let taken = |why: String| Stop {
        why,
        sent: Sent::Yes,
    };
    let (kept, _) = current(directory, did).map_err(taken)?;
    if canonical(&kept) != canonical(wanted) {
        return Err(taken(format!(
            "the PLC directory took {did}'s operation, and gives back something else"
        )));
    }
    Ok(kept)
}

/// Whether the PLC directory may have taken an operation, when sending it
/// stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// It did not: the operation never reached it, or it said no.
    No,
    /// It may have: there was no answer to say.
    Maybe,
    /// It did.
    Yes,
}

/// Why a move stopped, and whether the directory may have taken its
/// operation by then.
#[derive(Debug)]
struct Stop {
    why: String,
    sent: Sent,
}

/// A failure before the operation is sent: only for those, since it says
/// the directory cannot have taken it.
impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop {
            why,
            sent: Sent::No,
        }
    }
}

impl From<&str> for Stop {
    fn from(why: &str) -> Stop {
        why.to_owned().into()
    }
}

impl From<Stop> for String {
    fn from(stop: Stop) -> String {
        stop.why
    }
}

/// A password given as `-`: the first line of standard input, so that it
/// is not left in the shell's history or shown to other users in the list
/// of processes.
fn password_from_stdin() -> Result<String, String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("reading the password from standard input: {e}"))?;
    let password = line.trim_end_matches(['\n', '\r']);
    if password.is_empty() {
        return Err("--password - found no password on standard input".into());
    }
    Ok(password.to_owned())
}

/// Refuses to go on while writes are closed, as the store would refuse what
/// a move or a new account keeps once its operation is in the PLC
/// directory, too late to take it back.
pub(crate) fn writes_open(store: &Store) -> Result<(), String> {
    let power = store.power().map_err(|e| e.to_string())?;
    if power.state.writes_open() {
        Ok(())
    } else {
        Err(format!(
            "the server is {}, and writes are closed: run `solarpds wake` first",
            power.state.name()
        ))
    }
}

/// Refuses a handle another account here has, before anything is sent to
/// the PLC directory: found out after, it would leave a new account or a
/// move half done, with the operation published for good.
pub(crate) fn handle_free(store: &Store, handle: Option<&str>, did: &str) -> Result<(), String> {
    let Some(handle) = handle else {
        return Ok(());
    };
    match store.account_by_handle(handle).map_err(|e| e.to_string())? {
        Some(other) if other.did != did => Err(format!(
            "another account here, {}, has the handle {handle}",
            other.did
        )),
        _ => Ok(()),
    }
}

/// Keeps a DID's document and handle in the store, as `state` makes them.
fn keep_identity(store: &Store, did: &str, state: &State) -> Result<(), String> {
    let mut doc = Vec::new();
    if !plc::document(did, state).encode(&mut doc) {
        return Err("the DID document could not be written".into());
    }
    store
        .set_identity(did, state.handle(), &doc, now_micros()?)
        .map_err(|e| e.to_string())
}

struct MoveIn<'a> {
    store: &'a str,
    from: &'a str,
    handle: &'a str,
    password: &'a str,
    hostname: &'a str,
    directory: &'a str,
    recovery: Vec<String>,
    token: Option<&'a str>,
    /// Whether the move may finish with blobs the records refer to not
    /// here, as when the old server has lost one for good.
    leave_missing_blobs: bool,
}

/// The `move-in` command.
pub fn move_in(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut from, mut handle, mut password, mut hostname, mut token) =
        (None, None, None, None, None);
    let mut directory = plc_directory::DEFAULT;
    let mut recovery = Vec::new();
    let mut leave_missing_blobs = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--leave-missing-blobs" => leave_missing_blobs = true,
            "--from" => from = Some(value("--from")?),
            "--handle" => handle = Some(value("--handle")?),
            "--password" => password = Some(value("--password")?),
            "--hostname" => hostname = Some(value("--hostname")?),
            "--plc" => directory = value("--plc")?,
            "--recovery-key" => recovery.push(value("--recovery-key")?.to_owned()),
            "--token" => token = Some(value("--token")?),
            _ => plain.push(arg.as_str()),
        }
    }
    let ([store], Some(from), Some(handle), Some(password), Some(hostname)) =
        (plain.as_slice(), from, handle, password, hostname)
    else {
        return Err(USAGE.into());
    };
    let read;
    let password = match password {
        "-" => {
            read = password_from_stdin()?;
            read.as_str()
        }
        given => given,
    };
    crate::check_hostname(hostname)?;
    for key in &recovery {
        PublicKey::from_did_key(key).map_err(|_| format!("{key:?} is not a did:key"))?;
    }
    let moving = MoveIn {
        store,
        from,
        handle,
        password,
        hostname,
        directory,
        recovery,
        token,
        leave_missing_blobs,
    };
    match moving.token {
        None => moving.copy(),
        Some(token) => moving.finish(token),
    }
}

impl MoveIn<'_> {
    /// Signs in to the old server; returns it, the DID, and the DID's state
    /// and chain, checked.
    fn begin(&self) -> Result<(Remote, String, State, Vec<Value>), String> {
        let mut old = Remote::new(self.from);
        let session = old.sign_in(self.handle, self.password)?;
        let did = text_of(&session, "did")
            .ok_or("the session names no DID")?
            .to_owned();
        // Checked whole, and shown escaped if it is not one: the old server
        // wrote it.
        plc_directory::checked(&did)
            .map_err(|e| format!("{e}: only a did:plc can move here yet"))?;
        let (state, log) = current(self.directory, &did)?;
        Ok((old, did, state, log))
    }

    /// The first half: the copy, and the code asked for. Run again, it
    /// carries on where it left off: a copy cut short is finished, and a
    /// repo older than the old server's, as one moved away from here and
    /// written to since leaves, is copied again.
    fn copy(&self) -> Result<(), String> {
        let (old, did, state, _) = self.begin()?;
        let mut store = open(self.store, true)?;
        let here = store.account(&did).map_err(|e| e.to_string())?;
        if let Some(account) = &here
            && store
                .account_status(account)
                .map_err(|e| e.to_string())?
                .is_none()
        {
            return Err(format!("{did} is already here, and active"));
        }
        // The directory naming this server, the account here is the one
        // that counts, however it came to be deactivated.
        if state.services.iter().any(|(name, s)| {
            name == PDS_SERVICE && s.endpoint == format!("https://{}", self.hostname)
        }) {
            return Err(format!(
                "the PLC directory names this server for {did}, not {}: if a move here was \
                 under way, finish it by running move-in again with --token; if not, run \
                 `solarpds activate` to make the account active here again",
                self.from
            ));
        }
        let latest = old.get("com.atproto.sync.getLatestCommit", &[("did", &did)])?;
        let latest_rev = text_of(&latest, "rev")
            .and_then(|rev| Tid::parse(rev).ok())
            .ok_or("the old server names no revision")?;
        match &here {
            Some(account) if account.rev == latest_rev => {
                println!("{did}'s repo was copied here already, as the old server has it");
            }
            // A repo here newer than the old server's has been written to
            // since it left there, and copying would lose that.
            Some(account) if account.rev > latest_rev => {
                return Err(format!(
                    "{did}'s repo here, at revision {}, is newer than {}'s, at {latest_rev}: \
                     moving in from there would lose what was written here",
                    account.rev, self.from
                ));
            }
            _ => {
                let key = state
                    .signing_key()
                    .and_then(|k| PublicKey::from_did_key(k).ok())
                    .ok_or_else(|| {
                        format!("{did}'s DID document names no key its repo is signed with")
                    })?;
                // The repo, taken in as it comes, checked whole and signed
                // with the key the DID names.
                let mut repo = old.open("com.atproto.sync.getRepo", &[("did", &did)])?;
                let options = ImportOptions {
                    expect_did: Some(&did),
                    key: Some(&key),
                    latest_rev_micros: Some(now_micros()? + CLOCK_LEEWAY_MICROS),
                    deactivated: true,
                };
                // A repo here already is older than the old server's: it
                // is replaced, and the account stays deactivated.
                let imported = if here.is_some() {
                    store.replace_repo(&mut repo.body, &options)
                } else {
                    store.import_repo(&mut repo.body, &options)
                };
                let report = imported.map_err(|e| {
                    repo.body
                        .failure()
                        .map_or_else(|| e.to_string(), |f| f.to_string())
                })?;
                println!("copied {did}'s repo: {} records", report.records);
            }
        }
        let account = store
            .account(&did)
            .map_err(|e| e.to_string())?
            .ok_or("the account was not kept")?;
        if store
            .signing_key_public(&account)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            store
                .set_signing_key(&did, &new_signing_key()?)
                .map_err(|e| e.to_string())?;
        }
        let copied = copy_blobs(&old, &store, &account)?;
        // The app's preferences are not part of the repo, and a server
        // without an AppView may not keep them: said, not fatal.
        match old.get("app.bsky.actor.getPreferences", &[]) {
            Ok(preferences) => {
                if let Some(list @ Value::Array(_)) = preferences.get("preferences") {
                    let mut bytes = Vec::new();
                    if list.encode(&mut bytes) {
                        store
                            .set_preferences(&account, &bytes)
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
            Err(e) => println!("the preferences were not copied: {e}"),
        }
        let missing = store.missing_blobs(&account).map_err(|e| e.to_string())?;
        println!(
            "{did} is here, deactivated, until the move is finished: {copied} blobs copied \
             this time, {} the records refer to not here",
            missing.len()
        );
        if !missing.is_empty() {
            println!(
                "run move-in again, without --token, to try for them again; the move will \
                 not finish without them unless --leave-missing-blobs is given"
            );
        }
        old.post_empty("com.atproto.identity.requestPlcOperationSignature")?;
        println!(
            "{} has been asked to email a code to the account's address. Finish with:\n  \
             solarpds move-in {} --from {} --handle {} --password <password> --hostname {} --token <code>",
            self.from, self.store, self.from, self.handle, self.hostname
        );
        Ok(())
    }

    /// The second half: the operation, signed by the old server with the
    /// code, sent; the account activated here and deactivated there.
    fn finish(&self, token: &str) -> Result<(), String> {
        let (old, did, state, log) = self.begin()?;
        let store = open(self.store, false)?;
        let account = store
            .account(&did)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                format!("{did} has not been copied here: run move-in without --token first")
            })?;
        if store
            .account_status(&account)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Err(format!("{did} is already here, and active"));
        }
        writes_open(&store)?;
        let signing = store
            .signing_key_public(&account)
            .map_err(|e| e.to_string())?
            .ok_or("the store holds no signing key for the account")?;
        let rotation = store.plc_rotation_key().map_err(|e| e.to_string())?;
        let mut rotation_keys = self.recovery.clone();
        rotation_keys.push(rotation.public().to_did_key());
        // Said, so that an owner who had a recovery key of their own at the
        // old server knows to give it again with --recovery-key.
        let dropped: Vec<&str> = state
            .rotation_keys
            .iter()
            .filter(|k| !rotation_keys.contains(k))
            .map(String::as_str)
            .collect();
        if !dropped.is_empty() {
            println!(
                "the operation this move sends keeps none of these rotation keys of {did}, \
                 only this store's and any given with --recovery-key: {}",
                dropped.join(" ")
            );
        }
        let mut wanted = state.clone();
        wanted.rotation_keys = rotation_keys;
        wanted
            .verification_methods
            .retain(|(name, _)| name != "atproto");
        wanted
            .verification_methods
            .push(("atproto".to_owned(), signing.to_did_key()));
        wanted.services.retain(|(name, _)| name != PDS_SERVICE);
        wanted.services.push((
            PDS_SERVICE.to_owned(),
            Service {
                kind: PDS_KIND.to_owned(),
                endpoint: format!("https://{}", self.hostname),
            },
        ));
        // Run again after an answer that did not come: if the directory
        // took the operation after all, it names this server with this
        // store's keys already, and only what follows it is left to do.
        // Before anything else is asked: once the directory names this
        // server the account must be active somewhere, and here is where it
        // can be, whatever the old server has taken since or lacks.
        if canonical(&state) == canonical(&wanted) {
            println!("the PLC directory names this server for {did} already: finishing the move");
            let latest = old.get("com.atproto.sync.getLatestCommit", &[("did", &did)]);
            if latest.as_ref().ok().and_then(|l| text_of(l, "rev"))
                != Some(account.rev.to_string().as_str())
            {
                println!(
                    "{} may have taken writes to {did} since it was copied here, and they are \
                     not here",
                    self.from
                );
            }
            let missing = store.missing_blobs(&account).map_err(|e| e.to_string())?;
            if !missing.is_empty() {
                println!(
                    "{} blobs {did}'s records refer to are not here",
                    missing.len()
                );
            }
            return self.finish_after(&old, &store, &did, &state);
        }
        // Nothing written there since the copy, or it would be lost.
        let latest = old.get("com.atproto.sync.getLatestCommit", &[("did", &did)])?;
        if text_of(&latest, "rev") != Some(account.rev.to_string().as_str()) {
            return Err(format!(
                "{did} has been written to at {} since it was copied here; \
                 the copy here would lose that: run move-in again without --token \
                 to copy it again",
                self.from
            ));
        }
        // Every blob the records refer to, or the records here would point
        // at images and videos that are nowhere once the old server is let
        // go.
        let missing = store.missing_blobs(&account).map_err(|e| e.to_string())?;
        if !missing.is_empty() && !self.leave_missing_blobs {
            return Err(format!(
                "{} blobs {did}'s records refer to are not here, {} among them: run move-in \
                 again without --token to copy them, or give --leave-missing-blobs to move \
                 without them",
                missing.len(),
                missing.first().map(Cid::to_string).unwrap_or_default()
            ));
        }
        handle_free(&store, wanted.handle(), &did)?;
        // The old server signs what is asked of it with its rotation key.
        let Value::Map(made) = wanted.operation(None) else {
            return Err("the operation could not be made".into());
        };
        let mut fields: Vec<(Key, Value)> = made
            .iter()
            .filter(|(key, _)| key.0 != "type" && key.0 != "prev")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        fields.push((Key("token".to_owned()), Value::Text(token.to_owned())));
        let fields = Map::from_entries(fields).map_err(|_| "the operation could not be made")?;
        let signed = old.post("com.atproto.identity.signPlcOperation", &Value::Map(fields))?;
        let op = signed
            .get("operation")
            .cloned()
            .ok_or("the old server gave back no operation")?;
        let before = state
            .services
            .iter()
            .find(|(name, _)| name == PDS_SERVICE)
            .map_or_else(|| self.from.to_owned(), |(_, s)| s.endpoint.clone());
        let now = send_operation(self.directory, &did, &log, op, &wanted).map_err(|stop| {
            if stop.sent != Sent::No {
                println!(
                    "the PLC directory may have taken the operation that names this server for \
                     {did}. Once it answers, run this same command again: if the directory \
                     names https://{} by then, that finishes the move; if it still names \
                     {before}, nothing has moved, and the code may be spent, so run move-in \
                     without --token for a new one first",
                    self.hostname
                );
            }
            stop.why
        })?;
        self.finish_after(&old, &store, &did, &now)
    }

    /// What is left once the directory names this server: the document
    /// kept, the account active here and deactivated at the old server.
    fn finish_after(
        &self,
        old: &Remote,
        store: &Store,
        did: &str,
        now: &State,
    ) -> Result<(), String> {
        keep_identity(store, did, now)?;
        store
            .activate(did, now_micros()?)
            .map_err(|e| e.to_string())?;
        old.post("com.atproto.server.deactivateAccount", &object(vec![]))?;
        println!(
            "{did} has moved here: the PLC directory names https://{} and this store's keys, \
             it is active here, and deactivated at {}",
            self.hostname, self.from
        );
        Ok(())
    }
}

/// Copies the blobs the records here refer to that are not here yet, each
/// asked of the old server by its CID and taken in as it comes; returns how
/// many. The old server is not asked to list them: the records say which
/// are needed, and a list can hold blobs no record refers to any more, as
/// the reference's does after an import over a repo, or never end. Bytes
/// that are not the blob asked for, and a blob the old server will not
/// give, are said and passed over; a failure to ask stops the copy.
fn copy_blobs(old: &Remote, store: &Store, account: &Account) -> Result<usize, String> {
    let mut copied = 0;
    for wanted in store.missing_blobs(account).map_err(|e| e.to_string())? {
        let cid = wanted.to_string();
        // One the old server will not give is said and passed over, so that
        // the rest still come; it stays missing.
        let mut blob = match old.try_open(
            "com.atproto.sync.getBlob",
            &[("did", &account.did), ("cid", &cid)],
        )? {
            Ok(blob) => blob,
            Err(refused) => {
                println!("{refused}: blob {cid} stays missing");
                continue;
            }
        };
        let other = |got: &Cid| {
            println!("{} gave back other bytes for blob {cid}: {got}", old.base);
        };
        match store.add_blob(account, &mut blob.body) {
            Ok(BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) if info.cid == wanted => {
                copied += 1;
            }
            Ok(BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) => other(&info.cid),
            Err(BlobError::NotReferenced(got)) => other(&got),
            Err(e) => {
                return Err(blob.body.failure().map_or_else(
                    || format!("blob {cid}: {e}"),
                    |f| format!("blob {cid}: {f}"),
                ));
            }
        }
    }
    Ok(copied)
}

/// A list of blobs read a page at a time from another server, bounded so
/// that a server, hostile or broken, can neither keep it going for ever
/// nor make it hold much: every page must name a blob the list has not
/// named before, the list may name at most twice the blobs the records
/// here refer to and a thousand more, each name at most 128 bytes, and a
/// cursor at most 1 KiB.
struct Listing<'a> {
    server: &'a Remote,
    nsid: &'a str,
    listed: std::collections::BTreeSet<String>,
    most: usize,
}

impl<'a> Listing<'a> {
    fn new(
        server: &'a Remote,
        nsid: &'a str,
        store: &Store,
        account: &Account,
    ) -> Result<Self, String> {
        let blobs = store
            .referenced_blob_count(account)
            .map_err(|e| e.to_string())?;
        Ok(Listing {
            server,
            nsid,
            listed: std::collections::BTreeSet::new(),
            most: blobs.saturating_mul(2).saturating_add(1000),
        })
    }

    fn refused(&self, why: &str) -> String {
        format!("{} gave {} {why}", self.server.base, self.nsid)
    }

    /// Takes a page's names of blobs.
    fn page(&mut self, cids: &[String]) -> Result<(), String> {
        if cids.iter().any(|c| c.len() > 128) {
            return Err(self.refused("a name longer than a CID"));
        }
        if self.listed.len().saturating_add(cids.len()) > self.most {
            return Err(self.refused("more blobs than the records here call for"));
        }
        let fresh = cids
            .iter()
            .filter(|c| self.listed.insert((*c).clone()))
            .count();
        if !cids.is_empty() && fresh == 0 {
            return Err(self.refused("a page with nothing it had not listed before"));
        }
        Ok(())
    }

    /// The cursor for the next page, if there is one.
    fn cursor(&self, page: &Value) -> Result<Option<String>, String> {
        match text_of(page, "cursor") {
            Some(cursor) if cursor.len() > 1024 => Err(self.refused("a cursor longer than 1 KiB")),
            found => Ok(found.map(str::to_owned)),
        }
    }
}

/// The `move-out` command.
pub fn move_out(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut to, mut password, mut handle, mut email, mut invite) = (None, None, None, None, None);
    let mut directory = plc_directory::DEFAULT;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--to" => to = Some(value("--to")?),
            "--password" => password = Some(value("--password")?),
            "--handle" => handle = Some(value("--handle")?),
            "--email" => email = Some(value("--email")?),
            "--invite" => invite = Some(value("--invite")?),
            "--plc" => directory = value("--plc")?,
            _ => plain.push(arg.as_str()),
        }
    }
    let ([store_path, did], Some(to), Some(password)) = (plain.as_slice(), to, password) else {
        return Err(USAGE.into());
    };
    let read;
    let password = match password {
        "-" => {
            read = password_from_stdin()?;
            read.as_str()
        }
        given => given,
    };
    let store = open(store_path, false)?;
    let account = store
        .account(did)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no account {did} in that store"))?;
    writes_open(&store)?;
    let (state, log) = current(directory, did)?;
    let rotation = store.plc_rotation_key().map_err(|e| e.to_string())?;
    let ours = rotation.public().to_did_key();
    if !state.rotation_keys.contains(&ours) {
        return Err(format!(
            "{did}'s rotation keys do not include this store's, {ours}: it cannot sign the move"
        ));
    }
    let handle = handle
        .map(str::to_owned)
        .or_else(|| state.handle().map(str::to_owned))
        .ok_or_else(|| format!("{did} has no handle: give one with --handle"))?;

    let mut new = Remote::new(to);
    let described = new.get("com.atproto.server.describeServer", &[])?;
    let server_did = text_of(&described, "did")
        .ok_or("the new server names no DID of its own")?
        .to_owned();
    // A token for the new server, signed with the account's own key, that
    // shows the new account is the DID's.
    let now = now_micros()? / 1_000_000;
    let mut claims = format!("{{\"iat\":{now},\"exp\":{},", now + 180).into_bytes();
    claims.extend_from_slice(b"\"iss\":");
    json_string(did, &mut claims);
    claims.extend_from_slice(b",\"aud\":");
    json_string(&server_did, &mut claims);
    claims.extend_from_slice(b",\"lxm\":\"com.atproto.server.createAccount\"}");
    let token = store
        .sign_service_token(&account, &claims)
        .map_err(|e| e.to_string())?
        .ok_or("the store holds no signing key for the account")?;
    let mut fields = vec![
        ("did", Value::Text(did.to_string())),
        ("handle", Value::Text(handle.clone())),
        ("password", Value::Text(password.to_owned())),
    ];
    if let Some(email) = email {
        fields.push(("email", Value::Text(email.to_owned())));
    }
    if let Some(invite) = invite {
        fields.push(("inviteCode", Value::Text(invite.to_owned())));
    }
    let body = json(&object(fields))?;
    // Moving back to where it was, the account is there already,
    // deactivated, and signing in finds it; otherwise it is made.
    if let Err(signing_in) = new.sign_in(did, password) {
        match new.call(
            "POST",
            "com.atproto.server.createAccount",
            &[],
            Some(("application/json", &body)),
            Some(&token),
        ) {
            Ok(made) => new.access = text_of(&made, "accessJwt").map(str::to_owned),
            Err((_, why)) => {
                return Err(format!(
                    "{why}; and signing in there as {did} failed too: {signing_in}"
                ));
            }
        }
        if new.access.is_none() {
            new.sign_in(did, password)?;
        }
    } else {
        println!("{did} has an account at {to} already, deactivated: it is brought up to date");
    }

    // From here the account takes no writes, or one made while the repo
    // and blobs are on their way would be left behind. Should the move stop
    // while the directory still names this server, it is made active again.
    let was_active = store
        .account_status(&account)
        .map_err(|e| e.to_string())?
        .is_none();
    if was_active {
        store
            .deactivate(did, now_micros()?)
            .map_err(|e| e.to_string())?;
        println!(
            "{did} is deactivated here while it moves: writes are refused until it is done. \
             Should this command be stopped before the end, and the PLC directory still name \
             this server, run `solarpds activate {store_path} {did}`"
        );
    }
    let moved = (|| -> Result<State, Stop> {
        let wanted = send_to_new(&store, &account, &state, &new, (store_path, to), &ours)?;
        let prev = log
            .last()
            .and_then(plc::cid)
            .ok_or("the DID's chain has no last operation")?;
        let op = plc::sign(&wanted.operation(Some(&prev)), &rotation)
            .ok_or("the operation could not be signed")?;
        send_operation(directory, did, &log, op, &wanted)
    })();
    let now_state = match moved {
        Ok(now_state) => now_state,
        Err(stop) => {
            stopped(&store, store_path, did, to, was_active, stop.sent);
            return Err(stop.why);
        }
    };
    // The new server first: once the directory names it, the account is to
    // be active there whatever else happens. The document kept here is for
    // the record, and a store that will not take it (writes closed
    // meanwhile) is said, not a reason to stop.
    new.post_empty("com.atproto.server.activateAccount")?;
    if let Err(e) = keep_identity(&store, did, &now_state) {
        println!("the new DID document was not kept here: {e}");
    }
    println!(
        "{did} has moved to {to}: the PLC directory names it, it is active there and \
         deactivated here"
    );
    Ok(())
}

/// After a `move-out` that stopped: the account is made active here again
/// only if the PLC directory cannot have taken the operation, and is left
/// deactivated, with what to do said, if it may have, so that it is never
/// active here while the directory names the new server.
fn stopped(store: &Store, store_path: &str, did: &str, to: &str, was_active: bool, sent: Sent) {
    match sent {
        Sent::No if was_active => {
            match now_micros().and_then(|now| store.activate(did, now).map_err(|e| e.to_string())) {
                Ok(()) => println!(
                    "{did} is active here again: the PLC directory did not take the operation"
                ),
                Err(e) => println!(
                    "the PLC directory did not take the operation, but {did} could not be made \
                 active here again ({e}): run `solarpds activate {store_path} {did}`"
                ),
            }
        }
        Sent::No => {}
        Sent::Maybe => println!(
            "{did} stays deactivated here: whether the PLC directory took the operation is not \
             known. Look at what it names for {did} once it answers: {to}, and the account is \
             to be activated there; this server, and `solarpds activate {store_path} {did}` \
             makes it active here again"
        ),
        Sent::Yes => println!(
            "{did} stays deactivated here: the PLC directory took the operation and names {to}, \
             where the account is to be activated"
        ),
    }
}

/// What `move-out` sends before the directory is told: the repo, the blobs
/// the new server is missing and the preferences. Returns the state the
/// DID is to have, with the new server's credentials and the owner's other
/// rotation keys ahead of them.
fn send_to_new(
    store: &Store,
    account: &Account,
    state: &State,
    new: &Remote,
    (store_path, to): (&str, &str),
    ours: &str,
) -> Result<State, String> {
    let did = account.did.as_str();
    // The repo, written to a file beside the store and sent from it.
    let car_path = std::path::Path::new(store_path).with_extension("moving.car");
    let sent = (|| -> Result<(), String> {
        let mut car =
            File::create(&car_path).map_err(|e| format!("{}: {e}", car_path.display()))?;
        store
            .export_repo(did, &mut car)
            .map_err(|e| e.to_string())?;
        drop(car);
        let mut car = File::open(&car_path).map_err(|e| e.to_string())?;
        let length = car.metadata().map_err(|e| e.to_string())?.len();
        new.send_file(
            "com.atproto.repo.importRepo",
            "application/vnd.ipld.car",
            &mut car,
            length,
        )?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&car_path);
    sent?;
    // The blobs the new server says it is missing.
    let mut cursor: Option<String> = None;
    let mut listing = Listing::new(new, "com.atproto.repo.listMissingBlobs", store, account)?;
    let mut blobs = 0;
    loop {
        let mut query = vec![("limit", "500")];
        if let Some(cursor) = &cursor {
            query.push(("cursor", cursor));
        }
        let page = new.get("com.atproto.repo.listMissingBlobs", &query)?;
        let missing: Vec<String> = match page.get("blobs") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|b| text_of(b, "cid").map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        listing.page(&missing)?;
        for cid in &missing {
            let parsed =
                Cid::parse(cid).map_err(|_| format!("{to} listed {cid:?}, which is not a CID"))?;
            let Some(info) = store.blob(account, &parsed).map_err(|e| e.to_string())? else {
                println!("blob {cid} is not here either; it stays missing");
                continue;
            };
            let mut file =
                File::open(&info.path).map_err(|e| format!("{}: {e}", info.path.display()))?;
            new.send_file(
                "com.atproto.repo.uploadBlob",
                &info.mime,
                &mut file,
                info.size,
            )?;
            blobs += 1;
        }
        cursor = listing.cursor(&page)?;
        if missing.is_empty() || cursor.is_none() {
            break;
        }
    }
    println!("{blobs} blobs sent to {to}");
    if let Some(bytes) = store.preferences(account).map_err(|e| e.to_string())? {
        let list = Value::decode(&bytes).map_err(|e| e.to_string())?;
        if let Err(e) = new.post(
            "app.bsky.actor.putPreferences",
            &object(vec![("preferences", list)]),
        ) {
            println!("the preferences were not sent: {e}");
        }
    }

    // The state that names the new server, to be signed with this store's
    // rotation key. The owner's own keys stay, ahead of the new server's.
    let recommended = new.get("com.atproto.identity.getRecommendedDidCredentials", &[])?;
    let mut wanted = plc::state_of(&recommended)
        .map_err(|e| format!("the new server's recommended credentials: {e}"))?;
    let mut rotation_keys: Vec<String> = state
        .rotation_keys
        .iter()
        .filter(|k| **k != ours && !wanted.rotation_keys.contains(k))
        .cloned()
        .collect();
    rotation_keys.extend(wanted.rotation_keys.iter().cloned());
    wanted.rotation_keys = rotation_keys;
    handle_free(store, wanted.handle(), did)?;
    Ok(wanted)
}
