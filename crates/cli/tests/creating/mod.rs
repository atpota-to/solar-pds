//! A PLC directory on this machine for the tests of `create-account`, which can be told
//! to be slow, to lose its answers, to refuse and to give back something else.
//!
//! It judges what it is sent as the reference directory does, `@did-plc/server`: a first
//! operation has to make the DID it is sent for, and one that comes a second time is
//! refused. The tests beside `src/creating.rs` use it too.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::Value;
use solarpds_repo::plc;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// What is done with an operation that comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Post {
    /// It is judged, and the answer says what came of it.
    Judge,
    /// It is judged, and no answer is given.
    JudgeAndLose,
    /// It is judged, and the answer has this status whatever came of it.
    JudgeAndSay(u16),
    /// It is refused with this status.
    Refuse(u16),
    /// It is dropped, with no answer.
    Lose,
}

/// What is done where somebody asks for a DID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Get {
    /// What is there is given.
    Give,
    /// It is said not to be there, though it may be.
    Missing,
    /// An empty list.
    Empty,
    /// No answer.
    Lose,
    /// An answer with this status and a page for people.
    Say(u16),
}

/// A moment in a run, for a test to do something at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// A request has come, and nothing was done about it yet.
    Come,
    /// What there is to do for it is done, and it is not answered yet.
    Done,
}

/// What a test does at each moment: it is given how many there were before.
type At = Arc<dyn Fn(usize, Moment) + Send + Sync>;

/// What it knows, and what it is to do next.
#[derive(Default)]
struct Inside {
    /// The operations that were taken, by DID.
    kept: Vec<(String, serde_json::Value)>,
    /// Every operation that came, taken or not.
    came: Vec<(String, serde_json::Value)>,
    /// How often it was asked for a DID.
    asked: usize,
    posts: VecDeque<Post>,
    gets: VecDeque<Get>,
    at: Option<At>,
    moments: usize,
}

/// The directory.
#[derive(Clone)]
pub struct Directory {
    /// Its address.
    pub url: String,
    inside: Arc<Mutex<Inside>>,
}

