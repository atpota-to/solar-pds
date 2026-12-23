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
use super::space_support::syncer::{Mac, Syncer};
use super::space_support::{Person, Server, Session, put_over};
use serde_json::{Value, json};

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
    /// first, all on one page.
    pub fn records(&self) -> Vec<(String, String)> {
        let page = self.get("listRecords", &[("limit", "1000")]);
        assert_eq!(page.status, 200, "{}", page.text());
        let page = page.json();
        assert!(page.get("cursor").is_none(), "there is more than a page");
        page["records"]
            .as_array()
            .unwrap()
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
