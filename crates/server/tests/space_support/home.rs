//! Someone who takes part in a space, by an app of their own: what the tests
//! of their server ask it.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::space_support::oauth::{Client, Reply, form};
use super::space_support::syncer::{Mac, Syncer, base64};
use super::space_support::{Person, Server, Session, put_over};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_space::SetHash;
use solarpds_space::star::{self, Item, LIMITS, Reader};
use std::collections::BTreeMap;

/// A scope for all there is to do with what is in a space, in any of them.
pub const EVERYTHING: &str = "atproto space:*?authority=*&collection=*";
/// A collection that no lexicon here knows.
pub const NOTE: &str = "com.example.note";
/// A collection that one does.
pub const POST: &str = "app.bsky.feed.post";

/// A note.
pub fn note(text: &str) -> Value {
    json!({"$type": NOTE, "text": text})
}

/// What a request says after a method's name.
pub fn target(method: &str, parameters: &[(&str, &str)]) -> String {
    format!("com.atproto.space.{method}?{}", form(parameters))
}

/// Someone's own app, for what they have in one space.
pub struct Own<'a> {
    /// The app they are signed in to.
    pub session: Session<'a>,
    /// Who they are.
    pub did: String,
    /// The space.
    pub space: String,
}

impl<'a> Own<'a> {
    /// Signs `person` in to `app` with `scope`.
    pub fn with(
        server: &'a Server,
        person: &Person,
        app: &'a Client,
        space: &str,
        scope: &str,
    ) -> Own<'a> {
        Own {
            session: server.sign_in(person, app, scope),
            did: person.did.clone(),
            space: space.into(),
        }
    }

    /// The same with every scope there is.
    pub fn of(server: &'a Server, person: &Person, app: &'a Client, space: &str) -> Own<'a> {
        Own::with(server, person, app, space, EVERYTHING)
    }

    /// What a question about the repo says after `/xrpc/`.
    pub fn target(&self, method: &str, more: &[(&str, &str)]) -> String {
        let mut all = vec![("space", self.space.as_str()), ("repo", self.did.as_str())];
        all.extend_from_slice(more);
        target(method, &all)
    }

    /// Asks something about the repo.
    pub fn get(&self, method: &str, more: &[(&str, &str)]) -> Reply {
        self.session.get(&self.target(method, more))
    }

    /// Has something done to the repo. `more` is put over the space and the
    /// repo, and null takes one of them out.
    pub fn post(&self, method: &str, more: Value) -> Reply {
        let mut input = json!({"space": self.space, "repo": self.did});
        put_over(&mut input, more);
        self.session
            .post(&format!("com.atproto.space.{method}"), &input)
    }

    /// Writes a note at `rkey`, whether or not there is one, and gives the
    /// answer.
    pub fn put(&self, rkey: &str, text: &str) -> Value {
        let more = json!({"collection": NOTE, "rkey": rkey, "record": note(text)});
        let written = self.post("putRecord", more);
        assert_eq!(written.status, 200, "{}", written.text());
        written.json()
    }

    /// The commit the repo is at, or null if there is no repo.
    pub fn commit(&self) -> Value {
        let commit = self.get("getLatestCommit", &[]);
        match commit.status {
            200 => commit.json()["commit"].clone(),
            _ => {
                assert_eq!(commit.error(), (400, "RepoNotFound".into()));
                Value::Null
            }
        }
    }

    /// The names of all its records with their CIDs, from the last to the
    /// first.
    pub fn records(&self) -> Vec<(String, String)> {
        let ask = |cursor: Option<&str>| {
            let mut more = vec![("limit", "1000"), ("excludeValues", "true")];
            more.extend(cursor.map(|cursor| ("cursor", cursor)));
            self.get("listRecords", &more)
        };
        pages("records", ask, |_| {})
            .iter()
            .map(|record| {
                let text = |name: &str| record[name].as_str().unwrap().to_owned();
                (
                    format!("{}/{}", text("collection"), text("rkey")),
                    text("cid"),
                )
            })
            .collect()
    }
}

