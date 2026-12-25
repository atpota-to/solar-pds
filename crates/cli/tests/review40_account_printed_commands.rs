//! Review of the commands that `create-account --handle` prints for going on with a DID and
//! for giving it up, at 08e9473: they have to do that as they stand, in any folder and for
//! any name that a store can have. No test held that the store's name is quoted in them:
//! taking the quotes out of either was seen by none.
//!
//! What is printed is taken apart as a shell does it, without giving it to one.
//!
//! This holds, and is kept for that.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod creating;

use common::TempDir;
use creating::{Directory, Post};
use solarpds_store::Store;
use std::process::{Command, Output};

/// Takes a line apart into words as a shell does. What a shell would do something with
/// may only be there quoted.
fn words(line: &str) -> Vec<String> {
    let (mut words, mut word) = (Vec::new(), None::<String>);
    let mut rest = line.chars();
    while let Some(c) = rest.next() {
        match c {
            ' ' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match rest.next().expect("a quote that does not end") {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '\\' => word.get_or_insert_default().push(rest.next().unwrap()),
            c => {
                let plain = c.is_ascii_alphanumeric() || "-_./:,+%@=".contains(c);
                assert!(plain, "{c:?} is there for the shell in {line}");
                word.get_or_insert_default().push(c);
            }
        }
    }
    words.extend(word);
    words
}

fn run(dir: &TempDir, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_solarpds"));
    command.current_dir(dir.file(".")).args(args);
    command.output().unwrap()
}

/// The command in what was said that has this in it, as words without the program's name.
fn printed(output: &Output, with: &str) -> Vec<String> {
    let said = String::from_utf8([output.stdout.as_slice(), &output.stderr].concat()).unwrap();
    let line = said
        .lines()
        .find(|line| line.starts_with("  solarpds ") && line.contains(with))
        .unwrap_or_else(|| panic!("no command with {with} in {said}"));
    let words = words(line.trim_start());
    assert_eq!(words[0], "solarpds");
    words[1..].to_vec()
}

fn does_what_it_says(n: usize, name: &str) {
    let recovery = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::K256, &[7; 32])
        .unwrap()
        .public()
        .to_did_key();
    let dir = TempDir::new(&format!("r40-printed-{n}"));
    let directory = Directory::new();
    let create = |host: &str| {
        let url = directory.url.as_str();
        let words = ["create-account", name, "--handle", "me.example.com"];
        let rest = [
            "--hostname",
            host,
            "--plc",
            url,
            "--recovery-key",
            &recovery,
        ];
        run(&dir, &[&words[..], &rest].concat())
    };
    directory.next_posts(&[Post::Lose]);
    assert!(!create("pds.example.com").status.success());
    let store = Store::open(&dir.file(name)).unwrap();
    let did = store.begun_accounts().unwrap().remove(0).did;

    // Asked for otherwise, it prints both.
    let other = create("other.example.com");
    assert!(!other.status.success());
    let go_on = printed(&other, "--handle");
    let give_up = printed(&other, "--forget");
    assert_eq!(give_up, ["create-account", name, "--forget", &did]);
    let go_on: Vec<&str> = go_on.iter().map(String::as_str).collect();
    let done = run(&dir, &go_on);
    assert!(done.status.success(), "{name}: {go_on:?}: {done:?}");
    assert_eq!(store.account_dids().unwrap(), [did]);
}

#[test]
fn what_is_printed_does_it_whatever_the_store_is_called() {
    // At once, as most of it is waiting for the directory.
    std::thread::scope(|scope| {
        let names = [
            "my store.db",
            "it's.db",
            "$HOME `id` \"x\".db",
            "a;b&c|d.db",
            "*?[x]{1,2}~!#.db",
            "back\\slash.db",
            "\u{fc}ber.db",
        ];
        for (n, name) in names.into_iter().enumerate() {
            scope.spawn(move || does_what_it_says(n, name));
        }
    });
}
