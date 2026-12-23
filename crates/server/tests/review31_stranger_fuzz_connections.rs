//! A probe: what a stranger may send, damaged, over real connections. It
//! holds that none is taken, nothing breaks, and nobody is left waiting.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod space_support;
use serde_json::{Value, json};
use solarpds_repo::SigningKey;
use solarpds_repo::token::base64url;
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use space_support::oauth::{Client, now, unique};
use space_support::syncer::{Mac, Syncer};
use space_support::{Person, World, alg, by_members, start};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const LIKELY: &[u8] = b"\"\"{}[]:,\\u0e+-.#%;=()/*?\"0129 aAzZ\t'<>&~|_";

fn damage(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for _ in 0..=rng.index(3) {
        if out.is_empty() {
            break;
        }
        let at = rng.index(out.len());
        let end = (at + 1 + rng.index(24)).min(out.len());
        let new = if rng.chance(3, 4) {
            LIKELY[rng.index(LIKELY.len())]
        } else {
            rng.next_u64() as u8
        };
        match rng.below(9) {
            0 => out.truncate(at),
            1 => {
                let piece = out[at..end].to_vec();
                out.splice(at..at, piece);
            }
            2 => {
                out.drain(at..end);
            }
            3 => out[at] = new,
            4 => out.insert(at, new),
            5 => out[at] ^= 1 << rng.below(8),
            6 => {
                let n = 1 + rng.index(3000);
                let c = LIKELY[rng.index(LIKELY.len())];
                out.splice(at..at, std::iter::repeat_n(c, n));
            }
            7 => {
                let n = [
                    b"9223372036854775808".as_slice(),
                    b"-1",
                    b"1e999",
                    b"null",
                    b"true",
                    b"\\ud800",
                    b"\\u0000",
                    b"18446744073709551616",
                    b"[[[[[[[[",
                    b"0.5",
                ];
                let n = n[rng.index(n.len())];
                out.splice(at..end, n.iter().copied());
            }
            _ => {
                let other = rng.index(out.len());
                out.swap(at, other);
            }
        }
    }
    out
}

fn sign(key: &SigningKey, header: &[u8], claims: &[u8]) -> String {
    let text = format!("{}.{}", base64url(header), base64url(claims));
    format!("{text}.{}", base64url(&key.sign(text.as_bytes())))
}

fn line(bytes: Vec<u8>) -> Vec<u8> {
    bytes
        .into_iter()
        .filter(|b| !matches!(b, b'\r' | b'\n' | 0))
        .collect()
}