impl Directory {
    /// One that does what the reference does until it is told otherwise.
    pub fn new() -> Directory {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let directory = Directory {
            url: format!("http://{}", listener.local_addr().unwrap()),
            inside: Arc::default(),
        };
        let it = directory.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                // Whoever asked may be gone by now.
                let _ = stream.map(|stream| it.answer(stream));
            }
        });
        directory
    }

    /// What is done with the next operations, one after another.
    pub fn next_posts(&self, posts: &[Post]) {
        self.inside.lock().unwrap().posts = posts.iter().copied().collect();
    }

    /// What is done the next times that it is asked for a DID.
    pub fn next_gets(&self, gets: &[Get]) {
        self.inside.lock().unwrap().gets = gets.iter().copied().collect();
    }

    /// Has something done at each moment from here on, counted from 0.
    pub fn at(&self, at: impl Fn(usize, Moment) + Send + Sync + 'static) {
        let mut inside = self.inside.lock().unwrap();
        inside.at = Some(Arc::new(at));
        inside.moments = 0;
    }

    /// Has nothing done any more.
    pub fn at_no_moment(&self) {
        self.inside.lock().unwrap().at = None;
    }

    /// The DIDs that it has, with the operations it took for each.
    pub fn kept(&self) -> Vec<(String, serde_json::Value)> {
        self.inside.lock().unwrap().kept.clone()
    }

    /// The operations that came, taken or not.
    pub fn came(&self) -> Vec<(String, serde_json::Value)> {
        self.inside.lock().unwrap().came.clone()
    }

    /// How often it was asked for a DID.
    pub fn asked(&self) -> usize {
        self.inside.lock().unwrap().asked
    }

    /// Takes one more operation for a DID, as from somebody who has one of its keys.
    pub fn add(&self, did: &str, op: &Value) {
        let mut inside = self.inside.lock().unwrap();
        inside.kept.push((did.to_owned(), json(op)));
    }

    /// Lets the test do something at this moment. Nothing is locked while it does.
    fn moment(&self, moment: Moment) {
        let (at, count) = {
            let mut inside = self.inside.lock().unwrap();
            let count = inside.moments;
            inside.moments += 1;
            (inside.at.clone(), count)
        };
        if let Some(at) = at {
            at(count, moment);
        }
    }

    fn answer(&self, mut stream: TcpStream) {
        let Some((method, path, body)) = request(&mut stream) else {
            return;
        };
        self.moment(Moment::Come);
        let answer = match (method.as_str(), path.strip_suffix("/log")) {
            ("POST", _) => self.take(&path[1..], &body),
            ("GET", Some(did)) => self.give(&did[1..]),
            _ => Some((404, String::new())),
        };
        self.moment(Moment::Done);
        if let Some((status, answer)) = answer {
            let _ = write!(
                stream,
                "HTTP/1.1 {status} So\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    }

    fn take(&self, did: &str, body: &[u8]) -> Option<(u16, String)> {
        let mut inside = self.inside.lock().unwrap();
        let op: serde_json::Value = serde_json::from_slice(body).unwrap();
        inside.came.push((did.to_owned(), op.clone()));
        let what = inside.posts.pop_front().unwrap_or(Post::Judge);
        if let Post::Refuse(status) = what {
            return Some((status, r#"{"message":"not today"}"#.to_owned()));
        }
        if what == Post::Lose {
            return None;
        }
        let read = solarpds_drisl::from_json(body).unwrap();
        let is_there = inside.kept.iter().any(|(kept, _)| kept == did);
        let judged = if is_there {
            (400, r#"{"message":"Operations not correctly ordered"}"#)
        } else if plc::check_log(did, &[read]).is_err() {
            (400, r#"{"message":"Invalid operation"}"#)
        } else {
            inside.kept.push((did.to_owned(), op));
            (200, "OK")
        };
        match what {
            Post::JudgeAndLose => None,
            Post::JudgeAndSay(status) => Some((status, "so it goes".to_owned())),
            _ => Some((judged.0, judged.1.to_owned())),
        }
    }

    fn give(&self, did: &str) -> Option<(u16, String)> {
        let mut inside = self.inside.lock().unwrap();
        inside.asked += 1;
        let missing = (404, format!(r#"{{"message":"DID not registered: {did}"}}"#));
        match inside.gets.pop_front().unwrap_or(Get::Give) {
            Get::Give => {}
            Get::Missing => return Some(missing),
            Get::Empty => return Some((200, "[]".to_owned())),
            Get::Lose => return None,
            Get::Say(status) => return Some((status, "<h1>one moment</h1>".to_owned())),
        }
        let ops: Vec<&serde_json::Value> = inside
            .kept
            .iter()
            .filter(|(kept, _)| kept == did)
            .map(|(_, op)| op)
            .collect();
        Some(if ops.is_empty() {
            missing
        } else {
            (200, serde_json::to_string(&ops).unwrap())
        })
    }
}

/// An operation as it goes over the wire.
pub fn json(op: &Value) -> serde_json::Value {
    let (mut bytes, mut json) = (Vec::new(), Vec::new());
    assert!(op.encode(&mut bytes));
    solarpds_drisl::to_json(&bytes, &mut json).unwrap();
    serde_json::from_slice(&json).unwrap()
}

/// One request: its method, its path and its body. `None` if it does not come whole.
fn request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut got = Vec::new();
    let mut piece = [0u8; 4096];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).ok().filter(|n| *n > 0)?;
        got.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8(got[..end].to_vec()).ok()?;
    let length: usize = head
        .lines()
        .find_map(|line| {
            let line = line.to_ascii_lowercase();
            line.strip_prefix("content-length:")?.trim().parse().ok()
        })
        .unwrap_or(0);
    let mut body = got[end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut piece).ok().filter(|n| *n > 0)?;
        body.extend_from_slice(&piece[..n]);
    }
    let mut words = head.split(' ');
    Some((words.next()?.to_owned(), words.next()?.to_owned(), body))
}
