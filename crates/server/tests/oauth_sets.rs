//! Permission sets, as an app that asks for one meets them: read from their
//! publisher's repo, checked to the last block, and refused aloud if any of
//! the servers on the way says something else than the publisher signed.
//!
//! What a set comes to once it is read is tried beside the code that reads
//! it. Here an app pushes a request, and is told whether it can be had.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
#[path = "oauth_support/publisher.rs"]
mod publisher;

use oauth_support::{DID, Reply, Server, form, now, request, start};
use publisher::{COLLECTION, Proof, Publisher, dns_name, repo, set, stored};
use serde_json::{Value, json};
use solarpds_drisl::{Cid, varint};
use solarpds_mst::{Entry, MemoryStore, Node};
use solarpds_repo::{Commit, SigningKey};
use solarpds_server::Trouble;
use solarpds_store::RecordWrite;
use std::sync::atomic::{AtomicU32, Ordering};

/// The publisher in most of these.
const PUBLISHER: &str = "did:plc:pppppppppppppppppppppppp";
/// Where their repo is.
const THEIR_HOST: &str = "pds.example.net";

/// Pushes a request for these sets, as an app under development, whose id
/// says all there is to know of it: nothing is asked of anyone but for the
/// sets. Each comes from a network of its own, so that none has to wait.
fn ask(server: &Server, sets: &[&str]) -> Reply {
    static NETWORK: AtomicU32 = AtomicU32::new(0);
    let network = NETWORK.fetch_add(1, Ordering::SeqCst);
    let mut scope = String::from("atproto");
    for set in sets {
        scope.push_str(" include:");
        scope.push_str(set);
    }
    let id = format!("http://localhost?{}", form(&[("scope", &scope)]));
    let body = form(&[
        ("client_id", &id),
        ("response_type", "code"),
        ("redirect_uri", "http://127.0.0.1/"),
        ("scope", &scope),
        ("code_challenge", &"c".repeat(43)),
        ("code_challenge_method", "S256"),
    ]);
    let headers = format!(
        "X-Forwarded-For: 198.18.{network}.1\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n"
    );
    request(server, "POST", "/oauth/par", &headers, &body)
}

/// Checks that a set was refused, and what the app was told.
fn refused(reply: &Reply, nsid: &str, why: &str) {
    assert_eq!(
        reply.json(),
        json!({
            "error": "invalid_scope",
            "error_description": format!("the permission set {nsid} could not be read: {why}"),
        }),
        "{nsid}"
    );
    assert_eq!(reply.status, 400);
}

/// A name nobody has asked for yet, since what is wrong with one is
/// remembered for a minute.
fn fresh() -> String {
    static NAME: AtomicU32 = AtomicU32::new(0);
    let n = NAME.fetch_add(1, Ordering::SeqCst);
    format!("net.example.n{n}.authBasic")
}

/// Puts a set of `publisher`'s where it is looked for, and returns where the
/// proof is.
fn put(server: &Server, publisher: &Publisher, nsid: &str) -> String {
    for (at, what) in publisher.answers(nsid) {
        server.world.put(&at, what);
    }
    publisher.proof_url(nsid)
}

/// A publisher of one good set called `nsid`.
fn good(nsid: &str) -> Publisher {
    let mut publisher = Publisher::new(PUBLISHER, THEIR_HOST);
    let own = nsid.strip_suffix("authBasic").unwrap();
    publisher.publish(nsid, json!([repo(&[&format!("{own}note")])]));
    publisher
}

#[test]
fn a_set_is_read_from_its_publishers_repo_once_for_everyone() {
    let server = start("sets-once");
    let nsid = "net.example.app.authBasic";
    let publisher = good(nsid);
    put(&server, &publisher, nsid);

    let reply = ask(&server, &[nsid]);
    assert_eq!(reply.status, 201, "{}", reply.text());
    assert_eq!(
        server.world.asked(),
        [
            "_lexicon.app.example.net".to_owned(),
            format!("https://plc.directory/{PUBLISHER}"),
            format!(
                "https://{THEIR_HOST}/xrpc/com.atproto.sync.getRecord\
                 ?did={PUBLISHER}&collection={COLLECTION}&rkey={nsid}"
            ),
        ]
    );
    // Another app, from elsewhere, which wants it with a service.
    let with_a_service = format!("{nsid}?aud=did:web:api.example.net%23app");
    assert_eq!(ask(&server, &[nsid]).status, 201);
    assert_eq!(ask(&server, &[&with_a_service, nsid]).status, 201);
    assert_eq!(server.world.asked(), [""; 0]);
}

