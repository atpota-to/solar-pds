//! Review of preferences that several change at once: two apps that read, change
//! something and save, over and over, the command that sets and takes out a birth
//! date, and lists that come from another server. What is read is compared after
//! each step with a simple model of it: nothing else is lost, doubled or put in
//! another order, the age is that of the date that is kept, and the date itself
//! is in no answer at all.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Reply, Server, now, request, start};
use serde_json::{Value, json};
use solarpds_server::age::{self, Day};
use solarpds_testkit::Rng;
use solarpds_testkit::run::patience;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

const JSON: &str = "Content-Type: application/json\r\n";
const GET: &str = "app.bsky.actor.getPreferences";
const PUT: &str = "app.bsky.actor.putPreferences";
const DETAILS: &str = "app.bsky.actor.defs#personalDetailsPref";
const AGE: &str = "app.bsky.actor.defs#declaredAgePref";

/// The seed of the histories, for looking further than one run does.
fn seed() -> u64 {
    std::env::var("REVIEW40_SEED").map_or(1, |s| s.parse().unwrap())
}

/// Puts these for the account, as moving here does.
fn bring(server: &Server, list: &[Value]) {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(json!(list).to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    store.bring_preferences(&account, &bytes).unwrap();
}

/// What `solarpds birth-date` does, by the functions it does it with.
fn birth_date(server: &Server, born: Option<&str>) {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    store
        .change_preferences::<solarpds_store::Error>(&account, |kept| {
            let before = match kept.map(|b| solarpds_drisl::Value::decode(b).unwrap()) {
                Some(solarpds_drisl::Value::Array(items)) => items,
                None => Vec::new(),
                Some(other) => panic!("{other:?}"),
            };
            let after = age::with_birth_date(before, born.map(|b| Day::parse(b).unwrap()));
            let mut bytes = Vec::new();
            assert!(solarpds_drisl::Value::Array(after).encode(&mut bytes));
            Ok(bytes)
        })
        .unwrap();
}

/// Everything kept, the date with it.
fn kept(server: &Server) -> Vec<Value> {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let Some(bytes) = store.preferences(&account).unwrap() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut out).unwrap();
    serde_json::from_slice::<Value>(&out)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

/// An app somebody is signed in to.
type App<'s> = Box<dyn Fn(&str, &str, &str) -> Reply + 's>;

fn by_password(server: &Server) -> App<'_> {
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        JSON,
        &json!({"identifier": HANDLE, "password": server.app_password}).to_string(),
    );
    let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    Box::new(move |method, name, body| {
        let headers = format!("Authorization: Bearer {token}\r\n{JSON}");
        request(server, method, &format!("/xrpc/{name}"), &headers, body)
    })
}

fn by_oauth(server: &Server) -> App<'_> {
    let client = Client::public(9);
    let access = client.sign_in(server, "atproto transition:generic").access;
    Box::new(move |method, name, body| client.call(server, &access, method, name, JSON, body))
}

fn read(app: &App<'_>) -> Vec<Value> {
    let reply = app("GET", GET, "");
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(!reply.text().contains("birthDate"), "{}", reply.text());
    assert!(!reply.text().contains(DETAILS), "{}", reply.text());
    reply.json()["preferences"].as_array().unwrap().clone()
}

fn save(app: &App<'_>, list: &[Value]) -> Reply {
    app("POST", PUT, &json!({"preferences": list}).to_string())
}

/// Something an app keeps: of a kind it knows or not, once or several times.
fn something(rng: &mut Rng) -> Value {
    let kinds = [
        "app.bsky.actor.defs#savedFeedsPrefV2",
        "app.bsky.actor.defs#adultContentPref",
        "app.bsky.actor.defs#mutedWordsPref",
        "app.bsky.actor.defs#contentLabelPref",
        "app.bsky.actor.defs#unheardOfPref",
        "app.bsky.actor.defs#declaredAgePref2",
        "app.bsky.other",
    ];
    json!({
        "$type": kinds[rng.index(kinds.len())],
        "n": rng.below(1000),
        "in": [{"text": "caf\u{e9} \u{1f600} \"\\\n", "deep": [null, true, {"a": -1}]}],
    })
}

