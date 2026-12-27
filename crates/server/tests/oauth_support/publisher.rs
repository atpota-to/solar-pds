//! Someone who publishes permission sets and types of space, somewhere else:
//! a DID with its document, a repo with a signed commit and a tree, and the
//! proof of a record that their server would give. The tests of permission
//! sets build what a server has to believe with this, and then every part of
//! it wrong.
//!
//! It is taken in by the tests over connections, and by the server's own.

// Each that takes this in is a program of its own, and none uses all of it.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde_json::{Value, json};
use solarpds_drisl::{Cid, Encoder, from_json, sha256, varint};
use solarpds_mst::{MemoryStore, Recorder, Tree};
use solarpds_repo::{Commit, Curve, SigningKey, write_block};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;

/// The collection sets are kept in.
pub const COLLECTION: &str = "com.atproto.lexicon.schema";

/// A publisher.
#[derive(Clone)]
pub struct Publisher {
    /// Who they are.
    pub did: String,
    /// The key that signs their repo.
    pub key: SigningKey,
    /// The name of the server their repo is on.
    pub host: String,
    /// Their records by path, as they are stored.
    records: BTreeMap<String, Vec<u8>>,
}

/// A proof, still in pieces.
#[derive(Clone)]
pub struct Proof {
    /// What the file says it is of: the commit, unless a test changes it.
    pub roots: Vec<Cid>,
    /// The commit, then the nodes of the tree from its root down, then the
    /// record if there is one.
    pub blocks: Vec<(Cid, Vec<u8>)>,
}

impl Proof {
    /// The proof as the file it is sent as.
    pub fn car(&self) -> Vec<u8> {
        let mut header = Vec::new();
        let mut e = Encoder::new(&mut header);
        e.map(2).text("roots").array(self.roots.len());
        for root in &self.roots {
            e.cid(root);
        }
        e.text("version").int(1);
        let mut out = Vec::new();
        varint::write(header.len() as u64, &mut out);
        out.extend_from_slice(&header);
        for (cid, bytes) in &self.blocks {
            assert!(write_block(&mut out, cid, bytes));
        }
        out
    }
}

/// JSON as a record is stored.
pub fn stored(record: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    let record = from_json(record.to_string().as_bytes()).unwrap();
    assert!(record.encode(&mut out));
    out
}

/// The document of a set that gives these permissions.
pub fn set(nsid: &str, permissions: Value) -> Value {
    json!({
        "$type": COLLECTION,
        "lexicon": 1,
        "id": nsid,
        "defs": {"main": {
            "type": "permission-set",
            "title": "Some of it",
            "permissions": permissions,
        }},
    })
}

/// The document of a type of space for these collections.
pub fn space_type(nsid: &str, title: &str, collections: Value) -> Value {
    json!({
        "$type": COLLECTION,
        "lexicon": 1,
        "id": nsid,
        "defs": {"main": {
            "type": "space",
            "key": "any",
            "title": title,
            "collections": collections,
        }},
    })
}

/// A permission to write to these collections.
pub fn repo(collections: &[&str]) -> Value {
    json!({"type": "permission", "resource": "repo", "collection": collections})
}

/// The name whose TXT record says who publishes `nsid`.
pub fn dns_name(nsid: &str) -> String {
    let mut parts: Vec<&str> = nsid.split('.').collect();
    parts.pop();
    parts.push("_lexicon");
    parts.reverse();
    parts.join(".")
}

impl Publisher {
    /// Someone with this DID, whose repo is on this host and has a hundred
    /// other records in it, so that its tree is more than one node.
    pub fn new(did: &str, host: &str) -> Publisher {
        let key = SigningKey::from_bytes(Curve::K256, &sha256(did.as_bytes())).unwrap();
        let mut publisher = Publisher {
            did: did.into(),
            key,
            host: host.into(),
            records: BTreeMap::new(),
        };
        for n in 0..100 {
            let post = json!({"$type": "app.bsky.feed.post", "text": n.to_string()});
            publisher.put(&format!("app.bsky.feed.post/{n}"), stored(&post));
        }
        publisher
    }

