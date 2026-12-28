//! Who may ask what of this server, for every method that it has and every way of being
//! signed in, over real connections. Then what a door lets through, one thing at a time.

use super::{KINDS, TABLE, asking};
use crate::identity::Settling;
use crate::oauth::hold;
// `known` looks for it beside itself, as in the store's tests.
use crate::oauth_support::common;
use crate::oauth_support::{Client, Reply, TempDir, claims, now, read_reply};
use crate::respond::procedure::{PROCEDURES, SIGNED_IN, turn_to_read};
use crate::respond::{App, Body, QUERIES, Response};
use crate::space::{METHODS, Notifier, Office};
use crate::space_support::mover::{self, META};
use crate::space_support::{
    Over, Person, Server, World, by_members, patience, send, start, start_with,
};
use crate::{Config, Limits};
use serde_json::{Value as Json, json};
use solarpds_drisl::Cid;
use solarpds_drisl::Value;
use solarpds_repo::token;
use solarpds_store::{By, DOOR_BYTES, Destination, Door, PowerState, Seen, Store, Terms};
use solarpds_testkit::plc::{Directory, How};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An account whose identity is at the strict PLC directory.
#[path = "../../store/tests/common/did.rs"]
pub(super) mod known;

/// The server that all of them are at.
const HOST: &str = "pds.test";
/// The server that a door out leads to.
const THERE: &str = "did:web:new.test";
const CREATE: &str = "com.atproto.server.createAccount";
const UPLOAD: &str = "com.atproto.repo.uploadBlob";
const IMPORT: &str = "com.atproto.repo.importRepo";
const JSON: &str = "Content-Type: application/json\r\n";
const HOUR: u64 = 3_600_000_000;

fn micros() -> u64 {
    now() * 1_000_000
}

/// What a door in is for.
fn inwards() -> Terms {
    Terms {
        to: None,
        handle: Some("me.example.com".into()),
        directory: "http://127.0.0.1:1".into(),
        recovery_keys: Vec::new(),
        drop_keys: Vec::new(),
        leave_missing_blobs: false,
        replace_posts: false,
        most: DOOR_BYTES,
    }
}

/// And one out.
fn outwards() -> Terms {
    Terms {
        to: Some(Destination {
            address: "https://new.test".into(),
            in_did: "https://new.test".into(),
            server: THERE.into(),
        }),
        ..inwards()
    }
}

/// What the directory would say of somebody.
fn seen(person: &Person) -> Seen {
    let document = solarpds_drisl::from_json(person.document().to_string().as_bytes()).unwrap();
    let server = format!("https://{}", person.host);
    Seen::of_document(&document, Some(&server), Some(&person.handle)).unwrap()
}

/// Opens a door for somebody, or changes the one there is, and gives the pass if there is
/// a new one.
fn open_as(store: &Store, person: &Person, terms: &Terms, new_pass: bool) -> Option<String> {
    let before = store.before(&person.did).unwrap();
    store
        .open_door(&before, &seen(person), terms, None, new_pass, micros())
        .unwrap()
        .1
}

fn open(server: &Server, person: &Person, terms: &Terms) -> String {
    open_as(&server.store(), person, terms, false).unwrap()
}

fn close(server: &Server, person: &Person) {
    let store = server.store();
    let before = store.before(&person.did).unwrap();
    store.close_door(&before, false).unwrap();
}

fn door(server: &Server, person: &Person) -> Option<Box<Door>> {
    server.store().door(&person.did, micros()).unwrap()
}

/// Has the row of somebody's door say another time, as if that had gone by.
fn set_time(server: &Server, person: &Person, name: &str, micros: u64) {
    let db = rusqlite::Connection::open(&server.path).unwrap();
    db.busy_timeout(Duration::from_secs(20)).unwrap();
    let row = format!("door:{}", person.did);
    let kept: Vec<u8> = db
        .query_row("SELECT value FROM secret WHERE name = ?1", [&row], |row| {
            row.get(0)
        })
        .unwrap();
    let Value::Map(mut map) = Value::decode(&kept).unwrap() else {
        panic!("not a map");
    };
    let micros = i64::try_from(micros).unwrap();
    map.insert(name.into(), Value::Int(micros));
    let mut bytes = Vec::new();
    assert!(Value::Map(map).encode(&mut bytes));
    db.execute("UPDATE secret SET value = ?1 WHERE name = ?2", (bytes, row))
        .unwrap();
}

/// The two tokens of a session.
#[derive(Clone)]
struct Pair {
    access: String,
    refresh: String,
}

fn pair(reply: &Reply) -> Pair {
    assert_eq!(reply.status, 200, "{}", reply.text());
    let text = |name: &str| reply.json()[name].as_str().unwrap().to_owned();
    Pair {
        access: text("accessJwt"),
        refresh: text("refreshJwt"),
    }
}

fn bearer(token: &str) -> String {
    format!("Authorization: Bearer {token}\r\n")
}

fn sign_in(server: &Server, who: &str, password: &str) -> Reply {
    let body = json!({"identifier": who, "password": password}).to_string();
    server.ask("POST", "com.atproto.server.createSession", JSON, &body)
}

/// A session at the door of somebody.
fn enter(server: &Server, person: &Person, terms: &Terms) -> Pair {
    let pass = open(server, person, terms);
    pair(&sign_in(server, &person.did, &pass))
}

/// Every method that this server answers, and whether it is asked with `GET`.
fn methods() -> Vec<(&'static str, bool)> {
    let mut all: Vec<(&str, bool)> = Vec::new();
    all.extend(QUERIES.iter().map(|(name, _)| (*name, true)));
    all.extend(SIGNED_IN.iter().map(|(name, _)| (*name, true)));
    all.extend(PROCEDURES.iter().map(|(name, ..)| (*name, false)));
    all.extend(METHODS.iter().map(|(name, method)| (*name, method.reads)));
    let of_moves = TABLE.iter().filter_map(|line| Some((line.name, line.own?)));
    all.extend(of_moves.map(|(name, (takes, _))| (name, takes == super::Takes::Nothing)));
    // The one that is a WebSocket, asked as if it were none.
    all.push(("com.atproto.sync.subscribeRepos", true));
    all
}

