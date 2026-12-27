//! A server in a process of its own, so that what it takes of memory and how
//! often it wakes can be seen from outside, with a way from it to [`World`].
//!
//! The program is the example `oauth-standin`, which is the server with one
//! address in place of the rest of the internet. What it asks there is
//! answered as any other server of a test is.

use super::{Person, Server, World, add, oauth, patience, way};
use oauth::TempDir;
use solarpds_server::{Ask, Outside, Trouble, Wanted};
use solarpds_store::Store;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

/// A server in a process of its own. The process ends with it.
pub struct Apart {
    /// The server, to ask and to look into the store of.
    pub server: Server,
    /// The process.
    process: Child,
}

/// What a process takes of memory, in KiB.
#[derive(Debug, Clone, Copy)]
pub struct Taken {
    /// All that is in memory for it.
    pub resident: u64,
    /// What of that is its own, and not a page of a file.
    pub own: u64,
    /// The most there ever was in memory for it.
    pub most: u64,
    /// How many threads it has.
    pub threads: u64,
}

impl Apart {
    /// Starts `program` over a new store with these people on it, after
    /// `before` has put in the store what is to be there.
    pub fn start(
        world: &Arc<World>,
        program: &str,
        host: &str,
        people: &[&Person],
        before: &dyn Fn(&Server),
    ) -> Apart {
        let dir = TempDir::new(&format!("{host}-{}", oauth::unique()));
        let path = dir.file("s.db");
        let store = Store::open(&path).unwrap();
        for person in people {
            assert_eq!(person.host, host, "they live elsewhere");
            add(&store, person);
            person.publish(world);
        }
        drop(store);
        let mut server = Server {
            host: host.into(),
            address: SocketAddr::from(([127, 0, 0, 1], 0)),
            path,
            world: world.clone(),
            _dir: dir,
        };
        before(&server);
        let mut process = Command::new(program)
            .arg(&server.path)
            .args([host, &format!("http://{}", stand_in(world, host))])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = String::new();
        let mut out = BufReader::new(process.stdout.take().unwrap());
        out.read_line(&mut said).unwrap();
        let address = said.trim().strip_prefix("listening on ").unwrap();
        server.address = address.parse().unwrap();
        let mut servers = world.servers.lock().unwrap();
        servers.insert(host.into(), server.address);
        drop(servers);
        Apart { server, process }
    }

    /// What it takes of memory.
    pub fn taken(&self) -> Taken {
        let path = format!("/proc/{}/status", self.process.id());
        let status = numbers(&path);
        Taken {
            resident: status["VmRSS"],
            own: status["RssAnon"],
            most: status["VmHWM"],
            threads: status["Threads"],
        }
    }

    /// How often each of its threads has been run and stopped so far.
    pub fn switches(&self) -> HashMap<String, u64> {
        let tasks = format!("/proc/{}/task", self.process.id());
        let mut all = HashMap::new();
        for task in std::fs::read_dir(tasks).unwrap() {
            let path = task.unwrap().path().join("status");
            let status = numbers(path.to_str().unwrap());
            all.insert(
                path.display().to_string(),
                status["voluntary_ctxt_switches"] + status["nonvoluntary_ctxt_switches"],
            );
        }
        all
    }
}

impl Drop for Apart {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The lines of a file under `/proc` that begin with a name and a number.
fn numbers(path: &str) -> HashMap<String, u64> {
    let text = std::fs::read_to_string(path).unwrap();
    let line = |line: &str| {
        let (name, value) = line.split_once(':')?;
        let value = value.split_whitespace().next()?.parse().ok()?;
        Some((name.to_owned(), value))
    };
    text.lines().filter_map(line).collect()
}

/// Answers in place of the rest of the internet what the server called `by`
/// asks, as the example says how, and gives the address.
fn stand_in(world: &Arc<World>, by: &str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let way = Arc::new(way(world, by));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let way = way.clone();
            std::thread::spawn(move || stand_in_once(&*way, stream.unwrap()));
        }
    });
    address
}

/// Answers one question. Where the world has no answer it hangs up.
fn stand_in_once(way: &dyn Outside, stream: TcpStream) {
    let mut stream = BufReader::new(stream);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        if line == "\r\n" {
            break;
        }
        lines.push(line.trim_end().to_owned());
    }
    let header = |name: &str| {
        lines.iter().skip(1).find_map(|line| {
            let (given, value) = line.split_once(':')?;
            given.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    };
    let length = header("content-length").map_or(0, |length| length.parse().unwrap());
    let mut json = vec![0; length];
    stream.read_exact(&mut json).unwrap();
    let mut words = lines[0].split(' ');
    let (method, target) = (words.next().unwrap(), words.next().unwrap());
    let (kind, at) = target.split_once('?').unwrap();
    let until = Instant::now() + patience();
    let missing = |trouble: Trouble| match trouble {
        Trouble::Status(status) => Some((status, None, Vec::new())),
        _ => None,
    };
    let answer = match kind {
        "/get" => way
            .get(at, Wanted::Identity, until)
            .map_or_else(missing, |body| Some((200, None, body))),
        "/txt" => way.texts(at, until).map_or_else(missing, |lines| {
            Some((200, None, lines.join("\n").into_bytes()))
        }),
        _ => {
            let ask = Ask {
                method: if method == "GET" { "GET" } else { "POST" },
                url: at,
                authorization: header("authorization"),
                headers: &[],
                json: &json,
            };
            way.ask(&ask, until).map_or_else(missing, |told| {
                Some((told.status, told.retry_after, told.body))
            })
        }
    };
    let Some((status, retry_after, body)) = answer else {
        return;
    };
    let retry_after = retry_after.map_or(String::new(), |s| format!("Retry-After: {s}\r\n"));
    let head = format!(
        "HTTP/1.1 {status} Said\r\nContent-Length: {}\r\nConnection: close\r\n{retry_after}\r\n",
        body.len()
    );
    let mut stream = stream.into_inner();
    let _ = stream.write_all(&[head.as_bytes(), &body].concat());
}
