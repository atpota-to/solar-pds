//! Files that hold a key of somebody's, read for every command that takes one, and made by
//! `plc key`.
//!
//! Such a key may have been made by this program or by another, and be years old when it is
//! wanted. So each way is read in which the programs for this write one down: 64
//! hexadecimal digits, or multibase as goat and MOOver have it, with or without the words
//! that they print around it. Digits alone do not say which of the two curves they are for.
//! Where it can be held against a list of keys, both are, and else it is secp256k1.

use crate::{USAGE, new_signing_key};
use solarpds_repo::{Curve, SigningKey};
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::Path;

/// A key in a file.
pub(crate) struct KeyFile<'a> {
    /// The file's name.
    pub(crate) file: &'a str,
    /// The key, or both that it may be.
    keys: Vec<SigningKey>,
}

/// The keys that a word may be: none, or one, or two if it does not say its curve.
fn keys_of(word: &str) -> Vec<SigningKey> {
    if let Ok(key) = SigningKey::from_multibase(word) {
        return vec![key];
    }
    let both = [Curve::K256, Curve::P256];
    let (curves, hex) = match word.split_once(':') {
        Some(("k256", hex)) => (both.get(..1), hex),
        Some(("p256", hex)) => (both.get(1..), hex),
        _ => (both.get(..), word),
    };
    let digits = |at: usize| hex.get(at..at + 2).filter(|two| !two.starts_with('+'));
    let secret: Option<Vec<u8>> = (0..64)
        .step_by(2)
        .map(|at| u8::from_str_radix(digits(at)?, 16).ok())
        .collect();
    let Some(secret) = secret.filter(|_| hex.len() == 64) else {
        return Vec::new();
    };
    let curves = curves.unwrap_or_default().iter();
    curves
        .filter_map(|curve| SigningKey::from_bytes(*curve, &secret).ok())
        .collect()
}

impl<'a> KeyFile<'a> {
    /// Reads the one key in a file.
    pub(crate) fn read(file: &'a str) -> Result<KeyFile<'a>, String> {
        let text = std::fs::read_to_string(file).map_err(|e| {
            let whose = match e.kind() {
                ErrorKind::PermissionDenied => {
                    ". The file has to be one that the user can read whom this runs as"
                }
                ErrorKind::InvalidData => {
                    ". The key has to stand in a file of plain text: save it once more as UTF-8"
                }
                _ => "",
            };
            format!("{file}: {e}{whose}")
        })?;
        // Some editors begin a file with a mark that nobody sees.
        let text = text.trim_start_matches('\u{feff}');
        let mut words = text.split_whitespace().map(keys_of);
        let keys = words.find(|keys| !keys.is_empty()).unwrap_or_default();
        if keys.is_empty() || words.any(|others| !others.is_empty()) {
            return Err(format!(
                "{file}: not a key, or more than one. A key is 64 hexadecimal digits, after p256: \
                 for P-256, or begins with z3vL or z42t"
            ));
        }
        Ok(KeyFile { file, keys })
    }

    /// The one of them that is in a list of `did:key`s, and its place in there.
    pub(crate) fn within(&self, list: &[String]) -> Option<(usize, &SigningKey)> {
        let named = |key: &SigningKey| {
            let name = key.public().to_did_key();
            list.iter().position(|one| *one == name)
        };
        self.keys.iter().find_map(|key| Some((named(key)?, key)))
    }

    /// Each key that it may be.
    pub(crate) fn each(&self) -> &[SigningKey] {
        &self.keys
    }

    /// What it is called where it is in none of the lists that it was looked for in.
    pub(crate) fn name(&self) -> String {
        let names: Vec<String> = self
            .keys
            .iter()
            .map(|key| key.public().to_did_key())
            .collect();
        format!("the key in {}, {}", self.file, names.join(" or "))
    }
}

/// Reads the key in a file, for whoever has nothing to hold it against.
pub(crate) fn read_key_file(file: &str) -> Result<SigningKey, String> {
    let mut keys = KeyFile::read(file)?.keys;
    Ok(keys.swap_remove(0))
}

/// Writes a line that nobody else is to read into a new file. It is on the disk when this
/// returns, and so is the name of the file, which its folder has. A file that is there is
/// left as it is, and is an error of the kind [`ErrorKind::AlreadyExists`].
pub(crate) fn new_secret_file(file: &str, line: &str) -> std::io::Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut made = options.open(file)?;
    let folder = Path::new(file).parent().filter(|p| *p != Path::new(""));
    let written = writeln!(made, "{line}")
        .and_then(|()| made.sync_all())
        .and_then(|()| File::open(folder.unwrap_or(Path::new(".")))?.sync_all());
    if written.is_err() {
        // Half a key would be taken for a file that is there the next time.
        let _ = std::fs::remove_file(file);
    }
    written
}

/// The `plc key` command: a new key in a new file.
pub(super) fn key(args: &[String]) -> Result<(), String> {
    let [file] = args else {
        return Err(USAGE.into());
    };
    if file.starts_with("--") {
        return Err(USAGE.into());
    }
    let key = new_signing_key()?;
    match new_secret_file(file, &key.to_multibase()) {
        Ok(()) => {}
        // Every command wants the public half, and nothing else would show it again.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let there = read_key_file(file)
                .map_err(|why| format!("there is a file already, which is left as it is. {why}"))?;
            println!(
                "{file} is there already, and is left as it is. The public half of the key in it:\
                 \n\n  {}",
                there.public().to_did_key()
            );
            return Ok(());
        }
        Err(e) => return Err(format!("{file}: {e}")),
    }
    println!(
        "A new key is in {file}, one line that only you can read. Its public half, which may be \
         shown to anybody:\n\n  {}\n\n\
         Give that to `solarpds create-account` or `solarpds plc change` with --recovery-key. From \
         then on the key in the file can take the account back whatever becomes of this machine, and \
         so can whoever else has it.\n\
         Do now: copy the file to a stick, or its line to paper, and write beside it the DID of the \
         account that it is for: without that nobody can tell which it was. Keep both away from \
         this machine, and take the file off it.",
        key.public().to_did_key()
    );
    Ok(())
}