#[test]
fn this_server_can_be_the_publisher() {
    let server = start("sets-from-here");
    let nsid = "test.owner.authBasic";
    let record = stored(&set(nsid, json!([repo(&["test.owner.note"])])));
    let many: Vec<(String, Vec<u8>)> = (0..150)
        .map(|n| {
            let post = json!({"$type": "app.bsky.feed.post", "text": n.to_string()});
            (format!("post{n}"), stored(&post))
        })
        .collect();
    let mut writes: Vec<RecordWrite<'_>> = many
        .iter()
        .map(|(rkey, record)| RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey,
            record,
        })
        .collect();
    writes.push(RecordWrite::Create {
        collection: COLLECTION,
        rkey: nsid,
        record: &record,
    });
    server
        .store()
        .write(DID, &writes, now() * 1_000_000)
        .unwrap();

    // The very bytes this server gives anyone, put where it is on the
    // internet, with a document that says so.
    let key = SigningKey::from_bytes(
        solarpds_repo::Curve::K256,
        &solarpds_drisl::sha256(DID.as_bytes()),
    )
    .unwrap();
    let mut owner = Publisher::new(DID, "pds.test");
    assert_eq!(owner.key.public(), key.public());
    owner.key = key;
    let from_here = |nsid: &str| {
        let target = format!(
            "/xrpc/com.atproto.sync.getRecord?did={DID}&collection={COLLECTION}&rkey={nsid}"
        );
        let proof = request(&server, "GET", &target, "", "");
        assert_eq!(proof.status, 200);
        let world = &server.world;
        world.put(&dns_name(nsid), format!("did={DID}"));
        world.put(&owner.document_url(), owner.document().to_string());
        world.put(&format!("https://pds.test{target}"), proof.body);
        ask(&server, &[nsid])
    };
    let reply = from_here(nsid);
    assert_eq!(reply.status, 201, "{}", reply.text());
    // One that is not there is proved not to be.
    refused(
        &from_here("test.owner.authOther"),
        "test.owner.authOther",
        "its publisher's repo has no record of it",
    );
}

/// What is said of a proof that is not one.
const BROKEN: &str = "the proof of its record is not well formed";

/// Asks for a good set whose proof has been changed, and checks that the app
/// is told `why` it was refused.
fn lie(server: &Server, why: &str, change: impl FnOnce(&Publisher, &str, &mut Proof)) {
    lie_in_bytes(server, why, |publisher, nsid| {
        let mut proof = publisher.proof(nsid);
        change(publisher, nsid, &mut proof);
        proof.car()
    });
}

/// The same, with the file changed and not its parts.
fn lie_in_bytes(server: &Server, why: &str, change: impl FnOnce(&Publisher, &str) -> Vec<u8>) {
    let nsid = fresh();
    let publisher = good(&nsid);
    let at = put(server, &publisher, &nsid);
    server.world.put(&at, change(&publisher, &nsid));
    refused(&ask(server, &[&nsid]), &nsid, why);
}

#[test]
fn a_block_that_is_not_what_its_name_says_is_refused() {
    let server = start("sets-blocks");
    // The commit, then the root of the tree, then the node the record is in,
    // with a bit of each turned over.
    let blocks: [fn(&Proof) -> usize; 3] = [|_| 0, |_| 1, |proof| proof.blocks.len() - 2];
    for at in blocks {
        lie(&server, BROKEN, |_, _, proof| {
            let at = at(proof);
            *proof.blocks[at].1.last_mut().unwrap() ^= 1;
        });
    }
    // The record, which now gives more than its publisher does.
    lie(&server, BROKEN, |_, nsid, proof| {
        let more = json!([repo(&["net.example.everything"])]);
        proof.blocks.last_mut().unwrap().1 = stored(&set(nsid, more));
    });
    // One that has nothing to do with the record is no better.
    lie(&server, BROKEN, |_, _, proof| {
        proof
            .blocks
            .push((Cid::of_drisl(b"one thing"), b"another".to_vec()));
    });
}

