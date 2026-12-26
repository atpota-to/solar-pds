//! What the review32_leave tests share: a move that is meddled with at one of
//! its requests, whichever server that goes to, and what is so afterwards.

#![allow(dead_code)]

use crate::common::TempDir;
use crate::mover::*;
use crate::review31_moving::Scene;
use solarpds_drisl::Value;
use solarpds_store::Store;
use solarpds_testkit::{plc::json, run};
use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What is done to a run at one of its requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Nothing.
    Not,
    /// It is killed, and the server never does what it was asked.
    KillBefore,
    /// The server does it, and the run is killed before it hears so.
    KillAfter,
    /// The server is ill, and does not do it.
    Ill,
    /// The server does it, and the connection breaks before it says so.
    Lost,
    /// The server does it, and something in front of it says that it is late.
    Late,
    /// The session is over.
    Expired,
    /// It is stopped, as Ctrl-Z does, before it hears that the server did what
    /// it was asked, and something else happens meanwhile.
    Overtaken,
    /// The same, and what it hears is that the server is ill.
    OvertakenIll,
}

/// Something that meddles with one request of one run.
pub struct Meddler {
    /// With which, counted from nought.
    at: AtomicUsize,
    /// Or with the first of this name.
    of: Option<&'static str>,
    pub how: How,
    /// How many there have been.
    seen: AtomicUsize,
    /// The run's process; nought until it is known.
    pub pid: AtomicUsize,
    /// What was asked, in order.
    pub asked: Mutex<Vec<String>>,
    /// Said when the request has come and the run is stopped.
    pub held: Mutex<bool>,
}

/// Sends a process a signal.
pub fn signal(pid: usize, what: &str) {
    let sent = Command::new("kill")
        .args([what, &pid.to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
}

impl Meddler {
    pub fn new(at: usize, how: How) -> Arc<Meddler> {
        Meddler::with(at, None, how)
    }

    /// One that meddles with the first request of this name.
    pub fn with_first(name: &'static str, how: How) -> Arc<Meddler> {
        Meddler::with(usize::MAX, Some(name), how)
    }

    fn with(at: usize, of: Option<&'static str>, how: How) -> Arc<Meddler> {
        Arc::new(Meddler {
            at: at.into(),
            of,
            how,
            seen: AtomicUsize::new(0),
            pid: AtomicUsize::new(0),
            asked: Mutex::default(),
            held: Mutex::default(),
        })
    }

    fn pid(&self) -> usize {
        loop {
            match self.pid.load(Ordering::SeqCst) {
                0 => std::thread::sleep(Duration::from_millis(1)),
                pid => return pid,
            }
        }
    }

    fn hold(&self) {
        signal(self.pid(), "-STOP");
        *self.held.lock().unwrap() = true;
    }

    /// The name of the request it meddled with.
    pub fn name(&self) -> String {
        let asked = self.asked.lock().unwrap();
        let at = self.at.load(Ordering::SeqCst);
        asked.get(at).cloned().unwrap_or_default()
    }

    /// What becomes of a request, which `does` does.
    fn take(&self, req: &Req, does: &dyn Fn(&Req) -> Reply) -> Option<Reply> {
        let n = self.seen.fetch_add(1, Ordering::SeqCst);
        let name = req.nsid.trim_start_matches("com.atproto.");
        let name = if name.starts_with('/') {
            format!("{} directory", req.method)
        } else {
            name.to_owned()
        };
        if self.of.is_some_and(|of| of == name) {
            let none = usize::MAX;
            let _ = self
                .at
                .compare_exchange(none, n, Ordering::SeqCst, Ordering::SeqCst);
        }
        self.asked.lock().unwrap().push(name);
        if n != self.at.load(Ordering::SeqCst) {
            return Some(does(req));
        }
        let ill = || Reply::error(500, "InternalServerError", "Internal Server Error");
        Some(match self.how {
            How::Not => does(req),
            How::KillBefore => {
                signal(self.pid(), "-KILL");
                ill()
            }
            How::KillAfter => {
                let reply = does(req);
                signal(self.pid(), "-KILL");
                reply
            }
            How::Ill => ill(),
            How::Lost => {
                does(req);
                lost()
            }
            How::Late => {
                does(req);
                Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
            }
            How::Expired => Reply::error(400, "ExpiredToken", "Token has expired"),
            // What is said waits for it until it goes on.
            How::Overtaken => {
                let reply = does(req);
                self.hold();
                reply
            }
            How::OvertakenIll => {
                self.hold();
                ill()
            }
        })
    }
}

/// An answer of which nothing comes but the end of the connection: the head says
/// that there is a body, and there is none.
fn lost() -> Reply {
    Reply::json(&serde_json::json!({"a": "b"})).cut(0)
}

/// The other server as it is: it makes no account twice.
pub fn pds_does(other: &Pds, req: &Req) -> Reply {
    if req.nsid == "com.atproto.server.createAccount" {
        let asked: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
        let did = asked["did"].as_str().unwrap();
        if other.store().account(did).unwrap().is_some() {
            return Reply::error(400, "InvalidRequest", "Account already exists");
        }
    }
    other.answer(req)
}

/// The directory as it is.
pub fn directory_does(directory: &Directory, req: &Req) -> Reply {
    directory.answer(req)
}

/// Runs the program with these words and has one of its requests meddled with.
/// `meanwhile` is done while it is stopped, if that is what is done to it.
pub fn meddled(scene: &Scene, args: &[&str], meddler: &Arc<Meddler>, meanwhile: &dyn Fn()) -> Ran {
    set(scene, meddler);
    let child = solarpds(&scene.dir, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = usize::try_from(child.id()).unwrap();
    meddler.pid.store(pid, Ordering::SeqCst);
    let waiting = std::thread::spawn(move || child.wait_with_output().unwrap());
    if matches!(meddler.how, How::Overtaken | How::OvertakenIll) {
        while !*meddler.held.lock().unwrap() && !waiting.is_finished() {
            std::thread::sleep(Duration::from_millis(1));
        }
        if *meddler.held.lock().unwrap() {
            straight(scene);
            meanwhile();
            if !waiting.is_finished() {
                signal(pid, "-CONT");
            }
        }
    }
    let ran = Ran::of(&waiting.join().unwrap());
    straight(scene);
    ran
}

/// Has every request pass by the meddler.
fn set(scene: &Scene, meddler: &Arc<Meddler>) {
    let (other, at) = (scene.other.clone(), meddler.clone());
    scene
        .other
        .twist(move |req| at.take(req, &|req| pds_does(&other, req)));
    let (directory, at) = (scene.directory.clone(), meddler.clone());
    scene
        .directory
        .twist(move |req| at.take(req, &|req| directory_does(&directory, req)));
}

/// Has both servers do as they do.
pub fn straight(scene: &Scene) {
    scene.other.straight();
    let directory = scene.directory.clone();
    scene
        .directory
        .twist(move |req| Some(directory_does(&directory, req)));
}

/// Where an account is: whether it is active here, and at the other server, and
/// whether the directory names that one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Where {
    pub here: bool,
    pub there: bool,
    pub named_there: bool,
}

pub fn whereabouts(scene: &Scene) -> Where {
    Where {
        here: active(&scene.here(), &scene.did) == Some(true),
        there: active(&scene.other.store(), &scene.did) == Some(true),
        named_there: scene.directory.endpoint(&scene.did) == scene.other.url,
    }
}

/// Has the directory take what it is given and go on answering with the log as it
/// was, as one does whose answers are kept somewhere for a while.
pub fn stale(scene: &Scene) {
    let directory = scene.directory.clone();
    let old = json(&Value::Array(directory.log(&scene.did)));
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            return Some(directory_does(&directory, req));
        }
        Some(Reply::of(200, "application/json", old.clone()))
    });
}

