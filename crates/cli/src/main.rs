//! Solar PDS: the command line.
//!
//! ```text
//! solarpds import <store> <repo.car> [--did <did>] [--key <multikey>] [--any-revision]
//! solarpds export <store> <did> <out.car>
//! solarpds accounts <store>
//! solarpds record <store> <did> <collection> <record key>
//! solarpds identity <store> <did-document.json> [--handle <handle>] [--any-key]
//! solarpds blobs <store> <did> <file>...
//! solarpds serve <store> --hostname <name> [--listen <address:port>]
//! ```
//!
//! `import` takes a repo export from any PDS and stores it as a new account,
//! after checking all of it. `--did` and `--key` make it also check who the
//! repo belongs to and that its commit is signed with that key. A repo whose
//! revision is more than a few minutes ahead of this machine's clock is
//! refused, since nothing could be written after it until the clock caught
//! up; `--any-revision` skips that check, for a machine whose clock is wrong.
//!
//! `identity` gives an account its DID document, as the PLC directory or the
//! account's own web server serves it, and with it the account's handle: the
//! first `at://` name the document gives, unless `--handle` says otherwise.
//! The server has no way yet to look either up for itself. The document's
//! `#atproto` key must verify the repo's current commit, which shows the two
//! belong together; `--any-key` skips that, for a key that has since changed.
//!
//! `blobs` takes in the files of blobs the account's records refer to, such
//! as those fetched from its old server with `com.atproto.sync.getBlob`. A
//! file no record refers to is not taken.
//!
//! Only `import` creates a store. The other commands need one that exists.
//!
//! `serve` answers HTTP requests for what is in the store until it is
//! stopped. It speaks plain HTTP and expects something in front of it to
//! provide HTTPS, so it listens on this machine only unless told otherwise:
//! `127.0.0.1:2583`. `--hostname` is the name the outside world reaches it
//! by. Its first line of output is the address it is listening on.
//!
//! With `SOLARPDS_PEAK_MEMORY` set in the environment, each command ends by
//! printing the most memory the process had resident at once and how many
//! bytes it sent to storage.
//!
//! `SOLARPDS_CACHE_KIB` sets how much memory the store may use to cache
//! pages, in KiB. The default is 2048. It is here for measuring how small
//! the store can run; it will move into the server's settings.

use solarpds_drisl::{Value, from_json};
use solarpds_repo::{Commit, PublicKey};
use solarpds_server::{App, Config, Limits};
use solarpds_store::{BlobAdded, ImportOptions, Store};
use solarpds_syntax::Handle;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage:
  solarpds import <store> <repo.car> [--did <did>] [--key <multikey>] [--any-revision]
  solarpds export <store> <did> <out.car>
  solarpds accounts <store>
  solarpds record <store> <did> <collection> <record key>
  solarpds identity <store> <did-document.json> [--handle <handle>] [--any-key]
  solarpds blobs <store> <did> <file>...
  solarpds serve <store> --hostname <name> [--listen <address:port>]";

/// The largest DID document taken. Real ones are a kilobyte or two.
const MAX_DID_DOC: u64 = 64 * 1024;

/// How far ahead of this machine's clock a repo's revision may be.
const CLOCK_LEEWAY_MICROS: u64 = 5 * 60 * 1_000_000;

/// Opens a store, creating it if `create` allows, and applies the settings
/// taken from the environment.
fn open(path: &str, create: bool) -> Result<Store, String> {
    let path = Path::new(path);
    let mut store = if create {
        Store::open(path)
    } else {
        Store::open_existing(path)
    }
    .map_err(|e| e.to_string())?;
    if let Some(value) = std::env::var_os("SOLARPDS_CACHE_KIB") {
        let kib = value
            .to_str()
            .and_then(|v| v.parse::<u32>().ok())
            .ok_or("SOLARPDS_CACHE_KIB must be a whole number of KiB")?;
        store.set_cache_kib(kib).map_err(|e| e.to_string())?;
    }
    Ok(store)
}

fn import(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut did, mut key, mut any_revision) = (None, None, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--did" => did = Some(rest.next().ok_or("--did needs a value")?.as_str()),
            "--key" => key = Some(rest.next().ok_or("--key needs a value")?.as_str()),
            "--any-revision" => any_revision = true,
            _ => plain.push(arg.as_str()),
        }
    }
    let [store, car] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let key = match key {
        Some(k) => Some(
            match k.strip_prefix("did:key:") {
                Some(_) => PublicKey::from_did_key(k),
                None => PublicKey::from_multikey(k),
            }
            .map_err(|e| format!("--key: {e}"))?,
        ),
        None => None,
    };
    let latest_rev_micros = if any_revision {
        None
    } else {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "this machine's clock is set before 1970")?;
        Some(
            u64::try_from(now.as_micros())
                .unwrap_or(u64::MAX)
                .saturating_add(CLOCK_LEEWAY_MICROS),
        )
    };
    // Open the input first: a mistyped file name should not create a store.
    let mut input = File::open(car).map_err(|e| format!("{car}: {e}"))?;
    let mut store = open(store, true)?;
    let options = ImportOptions {
        expect_did: did,
        key: key.as_ref(),
        latest_rev_micros,
    };
    let report = store
        .import_repo(&mut input, &options)
        .map_err(|e| match e {
            solarpds_store::ImportError::RevOutOfRange if !any_revision => format!(
                "{e}. The repo's revision is ahead of this machine's clock; \
             check the clock, or pass --any-revision"
            ),
            other => other.to_string(),
        })?;
    println!(
        "imported {}: {} records, {} tree nodes, revision {}",
        report.account.did, report.records, report.nodes, report.account.rev
    );
    if report.unused_blocks > 0 {
        println!(
            "dropped at least {} blocks that are not part of the repo",
            report.unused_blocks
        );
    }
    if report.records_without_type > 0 {
        println!("{} records have no $type", report.records_without_type);
    }
    if key.is_none() {
        println!("the commit's signature was not checked (no --key)");
    }
    Ok(())
}

