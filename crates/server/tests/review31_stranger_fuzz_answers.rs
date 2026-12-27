//! A probe: what a stranger's own servers answer, damaged. A credential or a
//! registration comes of it only if the answer truly says so.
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
use solarpds_server::Told;
use solarpds_testkit::Rng;
use space_support::oauth::{now, unique};
use space_support::syncer::Syncer;
use space_support::{Person, World, alg, by_members, start};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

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
                let n: [&[u8]; 10] = [
                    b"9223372036854775808",
                    b"-1",
                    b"1e999",
                    b"null",
                    b"true",
                    b"\\ud800",
                    b"\\u0000",
                    b"[[[[[[[[",
                    b"0.5",
                    b"false",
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

fn sign(key: &SigningKey, header: &Value, claims: &Value) -> String {
    let text = format!(
        "{}.{}",
        base64url(header.to_string().as_bytes()),
        base64url(claims.to_string().as_bytes())
    );
    format!("{text}.{}", base64url(&key.sign(text.as_bytes())))
}

#[test]
fn answers() {
    static PANICS: AtomicUsize = AtomicUsize::new(0);
    std::panic::set_hook(Box::new(|info| {
        PANICS.fetch_add(1, Ordering::SeqCst);
        eprintln!("PANIC {info}");
    }));
    let rounds: u64 = std::env::var("ROUNDS").map_or(50, |r| r.parse().unwrap());
    let seed: u64 = std::env::var("SEED").map_or(1, |r| r.parse().unwrap());
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let opens: Vec<String> = (0..40).map(|n| ann.space(&format!("open{n}"))).collect();
    for open in &opens {
        home.keep_space(&ann, open, &by_members(true, false), &[]);
    }
    // An app for each round's part, whose document and whose word are damaged.
    let said: Vec<Arc<Mutex<Vec<u8>>>> = (0..4).map(|_| Arc::default()).collect();
    for part in 0..4 {
        let space = ann.space(&format!("managed{part}"));
        let policy = json!({"$type": "com.atproto.managedspace.policy", "managingApp": format!("did:web:m{part}.test#access")});
        home.keep_space(&ann, &space, &policy, &[]);
        let document = json!({"id": format!("did:web:m{part}.test"), "service": [{"id": "#access", "type": "SpaceManager", "serviceEndpoint": format!("https://m{part}.test")}]});
        world.put(
            &format!("https://m{part}.test/.well-known/did.json"),
            document.to_string(),
        );
        let said = said[part].clone();
        world.does(
            &format!("https://m{part}.test/xrpc/com.atproto.managedspace.checkAccess"),
            move |_| Told {
                status: 200,
                retry_after: None,
                body: said.lock().unwrap().clone(),
            },
        );
    }
    let tally: Mutex<BTreeMap<String, usize>> = Mutex::default();
    let slowest = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for part in 0..4usize {
            let (world, opens, ann, home, tally, slowest, said) =
                (&world, &opens, &ann, &home, &tally, &slowest, &said);
            scope.spawn(move || {
                let mut rng = Rng::new(seed * 1000 + part as u64);
                for round in 0..rounds {
                    let host = format!("c{part}x{round}.test");
                    let mut cat = Person::new(&format!("cat{seed}x{part}x{round}"), &host);
                    let web = rng.chance(1, 4);
                    if web { cat.did = format!("did:web:{host}"); }
                    let at = if web { format!("https://{host}/.well-known/did.json") } else { cat.at() };
                    let kind = rng.below(3);
                    let good = cat.document().to_string().into_bytes();
                    let document = if kind == 0 { damage(&mut rng, &good) } else { good };
                    world.put(&at, document.clone());
                    let mut input = json!({"credentialKey": Syncer::new(7).credential_key()});
                    let echo = Arc::new(Mutex::new((Vec::new(), String::new())));
                    let space = if kind == 2 { ann.space(&format!("managed{part}")) } else { opens[rng.index(opens.len())].clone() };
                    let mut word = Vec::new();
                    if kind == 2 {
                        let yes = rng.chance(1, 2);
                        word = damage(&mut rng, json!({"a": [1, "x", {"b": null}], "read": yes, "write": !yes, "zz": "some more text that is nobody's"}).to_string().as_bytes());
                        *said[part].lock().unwrap() = word.clone();
                    }
                    if kind == 1 {
                        input["notify"] = json!({"endpoint": format!("https://{host}"), "token": unique()});
                        let one = rng.next_u64();
                        let echo = echo.clone();
                        world.does(&format!("https://{host}/xrpc/com.atproto.space.confirmRegistration"), move |asked| {
                            let mut rng = Rng::new(one);
                            let challenge = asked.json["challenge"].as_str().unwrap().to_owned();
                            let body = damage(&mut rng, json!({"a": [1, "x", {"b": null}], "challenge": challenge, "zz": "some more text that is nobody's"}).to_string().as_bytes());
                            *echo.lock().unwrap() = (body.clone(), challenge);
                            Told { status: 200, retry_after: None, body }
                        });
                    }
                    let claims = json!({"iss": cat.did, "sub": space, "aud": format!("{}#atproto_pds", ann.did), "iat": now() + 2, "exp": now() + 62, "jti": unique()});
                    input["space"] = space.as_str().into();
                    input["delegationToken"] = sign(&cat.key, &json!({"typ": "atproto-space-delegation+jwt", "alg": alg(&cat.key), "kid": "#atproto"}), &claims).into();
                    let head = format!("Content-Type: application/json\r\nX-Forwarded-For: 20.{}.{}.1\r\n", rng.below(250), rng.below(250));
                    let began = Instant::now();
                    let reply = home.ask("POST", "com.atproto.space.authorizeSpaceSync", &head, &input.to_string());
                    slowest.fetch_max(began.elapsed().as_millis() as usize, Ordering::SeqCst);
                    let text = reply.text();
                    let error = text.split("\"error\":\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("").to_owned();
                    if reply.status == 200 {
                        let truly = match kind {
                            0 => serde_json::from_slice::<Value>(&document).is_ok_and(|d| d["id"] == cat.did.as_str() && d.to_string().contains(&cat.key.public().to_multikey())),
                            1 => { let echo = echo.lock().unwrap(); serde_json::from_slice::<Value>(&echo.0).is_ok_and(|d| d["challenge"] == echo.1.as_str()) }
                            _ => serde_json::from_slice::<Value>(&word).is_ok_and(|d| d["read"] == true),
                        };
                        if !truly {
                            PANICS.fetch_add(1, Ordering::SeqCst);
                            eprintln!("ODD seed {seed} part {part} round {round} kind {kind}\n{}\n{}\n{:?}\n{text}", String::from_utf8_lossy(&document), String::from_utf8_lossy(&word), echo.lock().unwrap());
                        }
                    } else if reply.status >= 500 && reply.status != 503 && reply.status != 502 {
                        PANICS.fetch_add(1, Ordering::SeqCst);
                        eprintln!("ODD {} {text}", reply.status);
                    }
                    *tally.lock().unwrap().entry(format!("{kind} {} {error}", reply.status)).or_default() += 1;
                }
            });
        }
    });
    for (what, n) in &*tally.lock().unwrap() {
        println!("{n:7} {what}");
    }
    println!(
        "seed {seed}, {} requests, slowest {} ms, odd {}",
        rounds * 4,
        slowest.load(Ordering::SeqCst),
        PANICS.load(Ordering::SeqCst)
    );
    assert_eq!(PANICS.load(Ordering::SeqCst), 0);
}
