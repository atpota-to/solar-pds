//! Review of 5e56bf4. An app that may do no more than keep one kind of space
//! for someone can have every other app's upload of a file refused.
//!
//! An archive that `com.atproto.space.importRepo` takes in may name files
//! that are not here yet, with the size its records give them, since they
//! come after it. From then on the bytes of such a file are taken in only if
//! they are of that size, whoever brings them and for whatever: a public
//! post, or another space. So a record that gives a file the size 1 keeps that
//! file out of the whole account, until somebody finds the record and deletes
//! it. Signing out of the app does not end it, and the refusal does not say
//! where the record is. The app needs to know the file, not to have it: its
//! hash is enough. In the same way it says what type the file is taken in as,
//! and then a post that gives the right one is refused.
//!
//! The reference holds an upload to nothing that a record says. It holds the
//! record to the file, when that is written.
//!
//! To mend it is to go by the size and type that a space's record gives only
//! where no public record names the file and the upload is for that space, or
//! to take such a file in as what it is and leave the record that is wrong
//! about it to be the one that is not served.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use solarpds_drisl::Cid;
use space_support::mover::{archive, bring, bytes, earlier};
use space_support::oauth::{Client, Reply};
use space_support::{Person, Server, Session, World, by_members, start};

/// What goes in the rooms here.
const NOTE: &str = "com.example.note";
/// The file, which the person has never given to the app.
const PICTURE: &str = "a picture that is going round";

/// A reference to [`PICTURE`] as a record has it.
fn picture(mime: &str, size: usize) -> Value {
    let link = Cid::of_raw(PICTURE.as_bytes()).to_string();
    json!({"$type": "blob", "ref": {"$link": link}, "mimeType": mime, "size": size})
}

/// Signs in to another app.
fn app<'s>(server: &'s Server, ann: &Person, app: &'s Client, scope: &str) -> Session<'s> {
    server.sign_in(ann, app, &format!("atproto {scope}"))
}

/// Has an app that keeps rooms, and has leave for nothing else, bring an
/// archive with a record that names the picture so. The person signs out of it
/// after. Then another app, which has nothing to do with spaces, sends the
/// picture and posts it. The answers to those two.
fn posted(said: &Value) -> [Reply; 2] {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let server = start(&world, "home.test", &[&ann]);
    let [rooms, posts] = [1, 2].map(|n| Client {
        id: format!("https://app{n}.example.com/client.json"),
        ..Client::public(n)
    });
    let keeps = "space:com.example.room?collection=*&manage=create&manage=update";
    let keeper = app(&server, &ann, &rooms, keeps);
    let made = keeper.post(
        "com.atproto.space.createSpace",
        &json!({"spaceType": "com.example.room", "skey": "main",
                "policy": by_members(false, false)}),
    );
    assert_eq!(made.status, 200, "{}", made.text());
    let record = bytes(&json!({"$type": NOTE, "text": "hello", "picture": said}));
    let records = [(format!("{NOTE}/one"), record)].into();
    let brought = archive(&ann.did, &ann.space("main"), earlier(), &records);
    let brought = bring(&keeper, "com.atproto.space.importRepo", &brought);
    assert_eq!(brought.status, 200, "{}", brought.text());
    let account = server.account(&ann);
    assert_eq!(
        server.store().end_oauth_sessions(&account).unwrap().len(),
        1
    );

    let poster = app(&server, &ann, &posts, "blob:image/* repo:com.example.post");
    let upload = "/xrpc/com.atproto.repo.uploadBlob";
    let sent = poster.call("POST", upload, "Content-Type: image/png\r\n", PICTURE);
    let post = poster.post(
        "com.atproto.repo.createRecord",
        &json!({"repo": ann.did, "collection": "com.example.post", "record": {
            "$type": "com.example.post", "picture": picture("image/png", PICTURE.len())}}),
    );
    [sent, post]
}

#[test]
fn an_app_with_one_kind_of_space_does_not_say_which_files_others_can_upload() {
    // As it should be, where the record is right about the file.
    let answers = posted(&picture("image/png", PICTURE.len()));
    assert_eq!(answers.map(|answer| answer.status), [200, 200]);
    let [sent, _] = posted(&picture("image/png", 1));
    assert_eq!(sent.status, 200, "{}", sent.text());
}

#[test]
fn nor_what_type_they_are() {
    let [sent, post] = posted(&picture("text/html", PICTURE.len()));
    assert_eq!(sent.status, 200, "{}", sent.text());
    assert_eq!(post.status, 200, "{}\n{}", sent.text(), post.text());
}
