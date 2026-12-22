//! Bad luck, at random, against a real server: answers that are lost, the
//! server started again, two servers over one store, the store put back from
//! a copy, two tabs that refresh at once, writes closed and opened, the
//! account's password changed with `--keep-sessions`, another app signing in,
//! the app's document not to be had. The app does with each answer what the
//! reference's client does: it takes a new nonce once, it refreshes when its
//! access token is refused, it throws its session away when a refresh is
//! answered `invalid_grant` or when a token fresh from a refresh is refused,
//! and it keeps it through anything else. It must never be brought to throw
//! it away, and what it was told is written must be there.
//!
//! Beside it, what does end a session, so that the same steps are seen to be
//! able to.
//!
//! `LUCK_SEEDS` says how many runs to make.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::*;
use serde_json::json;
use solarpds_server::Trouble;
use solarpds_store::PowerState;
use std::io::Write;

const SCOPE: &str = "atproto repo:app.bsky.feed.post";
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\n";
const HOUR: i64 = 3_600_000_000;

/// Numbers that are the same each time for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % sides
    }
}

/// The app, as the reference's client is.
struct App {
    client: Client,
    /// What it has written down. `None` once it has thrown it away.
    kept: Option<Tokens>,
    why: String,
}

impl App {
    fn throw_away(&mut self, why: String) {
        self.kept = None;
        self.why = why;
    }

    /// Refreshes. `Ok` if there are new tokens, `Err` if it is to be tried
    /// later or is over.
    fn refresh(&mut self, server: &Server) -> Result<(), ()> {
        let tokens = self.kept.clone().ok_or(())?;
        let reply = self.client.refresh(server, &tokens.refresh);
        if reply.status == 200 {
            self.kept = Some(reply.tokens());
            return Ok(());
        }
        let error = reply.error();
        if error == (400, "invalid_grant".into()) {
            self.throw_away(format!("refresh: {}", reply.text()));
        } else {
            // The one thing that is bad luck and no fault of anyone's.
            assert_eq!(
                error,
                (503, "temporarily_unavailable".into()),
                "{}",
                reply.text()
            );
        }
        Err(())
    }

    /// Writes a post, and says where it is if it was told that it is there.
    fn post(&mut self, server: &Server) -> Option<String> {
        for fresh in [false, true] {
            let tokens = self.kept.clone()?;
            let reply = self.client.procedure(
                server,
                &tokens.access,
                "com.atproto.repo.createRecord",
                &json!({"repo": DID, "collection": "app.bsky.feed.post", "record": {
                    "$type": "app.bsky.feed.post",
                    "text": unique(),
                    "createdAt": "2027-01-01T00:00:00.000Z",
                }}),
            );
            match reply.error() {
                (200, _) => return Some(reply.json()["uri"].as_str().unwrap().to_owned()),
                (401, error) if error == "invalid_token" && fresh => {
                    self.throw_away(format!("fresh token refused: {}", reply.text()));
                    return None;
                }
                (401, error) if error == "invalid_token" => self.refresh(server).ok()?,
                // Writes are closed.
                (503, _) => return None,
                other => panic!("{other:?}"),
            }
        }
        None
    }

