//! Keys, passwords and tokens are drawn from the system by its own call, and not
//! read from `/dev/urandom`. On an older kernel the file gives bytes at once after the
//! machine has started, before it has gathered anything that nobody could guess, and a
//! file can be missing, or be something else, where a program is shut in. The call waits
//! until there is something to give.
//!
//! Only root can put something else in the place of that file, so without it nothing is
//! tried here, and that is said.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::process::Command;

const PROGRAM: &str = env!("CARGO_BIN_EXE_solarpds");
const DID: &str = "did:web:a.example.com";

#[test]
fn what_dev_urandom_gives_is_not_asked() {
    let dir = TempDir::new("random-bytes");
    let not_random = dir.file("sevens");
    std::fs::write(&not_random, [7; 65_536]).unwrap();
    let run = |args: &[&str]| {
        Command::new("unshare")
            .args(["-m", "sh", "-c"])
            .arg(
                "mount --make-rprivate / && mount --bind \"$1\" /dev/urandom || exit 77; \
                 shift; exec \"$@\"",
            )
            .arg("sh")
            .arg(&not_random)
            .arg(PROGRAM)
            .args(args)
            .output()
            .unwrap()
    };
    let mut drawn = Vec::new();
    for store in ["one.db", "two.db"] {
        let path = dir.file(store);
        let path = path.to_str().unwrap();
        let made = run(&["create-account", path, DID]);
        if made.status.code() == Some(77) {
            println!("not tried: nothing can be mounted here");
            return;
        }
        assert!(made.status.success(), "{made:?}");
        let said = String::from_utf8(made.stdout).unwrap();
        let mut words = said.split_whitespace();
        let key = words.find(|word| word.starts_with("did:key:"));
        drawn.push(key.unwrap().to_owned());
        for name in ["phone", "laptop"] {
            let made = run(&["app-password", path, DID, "create", name]);
            assert!(made.status.success(), "{made:?}");
            let said = String::from_utf8(made.stdout).unwrap();
            let is_one = |word: &&str| word.len() == 19 && word.matches('-').count() == 3;
            drawn.push(said.split_whitespace().find(is_one).unwrap().to_owned());
        }
    }
    let all = drawn.len();
    drawn.sort_unstable();
    drawn.dedup();
    assert_eq!(drawn.len(), all, "{drawn:?}");
}