#[test]
fn fuzz() {
    static PANICS: AtomicUsize = AtomicUsize::new(0);
    std::panic::set_hook(Box::new(|info| {
        PANICS.fetch_add(1, Ordering::SeqCst);
        eprintln!("PANIC {info}");
    }));
    let rounds: u64 = std::env::var("ROUNDS").map_or(400, |r| r.parse().unwrap());
    let seed: u64 = std::env::var("SEED").map_or(1, |r| r.parse().unwrap());
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let cats: Vec<Person> = (0..64)
        .map(|n| Person::new(&format!("cat{n}"), "away.test"))
        .collect();
    for cat in &cats {
        cat.publish(&world);
    }
    let home = start(&world, "home.test", &[&ann]);
    let space = ann.space("members1");
    home.keep_space(
        &ann,
        &space,
        &by_members(false, false),
        &[(&ben, true, true)],
    );
    home.write(
        &ann,
        &space,
        "com.example.note/one",
        &json!({"$type": "com.example.note", "text": "x"}),
    );
    let mut app = Client::keyed(5);
    app.id = "https://app.test/client.json".into();
    app.redirect_uri = "https://app.test/callback".into();
    app.publish_for_spaces(&world, "atproto");
    let app_signs = app
        .signs
        .as_ref()
        .map(|(kid, key)| (kid.clone(), key.to_bytes(), key.curve()))
        .unwrap();
    let app_id = app.id.clone();
    let tally: Mutex<BTreeMap<String, usize>> = Mutex::default();
    let slowest = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for part in 0..4u64 {
            let (cats, space, ann, home, app, tally, slowest) = (
                &cats,
                &space,
                &ann,
                &home,
                (&app_signs, &app_id),
                &tally,
                &slowest,
            );
            scope.spawn(move || {
                let mut rng = Rng::new(seed * 1000 + part);
                for round in 0..rounds {
                    let cat = &cats[rng.index(cats.len())];
                    let kind = rng.below(6);
                    let maybe = |rng: &mut Rng, bytes: Vec<u8>, n: u64| if rng.chance(n, 10) { damage(rng, &bytes) } else { bytes };
                    let times = |more: Value| { let mut c = json!({"iat": now() + 2, "exp": now() + 62, "jti": unique()}); space_support::put_over(&mut c, more); c };
                    let net = format!("X-Forwarded-For: 20.{}.{}.1\r\n", rng.below(250), rng.below(250));
                    let mut head: Vec<u8> = net.into_bytes();
                    let (verb, target, body): (&str, String, Vec<u8>);
                    match kind {
                        0 | 1 => {
                            let claims = times(json!({"iss": cat.did, "sub": space, "aud": format!("{}#atproto_pds", ann.did)}));
                            let header = json!({"typ": "atproto-space-delegation+jwt", "alg": alg(&cat.key), "kid": "#atproto"});
                            let (h, c) = (maybe(&mut rng, header.to_string().into_bytes(), 2), maybe(&mut rng, claims.to_string().into_bytes(), 7));
                            let token = sign(&cat.key, &h, &c);
                            let token = String::from_utf8_lossy(&maybe(&mut rng, token.into_bytes(), 1)).into_owned();
                            let mut input = json!({"space": space, "credentialKey": Syncer::new(7).credential_key(), "delegationToken": token});
                            if kind == 1 {
                                let (kid, key) = (&app.0.0, &SigningKey::from_bytes(app.0.2, &app.0.1).unwrap());
                                let claims = times(json!({"iss": app.1, "sub": app.1, "aud": format!("{}#atproto_pds", ann.did)}));
                                let header = json!({"typ": "atproto-client-attestation+jwt", "alg": "ES256", "kid": kid});
                                let (h, c) = (maybe(&mut rng, header.to_string().into_bytes(), 3), maybe(&mut rng, claims.to_string().into_bytes(), 7));
                                input["clientAttestation"] = sign(key, &h, &c).into();
                                if rng.chance(1, 2) { input.as_object_mut().unwrap().remove("delegationToken"); }
                            }
                            if rng.chance(1, 4) { input["notify"] = json!({"endpoint": "https://cat.test/x", "token": "t"}); }
                            body = maybe(&mut rng, input.to_string().into_bytes(), 3);
                            verb = "POST";
                            target = "com.atproto.space.authorizeSpaceSync".into();
                            head.extend(b"Content-Type: application/json\r\n");
                        }
                        2 | 3 => {
                            let method = if kind == 2 { "com.atproto.space.notifyRepoUpdate" } else { "com.atproto.space.notifyCredentialsRevoked" };
                            let claims = times(json!({"iss": cat.did, "aud": ann.did, "lxm": method}));
                            let header = json!({"typ": "JWT", "alg": alg(&cat.key)});
                            let (h, c) = (maybe(&mut rng, header.to_string().into_bytes(), 3), maybe(&mut rng, claims.to_string().into_bytes(), 6));
                            let token = maybe(&mut rng, sign(&cat.key, &h, &c).into_bytes(), 1);
                            head.extend(b"Content-Type: application/json\r\nAuthorization: Bearer ");
                            head.extend(line(token));
                            head.extend(b"\r\n");
                            let micros = (now() - 5) * 1_000_000;
                            let own = cat.space("own");
                            let input = if kind == 2 { json!({"space": space, "repo": cat.did, "repoRev": Tid::from_parts(micros, 1).unwrap().to_string(), "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"}}) } else { json!({"space": own, "credentials": ["a", "b"]}) };
                            body = maybe(&mut rng, input.to_string().into_bytes(), 6);
                            verb = "POST";
                            target = method.into();
                        }
                        _ => {
                            // His own space, so that all but the last of it is good.
                            let own = cat.space("own");
                            let mut s = Syncer::new(rng.below(200) as u8);
                            let claims = times(json!({"iss": cat.did, "sub": own, "cnf": {"kid": s.credential_key()}, "iat": now() - 5}));
                            let header = json!({"typ": "atproto-space-credential+jwt", "alg": alg(&cat.key), "kid": "#atproto"});
                            let (h, c) = (maybe(&mut rng, header.to_string().into_bytes(), 2), maybe(&mut rng, claims.to_string().into_bytes(), 3));
                            s.credential = sign(&cat.key, &h, &c);
                            let all = s.headers(&ann.did) + &s.accept(if rng.chance(1, 2) { Mac::Commit } else { Mac::Record });
                            for one in all.split("\r\n").filter(|l| !l.is_empty()) {
                                let (name, value) = one.split_once(": ").unwrap();
                                head.extend(name.as_bytes()); head.extend(b": ");
                                head.extend(line(maybe(&mut rng, value.as_bytes().to_vec(), 3)));
                                head.extend(b"\r\n");
                            }
                            let m = ["getLatestCommit", "getRepo", "listRecords", "listRepoOps", "getRecord", "listWriters", "getBlob", "listBlobs"][rng.index(8)];
                            let ask = format!("com.atproto.space.{m}?space={own}&repo={}&collection=com.example.note&rkey=one&cid=bafkreihffx5a2e7k5uwrmmgofbvzujc5cmw5h4espouwuxt3liqoflx3ee&since=3l&limit=5", ann.did);
                            target = String::from_utf8_lossy(&line(maybe(&mut rng, ask.into_bytes(), 3))).replace(' ', "+");
                            verb = "GET";
                            body = Vec::new();
                        }
                    }
                    let mut request = format!("{verb} /xrpc/{target} HTTP/1.1\r\nHost: home.test\r\nConnection: close\r\n").into_bytes();
                    request.extend(&head);
                    request.extend(format!("Content-Length: {}\r\n\r\n", body.len()).bytes());
                    request.extend(&body);
                    if rng.chance(1, 20) { request = damage(&mut rng, &request); }
                    let began = Instant::now();
                    let mut stream = TcpStream::connect(home.address).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
                    let _ = stream.write_all(&request);
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                    let mut got = Vec::new();
                    let end = stream.read_to_end(&mut got);
                    let took = began.elapsed().as_millis() as usize;
                    slowest.fetch_max(took, Ordering::SeqCst);
                    let text = String::from_utf8_lossy(&got).into_owned();
                    let status = text.get(9..12).unwrap_or("none").to_owned();
                    let error = text.split("\"error\":\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("").to_owned();
                    if status == "200" && (kind < 3 || text.contains("example.note")) || (status.starts_with('5') && status != "503" && status != "501") || (end.is_err() && got.is_empty() && took > 1000) {
                        eprintln!("ODD seed {seed} part {part} round {round} kind {kind} {status} {end:?} {took} ms\n{}\n{text}", String::from_utf8_lossy(&request));
                    }
                    *tally.lock().unwrap().entry(format!("{kind} {status} {error}")).or_default() += 1;
                }
            });
        }
    });
    for (what, n) in &*tally.lock().unwrap() {
        println!("{n:7} {what}");
    }
    println!(
        "seed {seed}, {} requests, slowest {} ms, panics {}",
        rounds * 4,
        slowest.load(Ordering::SeqCst),
        PANICS.load(Ordering::SeqCst)
    );
    // It is still there.
    let there = home.ask("GET", "com.atproto.server.describeServer", "", "");
    assert_eq!(there.status, 200);
    assert_eq!(PANICS.load(Ordering::SeqCst), 0);
}