/// The command in what was said that begins so, without what follows it.
pub fn printed(said: &str, begins: &str) -> String {
    let at = said
        .find(begins)
        .unwrap_or_else(|| panic!("no {begins} in:\n{said}"));
    let end = |c: char| c == '`' || c == '\n';
    said[at..].split(end).next().unwrap().to_owned()
}

/// A command that was printed, run by a shell where the program is known by its
/// name, with the gaps in it filled. The password is typed when it is asked for.
pub fn pasted(dir: &TempDir, line: &str) -> Ran {
    let bin = dir.file("bin");
    let _ = std::fs::create_dir(&bin);
    run::known_as("solarpds", &bin, env!("CARGO_BIN_EXE_solarpds"));
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let line = line
        .replace("<password>", "the-password")
        .replace("<code>", "12345-ABCDE");
    let typed = format!("{{ {line}\n}} <<< the-password");
    let ran = Command::new("bash")
        .args(["-c", &typed])
        .env("PATH", path)
        .current_dir(&dir.0)
        .output()
        .unwrap();
    let ran = Ran::of(&ran);
    // `activate` is printed with the directory that it has to ask, and asks none yet.
    match line.split_once(" --plc") {
        Some((asks_nobody, _)) if ran.said.contains("activate --plc is not made yet") => {
            pasted(dir, asks_nobody)
        }
        _ => ran,
    }
}

/// What is in a space, for whoever keeps it or has written in it.
pub type Kept = (Option<Vec<String>>, BTreeMap<String, Vec<u8>>);

/// What an account has in these spaces: the members and its own notes.
pub fn had(store: &Store, did: &str, uris: &[String]) -> BTreeMap<String, Kept> {
    uris.iter()
        .map(|uri| {
            let records = records(store, did, uri).unwrap_or_default();
            let notes = records
                .into_iter()
                .filter(|(path, _)| path.starts_with(NOTE));
            (uri.clone(), (members(store, uri), notes.collect()))
        })
        .collect()
}

/// Spaces of several kinds, with pictures: two of its own, one of which somebody
/// here writes in too, one elsewhere, and one that it has deleted.
pub fn furnish(scene: &Scene, store: &Store) -> Vec<String> {
    let did = &scene.did;
    let (own, far, bare) = (scene.own(), scene.far(), room(did, "bare"));
    found(store, did, &own, &[&scene.stays, FAR], true);
    write(store, did, &own, "one", "to the members", &[b"a picture"]);
    found(store, did, &bare, &[FAR], false);
    write(
        store,
        did,
        &far,
        "guest",
        "to the others",
        &[b"another picture"],
    );
    let gone = room(did, "gone");
    found(store, did, &gone, &[], false);
    write(store, did, &gone, "gone", "gone", &[]);
    let hosted = store.hosted_space(space(&gone)).unwrap().unwrap();
    store.space_delete(&hosted, now()).unwrap();
    vec![own, far, bare, gone]
}