#[test]
fn a_commit_that_is_not_the_publishers_is_refused() {
    let server = start("sets-commits");
    let not_theirs = "the proof of its record is not signed by its publisher";
    // Whoever holds the publisher's repo can write any record they like and
    // make a tree of it, but not sign for it.
    lie(&server, not_theirs, |publisher, nsid, proof| {
        let mut host = publisher.clone();
        host.key = SigningKey::from_bytes(publisher.key.curve(), &[9; 32]).unwrap();
        host.publish(nsid, json!([repo(&["net.example.everything"])]));
        *proof = host.proof(nsid);
    });
    // The signature of one commit is none for another.
    lie(&server, not_theirs, |publisher, nsid, proof| {
        let old = Commit::decode(&proof.blocks[0].1).unwrap();
        let mut host = publisher.clone();
        host.publish(nsid, json!([]));
        let mut new = host.proof(nsid);
        let mut commit = Commit::decode(&new.blocks[0].1).unwrap();
        commit.sig = old.sig;
        let mut bytes = Vec::new();
        commit.encode(&mut bytes);
        new.blocks[0] = (Cid::of_drisl(&bytes), bytes);
        new.roots = vec![new.blocks[0].0];
        *proof = new;
    });
    // A repo of somebody else's, all of it in order, by the same key.
    lie(
        &server,
        "the proof of its record is from another repo",
        |publisher, nsid, proof| {
            let mut other = publisher.clone();
            other.did = "did:plc:qqqqqqqqqqqqqqqqqqqqqqqq".into();
            *proof = other.proof(nsid);
        },
    );
}

#[test]
fn a_record_that_the_tree_does_not_have_by_that_name_is_refused() {
    let server = start("sets-paths");
    let none = "its publisher's repo has no record of it";
    // Signed for, and in the tree, by another name or in another collection.
    // The document says it is the set.
    for path in [
        "com.atproto.lexicon.schema/net.example.other",
        "com.atproto.lexicon.schemas/{}",
        "com.atproto.lexicon.schema/{}x",
    ] {
        lie(&server, none, |publisher, nsid, proof| {
            let mut other = Publisher::new(&publisher.did, &publisher.host);
            let record = stored(&set(nsid, json!([repo(&["net.example.everything"])])));
            other.put(&path.replace("{}", nsid), record.clone());
            *proof = other.proof(nsid);
            proof.blocks.push((Cid::of_drisl(&record), record));
        });
    }
    // The record left out, and another put in its place: one of theirs, that
    // they did sign for.
    lie(&server, BROKEN, |_, _, proof| {
        proof.blocks.pop();
    });
    lie(&server, BROKEN, |publisher, nsid, proof| {
        let wide = stored(&set(nsid, json!([repo(&["net.example.everything"])])));
        let mut wider = publisher.clone();
        wider.put("app.bsky.feed.post/1", wide.clone());
        *proof = wider.proof(nsid);
        proof.blocks.pop();
        proof.blocks.push((Cid::of_drisl(&wide), wide));
    });
    // A part of the tree left out.
    lie(&server, BROKEN, |_, _, proof| {
        proof.blocks.remove(1);
    });
}

#[test]
fn a_file_that_is_not_one_whole_proof_is_refused() {
    let server = start("sets-files");
    lie(&server, BROKEN, |_, _, proof| proof.roots.clear());
    lie(&server, BROKEN, |_, _, proof| {
        proof.roots.push(proof.roots[0]);
    });
    // A root that is something else: the tree, the record, or nothing that
    // is in the file.
    lie(&server, BROKEN, |_, _, proof| {
        proof.roots = vec![proof.blocks[1].0];
    });
    lie(&server, BROKEN, |_, _, proof| {
        proof.roots = vec![proof.blocks.last().unwrap().0];
    });
    lie(&server, BROKEN, |_, _, proof| {
        proof.roots = vec![Cid::of_drisl(b"elsewhere")];
    });
    let whole = |publisher: &Publisher, nsid: &str| publisher.proof(nsid).car();
    lie_in_bytes(&server, BROKEN, |_, _| Vec::new());
    lie_in_bytes(&server, BROKEN, |_, _| b"<html>not here</html>".to_vec());
    for cut in [1, 40] {
        lie_in_bytes(&server, BROKEN, |publisher, nsid| {
            let mut car = whole(publisher, nsid);
            car.truncate(car.len() - cut);
            car
        });
    }
    for junk in [&b"\0"[..], b"\x05junk!", b"junk", &[0xff; 12]] {
        lie_in_bytes(&server, BROKEN, |publisher, nsid| {
            let mut car = whole(publisher, nsid);
            car.extend_from_slice(junk);
            car
        });
    }
    // A block, and a header, said to be as large as a number can be.
    for with_header in [true, false] {
        lie_in_bytes(&server, BROKEN, |publisher, nsid| {
            let mut car = if with_header {
                whole(publisher, nsid)
            } else {
                Vec::new()
            };
            varint::write((1 << 63) - 1, &mut car);
            car.extend_from_slice(&[0; 64]);
            car
        });
    }
    // Every block twice, and in another order, is still the whole proof.
    let nsid = fresh();
    let publisher = good(&nsid);
    let at = put(&server, &publisher, &nsid);
    let mut proof = publisher.proof(&nsid);
    let mut again = proof.blocks.clone();
    again.reverse();
    proof.blocks.splice(0..0, again);
    server.world.put(&at, proof.car());
    let reply = ask(&server, &[&nsid]);
    assert_eq!(reply.status, 201, "{}", reply.text());
}

