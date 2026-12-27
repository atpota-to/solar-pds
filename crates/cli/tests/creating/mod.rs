//! A PLC directory on this machine for the tests of `create-account`, which can be told
//! to be slow, to lose its answers, to refuse and to give back something else.
//!
//! It judges what it is sent as the reference directory does, with
//! `solarpds_testkit::plc`: a first operation has to make the DID it is sent for, and one
//! that comes a second time is refused. The tests beside `src/creating.rs` use it too.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::Value;
use solarpds_testkit::plc::{Answer, Asked, Ledger};
use std::collections::VecDeque;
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
    /// The operations that were taken.
    ledger: Ledger,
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
        let inside = self.inside.lock().unwrap();
        let all = inside.ledger.all().iter();
        all.map(|taken| (taken.did.clone(), json(&taken.op)))
            .collect()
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
        self.inside.lock().unwrap().ledger.take_good(did, op);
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
        let Some(asked) = Asked::read(&mut stream) else {
            return;
        };
        self.moment(Moment::Come);
        let answer = match asked.is_post() {
            true => self.take(&asked),
            false => self.give(&asked),
        };
        self.moment(Moment::Done);
        if let Some(answer) = answer {
            answer.send(&mut stream);
        }
    }

    fn take(&self, asked: &Asked) -> Option<Answer> {
        let mut inside = self.inside.lock().unwrap();
        let op = serde_json::from_slice(&asked.body).unwrap();
        inside.came.push((asked.did().to_owned(), op));
        let what = inside.posts.pop_front().unwrap_or(Post::Judge);
        if let Post::Refuse(status) = what {
            return Some(Answer::refusal(status, "not today"));
        }
        if what == Post::Lose {
            return None;
        }
        let judged = inside.usual(asked);
        match what {
            Post::JudgeAndLose => None,
            Post::JudgeAndSay(status) => Some(Answer::json(status, "so it goes")),
            _ => Some(judged),
        }
    }

    fn give(&self, asked: &Asked) -> Option<Answer> {
        let mut inside = self.inside.lock().unwrap();
        inside.asked += 1;
        match inside.gets.pop_front().unwrap_or(Get::Give) {
            Get::Give => Some(inside.usual(asked)),
            Get::Missing => {
                let why = format!("DID not registered: {}", asked.did());
                Some(Answer::refusal(404, &why))
            }
            Get::Empty => Some(Answer::json(200, "[]")),
            Get::Lose => None,
            Get::Say(status) => Some(Answer::json(status, "<h1>one moment</h1>")),
        }
    }
}

impl Inside {
    /// What the reference does and says.
    fn usual(&mut self, asked: &Asked) -> Answer {
        self.ledger.answer(&asked.method, &asked.path, &asked.body)
    }
}

/// An operation as it goes over the wire.
pub fn json(op: &Value) -> serde_json::Value {
    serde_json::from_slice(&solarpds_testkit::plc::json(op)).unwrap()
}
