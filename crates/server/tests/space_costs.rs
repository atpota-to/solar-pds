//! What spaces cost a server that uses them: memory, wakes, the disk and the
//! time a large repo takes. `tools/measure-spaces.sh` builds what is measured
//! and runs these, and nothing else does. What they print is the result. What
//! they hold is that everyone was told, and that nothing wakes at rest.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{NOTE, Own, note, target};
use serde_json::json;
use solarpds_server::Told;
use solarpds_space::Policy;
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::{RepoPath, SpaceRef};
use space_support::apart::{Apart, Taken};
use space_support::mover::{ALL, REPO, assert_taken, bring, bytes};
use space_support::oauth::{Client, TempDir, now, read_reply, sign, unique};
use space_support::syncer::{Mac, Syncer};
use space_support::{Ill, Person, Server, World, add, by_members, until};
use std::io::Write;
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

/// How many members of the space live elsewhere.
const MEMBERS: usize = 20;
/// How many times its owner writes in it.
const WRITES: usize = 200;
/// How many connections stay open meanwhile.
const HELD: usize = 16;
/// What tells a listener of a write.
const TOLD: &str = "com.atproto.space.notifySpaceUpdate";

/// The program that is measured, as `tools/measure-spaces.sh` names it.
fn program() -> String {
    std::env::var("SOLARPDS_STANDIN").expect("tools/measure-spaces.sh runs this")
}

/// A line of what was measured.
fn line(what: &str, taken: Taken) {
    println!(
        "{what:58} resident {:>6} KiB, its own {:>5} KiB, {:>2} threads",
        taken.resident, taken.own, taken.threads
    );
}

/// How often a server was run in so many seconds.
fn wakes(server: &Apart, seconds: u64) -> u64 {
    let before = server.switches();
    std::thread::sleep(Duration::from_secs(seconds));
    let after = server.switches();
    after
        .iter()
        .map(|(task, times)| times - before.get(task).copied().unwrap_or(0))
        .sum()
}

/// The word of `member` that whoever has it reads `space` for them, as their
/// own server gives it.
fn sent(member: &Person, space: &str) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": member.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 62,
        "jti": unique(),
    });
    let header = json!({
        "typ": "atproto-space-delegation+jwt",
        "alg": "ES256K",
        "kid": "#atproto",
    });
    sign(&member.key, &header, &claims)
}

/// A server elsewhere that wants to be told of what happens in a space, and
/// says to everything it is told that it has it. Whoever is on it has written
/// nothing.
fn listens(world: &World, host: &str) {
    let latest = format!("https://{host}/xrpc/com.atproto.space.getLatestCommit");
    world.does(&latest, |_| Told {
        status: 400,
        retry_after: None,
        body: json!({"error": "RepoNotFound"}).to_string().into_bytes(),
    });
    let confirms = format!("https://{host}/xrpc/com.atproto.space.confirmRegistration");
    world.does(&confirms, |asked| Told {
        status: 200,
        retry_after: None,
        body: json!({"challenge": asked.json["challenge"]})
            .to_string()
            .into_bytes(),
    });
    world.put(&format!("https://{host}/xrpc/{TOLD}"), "{}");
}

/// Asks for something on a connection that stays open.
fn over(stream: &mut TcpStream, server: &Server, target: &str, headers: &str) -> usize {
    write!(
        stream,
        "GET /xrpc/{target} HTTP/1.1\r\nHost: {}\r\n{headers}\r\n",
        server.host
    )
    .unwrap();
    let reply = read_reply(stream, false);
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.body.len()
}