/// A day of somebody's birth that is not near a birthday today, and what an app
/// is told of it.
fn some_day(rng: &mut Rng, today: Day) -> (String, [bool; 3]) {
    let year: i64 = today.to_string()[..4].parse().unwrap();
    let month_day = &today.to_string()[5..];
    let years = i64::try_from(rng.below(40)).unwrap();
    let other = if month_day == "06-15" {
        "06-16"
    } else {
        "06-15"
    };
    let age = years - i64::from(month_day < other);
    let age = if age < 0 { 0 } else { age };
    let born = if years == 0 {
        format!("{:04}-01-01", year - 1)
    } else {
        format!("{:04}-{other}", year - years)
    };
    (born, [13, 16, 18].map(|n| age >= n))
}

fn told(over: [bool; 3]) -> Value {
    json!({
        "$type": AGE, "isOverAge13": over[0], "isOverAge16": over[1], "isOverAge18": over[2],
    })
}

/// What is kept, as simply as it can be said.
#[derive(Default, Debug)]
struct Model {
    /// What is not the app's, which no app sees or loses.
    others: Vec<Value>,
    /// The birth date, and what is told of it.
    born: Option<(String, [bool; 3])>,
    /// What another server said of an age.
    said: Option<Value>,
    /// What the apps keep, in the order they gave it.
    apps: Vec<Value>,
}

impl Model {
    fn read(&self) -> Vec<Value> {
        let age = match &self.born {
            Some((_, over)) => Some(told(*over)),
            None => self.said.clone(),
        };
        self.apps.iter().cloned().chain(age).collect()
    }

    /// Whether what is kept is that and no more.
    fn holds(&self, kept: &[Value]) {
        let of = |f: &dyn Fn(&str) -> bool| -> Vec<Value> {
            let kind = |p: &Value| p["$type"].as_str().unwrap_or_default().to_owned();
            kept.iter().filter(|p| f(&kind(p))).cloned().collect()
        };
        let ours = |t: &str| t.starts_with("app.bsky.");
        assert_eq!(of(&|t| !ours(t)), self.others);
        let born: Vec<Value> = self
            .born
            .iter()
            .map(|(on, _)| json!({"$type": DETAILS, "birthDate": format!("{on}T00:00:00.000Z")}))
            .collect();
        assert_eq!(of(&|t| t == DETAILS), born);
        assert_eq!(of(&|t| t == AGE), Vec::from_iter(self.said.clone()));
        assert_eq!(of(&|t| ours(t) && t != AGE && t != DETAILS), self.apps);
    }
}

#[test]
fn whatever_is_saved_beside_a_birth_date_is_read_as_it_was_saved() {
    let server = start("review40-history");
    let apps = [by_password(&server), by_oauth(&server)];
    let mut rng = Rng::new(seed());
    let today = Day::at(now() * 1_000_000).unwrap();
    let mut model = Model::default();
    // What each app has read last, which may be out of date when it saves.
    let mut seen = [Vec::new(), Vec::new()];
    for step in 0..600 {
        let at = rng.index(2);
        let app = &apps[at];
        match rng.below(10) {
            0 | 1 => seen[at] = read(app),
            2..=5 => {
                // As the reference's client does it, or with an old list.
                let mut list = if rng.chance(3, 4) {
                    read(app)
                } else {
                    seen[at].clone()
                };
                for _ in 0..rng.index(3) {
                    match rng.below(3) {
                        0 if !list.is_empty() => {
                            list.remove(rng.index(list.len()));
                        }
                        1 => list.insert(rng.index(list.len() + 1), something(&mut rng)),
                        _ => list.push(something(&mut rng)),
                    }
                }
                if rng.chance(1, 5) {
                    // An app that says something of an age itself is not heard.
                    list.push(told([true; 3]));
                }
                let reply = save(app, &list);
                assert_eq!(reply.status, 200, "{}", reply.text());
                list.retain(|p| p["$type"] != AGE);
                model.apps = list;
            }
            6 => {
                // What an app may not save changes nothing.
                let mut list = read(app);
                let bad = if rng.chance(1, 2) {
                    json!({"$type": DETAILS, "birthDate": "1950-01-01T00:00:00.000Z"})
                } else {
                    json!({"$type": "com.example.other"})
                };
                list.insert(rng.index(list.len() + 1), bad);
                let reply = save(app, &list);
                assert_eq!(reply.error(), (400, "InvalidRequest".to_owned()));
                assert!(!reply.text().contains("1950"), "{}", reply.text());
            }
            7 => {
                let (on, over) = some_day(&mut rng, today);
                birth_date(&server, Some(&on));
                model.born = Some((on, over));
                model.said = None;
            }
            8 => {
                birth_date(&server, None);
                model.born = None;
                model.said = None;
            }
            _ => {
                // Moving here again: all of it is what the other server has.
                model = Model {
                    others: (0..rng.below(2))
                        .map(|n| json!({"$type": "com.example.kept", "n": n}))
                        .collect(),
                    born: rng.chance(1, 2).then(|| some_day(&mut rng, today)),
                    said: rng
                        .chance(1, 2)
                        .then(|| told([true, rng.chance(1, 2), false])),
                    apps: (0..rng.below(4)).map(|_| something(&mut rng)).collect(),
                };
                let mut list = model.apps.clone();
                list.extend(model.said.clone());
                list.extend(model.born.iter().map(
                    |(on, _)| json!({"$type": DETAILS, "birthDate": format!("{on}T00:00:00.000Z")}),
                ));
                list.extend(model.others.clone());
                // Among the others, wherever that server had them.
                let to = rng.index(list.len() + 1);
                let moved = list.split_off(to);
                let list: Vec<Value> = moved.into_iter().chain(list).collect();
                model.apps = list
                    .iter()
                    .filter(|p| {
                        let kind = p["$type"].as_str().unwrap();
                        kind.starts_with("app.bsky.") && kind != AGE && kind != DETAILS
                    })
                    .cloned()
                    .collect();
                bring(&server, &list);
            }
        }
        assert_eq!(read(app), model.read(), "step {step} of seed {}", seed());
        model.holds(&kept(&server));
    }
}