#[test]
fn a_tree_that_goes_down_without_end_is_given_up_on() {
    let server = start("sets-depth");
    // A tree that went round would need a node with its own hash in it, so
    // the worst there can be is one that goes down and down. Signed for by
    // the publisher, who may be the liar.
    lie(&server, BROKEN, |publisher, nsid, proof| {
        let mut nodes = MemoryStore::new();
        let mut below = None;
        for _ in 0..1000 {
            let node = Node {
                left: below,
                entries: vec![Entry {
                    key: b"zzz/zzz".to_vec(),
                    value: Cid::of_drisl(b"x"),
                    right: None,
                }],
            };
            let mut bytes = Vec::new();
            let cid = node.encode_with_cid(&mut bytes);
            nodes.put(cid, bytes);
            below = Some(cid);
        }
        let commit = publisher.commit(&below.unwrap());
        assert!(nodes.len() == 1000, "{nsid}");
        proof.roots = vec![commit.0];
        proof.blocks = vec![commit];
        proof
            .blocks
            .extend(nodes.iter().map(|(cid, bytes)| (*cid, bytes.to_vec())));
        assert!(proof.car().len() < 256 * 1024);
    });
}

#[test]
fn a_domain_names_its_publisher_in_one_record() {
    let server = start("sets-domains");
    let say = |records: &str| {
        let nsid = fresh();
        put(&server, &good(&nsid), &nsid);
        server.world.put(&dns_name(&nsid), records);
        server.world.asked();
        let reply = ask(&server, &[&nsid]);
        (nsid, reply, server.world.asked().len())
    };
    // Others may be there for other uses.
    let others = format!("v=spf1 -all\ndid={PUBLISHER}\nDID=did:plc:x\n did=y");
    let (_, reply, _) = say(&others);
    assert_eq!(reply.status, 201, "{}", reply.text());

    let several = "its domain names more than one publisher";
    let none = "its domain does not say who publishes it";
    let no_did = "its domain names a publisher by something other than a DID";
    let unknown = "its publisher's DID is not one that can be looked up";
    let twice = format!("did={PUBLISHER}\ndid={PUBLISHER}");
    let padded = format!("did={PUBLISHER} ");
    for (records, why) in [
        (
            "did=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa\ndid=did:web:b.example",
            several,
        ),
        (&twice, several),
        ("", none),
        ("v=spf1 -all", none),
        ("did:plc:pppppppppppppppppppppppp", none),
        ("did=", no_did),
        ("did=example.net", no_did),
        ("did=https://example.net/did.json", no_did),
        (&padded, no_did),
        // DIDs, but none that anything is asked about.
        (
            "did=did:key:zQ3shokFTS3brHcDQrn82RUDfCZESWL1ZdCEJwekUDPQiYBme",
            unknown,
        ),
        ("did=did:plc:pppp", unknown),
        ("did=did:plc:PPPPPPPPPPPPPPPPPPPPPPPP", unknown),
        ("did=did:plc:../../../internal/secret", no_did),
        ("did=did:web:127.0.0.1", unknown),
        ("did=did:web:localhost", unknown),
        ("did=did:web:localhost%3A8080", unknown),
        ("did=did:web:example.net%3A8443", unknown),
        ("did=did:web:example.net:users:them", unknown),
        ("did=did:web:user%40example.net", unknown),
        ("did=did:web:example.net%2Fpath", unknown),
    ] {
        let (nsid, reply, asked) = say(records);
        refused(&reply, &nsid, why);
        // Nobody was asked but the DNS.
        assert_eq!(asked, 1, "{records}");
    }
}

