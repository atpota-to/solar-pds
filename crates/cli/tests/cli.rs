//! The `solarpds` command, run as a program.
//!
//! Mostly about what it must not do: an independent review found that an
//! export could empty a file that was already there, and that a mistyped
//! path quietly made a new store.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::{Repo, TempDir};
use solarpds_repo::{CarReader, Commit};
use solarpds_syntax::Tid;
use solarpds_testkit::plc::{Directory, json};
use std::path::Path;
use std::process::{Command, Output};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// The command to run the program with. When the tests are built for another
/// processor, `SOLARPDS_TEST_RUNNER` names the emulator to run it under.
fn program() -> Command {
    match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    }
}

fn solarpds(dir: &TempDir, args: &[&str]) -> Output {
    program().current_dir(&dir.0).args(args).output().unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn files(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A directory holding a repo export and a store with it imported.
fn with_store(name: &str) -> (TempDir, Repo) {
    let dir = TempDir::new(name);
    let repo = Repo::build(DID, 200, 1);
    std::fs::write(dir.file("repo.car"), repo.car()).unwrap();
    let key = repo.key.public().to_multikey();
    let done = solarpds(
        &dir,
        &["import", "s.db", "repo.car", "--did", DID, "--key", &key],
    );
    assert!(done.status.success(), "{}", text(&done));
    assert!(text(&done).contains("201 records"), "{}", text(&done));
    (dir, repo)
}

#[test]
fn import_export_and_read() {
    let (dir, repo) = with_store("basic");
    let listed = solarpds(&dir, &["accounts", "s.db"]);
    assert!(text(&listed).contains(DID));

    let done = solarpds(&dir, &["export", "s.db", DID, "out.car"]);
    assert!(done.status.success(), "{}", text(&done));
    let out = std::fs::read(dir.file("out.car")).unwrap();
    let reader = CarReader::new(&out).unwrap();
    assert_eq!(reader.roots(), &[repo.commit_cid]);
    assert_eq!(reader.count(), repo.blocks().len());
    // Nothing is left over from writing it.
    assert!(
        !files(&dir).iter().any(|n| n.contains(".partial")),
        "{:?}",
        files(&dir)
    );

    let shown = solarpds(
        &dir,
        &["record", "s.db", DID, "app.bsky.actor.profile", "self"],
    );
    assert!(shown.status.success());
    assert!(text(&shown).starts_with(&format!(
        "{{\"uri\":\"at://{DID}/app.bsky.actor.profile/self\",\"cid\":\""
    )));
    assert!(text(&shown).contains("\"$type\":\"app.bsky.feed.post\""));
}

#[test]
fn the_cache_size_can_be_set_and_must_be_a_number() {
    let (dir, _repo) = with_store("cache");
    let run = |value: &str| {
        program()
            .current_dir(&dir.0)
            .env("SOLARPDS_CACHE_KIB", value)
            .args(["export", "s.db", DID, "small.car"])
            .output()
            .unwrap()
    };
    let done = run("16");
    assert!(done.status.success(), "{}", text(&done));
    let usual = solarpds(&dir, &["export", "s.db", DID, "usual.car"]);
    assert!(usual.status.success(), "{}", text(&usual));
    assert_eq!(
        std::fs::read(dir.file("small.car")).unwrap(),
        std::fs::read(dir.file("usual.car")).unwrap()
    );
    for bad in ["", "lots", "-1", "1.5", "99999999999"] {
        let refused = run(bad);
        assert!(!refused.status.success(), "{bad:?} was accepted");
        assert!(
            text(&refused).contains("SOLARPDS_CACHE_KIB"),
            "{}",
            text(&refused)
        );
    }
}

/// Stops the server when the test is over, however it ends.
struct Running(std::process::Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn serve_answers_over_http() {
    use std::io::{BufRead, BufReader, Read, Write};
    let (dir, repo) = with_store("serve");
    let child = program()
        .current_dir(&dir.0)
        .args([
            "serve",
            "s.db",
            "--hostname",
            "pds.test",
            "--listen",
            "127.0.0.1:0",
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    // Its first line says where it is listening.
    let mut line = String::new();
    BufReader::new(running.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line
        .trim()
        .strip_prefix("listening on ")
        .unwrap_or_else(|| panic!("{line:?}"));
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.getLatestCommit?did={DID} HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
    assert!(
        reply.ends_with(&format!(
            "{{\"cid\":\"{}\",\"rev\":\"{}\"}}",
            repo.commit_cid, repo.commit.rev
        )),
        "{reply}"
    );
}

#[test]
fn serve_needs_a_store_and_a_host_name() {
    let (dir, _repo) = with_store("serve-refused");
    for args in [
        &["serve", "s.db"][..],
        &["serve", "--hostname", "pds.test"],
        &["serve", "missing.db", "--hostname", "pds.test"],
        &["serve", "s.db", "--hostname", "pds.test:443"],
        &[
            "serve",
            "s.db",
            "--hostname",
            "pds.test",
            "--listen",
            "nowhere",
        ],
        &["serve", "s.db", "--hostname"],
    ] {
        let done = solarpds(&dir, args);
        assert!(!done.status.success(), "{args:?}");
        assert!(text(&done).starts_with("solarpds: "), "{}", text(&done));
    }
    // A mistyped path made no store.
    assert!(!dir.file("missing.db").exists());
}

#[test]
fn a_failed_export_does_not_touch_what_was_there() {
    let (dir, _) = with_store("export");
    std::fs::write(dir.file("precious.car"), b"something already here").unwrap();

    // An account the store does not have.
    let done = solarpds(&dir, &["export", "s.db", "did:plc:nobody", "precious.car"]);
    assert!(!done.status.success());
    assert_eq!(
        std::fs::read(dir.file("precious.car")).unwrap(),
        b"something already here"
    );

    // The arguments the wrong way round: the store named as the output.
    let before = std::fs::read(dir.file("s.db")).unwrap();
    let done = solarpds(&dir, &["export", "new.car", DID, "s.db"]);
    assert!(!done.status.success());
    assert!(text(&done).contains("no store"), "{}", text(&done));
    assert_eq!(
        std::fs::read(dir.file("s.db")).unwrap(),
        before,
        "the store was overwritten"
    );
    assert!(
        !Path::new(&dir.file("new.car")).exists(),
        "a store was created by an export"
    );

    // A good export over an existing file replaces it whole.
    let done = solarpds(&dir, &["export", "s.db", DID, "precious.car"]);
    assert!(done.status.success(), "{}", text(&done));
    assert!(CarReader::new(&std::fs::read(dir.file("precious.car")).unwrap()).is_ok());
}

/// What goes wrong only once a file is open says which file it is as well.
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_fails_half_way_is_named() {
    let dir = TempDir::new("half-way");
    std::fs::write(dir.file("repo.car"), Repo::build(DID, 1000, 1).car()).unwrap();
    let done = solarpds(&dir, &["import", "s.db", "repo.car"]);
    assert!(done.status.success(), "{}", text(&done));
    std::fs::create_dir(dir.file("folder")).unwrap();
    let done = solarpds(&dir, &["import", "s.db", "folder"]);
    assert_eq!(
        text(&done),
        "solarpds: folder: file: Is a directory (os error 21)\n"
    );

    // A file may not pass 64 KiB here, and the repo does: it stands in for a full disk.
    let done = Command::new("sh")
        .current_dir(&dir.0)
        .args(["-c", "trap '' XFSZ; ulimit -f 128; exec \"$@\"", "sh"])
        .args(solarpds_testkit::run::words(env!("CARGO_BIN_EXE_solarpds")))
        .args(["export", "s.db", DID, "out.car"])
        .output()
        .unwrap();
    assert_eq!(
        text(&done),
        "solarpds: out.car: file: File too large (os error 27)\n"
    );
    assert_eq!(done.status.code(), Some(1));
    assert_eq!(files(&dir), ["folder", "repo.car", "s.db"]);
}

#[test]
fn only_import_creates_a_store() {
    let dir = TempDir::new("create");
    for args in [
        &["accounts", "typo.db"][..],
        &["export", "typo.db", DID, "out.car"],
        &["record", "typo.db", DID, "a.b.c", "self"],
    ] {
        let done = solarpds(&dir, args);
        assert!(!done.status.success(), "{args:?}");
        assert!(text(&done).contains("no store"), "{}", text(&done));
        assert_eq!(
            files(&dir),
            Vec::<String>::new(),
            "{args:?} left something behind"
        );
    }
    // An import whose input does not exist creates nothing either.
    let done = solarpds(&dir, &["import", "s.db", "missing.car"]);
    assert!(!done.status.success());
    assert_eq!(files(&dir), Vec::<String>::new());
    // No arguments, and a command that does not exist.
    assert!(!solarpds(&dir, &[]).status.success());
    assert!(text(&solarpds(&dir, &["frobnicate"])).contains("no command"));
}

#[test]
fn a_repo_from_the_future_needs_to_be_asked_for() {
    let dir = TempDir::new("future");
    let good = Repo::build(DID, 20, 2);
    // The same tree under a commit dated a year from now.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros() as u64;
    let later = Tid::from_parts(now + 365 * 24 * 3600 * 1_000_000, 0).unwrap();
    let commit = Commit::sign(DID, later, good.commit.data, None, &good.key);
    let mut bytes = Vec::new();
    commit.encode(&mut bytes);
    let cid = solarpds_drisl::Cid::of_drisl(&bytes);
    let mut blocks = good.blocks();
    blocks.push((cid, bytes));
    std::fs::write(dir.file("future.car"), common::car_of(&cid, &blocks)).unwrap();

    let done = solarpds(&dir, &["import", "s.db", "future.car"]);
    assert!(!done.status.success());
    assert!(text(&done).contains("--any-revision"), "{}", text(&done));
    let done = solarpds(&dir, &["import", "s.db", "future.car", "--any-revision"]);
    assert!(done.status.success(), "{}", text(&done));
}

#[cfg(unix)]
#[test]
fn arguments_that_are_not_text_are_refused_politely() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let dir = TempDir::new("bytes");
    let done = program()
        .current_dir(&dir.0)
        .arg("accounts")
        .arg(OsStr::from_bytes(b"bad-\xff-name.db"))
        .output()
        .unwrap();
    assert_eq!(done.status.code(), Some(1), "{}", text(&done));
    assert!(text(&done).contains("UTF-8"), "{}", text(&done));
}

fn write_doc(dir: &TempDir, name: &str, did: &str, handle: &str, key: &str) {
    let doc = format!(
        r##"{{"id":"{did}","alsoKnownAs":["at://{handle}"],
            "verificationMethod":[{{"id":"{did}#atproto","type":"Multikey","controller":"{did}",
              "publicKeyMultibase":"{key}"}}],
            "service":[{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer",
              "serviceEndpoint":"https://pds.test"}}]}}"##
    );
    std::fs::write(dir.file(name), doc).unwrap();
}

#[test]
fn an_account_is_given_its_document_and_handle() {
    let (dir, repo) = with_store("identity");
    let key = repo.key.public().to_multikey();
    write_doc(&dir, "doc.json", DID, "Alice.Test", &key);
    let done = solarpds(&dir, &["identity", "s.db", "doc.json"]);
    assert!(done.status.success(), "{}", text(&done));
    assert!(text(&done).contains("is alice.test"), "{}", text(&done));
    let listed = solarpds(&dir, &["accounts", "s.db"]);
    assert!(
        text(&listed).contains(&format!("{DID}  alice.test  ")),
        "{}",
        text(&listed)
    );

    // A document whose key did not sign the repo is someone else's, unless
    // the owner says the key has changed since.
    let other = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::P256, &[7; 32])
        .unwrap()
        .public()
        .to_multikey();
    write_doc(&dir, "other.json", DID, "mallory.test", &other);
    let refused = solarpds(&dir, &["identity", "s.db", "other.json"]);
    assert!(!refused.status.success());
    assert!(
        text(&refused).contains("does not verify"),
        "{}",
        text(&refused)
    );
    let forced = solarpds(&dir, &["identity", "s.db", "other.json", "--any-key"]);
    assert!(forced.status.success(), "{}", text(&forced));

    // A handle given by hand, and the warning that goes with one the
    // document does not give.
    let by_hand = solarpds(
        &dir,
        &["identity", "s.db", "doc.json", "--handle", "bob.test"],
    );
    assert!(by_hand.status.success(), "{}", text(&by_hand));
    assert!(text(&by_hand).contains("not correct"), "{}", text(&by_hand));

    for (args, about) in [
        (&["identity", "s.db", "missing.json"][..], "missing.json"),
        (
            &["identity", "s.db", "doc.json", "--handle", "not a handle"][..],
            "not a valid handle",
        ),
    ] {
        let failed = solarpds(&dir, args);
        assert!(!failed.status.success());
        assert!(text(&failed).contains(about), "{}", text(&failed));
    }
    std::fs::write(dir.file("bad.json"), b"{\"id\": 1.5}").unwrap();
    assert!(
        !solarpds(&dir, &["identity", "s.db", "bad.json"])
            .status
            .success()
    );
    write_doc(
        &dir,
        "nobody.json",
        "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb",
        "x.test",
        &key,
    );
    let nobody = solarpds(&dir, &["identity", "s.db", "nobody.json"]);
    assert!(text(&nobody).contains("no account"), "{}", text(&nobody));
}

#[test]
fn blob_files_are_taken_in() {
    let dir = TempDir::new("blob-files");
    let blobs = vec![
        (b"one".to_vec(), "image/png"),
        (vec![2u8; 70_000], "image/jpeg"),
    ];
    let repo = Repo::build_with_blobs(DID, 10, 2, &blobs);
    std::fs::write(dir.file("repo.car"), repo.car()).unwrap();
    assert!(
        solarpds(&dir, &["import", "s.db", "repo.car"])
            .status
            .success()
    );
    std::fs::write(dir.file("one"), &blobs[0].0).unwrap();
    std::fs::write(dir.file("two"), &blobs[1].0).unwrap();
    std::fs::write(dir.file("stranger"), b"nobody refers to this").unwrap();
    let done = solarpds(&dir, &["blobs", "s.db", DID, "one", "two"]);
    assert!(done.status.success(), "{}", text(&done));
    assert_eq!(
        text(&done).matches(": added ").count(),
        2,
        "{}",
        text(&done)
    );
    let again = solarpds(&dir, &["blobs", "s.db", DID, "one", "stranger"]);
    assert!(!again.status.success());
    assert!(
        text(&again).contains("was already here"),
        "{}",
        text(&again)
    );
    assert!(
        text(&again).contains("no record in the repo refers to"),
        "{}",
        text(&again)
    );
    assert!(
        text(&again).contains("1 of 2 files were not taken"),
        "{}",
        text(&again)
    );
    let stored = dir.file(&format!(
        "s.db.blobs/{DID}/{}",
        solarpds_drisl::Cid::of_raw(&blobs[1].0)
    ));
    assert_eq!(std::fs::read(stored).unwrap(), blobs[1].0);
}

#[test]
fn an_account_is_made_and_written_to() {
    let dir = TempDir::new("cli-writes");
    let did = "did:plc:cccccccccccccccccccccccc";
    let made = solarpds(&dir, &["create-account", "s.db", did]);
    assert!(made.status.success(), "{}", text(&made));
    assert!(
        text(&made).contains("signing key did:key:z"),
        "{}",
        text(&made)
    );
    let again = solarpds(&dir, &["create-account", "s.db", did]);
    assert!(!again.status.success());

    std::fs::write(
        dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"hello","createdAt":"2026-12-01T00:00:00.000Z"}"#,
    )
    .unwrap();
    let created = solarpds(
        &dir,
        &[
            "write",
            "s.db",
            did,
            "create",
            "app.bsky.feed.post",
            "3kfirst222222",
            "post.json",
        ],
    );
    assert!(created.status.success(), "{}", text(&created));
    // Events are numbered by the clock, and only ever upwards.
    let event = |said: &str| -> i64 {
        let number = said.trim().rsplit_once("event ").unwrap().1;
        number.parse().unwrap()
    };
    let first = event(&text(&created));
    assert!(first > 1_700_000_000_000_000, "{}", text(&created));
    // With no record key, one is made from the clock.
    let keyless = solarpds(
        &dir,
        &[
            "write",
            "s.db",
            did,
            "create",
            "app.bsky.feed.post",
            "post.json",
        ],
    );
    assert!(keyless.status.success(), "{}", text(&keyless));
    let shown = solarpds(
        &dir,
        &["record", "s.db", did, "app.bsky.feed.post", "3kfirst222222"],
    );
    assert!(
        text(&shown).contains("\"text\":\"hello\""),
        "{}",
        text(&shown)
    );
    let updated = solarpds(
        &dir,
        &[
            "write",
            "s.db",
            did,
            "update",
            "app.bsky.feed.post",
            "3kfirst222222",
            "post.json",
        ],
    );
    assert!(updated.status.success(), "{}", text(&updated));
    // The same record again changes nothing, and nothing is committed: a
    // relay refuses an update whose record is the one it replaces.
    assert!(
        text(&updated).contains("nothing was committed"),
        "{}",
        text(&updated)
    );
    std::fs::write(
        dir.file("edited.json"),
        r#"{"$type":"app.bsky.feed.post","text":"hello again","createdAt":"2026-12-01T00:00:00.000Z"}"#,
    )
    .unwrap();
    let edited = solarpds(
        &dir,
        &[
            "write",
            "s.db",
            did,
            "update",
            "app.bsky.feed.post",
            "3kfirst222222",
            "edited.json",
        ],
    );
    assert!(event(&text(&edited)) > event(&text(&keyless)));
    assert!(event(&text(&keyless)) > first);
    let deleted = solarpds(
        &dir,
        &[
            "write",
            "s.db",
            did,
            "delete",
            "app.bsky.feed.post",
            "3kfirst222222",
        ],
    );
    assert!(deleted.status.success(), "{}", text(&deleted));
    let gone = solarpds(
        &dir,
        &["record", "s.db", did, "app.bsky.feed.post", "3kfirst222222"],
    );
    assert!(!gone.status.success());

    for (json, about) in [
        (
            r#"{"$type":"app.bsky.feed.like","text":"x"}"#,
            "not its collection",
        ),
        (r#"{"text":"x"}"#, "no $type"),
        (r#"{"$type":"app.bsky.feed.post","n":1.5}"#, "whole number"),
        (r#"[1]"#, "must be an object"),
    ] {
        std::fs::write(dir.file("bad.json"), json).unwrap();
        let refused = solarpds(
            &dir,
            &[
                "write",
                "s.db",
                did,
                "create",
                "app.bsky.feed.post",
                "bad.json",
            ],
        );
        assert!(!refused.status.success(), "{json}");
        assert!(text(&refused).contains(about), "{json}: {}", text(&refused));
    }
}

#[test]
fn an_imported_account_is_given_its_key() {
    let (dir, repo) = with_store("cli-signing-key");
    std::fs::write(
        dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"moved"}"#,
    )
    .unwrap();
    let write = [
        "write",
        "s.db",
        DID,
        "create",
        "app.bsky.feed.post",
        "post.json",
    ];
    let refused = solarpds(&dir, &write);
    assert!(
        text(&refused).contains("does not hold the account's signing key"),
        "{}",
        text(&refused)
    );
    std::fs::write(dir.file("key"), "p256:".to_owned() + &"07".repeat(32)).unwrap();
    let given = solarpds(&dir, &["signing-key", "s.db", DID, "key"]);
    assert!(given.status.success(), "{}", text(&given));
    let written = solarpds(&dir, &write);
    assert!(written.status.success(), "{}", text(&written));
    for bad in [
        "zz",
        &"07".repeat(31),
        &("q256:".to_owned() + &"07".repeat(32)),
    ] {
        std::fs::write(dir.file("bad-key"), bad).unwrap();
        assert!(
            !solarpds(&dir, &["signing-key", "s.db", DID, "bad-key"])
                .status
                .success(),
            "{bad}"
        );
    }
    let _ = repo;
}

/// A new post with a new image: the image first, kept for the record that
/// is about to refer to it, then the post.
#[test]
fn a_post_with_a_new_image() {
    let dir = TempDir::new("cli-new-image");
    let did = "did:plc:iiiiiiiiiiiiiiiiiiiiiiii";
    assert!(
        solarpds(&dir, &["create-account", "s.db", did])
            .status
            .success()
    );
    let image = b"\x89PNG\r\n\x1a\nnot really a picture".to_vec();
    std::fs::write(dir.file("picture.png"), &image).unwrap();
    let cid = solarpds_drisl::Cid::of_raw(&image);
    let kept = solarpds(&dir, &["blobs", "s.db", did, "picture.png"]);
    assert!(kept.status.success(), "{}", text(&kept));
    assert!(
        text(&kept).contains(&format!(
            "added {cid} (image/png, {} bytes), kept for an hour",
            image.len()
        )),
        "{}",
        text(&kept)
    );
    // A name that says nothing of its type needs --mime.
    std::fs::write(dir.file("picture"), b"another").unwrap();
    let untyped = solarpds(&dir, &["blobs", "s.db", did, "picture"]);
    assert!(!untyped.status.success());
    assert!(
        text(&untyped).contains("no MIME type"),
        "{}",
        text(&untyped)
    );
    let typed = solarpds(
        &dir,
        &["blobs", "s.db", did, "picture", "--mime", "image/webp"],
    );
    assert!(
        text(&typed).contains("(image/webp, 7 bytes)"),
        "{}",
        text(&typed)
    );

    let post = format!(
        r#"{{"$type":"app.bsky.feed.post","text":"look","createdAt":"2026-12-01T00:00:00.000Z",
            "embed":{{"$type":"app.bsky.embed.images","images":[{{"alt":"",
              "image":{{"$type":"blob","ref":{{"$link":"{cid}"}},"mimeType":"image/png","size":{}}}}}]}}}}"#,
        image.len()
    );
    std::fs::write(dir.file("post.json"), post).unwrap();
    let posted = solarpds(
        &dir,
        &[
            "write",
            "s.db",
            did,
            "create",
            "app.bsky.feed.post",
            "3kimage222222",
            "post.json",
        ],
    );
    assert!(posted.status.success(), "{}", text(&posted));
    let again = solarpds(&dir, &["blobs", "s.db", did, "picture.png"]);
    assert!(
        text(&again).contains("was already here"),
        "{}",
        text(&again)
    );
}