/// Asks with nothing but the head, and says that there is a body. The answer is the last
/// one: a server that asks for the body gets two bytes. Gives whether it did ask.
fn ask(server: &Server, reads: bool, name: &str, headers: &str) -> (bool, Reply) {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    let (method, body) = if reads {
        ("GET", "")
    } else {
        (
            "POST",
            "Content-Type: application/json\r\nContent-Length: 2\r\nExpect: 100-continue\r\n",
        )
    };
    write!(
        stream,
        "{method} /xrpc/{name} HTTP/1.1\r\nHost: {HOST}\r\n{headers}{body}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut reply = read_reply(&mut stream, false);
    let is_asked = reply.status == 100;
    if is_asked {
        stream.write_all(b"{}").unwrap();
        reply = read_reply(&mut stream, false);
    }
    (is_asked, reply)
}

/// What an answer comes to, as one letter.
fn letter(is_asked: bool, reply: &Reply) -> char {
    let (status, error) = reply.error();
    let refused = match (status, error.as_str()) {
        (403, "Forbidden") => 'F',
        (400, "InvalidToken") => 'T',
        (401, _) => 'A',
        (501, "MethodNotImplemented") => '5',
        _ => return '+',
    };
    if is_asked {
        return 'b';
    }
    assert_eq!(
        reply.header("access-control-allow-origin"),
        Some("*"),
        "{}",
        reply.text()
    );
    refused
}

/// Who may ask what. A `+` is that they are let in, whatever comes of it with nothing in
/// the request. The others are refusals: `A` asks for a token (401), `T` says that this is
/// not a good one, `F` that a move does not go that far (403), and `5` what is done at the
/// machine instead, as if there were no such method: no door is ever told that. None of
/// these reads anything of a body first. A `b` is a refusal that goes by what the body was.
///
/// By column: nobody, an app password, one with privileges, an app with OAuth, a door in
/// for an account that is not active yet, one for an account that is, one for an account
/// that has been for more than an hour, a door out, one that has been closed, and one that
/// is over.
///
/// A method that is new has to be placed here, and what a move may ask of it thought about.
const PLACED: &str = "\
++++++++++ _health
++++++++++ _status
A++++FF+TT app.bsky.actor.getPreferences
A++++FFFTT app.bsky.actor.putPreferences
A+++FFFFTT app.bsky.feed.getTimeline
5555+FF+TT com.atproto.identity.getRecommendedDidCredentials
5555FFF+TT com.atproto.identity.requestPlcOperationSignature
++++++++++ com.atproto.identity.resolveHandle
5555FFFbTT com.atproto.identity.signPlcOperation
5555+++FTT com.atproto.identity.submitPlcOperation
ATT+FFFFTT com.atproto.memberspace.listMembers
ATT+FFFFTT com.atproto.memberspace.putMembers
ATT+FFFFTT com.atproto.memberspace.removeMembers
A+++FFFFTT com.atproto.repo.applyWrites
A+++FFFFTT com.atproto.repo.createRecord
A+++FFFFTT com.atproto.repo.deleteRecord
++++++++++ com.atproto.repo.describeRepo
++++++++++ com.atproto.repo.getRecord
5555+FFFTT com.atproto.repo.importRepo
5555+++FTT com.atproto.repo.listMissingBlobs
++++++++++ com.atproto.repo.listRecords
A+++FFFFTT com.atproto.repo.putRecord
A++++bbFTT com.atproto.repo.uploadBlob
5555+++FTT com.atproto.server.activateAccount
5555++++TT com.atproto.server.checkAccountStatus
++++++++++ com.atproto.server.createAccount
5555FFFFTT com.atproto.server.createAppPassword
++++++++++ com.atproto.server.createSession
5555FFF+TT com.atproto.server.deactivateAccount
5555FFFFTT com.atproto.server.deleteAccount
A++F++++TT com.atproto.server.deleteSession
++++++++++ com.atproto.server.describeServer
A+++FFF+TT com.atproto.server.getServiceAuth
A+++++++TT com.atproto.server.getSession
A++FFFFFTT com.atproto.server.listAppPasswords
A++F++++TT com.atproto.server.refreshSession
A++FFFFFTT com.atproto.server.revokeAppPassword
ATT+FFFFTT com.atproto.space.applyWrites
++++++++++ com.atproto.space.authorizeSpaceSync
ATT+FFFFTT com.atproto.space.clearRecords
ATT+FFFFTT com.atproto.space.createRecord
ATT+FFFFTT com.atproto.space.createSpace
ATT+FFFFTT com.atproto.space.deleteRecord
ATT+FFFFTT com.atproto.space.deleteSpace
ATT+++FFTT com.atproto.space.exportSpaceMeta
ATT+FFFFTT com.atproto.space.getBlob
ATT+FFFFTT com.atproto.space.getDelegationToken
ATT+++FFTT com.atproto.space.getLatestCommit
ATT+FFFFTT com.atproto.space.getRecord
ATT+++FFTT com.atproto.space.getRepo
ATT+FFFFTT com.atproto.space.getSpace
ATT++FFFTT com.atproto.space.importRepo
ATT++FFFTT com.atproto.space.importSpaceMeta
ATT+FFFFTT com.atproto.space.listBlobs
ATT+FFFFTT com.atproto.space.listRecords
ATT+FFFFTT com.atproto.space.listRepoOps
ATT+++FFTT com.atproto.space.listSpaces
ATTAFFFFTT com.atproto.space.listWriters
5555FFFFTT com.atproto.space.nothingOfTheKind
bTTbFFFFTT com.atproto.space.notifyCredentialsRevoked
bTTbFFFFTT com.atproto.space.notifyRepoUpdate
ATT+FFFFTT com.atproto.space.putRecord
ATT+FFFFTT com.atproto.space.removeWriter
ATT+FFFFTT com.atproto.space.updateSpace
++++++++TT com.atproto.sync.getBlob
++++++++TT com.atproto.sync.getLatestCommit
++++++++TT com.atproto.sync.getRecord
++++++++TT com.atproto.sync.getRepo
++++++++++ com.atproto.sync.getRepoStatus
++++++++TT com.atproto.sync.listBlobs
++++++++++ com.atproto.sync.listRepos
++++++++++ com.atproto.sync.subscribeRepos
";

#[test]
fn every_method_is_open_to_those_it_is_for_and_to_nobody_else() {
    let [owner, coming, here, later, going, closed, over] = [
        "owner", "coming", "here", "later", "going", "closed", "over",
    ]
    .map(|name| Person::new(name, HOST));
    let world = World::new();
    let everybody = [&owner, &coming, &here, &later, &going, &closed, &over];
    let nowhere = "http://127.0.0.1:1".to_owned();
    let appview = [("did:web:api.bsky.app#bsky_appview", nowhere)];
    let server = start_with(&world, HOST, &everybody, Limits::default(), &appview);
    server.deactivate(&coming);

    let account = server.account(&owner);
    let password = |name: &str, privileged| {
        let store = server.store();
        let made = store.create_app_password(&account, name, privileged, micros());
        pair(&sign_in(&server, &owner.did, &made.unwrap()))
    };
    let passwords = [password("plain", false), password("privileged", true)];
    let app = Client::public(7);
    let scope = "atproto transition:generic space:com.example.room?authority=*&collection=*";
    let session = server.sign_in(&owner, &app, scope);

    let comer = enter(&server, &coming, &inwards());
    let doors = [
        comer.clone(),
        enter(&server, &here, &inwards()),
        enter(&server, &later, &inwards()),
        enter(&server, &going, &outwards()),
        enter(&server, &closed, &inwards()),
        enter(&server, &over, &inwards()),
    ];
    set_time(&server, &later, "active", micros() - HOUR - HOUR / 60);
    close(&server, &closed);
    set_time(&server, &over, "end", micros() - HOUR);

    let mut all: BTreeSet<(&str, bool)> = methods().into_iter().collect();
    // What an account's own server is asked and this one is not, and what is passed on.
    all.insert(("com.atproto.server.deleteAccount", false));
    all.insert(("com.atproto.server.createAppPassword", false));
    all.insert(("com.atproto.space.nothingOfTheKind", true));
    all.insert(("app.bsky.feed.getTimeline", true));
    let mut found = String::new();
    for (name, reads) in all {
        let is_for_refresh = [
            "com.atproto.server.refreshSession",
            "com.atproto.server.deleteSession",
        ]
        .contains(&name);
        let token = |pair: &Pair| {
            bearer(if is_for_refresh {
                &pair.refresh
            } else {
                &pair.access
            })
        };
        let mut row = String::new();
        let mut add = |(is_asked, reply): (bool, Reply)| row.push(letter(is_asked, &reply));
        add(ask(&server, reads, name, ""));
        for pair in &passwords {
            add(ask(&server, reads, name, &token(pair)));
        }
        let url = format!("https://{HOST}/xrpc/{name}");
        let with_app = || {
            let method = if reads { "GET" } else { "POST" };
            let proof = app.proof(method, &url, Some(&session.access), json!({}));
            let access = &session.access;
            let headers = format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n");
            let (is_asked, reply) = ask(&server, reads, name, &headers);
            (is_asked, app.heed(reply))
        };
        let mut answer = with_app();
        if answer.1.error().1 == "use_dpop_nonce" {
            answer = with_app();
        }
        add(answer);
        for pair in &doors {
            add(ask(&server, reads, name, &token(pair)));
        }
        writeln!(found, "{row} {name}").unwrap();
    }
    assert!(found == PLACED, "it is so:\n{found}");
}

/// Begins a request with a body of so many bytes, and sends this much of it.
fn begin(server: &Server, name: &str, token: &str, length: usize, sent: &[u8]) -> TcpStream {
    let kind = match name {
        UPLOAD => "image/png",
        META => "application/vnd.dasl.star",
        _ => "application/json",
    };
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    write!(
        stream,
        "POST /xrpc/{name} HTTP/1.1\r\nHost: {HOST}\r\n{}Content-Type: {kind}\r\n\
         Content-Length: {length}\r\nExpect: 100-continue\r\n\r\n",
        bearer(token)
    )
    .unwrap();
    let reply = read_reply(&mut stream, false);
    assert_eq!(reply.status, 100, "{}", reply.text());
    stream.write_all(sent).unwrap();
    stream
}

fn finish(mut stream: TcpStream, rest: &[u8]) -> Reply {
    // A refusal can come before all of it has gone.
    let _ = stream.write_all(rest);
    read_reply(&mut stream, false)
}

fn upload(server: &Server, token: &str, blob: &[u8]) -> Reply {
    finish(begin(server, UPLOAD, token, blob.len(), blob), b"")
}

fn get(server: &Server, target: &str, token: &str) -> Reply {
    server.ask("GET", target, &bearer(token), "")
}

fn post(server: &Server, name: &str, token: &str, body: &Json) -> Reply {
    let headers = format!("{JSON}{}", bearer(token));
    server.ask("POST", name, &headers, &body.to_string())
}

fn is_error(reply: &Reply, status: u16, name: &str) {
    assert_eq!(reply.error(), (status, name.to_owned()), "{}", reply.text());
}

/// A server with one account that comes in, inactive so far, and one that lives there.
fn with_two() -> (Server, Person, Person) {
    let (ann, bob) = (Person::new("ann", HOST), Person::new("bob", HOST));
    let server = start(&World::new(), HOST, &[&ann, &bob]);
    server.deactivate(&ann);
    (server, ann, bob)
}

#[test]
fn a_door_that_closes_in_the_middle_of_a_body_lets_nothing_of_it_in() {
    let (server, ann, _) = with_two();
    let space = ann.space("den");
    let archive = mover::kept(&space, &by_members(false, false), &[], &[]);
    let preferences = br#"{"preferences":[]}"#;
    let cases: [(&str, &[u8]); 3] = [
        (UPLOAD, b"the bytes of a picture"),
        ("app.bsky.actor.putPreferences", preferences),
        (META, &archive),
    ];
    for (name, body) in cases {
        let pair = enter(&server, &ann, &inwards());
        let (first, rest) = body.split_at(body.len() / 2);
        let stream = begin(&server, name, &pair.access, body.len(), first);
        close(&server, &ann);
        let reply = finish(stream, rest);
        is_error(&reply, 400, "InvalidToken");
    }
    let blob = Cid::of_raw(cases[0].1);
    let account = server.account(&ann);
    let store = server.store();
    assert!(store.blob(&account, &blob).unwrap().is_none());
    assert!(server.world.asked().is_empty());

    // Nor does another door for the same account take what was begun at the first.
    let first = enter(&server, &ann, &inwards());
    let stream = begin(&server, UPLOAD, &first.access, 8, b"half");
    close(&server, &ann);
    let second = enter(&server, &ann, &inwards());
    is_error(&finish(stream, b"half"), 400, "InvalidToken");
    assert_eq!(upload(&server, &second.access, b"halfhalf").status, 200);
}

/// A repo may take days to come. One that comes slowly is nothing to whoever brings another.
#[test]
fn a_repo_that_is_still_coming_keeps_no_other_out() {
    let (server, ann, bob) = with_two();
    server.deactivate(&bob);
    let slow = enter(&server, &ann, &inwards());
    let _slow = begin(&server, IMPORT, &slow.access, 1_000_000_000, b"a little");
    let other = enter(&server, &bob, &inwards());
    let other = finish(begin(&server, IMPORT, &other.access, 4, b"junk"), b"");
    is_error(&other, 400, "InvalidRequest");
}

/// Whoever closes a door has ended what is on its way through it, and does not wait for its end.
#[test]
fn a_repo_is_read_no_further_once_its_door_is_closed() {
    let (server, ann, _) = with_two();
    let pair = enter(&server, &ann, &inwards());
    let stream = begin(&server, IMPORT, &pair.access, 1_000_000_000, b"a little");
    close(&server, &ann);
    is_error(&finish(stream, &[0; 12_000_000]), 400, "InvalidToken");
}

/// What a tool sends of a repo is written down as it comes, so it counts also if the rest
/// never does.
#[test]
fn a_repo_that_is_cut_off_counts_at_its_door() {
    let (server, ann, _) = with_two();
    let pair = enter(&server, &ann, &inwards());
    let stream = begin(&server, IMPORT, &pair.access, 1_000_000, &[0; 50_000]);
    drop(stream);
    for _ in 0..500 {
        if door(&server, &ann).unwrap().taken == 50_000 {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{:?}", door(&server, &ann));
}

#[test]
fn what_an_account_may_have_no_more_once_it_is_active_is_refused_at_the_end_of_a_body() {
    let (server, ann, _) = with_two();
    let pair = enter(&server, &ann, &inwards());
    let body = br#"{"preferences":[]}"#;
    let name = "app.bsky.actor.putPreferences";
    let stream = begin(&server, name, &pair.access, body.len(), &body[..5]);
    server.store().activate(&ann.did, micros()).unwrap();
    is_error(&finish(stream, &body[5..]), 403, "Forbidden");
}

#[test]
fn a_pass_does_nothing_at_another_door() {
    let (server, ann, bob) = with_two();
    let (to_ann, to_bob) = (
        open(&server, &ann, &inwards()),
        open(&server, &bob, &outwards()),
    );
    let unknown = sign_in(&server, &ann.did, "abcdef-abcdef-abcdef-abcdef");
    is_error(&unknown, 401, "AuthenticationRequired");
    for (who, pass) in [(&ann, &to_bob), (&bob, &to_ann)] {
        for name in [&who.did, &who.handle] {
            let refused = sign_in(&server, name, pass);
            assert_eq!(refused.status, 401);
            assert_eq!(refused.text(), unknown.text(), "it says which is wrong");
        }
    }
    // Nobody has been in, so whoever lives here can still write.
    assert!(door(&server, &bob).unwrap().signed_in.is_none());
    assert!(
        server
            .store()
            .no_writes(&bob.did, micros())
            .unwrap()
            .is_none()
    );

    // By the DID and by the handle, each at its own.
    for (who, pass) in [(&ann, &to_ann), (&bob, &to_bob)] {
        for name in [&who.did, &who.handle] {
            assert_eq!(sign_in(&server, name, pass).status, 200);
        }
    }
    let ann_in = pair(&sign_in(&server, &ann.did, &to_ann));
    let bob_out = pair(&sign_in(&server, &bob.did, &to_bob));
    // What the one has here is not for the other, whatever is asked for.
    let of_ann = format!("com.atproto.sync.getLatestCommit?did={}", ann.did);
    let stranger = server.ask("GET", &of_ann, "", "");
    is_error(&stranger, 400, "RepoDeactivated");
    is_error(
        &get(&server, &of_ann, &bob_out.access),
        400,
        "RepoDeactivated",
    );
    assert_ne!(
        get(&server, &of_ann, &ann_in.access).error().1,
        "RepoDeactivated"
    );

    // Closed and opened again, neither the pass nor the tokens are good any more.
    close(&server, &ann);
    let again = open(&server, &ann, &inwards());
    assert_eq!(sign_in(&server, &ann.did, &to_ann).status, 401);
    let name = "com.atproto.server.getSession";
    is_error(&get(&server, name, &ann_in.access), 400, "InvalidToken");
    let refresh = "com.atproto.server.refreshSession";
    let refused = post(&server, refresh, &ann_in.refresh, &json!({}));
    is_error(&refused, 400, "InvalidToken");
    // The same way for one that is opened the other way round.
    server.store().activate(&ann.did, micros()).unwrap();
    close(&server, &ann);
    let out = open(&server, &ann, &outwards());
    assert_eq!(sign_in(&server, &ann.did, &again).status, 401);
    assert_eq!(sign_in(&server, &ann.did, &out).status, 200);
}

#[test]
fn a_new_pass_ends_the_old_one_and_the_door_goes_on() {
    let (server, ann, _) = with_two();
    let old = open(&server, &ann, &inwards());
    let session = pair(&sign_in(&server, &ann.did, &old));
    let new = open_as(&server.store(), &ann, &inwards(), true).unwrap();
    assert_eq!(sign_in(&server, &ann.did, &old).status, 401);
    assert_eq!(sign_in(&server, &ann.did, &new).status, 200);
    let name = "com.atproto.server.getSession";
    assert_eq!(get(&server, name, &session.access).status, 200);
}

#[test]
fn a_session_says_who_it_is_and_lasts_as_long_as_the_door() {
    let (server, ann, bob) = with_two();
    let pass = open(&server, &ann, &inwards());
    let signed_in = sign_in(&server, &ann.did, &pass);
    let session = signed_in.json();
    assert_eq!(session["did"], json!(ann.did));
    assert_eq!(session["active"], json!(false));
    assert_eq!(session["status"], json!("deactivated"));
    let tokens = pair(&signed_in);
    let end = door(&server, &ann).unwrap().end / 1_000_000;
    for token in [&tokens.access, &tokens.refresh] {
        assert_eq!(claims(token)["exp"], json!(end));
        assert_eq!(claims(token)["way"], json!("in"));
    }
    // One is not good for the other, and there is no end to what a refresh token does.
    let name = "com.atproto.server.getSession";
    is_error(&get(&server, name, &tokens.refresh), 400, "InvalidToken");
    let refresh = "com.atproto.server.refreshSession";
    let refused = post(&server, refresh, &tokens.access, &json!({}));
    is_error(&refused, 400, "InvalidToken");
    for _ in 0..2 {
        let again = pair(&post(&server, refresh, &tokens.refresh, &json!({})));
        assert_eq!(get(&server, name, &again.access).status, 200);
    }
    // Signing out ends nothing: the same tool comes back with the same tokens.
    let out = "com.atproto.server.deleteSession";
    assert_eq!(post(&server, out, &tokens.refresh, &json!({})).status, 200);
    assert_eq!(get(&server, name, &tokens.access).status, 200);
    let _ = bob;
}

#[test]
fn a_document_that_names_another_server_is_not_given_with_a_session() {
    let (server, ann, bob) = with_two();
    let store = server.store();
    let mut away = ann.document();
    away["service"][0]["serviceEndpoint"] = json!("https://old.test");
    let away = solarpds_drisl::from_json(away.to_string().as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(away.encode(&mut bytes));
    let handle = Some(ann.handle.as_str());
    store
        .set_identity(&ann.did, handle, &bytes, micros())
        .unwrap();
    let pass = open(&server, &ann, &inwards());
    let signed_in = sign_in(&server, &ann.did, &pass).json();
    assert_eq!(signed_in["didDoc"], Json::Null);
    let access = signed_in["accessJwt"].as_str().unwrap();
    let asked = get(&server, "com.atproto.server.getSession", access).json();
    assert_eq!(asked["didDoc"], Json::Null);
    assert_eq!(asked["did"], json!(ann.did));

    let pass = open(&server, &bob, &inwards());
    let signed_in = sign_in(&server, &bob.did, &pass).json();
    assert_eq!(signed_in["didDoc"]["id"], json!(bob.did));
}

/// A token of the kind given out at a door, with these claims changed.
fn made(server: &Server, kind: &str, secret: &str, like: &str, change: Json) -> String {
    let mut all = claims(like);
    for (name, value) in change.as_object().unwrap() {
        all[name] = value.clone();
    }
    let secret = server.store().secret(secret).unwrap();
    token::sign(kind, all.to_string().as_bytes(), &secret).unwrap()
}

#[test]
fn no_check_takes_another_kind_of_token_for_one_of_a_door() {
    let (server, ann, bob) = with_two();
    let tokens = enter(&server, &ann, &inwards());
    let name = "com.atproto.server.getSession";
    let with = |kind: &str, secret: &str, change: Json| {
        let token = made(&server, kind, secret, &tokens.access, change);
        get(&server, name, &token)
    };
    let [access, refresh] = KINDS;
    assert_eq!(with(access, "moving", json!({})).status, 200);
    // The words and the secrets of the other kinds.
    for kind in [refresh, "at+jwt", "refresh+jwt", "JWT", ""] {
        is_error(&with(kind, "moving", json!({})), 400, "InvalidToken");
    }
    for secret in ["session", "oauth"] {
        for kind in [access, "at+jwt"] {
            let refused = with(kind, secret, json!({}));
            assert!([400, 401].contains(&refused.status), "{}", refused.text());
        }
    }
    let other = enter(&server, &bob, &outwards());
    for change in [
        json!({"aud": "did:web:other.test"}),
        json!({"aud": null}),
        json!({"way": "out"}),
        json!({"way": "through"}),
        json!({"way": null}),
        json!({"door": claims(&other.access)["door"]}),
        json!({"door": "AAAA"}),
        json!({"door": null}),
        json!({"sub": bob.did}),
        json!({"sub": "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"}),
        json!({"sub": null}),
    ] {
        let refused = with(access, "moving", change.clone());
        assert_eq!(refused.error().1, "InvalidToken", "{change}");
    }
    // Nor is one of a door's a service token, for this server or in a space.
    let notify = "com.atproto.space.notifyRepoUpdate";
    let refused = post(&server, notify, &tokens.access, &json!({}));
    is_error(&refused, 403, "Forbidden");
    // Put as an app puts its own, it is none.
    let headers = format!("Authorization: DPoP {}\r\n", tokens.access);
    assert_eq!(server.ask("GET", name, &headers, "").status, 401);
}

#[test]
fn two_requests_of_a_door_are_answered_at_once_and_a_third_is_asked_to_wait() {
    let (server, ann, bob) = with_two();
    let tokens = enter(&server, &ann, &inwards());
    let other = enter(&server, &bob, &outwards());
    let name = "com.atproto.server.getSession";
    let one = begin(&server, UPLOAD, &tokens.access, 6, b"one");
    let two = begin(&server, UPLOAD, &tokens.access, 6, b"two");
    let refused = get(&server, name, &tokens.access);
    is_error(&refused, 503, "ServiceUnavailable");
    let wait: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=5).contains(&wait));
    // Only this door has to wait.
    assert_eq!(get(&server, name, &other.access).status, 200);
    assert_eq!(finish(one, b"one").status, 200);
    // One that has gone in the middle leaves its turn too.
    let _three = begin(&server, UPLOAD, &tokens.access, 6, b"three");
    drop(two);
    assert!(gets_a_turn(&server, &tokens));
}

/// Whether a session gets a turn within some seconds.
fn gets_a_turn(server: &Server, tokens: &Pair) -> bool {
    (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        let session = get(server, "com.atproto.server.getSession", &tokens.access);
        session.status == 200
    })
}

#[test]
fn nothing_is_written_to_an_account_once_somebody_is_at_its_door_out() {
    let bob = Person::new("bob", HOST);
    let server = start(&World::new(), HOST, &[&bob]);
    let app = server.app_password(&bob);
    let write = || {
        let record = json!({"$type": "com.example.note", "text": "a note"});
        let body = json!({"repo": bob.did, "collection": "com.example.note", "record": record});
        let headers = format!("{JSON}{app}");
        let name = "com.atproto.repo.createRecord";
        server.ask("POST", name, &headers, &body.to_string())
    };
    let pass = open(&server, &bob, &outwards());
    assert_eq!(write().status, 200, "opening it stops nothing");
    assert_eq!(sign_in(&server, &bob.did, &pass).status, 200);
    let refused = write();
    is_error(&refused, 503, "ServiceUnavailable");
    assert!(refused.text().contains("copied to another server"));
    // It can last until the door is over, but the owner can close it at any time.
    assert_eq!(refused.header("retry-after"), Some("3600"));
    // What else writes says the same.
    let body = json!({"preferences": []}).to_string();
    let put = "app.bsky.actor.putPreferences";
    let refused = server.ask("POST", put, &format!("{JSON}{app}"), &body);
    is_error(&refused, 503, "ServiceUnavailable");
    assert!(refused.header("retry-after").is_some());
    close(&server, &bob);
    assert_eq!(write().status, 200);
}

#[test]
fn a_door_out_gives_a_token_to_make_the_account_where_it_leads_and_no_other() {
    let bob = Person::new("bob", HOST);
    let server = start(&World::new(), HOST, &[&bob]);
    let app = server.app_password(&bob);
    let tokens = enter(&server, &bob, &outwards());
    let name = "com.atproto.server.getServiceAuth";
    let ask = |query: &str| get(&server, &format!("{name}?{query}"), &tokens.access);
    let at = |secs: u64| now() + secs;

    let given = ask(&format!("aud={THERE}&lxm={CREATE}"));
    assert_eq!(given.status, 200, "{}", given.text());
    let said = claims(given.json()["token"].as_str().unwrap());
    assert_eq!(said["iss"], json!(bob.did));
    assert_eq!(said["aud"], json!(THERE));
    assert_eq!(said["lxm"], json!(CREATE));
    assert_eq!(
        ask(&format!("aud={THERE}&lxm={CREATE}&exp={}", at(290))).status,
        200
    );
    let long = ask(&format!("aud={THERE}&lxm={CREATE}&exp={}", at(400)));
    is_error(&long, 400, "BadExpiration");
    for query in [
        format!("aud=did:web:other.test&lxm={CREATE}"),
        format!("aud=did:web:{HOST}&lxm={CREATE}"),
        format!("aud={THERE}%23atproto_pds&lxm={CREATE}"),
        format!("aud={THERE}"),
        format!("aud={THERE}&lxm=com.atproto.repo.uploadBlob"),
        format!("aud={THERE}&lxm=com.atproto.server.createaccount"),
        format!("aud={THERE}&lxm=com.atproto.server.deleteAccount"),
    ] {
        is_error(&ask(&query), 403, "Forbidden");
    }

    // No app gets it, however it is written.
    close(&server, &bob);
    let client = Client::public(9);
    let scope = "atproto transition:generic rpc:*?aud=*";
    let session = server.sign_in(&bob, &client, scope);
    for lxm in [
        CREATE,
        "com.atproto.server.createaccount",
        "COM.atproto.server.createAccount",
    ] {
        let target = format!("{name}?aud={THERE}&lxm={lxm}");
        for refused in [server.ask("GET", &target, &app, ""), session.get(&target)] {
            is_error(&refused, 400, "InvalidRequest");
            assert!(refused.text().contains("solarpds move-out"), "{lxm}");
        }
    }
}

#[test]
fn an_active_account_takes_only_the_blobs_that_its_records_name() {
    let (server, ann, bob) = with_two();
    let blob = b"a picture that did not come along";
    let cid = Cid::of_raw(blob);
    let record = json!({
        "$type": "com.example.note",
        "picture": {
            "$type": "blob",
            "ref": {"$link": cid.to_string()},
            "mimeType": "image/png",
            "size": blob.len(),
        },
    });
    // As a move leaves it that goes without a blob: named, and not here.
    let app = server.app_password(&bob);
    assert_eq!(
        server
            .ask(
                "POST",
                UPLOAD,
                &format!("{app}Content-Type: image/png\r\n"),
                std::str::from_utf8(blob).unwrap()
            )
            .status,
        200
    );
    let body = json!({"repo": bob.did, "collection": "com.example.note", "record": record});
    let create = "com.atproto.repo.createRecord";
    let made = server.ask("POST", create, &format!("{JSON}{app}"), &body.to_string());
    assert_eq!(made.status, 200, "{}", made.text());
    let store = server.store();
    let account = store.account(&bob.did).unwrap().unwrap();
    let there = store.blob(&account, &cid).unwrap().unwrap();
    std::fs::remove_file(there.path).unwrap();

    let tokens = enter(&server, &bob, &inwards());
    is_error(
        &upload(&server, &tokens.access, b"another"),
        403,
        "Forbidden",
    );
    let taken = upload(&server, &tokens.access, blob);
    assert_eq!(taken.status, 200, "{}", taken.text());
    let counted = door(&server, &bob).unwrap().taken;
    assert_eq!(counted, 4096, "the refused one was counted");

    // One that is not active yet takes all, up to what the door takes. A file of a few bytes
    // has no less of the disk than one of four KiB.
    let small = Terms {
        most: 8200,
        ..inwards()
    };
    let tokens = enter(&server, &ann, &small);
    assert_eq!(upload(&server, &tokens.access, b"123456").status, 200);
    is_error(
        &upload(&server, &tokens.access, &[1; 4200]),
        413,
        "PayloadTooLarge",
    );
    assert_eq!(upload(&server, &tokens.access, b"1234").status, 200);
    assert_eq!(door(&server, &ann).unwrap().taken, 8192);
    // What is here already takes no more room, and a tool that is run again brings it again.
    assert_eq!(upload(&server, &tokens.access, b"123456").status, 200);
    assert_eq!(door(&server, &ann).unwrap().taken, 8192);
    // An archive of a space counts as well.
    let archive = mover::kept(&ann.space("den"), &by_members(false, false), &[], &[]);
    let stream = begin(&server, META, &tokens.access, archive.len(), &archive);
    is_error(&finish(stream, b""), 413, "PayloadTooLarge");
}

/// Records may name any number of files that nobody has seen, and a tool that brings one repo
/// may ask how it stands as often as it likes.
#[test]
fn whoever_asks_how_a_move_stands_keeps_nobody_waiting() {
    let (server, ann, _) = with_two();
    let tokens = enter(&server, &ann, &inwards());
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let named = 1_000_000;
    db.execute(
        "INSERT INTO record_blob (account, cid, collection, rkey, mime)
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
         SELECT (SELECT id FROM account WHERE did = ?2),
                unhex('01551220' || printf('%064x', i)), 'com.example.note', 'one', '*/*' FROM n",
        (named, &ann.did),
    )
    .unwrap();
    // The longest anybody waited, and how long the status took.
    let once = || {
        let is_done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let status = scope.spawn(|| {
                let _over = Over(&is_done);
                let began = Instant::now();
                let status = get(
                    &server,
                    "com.atproto.server.checkAccountStatus",
                    &tokens.access,
                );
                (status, began.elapsed())
            });
            let mut longest = Duration::ZERO;
            while !is_done.load(Ordering::SeqCst) {
                let began = Instant::now();
                let latest = server.ask("GET", "com.atproto.sync.listRepos", "", "");
                assert_eq!(latest.status, 200, "{}", latest.text());
                longest = longest.max(began.elapsed());
            }
            let (status, took) = status.join().unwrap();
            assert_eq!(status.status, 200, "{}", status.text());
            assert_eq!(status.json()["expectedBlobs"], json!(named));
            assert_eq!(status.json()["importedBlobs"], json!(0));
            (longest, took)
        })
    };
    // SQLite has one lock for all the files a program opens and closes, every read goes past it,
    // and the servers of the other tests are in this program: while one of them has a large file
    // closed on a busy disk, an answer here is late. A server that counts with its store in hand
    // is late each time, so this gets a few tries.
    let mut last = (Duration::ZERO, Duration::ZERO);
    let holds = (0..4).any(|_| {
        last = once();
        last.0 < last.1 / 2
    });
    assert!(holds, "{:?} of {:?}", last.0, last.1);
}

