//! Starting a program that was built along with the tests, or a test program
//! itself once more.
//!
//! `tools/test-arm.sh` builds everything for another processor and names in
//! `SOLARPDS_TEST_RUNNER` what runs it here. A shell, or the system, cannot
//! start such a program by its path alone.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

/// Whether programs built with the tests run by way of another one here.
pub fn is_emulated() -> bool {
    !runner().is_empty()
}

/// What runs them, word by word; nothing where they run as they are.
fn runner() -> Vec<String> {
    let words = std::env::var("SOLARPDS_TEST_RUNNER").unwrap_or_default();
    words.split_whitespace().map(str::to_owned).collect()
}

/// The words that start this program: for `exec "$@"` in a shell, with what it
/// is to be told after them.
pub fn words(program: impl AsRef<OsStr>) -> Vec<OsString> {
    let mut words: Vec<OsString> = runner().into_iter().map(OsString::from).collect();
    words.push(program.as_ref().to_owned());
    words
}

/// A command that starts this program.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut words = words(program).into_iter();
    let mut command = Command::new(words.next().unwrap());
    command.args(words);
    command
}

/// The same as somebody would type it into a shell.
pub fn typed(program: impl AsRef<OsStr>) -> String {
    let quoted = |word: OsString| format!("'{}'", word.to_str().unwrap().replace('\'', r"'\''"));
    let words: Vec<String> = words(program).into_iter().map(quoted).collect();
    words.join(" ")
}

/// Puts this program into a folder under a name, for a shell that is to find
/// it there. Whatever has that name already stays.
#[cfg(unix)]
pub fn known_as(name: &str, folder: &Path, program: impl AsRef<OsStr>) {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let at = folder.join(name);
    if at.exists() {
        return;
    }
    if is_emulated() {
        let script = format!("#!/bin/sh\nexec {} \"$@\"\n", typed(program));
        std::fs::write(&at, script).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    } else {
        symlink(program.as_ref(), &at).unwrap();
    }
}
