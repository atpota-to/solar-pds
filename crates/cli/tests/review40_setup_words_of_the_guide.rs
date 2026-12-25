//! Review 40, the guide: that the documents, the service file and the program's own
//! words name commands and options that there are, and that the links from one
//! document to another lead somewhere.
//!
//! All of it holds as this is written. Five fixes that changed commands, options and
//! headings were written beside a guide that quotes them, and this is what would have
//! noticed it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_testkit::run;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every document, and the service file, by where it is.
fn documents() -> Vec<(PathBuf, String)> {
    let mut found = vec![
        root().join("README.md"),
        root().join("deploy/solarpds.service"),
    ];
    for entry in std::fs::read_dir(root().join("docs")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "md") {
            found.push(path);
        }
    }
    found
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect()
}

/// Each command with the options it takes, as the program says them itself.
fn commands() -> BTreeMap<String, BTreeSet<String>> {
    let said = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .output()
        .unwrap();
    let said = String::from_utf8(said.stderr).unwrap();
    let mut commands: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut now = String::new();
    for line in said.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("solarpds ") {
            now = rest.split(' ').next().unwrap().to_owned();
            commands.entry(now.clone()).or_default();
        }
        commands
            .entry(now.clone())
            .or_default()
            .extend(options(line));
    }
    commands
}

/// The options in a piece of text: `--` and a word.
fn options(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.len() > 2 && word.starts_with("--"))
        .map(str::to_owned)
        .collect()
}

/// What of a text is typed, or quoted as such: its code, in blocks and in lines, with
/// what goes on over the end of a line in one piece.
fn typed(path: &Path, text: &str) -> Vec<String> {
    if path.extension().is_some_and(|kind| kind == "service") {
        return text
            .lines()
            .filter(|line| line.starts_with("Exec") || line.starts_with("#   "))
            .map(str::to_owned)
            .collect();
    }
    let mut found = Vec::new();
    for (i, part) in text.split("```").enumerate() {
        if i % 2 == 1 {
            found.extend(part.replace("\\\n", " ").lines().map(str::to_owned));
        } else {
            let code = part.split('`').enumerate().filter(|(i, _)| i % 2 == 1);
            found.extend(code.map(|(_, code)| code.replace('\n', " ")));
        }
    }
    found
}

#[test]
fn the_documents_name_commands_and_options_that_there_are() {
    let commands = commands();
    assert!(commands.len() > 20, "{commands:?}");
    let mut looked = 0;
    for (path, text) in documents() {
        for line in typed(&path, &text) {
            // `sudo -u solarpds solarpds …`, `/usr/local/bin/solarpds …`, `$(solarpds …`
            let words: Vec<&str> = line.split_whitespace().collect();
            for (i, word) in words.iter().enumerate() {
                let program = word.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
                if program.rsplit('/').next() != Some("solarpds") {
                    continue;
                }
                let Some(command) = words.get(i + 1) else {
                    continue;
                };
                if !commands.contains_key(*command) {
                    // `sudo -u solarpds solarpds`, or a program that was given the name, as
                    // `systemctl` is.
                    let named = i > 0 && !words[i - 1].contains("sudo") && words[0] != "sudo";
                    let word = command.starts_with(|c: char| c.is_ascii_lowercase())
                        && command.chars().all(|c| c.is_ascii_lowercase() || c == '-');
                    let others = ["systemctl", "useradd", "journalctl", "install", "chown"];
                    assert!(
                        *command == "solarpds"
                            || named
                            || !word
                            || others.iter().any(|other| words.contains(other)),
                        "{}: there is no command {command}: {line}",
                        path.display()
                    );
                    continue;
                }
                looked += 1;
                let end = words[i + 1..].iter().position(|word| *word == "|");
                let own = &words[i + 1..end.map_or(words.len(), |end| i + 1 + end)];
                for option in options(&own.join(" ")) {
                    assert!(
                        commands[*command].contains(&option),
                        "{}: {command} takes no {option}: {line}",
                        path.display()
                    );
                }
            }
        }
    }
    assert!(looked > 80, "only {looked} were found");
}

/// The name a heading is linked by, as GitHub makes it.
fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

fn anchors(text: &str) -> BTreeSet<String> {
    let mut block = false;
    text.lines()
        .filter(|line| {
            if line.trim_start().starts_with("```") {
                block = !block;
            }
            !block && line.starts_with('#')
        })
        .map(|line| anchor(line.trim_start_matches('#')))
        .collect()
}

#[test]
fn the_links_between_the_documents_lead_somewhere() {
    let documents = documents();
    let mut looked = 0;
    for (path, text) in &documents {
        for link in text.split("](").skip(1) {
            let link = link.split(')').next().unwrap();
            if link.contains("://") || link.contains(char::is_whitespace) {
                continue;
            }
            let (file, part) = link.split_once('#').unwrap_or((link, ""));
            let target = if file.is_empty() {
                path.clone()
            } else {
                path.parent().unwrap().join(file)
            };
            assert!(target.exists(), "{}: {link}", path.display());
            looked += 1;
            if !part.is_empty() && target.extension().is_some_and(|kind| kind == "md") {
                let text = std::fs::read_to_string(&target).unwrap();
                assert!(anchors(&text).contains(part), "{}: {link}", path.display());
            }
        }
    }
    assert!(looked > 200, "only {looked} were found");
}