/// A tool brings a file and asks one thing after another meanwhile, each on a connection of
/// its own, as soon as it has the answer to the one before.
#[test]
fn whoever_asks_one_thing_after_another_is_never_asked_to_wait() {
    let (server, ann, _) = with_two();
    let tokens = enter(&server, &ann, &inwards());
    let _file = begin(&server, UPLOAD, &tokens.access, 6, b"one");
    for _ in 0..200 {
        let session = get(&server, "com.atproto.server.getSession", &tokens.access);
        assert_eq!(session.status, 200, "{}", session.text());
        let spaces = get(&server, "com.atproto.space.listSpaces", &tokens.access);
        assert_eq!(spaces.status, 200, "{}", spaces.text());
    }
}

/// The same two, and so many connections at once.
fn with_places(places: usize) -> (Server, Person, Person) {
    let (ann, bob) = (Person::new("ann", HOST), Person::new("bob", HOST));
    let limits = Limits {
        max_connections: places,
        ..Limits::default()
    };
    let server = start_with(&World::new(), HOST, &[&ann, &bob], limits, &[]);
    server.deactivate(&ann);
    (server, ann, bob)
}

/// Whether a connection has been ended from the other side.
fn is_ended(stream: &mut TcpStream) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    match stream.read(&mut [0; 64]) {
        Ok(n) => n == 0,
        Err(e) => e.kind() == std::io::ErrorKind::ConnectionReset,
    }
}

