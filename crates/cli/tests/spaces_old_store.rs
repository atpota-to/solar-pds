//! A store that an older version of the program made: this one opens it, and
//! `solarpds spaces on` gives the accounts in it what they lack, while the
//! older server may be running on it still.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
#[path = "../../store/tests/old_versions/mod.rs"]
mod old_versions;
#[path = "../../store/tests/space_support/mod.rs"]
mod space_support;
mod spaces_command;

use common::TempDir;
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_repo::plc;
use solarpds_store::Store;
use space_support::{FAR, show, space, uri};
use spaces_command::{
    directory, fine, is_on, kem_of, now_micros, old, program, serve_with, solarpds, text, the,
};
use std::io::{Read, Write};
use std::process::Command;

fn version(dir: &TempDir) -> i64 {
    Connection::open(dir.file("s.db"))
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

/// Whatever version made it: the accounts are as they were, `spaces on` is all
/// that they need, and nothing else is.
#[test]
fn an_account_of_an_old_store_has_its_spaces_switched_on() {
    // From the first version that keeps a signing key and a document.
    for from in 7..=11 {
        let dir = TempDir::new(&format!("spaces-old-{from}"));
        let directory = directory();
        let alice = old(&dir, &directory, 3, true, None);
        let bob = old(&dir, &directory, 4, true, None);
        old_versions::back_to(&Connection::open(dir.file("s.db")).unwrap(), from);
        assert_eq!(version(&dir), from);

        let said = fine(&dir, &["spaces", "list", "s.db"]);
        assert_eq!(said.matches("spaces not on").count(), 2, "{said}");
        assert_eq!(said.lines().count(), 2, "{said}");
        let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
        let said = fine(&dir, &on);
        assert!(said.contains("are on"), "{said}");
        assert!(is_on(&dir, &alice.did) && !is_on(&dir, &bob.did));
        let store = spaces_command::store(&dir);
        let account = the(&store, &alice.did);
        assert_eq!(account.handle.as_deref(), Some("a3.example.com"));
        assert!(!store.has_spaces().unwrap());
        let far = uri(FAR, "forum");
        show(&store, &account, &far, "com.example.note/a", &[b"one"]);
        assert!(fine(&dir, &["spaces", "check", "s.db"]).contains("everything is whole"));
    }
}

/// Sends one request and gives the answer's status and its body.
fn send(address: &str, head: &str, token: &str, body: &[u8]) -> (u16, String) {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    write!(
        stream,
        "{head} HTTP/1.1\r\nHost: pds.example.com\r\nConnection: close\r\n{token}\
         Content-Length: {}\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
    (status, answer.split_once("\r\n\r\n").unwrap().1.to_owned())
}

/// The older program itself, on a store it made, with this one beside it. Run
/// by hand, since it needs a build of the last version whose stores have no
/// place for spaces, which is number 11: `SOLARPDS_OLDER` says where that is.
#[test]
#[ignore = "needs an older solarpds, which SOLARPDS_OLDER names"]
fn an_older_server_goes_on_beside_this_program() {
    let older = std::env::var("SOLARPDS_OLDER").unwrap();
    let dir = TempDir::new("spaces-older");
    let directory = directory();
    let run = |args: &[&str]| {
        let done = Command::new(&older)
            .current_dir(&dir.0)
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {}", text(&done));
        String::from_utf8(done.stdout).unwrap()
    };
    for name in ["alice", "bob"] {
        let handle = format!("{name}.example.com");
        let host = ["--hostname", "pds.example.com", "--plc", &directory.url];
        let mut args = vec!["create-account", "s.db", "--handle", &handle];
        args.extend(host);
        run(&args);
    }
    assert_eq!(version(&dir), 11);
    let listed = run(&["accounts", "s.db"]);
    let did = |name: &str| {
        let line = listed.lines().find(|line| line.contains(name)).unwrap();
        line.split(' ').next().unwrap().to_owned()
    };
    let (alice, bob) = (did("alice"), did("bob"));
    let password = run(&["app-password", "s.db", &alice, "create", "phone"]);
    let password = password
        .split_whitespace()
        .find(|word| word.len() == 19 && word.matches('-').count() == 3)
        .unwrap()
        .to_owned();

    // The older server runs, and somebody follows it.
    let server = serve_with(Command::new(&older), &dir, &[]);
    let mut firehose = server.firehose();
    let (status, session) = send(
        &server.address,
        "POST /xrpc/com.atproto.server.createSession",
        "Content-Type: application/json\r\n",
        format!(r#"{{"identifier":"{alice}","password":"{password}"}}"#).as_bytes(),
    );
    assert_eq!(status, 200, "{session}");
    let session: serde_json::Value = serde_json::from_str(&session).unwrap();
    let token = format!(
        "Authorization: Bearer {}\r\n",
        session["accessJwt"].as_str().unwrap()
    );
    let upload = |bytes: &[u8]| {
        let head = format!("{token}Content-Type: image/png\r\n");
        let to = "POST /xrpc/com.atproto.repo.uploadBlob";
        let (status, said) = send(&server.address, to, &head, bytes);
        assert_eq!(status, 200, "{said}");
    };
    upload(b"before");

    // This program upgrades the file under it, and it sees what is done.
    fine(
        &dir,
        &["spaces", "on", "s.db", &alice, "--plc", &directory.url],
    );
    assert_eq!(version(&dir), 12);
    let kem = kem_of(&dir, &alice).unwrap();
    let state = directory.state(&alice);
    let named = state.verification_methods.iter();
    assert!(
        named
            .clone()
            .any(|(name, key)| name == "atproto_kem" && *key == kem)
    );
    assert_eq!(
        plc::check_log(&alice, &directory.log(&alice)).unwrap(),
        Some(state)
    );
    let told = String::from_utf8_lossy(&firehose.next()).into_owned();
    assert!(
        told.contains("#identity") && told.contains(&alice),
        "{told}"
    );
    let described = server.get(&format!("/xrpc/com.atproto.repo.describeRepo?repo={alice}"));
    assert!(
        described.contains(kem.strip_prefix("did:key:").unwrap()),
        "{described}"
    );

    // A blob that only a record in a space names is not let go by the older
    // server, which knows nothing of those, when its hour is over; another is.
    let store = spaces_command::store(&dir);
    let account = the(&store, &alice);
    let far = uri(FAR, "forum");
    store
        .upload_blob(
            &account,
            &mut &b"for nothing"[..],
            "image/png",
            now_micros(),
        )
        .unwrap();
    show(
        &store,
        &account,
        &far,
        "com.example.note/a",
        &[b"in a space"],
    );
    let conn = Connection::open(dir.file("s.db")).unwrap();
    conn.execute("UPDATE blob SET added = 1 WHERE added IS NOT NULL", [])
        .unwrap();
    upload(b"another");
    let within = dir.file(&format!("s.db.blobs/{alice}"));
    let here = |bytes: &[u8]| within.join(Cid::of_raw(bytes).to_string()).exists();
    assert!(here(b"in a space") && here(b"another"));
    // It looks for them an hour after it began, or at once if it was built with
    // `CLEAR_EVERY` at nothing: only then has this been tried as well.
    eprintln!(
        "the older server has let go of what nobody needs: {}",
        !here(b"for nothing") && !here(b"before")
    );
    let head = store.space_head(&account, space(&far)).unwrap().unwrap();
    let blob = store
        .space_blob(&head, &Cid::of_raw(b"in a space"))
        .unwrap();
    assert!(blob.is_some());

    // The older server takes writes still, as before.
    let post = format!(
        r#"{{"repo":"{alice}","collection":"app.bsky.feed.post","record":{{
            "$type":"app.bsky.feed.post","text":"hello","createdAt":"2026-12-23T00:00:00Z"}}}}"#
    );
    let (status, said) = send(
        &server.address,
        "POST /xrpc/com.atproto.repo.createRecord",
        &format!("{token}Content-Type: application/json\r\n"),
        post.as_bytes(),
    );
    assert_eq!(status, 200, "{said}");

    // Its command line, which opens the file anew, says why it cannot.
    let refused = Command::new(&older)
        .current_dir(&dir.0)
        .args(["accounts", "s.db"])
        .output()
        .unwrap();
    assert!(!refused.status.success(), "{}", text(&refused));
    eprintln!("the older command line says: {}", text(&refused));
    // So does the server once it is started again; and this one goes on.
    drop(server);
    let again = Command::new(&older)
        .current_dir(&dir.0)
        .args(["serve", "s.db", "--hostname", "pds.example.com"])
        .args(["--listen", "127.0.0.1:0"])
        .output()
        .unwrap();
    assert!(!again.status.success(), "{}", text(&again));
    fine(&dir, &["spaces", "check", "s.db"]);
    let server = serve_with(program(), &dir, &[]);
    let (out, err) = server.stop();
    assert!(out.contains(&bob) && err.is_empty(), "{out}{err}");
    let done = solarpds(&dir, &["spaces", "list", "s.db"]);
    assert!(text(&done).contains(&far), "{}", text(&done));
    drop(Store::open_existing(&dir.file("s.db")).unwrap());
}
