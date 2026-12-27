//! Starting a program that was built along with the tests, or a test program
//! itself once more.
//!
//! `tools/test-arm.sh` builds everything for another processor and names in
//! `SOLARPDS_TEST_RUNNER` what runs it here. A shell, or the system, cannot
//! start such a program by its path alone.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Whether programs built with the tests run by way of another one here.
pub fn is_emulated() -> bool {
    !runner().is_empty()
}

/// Whether what takes long is to be done in part here: under emulation, which is
/// many times slower, unless `SOLARPDS_TEST_WHOLE` is set.
///
/// For tests that try the same code at every byte, at every request or with many
/// seeds. What they look for is mostly not up to the processor, and they are done
/// whole where the tests run on the processor that there is.
pub fn is_in_part() -> bool {
    is_emulated() && std::env::var_os("SOLARPDS_TEST_WHOLE").is_none()
}

/// How long anything is waited for before it counts as never coming: an answer, or a thing
/// that another thread is to do. Longer under emulation, where an answer that takes a second
/// elsewhere has taken more than twenty beside other programs.
///
/// Not for a test that something is done soon enough. That has a time of its own.
pub fn patience() -> Duration {
    Duration::from_secs(if is_emulated() { 120 } else { 20 })
}

/// How far apart such a test goes, or by how much it divides its seeds: `n` where
/// it is done in part, and 1 elsewhere.
pub fn one_in(n: usize) -> usize {
    if is_in_part() { n } else { 1 }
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

/// A command that starts this program with mounts of its own, which `mounts` makes: words
/// for a shell, to which `$1` is what `on` says. The rest of the machine sees none of them.
///
/// Only root can have such, and not in every container. Elsewhere this is `None`, and it
/// is printed that nothing was tried, which is no failure of what was to be tried.
pub fn mounted(mounts: &str, on: &Path, program: impl AsRef<OsStr>) -> Option<Command> {
    let start = |words: Vec<OsString>| {
        let mut command = Command::new("unshare");
        command.args(["-m", "sh", "-c"]);
        command.arg(format!(
            "mount --make-rprivate / && {mounts} && shift && exec \"$@\""
        ));
        command.arg("sh").arg(on).args(words);
        command
    };
    let tried = start(vec!["true".into()]).output();
    if tried.is_ok_and(|tried| tried.status.success()) {
        return Some(start(words(program)));
    }
    eprintln!("not tried: only root can have mounts of its own, and there are none to be had here");
    None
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