/// A blob being taken in by one process survives another command opening
/// the store part way through, which clears away scratch files left by
/// uploads that were cut short. The upload reads from a pipe, so it is held
/// open for as long as the test likes.
#[cfg(unix)]
#[test]
fn another_command_does_not_break_an_upload_in_progress() {
    let dir = TempDir::new("cli-upload-in-progress");
    let did = "did:plc:uuuuuuuuuuuuuuuuuuuuuuuu";
    assert!(
        solarpds(&dir, &["create-account", "s.db", did])
            .status
            .success()
    );
    let made = Command::new("mkfifo")
        .arg(dir.file("picture.png"))
        .status()
        .unwrap();
    assert!(made.success());
    let upload = program()
        .current_dir(&dir.0)
        .args(["blobs", "s.db", did, "picture.png"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let image = vec![0x42u8; 300_000];
    // Opening the pipe waits for the upload to open it, and writing more
    // than a pipe holds waits for the upload to read: once this returns, the
    // upload is part way through.
    use std::io::Write as _;
    let mut pipe = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.file("picture.png"))
        .unwrap();
    pipe.write_all(&image[..150_000]).unwrap();
    let scratch = || {
        std::fs::read_dir(dir.file(&format!("s.db.blobs/{did}")))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with(".incoming-"))
    };
    assert!(scratch());
    let listed = solarpds(&dir, &["accounts", "s.db"]);
    assert!(listed.status.success(), "{}", text(&listed));
    assert!(scratch(), "opening the store removed an upload in progress");
    pipe.write_all(&image[150_000..]).unwrap();
    drop(pipe);
    let done = upload.wait_with_output().unwrap();
    assert!(done.status.success(), "{}", text(&done));
    let cid = solarpds_drisl::Cid::of_raw(&image);
    assert!(
        text(&done).contains(&format!("added {cid}")),
        "{}",
        text(&done)
    );
}

