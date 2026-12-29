//! The line on the server's front page: the usual one, one of its own, and what is none.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_store::{Error, PowerState, Store, USUAL_LINE};

#[test]
fn a_line_is_kept_until_the_usual_one_is_wanted_back() {
    let dir = TempDir::new("front-line");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.front_line().unwrap(), USUAL_LINE);
    // The usual one is true of a server on any kind of power.
    for word in ["sun", "solar", "batter", "panel", "power"] {
        assert!(!USUAL_LINE.to_lowercase().contains(word), "{word}");
    }

    let sun = "Runs on the sun, in Ada's garden \u{2600}\u{fe0f} <b>&\"";
    store.set_front_line(Some(&format!("  {sun} "))).unwrap();
    assert_eq!(store.front_line().unwrap(), sun);
    drop(store);
    let store = Store::open_existing(&path).unwrap();
    assert_eq!(store.front_line().unwrap(), sun);
    // It is among the secrets, and is not let go of with those.
    store.new_secrets().unwrap();
    assert_eq!(store.front_line().unwrap(), sun);
    // It is no post, so it can be given while writes are closed.
    store.set_power(PowerState::Asleep, None, 1).unwrap();
    let longest = "\u{e9}".repeat(300);
    store.set_front_line(Some(&longest)).unwrap();
    assert_eq!(store.front_line().unwrap(), longest);

    for _ in 0..2 {
        store.set_front_line(None).unwrap();
        assert_eq!(store.front_line().unwrap(), USUAL_LINE);
    }
}

#[test]
fn a_line_that_is_none_changes_nothing() {
    let dir = TempDir::new("front-line-none");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.set_front_line(Some("In the hall.")).unwrap();
    let too_long = "x".repeat(301);
    for none in [
        "",
        "   ",
        &too_long,
        "two\nlines",
        "a\ttab",
        // Turns what comes after it around.
        "\u{202e}nus",
        // A white flag and a rainbow, joined.
        "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
        "\u{200b}",
    ] {
        let refused = store.set_front_line(Some(none));
        assert!(matches!(refused, Err(Error::BadLine)), "{none:?}");
    }
    assert_eq!(store.front_line().unwrap(), "In the hall.");
}

#[test]
fn the_row_is_found_by_its_name_and_one_that_is_not_text_is_as_none() {
    let dir = TempDir::new("front-line-odd");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    // By this name the stores that are out there have it.
    conn.execute_batch("INSERT INTO secret VALUES ('front-page', CAST('By hand.' AS BLOB));")
        .unwrap();
    assert_eq!(store.front_line().unwrap(), "By hand.");
    conn.execute_batch("UPDATE secret SET value = x'ff00' WHERE name = 'front-page';")
        .unwrap();
    assert_eq!(store.front_line().unwrap(), USUAL_LINE);
    // The usual one is no row, so that a later program can have another.
    store.set_front_line(None).unwrap();
    let rows = "SELECT count(*) FROM secret WHERE name = 'front-page'";
    let rows: i64 = conn.query_row(rows, [], |row| row.get(0)).unwrap();
    assert_eq!(rows, 0);
}