#[test]
#[ignore = "measures: see tools/measure-spaces.sh"]
fn a_server_with_a_space_that_twenty_listen_to() {
    let world = World::new();
    let kay = Person::new("kay", "home.test");
    let host = |n: usize| format!("m{n}.test");
    let members: Vec<Person> = (0..MEMBERS)
        .map(|n| Person::new("member", &host(n)))
        .map(|person| Person {
            did: Person::new(&person.host, &person.host).did,
            ..person
        })
        .collect();
    let space = kay.space("main");
    let may: Vec<(&Person, bool, bool)> = members.iter().map(|m| (m, true, true)).collect();
    for member in &members {
        member.publish(&world);
        listens(&world, &member.host);
    }
    let here = Apart::start(&world, &program(), "home.test", &[&kay], &|server| {
        server.keep_space(&kay, &space, &by_members(false, true), &may);
    });
    std::thread::sleep(Duration::from_millis(500));
    line("started, and every member asked for", here.taken());
    world.asked();

    // Every member's server asks to be told, and one other reads.
    for member in &members {
        let mut syncer = Syncer::new(1);
        let endpoint = format!("https://{}", member.host);
        let more = json!({
            "delegationToken": sent(member, &space),
            "notify": {"endpoint": endpoint, "token": unique()},
        });
        let reply = syncer.authorize(&here.server, &space, more);
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    let mut reader = Syncer::new(2);
    let more = json!({"delegationToken": sent(&members[0], &space)});
    assert_eq!(reader.authorize(&here.server, &space, more).status, 200);
    std::thread::sleep(Duration::from_millis(500));
    line("with 20 who listen to it", here.taken());

    let app = Client::public(1);
    let own = Own::of(&here.server, &kay, &app, &space);
    own.put("first", "the first");
    let theirs = [("space", space.as_str()), ("repo", &kay.did)];
    let page = target("listRecords", &theirs);
    let whole = target("getRepo", &theirs);
    let headers = reader.headers(&kay.did);
    let with_mac = headers.clone() + &reader.accept(Mac::Commit);
    let mut held: Vec<TcpStream> = (0..HELD)
        .map(|_| TcpStream::connect(here.server.address).unwrap())
        .collect();
    for stream in &mut held {
        over(stream, &here.server, &page, &headers);
        over(stream, &here.server, &whole, &with_mac);
    }
    std::thread::sleep(Duration::from_millis(500));
    line(
        "and 16 connections, each after a page and an archive",
        here.taken(),
    );

    let began = Instant::now();
    for n in 0..WRITES {
        own.put(&format!("n{n}"), &format!("{n} {}", "x".repeat(200)));
    }
    let wrote = began.elapsed();
    let rev = own.commit()["rev"].as_str().unwrap().to_owned();
    line("while the last of 200 writes is told", here.taken());
    let everyone = || {
        let asked = world.asked.lock().unwrap();
        members.iter().all(|member| {
            let at = format!("https://{}/xrpc/{TOLD}", member.host);
            let last = asked.iter().rfind(|asked| asked.at == at);
            last.is_some_and(|last| last.json.to_string().contains(&rev))
        })
    };
    until("someone was not told of the last write", everyone);
    let told = world.count_asked("https://m");
    println!(
        "{WRITES} writes in {wrote:?}, and everyone had heard of the last {:?} after it: \
         {told} requests to {MEMBERS} servers",
        began.elapsed() - wrote
    );
    for stream in &mut held {
        over(stream, &here.server, &page, &headers);
        over(stream, &here.server, &whole, &with_mac);
    }
    std::thread::sleep(Duration::from_secs(1));
    line("after them, 16 connections open", here.taken());
    let times = wakes(&here, 20);
    println!("run {times} times in 20 seconds with them open and nothing to do");
    assert_eq!(times, 0);
    drop(held);
    std::thread::sleep(Duration::from_secs(1));
    let rest = here.taken();
    line("at rest", rest);
    println!("the most there was in memory: {} KiB", rest.most);
    let times = wakes(&here, 60);
    println!("run {times} times in 60 seconds at rest");
    assert_eq!(times, 0);

    // A listener that misses something catches up by itself. The host of a
    // space that someone here writes in is owed word of it until it has it.
    let far = Person::new("far", "far.test");
    far.publish(&world);
    world.make(&far.host, Ill::Down);
    let more = json!({
        "space": far.space("main"),
        "collection": NOTE,
        "rkey": "one",
        "record": note("its host is down"),
    });
    let written = own.post("putRecord", more);
    assert_eq!(written.status, 200, "{}", written.text());
    let at = format!("https://{}/", far.host);
    let tries = || world.count_asked(&at);
    until("the host that is down was not tried", || tries() > 0);
    std::thread::sleep(Duration::from_secs(2));
    line("with something owed to a server that is down", here.taken());
    let before = tries();
    let times = wakes(&here, 40);
    println!(
        "run {times} times in the 40 seconds before the next try, of which there were {}",
        tries() - before
    );
    assert!(
        times == 0 || tries() > before,
        "run {times} times for nothing"
    );
    let before = tries();
    let times = wakes(&here, 60);
    println!(
        "run {times} times in the 60 after them, with {} tries",
        tries() - before
    );
    if let Ok(keep) = std::env::var("SOLARPDS_KEEP_STORE") {
        let db = rusqlite::Connection::open(&here.server.path).unwrap();
        db.execute("VACUUM INTO ?1", [&keep]).unwrap();
        println!("the store is in {keep}");
    }
}

/// The size of a store, but for the pages in it that hold nothing.
fn size(path: &Path) -> i64 {
    let db = rusqlite::Connection::open(path).unwrap();
    let ask = |what: &str| -> i64 {
        db.query_row(&format!("PRAGMA {what}"), [], |row| row.get(0))
            .unwrap()
    };
    (ask("page_count") - ask("freelist_count")) * ask("page_size")
}

/// Does something, and says by how much each of the `count` of them made the
/// store larger.
fn grows(path: &Path, what: &str, count: usize, does: impl FnOnce()) {
    let before = size(path);
    does();
    let each = (size(path) - before) as f64 / count as f64;
    println!("{what:58} {each:>8.0} bytes, of {count}");
}

#[test]
#[ignore = "measures: see tools/measure-spaces.sh"]
fn what_each_costs_on_the_disk() {
    let dir = TempDir::new("space-costs");
    let path = dir.file("s.db");
    let kay = Person::new("kay", "home.test");
    let store = Store::open(&path).unwrap();
    add(&store, &kay);
    let account = store.account(&kay.did).unwrap().unwrap();
    let made = now() * 1_000_000;
    grows(
        &path,
        "the tables for spaces, with the first space",
        1,
        || {
            create(&store, &account, &kay.space("first"), made);
        },
    );
    grows(&path, "a space here", 200, || {
        for n in 0..200 {
            create(&store, &account, &kay.space(&format!("s{n}")), made);
        }
    });
    let far = Person::new("far", "far.test");
    let record = bytes(&note("a few words, as many as there are in a short note"));
    let long = record.len();
    grows(
        &path,
        &format!("a repo in a space, with one record of {long} bytes"),
        200,
        || {
            for n in 0..200 {
                write(
                    &store,
                    &account,
                    &far.space(&format!("s{n}")),
                    &["one".into()],
                    &record,
                );
            }
        },
    );
    let one = far.space("s0");
    grows(
        &path,
        &format!("one more record of {long} bytes in one"),
        10_000,
        || {
            for part in 0..50 {
                let keys: Vec<String> = (0..200).map(|n| format!("3kn{part:03}{n:07}")).collect();
                write(&store, &account, &one, &keys, &record);
            }
        },
    );
    let db = rusqlite::Connection::open(&path).unwrap();
    let first = "(SELECT id FROM space WHERE uri LIKE '%/first')";
    let many = |sql: &str, count: usize| {
        let sql = sql
            .replace("FIRST", first)
            .replace("COUNT", &count.to_string());
        let numbered = "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n
                        WHERE i < COUNT) ";
        let sql = numbered.replace("COUNT", &count.to_string()) + &sql;
        assert_eq!(db.execute(&sql, []).unwrap(), count);
    };
    grows(&path, "a member", 10_000, || {
        many(
            "INSERT INTO space_member SELECT FIRST, printf('did:plc:%024d', i * 7919 % 10007), 1, 1
             FROM n",
            10_000,
        );
    });
    grows(&path, "a writer", 10_000, || {
        many(
            "INSERT INTO space_writer SELECT FIRST, printf('did:plc:%024d', i * 7919 % 10007),
                 1800000000000000 + i, randomblob(32), 1800000000000000 + i, NULL FROM n",
            10_000,
        );
    });
    grows(&path, "a listener", 6_400, || {
        many(
            "INSERT INTO space_listener (space, endpoint, token, who, expires)
             SELECT i % 100, printf('https://sync%06d.example.com', i), hex(randomblob(16)),
                 printf('did:plc:%024d', i), 1800000000000000 FROM n",
            6_400,
        );
    });
}

