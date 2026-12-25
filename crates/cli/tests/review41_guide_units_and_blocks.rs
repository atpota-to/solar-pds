//! Review 41, the guide: that the service file, the two units in `docs/power.md` and
//! the lines of `docs/trying-it.md` still fit one another, and that a shell takes what
//! the documents give it to run.
//!
//! All of it holds as this is written, and was run on a machine with systemd. The units
//! in `docs/power.md` stand in for a line of the service file, so an option that is
//! added to one and not to the other is lost on every box with a supervisor, and
//! nothing says so.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap()
}

/// The blocks of this kind in a document, without the indent of the list that one is in.
fn blocks(text: &str, kind: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(indent) = line.strip_suffix(&format!("```{kind}")) else {
            continue;
        };
        if !indent.trim().is_empty() {
            continue;
        }
        let end = format!("{indent}```");
        let mut block = String::new();
        for line in lines.by_ref().take_while(|line| *line != end) {
            block.push_str(line.strip_prefix(indent).unwrap_or(line));
            block.push('\n');
        }
        found.push(block);
    }
    found
}

/// What a unit gives for this, the last time that it is given.
fn of<'a>(unit: &'a str, name: &str) -> &'a str {
    unit.lines()
        .filter_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .next_back()
        .unwrap_or_else(|| panic!("no {name} in {unit}"))
}

/// What `script` makes of `input`.
fn shell(script: &str, input: &str) -> (bool, String) {
    let mut shell = Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    shell
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let ran = shell.wait_with_output().unwrap();
    let said = [ran.stdout, ran.stderr].concat();
    (ran.status.success(), String::from_utf8(said).unwrap())
}

#[test]
fn the_units_for_a_box_with_a_supervisor_are_those_of_the_service_file() {
    let service = read("deploy/solarpds.service");
    let units = blocks(&read("docs/power.md"), "text");
    let instead = units
        .iter()
        .find(|unit| unit.starts_with("[Service]"))
        .unwrap();
    let wake = units
        .iter()
        .find(|unit| unit.starts_with("[Unit]"))
        .unwrap();

    let starts = of(&service, "ExecStart");
    // The empty one takes the line of the service file away, or there would be two.
    assert_eq!(
        instead,
        &format!("[Service]\nExecStart=\nExecStart={starts} --waking\n")
    );
    let (command, _) = starts.split_once(" --hostname ").unwrap();
    assert_eq!(
        of(wake, "ExecStart"),
        command.replacen(" serve ", " wake ", 1)
    );
    assert_eq!(of(wake, "User"), of(&service, "User"));
}

#[test]
fn the_line_that_puts_the_name_in_changes_the_name_and_nothing_else() {
    let service = read("deploy/solarpds.service");
    let guide = read("docs/trying-it.md");
    let line = guide
        .lines()
        .find(|line| line.starts_with("sudo sed -i "))
        .unwrap();
    let script = line
        .strip_prefix("sudo sed -i ")
        .and_then(|rest| rest.strip_suffix(" /etc/systemd/system/solarpds.service"))
        .unwrap();
    let mine = script.replace("pds.example.com", "a.b.example.org");
    assert_ne!(mine, script);
    let (went_well, made) = shell(&format!("sed {mine}"), &service);
    assert!(went_well, "{made}");
    let before = "--hostname pds.example.com ";
    assert_eq!(service.matches(before).count(), 1);
    assert_eq!(made, service.replace(before, "--hostname a.b.example.org "));
}

#[test]
fn a_shell_takes_every_block_that_is_given_to_run() {
    let mut tried = 0;
    for entry in std::fs::read_dir(root().join("docs")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "md") {
            continue;
        }
        for block in blocks(&std::fs::read_to_string(&path).unwrap(), "sh") {
            // `<did>` and the like stand for what a person fills in.
            let filled = shell("sed 's/<[a-z][A-Za-z ]*>/filled/g'", &block).1;
            let (went_well, said) = shell("sh -n", &filled);
            assert!(went_well, "{}: {said}\n{block}", path.display());
            tried += 1;
        }
    }
    assert!(tried > 25, "only {tried} were found");
}