    /// Sends a refresh and goes away before the answer comes.
    fn refresh_and_lose(&self, server: &Server) {
        let Some(tokens) = &self.kept else { return };
        let url = format!("{ORIGIN}/oauth/token");
        let proof = self.client.proof("POST", &url, None, json!({}));
        let mut fields = vec![
            ("client_id", self.client.id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", &tokens.refresh),
        ];
        let assertion = self
            .client
            .signs
            .is_some()
            .then(|| self.client.assertion(json!({})));
        if let Some(assertion) = &assertion {
            fields.push((
                "client_assertion_type",
                "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
            ));
            fields.push(("client_assertion", assertion));
        }
        let body = form(&fields);
        let mut stream = connect(server);
        write!(
            stream,
            "POST /oauth/token HTTP/1.1\r\nHost: {HOST}\r\nDPoP: {proof}\r\n{FORM}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }
}

fn sql(server: &Server, sql: &str, by: i64) {
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn.execute(sql, [by]).unwrap();
}

/// One run: what happened, for the message when it goes wrong.
fn run(seed: u64) -> (App, Vec<&'static str>) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut server = start("thief-luck");
    let keyed = seed.is_multiple_of(2);
    let client = if keyed {
        Client::keyed(1)
    } else {
        Client::public(1)
    };
    client.publish(&server.world, SCOPE);
    let tokens = client.sign_in(&server, SCOPE);
    let mut app = App {
        client,
        kept: Some(tokens),
        why: String::new(),
    };
    let mut done = Vec::new();
    let mut written: Vec<String> = Vec::new();
    let mut other_server = None;
    let mut copy: Option<(std::path::PathBuf, usize)> = None;
    let mut age = 0;
    let mut dark = 0;
    for step in 0..50 {
        if app.kept.is_none() {
            break;
        }
        let what = match dice.roll(15) {
            0 | 1 => {
                let _ = app.refresh(&server);
                "refresh"
            }
            2..=4 => {
                if let Some(uri) = app.post(&server) {
                    written.push(uri);
                }
                "post"
            }
            5 | 6 => {
                app.refresh_and_lose(&server);
                "refresh, answer lost"
            }
            7 => {
                let before = server.address;
                server.restart();
                other_server = dice.roll(2).eq(&0).then_some(before);
                "restart"
            }
            8 => match &mut other_server {
                Some(other) => {
                    std::mem::swap(other, &mut server.address);
                    "the other server"
                }
                None => "nothing",
            },
            9 => {
                // Two tabs, each with what was written down.
                let tabs: Vec<_> = (0..2)
                    .map(|_| Client {
                        id: app.client.id.clone(),
                        redirect_uri: app.client.redirect_uri.clone(),
                        nonce: app.client.nonce.clone(),
                        ..if keyed {
                            Client::keyed(1)
                        } else {
                            Client::public(1)
                        }
                    })
                    .collect();
                let had = app.kept.clone().unwrap();
                let replies: Vec<Reply> = std::thread::scope(|scope| {
                    let server = &server;
                    let had = &had;
                    let sent: Vec<_> = tabs
                        .into_iter()
                        .map(|tab| scope.spawn(move || tab.refresh(server, &had.refresh)))
                        .collect();
                    sent.into_iter().map(|one| one.join().unwrap()).collect()
                });
                for reply in &replies {
                    match reply.error() {
                        (200, _) => app.kept = Some(reply.tokens()),
                        (400, error) if error == "invalid_grant" => {
                            app.throw_away(format!("two tabs: {}", reply.text()));
                            break;
                        }
                        (503, _) => {}
                        other => panic!("{other:?}"),
                    }
                }
                "two tabs"
            }
            10 => {
                let state = [PowerState::Waking, PowerState::Awake, PowerState::Awake]
                    [usize::try_from(dice.roll(3)).unwrap()];
                server
                    .store()
                    .set_power(state, None, now() * 1_000_000)
                    .unwrap();
                "power"
            }
            11 => {
                // A week at the most in all, for the session has two.
                if age < 7 * 24 {
                    let hours = i64::try_from(dice.roll(8)).unwrap();
                    age += hours;
                    dark += hours;
                    sql(
                        &server,
                        "UPDATE oauth_session SET created = created - ?1,
                             refreshed = refreshed - ?1, expires = expires - ?1,
                             key_checked = key_checked - ?1",
                        hours * HOUR,
                    );
                }
                "hours pass"
            }
            12 => {
                if dice.roll(2) == 0 && dark < 48 {
                    let trouble = Trouble::Unreachable("no".into());
                    server.world.fail(&app.client.id, trouble);
                } else {
                    app.client.publish(&server.world, SCOPE);
                    dark = 0;
                }
                "document"
            }
            13 => {
                let store = server.store();
                let account = store.account(DID).unwrap().unwrap();
                let at = now() * 1_000_000;
                server.password = store.set_account_password(&account, true, at).unwrap();
                let other = Client {
                    id: "https://other.example.com/client.json".into(),
                    ..Client::public(9)
                };
                other.sign_in(&server, SCOPE);
                "another app"
            }
            _ => match copy.take() {
                Some((path, had)) => {
                    // What was written since is lost with the store it was in.
                    server.path = path;
                    written.truncate(had);
                    server.restart();
                    other_server = None;
                    "put back from a copy"
                }
                None => {
                    let to = server.path.with_file_name(format!("copy{step}.db"));
                    rusqlite::Connection::open(&server.path)
                        .unwrap()
                        .execute("VACUUM INTO ?1", [to.to_str().unwrap()])
                        .unwrap();
                    use std::os::unix::fs::PermissionsExt;
                    let private = std::fs::Permissions::from_mode(0o600);
                    std::fs::set_permissions(&to, private).unwrap();
                    copy = Some((to, written.len()));
                    "copy"
                }
            },
        };
        done.push(what);
    }
    // Afterwards it is a fine morning, and everything works.
    if app.kept.is_some() {
        app.client.publish(&server.world, SCOPE);
        let at = now() * 1_000_000;
        server
            .store()
            .set_power(PowerState::Awake, None, at)
            .unwrap();
        server.restart();
        done.push("morning");
        let refreshed = app.refresh(&server);
        assert!(
            refreshed.is_ok() || app.kept.is_none(),
            "seed {seed}: {done:?}"
        );
        if app.kept.is_some() {
            assert!(
                app.post(&server).is_some() || app.kept.is_none(),
                "seed {seed}: {done:?}"
            );
        }
        for uri in &written {
            let rkey = uri.rsplit('/').next().unwrap();
            let target = format!(
                "/xrpc/com.atproto.repo.getRecord?repo={DID}&collection=app.bsky.feed.post&rkey={rkey}"
            );
            let reply = request(&server, "GET", &target, "", "");
            assert_eq!(reply.status, 200, "seed {seed}: {uri} is gone: {done:?}");
        }
    }
    (app, done)
}

#[test]
fn no_app_is_brought_to_throw_its_session_away_by_bad_luck() {
    let seeds = std::env::var("LUCK_SEEDS").map_or(12, |n| n.parse().unwrap());
    let first = std::env::var("LUCK_FIRST").map_or(1, |n| n.parse().unwrap());
    let mut wrong = Vec::new();
    for seed in first..first + seeds {
        let (app, done) = run(seed);
        if app.kept.is_none() {
            wrong.push(format!("seed {seed}: {} after {done:?}", app.why));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {seeds}\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn a_token_two_behind_has_the_app_throw_its_session_away() {
    let server = start("thief-luck-control");
    let client = Client::public(1);
    let first = client.sign_in(&server, SCOPE);
    let mut app = App {
        client,
        kept: Some(first.clone()),
        why: String::new(),
    };
    app.refresh(&server).unwrap();
    app.refresh(&server).unwrap();
    app.kept = Some(first);
    assert!(app.refresh(&server).is_err());
    assert!(app.kept.is_none());
    assert!(app.why.contains("used before"), "{}", app.why);
}