/// Makes a space.
fn create(store: &Store, account: &solarpds_store::Account, space: &str, now: u64) {
    store
        .space_create(
            account,
            SpaceRef::new(space).unwrap(),
            &Policy::Personal,
            now,
        )
        .unwrap();
}

/// Writes the same record under each of these keys, in one go.
fn write(
    store: &Store,
    account: &solarpds_store::Account,
    space: &str,
    keys: &[String],
    record: &[u8],
) {
    let paths: Vec<String> = keys.iter().map(|key| format!("{NOTE}/{key}")).collect();
    let writes: Vec<SpaceWrite<'_>> = paths
        .iter()
        .map(|path| SpaceWrite::Put {
            path: RepoPath::new(path).unwrap(),
            record,
        })
        .collect();
    let space = SpaceRef::new(space).unwrap();
    store
        .space_write(account, space, &writes, now() * 1_000_000)
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "measures: see tools/measure-spaces.sh"]
fn a_repo_of_ten_thousand_records() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let kay = Person::new("kay", "far.test");
    kay.publish(&world);
    let space = kay.space("main");
    // As long as a post is.
    let record = bytes(&note(&"x".repeat(300)));
    let here = Apart::start(&world, &program(), "home.test", &[&ann], &|server| {
        let (store, account) = (server.store(), server.account(&ann));
        for part in 0..50 {
            let keys: Vec<String> = (0..200).map(|n| format!("3kn{part:03}{n:07}")).collect();
            write(&store, &account, &space, &keys, &record);
        }
    });
    let mut syncer = Syncer::new(3);
    syncer.forge(&kay, &space, json!({}));
    let all = [("space", space.as_str()), ("repo", &ann.did)];
    let ask = || {
        let began = Instant::now();
        let reply = syncer.read(
            &here.server,
            &ann,
            &target("getRepo", &all),
            Some(Mac::Commit),
        );
        assert_eq!(reply.status, 200, "{}", reply.text());
        (began.elapsed(), reply.body)
    };
    line("before", here.taken());
    let archive = ask().1;
    let mut times: Vec<Duration> = (0..5).map(|_| ask().0).collect();
    times.sort();
    println!(
        "getRepo of 10,000 records, {} bytes: {:?} to {:?}",
        archive.len(),
        times[0],
        times[4]
    );
    line("after six of them", here.taken());

    // The same archive again, as it comes to the server its owner moves to.
    let bea = Person {
        host: "new.test".into(),
        handle: "ann.new.test".into(),
        ..Person::new("ann", "home.test")
    };
    let mut times: Vec<Duration> = Vec::new();
    let mut last = None;
    for _ in 0..3 {
        let there = Apart::start(&world, &program(), "new.test", &[&bea], &|_| {});
        let app = Client::public(1);
        let session = there.server.sign_in(&bea, &app, ALL);
        session.get("com.atproto.space.exportSpaceMeta");
        let began = Instant::now();
        assert_taken(&bring(&session, REPO, &archive), "the archive");
        times.push(began.elapsed());
        last = Some(there.taken());
        drop(session);
    }
    times.sort();
    println!("importRepo of the same: {:?} to {:?}", times[0], times[2]);
    let last = last.unwrap();
    line("after it", last);
    println!("the most there was in memory: {} KiB", last.most);
}