/// Someone with a credential who reads one repo in a space.
pub struct Visit<'a> {
    /// The credential and the keys that go with it.
    pub syncer: Syncer,
    /// The server the repo is on.
    pub server: &'a Server,
    /// Whose repo it is.
    pub author: &'a Person,
    /// The space.
    pub space: String,
}

impl Visit<'_> {
    /// Asks something about the repo, with a MAC on the answer if one is
    /// wanted.
    pub fn get(&self, method: &str, more: &[(&str, &str)], mac: Option<Mac>) -> Reply {
        let mut all = vec![
            ("space", self.space.as_str()),
            ("repo", self.author.did.as_str()),
        ];
        all.extend_from_slice(more);
        self.syncer
            .read(self.server, self.author, &target(method, &all), mac)
    }
}

/// Asks for page after page until one has no cursor, and gives what is in
/// `list` in all of them. `between` is done after each page but the last.
/// Fails if a page is empty and says that there is more, or if there is no
/// end to them.
pub fn pages(
    list: &str,
    ask: impl Fn(Option<&str>) -> Reply,
    mut between: impl FnMut(usize),
) -> Vec<Value> {
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    for n in 0..2000 {
        let page = ask(cursor.as_deref());
        assert_eq!(page.status, 200, "{}", page.text());
        let page = page.json();
        let there = page[list].as_array().unwrap();
        all.extend(there.iter().cloned());
        let Some(next) = page.get("cursor") else {
            return all;
        };
        assert!(!there.is_empty(), "a page with nothing and a cursor");
        cursor = Some(next.as_str().unwrap().to_owned());
        between(n);
    }
    panic!("the pages have no end");
}

/// Someone's own copy of a repo, by what its records are called.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Mirror {
    /// The CID of each record.
    pub records: BTreeMap<String, String>,
}

impl Mirror {
    /// Does to the copy what an operation did to the repo. Fails if it was
    /// not as the operation says that it was before.
    pub fn apply(&mut self, op: &Value) {
        let text = |name: &str| op[name].as_str().unwrap().to_owned();
        let path = format!("{}/{}", text("collection"), text("rkey"));
        let before = match op["cid"].as_str() {
            Some(cid) => self.records.insert(path, cid.to_owned()),
            None => self.records.remove(&path),
        };
        assert_eq!(before.as_deref(), op["prev"].as_str(), "{op}");
    }

    /// What is in an archive, with the metadata it begins with. Fails if the
    /// archive is not whole.
    pub fn of_archive(bytes: &[u8]) -> (Mirror, Vec<u8>) {
        let mut reader = Reader::new(LIMITS);
        let mut copy = Mirror::default();
        let mut meta = None;
        for piece in bytes.chunks(65536) {
            reader.feed(piece);
            loop {
                match reader.next().unwrap() {
                    Some(Item::Meta(it)) => meta = Some(it.to_vec()),
                    Some(Item::Pair { key, value }) => {
                        let (path, cid) = star::record(key, value).unwrap();
                        copy.records.insert(path.to_string(), cid.to_string());
                    }
                    Some(Item::End) | None => break,
                }
            }
        }
        reader.finish().unwrap();
        (copy, meta.unwrap())
    }

    /// The hash that a commit of a repo with these records has, as a commit
    /// says it in JSON.
    pub fn data(&self) -> Value {
        let mut hash = SetHash::empty();
        for (path, cid) in &self.records {
            hash.add(path, &Cid::parse(cid).unwrap()).unwrap();
        }
        json!({"$bytes": base64(&hash.data()).trim_end_matches('=')})
    }
}

/// What a MAC covers of a commit, put together from the commit as an answer
/// has it.
pub fn commit_header(commit: &Value) -> String {
    let text = |name: &str| commit[name].as_str().unwrap().to_owned();
    // The answer's base64 has no padding and the header's has one sign of it,
    // for 32 bytes.
    let data = commit["data"]["$bytes"].as_str().unwrap();
    format!(
        "ver={}, repo=\"{}\", space=\"{}\", rev=\"{}\", data=:{data}=:",
        commit["ver"],
        text("repo"),
        text("space"),
        text("rev")
    )
}
