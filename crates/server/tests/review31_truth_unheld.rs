//! Rules of the methods for spaces that no other test holds: each of these
//! passes, and fails if the one line it is about is taken out.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{NOTE, Own};
use serde_json::json;
use solarpds_drisl::Cid;
use solarpds_syntax::SpaceRef;
use space_support::oauth::{Client, now};
use space_support::{Person, World, mover, start};

/// An app that was let write in a space, and not read, reads nothing there of
/// what its own user wrote: no record, no page of them, no commit, no log, no
/// blob and no archive.
#[test]
fn an_app_that_may_only_write_in_a_space_reads_nothing_there() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let kay = Person::new("kay", "far.test");
    kay.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let space = kay.space("main");
    let (all, writes) = (Client::public(1), Client::public(2));
    let all = Own::of(&server, &ann, &all, &space);
    let scope = format!(
        "atproto space:com.example.room?authority=*&collection={NOTE}\
         &action=create&action=update&action=delete"
    );
    let writes = Own::with(&server, &ann, &writes, &space, &scope);
    writes.put("one", "a secret");
    let cid = Cid::of_raw(b"nothing").to_string();
    let record: &[_] = &[("collection", NOTE), ("rkey", "one")];
    for (method, more) in [
        ("getRecord", record),
        ("listRecords", &[]),
        ("listRepoOps", &[]),
        ("getLatestCommit", &[]),
        ("listBlobs", &[]),
        ("getBlob", &[("cid", &cid)]),
        ("getRepo", &[]),
    ] {
        let refused = writes.get(method, more);
        assert_eq!(
            refused.error(),
            (403, "ScopeMissingError".into()),
            "{method}: {}",
            refused.text()
        );
        let given = all.get(method, more);
        assert_ne!(given.status, 403, "{method}: {}", given.text());
    }
}

/// What a record calls the type of a blob is given out as the type of the file
/// if it can stand in a header, and not otherwise. A record that is brought in
/// an archive can call it anything, and with a line's end in it would add
/// headers of its author's to the answer of this server.
#[test]
fn the_type_a_record_gives_a_blob_adds_no_header_to_an_answer() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let kay = Person::new("kay", "far.test");
    kay.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let space = kay.space("main");
    let app = Client::public(1);
    let own = Own::of(&server, &ann, &app, &space);
    let file = b"a file";
    let cid = Cid::of_raw(file).to_string();
    let record = json!({"$type": NOTE, "file": {
        "$type": "blob",
        "ref": {"$link": cid},
        "mimeType": "text/html\r\nx-added: yes",
        "size": file.len(),
    }});
    let records = [(format!("{NOTE}/one"), mover::bytes(&record))].into();
    let archive = mover::archive(&ann.did, &space, mover::earlier(), &records);
    let account = server.account(&ann);
    let mut store = server.store();
    store
        .space_import_repo(
            &account,
            SpaceRef::new(&space).unwrap(),
            &mut &archive[..],
            now() * 1_000_000,
        )
        .unwrap();
    store.add_blob(&account, &mut &file[..]).unwrap();
    let reply = own.get("getBlob", &[("cid", &cid)]);
    assert_eq!((reply.status, &reply.body[..]), (200, &file[..]));
    assert_eq!(
        reply.header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(reply.header("x-added"), None);
}
