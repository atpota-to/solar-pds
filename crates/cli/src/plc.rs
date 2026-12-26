//! The `plc` command: what a `did:plc` is, looked at and changed at the machine.
//!
//! `check` and `genesis` ask nobody and send nothing. The files that hold a key of somebody's
//! are read here, for the other commands too.

use crate::{SAME_KEY, USAGE, not_made, note, read_or_make_spaces_key};
use solarpds_drisl::{Value, from_json};
use solarpds_repo::{Curve, PublicKey, SigningKey, plc};
use solarpds_syntax::Handle;
use std::fs::File;
use std::io::{Read, Write};

/// Reads a private key from a file: 64 hexadecimal digits, with `p256:` in
/// front for a P-256 key, and `k256:` or nothing for secp256k1.
pub(crate) fn read_key_file(file: &str) -> Result<SigningKey, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let text = text.trim();
    let (curve, hex) = match text.strip_prefix("p256:") {
        Some(hex) => (Curve::P256, hex),
        None => (Curve::K256, text.strip_prefix("k256:").unwrap_or(text)),
    };
    let secret: Option<Vec<u8>> = (hex.len() == 64)
        .then(|| {
            (0..32)
                .map(|i| {
                    hex.get(2 * i..2 * i + 2)
                        .and_then(|b| u8::from_str_radix(b, 16).ok())
                })
                .collect()
        })
        .flatten();
    secret
        .and_then(|secret| SigningKey::from_bytes(curve, &secret).ok())
        .ok_or_else(|| format!("{file}: not a key: 64 hexadecimal digits, after p256: for P-256"))
}

/// The largest list of a DID's operations taken. Each is about a kilobyte.
const MAX_PLC_LOG: u64 = 1024 * 1024;

/// The `plc` command: a `did:plc`'s operations made and checked.
pub(crate) fn plc(args: &[String]) -> Result<(), String> {
    match args.split_first() {
        Some((command, rest)) if command == "check" => plc_check(rest),
        Some((command, rest)) if command == "genesis" => plc_genesis(rest),
        Some((command, _)) if ["key", "look", "change"].contains(&command.as_str()) => {
            Err(not_made(&format!("plc {command}")))
        }
        _ => Err(USAGE.into()),
    }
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