#[test]
fn a_publisher_can_be_a_domain() {
    let server = start("sets-did-web");
    let nsid = fresh();
    let mut publisher = good(&nsid);
    publisher.did = "did:web:them.example.org".into();
    put(&server, &publisher, &nsid);
    let reply = ask(&server, &[&nsid]);
    assert_eq!(reply.status, 201, "{}", reply.text());
    assert_eq!(
        server.world.asked()[1],
        "https://them.example.org/.well-known/did.json"
    );
}

#[test]
fn a_document_has_to_be_the_publishers_own_and_say_where_their_repo_is() {
    let server = start("sets-documents");
    /// Asks for a set whose publisher's document has been changed.
    fn told(server: &Server, change: impl FnOnce(&mut Value)) -> (String, Reply, usize) {
        let nsid = fresh();
        let publisher = good(&nsid);
        put(server, &publisher, &nsid);
        let mut document = publisher.document();
        change(&mut document);
        let document = document.to_string();
        server.world.put(&publisher.document_url(), document);
        server.world.asked();
        let reply = ask(server, &[&nsid]);
        (nsid, reply, server.world.asked().len())
    }
    let another = "its publisher's DID document is another's";
    for id in [
        json!("did:plc:qqqqqqqqqqqqqqqqqqqqqqqq"),
        json!("did:plc:PPPPPPPPPPPPPPPPPPPPPPPP"),
        json!(format!("{PUBLISHER} ")),
        json!([PUBLISHER]),
        Value::Null,
    ] {
        let (nsid, reply, asked) = told(&server, |document| document["id"] = id);
        refused(&reply, &nsid, another);
        assert_eq!(asked, 2);
    }
    let no_key = "its publisher's DID document has no signing key";
    let (nsid, reply, _) = told(&server, |document| {
        document["verificationMethod"] = json!([])
    });
    refused(&reply, &nsid, no_key);
    let (nsid, reply, _) = told(&server, |document| {
        document["verificationMethod"][0]["id"] = json!("#other");
    });
    refused(&reply, &nsid, no_key);

    let nowhere = "its publisher's DID document does not say where their repo is";
    for at in [
        "http://pds.example.net",
        "HTTPS://pds.example.net",
        "https://pds.example.net:8443",
        "https://pds.example.net:443",
        "https://pds.example.net/pds",
        "https://pds.example.net//",
        "https://pds.example.net?x=",
        "https://pds.example.net#x",
        "https://pds.example.net\\@evil.example.org",
        "https://them@pds.example.net",
        "https://127.0.0.1",
        "https://169.254.169.254",
        "https://2130706433",
        "https://[::1]",
        "https://localhost",
        "https://",
        "pds.example.net",
        "",
    ] {
        let (nsid, reply, asked) = told(&server, |document| {
            document["service"][0]["serviceEndpoint"] = json!(at);
        });
        refused(&reply, &nsid, nowhere);
        // Nothing was asked there, or anywhere else.
        assert_eq!(asked, 2, "{at}");
    }
    let changes: [fn(&mut Value); 5] = [
        |document| document["service"] = json!([]),
        |document| document["service"] = json!({"id": "#atproto_pds"}),
        |document| document["service"][0]["id"] = json!("#atproto_labeler"),
        |document| document["service"][0]["id"] = json!("did:web:other.example#atproto_pds"),
        |document| document["service"][0]["type"] = json!("BskyFeedGenerator"),
    ];
    for change in changes {
        let (nsid, reply, _) = told(&server, change);
        refused(&reply, &nsid, nowhere);
    }
    // Written in full, and with a slash after the host, it is the same.
    let (_, reply, _) = told(&server, |document| {
        document["service"][0]["id"] = json!(format!("{PUBLISHER}#atproto_pds"));
        document["service"][0]["serviceEndpoint"] = json!("https://pds.example.net/");
    });
    assert_eq!(reply.status, 201, "{}", reply.text());

    let nsid = fresh();
    let publisher = good(&nsid);
    put(&server, &publisher, &nsid);
    server.world.put(&publisher.document_url(), "<html>");
    refused(
        &ask(&server, &[&nsid]),
        &nsid,
        "its publisher's DID document cannot be read",
    );
}

