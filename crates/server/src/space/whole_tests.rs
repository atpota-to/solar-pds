//! Tests of how a whole repo is written out: that a disk with no more room
//! is a refusal like any other, and nothing worse.

use super::*;
use crate::oauth_support::TempDir;
use crate::space_support::{Person, add};
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;
use std::fs::{OpenOptions, read_dir};

#[test]
fn a_disk_with_no_room_left_is_a_refusal_and_leaves_nothing_behind() {
    let dir = TempDir::new("whole-full");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let ann = Person::new("ann", "home.test");
    add(&store, &ann);
    let account = store.account(&ann.did).unwrap().unwrap();
    let space = Person::new("kay", "far.test").space("main");
    let space = SpaceRef::new(&space).unwrap();
    let mut record = Vec::new();
    let text = "x".repeat(700_000);
    let value = format!(r#"{{"$type":"com.example.note","text":"{text}"}}"#);
    let value = solarpds_drisl::from_json(value.as_bytes()).unwrap();
    assert!(value.encode(&mut record));
    for n in 0..3u64 {
        let path = format!("com.example.note/n{n}");
        let write = SpaceWrite::Put {
            path: RepoPath::new(&path).unwrap(),
            record: &record,
        };
        let now = crate::oauth::unix_micros();
        store.space_write(&account, space, &[write], now).unwrap();
    }
    let names = || {
        let mut names: Vec<_> = read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let before = names();
    let whose = (&account, Did::new(&ann.did).unwrap());
    let own = store.another().unwrap();

    // A file on a disk that is always full.
    let mut full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let refused = write_out(&own, whose, space, &mut full).unwrap_err();
    assert_eq!(refused.status, 500);
    assert!(!refused.message.contains("com.example"), "{refused:?}");

    // One that has room for the first records and not for the rest.
    let mut room = Room(1_000_000);
    let refused = write_out(&own, whose, space, &mut room).unwrap_err();
    assert_eq!(refused.status, 500);

    // The same connection is good for the next one, and so is the store.
    let mut file = own.scratch_file().unwrap();
    let (length, covered) = write_out(&own, whose, space, &mut file).unwrap();
    assert_eq!(file.metadata().unwrap().len(), length);
    assert!(length > 2_100_000, "{length}");
    let head = store.space_head(&account, space).unwrap().unwrap();
    assert_eq!(covered, commit_of(space, whose.1, &head).header());
    assert_eq!(names(), before);
}

/// Something to write to that has room for so many bytes.
struct Room(usize);

impl Write for Room {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0 == 0 {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        let taken = bytes.len().min(self.0);
        self.0 -= taken;
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
