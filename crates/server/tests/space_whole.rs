//! A whole repo in a space that is too large to be put together in memory:
//! that it comes as it was at one moment, however slowly it is read and
//! whatever its owner does meanwhile, that few of those are made at once, and
//! that nothing of them is left.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{Mirror, NOTE, Own, commit_header, note};
use serde_json::{Value, json};
use solarpds_server::Limits;
use solarpds_space::Commit;
use space_support::oauth::{Client, Reply, read_reply};
use space_support::syncer::{Mac, Syncer};
use space_support::{Person, Server, World, patience, start_with, until};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// Ann, who has some megabytes in a space of Kay's.
struct Scene {
    /// Ann's server.
    server: Server,
    /// Ann.
    ann: Person,
    /// The space.
    space: String,
    /// Someone with a credential for it.
    syncer: Syncer,
}

impl Scene {
    /// Sets it up, on a server with these limits. The repo has so many
    /// records, of 700 KB each.
    fn new(limits: Limits, records: usize) -> Scene {
        let world = World::new();
        let ann = Person::new("ann", "home.test");
        let kay = Person::new("kay", "far.test");
        kay.publish(&world);
        let server = start_with(&world, "home.test", &[&ann], limits, &[]);
        let space = kay.space("main");
        let long = "x".repeat(700_000);
        for n in 0..records {
            let record = note(&format!("{n} {long}"));
            server.write(&ann, &space, &format!("{NOTE}/n{n}"), &record);
        }
        let mut syncer = Syncer::new(3);
        syncer.forge(&kay, &space, json!({}));
        Scene {
            server,
            ann,
            space,
            syncer,
        }
    }

    /// Asks for the repo and reads nothing of the answer yet.
    fn ask(&self, http: &str) -> TcpStream {
        let all = [("space", self.space.as_str()), ("repo", &self.ann.did)];
        let mut stream = TcpStream::connect(self.server.address).unwrap();
        stream.set_read_timeout(Some(patience())).unwrap();
        write!(
            stream,
            "{http} /xrpc/{} HTTP/1.1\r\nHost: {}\r\n{}{}\r\n",
            home::target("getRepo", &all),
            self.server.host,
            self.syncer.headers(&self.ann.did),
            self.syncer.accept(Mac::Commit)
        )
        .unwrap();
        stream
    }

    /// Checks that an answer is the repo as it was at this commit.
    fn check(&self, reply: &Reply, commit: &Value) {
        assert_eq!(reply.status, 200, "{}", reply.text());
        let over = self.syncer.check(reply, &self.ann, Mac::Commit).unwrap();
        assert_eq!(over, commit_header(commit));
        let (mirror, meta) = Mirror::of_archive(&reply.body);
        assert_eq!(mirror.data(), commit["data"]);
        assert_eq!(Commit::from_star_meta(&meta).unwrap().header(), over);
    }

    /// What there is in the folder the store is in.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.server.path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

/// Reads an answer a little at a time, and does something between one time
/// and the next.
fn slowly(mut stream: TcpStream, mut between: impl FnMut(usize)) -> Reply {
    let mut got = Vec::new();
    let mut piece = vec![0; 65536];
    let mut whole = None;
    for n in 0.. {
        let more = stream.read(&mut piece).unwrap();
        assert!(more > 0, "it was cut short after {} bytes", got.len());
        got.extend_from_slice(&piece[..more]);
        let head = got.windows(4).position(|four| four == b"\r\n\r\n");
        if let (None, Some(end)) = (whole, head) {
            let head = String::from_utf8(got[..end].to_vec()).unwrap();
            let length = head.lines().find_map(|line| {
                line.to_lowercase()
                    .strip_prefix("content-length: ")?
                    .parse()
                    .ok()
            });
            whole = Some(end + 4 + length.unwrap_or(0));
        }
        if whole.is_some_and(|whole| got.len() >= whole) {
            break;
        }
        between(n);
    }
    // Read as any other answer is, from a connection of its own.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut end = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut start, _) = listener.accept().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || start.write_all(&got).unwrap());
        read_reply(&mut end, false)
    })
}

