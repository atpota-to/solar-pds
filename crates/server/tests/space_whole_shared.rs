//! What a large repo in a space takes of the disk while it is sent: nothing
//! for a question that wants the head alone, and one file for all who read it
//! at the time, however many they are and however slowly they read.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{Mirror, NOTE, commit_header, note};
use serde_json::{Value, json};
use solarpds_server::Limits;
use space_support::oauth::{Client, Reply, read_reply};
use space_support::syncer::{Mac, Syncer};
use space_support::{Person, Server, World, patience, start_with, until};
use std::collections::BTreeSet;
use std::io::Write;
use std::net::TcpStream;
use std::sync::{Mutex, PoisonError};

/// One test at a time: what a process writes is counted for all of it.
static ALONE: Mutex<()> = Mutex::new(());

/// How many records there are, of [`SIZE`] bytes each. All of them are more
/// than the system keeps for a reader who has yet to read.
const RECORDS: usize = 20;
/// How long the text in each is.
const SIZE: usize = 700_000;

/// Ann, who has 14 MB in a space of Kay's.
struct Scene {
    /// Ann's server.
    server: Server,
    /// Ann.
    ann: Person,
    /// The space.
    space: String,
}

impl Scene {
    /// Sets it up.
    fn new() -> (Scene, Person) {
        let world = World::new();
        let ann = Person::new("ann", "home.test");
        let kay = Person::new("kay", "far.test");
        kay.publish(&world);
        let server = start_with(&world, "home.test", &[&ann], Limits::default(), &[]);
        let space = kay.space("main");
        let long = "x".repeat(SIZE);
        for n in 0..RECORDS {
            let record = note(&format!("{n} {long}"));
            server.write(&ann, &space, &format!("{NOTE}/n{n}"), &record);
        }
        (Scene { server, ann, space }, kay)
    }

    /// Someone who may read it, with keys and a credential of their own.
    fn syncer(&self, kay: &Person, seed: u8) -> Syncer {
        let mut syncer = Syncer::new(seed);
        syncer.forge(kay, &self.space, json!({}));
        syncer
    }

    /// Asks for all of the repo and reads nothing of the answer yet.
    fn ask(&self, http: &str, syncer: &Syncer) -> TcpStream {
        let mut stream = TcpStream::connect(self.server.address).unwrap();
        stream.set_read_timeout(Some(patience())).unwrap();
        self.ask_on(&mut stream, http, syncer);
        stream
    }

    /// The same over a connection there is.
    fn ask_on(&self, stream: &mut TcpStream, http: &str, syncer: &Syncer) {
        let all = [("space", self.space.as_str()), ("repo", &self.ann.did)];
        write!(
            stream,
            "{http} /xrpc/{} HTTP/1.1\r\nHost: {}\r\n{}{}\r\n",
            home::target("getRepo", &all),
            self.server.host,
            syncer.headers(&self.ann.did),
            syncer.accept(Mac::Commit)
        )
        .unwrap();
    }

    /// The commit the repo is at.
    fn commit(&self) -> Value {
        let app = Client::public(1);
        home::Own::of(&self.server, &self.ann, &app, &self.space).commit()
    }

    /// Checks that an answer is the repo as it was at this commit, whole, with
    /// a MAC for the one who asked.
    fn check(&self, reply: &Reply, syncer: &Syncer, commit: &Value) {
        assert_eq!(reply.status, 200, "{}", reply.text());
        let over = syncer.check(reply, &self.ann, Mac::Commit).unwrap();
        assert_eq!(over, commit_header(commit));
        let (mirror, _) = Mirror::of_archive(&reply.body);
        assert_eq!(mirror.data(), commit["data"]);
    }

    /// How many files without a name the server has open beside its store.
    fn nameless(&self) -> usize {
        let beside = self.server.path.parent().unwrap().to_str().unwrap();
        let open = std::fs::read_dir("/proc/self/fd").unwrap();
        let files: BTreeSet<String> = open
            .filter_map(|fd| std::fs::read_link(fd.unwrap().path()).ok())
            .map(|file| file.to_string_lossy().into_owned())
            .filter(|file| file.starts_with(beside) && file.ends_with(" (deleted)"))
            .collect();
        files.len()
    }
}

/// How many bytes this process has written to files since it began.
fn written() -> u64 {
    let io = std::fs::read_to_string("/proc/self/io").unwrap();
    let line = io.lines().find_map(|line| line.strip_prefix("wchar: "));
    line.unwrap().parse().unwrap()
}

#[test]
fn a_question_for_the_head_alone_puts_nothing_on_the_disk() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let (scene, kay) = Scene::new();
    let syncer = scene.syncer(&kay, 1);
    let before = written();
    let mut stream = scene.ask("HEAD", &syncer);
    for _ in 0..5 {
        let head = read_reply(&mut stream, true);
        assert_eq!(head.status, 200);
        let length: usize = head.header("content-length").unwrap().parse().unwrap();
        assert!(length > RECORDS * SIZE, "{length}");
        scene.ask_on(&mut stream, "HEAD", &syncer);
    }
    read_reply(&mut stream, true);
    let written = written() - before;
    assert!(written < SIZE as u64, "{written} bytes were written");
    assert_eq!(scene.nameless(), 0);
}

#[test]
fn all_who_read_a_large_one_at_the_time_read_one_file() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let (scene, kay) = Scene::new();
    let commit = scene.commit();
    let syncers: Vec<Syncer> = (1..=3).map(|seed| scene.syncer(&kay, seed)).collect();
    // The answer to each has begun before anyone has read theirs. They ask at
    // the same moment, so that none finds the file made already.
    let mut streams: Vec<TcpStream> = syncers.iter().map(|one| scene.ask("GET", one)).collect();
    for stream in &streams {
        stream.peek(&mut [0; 1]).unwrap();
    }
    assert_eq!(scene.nameless(), 1);

    // The first goes when it has read a little, and the others lose nothing.
    drop(streams.remove(0));
    let replies: Vec<Reply> = std::thread::scope(|scope| {
        let hands: Vec<_> = streams
            .iter_mut()
            .map(|stream| scope.spawn(|| read_reply(stream, false)))
            .collect();
        hands.into_iter().map(|hand| hand.join().unwrap()).collect()
    });
    for (reply, syncer) in replies.iter().zip(&syncers[1..]) {
        scene.check(reply, syncer, &commit);
    }
    until("the file is not gone with the last of them", || {
        scene.nameless() == 0
    });
}

#[test]
fn whoever_asks_after_a_write_has_what_is_there_now_and_not_the_file_of_before() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let (scene, kay) = Scene::new();
    let before = scene.commit();
    let syncer = scene.syncer(&kay, 1);
    let mut first = scene.ask("GET", &syncer);
    first.peek(&mut [0; 1]).unwrap();
    let path = format!("{NOTE}/more");
    scene
        .server
        .write(&scene.ann, &scene.space, &path, &note("more"));
    let after = scene.commit();
    assert_ne!(before, after);
    let mut second = scene.ask("GET", &syncer);
    second.peek(&mut [0; 1]).unwrap();
    assert_eq!(scene.nameless(), 2);
    scene.check(&read_reply(&mut second, false), &syncer, &after);
    scene.check(&read_reply(&mut first, false), &syncer, &before);
}