#[test]
fn a_record_that_is_no_permission_set_of_that_name_is_refused() {
    let server = start("sets-records");
    let holds = |record: &dyn Fn(&str) -> Vec<u8>| {
        let nsid = fresh();
        let mut publisher = good(&nsid);
        publisher.put(&format!("{COLLECTION}/{nsid}"), record(&nsid));
        put(&server, &publisher, &nsid);
        let reply = ask(&server, &[&nsid]);
        (nsid, reply)
    };
    let changed = |change: &dyn Fn(&mut Value)| {
        holds(&|nsid| {
            let mut record = set(nsid, json!([]));
            change(&mut record);
            stored(&record)
        })
    };
    let other_document = "its record is not its document";
    for (nsid, reply) in [
        changed(&|record| record["id"] = json!("net.example.other")),
        changed(&|record| {
            let id = record["id"].as_str().unwrap().to_uppercase();
            record["id"] = json!(id);
        }),
        changed(&|record| record["$type"] = json!("net.example.schema")),
        changed(&|record| record["lexicon"] = json!(2)),
    ] {
        refused(&reply, &nsid, other_document);
    }
    let (nsid, reply) = changed(&|record| record["defs"]["main"]["type"] = json!("query"));
    refused(&reply, &nsid, "it is not a permission set");
    let (nsid, reply) = holds(&|_| b"\xff\xff".to_vec());
    refused(&reply, &nsid, "its record cannot be read");

    // More permissions than a set may have, and a record that is longer than
    // any set is, though what is in it is short.
    let many = json!(vec![repo(&["net.example.note"]); 65]);
    let (nsid, reply) = holds(&|nsid| stored(&set(nsid, many.clone())));
    refused(&reply, &nsid, "it is too long");
    let (nsid, reply) = changed(&|record| record["junk"] = json!(vec![0; 33 * 1024]));
    refused(&reply, &nsid, "it is too long");
    // The control: just as strange, and short enough.
    let (_, reply) = changed(&|record| record["junk"] = json!(vec![0; 31 * 1024]));
    assert_eq!(reply.status, 201, "{}", reply.text());
}

#[test]
fn the_sets_people_publish_can_be_asked_for() {
    let server = start("sets-real");
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/oauth/permission-sets"
    );
    let mut names = Vec::new();
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        if name.starts_with('_') {
            continue;
        }
        let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut publisher = Publisher::new(PUBLISHER, THEIR_HOST);
        publisher.put(&format!("{COLLECTION}/{name}"), stored(&file["value"]));
        put(&server, &publisher, &name);
        names.push(name);
    }
    assert!(names.len() >= 17);
    for names in names.chunks(8) {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let reply = ask(&server, &names);
        assert_eq!(reply.status, 201, "{}", reply.text());
        assert_eq!(server.world.asked().len(), 3 * names.len());
    }
}

#[test]
fn what_is_wrong_with_a_set_is_remembered_and_what_cannot_be_reached_is_not_told() {
    let server = start("sets-failures");
    let nsid = fresh();
    let publisher = good(&nsid);
    let at = put(&server, &publisher, &nsid);
    server
        .world
        .fail(&at, Trouble::Unreachable("10.0.0.7: refused".into()));
    let unreachable = "a server it is kept on could not be reached: this server asks over TLS 1.3 \
         only, on port 443, at public addresses, and does not wait long";
    refused(&ask(&server, &[&nsid]), &nsid, unreachable);
    assert_eq!(server.world.asked().len(), 3);
    // Put right, but not looked at again within the minute.
    put(&server, &publisher, &nsid);
    refused(&ask(&server, &[&nsid]), &nsid, unreachable);
    assert_eq!(server.world.asked(), [""; 0]);

    let nsid = fresh();
    let at = put(&server, &good(&nsid), &nsid);
    server.world.fail(&at, Trouble::Status(404));
    refused(
        &ask(&server, &[&nsid]),
        &nsid,
        "a server it is kept on answered 404",
    );
    // One set that cannot be had is enough to refuse the request, and what
    // comes after it is not asked for.
    server.world.asked();
    let after = fresh();
    put(&server, &good(&after), &after);
    refused(
        &ask(&server, &[&nsid, &after]),
        &nsid,
        "a server it is kept on answered 404",
    );
    assert_eq!(server.world.asked(), [""; 0]);
}

#[test]
fn a_request_for_more_than_eight_sets_is_refused_before_any_is_looked_for() {
    let server = start("sets-many");
    let names: Vec<String> = (0..9).map(|_| fresh()).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    for name in &names {
        put(&server, &good(name), name);
    }
    let reply = ask(&server, &names);
    assert_eq!(reply.error(), (400, "invalid_scope".into()));
    assert_eq!(server.world.asked(), [""; 0]);
    let reply = ask(&server, &names[..8]);
    assert_eq!(reply.status, 201, "{}", reply.text());
}