/// Asking a relay to read this server: one POST of the server's host name
/// to the relay's `requestCrawl`. A stand-in relay on this machine, over
/// plain HTTP, takes the request.
#[test]
fn a_relay_is_asked_to_read_this_server() {
    use std::io::{Read as _, Write as _};
    let dir = TempDir::new("cli-request-crawl");
    let relay = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = relay.local_addr().unwrap();
    let taken = std::thread::spawn(move || {
        let (mut stream, _) = relay.accept().unwrap();
        let mut got = Vec::new();
        let mut piece = [0u8; 1024];
        while !got.windows(14).any(|w| w == b"\"pds.example\"}") {
            let n = stream.read(&mut piece).unwrap();
            assert!(n > 0, "{}", String::from_utf8_lossy(&got));
            got.extend_from_slice(&piece[..n]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
            .unwrap();
        String::from_utf8(got).unwrap()
    });
    let url = format!("http://{address}");
    let asked = solarpds(&dir, &["request-crawl", &url, "--hostname", "pds.example"]);
    assert!(asked.status.success(), "{}", text(&asked));
    let request = taken.join().unwrap();
    assert!(
        request.starts_with("POST /xrpc/com.atproto.sync.requestCrawl HTTP/1.1\r\n"),
        "{request}"
    );
    assert!(
        request.contains("content-type: application/json\r\n"),
        "{request}"
    );
    assert!(
        request.ends_with("\r\n\r\n{\"hostname\":\"pds.example\"}"),
        "{request}"
    );
    // Not a plain domain name: nothing is sent.
    let refused = solarpds(
        &dir,
        &["request-crawl", &url, "--hostname", "pds.example:2583"],
    );
    assert!(!refused.status.success());
}

/// A new `did:plc` account made wholly from the command line, as for a first
/// try with the Bluesky app: the DID's first operation, the account signed
/// with the same key, and the document the operation makes, taken as the
/// account's own. Nothing is sent anywhere.
#[test]
fn a_new_plc_account_from_the_command_line() {
    let dir = TempDir::new("cli-plc-account");
    std::fs::write(dir.file("key"), format!("{:064x}\n", 0x5eed_u32)).unwrap();
    let made = solarpds(
        &dir,
        &[
            "plc",
            "genesis",
            "key",
            "--handle",
            "solar.example.com",
            "--pds",
            "https://pds.example.com",
        ],
    );
    assert!(made.status.success(), "{}", text(&made));
    let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
    let did = made["did"].as_str().unwrap().to_owned();
    assert!(did.starts_with("did:plc:") && did.len() == 32, "{did}");
    let key = made["operation"]["verificationMethods"]["atproto"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        made["operation"]["rotationKeys"][0].as_str(),
        Some(key.as_str())
    );

    // The account, signed with the key the operation names.
    let created = solarpds(&dir, &["create-account", "s.db", &did, "--key", "key"]);
    assert!(created.status.success(), "{}", text(&created));
    assert!(text(&created).contains(&key), "{}", text(&created));

    // The document the operation makes, from its chain of one.
    std::fs::write(
        dir.file("log.json"),
        serde_json::to_vec(&serde_json::json!([made["operation"]])).unwrap(),
    )
    .unwrap();
    let checked = solarpds(&dir, &["plc", "check", &did, "log.json"]);
    assert!(checked.status.success(), "{}", text(&checked));
    let doc: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(doc["id"], serde_json::json!(did));
    assert_eq!(
        doc["service"][0]["serviceEndpoint"],
        serde_json::json!("https://pds.example.com")
    );
    std::fs::write(dir.file("doc.json"), &checked.stdout).unwrap();
    // Taken as the account's: its key is the one the store signs with.
    let identity = solarpds(&dir, &["identity", "s.db", "doc.json"]);
    assert!(identity.status.success(), "{}", text(&identity));
    assert!(
        text(&identity).contains("solar.example.com"),
        "{}",
        text(&identity)
    );
    // The same chain told of another DID is refused.
    let wrong = solarpds(&dir, &["plc", "check", DID, "log.json"]);
    assert!(!wrong.status.success());
    assert!(text(&wrong).contains(&did), "{}", text(&wrong));
}

/// An account made with a new did:plc: its first operation goes to the
/// directory, signed with the store's rotation key, and the account is
/// made only once the directory gives the operation back.
#[test]
fn an_account_with_a_new_did_plc() {
    let dir = TempDir::new("cli-new-plc");
    let directory = Directory::start();
    let made = solarpds(
        &dir,
        &[
            "create-account",
            "s.db",
            "--handle",
            "Me.PDS.Example.com",
            "--hostname",
            "pds.example.com",
            "--plc",
            &directory.url,
        ],
    );
    assert!(made.status.success(), "{}", text(&made));
    let sent = directory.ledger().all().to_vec();
    assert_eq!(sent.len(), 1);
    let did = &sent[0].did;
    let op: serde_json::Value = serde_json::from_slice(&json(&sent[0].op)).unwrap();
    assert!(text(&made).contains(did.as_str()), "{}", text(&made));
    assert_eq!(
        op["alsoKnownAs"],
        serde_json::json!(["at://me.pds.example.com"])
    );
    assert_eq!(
        op["services"]["atproto_pds"]["endpoint"],
        serde_json::json!("https://pds.example.com")
    );
    // Signed with the store's own rotation key, which is the only one, and
    // which is not the repo's key.
    let rotation = op["rotationKeys"][0].as_str().unwrap();
    assert_eq!(op["rotationKeys"].as_array().unwrap().len(), 1);
    assert_ne!(
        op["verificationMethods"]["atproto"].as_str(),
        Some(rotation)
    );
    assert!(text(&made).contains(rotation), "{}", text(&made));
    // The key its repos in spaces are read with, a P-256 one of its own, is in
    // the same operation, and the store keeps the half of it that is secret.
    let kem = op["verificationMethods"]["atproto_kem"].as_str().unwrap();
    assert!(kem.starts_with("did:key:zDn"), "{kem}");
    assert_ne!(op["verificationMethods"]["atproto"].as_str(), Some(kem));
    assert_ne!(rotation, kem);
    {
        let store = solarpds_store::Store::open_existing(&dir.0.join("s.db")).unwrap();
        let account = store.account(did).unwrap().unwrap();
        assert!(store.spaces_on(&account).unwrap());
        assert!(!store.has_spaces().unwrap());
        let held = store.kem_key(&account).unwrap().unwrap();
        let held = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::P256, &held)
            .unwrap()
            .public();
        assert_eq!(held.to_did_key(), kem);
    }
    // The account, with its handle and document.
    let listed = solarpds(&dir, &["accounts", "s.db"]);
    assert!(
        text(&listed).contains(&format!("{did}  me.pds.example.com")),
        "{}",
        text(&listed)
    );
    // A second account from the same store is signed with the same rotation
    // key, and asks for a DNS record only when its handle is not the host.
    let second = solarpds(
        &dir,
        &[
            "create-account",
            "s.db",
            "--handle",
            "pds.example.com",
            "--hostname",
            "pds.example.com",
            "--plc",
            &directory.url,
        ],
    );
    assert!(second.status.success(), "{}", text(&second));
    assert!(!text(&second).contains("TXT"), "{}", text(&second));
    assert!(text(&made).contains("TXT"), "{}", text(&made));
    let theirs = directory.ledger().all()[1].did.clone();
    assert_eq!(directory.state(&theirs).rotation_keys, [rotation]);

    // No directory there: no account is made. One that refuses is tested beside
    // `src/creating.rs`, as a refusal is only believed after some seconds.
    let failed = solarpds(
        &dir,
        &[
            "create-account",
            "other.db",
            "--handle",
            "x.example.com",
            "--hostname",
            "pds.example.com",
            "--plc",
            "http://127.0.0.1:1",
        ],
    );
    assert!(!failed.status.success());
    assert!(
        text(&failed).contains("Nothing was published"),
        "{}",
        text(&failed)
    );
    let listed = solarpds(&dir, &["accounts", "other.db"]);
    assert!(!text(&listed).contains("did:plc"), "{}", text(&listed));
}

/// Whoever slips is shown what is wrong and how that one command is given, and whoever asks
/// for help has it where it can be read a page at a time.
#[test]
fn a_command_that_was_given_wrong_is_answered_with_its_own_lines() {
    let dir = TempDir::new("usage");
    let said = |args: &[&str]| {
        let output = solarpds(&dir, args);
        let out = String::from_utf8(output.stdout).unwrap();
        (
            output.status.success(),
            out,
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let (well, out, error) = said(&["move-in", "s.db", "--tokn", "x"]);
    assert!(!well && out.is_empty());
    let mut lines = error.lines();
    assert_eq!(lines.next(), Some("solarpds: there is no --tokn here"));
    assert!(error.contains("solarpds move-in <store>"), "{error}");
    assert!(!error.contains("solarpds move-out"), "{error}");
    let (_, _, error) = said(&["spaces", "list"]);
    assert!(error.contains("solarpds spaces list <store>"), "{error}");
    assert!(!error.contains("solarpds import"), "{error}");
    let (_, _, error) = said(&["frobnicate"]);
    assert!(error.contains("there is no command frobnicate"), "{error}");

    for (args, has, has_not) in [
        (&["help"][..], "solarpds import", "nothing"),
        (&["--help"], "solarpds let-in", "nothing"),
        (&["help", "let-in"], "solarpds let-in", "solarpds import"),
        (&["let-in", "--help"], "solarpds let-in", "solarpds import"),
    ] {
        let (well, out, error) = said(args);
        assert!(well && error.is_empty(), "{args:?}: {error}");
        assert!(out.contains(has) && !out.contains(has_not), "{out}");
    }
    assert!(files(&dir).is_empty());
}

/// Two commands take a handle, and so people give one to the others.
#[test]
fn a_handle_in_the_place_of_a_did_is_answered_with_where_the_did_is() {
    let (dir, _) = with_store("handle-for-did");
    for args in [
        &["password", "s.db", "ann.test"][..],
        &["export", "s.db", "ann.test", "a.car"],
        &["app-password", "s.db", "ann.test", "list"],
        &["birth-date", "s.db", "ann.test"],
        &["delete-account", "s.db", "ann.test"],
        &["plc", "change", "s.db", "ann.test", "--handle", "b.test"],
        &["renew", "s.db", "ann.test"],
        &["announce", "s.db", "ann.test"],
        &[
            "move-out",
            "s.db",
            "ann.test",
            "--to",
            "https://b.test",
            "--password",
            "x",
        ],
        &[
            "bring-posts",
            "s.db",
            "ann.test",
            "--from",
            "https://b.test",
            "--password",
            "x",
        ],
    ] {
        let said = solarpds(&dir, args);
        assert!(!said.status.success());
        assert!(
            text(&said).contains("`solarpds accounts <store>` shows"),
            "{args:?}: {}",
            text(&said)
        );
    }
}
