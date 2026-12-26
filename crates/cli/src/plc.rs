//! The `plc` command: what a `did:plc` is, looked at and changed at the machine.
//!
//! `check` and `genesis` ask nobody and send nothing. The files that hold a key of somebody's
//! are read in `keys`, for the other commands too.

mod change;
mod keys;
mod look;

pub(crate) use change::{may_have, our_keys, present, signed};
pub(crate) use keys::{KeyFile, new_secret_file, read_key_file};
pub(crate) use look::{show_change, span};

use crate::moving::typed;
use crate::{SAME_KEY, USAGE, note, read_or_make_spaces_key};
use solarpds_drisl::{Value, from_json};
use solarpds_repo::{PublicKey, plc};
use solarpds_server::identity::{End, Present, told, unended};
use solarpds_store::{Settled, Store};
use solarpds_syntax::Handle;
use std::fs::File;
use std::io::{Read, Write};

/// The largest list of a DID's operations taken. Each is about a kilobyte.
const MAX_PLC_LOG: u64 = 1024 * 1024;

/// The `plc` command: a `did:plc`'s operations made and checked.
pub(crate) fn plc(args: &[String]) -> Result<(), String> {
    match args.split_first() {
        Some((command, rest)) if command == "check" => plc_check(rest),
        Some((command, rest)) if command == "genesis" => plc_genesis(rest),
        Some((command, rest)) if command == "key" => keys::key(rest),
        Some((command, rest)) if command == "look" => look::look(rest),
        Some((command, rest)) if command == "change" => change::change(rest),
        _ => Err(USAGE.into()),
    }
}

/// Says how an operation ended that a command had for a DID, and gives the DID as it was read
/// last if it landed. An error if it did not come to what it was for.
pub(crate) fn ended(path: &str, did: &str, end: End) -> Result<Option<Present>, String> {
    match end {
        End::Nothing | End::LetGo(_) => Ok(None),
        End::Settled(ending) => {
            let (kept, seen) = (&ending.operation, &ending.now.seen);
            let told = told(did, kept, &ending.settled, seen);
            if matches!(ending.settled, Settled::Landed(_)) {
                println!("{told}.");
                return Ok(Some(ending.now));
            }
            let again = match ending.settled {
                Settled::Overtaken | Settled::Dead { .. } => {
                    " what somebody else did meanwhile. Run this again if it is still wanted"
                }
                _ => " more",
            };
            Err(format!(
                "{told}. `solarpds plc look {} {did}` shows{again}",
                typed(path)
            ))
        }
        End::Refused(why) => Err(format!(
            "{}. Nothing was changed, and nothing is kept of it",
            unended(&why)
        )),
        End::Stays(why) if why.contains("The same command goes on with it") => Err(why),
        End::Stays(why) => Err(format!(
            "{}. What became of the operation for {did} is not known yet, and it is kept here. The \
             same command goes on with it",
            unended(&why)
        )),
    }
}

/// Says so if the handle that a DID gives is not the account's here, as where another account
/// here has it. The identity is as it was wanted all the same.
pub(crate) fn without_its_handle(
    store: &Store,
    path: &str,
    did: &str,
    handle: Option<&str>,
) -> Result<(), String> {
    let account = store.account(did).map_err(|e| e.to_string())?;
    let (Some(account), Some(handle)) = (account, handle) else {
        return Ok(());
    };
    if account.handle.as_deref() == Some(handle) {
        return Ok(());
    }
    let whose = store.account_by_handle(handle).map_err(|e| e.to_string())?;
    let whose = whose.map_or_else(String::new, |other| {
        format!(": another account here has it, {}", other.did)
    });
    let handle = solarpds_fetch::printable(handle.as_bytes(), handle.len());
    println!(
        "THE HANDLE IS MISSING HERE: {did} gives {handle}, and the account has {} here{whose}. \
         Nobody finds {did} by that handle at this server. This gives it another: `solarpds plc \
         change {} {did} --handle <handle>`.",
        account.handle.as_deref().unwrap_or("none"),
        typed(path)
    );
    Ok(())
}

