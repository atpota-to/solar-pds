//! A bound on what an archive on its way out takes of the memory, which no
//! other test holds: this passes, and fails if the one line it is about is
//! taken out.

use super::*;

/// All of a space's members and writers come to megabytes. What is made of
/// them is in memory while it is small, and from then on in a file.
#[test]
fn an_archive_on_its_way_out_is_in_memory_only_while_it_is_small() {
    let dir = TempDir::new("truth-held");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let mut held = Held {
        store: &store,
        bytes: Vec::new(),
        file: None,
        len: 0,
    };
    let piece = [7u8; 1000];
    for _ in 0..1000 {
        held.write_all(&piece).unwrap();
        assert!(held.bytes.len() <= IN_MEMORY);
    }
    let Ok(Body::File(file, 1_000_000)) = held.body() else {
        panic!("it is not in a file, or not whole");
    };
    let mut all = Vec::new();
    let mut file = &*file;
    file.rewind().unwrap();
    file.read_to_end(&mut all).unwrap();
    assert_eq!(all, [7u8; 1_000_000]);
}