#[test]
fn a_large_repo_comes_as_it_was_to_one_who_reads_slowly_while_its_owner_writes() {
    let scene = Scene::new(Limits::default(), 5);
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let before = own.commit();
    let files = scene.files();
    let mut writes = 0;
    let mut longest = Duration::ZERO;
    let stream = scene.ask("GET");
    // Nothing is changed until the answer has begun: until then it could be
    // of either moment.
    let mut first = [0; 1];
    stream.peek(&mut first).unwrap();
    let reply = slowly(stream, |n| {
        if n % 8 == 0 {
            let began = Instant::now();
            match writes {
                0..5 => {
                    // What the archive has is changed and taken out.
                    let there = json!({"collection": NOTE, "rkey": format!("n{writes}")});
                    assert_eq!(own.post("deleteRecord", there).status, 200);
                }
                5 => assert_eq!(own.post("clearRecords", json!({})).status, 200),
                _ => drop(own.put("n0", &format!("{writes}"))),
            }
            longest = longest.max(began.elapsed());
            writes += 1;
        }
        std::thread::sleep(Duration::from_millis(5));
    });
    assert!(reply.body.len() > 3_400_000, "{}", reply.body.len());
    assert!(writes > 5, "it came too fast to be written to: {writes}");
    assert!(
        longest < Duration::from_secs(5),
        "a write waited {longest:?}"
    );
    scene.check(&reply, &before);
    assert_ne!(own.commit(), before);
    assert_eq!(scene.files(), files);
}

#[test]
fn a_head_of_a_large_one_is_how_it_would_begin_and_the_connection_goes_on() {
    let scene = Scene::new(Limits::default(), 5);
    let mut stream = scene.ask("HEAD");
    let head = read_reply(&mut stream, true);
    assert_eq!(head.body, b"");
    let whole = read_reply(&mut scene.ask("GET"), false);
    let length = whole.body.len().to_string();
    assert_eq!(head.header("content-length"), Some(&*length));
    let without_date = |reply: &Reply| {
        let mut headers = reply.headers.clone();
        headers.retain(|(name, _)| name != "date");
        headers
    };
    assert_eq!(without_date(&head), without_date(&whole));
    // Nothing of the archive was sent after the head.
    write!(
        stream,
        "GET /xrpc/_health HTTP/1.1\r\nHost: {}\r\n\r\n",
        scene.server.host
    )
    .unwrap();
    assert_eq!(read_reply(&mut stream, false).status, 200);
}

#[test]
fn few_large_ones_are_made_at_once_and_a_small_one_waits_for_none_of_them() {
    let limits = Limits {
        max_streams: 1,
        // Nobody's place is taken from them here for reading slowly.
        stall: Duration::from_secs(600),
        ..Limits::default()
    };
    // More than the system keeps for a reader who has yet to read.
    let scene = Scene::new(limits, 20);
    let app = Client::public(1);
    let own = Own::of(&scene.server, &scene.ann, &app, &scene.space);
    let commit = own.commit();
    let mut first = scene.ask("GET");
    // Its answer has begun, and is not read.
    first.peek(&mut [0; 1]).unwrap();
    let second = read_reply(&mut scene.ask("GET"), false);
    assert_eq!(second.error(), (503, "ServiceUnavailable".into()));
    assert!(second.header(Mac::Commit.header()).is_none());
    // One that is put together in memory needs no place.
    let small = scene.space.replace("/main", "/small");
    scene
        .server
        .write(&scene.ann, &small, &format!("{NOTE}/one"), &note("one"));
    let app = Client::public(2);
    let small = Own::of(&scene.server, &scene.ann, &app, &small);
    assert_eq!(small.get("getRepo", &[]).status, 200);
    scene.check(&read_reply(&mut first, false), &commit);
    until("the place is not given back", || {
        read_reply(&mut scene.ask("GET"), false).status == 200
    });
    // Nor does one keep it who goes away in the middle.
    for _ in 0..3 {
        let gone = scene.ask("GET");
        gone.peek(&mut [0; 1]).unwrap();
        drop(gone);
        until("the place is not given back", || {
            read_reply(&mut scene.ask("GET"), false).status == 200
        });
    }
}
