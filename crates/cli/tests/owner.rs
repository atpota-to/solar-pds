//! `solarpds owner`: whose box it is, named, shown and taken off again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use solarpds_testkit::run;

const ADA: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const BO: &str = "did:web:bo.example.com";
const NOBODY: &str = "nobody is the owner of this box, so Power and The box are shown to nobody\n";

/// Runs `owner s.db` with what is to follow: what it says, or what it refuses with.
fn owner(dir: &TempDir, args: &[&str]) -> Result<String, String> {
    solarpds(dir, &[&["owner", "s.db"], args].concat())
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

/// A store with two accounts, one of them without a handle.
fn new(name: &str) -> TempDir {
    let dir = TempDir::new(&format!("cli-owner-{name}"));
    let store = Store::open(&dir.file("s.db")).unwrap();
    for did in [ADA, BO] {
        let key = SigningKey::from_bytes(Curve::K256, &[0x5a; 32]).unwrap();
        store
            .create_account(did, &key, 1_800_000_000_000_000)
            .unwrap();
    }
    let handle = Some("ada.example.com");
    store
        .set_identity(ADA, handle, b"\xa0", 1_800_000_000_000_001)
        .unwrap();
    dir
}

#[test]
fn the_owner_is_named_shown_and_taken_off() {
    let dir = new("named");
    assert_eq!(owner(&dir, &[]).as_deref(), Ok(NOBODY));
    // By the handle, however it is typed, or by the DID.
    let said = owner(&dir, &["Ada.example.com"]).unwrap();
    let ada = format!("ada.example.com ({ADA}) is the owner of this box\n");
    assert!(said.starts_with(&ada), "{said}");
    assert!(
        said.contains("is shown Power and The box as well"),
        "{said}"
    );
    assert_eq!(owner(&dir, &[]), Ok(ada.clone()));
    let said = owner(&dir, &[BO]).unwrap();
    let bo = format!("{BO} is the owner of this box\n");
    assert!(said.starts_with(&bo), "{said}");
    assert_eq!(owner(&dir, &[]), Ok(bo));
    assert!(owner(&dir, &[ADA]).unwrap().starts_with(&ada));

    assert_eq!(owner(&dir, &["--nobody"]).as_deref(), Ok(NOBODY));
    assert_eq!(owner(&dir, &["--nobody"]).as_deref(), Ok(NOBODY));
    assert_eq!(owner(&dir, &[]).as_deref(), Ok(NOBODY));
}

#[test]
fn the_first_account_in_an_empty_store_is_the_owner_and_no_later_one_is() {
    let dir = TempDir::new("owner-first");
    let make = |did: &str| solarpds(&dir, &["create-account", "s.db", did]).unwrap();
    let says = "it is the first here, so it is the owner of this box";
    let said = make(ADA);
    assert!(said.contains(says), "{said}");
    let ada = format!("{ADA} is the owner of this box\n");
    assert_eq!(owner(&dir, &[]), Ok(ada.clone()));
    assert!(!make(BO).contains(says));
    assert_eq!(owner(&dir, &[]), Ok(ada));
    // Nobody is named again behind the back of whoever took it away.
    owner(&dir, &["--nobody"]).unwrap();
    assert!(!make("did:web:cy.example.com").contains(says));
    assert_eq!(owner(&dir, &[]).as_deref(), Ok(NOBODY));
}

#[test]
fn a_name_that_is_not_here_changes_nothing() {
    let dir = new("not-here");
    owner(&dir, &[BO]).unwrap();
    for name in ["cy.example.com", "did:web:cy.example.com", ""] {
        let refused = format!("solarpds: no account {name} in that store\n");
        assert_eq!(owner(&dir, &[name]), Err(refused));
    }
    let how = "usage:\n  solarpds owner <store> [<handle or DID> | --nobody]\n";
    for (args, what) in [
        (&["--noone"][..], "there is no --noone here\n"),
        (
            &[ADA, "--nobody"],
            "something is missing, or does not go together with --nobody\n",
        ),
        (&[ADA, BO], ""),
    ] {
        let refused = owner(&dir, args).unwrap_err();
        assert_eq!(refused, format!("solarpds: {what}{how}"));
    }
    assert!(owner(&dir, &[]).unwrap().starts_with(BO));
    assert!(solarpds(&dir, &["owner", "none.db"]).is_err());
    assert!(!dir.file("none.db").exists());
}

/// Whose box it is and where they post are two things. And it can be said while writes
/// are closed.
#[test]
fn an_account_that_is_switched_off_can_have_the_box() {
    let dir = new("off");
    solarpds(&dir, &["deactivate", "s.db", BO]).unwrap();
    solarpds(&dir, &["wind-down", "s.db"]).unwrap();
    owner(&dir, &[BO]).unwrap();
    assert!(owner(&dir, &[]).unwrap().starts_with(BO));
    // And one that is the owner stays it.
    solarpds(&dir, &["wake", "s.db", "--trust-clock"]).unwrap();
    owner(&dir, &[ADA]).unwrap();
    solarpds(&dir, &["deactivate", "s.db", ADA]).unwrap();
    assert!(owner(&dir, &[]).unwrap().starts_with("ada.example.com"));
}