/// Whoever knows that a door is open can send words without a pass, and take their time.
#[test]
fn strangers_at_an_open_door_do_not_take_every_place() {
    let places = 4;
    let (server, ann, bob) = with_places(places);
    open(&server, &ann, &inwards());
    let phone = server.app_password(&bob);
    let mut strangers = Vec::new();
    for _ in 0..3 * places {
        let mut stream = TcpStream::connect(server.address).unwrap();
        write!(
            stream,
            "POST /xrpc/{CREATE} HTTP/1.1\r\nHost: {HOST}\r\n{JSON}Content-Length: 1000\r\n\r\n{{"
        )
        .unwrap();
        strangers.push(stream);
        let session = server.ask("GET", "com.atproto.server.getSession", &phone, "");
        assert_eq!(session.status, 200, "{}", session.text());
    }
    let gone = strangers
        .iter_mut()
        .filter_map(|it| is_ended(it).then_some(()));
    assert!(gone.count() >= 2 * places);
}

/// A body can be fifty times as large in memory, and strangers may bring one each on as many
/// connections as there are.
#[test]
fn what_strangers_send_to_an_open_door_is_read_one_at_a_time() {
    let (server, ann, _) = with_two();
    open(&server, &ann, &inwards());
    let body = json!({"did": ann.did, "password": "not the pass"}).to_string();
    let turn = turn_to_read();
    let mut stream = begin(&server, CREATE, "", body.len(), body.as_bytes());
    let wait = Duration::from_millis(200);
    stream.set_read_timeout(Some(wait)).unwrap();
    let early = stream.read(&mut [0; 1]);
    assert!(early.is_err(), "it was read while another one was");
    drop(turn);
    stream.set_read_timeout(Some(patience())).unwrap();
    is_error(&finish(stream, b""), 400, "InvalidPassword");
}

