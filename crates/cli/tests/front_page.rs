//! `solarpds front-page`: the line under the server's name, given, shown and taken off
//! again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_store::{Store, USUAL_LINE};
use solarpds_testkit::run;

/// Runs `front-page s.db` with what is to follow: what it says, or what it refuses with.
fn front_page(dir: &TempDir, args: &[&str]) -> Result<String, String> {
    solarpds(dir, &[&["front-page", "s.db"], args].concat())
}

fn solarpds(dir: &TempDir, args: &[&str]) -> Result<String, String> {
    let ran = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .current_dir(&dir.0)
        .args(args)
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if ran.status.success() {
        assert_eq!(text(ran.stderr), "");
        Ok(text(ran.stdout))
    } else {
        assert_eq!(text(ran.stdout), "");
        Err(text(ran.stderr))
    }
}

/// What it says of a line that stands.
fn stands(line: &str) -> Result<String, String> {
    Ok(format!("the front page says: {line}\n"))
}

#[test]
fn a_line_is_given_shown_and_taken_off() {
    let dir = TempDir::new("cli-front-page");
    drop(Store::open(&dir.file("s.db")).unwrap());
    assert_eq!(front_page(&dir, &[]), stands(USUAL_LINE));
    let line = "Ada's server, by the \"window\". It runs on the sun-lit side.";
    assert_eq!(front_page(&dir, &[line]), stands(line));
    assert_eq!(front_page(&dir, &[]), stands(line));
    // While writes are closed as well.
    solarpds(&dir, &["wind-down", "s.db"]).unwrap();
    assert_eq!(
        front_page(&dir, &[" In the hall. "]),
        stands("In the hall.")
    );
    assert_eq!(front_page(&dir, &["--default"]), stands(USUAL_LINE));
    assert_eq!(front_page(&dir, &["--default"]), stands(USUAL_LINE));
}

#[test]
fn what_is_no_line_is_refused_with_what_one_is() {
    let dir = TempDir::new("cli-front-page-none");
    drop(Store::open(&dir.file("s.db")).unwrap());
    front_page(&dir, &["In the hall."]).unwrap();
    for none in ["", " ", "two\nlines", &"x".repeat(301)] {
        let refused = front_page(&dir, &[none]).unwrap_err();
        assert!(refused.contains("has 1 to 300 characters"), "{refused}");
        assert!(refused.contains("--default"), "{refused}");
    }
    // A flag that is typed wrongly, and a line without quotation marks round it.
    let how = "usage:\n  solarpds front-page <store> ['<line>' | --default]\n";
    for (args, what) in [
        (&["--defualt"][..], "there is no --defualt here\n"),
        (&["In", "the", "garden."], ""),
        (&["-"], ""),
        (&[" --default"], ""),
    ] {
        let refused = front_page(&dir, args).unwrap_err();
        assert_eq!(refused, format!("solarpds: {what}{how}"));
    }
    assert_eq!(front_page(&dir, &[]), stands("In the hall."));
    assert!(solarpds(&dir, &["front-page", "none.db", "x"]).is_err());
    assert!(!dir.file("none.db").exists());
}
