//! `solarpds serve --plc`: the running server looks strangers up in the PLC directory its
//! owner gave, on this machine, and nothing that a stranger names leads anybody else
//! there. The directory here is something real that listens and writes down who comes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../server/tests/space_support/mod.rs"]
mod space_support;

use serde_json::json;
use solarpds_store::Store;
use solarpds_syntax::Tid;
use solarpds_testkit::run;
use space_support::oauth::{Reply, TempDir, form, now};
use space_support::{Person, add, send};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// Word that a repo has changed, which one server sends another.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";

/// The directory: some DIDs with their documents, and the first line of what every
/// connection sent.
struct Directory {
    url: String,
    documents: Arc<Mutex<HashMap<String, String>>>,
    came: Arc<Mutex<Vec<String>>>,
}

impl Directory {
    fn new() -> Directory {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let directory = Directory {
            url: format!("http://{}", listener.local_addr().unwrap()),
            documents: Arc::default(),
            came: Arc::default(),
        };
        let (documents, came) = (directory.documents.clone(), directory.came.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut got = [0; 4096];
                let n = stream.read(&mut got).unwrap_or(0);
                let got = String::from_utf8_lossy(&got[..n]);
                let line = got.lines().next().unwrap_or("a connection").to_owned();
                let path = line.split(' ').nth(1).unwrap_or_default();
                let found = documents.lock().unwrap().get(path).cloned();
                came.lock().unwrap().push(line);
                let (status, body) = match found {
                    Some(document) => (200, document),
                    None => (404, r#"{"message":"DID not registered"}"#.to_owned()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} So\r\ncontent-type: application/did+ld+json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        directory
    }

    /// What has come since this was last called, but for the server's own look at the
    /// identity of the account that it has.
    fn came(&self, account: &Person) -> Vec<String> {
        let look = format!("GET /{}/log HTTP/1.1", account.did);
        let mut came = std::mem::take(&mut *self.came.lock().unwrap());
        came.retain(|line| *line != look);
        came
    }
}

/// The program while it serves, stopped when the test ends.
struct Serving {
    child: Child,
    address: SocketAddr,
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn program(dir: &TempDir, plc: &str) -> Command {
    let mut command = run::command(env!("CARGO_BIN_EXE_solarpds"));
    command
        .arg("serve")
        .arg(dir.file("s.db"))
        .args(["--hostname", "home.test", "--listen", "127.0.0.1:0"])
        .args(["--plc", plc])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn serve(dir: &TempDir, plc: &str) -> Serving {
    serve_and_log(dir, plc, Stdio::null())
}

fn serve_and_log(dir: &TempDir, plc: &str, log: Stdio) -> Serving {
    let mut child = program(dir, plc).stderr(log).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line.trim().strip_prefix("listening on ").unwrap();
    Serving {
        address: address.parse().unwrap(),
        child,
    }
}

impl Serving {
    /// What is answered to the word that somebody's repo in a space of Ann's changed,
    /// which their server signs with their key. There is no such space, and whoever
    /// has shown who they are is told so.
    fn told_by(&self, who: &Person, ann: &Person) -> Reply {
        let token = who.service_token(&ann.did, UPDATE, json!({}));
        let body = json!({
            "space": ann.space("none"),
            "repo": who.did,
            "repoRev": Tid::from_parts(now() * 1_000_000, 1).unwrap().to_string(),
            "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
        });
        let headers = format!("Content-Type: application/json\r\n{token}");
        let path = format!("/xrpc/{UPDATE}");
        let body = body.to_string();
        send(self.address, "home.test", "POST", &path, &headers, &body)
    }

    /// What an app is answered that begins to sign somebody in and calls itself this.
    fn app(&self, id: &str) -> Reply {
        let challenge = "c".repeat(43);
        let fields = [
            ("client_id", id),
            ("response_type", "code"),
            ("redirect_uri", "https://app.example.com/callback"),
            ("scope", "atproto"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ];
        let headers = "Content-Type: application/x-www-form-urlencoded\r\n";
        let body = form(&fields);
        send(
            self.address,
            "home.test",
            "POST",
            "/oauth/par",
            headers,
            &body,
        )
    }
}

#[test]
fn strangers_are_looked_up_at_the_directory_that_was_given_and_lead_nobody_there() {
    let directory = Directory::new();
    let dir = TempDir::new("serve-plc");
    let ann = Person::new("ann", "home.test");
    add(&Store::open(&dir.file("s.db")).unwrap(), &ann);
    let server = serve(&dir, &directory.url);

    // Ben's key is in his document there.
    let ben = Person::new("ben", "two.test");
    let document = ben.document().to_string();
    let at = format!("/{}", ben.did);
    directory.documents.lock().unwrap().insert(at, document);
    let reply = server.told_by(&ben, &ann);
    assert_eq!(reply.error(), (400, "SpaceNotFound".into()));
    assert_eq!(directory.came(&ann), [format!("GET /{} HTTP/1.1", ben.did)]);

    // Nobody knows of Cat, and that was asked there too.
    let cat = Person::new("cat", "two.test");
    let reply = server.told_by(&cat, &ann);
    assert_eq!(reply.error().0, 401, "{}", reply.text());
    assert_eq!(directory.came(&ann), [format!("GET /{} HTTP/1.1", cat.did)]);

    // DIDs that are a domain, of which each says that it is this machine or the
    // directory itself.
    let port = directory.url.rsplit_once(':').unwrap().1;
    for did in [
        format!("did:web:127.0.0.1%3A{port}"),
        "did:web:127.0.0.1".to_owned(),
        format!("did:web:localhost%3A{port}"),
        "did:web:localhost".to_owned(),
    ] {
        let mut eve = Person::new("eve", "two.test");
        eve.did = did;
        let reply = server.told_by(&eve, &ann);
        assert_eq!(reply.error().0, 401, "{}: {}", eve.did, reply.text());
    }

    // Apps that say their document is there.
    for id in [
        format!("{}/{}", directory.url, ben.did),
        format!("{}/client-metadata.json", directory.url),
        format!("https://127.0.0.1:{port}/client-metadata.json"),
        format!("https://localhost:{port}/client-metadata.json"),
        format!("https://plc.test:{port}/client-metadata.json"),
    ] {
        let reply = server.app(&id);
        assert_eq!(reply.status, 400, "{id}: {}", reply.text());
    }

    // And a handle that is one of this machine's names.
    let ask = "/xrpc/com.atproto.identity.resolveHandle?handle=plc.localhost";
    let reply = send(server.address, "home.test", "GET", ask, "", "");
    assert_eq!(reply.status, 400, "{}", reply.text());

    assert!(directory.came(&ann).is_empty());
}

/// An app's service is found there too. The address in its document is asked only if anyone
/// could go there, and what stood in the way is for the log.
#[test]
fn a_service_is_looked_up_at_the_directory_that_was_given_and_asked_only_at_a_public_name() {
    let directory = Directory::new();
    let dir = TempDir::new("serve-plc-service");
    let ann = Person::new("ann", "home.test");
    let password = {
        let store = Store::open(&dir.file("s.db")).unwrap();
        add(&store, &ann);
        let account = store.account(&ann.did).unwrap().unwrap();
        store.create_app_password(&account, "phone", false, 1)
    };
    let log = std::fs::File::create(dir.file("log")).unwrap();
    let server = serve_and_log(&dir, &directory.url, log.into());
    let ben = Person::new("ben", "two.test");
    let at = format!("/{}", ben.did);
    let document = ben.document().to_string();
    directory.documents.lock().unwrap().insert(at, document);

    let ask = |method: &str, path: &str, headers: &str, body: &str| {
        send(server.address, "home.test", method, path, headers, body)
    };
    let session = ask(
        "POST",
        "/xrpc/com.atproto.server.createSession",
        "Content-Type: application/json\r\n",
        &json!({"identifier": ann.did, "password": password.unwrap()}).to_string(),
    );
    let token = session.json()["accessJwt"].as_str().unwrap().to_owned();
    let to = format!(
        "Authorization: Bearer {token}\r\natproto-proxy: {}#atproto_pds\r\n",
        ben.did
    );
    let reply = ask("GET", "/xrpc/com.example.getThing", &to, "");
    assert_eq!(reply.error(), (502, "UpstreamFailure".into()));
    assert_eq!(directory.came(&ann), [format!("GET /{} HTTP/1.1", ben.did)]);
    let log = std::fs::read_to_string(dir.file("log")).unwrap();
    let line = "passing on com.example.getThing to https://two.test: not a public address: its \
                host is not a public name\n";
    assert!(log.contains(line), "{log}");
}

#[test]
fn an_address_that_is_no_directorys_keeps_the_server_from_starting() {
    let dir = TempDir::new("serve-plc-refused");
    drop(Store::open(&dir.file("s.db")).unwrap());
    for (url, why) in [
        (
            "http://plc.example.com",
            "plain http:// is only for a PLC directory on this machine; use https://",
        ),
        (
            "https://plc.example.com/did",
            "a PLC directory's address is a host and perhaps a port, with no path",
        ),
        (
            "plc.example.com",
            "a PLC directory's address starts https://, or http:// on this machine",
        ),
    ] {
        let out = program(&dir, url).output().unwrap();
        assert!(!out.status.success(), "{url}");
        assert_eq!(out.stdout, b"", "{url}");
        let said = String::from_utf8(out.stderr).unwrap();
        assert_eq!(said, format!("solarpds: {url:?}: {why}\n"));
    }
}
