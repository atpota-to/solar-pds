//! How much is set aside for an export while its account is written to: 128 KiB for each of
//! them, and it leaves in pieces no larger than any other.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod goes_on_support;

use common::TempDir;
use goes_on_support::{DID, Held, START, finish, gone, key, make_posts};
use rusqlite::Connection;
use solarpds_store::{Error, Export, Store};
use std::path::PathBuf;

/// How long the text of a large post is. With twelve of them, their CIDs and the few nodes
/// that change with them there is still room for an export, and with thirteen there is not.
const LARGE: usize = 10_000;

struct World {
    path: PathBuf,
    store: Store,
    _dir: TempDir,
}

/// An account with `count` posts whose texts are of `size` bytes.
fn world(name: &str, count: usize, size: usize) -> World {
    let dir = TempDir::new(name);
    let path = dir.file("a.db");
    let store = Store::open(&path).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    make_posts(&store, 0..count, 40, START + 1, &|n| {
        format!("{n:05}{}", "x".repeat(size - 5))
    });
    World {
        path,
        store,
        _dir: dir,
    }
}

impl World {
    /// An export of which only the beginning has been sent, that, and what it has to hold.
    fn begun(&self) -> (Export, Vec<u8>, Held) {
        let account = self.store.account(DID).unwrap().unwrap();
        let due = Held::due(&Connection::open(&self.path).unwrap(), DID, None);
        let mut export = self.store.export_start(&account, None);
        let mut out = Vec::new();
        assert!(self.store.export_next(&mut export, &mut out, 1).unwrap());
        (export, out, due)
    }

    fn delete(&self, posts: std::ops::Range<usize>) {
        for n in posts {
            let rkey = format!("{n:05}");
            self.store.write(DID, &[gone(&rkey)], START + 2).unwrap();
        }
    }

    /// Takes this much more of an export, which must not be the end of it.
    fn sends(&self, export: &mut Export, out: &mut Vec<u8>, much: usize) {
        let had = out.len();
        while out.len() - had < much {
            assert!(self.store.export_next(export, out, 4096).unwrap());
        }
    }
}

/// What waits is counted, and not what has been sent: with room for twelve large posts, two
/// dozen can go if the first were sent in between.
#[test]
fn there_is_room_for_so_much_and_then_for_more() {
    let world = world("room", 40, LARGE);
    let (mut export, mut out, due) = world.begun();
    world.delete(20..32);
    world.sends(&mut export, &mut out, 12 * LARGE + 5000);
    world.delete(5..17);
    finish(&world.store, &mut export, &mut out, 4096).unwrap();
    Held::of(&out).assert_is(&due, "two times twelve");

    let (mut export, mut out, _) = world.begun();
    world.delete(17..20);
    world.delete(32..40);
    world.delete(0..2);
    let ended = finish(&world.store, &mut export, &mut out, 4096);
    assert!(matches!(ended, Err(Error::Changed)), "{ended:?}");
}

/// A reader who has stopped uses up only what is its own.
#[test]
fn each_export_has_its_own() {
    let world = world("room-each", 40, LARGE);
    let (mut stopped, mut its, _) = world.begun();
    let (mut export, mut out, due) = world.begun();
    for some in [20..32, 5..17] {
        world.delete(some);
        world.sends(&mut export, &mut out, 12 * LARGE + 5000);
    }
    finish(&world.store, &mut export, &mut out, 4096).unwrap();
    Held::of(&out).assert_is(&due, "beside one that has stopped");
    let ended = finish(&world.store, &mut stopped, &mut its, 4096);
    assert!(matches!(ended, Err(Error::Changed)), "{ended:?}");
}

/// The room is for blocks as they go into the file, each with its CID and its length. So an
/// export goes on if one byte less than that has to wait for it, and not if it is one more.
#[test]
fn the_room_is_counted_to_the_byte() {
    const ROOM: u32 = 128 * 1024;
    // Twelve large posts go, and one whose text is of `size` bytes. How much waits then, and
    // whether the export goes on.
    let with_one_of = |size: u32| {
        let world = world(&format!("room-{size}"), 40, LARGE);
        make_posts(&world.store, 40..41, 1, START + 1, &|_| {
            "x".repeat(size as usize)
        });
        let (mut export, mut out, due) = world.begun();
        let conn = Connection::open(&world.path).unwrap();
        let begun_at = world.store.account(DID).unwrap().unwrap().rev.as_u64();
        // No block here is so short that its length takes one byte, or so long that it takes
        // more than two.
        let there = || -> u32 {
            let sql = "SELECT sum(2 + length(cid) + length(bytes)) FROM
                (SELECT cid, bytes, rev FROM node UNION ALL SELECT cid, bytes, rev FROM record)
                WHERE rev <= ?1";
            conn.query_row(sql, [i64::try_from(begun_at).unwrap()], |row| row.get(0))
                .unwrap()
        };
        let at_first = there();
        world.delete(0..12);
        world.delete(40..41);
        let waits = at_first - there();
        let ended = finish(&world.store, &mut export, &mut out, 4096);
        match &ended {
            Ok(()) => Held::of(&out).assert_is(&due, "with room for it"),
            Err(e) => assert!(matches!(e, Error::Changed), "{e}"),
        }
        (waits, ended.is_ok())
    };
    let (waits, goes_on) = with_one_of(1000);
    assert!(goes_on, "{waits}");
    let fills = 1000 + ROOM - waits;
    assert_eq!(with_one_of(fills - 1), (ROOM - 1, true));
    assert_eq!(with_one_of(fills + 1), (ROOM + 1, false));
}

/// A record that is larger than all the room ends an export that has still to send it, and
/// one that it was sent in already goes on.
#[test]
fn a_record_larger_than_the_room() {
    let world = world("room-large", 3, 200_000);
    let (mut export, mut out, _) = world.begun();
    world.delete(1..2);
    let ended = world.store.export_next(&mut export, &mut out, 4096);
    assert!(matches!(ended, Err(Error::Changed)), "{ended:?}");

    let (mut export, mut out, due) = world.begun();
    world.sends(&mut export, &mut out, 200_000);
    world.delete(0..1);
    finish(&world.store, &mut export, &mut out, 4096).unwrap();
    Held::of(&out).assert_is(&due, "past the first record");
}

/// What was set aside is sent in pieces that are never larger than asked for, so the buffer
/// of a connection does not grow for it. The rest comes in whole blocks as ever.
#[test]
fn the_pieces_are_no_larger_for_it() {
    const TARGET: usize = 2000;
    let world = world("room-pieces", 400, 300);
    let (mut export, mut out, due) = world.begun();
    world.delete(100..300);
    let mut pieces = Vec::new();
    loop {
        let had = out.len();
        let more = world
            .store
            .export_next(&mut export, &mut out, TARGET)
            .unwrap();
        pieces.push(out.len() - had);
        if !more {
            break;
        }
    }
    Held::of(&out).assert_is(&due, "in pieces");
    // 200 posts of 300 bytes and more, and the nodes that they were in.
    let aside = pieces.iter().take_while(|piece| **piece == TARGET).count();
    assert!(aside * TARGET > 200 * 300, "{pieces:?}");
    // One block more is what a piece has ever gone past its target by.
    assert!(
        pieces.iter().all(|piece| *piece < TARGET + 1000),
        "{pieces:?}"
    );
}