fn export(args: &[String]) -> Result<(), String> {
    let [store, did, out] = args else {
        return Err(USAGE.into());
    };
    let store = open(store, false)?;
    if store.account(did).map_err(|e| e.to_string())?.is_none() {
        return Err(format!("no account {did} in that store"));
    }
    // Write beside the target and move it into place at the end, so a failed
    // export never leaves half a file, and never empties a file that was
    // already there.
    let target = PathBuf::from(out);
    let mut partial = target.clone().into_os_string();
    partial.push(format!(".partial-{}", std::process::id()));
    let partial = PathBuf::from(partial);
    let file = File::create_new(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    let written = (|| {
        let mut writer = BufWriter::new(file);
        let report = store
            .export_repo(did, &mut writer)
            .map_err(|e| e.to_string())?;
        let file = writer.into_inner().map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        Ok::<_, String>(report)
    })();
    let report = match written {
        Ok(report) => report,
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            return Err(e);
        }
    };
    if let Err(e) = std::fs::rename(&partial, &target) {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("{out}: {e}"));
    }
    println!(
        "exported {did}: {} records, {} tree nodes, {} bytes",
        report.records, report.nodes, report.bytes
    );
    Ok(())
}

fn accounts(args: &[String]) -> Result<(), String> {
    let [store] = args else {
        return Err(USAGE.into());
    };
    let store = open(store, false)?;
    for did in store.account_dids().map_err(|e| e.to_string())? {
        if let Some(account) = store.account(&did).map_err(|e| e.to_string())? {
            let handle = account.handle.as_deref().unwrap_or("(no handle)");
            println!(
                "{did}  {handle}  revision {}  commit {}",
                account.rev, account.commit
            );
        }
    }
    Ok(())
}

/// Prints one record the way `com.atproto.repo.getRecord` answers.
fn record(args: &[String]) -> Result<(), String> {
    let [store, did, collection, rkey] = args else {
        return Err(USAGE.into());
    };
    let store = open(store, false)?;
    let account = store
        .account(did)
        .map_err(|e| e.to_string())?
        .ok_or("no account with that DID")?;
    let record = store
        .record(&account, collection, rkey)
        .map_err(|e| e.to_string())?
        .ok_or("no such record")?;
    // The DID, collection and record key have a syntax that needs no
    // escaping in JSON, and the store only holds ones that passed it.
    let mut out = format!(
        "{{\"uri\":\"at://{did}/{collection}/{rkey}\",\"cid\":\"{}\",\"value\":",
        record.cid
    )
    .into_bytes();
    solarpds_drisl::to_json(&record.bytes, &mut out).map_err(|e| e.to_string())?;
    out.extend_from_slice(b"}\n");
    std::io::stdout().write_all(&out).map_err(|e| e.to_string())
}

/// The `#atproto` key a DID document gives, if it gives one this code can
/// read.
fn atproto_key(doc: &Value) -> Option<PublicKey> {
    let Some(Value::Array(methods)) = doc.get("verificationMethod") else {
        return None;
    };
    methods.iter().find_map(|method| {
        let Some(Value::Text(id)) = method.get("id") else {
            return None;
        };
        let Some(Value::Text(key)) = method.get("publicKeyMultibase") else {
            return None;
        };
        if !(id == "#atproto" || id.ends_with("#atproto")) {
            return None;
        }
        PublicKey::from_multikey(key).ok()
    })
}