/// The file that a tool sends gives its place to a newcomer, as an app's does. The tool sends
/// it again.
#[test]
fn an_upload_through_a_door_gives_way_when_every_place_is_taken() {
    let (server, ann, _) = with_places(2);
    let tokens = enter(&server, &ann, &inwards());
    let mut both = [b"one", b"two"].map(|it| begin(&server, UPLOAD, &tokens.access, 6, it));
    let about = server.ask("GET", "com.atproto.server.describeServer", "", "");
    assert_eq!(about.status, 200, "{}", about.text());
    let ended = both.iter_mut().filter_map(|it| is_ended(it).then_some(()));
    assert_eq!(ended.count(), 1);
    assert_eq!(upload(&server, &tokens.access, b"three").status, 200);
}

/// A long answer takes as long as whoever asked for it reads, and so long it has its turn.
#[test]
fn an_answer_that_is_not_read_keeps_its_turn_until_it_is_given_up() {
    let (server, _, bob) = with_two();
    let blob = "x".repeat(8 * 1024 * 1024);
    let phone = server.app_password(&bob);
    let headers = format!("{phone}Content-Type: image/png\r\n");
    let kept = server.ask("POST", UPLOAD, &headers, &blob);
    assert_eq!(kept.status, 200, "{}", kept.text());
    let record = json!({"$type": "com.example.note", "picture": kept.json()["blob"]});
    let body = json!({"repo": bob.did, "collection": "com.example.note", "record": record});
    let create = "com.atproto.repo.createRecord";
    let made = server.ask("POST", create, &format!("{JSON}{phone}"), &body.to_string());
    assert_eq!(made.status, 200, "{}", made.text());

    let tokens = enter(&server, &bob, &outwards());
    let cid = Cid::of_raw(blob.as_bytes());
    let unread = || {
        let mut stream = TcpStream::connect(server.address).unwrap();
        stream.set_read_timeout(Some(patience())).unwrap();
        write!(
            stream,
            "GET /xrpc/com.atproto.sync.getBlob?did={}&cid={cid} HTTP/1.1\r\nHost: {HOST}\r\n{}\r\n",
            bob.did,
            bearer(&tokens.access)
        )
        .unwrap();
        assert_eq!(read_reply(&mut stream, true).status, 200);
        stream
    };
    let both = [unread(), unread()];
    let name = "com.atproto.server.getSession";
    is_error(
        &get(&server, name, &tokens.access),
        503,
        "ServiceUnavailable",
    );
    drop(both);
    assert!(gets_a_turn(&server, &tokens));
}

