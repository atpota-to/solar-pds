//! Solar PDS: the command line.
//!
//! ```text
//! solarpds import <store> <repo.car> [--did <did>] [--key <multikey>]
//! solarpds export <store> <did> <out.car>
//! solarpds accounts <store>
//! solarpds record <store> <did> <collection> <record key>
//! ```
//!
//! `import` takes a repo export from any PDS and stores it as a new account,
//! after checking all of it. `--did` and `--key` make it also check who the
//! repo belongs to and that its commit is signed with that key.
//!
//! With `SOLARPDS_PEAK_MEMORY` set in the environment, each command ends by
//! printing the most memory the process had resident at once and how many
//! bytes it sent to storage.

use solarpds_repo::PublicKey;
use solarpds_store::{ImportOptions, Store};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage:
  solarpds import <store> <repo.car> [--did <did>] [--key <multikey>]
  solarpds export <store> <did> <out.car>
  solarpds accounts <store>
  solarpds record <store> <did> <collection> <record key>";

fn import(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut did, mut key) = (None, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--did" => did = Some(rest.next().ok_or("--did needs a value")?.as_str()),
            "--key" => key = Some(rest.next().ok_or("--key needs a value")?.as_str()),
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
    let mut store = Store::open(Path::new(store)).map_err(|e| e.to_string())?;
    let mut input = File::open(car).map_err(|e| format!("{car}: {e}"))?;
    let options = ImportOptions {
        expect_did: did,
        key: key.as_ref(),
        latest_rev_micros: None,
    };
    let report = store
        .import_repo(&mut input, &options)
        .map_err(|e| e.to_string())?;
    println!(
        "imported {}: {} records, {} tree nodes, revision {}",
        report.account.did, report.records, report.nodes, report.account.rev
    );
    if report.unused_blocks > 0 {
        println!(
            "dropped {} blocks that are not part of the repo",
            report.unused_blocks
        );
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
    let store = Store::open(Path::new(store)).map_err(|e| e.to_string())?;
    let file = File::create(out).map_err(|e| format!("{out}: {e}"))?;
    let report = store
        .export_repo(did, &mut BufWriter::new(file))
        .map_err(|e| e.to_string())?;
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
    let store = Store::open(Path::new(store)).map_err(|e| e.to_string())?;
    for did in store.account_dids().map_err(|e| e.to_string())? {
        if let Some(account) = store.account(&did).map_err(|e| e.to_string())? {
            println!("{did}  revision {}  commit {}", account.rev, account.commit);
        }
    }
    Ok(())
}

/// Prints one record the way `com.atproto.repo.getRecord` answers.
fn record(args: &[String]) -> Result<(), String> {
    let [store, did, collection, rkey] = args else {
        return Err(USAGE.into());
    };
    let store = Store::open(Path::new(store)).map_err(|e| e.to_string())?;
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((command, rest)) => match command.as_str() {
            "import" => import(rest),
            "export" => export(rest),
            "accounts" => accounts(rest),
            "record" => record(rest),
            _ => Err(USAGE.into()),
        },
        None => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("solarpds: {message}");
            ExitCode::FAILURE
        }
    }
}