/// Gives an account its DID document and handle.
fn identity(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut handle, mut any_key) = (None, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--handle" => handle = Some(rest.next().ok_or("--handle needs a value")?.as_str()),
            "--any-key" => any_key = true,
            _ => plain.push(arg.as_str()),
        }
    }
    let [store, file] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let mut json = Vec::new();
    File::open(file)
        .and_then(|f| f.take(MAX_DID_DOC + 1).read_to_end(&mut json))
        .map_err(|e| format!("{file}: {e}"))?;
    if json.len() as u64 > MAX_DID_DOC {
        return Err(format!("{file}: larger than {MAX_DID_DOC} bytes"));
    }
    let doc = from_json(&json).map_err(|e| format!("{file}: {e}"))?;
    let Some(Value::Text(did)) = doc.get("id") else {
        return Err(format!("{file}: a DID document needs an id"));
    };
    let store = open(store, false)?;
    let account = store
        .account(did)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no account {did} in that store"))?;

    let given = match doc.get("alsoKnownAs") {
        Some(Value::Array(names)) => names.iter().find_map(|name| match name {
            Value::Text(text) => text.strip_prefix("at://"),
            _ => None,
        }),
        _ => None,
    };
    let handle = handle.or(given);
    if let Some(handle) = handle
        && Handle::new(handle).is_err()
    {
        return Err(format!("{handle:?} is not a valid handle"));
    }
    if !any_key {
        let key = atproto_key(&doc).ok_or(
            "the document gives no #atproto key this server can read; --any-key skips this check",
        )?;
        let commit = store
            .commit_bytes(&account)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Commit::decode(&bytes).map_err(|e| e.to_string()))?;
        commit.verify(&key).map_err(|_| {
            "the document's #atproto key does not verify the repo's current commit; \
             --any-key skips this check"
                .to_owned()
        })?;
    }
    let mut bytes = Vec::new();
    if !doc.encode(&mut bytes) {
        return Err(format!(
            "{file}: the document holds a link that is not a CID"
        ));
    }
    store
        .set_identity(did, handle, &bytes)
        .map_err(|e| e.to_string())?;
    match handle {
        Some(handle) => println!("{did} is {}", handle.to_ascii_lowercase()),
        None => println!("{did} has a document and no handle"),
    }
    if handle.is_some() && handle != given {
        println!(
            "the document does not give that handle, so describeRepo will say it is not correct"
        );
    }
    Ok(())
}

/// Takes in blob files for an account.
fn blobs(args: &[String]) -> Result<(), String> {
    let [store, did, files @ ..] = args else {
        return Err(USAGE.into());
    };
    if files.is_empty() {
        return Err(USAGE.into());
    }
    let store = open(store, false)?;
    let account = store
        .account(did)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no account {did} in that store"))?;
    let mut failed = 0;
    for file in files {
        let added = File::open(file)
            .map_err(|e| e.to_string())
            .and_then(|mut f| store.add_blob(&account, &mut f).map_err(|e| e.to_string()));
        match added {
            Ok(BlobAdded::Added(info)) => {
                println!(
                    "{file}: added {} ({}, {} bytes)",
                    info.cid, info.mime, info.size
                );
            }
            Ok(BlobAdded::AlreadyHere(info)) => println!("{file}: {} was already here", info.cid),
            Err(e) => {
                failed += 1;
                eprintln!("solarpds: {file}: {e}");
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} of {} files were not taken", files.len()));
    }
    Ok(())
}

/// Serves the store over HTTP until the process is stopped.
fn serve(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut hostname, mut listen) = (None, "127.0.0.1:2583");
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--hostname" => hostname = Some(rest.next().ok_or("--hostname needs a value")?),
            "--listen" => listen = rest.next().ok_or("--listen needs a value")?,
            _ => plain.push(arg.as_str()),
        }
    }
    let ([store], Some(hostname)) = (plain.as_slice(), hostname) else {
        return Err(USAGE.into());
    };
    let store = open(store, false)?;
    let app = App::new(
        store,
        Config {
            hostname: hostname.clone(),
        },
    )?;
    let listener = TcpListener::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    println!("listening on {address}");
    // Standard output may be a pipe that someone is waiting on.
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    Err(solarpds_server::serve(listener, app, Limits::default()).to_string())
}

/// One number from a `/proc/self` file whose lines look like `name: value`.
/// Linux only; elsewhere there is no such file and this returns `None`.
fn proc_value(file: &str, name: &str) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/self/{file}")).ok()?;
    let line = text.lines().find(|l| l.starts_with(name))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn main() -> ExitCode {
    let code = run();
    // For measuring: set SOLARPDS_PEAK_MEMORY to have the peak printed.
    if std::env::var_os("SOLARPDS_PEAK_MEMORY").is_some() {
        // The most memory resident at once, and the bytes sent to storage,
        // both as the kernel counted them for this process.
        if let Some(kib) = proc_value("status", "VmHWM:") {
            eprintln!("peak resident memory: {kib} KiB");
        }
        if let Some(bytes) = proc_value("io", "write_bytes:") {
            eprintln!("bytes written to storage: {bytes}");
        }
    }
    code
}

fn run() -> ExitCode {
    // Arguments that are not valid text are refused, not a crash.
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(|a| a.into_string())
        .collect();
    let result = match args.as_deref().map(<[String]>::split_first) {
        Err(_) => Err("arguments must be valid UTF-8".into()),
        Ok(Some((command, rest))) => match command.as_str() {
            "import" => import(rest),
            "export" => export(rest),
            "accounts" => accounts(rest),
            "record" => record(rest),
            "identity" => identity(rest),
            "blobs" => blobs(rest),
            "serve" => serve(rest),
            _ => Err(USAGE.into()),
        },
        Ok(None) => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("solarpds: {message}");
            ExitCode::FAILURE
        }
    }
}