/// The battery is low while a door is open: whoever has the pass hears that they are to come
/// back, before anything of theirs is read.
#[test]
fn an_account_is_not_made_while_writes_are_closed() {
    let (server, ann, _) = with_two();
    open(&server, &ann, &inwards());
    server
        .store()
        .set_power(PowerState::Asleep, None, micros())
        .unwrap();
    let (is_asked, reply) = ask(&server, false, CREATE, "");
    assert!(!is_asked);
    is_error(&reply, 503, "ServiceUnavailable");
    assert!(reply.header("retry-after").is_some());
}

/// The same if it gets low while the words come.
#[test]
fn whoever_brings_an_account_as_writes_close_hears_when_to_come_back() {
    let (server, ann, _) = with_two();
    let pass = open(&server, &ann, &inwards());
    let body = json!({"did": ann.did, "password": pass}).to_string();
    let (first, rest) = body.as_bytes().split_at(5);
    let stream = begin(&server, CREATE, "", body.len(), first);
    server
        .store()
        .set_power(PowerState::WindingDown, Some(77), micros())
        .unwrap();
    let reply = finish(stream, rest);
    is_error(&reply, 503, "ServiceUnavailable");
    assert_eq!(reply.header("retry-after"), Some("77"), "{}", reply.text());
    assert_eq!(door(&server, &ann).unwrap().signed_in, None);
}

