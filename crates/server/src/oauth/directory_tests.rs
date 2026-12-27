//! Where the documents of DIDs are read once the owner has given a PLC directory on this
//! machine, and that nobody else comes to this machine by it: with the network itself,
//! and something real that listens and writes down who comes. What a document from there
//! leads to is in `space/identities_tests.rs`.

use super::super::outside::{Ask, Errand, Missing, Trouble, Wanted};
use super::*;
use crate::oauth_support::{TempDir, unique};
use crate::respond::{App, Config};
use serde_json::json;
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A DID that the directory could have.
const PLC: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// Something on this machine that answers everything with one document, and writes down
/// the first line of what every connection sent.
struct Listening {
    /// Its address.
    url: String,
    /// What came.
    came: Arc<Mutex<Vec<String>>>,
    /// What it answers.
    says: Arc<Mutex<String>>,
}

impl Listening {
    fn new() -> Listening {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let there = Listening {
            url: format!("http://127.0.0.1:{port}"),
            came: Arc::default(),
            says: Arc::default(),
        };
        let (came, says) = (there.came.clone(), there.says.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut got = [0; 4096];
                let n = stream.read(&mut got).unwrap_or(0);
                let line = String::from_utf8_lossy(&got[..n]);
                let line = line.lines().next().unwrap_or("a connection").to_owned();
                came.lock().unwrap().push(line);
                let body = says.lock().unwrap().clone();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        there
    }

    /// What has come since this was last called.
    fn came(&self) -> Vec<String> {
        std::mem::take(&mut self.came.lock().unwrap())
    }

    fn port(&self) -> &str {
        self.url.rsplit_once(':').unwrap().1
    }
}

/// A server whose way out is the network, with the directory its owner gave.
fn given(url: &str) -> (App, TempDir) {
    let dir = TempDir::new(&format!("directory-{}", unique()));
    let store = Store::open(&dir.file("s.db")).unwrap();
    let hostname = "pds.test".into();
    let mut app = App::new(store, Config { hostname }).unwrap();
    app.set_plc(url).unwrap();
    (app, dir)
}

/// An errand of each kind there is.
fn errands(app: &App) -> [Errand<'_>; 4] {
    let memory = app.oauth();
    [
        Errand::new(memory, None),
        Errand::signed_in(memory, None),
        Errand::for_spaces(memory, None),
        Errand::own(memory, Instant::now() + Duration::from_secs(10)),
    ]
}

#[test]
fn a_did_is_looked_up_at_the_directory_that_was_given_and_only_a_did_plc() {
    let there = Listening::new();
    *there.says.lock().unwrap() = json!({"id": PLC}).to_string();
    // With the slash that people write after an address, or without.
    for url in [there.url.clone(), format!("{}/", there.url)] {
        let (app, _dir) = given(&url);
        let document = app.oauth().directory.document(PLC).unwrap();
        for mut errand in errands(&app) {
            let read = errand.document(&document).unwrap();
            assert_eq!(read, json!({"id": PLC}).to_string().into_bytes());
            assert_eq!(there.came(), [format!("GET /{PLC} HTTP/1.1")]);
        }
    }
    // Nothing else has a document there.
    let port = there.port();
    let directory = Directory::given(&there.url).unwrap();
    for did in [
        "did:web:127.0.0.1".to_owned(),
        format!("did:web:127.0.0.1:{port}"),
        format!("did:web:127.0.0.1%3A{port}"),
        "did:web:localhost".to_owned(),
        format!("did:web:localhost%3A{port}"),
        "did:web:[::1]".to_owned(),
        "did:plc:../../../secrets".to_owned(),
        format!("{PLC}/log"),
        format!("{PLC}?x"),
        "did:key:zQ3shokFTS3brHcDQrn82RUDfCZESWL1ZdCEJwekUDPQiYBme".to_owned(),
    ] {
        assert_eq!(directory.document(&did), None, "{did}");
    }
}

/// What reads word for word as the directory's address, or leads to it in another way,
/// is refused where a stranger says it: the address of an app or its keys, of a server
/// that a DID names, and of whoever a notice goes to.
#[test]
fn an_address_that_a_stranger_names_does_not_lead_to_the_directory() {
    let there = Listening::new();
    let (app, _dir) = given(&there.url);
    let port = there.port();
    for url in [
        format!("{}/{PLC}", there.url),
        format!("{}/client-metadata.json", there.url),
        format!("http://localhost:{port}/{PLC}"),
        format!("https://127.0.0.1:{port}/{PLC}"),
        format!("https://localhost:{port}/{PLC}"),
        format!("https://plc.test:{port}/{PLC}"),
        "https://127.0.0.1/client-metadata.json".to_owned(),
    ] {
        for mut errand in errands(&app) {
            let wanted = [
                Wanted::Document,
                Wanted::Keys,
                Wanted::Identity,
                Wanted::Record,
            ];
            for wanted in wanted {
                refused(&url, errand.get(&url, wanted));
            }
            let notice = Ask {
                method: "POST",
                url: &url,
                authorization: Some("Bearer x"),
                headers: &[],
                json: b"{}",
            };
            refused(&url, errand.ask(&notice, Duration::from_secs(5)));
        }
    }
    assert!(there.came().is_empty());
}

/// Checks that something was turned down for its address, before anybody was asked.
fn refused<T: std::fmt::Debug>(url: &str, got: Result<T, Missing>) {
    let unasked = match &got {
        Err(Missing::Theirs(Trouble::Unfit(_))) => true,
        Err(Missing::Theirs(Trouble::Unreachable(why))) => why.starts_with("not a public address"),
        _ => false,
    };
    assert!(unasked, "{url}: {got:?}");
}

/// A DID that is a domain is asked for as it always is, also where the domain is that of
/// the directory: whoever has it chose that.
#[test]
fn only_a_document_that_the_owners_directory_keeps_is_said_to_be_given() {
    let usual = Directory::usual();
    let at = usual.document(PLC).unwrap();
    assert_eq!(at.url(), format!("https://plc.directory/{PLC}"));
    assert!(!at.is_given());

    let given = Directory::given("https://plc.example.com:8443").unwrap();
    let at = given.document(PLC).unwrap();
    assert_eq!(at.url(), format!("https://plc.example.com:8443/{PLC}"));
    assert!(at.is_given());

    let given = Directory::given("https://plc.example.com").unwrap();
    for directory in [usual, given] {
        let at = directory.document("did:web:plc.example.com").unwrap();
        assert_eq!(at.url(), "https://plc.example.com/.well-known/did.json");
        assert!(!at.is_given());
    }

    // Named by its own address, the usual one is asked as when nothing is said.
    for url in ["https://plc.directory", "https://plc.directory/"] {
        let named = Directory::given(url).unwrap();
        assert_eq!(
            named.document(PLC),
            Directory::usual().document(PLC),
            "{url}"
        );
    }
}

#[test]
fn an_address_that_cannot_be_a_directorys_is_refused() {
    for url in [
        "https://plc.example.com",
        "https://plc.example.com:8443",
        "http://127.0.0.1:2582",
        "http://127.8.8.8",
        "http://localhost:2582/",
    ] {
        assert!(Directory::given(url).is_ok(), "{url}");
    }
    for url in [
        "",
        "plc.example.com",
        "ftp://plc.example.com",
        "http://plc.example.com",
        "http://192.168.1.4:2582",
        "http://127.0.0.1.example.com",
        "http://localhost.example.com",
        "http://[::1]:2582",
        "https://plc.example.com/path",
        "https://plc.example.com?x",
        "https://me@plc.example.com",
        "https://plc.example.com:0",
        "https://plc.example.com:99999",
        "https://",
    ] {
        let said = Directory::given(url).err().unwrap_or_default();
        assert!(said.starts_with(&format!("{url:?}: ")), "{url}: {said}");
    }
}