/// Says that it is over also when the test fails half way, or the apps would go on for ever.
struct Over<'a>(&'a AtomicBool);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The two apps each save something of their own kind over and over while the
/// date is set and taken out. An app may undo what the other app did between its
/// reading and its saving, as at the reference, but never the date, and what one
/// app keeps is never there twice.
#[test]
fn a_birth_date_set_while_apps_save_is_there_and_nothing_is_doubled() {
    let server = start("review40-at-once");
    let (done, begun) = (AtomicBool::new(false), AtomicUsize::new(0));
    // How often each app has saved.
    let saved = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let mut rng = Rng::new(seed());
    let today = Day::at(now() * 1_000_000).unwrap();
    bring(&server, &[json!({"$type": "com.example.kept"})]);
    std::thread::scope(|scope| {
        for (name, app) in [("one", 0), ("two", 1)] {
            let (server, done, begun, saved) = (&server, &done, &begun, &saved[app]);
            scope.spawn(move || {
                let app = if app == 0 {
                    by_password(server)
                } else {
                    by_oauth(server)
                };
                let kind = format!("app.bsky.actor.defs#{name}");
                let mut n = 0;
                while !done.load(Ordering::SeqCst) {
                    // Five for each of the 150 dates at the most, whichever is the faster: the
                    // server remembers 2,048 proofs of a session, and each of these takes two.
                    if n >= 5 * begun.load(Ordering::SeqCst).min(150) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        continue;
                    }
                    n += 1;
                    let mut list = read(&app);
                    assert!(list.iter().filter(|p| p["$type"] == AGE).count() <= 1);
                    assert!(list.iter().filter(|p| p["$type"] == *kind).count() <= 1);
                    list.retain(|p| p["$type"] != *kind);
                    list.push(json!({"$type": kind, "n": n}));
                    let reply = save(&app, &list);
                    assert_eq!(reply.status, 200, "{}", reply.text());
                    saved.store(n, Ordering::SeqCst);
                }
            });
        }
        let _over = Over(&done);
        let mut began = Instant::now();
        // And then until both have saved more than twenty times beside them.
        for n in 0.. {
            if n < 150 {
                began = Instant::now();
            } else if saved.iter().all(|n| n.load(Ordering::SeqCst) > 20) {
                break;
            }
            assert!(began.elapsed() < patience(), "{saved:?}");
            begun.fetch_add(1, Ordering::SeqCst);
            let (on, _) = some_day(&mut rng, today);
            birth_date(&server, Some(&on));
            for _ in 0..3 {
                let list = kept(&server);
                let born: Vec<&Value> = list.iter().filter(|p| p["$type"] == DETAILS).collect();
                assert_eq!(
                    born,
                    [&json!({"$type": DETAILS, "birthDate": format!("{on}T00:00:00.000Z")})]
                );
                assert!(list.iter().any(|p| p["$type"] == "com.example.kept"));
                assert!(!list.iter().any(|p| p["$type"] == AGE));
            }
            birth_date(&server, None);
            assert!(!kept(&server).iter().any(|p| p["$type"] == DETAILS));
        }
    });
}