/// Tokens are among them, and what an owner alone may read: no cache on the way keeps one.
#[test]
fn every_answer_at_a_door_is_for_whoever_asked_alone() {
    let (server, ann, _) = with_two();
    let tokens = enter(&server, &ann, &inwards());
    let of_door = bearer(&tokens.access);
    for (name, reads) in methods() {
        for headers in [of_door.as_str(), ""] {
            // Without a token only a move's own methods are asked, and a sign-in.
            if headers.is_empty() && name != CREATE {
                continue;
            }
            let (_, reply) = ask(&server, reads, name, headers);
            let said = reply.header("cache-control");
            assert_eq!(said, Some("private, no-store"), "{name}: {}", reply.text());
        }
    }
}

/// Of two requests at once, one that only wants the head of a long answer is none for as
/// long as that would take.
#[test]
fn a_turn_is_kept_for_what_is_still_to_be_read_alone() {
    let doors = Arc::new(super::Doors::new([0; 32]));
    let is_kept = |body| {
        let turn = doors.turn([1; 16]).ok();
        assert!(turn.is_some());
        let response = Response {
            status: 200,
            headers: Vec::new(),
            body,
        };
        super::while_sent(turn, &response).is_some()
    };
    assert!(!is_kept(Body::Bytes(vec![1])));
    assert!(!is_kept(Body::Length(1)));
    assert!(is_kept(Body::Blob("a-picture".into(), 1)));
}

#[test]
fn a_space_comes_in_through_a_door_and_can_be_looked_at_for_an_hour_after() {
    let (server, ann, _) = with_two();
    let space = ann.space("den");
    let tokens = enter(&server, &ann, &inwards());
    let archive = mover::kept(&space, &by_members(false, false), &[], &[]);
    let stream = begin(&server, META, &tokens.access, archive.len(), &archive);
    let taken = finish(stream, b"");
    assert_eq!(taken.status, 200, "{}", taken.text());
    let list = "com.atproto.space.listSpaces";
    let all = get(&server, list, &tokens.access);
    assert_eq!(all.status, 200, "{}", all.text());
    assert!(all.text().contains(&space), "{}", all.text());

    server.store().activate(&ann.did, micros()).unwrap();
    assert_eq!(get(&server, list, &tokens.access).status, 200);
    set_time(&server, &ann, "active", micros() - HOUR - HOUR / 60);
    is_error(&get(&server, list, &tokens.access), 403, "Forbidden");
    // And its own repo for as long as the door is there.
    let repo = format!("com.atproto.sync.getRepo?did={}", ann.did);
    assert_ne!(get(&server, &repo, &tokens.access).status, 403);
}

#[test]
fn an_account_is_made_for_nobody_without_the_pass() {
    let (server, ann, bob) = with_two();
    let new = |body: &str| server.ask("POST", CREATE, JSON, body);
    let whole = |did: &str, password: &str| {
        json!({
            "did": did,
            "handle": "me.example.com",
            "password": password,
            "inviteCode": "anything",
            "email": "me@example.com",
        })
        .to_string()
    };
    // Without a door in, nothing of a body is read, and the answer is today's.
    let refused = |headers: &str| {
        let (is_asked, reply) = ask(&server, false, CREATE, headers);
        assert!(!is_asked);
        is_error(&reply, 501, "MethodNotImplemented");
    };
    refused("");
    let out = open(&server, &bob, &outwards());
    refused("");
    // One that is over is none.
    open(&server, &ann, &inwards());
    set_time(&server, &ann, "end", micros() - 1);
    refused("");
    close(&server, &ann);

    // With one there is one answer for all that is not the pass.
    let pass = open(&server, &ann, &inwards());
    let wrong = new(&whole(&ann.did, "abcdef-abcdef-abcdef-abcdef"));
    is_error(&wrong, 400, "InvalidPassword");
    assert!(
        wrong
            .text()
            .contains("the pass that `solarpds let-in` printed")
    );
    for body in [
        whole(&ann.did, "correct horse battery staple"),
        whole(&ann.did, ""),
        whole(&bob.did, &out),
        whole(&bob.did, &pass),
        whole("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", &pass),
        whole("nonsense", &pass),
        json!({"password": pass}).to_string(),
        json!({"did": ann.did, "password": 7}).to_string(),
        json!({}).to_string(),
    ] {
        assert_eq!(new(&body).text(), wrong.text(), "{body}");
    }
    assert!(door(&server, &ann).unwrap().signed_in.is_none());
    assert!(
        door(&server, &bob).unwrap().signed_in.is_none(),
        "it was taken for a sign-in"
    );
    // The right one goes on, with nothing else looked at first.
    let gone_on = new(&json!({"did": ann.did, "password": pass}).to_string());
    assert_ne!(gone_on.text(), wrong.text());
    assert!(door(&server, &ann).unwrap().signed_in.is_some());
    // No more than a small body is read of anybody.
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    write!(
        stream,
        "POST /xrpc/{CREATE} HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 1000000\r\n\r\n"
    )
    .unwrap();
    assert_eq!(read_reply(&mut stream, false).status, 413);
}