/// Checks a DID's operations, as the PLC directory's `/<did>/log` gives
/// them, and prints the DID document the last one makes.
fn plc_check(args: &[String]) -> Result<(), String> {
    let [did, file] = args else {
        return Err(USAGE.into());
    };
    let mut bytes = Vec::new();
    let read = if file == "-" {
        std::io::stdin()
            .take(MAX_PLC_LOG + 1)
            .read_to_end(&mut bytes)
    } else {
        File::open(file).and_then(|f| f.take(MAX_PLC_LOG + 1).read_to_end(&mut bytes))
    };
    read.map_err(|e| format!("{file}: {e}"))?;
    if bytes.len() as u64 > MAX_PLC_LOG {
        return Err(format!("{file}: larger than {MAX_PLC_LOG} bytes"));
    }
    let log = match from_json(&bytes).map_err(|e| format!("{file}: {e}"))? {
        Value::Array(ops) => ops,
        _ => return Err(format!("{file}: not a list of operations")),
    };
    let state = plc::check_log(did, &log).map_err(|e| format!("{did}: {e}"))?;
    let Some(state) = state else {
        return Err(format!("{did} has been tombstoned: it is no more"));
    };
    let mut doc = Vec::new();
    if !plc::document(did, &state).encode(&mut doc) {
        return Err("the document could not be written".into());
    }
    let mut json = Vec::new();
    solarpds_drisl::to_json(&doc, &mut json).map_err(|e| e.to_string())?;
    let mut out = std::io::stdout().lock();
    out.write_all(&json)
        .and_then(|()| out.write_all(b"\n"))
        .map_err(|e| e.to_string())
}

/// Makes a DID's genesis operation, signed with the key in `key-file`, and
/// prints the DID and the operation, ready for the PLC directory.
fn plc_genesis(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut handle, mut pds, mut signing, mut spaces_key) = (None, None, None, None);
    let mut rotation = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--handle" => handle = Some(rest.next().ok_or("--handle needs a handle")?),
            "--pds" => pds = Some(rest.next().ok_or("--pds needs a URL")?),
            "--signing-key" => signing = Some(rest.next().ok_or("--signing-key needs a did:key")?),
            "--spaces-key" => {
                spaces_key = Some(rest.next().ok_or("--spaces-key needs a key file")?);
            }
            "--rotation-key" => {
                rotation.push(rest.next().ok_or("--rotation-key needs a did:key")?.clone())
            }
            _ => plain.push(arg.as_str()),
        }
    }
    let ([file], Some(handle), Some(pds)) = (plain.as_slice(), handle, pds) else {
        return Err(USAGE.into());
    };
    Handle::new(handle).map_err(|_| format!("{handle:?} is not a handle"))?;
    let key = read_key_file(file)?;
    for named in &rotation {
        PublicKey::from_did_key(named).map_err(|_| format!("{named:?} is not a did:key"))?;
    }
    // The keys named first are the more powerful, as a person's own
    // recovery key should be; the one signing comes after them.
    let own = key.public().to_did_key();
    if !rotation.contains(&own) {
        rotation.push(own);
    }
    let signing_key = match signing {
        Some(named) => {
            PublicKey::from_did_key(named).map_err(|_| format!("{named:?} is not a did:key"))?
        }
        None => key.public(),
    };
    let mut state = plc::State::new(rotation, &signing_key, handle, pds);
    if let Some(file) = spaces_key {
        let (_, named) = read_or_make_spaces_key(file)?;
        if named == signing_key || state.rotation_keys.contains(&named.to_did_key()) {
            return Err(SAME_KEY.into());
        }
        state = state.with_method("atproto_kem", &named);
    } else {
        // Said now, since the DID can be given one later only by another
        // operation, which this program does not sign with a key in a file.
        note(format_args!(
            "the operation names no key for spaces, which some newer apps use: --spaces-key \
             gives it one"
        ));
    }
    let op = plc::sign(&state.operation(None), &key).ok_or("the operation could not be signed")?;
    let did = plc::did_for_genesis(&op).ok_or("the operation could not be written")?;
    let mut bytes = Vec::new();
    if !op.encode(&mut bytes) {
        return Err("the operation could not be written".into());
    }
    let mut json = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut json).map_err(|e| e.to_string())?;
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "{{\"did\":\"{did}\",\"operation\":{}}}",
        String::from_utf8_lossy(&json)
    )
    .map_err(|e| e.to_string())
}
