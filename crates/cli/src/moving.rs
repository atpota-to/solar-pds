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
use solarpds_server::plc_directory;
use solarpds_store::{Account, BlobAdded, BlobError, ImportOptions, Store};
use std::fs::File;
use std::io::Read;

/// The largest repo taken in or sent out, and the largest blob.
const MAX_TRANSFER: usize = 4 * 1024 * 1024 * 1024;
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

    /// What the server said when it refused.
    fn refused(&self, nsid: &str, status: u16, body: &[u8]) -> String {
        let said = from_json(body).ok();
        let error = said.as_ref().and_then(|v| text_of(v, "error"));
        let message = said.as_ref().and_then(|v| text_of(v, "message"));
        match (error, message) {
            (Some(e), Some(m)) => format!("{} refused {nsid}: {status} {e}: {m}", self.base),
            (Some(e), None) => format!("{} refused {nsid}: {status} {e}", self.base),
            _ => {
                let text: String = String::from_utf8_lossy(body).chars().take(200).collect();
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
            return Err(self.refused(nsid, opened.status, &body));
        }
        Ok(opened)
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
) -> Result<State, String> {
    let mut chain = log.to_vec();
    chain.push(op.clone());
    let made = plc::check_log(did, &chain)
        .map_err(|e| format!("the operation for {did} does not follow its chain: {e}"))?;
    if made.as_ref().map(canonical) != Some(canonical(wanted)) {
        return Err(format!(
            "the operation for {did} does not say what was asked of it"
        ));
    }
    plc_directory::submit(directory, did, &op)?;
    let (kept, _) = current(directory, did)?;
    if canonical(&kept) != canonical(wanted) {
        return Err(format!(
            "the PLC directory took {did}'s operation, and gives back something else"
        ));
    }
    Ok(kept)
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
}

/// The `move-in` command.
pub fn move_in(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut from, mut handle, mut password, mut hostname, mut token) =
        (None, None, None, None, None);
    let mut directory = plc_directory::DEFAULT;
    let mut recovery = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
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
        if !did.starts_with("did:plc:") {
            return Err(format!(
                "{did} is not a did:plc: only those can move here yet"
            ));
        }
        let (state, log) = current(self.directory, &did)?;
        Ok((old, did, state, log))
    }

    /// The first half: the copy, and the code asked for.
    fn copy(&self) -> Result<(), String> {
        let (old, did, state, _) = self.begin()?;
        let mut store = open(self.store, true)?;
        match store.account(&did).map_err(|e| e.to_string())? {
            Some(account)
                if store
                    .account_status(&account)
                    .map_err(|e| e.to_string())?
                    .is_none() =>
            {
                return Err(format!("{did} is already here, and active"));
            }
            Some(_) => println!("{did} was copied here already; asking for a new code"),
            None => {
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
                let report = store.import_repo(&mut repo.body, &options).map_err(|e| {
                    repo.body
                        .failure()
                        .map_or_else(|| e.to_string(), |f| f.to_string())
                })?;
                store
                    .set_signing_key(&did, &new_signing_key()?)
                    .map_err(|e| e.to_string())?;
                let account = store
                    .account(&did)
                    .map_err(|e| e.to_string())?
                    .ok_or("the account was not kept")?;
                let blobs = copy_blobs(&old, &store, &account)?;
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
                println!(
                    "copied {did}: {} records and {blobs} blobs, and its preferences; \
                     it is here, deactivated, until the move is finished",
                    report.records
                );
            }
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
        // Nothing written there since the copy, or it would be lost.
        let latest = old.get("com.atproto.sync.getLatestCommit", &[("did", &did)])?;
        if text_of(&latest, "rev") != Some(account.rev.to_string().as_str()) {
            return Err(format!(
                "{did} has been written to at {} since it was copied here; \
                 the copy here would lose that",
                self.from
            ));
        }
        let signing = store
            .signing_key_public(&account)
            .map_err(|e| e.to_string())?
            .ok_or("the store holds no signing key for the account")?;
        let rotation = store.plc_rotation_key().map_err(|e| e.to_string())?;
        let mut rotation_keys = self.recovery.clone();
        rotation_keys.push(rotation.public().to_did_key());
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
        let now = send_operation(self.directory, &did, &log, op, &wanted)?;
        keep_identity(&store, &did, &now)?;
        store
            .activate(&did, now_micros()?)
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

/// Copies the blobs the old server lists for the account, each taken in as
/// it comes. One no record here refers to is passed over.
fn copy_blobs(old: &Remote, store: &Store, account: &Account) -> Result<usize, String> {
    let mut cursor: Option<String> = None;
    let mut copied = 0;
    loop {
        let mut query = vec![("did", account.did.as_str()), ("limit", "500")];
        if let Some(cursor) = &cursor {
            query.push(("cursor", cursor));
        }
        let page = old.get("com.atproto.sync.listBlobs", &query)?;
        let cids: Vec<String> = match page.get("cids") {
            Some(Value::Array(cids)) => cids
                .iter()
                .filter_map(|c| match c {
                    Value::Text(c) => Some(c.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for cid in &cids {
            Cid::parse(cid)
                .map_err(|_| format!("{} listed {cid:?}, which is not a CID", old.base))?;
            let mut blob = old.open(
                "com.atproto.sync.getBlob",
                &[("did", &account.did), ("cid", cid)],
            )?;
            match store.add_blob(account, &mut blob.body) {
                Ok(BlobAdded::Added(_) | BlobAdded::AlreadyHere(_)) => copied += 1,
                Err(BlobError::NotReferenced(_)) => {}
                Err(e) => {
                    return Err(blob.body.failure().map_or_else(
                        || format!("blob {cid}: {e}"),
                        |f| format!("blob {cid}: {f}"),
                    ));
                }
            }
        }
        cursor = text_of(&page, "cursor").map(str::to_owned);
        if cids.is_empty() || cursor.is_none() {
            return Ok(copied);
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
    let store = open(store_path, false)?;
    let account = store
        .account(did)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no account {did} in that store"))?;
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
        for cid in &missing {
            let parsed =
                Cid::parse(cid).map_err(|_| format!("{to} listed {cid:?}, which is not a CID"))?;
            let Some(info) = store.blob(&account, &parsed).map_err(|e| e.to_string())? else {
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
        cursor = text_of(&page, "cursor").map(str::to_owned);
        if missing.is_empty() || cursor.is_none() {
            break;
        }
    }
    if let Some(bytes) = store.preferences(&account).map_err(|e| e.to_string())? {
        let list = Value::decode(&bytes).map_err(|e| e.to_string())?;
        if let Err(e) = new.post(
            "app.bsky.actor.putPreferences",
            &object(vec![("preferences", list)]),
        ) {
            println!("the preferences were not sent: {e}");
        }
    }

    // The operation that names the new server, signed with this store's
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
    let prev = log
        .last()
        .and_then(plc::cid)
        .ok_or("the DID's chain has no last operation")?;
    handle_free(&store, wanted.handle(), did)?;
    let op = plc::sign(&wanted.operation(Some(&prev)), &rotation)
        .ok_or("the operation could not be signed")?;
    let now_state = send_operation(directory, did, &log, op, &wanted)?;
    keep_identity(&store, did, &now_state)?;
    new.post_empty("com.atproto.server.activateAccount")?;
    store
        .deactivate(did, now_micros()?)
        .map_err(|e| e.to_string())?;
    println!(
        "{did} has moved to {to}: {blobs} blobs sent, the PLC directory names it, \
         it is active there and deactivated here"
    );
    Ok(())
}