#[test]
fn while_an_account_is_on_its_way_out_nobody_gets_a_token_in_its_name() {
    let world = known::World::new("server-leaving");
    let made = known::NOW;
    let password = world
        .store
        .create_app_password(&world.account(), "phone", true, made);
    world.open(&known::way_out());
    let code = world.store.new_door_code(&world.did, made).unwrap();

    let host = "pds.example.com";
    let config = Config {
        hostname: host.into(),
    };
    let mut app = App::new(world.another(), config).unwrap();
    app.set_service("did:web:api.bsky.app#bsky_appview", "http://127.0.0.1:1")
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || crate::serve(listener, app, Limits::default()));
    let ask = |method: &str, target: &str, headers: &str, body: &str| {
        let path = format!("/xrpc/{target}");
        send(address, host, method, &path, headers, body)
    };
    let body = json!({"identifier": world.did, "password": password.unwrap()}).to_string();
    let phone = pair(&ask(
        "POST",
        "com.atproto.server.createSession",
        JSON,
        &body,
    ));
    let phone = bearer(&phone.access);
    let token = "com.atproto.server.getServiceAuth?aud=did:web:video.test";
    let timeline = "app.bsky.feed.getTimeline";
    // One that has to be looked up first, which is not done for a name like this one.
    let elsewhere = format!("{phone}atproto-proxy: did:web:feeds.test#bsky_fg\r\n");
    let all = || {
        [(token, &phone), (timeline, &phone), (timeline, &elsewhere)]
            .map(|(it, headers)| ask("GET", it, headers, ""))
    };
    assert_eq!(all().map(|reply| reply.status), [200, 502, 503]);

    let away = world.signed(&world.ours, known::away);
    world.keep(&away, By::LetOut(&code)).unwrap();
    for refused in all() {
        is_error(&refused, 401, "AccountDeactivated");
    }
    // It can still be looked at by whoever lives here.
    let session = ask("GET", "com.atproto.server.getSession", &phone, "");
    assert_eq!(session.status, 200, "{}", session.text());
}

#[test]
fn the_directory_is_asked_once_a_minute_for_a_did_and_at_once_after_something_was_sent() {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let directory = Directory::start_with(move |_, _| {
        count.fetch_add(1, Ordering::SeqCst);
        How::Usual
    });
    let owner = known::a_key(1);
    let begin = |n: u8| {
        let (server, signing) = (known::a_key(n), known::a_key(n + 1));
        let mut ledger = directory.ledger();
        known::begin(
            &mut ledger,
            &owner,
            &server,
            "https://x.test",
            &signing,
            None,
        )
    };
    let (one, two) = (begin(10), begin(20));

    let dir = TempDir::new("moving-asking");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let config = Config {
        hostname: HOST.into(),
    };
    let mut app = App::new(store, config).unwrap();
    app.set_plc(&directory.url).unwrap();
    let app = Arc::new(Mutex::new(app));
    let memory = hold(&app).oauth().clone();
    let notifier = Notifier::with(app.clone(), memory.clone(), Box::new(|_| None));
    let office = Office::new(&app, &memory, &notifier);
    let now = Cell::new(micros());
    let ask = |did: &str, anew| {
        asking::settling(office, |it| {
            let it = Settling {
                now: &|| now.get(),
                ..*it
            };
            if anew {
                it.ask_anew();
            }
            it.seen(did).unwrap().log
        })
    };

    assert_eq!(ask(&one, false), directory.log(&one));
    assert_eq!(ask(&one, false), directory.log(&one));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    ask(&one, true);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(ask(&two, false), directory.log(&two));
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    now.set(now.get() + 59_000_000);
    ask(&two, false);
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    // Whichever way the clock goes.
    now.set(now.get() - 120_000_000);
    ask(&two, false);
    assert_eq!(asked.load(Ordering::SeqCst), 4);

    // Whoever has a pass can say again and again that something was sent.
    now.set(now.get() + 120_000_000);
    let again = |did: &str| {
        asking::settling(office, |it| {
            let it = Settling {
                now: &|| now.get(),
                ..*it
            };
            it.ask_anew();
            it.seen(did).map(drop).map_err(|why| why.to_string())
        })
    };
    let before = asked.load(Ordering::SeqCst);
    let answers: Vec<_> = (0..100).map(|_| again(&one)).collect();
    let questions = asked.load(Ordering::SeqCst) - before;
    assert!((10..=30).contains(&questions), "asked {questions} times");
    assert_eq!(answers.iter().filter(|it| it.is_ok()).count(), questions);
    assert!(answers[99].as_ref().unwrap_err().contains("in a minute"));
    // That is for those who say so, and for as long.
    again(&two).unwrap();
    now.set(now.get() + 60_000_000);
    again(&one).unwrap();

    // What does not answer is a reason to wait.
    let nowhere = "http://127.0.0.1:1";
    let failed = asking::settling(office, |it| {
        let it = Settling {
            directory: nowhere,
            ..*it
        };
        it.seen(&one).unwrap_err()
    });
    let answer = crate::respond::failed(&asking::halted(failed));
    assert_eq!(answer.status, 503);
    assert!(
        answer
            .headers
            .iter()
            .any(|(name, _)| *name == "retry-after")
    );
}

#[test]
fn what_is_asked_again_and_again_is_not_written_down_each_time() {
    let doors = super::Doors::new([0; 32]);
    let (one, two) = ([1; 16], [2; 16]);
    assert!(doors.is_news(&one, "code"));
    assert!(!doors.is_news(&one, "code"));
    // What is said of another door, or something else of this one, is not held back.
    assert!(doors.is_news(&two, "code") && doors.is_news(&one, "token"));
}

#[test]
fn nothing_is_released_that_answers_a_door_as_if_it_were_not_made() {
    for (file, text) in [
        ("coming.rs", include_str!("moving/coming.rs")),
        ("going.rs", include_str!("moving/going.rs")),
    ] {
        let left = text.matches("Err(call.not_here())").count();
        assert_eq!(left, 0, "methods that are not made yet, in {file}");
    }
}