    /// Puts bytes in their repo, whatever they are.
    pub fn put(&mut self, path: &str, record: Vec<u8>) {
        self.records.insert(path.into(), record);
    }

    /// Publishes a set that gives these permissions.
    pub fn publish(&mut self, nsid: &str, permissions: Value) {
        let record = stored(&set(nsid, permissions));
        self.put(&format!("{COLLECTION}/{nsid}"), record);
    }

    /// Publishes a type of space for these collections.
    pub fn publish_type(&mut self, nsid: &str, title: &str, collections: Value) {
        let record = stored(&space_type(nsid, title, collections));
        self.put(&format!("{COLLECTION}/{nsid}"), record);
    }

    /// Their server's answer to `com.atproto.sync.getRecord` for a set.
    pub fn proof(&self, nsid: &str) -> Proof {
        let mut nodes = MemoryStore::new();
        let mut tree = Tree::empty();
        for (path, record) in &self.records {
            let cid = Cid::of_drisl(record);
            tree.insert(&mut nodes, path.as_bytes(), cid).unwrap();
        }
        let tree = tree.flush().unwrap();
        for (cid, bytes) in tree.added {
            nodes.put(cid, bytes);
        }
        self.proof_over(nsid, &tree.root, &nodes)
    }

    /// The same, over a tree that somebody else made.
    pub fn proof_over(&self, nsid: &str, root: &Cid, nodes: &MemoryStore) -> Proof {
        let path = format!("{COLLECTION}/{nsid}");
        let mut on_the_way = Recorder::new(nodes.clone());
        let found = solarpds_mst::get(&mut on_the_way, root, path.as_bytes()).unwrap();
        let commit = self.commit(root);
        let mut blocks = vec![commit.clone()];
        for cid in on_the_way.seen() {
            blocks.push((*cid, nodes.bytes(cid).unwrap().to_vec()));
        }
        if let Some(cid) = found {
            blocks.push((cid, self.records[&path].clone()));
        }
        Proof {
            roots: vec![commit.0],
            blocks,
        }
    }

    /// Their commit of a tree, signed.
    pub fn commit(&self, tree: &Cid) -> (Cid, Vec<u8>) {
        let rev = Tid::from_parts(1_760_000_000_000_000, 1).unwrap();
        let commit = Commit::sign(&self.did, rev, *tree, None, &self.key);
        let mut bytes = Vec::new();
        commit.encode(&mut bytes);
        (Cid::of_drisl(&bytes), bytes)
    }

    /// Their DID's document.
    pub fn document(&self) -> Value {
        json!({
            "id": self.did,
            "verificationMethod": [{
                "id": format!("{}#atproto", self.did),
                "type": "Multikey",
                "controller": self.did,
                "publicKeyMultibase": self.key.public().to_multikey(),
            }],
            "service": [{
                "id": "#atproto_pds",
                "type": "AtprotoPersonalDataServer",
                "serviceEndpoint": format!("https://{}", self.host),
            }],
        })
    }

    /// Where that is.
    pub fn document_url(&self) -> String {
        match self.did.strip_prefix("did:web:") {
            Some(host) => format!("https://{host}/.well-known/did.json"),
            None => format!("https://plc.directory/{}", self.did),
        }
    }

    /// Where their server gives the proof of a set.
    pub fn proof_url(&self, nsid: &str) -> String {
        format!(
            "https://{}/xrpc/com.atproto.sync.getRecord?did={}&collection={COLLECTION}&rkey={nsid}",
            self.host, self.did
        )
    }

    /// All that has to be asked for to read a set of theirs, in the order it
    /// is asked for, and what the answer is to each.
    pub fn answers(&self, nsid: &str) -> [(String, Vec<u8>); 3] {
        [
            (dns_name(nsid), format!("did={}", self.did).into_bytes()),
            (self.document_url(), self.document().to_string().into()),
            (self.proof_url(nsid), self.proof(nsid).car()),
        ]
    }
}
