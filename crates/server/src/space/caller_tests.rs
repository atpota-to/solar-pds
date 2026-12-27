//! Who is let in, asked over real connections: every check of a credential
//! and of a notice in its order, what is remembered of them, and what
//! becomes of either when another server cannot be asked. The methods are
//! made up here, and say what the checks found. What the real ones do with it
//! is held elsewhere.

use super::*;
use crate::oauth::{Ask, Outside};
use crate::oauth_support::{Client, Reply, form, now, sign};
use crate::respond::{Response, with};
use crate::serve::Limits;
use crate::space::identities::Identities;
use crate::space::mac::mac;
use crate::space::{Given, Method, Takes, Who};
use crate::space_support::syncer::{Mac, Syncer};
use crate::space_support::{
    self as support, Ill, Person, Server, World, alg, put_over, start_seen, way,
    with_other_signature,
};
use serde_json::{Value as Json, json};
use solarpds_repo::{Curve, SigningKey};
use solarpds_space::Profile;
use std::io::Write as _;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The methods made up.
pub(in crate::space) static MADE_UP: [(&str, Method); 5] = [
    (
        "com.atproto.space.testWhoReads",
        Method::query(Who::Reader, who_reads).signing(),
    ),
    (
        "com.atproto.space.testWhoReadsHost",
        Method::query(Who::Credential, who_reads_host),
    ),
    (
        "com.atproto.space.testNotice",
        Method::write(Who::Service, Takes::Json(4096), notice).always(),
    ),
    (
        "com.atproto.space.testRevoked",
        Method::write(Who::Service, Takes::Json(4096), revoked).always(),
    ),
    (
        "com.atproto.space.testOnce",
        Method::write(Who::Anyone, Takes::Json(4096), once),
    ),
];

/// An answer in JSON.
fn say(said: &Json) -> Response {
    with(200, "application/json", said.to_string().into_bytes())
}

/// Says who reads `repo` in `space`. With `mac` it has a MAC of that kind
/// over `covered`, if one is asked for.
fn who_reads(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let space = params.optional("space")?.unwrap();
    let repo = params.optional("repo")?.unwrap();
    let (space, repo) = (SpaceRef::new(&space).unwrap(), Did::new(&repo).unwrap());
    let reader = reader(office, call, caller, space, repo)?;
    let mut answer = say(&json!({
        "syncer": matches!(reader, Reader::Syncer(_)),
        "account": reader.account().did,
    }));
    if let Some(kind) = params.optional("mac")? {
        let profile = match &*kind {
            "commit" => Profile::Commit,
            _ => Profile::Record,
        };
        if let Some(mac) = mac(office, call, &reader, profile)? {
            let covered = params.optional("covered")?.unwrap_or("a=1".into());
            mac.sign(&mut answer, covered.into());
        }
    }
    Ok(answer)
}

/// Says whose space `space` is, to who may read what its host has.
fn who_reads_host(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let space = call.params().optional("space")?.unwrap();
    let account = host_reader(office, call, SpaceRef::new(&space).unwrap())?;
    Ok(say(&json!({"account": account.did})))
}

/// The body of a request.
fn input(given: Given<'_>) -> Json {
    match given {
        Given::Json(bytes) => serde_json::from_slice(bytes).unwrap(),
        _ => panic!("no JSON was given"),
    }
}

/// Says what is known of a notice that a repo has a new revision.
fn notice(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let input = input(given);
    let text = |name: &str| input[name].as_str().unwrap();
    let notice = repo_notice(
        office,
        call,
        SpaceRef::new(text("space")).unwrap(),
        Did::new(text("repo")).unwrap(),
        Tid::parse(text("repoRev")).unwrap(),
    )?;
    Ok(say(&json!({
        "hosted": notice.hosted.as_ref().map(|hosted| &hosted.uri),
        "writes": notice.member.as_ref().map(|member| member.write),
    })))
}

/// Says what is known of a notice that credentials were taken back.
fn revoked(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let input = input(given);
    let space = SpaceRef::new(input["space"].as_str().unwrap()).unwrap();
    let has_repo = revocation_notice(office, call, space)?;
    Ok(say(&json!({
        "hasRepo": has_repo,
    })))
}

/// Uses a token that is good once.
fn once(office: Office<'_>, _: &Call, _: &Caller, given: Given<'_>) -> Result<Response, Failure> {
    let input = input(given);
    let used = Used {
        kind: match input["kind"].as_str() {
            Some("attestation") => Single::Attestation,
            _ => Single::Delegation,
        },
        issuer: input["issuer"].as_str().unwrap(),
        jti: input["jti"].as_str().unwrap(),
        iat: input["iat"].as_u64(),
        exp: input["exp"].as_u64().unwrap(),
    };
    unused(office, &used, false)?;
    office.memory.spaces.use_up(&used, false);
    Ok(say(&json!({})))
}

/// A server with a look into what it remembers.
pub(in crate::space) struct Here {
    /// The server.
    pub(in crate::space) server: Server,
    /// What it remembers.
    pub(in crate::space) memory: Arc<Memory>,
}

/// Starts a server of this name with these people on it.
pub(in crate::space) fn start(world: &Arc<World>, host: &str, people: &[&Person]) -> Here {
    let seen = Mutex::new(None);
    let see = |app: &App| *hold(&seen) = Some(app.oauth().clone());
    let server = start_seen(world, host, people, Limits::default(), &[], &see);
    let memory = hold(&seen).take().unwrap();
    let here = Here { server, memory };
    // It asks after everybody in the spaces it finds at its first look, and reads
    // who they are for that. What a test puts there comes after it, or now and
    // then something would be asked for that no test has asked.
    crate::space::notifier::settle(&here);
    here
}

impl Here {
    /// What tells other servers from this one, once it serves.
    pub(in crate::space) fn notifier(&self) -> &crate::space::Notifier {
        let notifier = &self.memory.spaces.notifier;
        support::until("it does not serve", || notifier.get().is_some());
        notifier.get().unwrap()
    }

    /// Another server over the same store, as after a restart: see
    /// [`Server::restart`]. The first says nothing to anybody from then on, and
    /// still has the socket on which other processes say that they have
    /// written: the second has to be poked.
    pub(in crate::space) fn restart(&mut self) {
        self.notifier().stops_for_good();
        let seen = Mutex::new(None);
        let see = |app: &App| *hold(&seen) = Some(app.oauth().clone());
        self.server.restart_seen(&see);
        self.memory = hold(&seen).take().unwrap();
    }

    /// How many credentials it has checked the signature of a request with.
    fn checks(&self) -> u64 {
        self.memory.spaces.checks.load(Ordering::SeqCst)
    }

    /// Sets the time of day by which it judges tokens.
    pub(in crate::space) fn set_clock(&self, secs: u64) {
        self.memory.spaces.clock.store(secs, Ordering::SeqCst);
    }

    /// Reads a repo in a space with these header lines.
    fn read(&self, headers: &str, space: &str, repo: &str) -> Reply {
        let target = format!("com.atproto.space.testWhoReads?space={space}&repo={repo}");
        self.server.ask("GET", &target, headers, "")
    }

    /// Reads with a syncer's credential, shown to whose repo it is.
    pub(in crate::space) fn show(&self, syncer: &Syncer, space: &str, repo: &Person) -> Reply {
        self.read(&syncer.headers(&repo.did), space, &repo.did)
    }

    /// Sends a notice.
    fn tell(&self, method: &str, authorization: &str, body: &Json) -> Reply {
        let headers = format!("Content-Type: application/json\r\n{authorization}");
        let target = format!("com.atproto.space.{method}");
        self.server
            .ask("POST", &target, &headers, &body.to_string())
    }

    /// Sends word that a repo has a new revision, with this token.
    fn tell_of(&self, token: &str, space: &str, repo: &Person) -> Reply {
        let body = json!({"space": space, "repo": repo.did, "repoRev": rev(0)});
        self.tell("testNotice", token, &body)
    }
}

/// The revision a repo would have so many seconds from now.
fn rev(from_now: i64) -> String {
    let micros = (now() as i64 + from_now) * 1_000_000;
    Tid::from_parts(micros as u64, 1).unwrap().to_string()
}

/// The service token of someone's server for a notice to the host of a space
/// of `authority`.
fn word(from: &Person, authority: &Person, more: Json) -> String {
    let aud = format!("{}#atproto_pds", authority.did);
    from.service_token(&aud, "com.atproto.space.testNotice", more)
}

/// A name for a refusal that has a reason to be told again later.
fn asks_to_come_back(reply: &Reply, status: u16) {
    assert_eq!(reply.status, status, "{}", reply.text());
    let after = reply.header("retry-after").unwrap();
    assert!(after.parse::<u64>().unwrap() > 0, "{after}");
}

/// A time a minute ago, in seconds. A signature that no key here has made is
/// known to be nobody's if it is said to be older than what is known of its
/// maker.
fn before() -> u64 {
    now() - 60
}

/// Someone who keeps a space of `authority`, with a credential for it that is
/// signed by `signer`.
fn syncer(signer: &Person, space: &str, more: Json) -> Syncer {
    let mut syncer = Syncer::new(1);
    let mut claims = json!({"iat": before()});
    put_over(&mut claims, more);
    syncer.forge(signer, space, claims);
    syncer
}

/// One thing that can be wrong with a credential or how it is shown, in the
/// order they are looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// It comes twice.
    Twice,
    /// It has four parts.
    Form,
    /// It is of another type.
    Type,
    /// It names another key of its issuer.
    KeyId,
    /// It lives for longer than an hour.
    Life,
    /// It is not from the space's authority.
    Issuer,
    /// It is over.
    Expired,
    /// It is shown to two at once.
    TwoAudiences,
    /// The request is signed with another key.
    Signature,
    /// It is for another space.
    Space,
    /// It is shown to someone else.
    Audience,
    /// The repo asked for is nobody's here.
    Nobody,
    /// The issuer did not sign it.
    Key,
    /// It was taken back.
    Revoked,
}

/// Every fault, with what is answered to it.
const FAULTS: [(Fault, u16, &str); 14] = [
    (Fault::Twice, 400, "InvalidToken"),
    (Fault::Form, 401, "BadJwt"),
    (Fault::Type, 401, "BadJwtType"),
    (Fault::KeyId, 401, "BadJwt"),
    (Fault::Life, 401, "BadJwt"),
    (Fault::Issuer, 401, "BadJwtIss"),
    (Fault::Expired, 401, "JwtExpired"),
    (Fault::TwoAudiences, 401, "BadSpaceSignature"),
    (Fault::Signature, 401, "BadSpaceSignature"),
    (Fault::Space, 400, "InvalidCredential"),
    (Fault::Audience, 401, "BadSpaceAudience"),
    (Fault::Nobody, 400, "RepoNotFound"),
    (Fault::Key, 401, "BadJwtSignature"),
    (Fault::Revoked, 401, "CredentialRevoked"),
];

/// Shows a credential of `authority` to `author` with these things wrong.
fn faulty(here: &Here, authority: &Person, author: &Person, faults: &[Fault]) -> Reply {
    let has = |fault| faults.contains(&fault);
    let asked = authority.space("asked");
    let mut syncer = Syncer::new(1);
    let mut claims = json!({
        "iss": authority.did,
        "sub": if has(Fault::Space) { authority.space("other") } else { asked.clone() },
        "cnf": {"kid": syncer.credential_key()},
        "iat": before(),
        "exp": now() + 300,
        "jti": if has(Fault::Revoked) { "taken back" } else { "good" },
    });
    if has(Fault::Issuer) {
        claims["iss"] = author.did.clone().into();
    }
    if has(Fault::Expired) {
        claims["iat"] = (now() - 200).into();
        claims["exp"] = (now() - 100).into();
    }
    if has(Fault::Life) {
        claims["iat"] = (claims["exp"].as_u64().unwrap() - 3601).into();
    }
    let kind = if has(Fault::Type) {
        "delegation"
    } else {
        "credential"
    };
    let header = json!({
        "alg": alg(&authority.key),
        "typ": format!("atproto-space-{kind}+jwt"),
        "kid": if has(Fault::KeyId) { "#other" } else { "#atproto" },
    });
    let key = if has(Fault::Key) {
        &author.key
    } else {
        &authority.key
    };
    syncer.credential = sign(key, &header, &claims);
    if has(Fault::Form) {
        syncer.credential += ".more";
    }
    if has(Fault::Signature) {
        syncer.key = Syncer::new(2).key;
    }
    let repo = if has(Fault::Nobody) {
        "did:plc:nobody"
    } else {
        &author.did
    };
    let shown = if has(Fault::Audience) {
        "did:plc:else"
    } else {
        repo
    };
    let mut headers = if has(Fault::TwoAudiences) {
        syncer.headers(&format!("{shown}, {repo}"))
    } else {
        syncer.headers(shown)
    };
    if has(Fault::Twice) {
        headers += &format!(
            "Authorization: Atproto-Space-Credential {}\r\n",
            syncer.credential
        );
    }
    here.read(&headers, &asked, repo)
}

#[test]
fn a_credential_is_refused_for_the_first_thing_that_is_wrong_with_it() {
    let world = World::new();
    let author = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&author]);
    let authority = Person::new("ben", "two.test");
    authority.publish(&world);
    here.memory
        .spaces
        .revoke(&authority.space("asked"), &["taken back"], 0);
    // With nothing wrong it is good, and its issuer is known from then on.
    let good = faulty(&here, &authority, &author, &[]);
    assert_eq!(good.status, 200, "{}", good.text());
    assert_eq!(good.json(), json!({"syncer": true, "account": author.did}));
    let asked = world.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].at, authority.at());

    for (at, (fault, status, error)) in FAULTS.iter().enumerate() {
        let want = (*status, (*error).to_owned());
        let with_all_after: Vec<Fault> = FAULTS[at..].iter().map(|(fault, ..)| *fault).collect();
        // The one after it too, and everything after it.
        for faults in [
            &with_all_after[..1],
            &with_all_after[..with_all_after.len().min(2)],
            &with_all_after,
        ] {
            let reply = faulty(&here, &authority, &author, faults);
            assert_eq!(reply.error(), want, "{faults:?}: {}", reply.text());
            // It is no refusal of a session, for which an app signs its user
            // out.
            assert_eq!(reply.header("www-authenticate"), None, "{fault:?}");
        }
        // Nobody is asked anything before all is right but the issuer's key.
        let asked = world.asked().len();
        assert_eq!(asked > 0, *fault == Fault::Key, "{fault:?}: {asked}");
    }
}

#[test]
fn a_request_with_no_credential_is_told_that_it_needs_one() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let space = ann.space("here");
    let good = syncer(&ann, &space, json!({}));
    let headers = good.headers(&ann.did);
    let rest = headers.split_once("\r\n").unwrap().1;
    let target = format!("com.atproto.space.testWhoReadsHost?space={space}");
    for (authorization, status, error) in [
        ("", 401, "MissingJwt"),
        ("Authorization: \r\n", 401, "MissingJwt"),
        ("Authorization: Basic abc\r\n", 401, "MissingJwt"),
        (
            "Authorization: Atproto-Space-Credential\r\n",
            400,
            "InvalidToken",
        ),
        (
            "Authorization: Atproto-Space-Credential a b\r\n",
            400,
            "InvalidToken",
        ),
        (
            "Authorization: Atproto-Space-Credential abc\r\n",
            401,
            "BadJwt",
        ),
        (
            "Authorization: ATPROTO-SPACE-CREDENTIAL abc\r\n",
            401,
            "BadJwt",
        ),
    ] {
        let lines = format!("{authorization}{rest}");
        let reply = here.server.ask("GET", &target, &lines, "");
        let want = (status, error.to_owned());
        assert_eq!(reply.error(), want, "{authorization}: {}", reply.text());
    }
}

#[test]
fn nobody_learns_from_a_forged_credential_whose_repo_is_in_a_space() {
    let author = Person::new("ann", "one.test");
    let quiet = Person::new("cat", "one.test");
    let authority = Person::new("ben", "two.test");
    let space = authority.space("secret");
    // Each is asked of a server of its own that has never heard of the space's
    // authority, so that both are as costly as they can be.
    let seen = [&author, &quiet].map(|person| {
        let world = World::new();
        let here = start(&world, "one.test", &[&author, &quiet]);
        authority.publish(&world);
        let note = json!({"$type": "com.example.note", "text": "hello"});
        here.server
            .write(&author, &space, "com.example.note/one", &note);
        // The authority is told of it, and is not there. That is forgotten.
        world.first_asked("https://two.test/");
        world.asked();
        *hold(&here.memory.spaces.identities) = Identities::new();
        let forged = syncer(
            &authority.with_key(Curve::K256, 5),
            &space,
            json!({"jti": "a"}),
        );
        let nobodys = syncer(
            &Person::new("nobody", "no.test"),
            &space,
            json!({
                "iss": authority.did, "jti": "b",
            }),
        );
        let mut answers = Vec::new();
        for syncer in [&forged, &forged, &nobodys] {
            let reply = here.show(syncer, &space, person);
            let mut headers = reply.headers.clone();
            headers.retain(|(name, _)| name != "date");
            let asked: Vec<_> = world.asked().iter().map(|asked| asked.at.clone()).collect();
            answers.push((reply.status, headers, reply.text(), asked));
        }
        // And both are let in with a good one, whatever is there to read.
        let good = here.show(&syncer(&authority, &space, json!({})), &space, person);
        assert_eq!(good.status, 200, "{}", good.text());
        answers
    });
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0][0].0, 401, "{:?}", seen[0]);
    assert!(seen[0][0].2.contains("BadJwtSignature"));
    assert_eq!(seen[0][0].3, [authority.at()]);
}

#[test]
fn a_use_that_was_good_costs_no_check_again_and_is_still_held_to_what_may_change() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let cat = Person::new("cat", "one.test");
    let here = start(&world, "one.test", &[&ann, &cat]);
    let authority = Person::new("ben", "two.test");
    authority.publish(&world);
    let space = authority.space("room");
    let reader = syncer(&authority, &space, json!({"jti": "the one"}));
    let headers = reader.headers(&ann.did);
    assert_eq!(here.read(&headers, &space, &ann.did).status, 200);
    assert_eq!((here.checks(), world.asked().len()), (1, 1));
    // The issuer's key is not looked at either: nobody can say what it is now.
    *hold(&here.memory.spaces.identities) = Identities::new();
    for _ in 0..3 {
        let again = here.read(&headers, &space, &ann.did);
        assert_eq!(again.status, 200, "{}", again.text());
        assert_eq!(again.json()["account"], ann.did);
    }
    // What it was good for is asked each time.
    let other_space = here.read(&headers, &authority.space("other"), &ann.did);
    assert_eq!(other_space.error(), (400, "InvalidCredential".into()));
    let other_repo = here.read(&headers, &space, &cat.did);
    assert_eq!(other_repo.error(), (401, "BadSpaceAudience".into()));
    assert_eq!((here.checks(), world.asked().len()), (1, 0));

    // Shown to someone else it is another use, and one byte changed is
    // another again.
    let for_cat = reader.headers(&cat.did);
    assert_eq!(here.read(&for_cat, &space, &cat.did).status, 200);
    assert_eq!((here.checks(), world.asked().len()), (2, 1));
    let swapped = headers.replace(&ann.did, &cat.did);
    let swapped = here.read(&swapped, &space, &cat.did);
    assert_eq!(swapped.error(), (401, "BadSpaceSignature".into()));
    assert_eq!(here.checks(), 3);

    // An account that leaves is not there any more, and one whose credential
    // was taken back is let in nowhere.
    here.server.deactivate(&cat);
    let gone = here.read(&for_cat, &space, &cat.did);
    assert_eq!(gone.error(), (400, "RepoDeactivated".into()));
    assert!(here.memory.spaces.revoke(&space, &["the one"], 0));
    let back = here.read(&headers, &space, &ann.did);
    assert_eq!(back.error(), (401, "CredentialRevoked".into()));
    assert_eq!(here.checks(), 3);
}

#[test]
fn a_use_is_forgotten_when_the_credential_ends() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let authority = Person::new("ben", "two.test");
    authority.publish(&world);
    let space = authority.space("room");
    let start = now();
    let reader = syncer(&authority, &space, json!({"iat": start, "exp": start + 60}));
    let headers = reader.headers(&ann.did);
    for (later, good) in [(0, true), (64, true), (65, false)] {
        here.set_clock(start + later);
        let reply = here.read(&headers, &space, &ann.did);
        let want = if good { (200, "") } else { (401, "JwtExpired") };
        assert_eq!(reply.error(), (want.0, want.1.into()), "after {later} s");
    }
}

#[test]
fn two_servers_know_each_others_people() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let ben = Person::new("ben", "two.test");
    let one = start(&world, "one.test", &[&ann]);
    let two = start(&world, "two.test", &[&ben]);
    let space = ann.space("room");
    let reader = syncer(&ann, &space, json!({}));
    // The server of a space's authority has its key, and any other asks.
    for (server, person, asks) in [(&one, &ann, 0), (&two, &ben, 1)] {
        let reply = server.show(&reader, &space, person);
        assert_eq!(reply.json()["account"], person.did, "{}", reply.text());
        let asked = world.asked();
        assert_eq!(asked.len(), asks, "{asked:?}");
        assert!(asked.iter().all(|a| a.by == "two.test" && a.at == ann.at()));
    }
    // And the same of what one of them sends the other.
    let token = word(&ben, &ann, json!({}));
    let body = json!({"space": space, "repo": ben.did, "repoRev": rev(0)}).to_string();
    let told = way(&world, "two.test")
        .ask(
            &Ask {
                method: "POST",
                url: "https://one.test/xrpc/com.atproto.space.testNotice",
                authorization: token.trim_end().strip_prefix("Authorization: "),
                headers: &[],
                json: body.as_bytes(),
            },
            Instant::now() + support::patience(),
        )
        .unwrap();
    assert_eq!(told.status, 200, "{:?}", String::from_utf8(told.body));
    let asked: Vec<_> = world.asked().into_iter().map(|a| (a.by, a.at)).collect();
    let want = [
        (
            "two.test",
            "https://one.test/xrpc/com.atproto.space.testNotice".into(),
        ),
        ("one.test", ben.at()),
    ];
    assert_eq!(asked, want.map(|(by, at)| (by.to_owned(), at)));
}

#[test]
fn a_host_is_read_from_by_whoever_has_a_credential_for_its_space() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&world);
    let ask = |of: &Person, shown_to: &Person| {
        let space = of.space("room");
        let reader = syncer(of, &space, json!({}));
        let target = format!("com.atproto.space.testWhoReadsHost?space={space}");
        let headers = reader.headers(&shown_to.did);
        here.server.ask("GET", &target, &headers, "")
    };
    let good = ask(&ann, &ann);
    assert_eq!(good.json(), json!({"account": ann.did}), "{}", good.text());
    // The key of an account here is known here.
    assert_eq!(world.asked().len(), 0);
    assert_eq!(ask(&ann, &ben).error(), (401, "BadSpaceAudience".into()));
    // What it says of a space that is not here is not that there is no repo.
    assert_eq!(ask(&ben, &ben).error(), (400, "SpaceNotFound".into()));
    assert_eq!(world.asked().len(), 0);
}

#[test]
fn an_account_reads_its_own_repo_and_nobody_elses() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let cat = Person::new("cat", "one.test");
    let here = start(&world, "one.test", &[&ann, &cat]);
    let app = Client::public(3);
    let session = here.server.sign_in(&ann, &app, "atproto");
    let read = |repo: &str| {
        let space = ann.space("room");
        session.get(&format!(
            "com.atproto.space.testWhoReads?space={space}&repo={repo}"
        ))
    };
    let own = read(&ann.did);
    assert_eq!(own.json(), json!({"syncer": false, "account": ann.did}));
    for other in [cat.did.as_str(), "did:plc:nobody"] {
        let refused = read(other);
        assert_eq!(refused.error(), (400, "RepoNotFound".into()), "{other}");
    }
}

#[test]
fn either_signature_there_is_for_a_request_is_good_and_for_a_token_that_is_kept_one() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    for (n, curve) in [Curve::K256, Curve::P256].into_iter().enumerate() {
        let authority = Person::new(&format!("ben{n}"), "two.test").with_key(curve, 7);
        authority.publish(&world);
        let space = authority.space("room");
        let mut reader = syncer(&authority, &space, json!({}));
        let high = reader.headers_with_high_s(&ann.did);
        assert_ne!(high, reader.headers(&ann.did));
        let reply = here.read(&high, &space, &ann.did);
        assert_eq!(reply.status, 200, "{curve:?}: {}", reply.text());
        // The issuer's own signature is made by a server and is the one of the
        // two that the protocol has everywhere.
        reader.credential = with_other_signature(curve, &reader.credential);
        let reply = here.show(&reader, &space, &ann);
        assert_eq!(reply.error(), (401, "BadJwtSignature".into()), "{curve:?}");

        // A notice comes from any server there is, whatever it signs with.
        let space = ann.space("room");
        let low = word(&authority, &ann, json!({}));
        for token in [&low, &with_other_signature(curve, &low)] {
            let reply = here.tell_of(token, &space, &authority);
            assert_eq!(reply.status, 200, "{curve:?}: {}", reply.text());
        }
        assert_ne!(low, with_other_signature(curve, &low));
    }
}

#[test]
fn a_key_that_was_changed_is_looked_up_at_the_first_signature_it_makes() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let old = Person::new("ben", "two.test");
    old.publish(&world);
    let space = old.space("room");
    let first = syncer(&old, &space, json!({}));
    assert_eq!(here.show(&first, &space, &ann).status, 200);
    assert_eq!(world.asked().len(), 1);

    // To a key on another curve, which the token says in its head.
    let new = old.with_key(Curve::P256, 9);
    new.publish(&world);
    let second = syncer(&new, &space, json!({"iat": now()}));
    let reply = here.show(&second, &space, &ann);
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(world.asked().len(), 1);
    // The new one is kept, and what the old one signs is no good from then
    // on. Nobody is asked about that: the document was read a moment ago.
    let late = syncer(&old, &space, json!({}));
    let reply = here.show(&late, &space, &ann);
    assert_eq!(reply.error(), (401, "BadJwtSignature".into()));
    assert_eq!(world.asked().len(), 0);

    // Changed again within the minute, it is not known to be wrong. A reader
    // that is told 401 throws a good credential away, so it is told to wait.
    let newest = old.with_key(Curve::K256, 10);
    newest.publish(&world);
    let third = syncer(&newest, &space, json!({"iat": now()}));
    asks_to_come_back(&here.show(&third, &space, &ann), 503);
    let token = word(&newest, &ann, json!({}));
    asks_to_come_back(&here.tell_of(&token, &ann.space("room"), &newest), 503);
    assert_eq!(world.asked().len(), 0);
}

#[test]
fn nobody_who_cannot_be_looked_up_is_told_that_they_are_wrong() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let known = Person::new("ben", "two.test");
    known.publish(&world);
    let known_space = known.space("room");
    let reader = syncer(&known, &known_space, json!({}));
    assert_eq!(here.show(&reader, &known_space, &ann).status, 200);
    let stranger = Person::new("dan", "two.test");
    stranger.publish(&world);
    let room = ann.space("room");
    let space = stranger.space("room");
    let read = |space: &str, by: &Person| here.show(&syncer(by, space, json!({})), space, &ann);
    let tell = |by: &Person| here.tell_of(&word(by, &ann, json!({})), &room, by);
    for ill in [
        Ill::Down,
        Ill::Says(500, None),
        Ill::Says(502, None),
        Ill::Says(530, None),
        Ill::Says(429, Some(5)),
    ] {
        world.make("plc.directory", ill);
        here.memory.skip_ms(3600 * 1000);
        asks_to_come_back(&read(&space, &stranger), 503);
        asks_to_come_back(&tell(&stranger), 503);
        // Whoever was known an hour ago still is.
        let reply = read(&known_space, &known);
        assert_eq!(reply.status, 200, "{ill:?}: {}", reply.text());
        // But what the old key does not check may have been made with a new
        // one, and that cannot be found out now.
        asks_to_come_back(&read(&known_space, &known.with_key(Curve::K256, 4)), 503);
    }
    // When it says that there is nobody, there is nobody. That has another
    // name for each kind of token, as at the reference.
    world.make("plc.directory", Ill::Says(404, None));
    here.memory.skip_ms(3600 * 1000);
    assert_eq!(read(&space, &stranger).error(), (401, "BadJwtIss".into()));
    assert_eq!(
        tell(&stranger).error(),
        (401, "AuthenticationRequired".into())
    );
}

#[test]
fn an_account_that_leaves_while_an_issuer_is_looked_up_is_not_read() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let authority = Person::new("ben", "two.test");
    authority.publish(&world);
    world.make("plc.directory", Ill::Slow(Duration::from_secs(1)));
    let space = authority.space("room");
    let reader = syncer(&authority, &space, json!({}));
    let reply = std::thread::scope(|scope| {
        let reading = scope.spawn(|| here.show(&reader, &space, &ann));
        world.first_asked(&authority.at());
        here.server.deactivate(&ann);
        reading.join().unwrap()
    });
    assert_eq!(reply.error(), (400, "RepoDeactivated".into()));
}

#[test]
fn a_directory_that_never_answers_holds_up_only_those_who_need_it() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let known = Person::new("ben", "two.test");
    known.publish(&world);
    let space = known.space("room");
    let reader = syncer(&known, &space, json!({}));
    assert_eq!(here.show(&reader, &space, &ann).status, 200);

    world.make("plc.directory", Ill::Slow(Duration::from_secs(60)));
    world.asked();
    let began = Instant::now();
    // Two from this network have a turn each, and as many wait for one.
    let hung: Vec<_> = (0..5)
        .map(|n| {
            let stranger = Person::new(&format!("dan{n}"), "two.test");
            let space = stranger.space("room");
            let headers = syncer(&stranger, &space, json!({})).headers(&ann.did);
            let mut stream = TcpStream::connect(here.server.address).unwrap();
            stream
                .set_read_timeout(Some(3 * support::patience()))
                .unwrap();
            write!(
                stream,
                "GET /xrpc/com.atproto.space.testWhoReads?space={space}&repo={} HTTP/1.1\r\n\
                 Host: one.test\r\n{headers}\r\n",
                ann.did
            )
            .unwrap();
            std::thread::spawn(move || {
                let reply = crate::oauth_support::read_reply(&mut stream, false);
                (reply, began.elapsed())
            })
        })
        .collect();
    support::until("the directory is asked twice", || {
        world.count_asked("https://plc.directory/") == 2
    });
    // Meanwhile someone who is known is served, with a use that is new, and
    // so is everyone who asks for something else.
    let asked = Instant::now();
    let fresh = syncer(&known, &space, json!({}));
    assert_eq!(here.show(&fresh, &space, &ann).status, 200);
    let about = here
        .server
        .ask("GET", "com.atproto.server.describeServer", "", "");
    assert_eq!(about.status, 200);
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(4), "{took:?}");

    let mut waited = Vec::new();
    for hung in hung {
        let (reply, took) = hung.join().unwrap();
        asks_to_come_back(&reply, 503);
        waited.push(took.as_secs());
    }
    waited.sort_unstable();
    // One found no place to wait in, two waited for as long as anyone does,
    // and two had the whole of a turn.
    assert!(
        waited[0] < 4 && waited[2] < 12 && waited[4] < 30,
        "{waited:?}"
    );
    assert!(waited[3] >= 19, "{waited:?}");
}

#[test]
fn a_network_that_has_a_stranger_looked_up_over_and_over_has_to_wait() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let room = ann.space("room");
    let mut last = 0;
    for n in 0..=300 {
        let stranger = Person::new(&format!("dan{n}"), "two.test");
        let reply = here.tell_of(&word(&stranger, &ann, json!({})), &room, &stranger);
        if n < 300 {
            assert_eq!(reply.status, 503, "{n}: {}", reply.text());
        } else {
            asks_to_come_back(&reply, 429);
        }
        last = n;
    }
    assert_eq!(last, 300);
}

/// One thing that can be wrong with a notice, in the order they are looked
/// at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Amiss {
    /// The header has three parts.
    Header,
    /// The token has four.
    Form,
    /// It is a token of another kind.
    Type,
    /// It is for another method.
    Method,
    /// It is over.
    Expired,
    /// It is from someone else than whose repo it is.
    Issuer,
    /// It is for someone else than whose space it is.
    Audience,
    /// The space is of nobody here.
    Nobody,
    /// The revision has yet to come.
    Future,
    /// The issuer has sent as many as it may.
    Many,
    /// It is not signed by its issuer.
    Key,
}

/// Every one of them, with what is answered.
const AMISS: [(Amiss, u16, &str); 11] = [
    (Amiss::Header, 400, "InvalidToken"),
    (Amiss::Form, 401, "BadJwt"),
    (Amiss::Type, 401, "BadJwtType"),
    (Amiss::Method, 401, "BadJwtLexiconMethod"),
    (Amiss::Expired, 401, "JwtExpired"),
    (Amiss::Issuer, 403, "Forbidden"),
    (Amiss::Audience, 403, "Forbidden"),
    (Amiss::Nobody, 400, "SpaceNotFound"),
    (Amiss::Future, 400, "FutureRev"),
    (Amiss::Many, 429, "RateLimitExceeded"),
    (Amiss::Key, 401, "BadJwtSignature"),
];

/// Sends word from `writer` to `authority` with these things wrong.
fn amiss(here: &Here, authority: &Person, writer: &Person, faults: &[Amiss]) -> Reply {
    let has = |fault| faults.contains(&fault);
    let (other, busy) = (Person::new("eve", "x.test"), Person::new("busy", "x.test"));
    let writer = if has(Amiss::Many) { &busy } else { writer };
    let of = if has(Amiss::Nobody) {
        &other
    } else {
        authority
    };
    let space = of.space("room");
    let method = if has(Amiss::Method) {
        "getRepo"
    } else {
        "testNotice"
    };
    let ended = has(Amiss::Expired);
    let mut claims = json!({
        "iss": if has(Amiss::Issuer) { &other.did } else { &writer.did },
        "aud": if has(Amiss::Audience) { "did:plc:else" } else { &of.did },
        "lxm": format!("com.atproto.space.{method}"),
        "iat": before(),
        "exp": if ended { now() - 10 } else { now() + 60 },
    });
    claims["jti"] = "one".into();
    let typ = if has(Amiss::Type) { "at+jwt" } else { "JWT" };
    let key = if has(Amiss::Key) {
        &other.key
    } else {
        &writer.key
    };
    let mut token = sign(key, &json!({"typ": typ, "alg": "ES256K"}), &claims);
    if has(Amiss::Form) {
        token += ".more";
    }
    if has(Amiss::Header) {
        token += " more";
    }
    let body = json!({
        "space": space,
        "repo": writer.did,
        "repoRev": rev(if has(Amiss::Future) { 400 } else { 200 }),
    });
    here.tell(
        "testNotice",
        &format!("Authorization: Bearer {token}\r\n"),
        &body,
    )
}

#[test]
fn a_notice_is_refused_for_the_first_thing_that_is_wrong_with_it() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let writer = Person::new("ben", "two.test");
    writer.publish(&world);
    let busy = Person::new("busy", "x.test");
    busy.publish(&world);
    fill(&here, &busy, 1500);
    let good = amiss(&here, &ann, &writer, &[]);
    assert_eq!(good.status, 200, "{}", good.text());
    assert_eq!(world.asked().len(), 1);
    for (at, (fault, status, error)) in AMISS.iter().enumerate() {
        let want = (*status, (*error).to_owned());
        let with_all_after: Vec<Amiss> = AMISS[at..].iter().map(|(fault, ..)| *fault).collect();
        for faults in [
            &with_all_after[..1],
            &with_all_after[..with_all_after.len().min(2)],
            &with_all_after,
        ] {
            let reply = amiss(&here, &ann, &writer, faults);
            assert_eq!(reply.error(), want, "{faults:?}: {}", reply.text());
            assert_eq!(reply.header("www-authenticate"), None, "{fault:?}");
        }
        let asked = world.asked().len();
        assert_eq!(asked > 0, *fault == Amiss::Key, "{fault:?}: {asked}");
    }
}

/// Has the server believe that so many notices came from someone.
fn fill(here: &Here, from: &Person, n: usize) {
    let now_ms = here.memory.now_ms();
    let mut counts = hold(&here.memory.spaces.writes);
    for _ in 0..n {
        counts.count(&from.did, None, now_ms);
    }
}

#[test]
fn a_notice_that_is_not_quite_a_service_token_is_refused() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&world);
    let room = ann.space("room");
    let (did, pds) = (ann.did.clone(), format!("{}#atproto_pds", ann.did));
    for (more, status, error) in [
        (json!({}), 200, ""),
        // Either way of naming the host of a space, and no other.
        (json!({"aud": did}), 200, ""),
        (
            json!({"aud": format!("{did}#atproto_space")}),
            403,
            "Forbidden",
        ),
        (json!({"aud": format!("{pds}x")}), 403, "Forbidden"),
        (json!({"aud": null}), 403, "Forbidden"),
        (json!({"aud": [did]}), 403, "Forbidden"),
        // Its issuer is the writer, and no service of theirs.
        (
            json!({"iss": format!("{}#atproto_pds", ben.did)}),
            403,
            "Forbidden",
        ),
        (json!({"iss": "someone"}), 401, "BadJwtIss"),
        (json!({"iss": null}), 401, "BadJwtIss"),
        (json!({"lxm": null}), 401, "BadJwtLexiconMethod"),
        (json!({"exp": null}), 401, "BadJwt"),
        (json!({"exp": "soon"}), 401, "BadJwt"),
        (json!({"exp": -1}), 401, "BadJwt"),
        (json!({"exp": now() + 3590}), 200, ""),
        (json!({"exp": now() + 3700}), 401, "BadJwt"),
        // The clocks of two servers are never quite the same.
        (json!({"exp": now() - 3}), 200, ""),
        (json!({"exp": now() - 6}), 401, "JwtExpired"),
        // Neither has to be there, and they are not looked at.
        (json!({"iat": null, "jti": null}), 200, ""),
        (json!({"iat": now() + 500}), 200, ""),
    ] {
        let reply = here.tell_of(&word(&ben, &ann, more.clone()), &room, &ben);
        assert_eq!(
            reply.error(),
            (status, error.into()),
            "{more}: {}",
            reply.text()
        );
    }
    let missing = here.tell_of("", &room, &ben);
    assert_eq!(missing.error(), (401, "MissingJwt".into()));
    let other = word(&ben, &ann, json!({})).replace("Bearer", "DPoP");
    assert_eq!(
        here.tell_of(&other, &room, &ben).error(),
        (401, "MissingJwt".into())
    );
    // One without a type is a service token, as the oldest there are.
    let claims = json!({
        "iss": ben.did, "aud": did, "lxm": "com.atproto.space.testNotice", "exp": now() + 60,
    });
    for (header, good) in [
        (json!({"alg": "ES256K"}), true),
        (json!({"alg": "ES256K", "typ": 1}), false),
        (json!({"alg": "none"}), false),
    ] {
        let token = sign(&ben.key, &header, &claims);
        let line = format!("Authorization: Bearer {token}\r\n");
        let reply = here.tell_of(&line, &room, &ben);
        assert_eq!(reply.status == 200, good, "{header}: {}", reply.text());
        assert!(good || reply.status == 401, "{header}: {}", reply.text());
    }
    let long = word(&ben, &ann, json!({"more": "x".repeat(8000)}));
    assert_eq!(
        here.tell_of(&long, &room, &ben).error(),
        (401, "BadJwt".into())
    );
}

#[test]
fn a_notice_says_what_is_known_of_the_space_and_of_the_writer() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let people = ["ben", "cat", "dan"].map(|name| Person::new(name, "two.test"));
    for person in &people {
        person.publish(&world);
    }
    let [ben, cat, dan] = &people;
    let kept = ann.space("kept");
    let policy = support::by_members(false, false);
    here.server.keep_space(
        &ann,
        &kept,
        &policy,
        &[(ben, true, true), (cat, true, false)],
    );
    let missing = ann.space("missing");
    for (space, writer, hosted, writes) in [
        (&kept, ben, true, json!(true)),
        (&kept, cat, true, json!(false)),
        (&kept, dan, true, json!(null)),
        (&missing, ben, false, json!(null)),
    ] {
        let reply = here.tell_of(&word(writer, &ann, json!({})), space, writer);
        let want = json!({"hosted": hosted.then_some(space), "writes": writes});
        assert_eq!(reply.json(), want, "{}", reply.text());
    }
}

/// One who is on the way to another server may have taken the space along.
/// Whoever brings word is to bring it there, and is not told that the space
/// never was, nor whether it is known here. It counts all the same.
#[test]
fn word_for_somebody_who_is_not_active_is_to_come_again_whatever_it_is_about() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let (ben, cat) = (
        Person::new("ben", "two.test"),
        Person::new("cat", "two.test"),
    );
    ben.publish(&world);
    cat.publish(&world);
    let [kept, deleted, missing] = ["kept", "deleted", "missing"].map(|skey| ann.space(skey));
    let policy = support::by_members(false, false);
    for space in [&kept, &deleted] {
        here.server
            .keep_space(&ann, space, &policy, &[(&ben, true, true)]);
    }
    let account = here.server.account(&ann);
    let store = here.server.store();
    let gone = store
        .hosted_space(SpaceRef::new(&deleted).unwrap())
        .unwrap();
    store
        .space_delete(&gone.unwrap(), now() * 1_000_000)
        .unwrap();
    here.server.deactivate(&ann);
    assert!(store.account_status(&account).unwrap().is_some());
    let answer = |who: &Person, by: &Person, space: &str| {
        let token = word(by, &ann, json!({"iss": who.did, "iat": before()}));
        let reply = here.tell_of(&token, space, who);
        (
            reply.status,
            reply.header("retry-after").map(str::to_owned),
            reply.text(),
        )
    };
    let first = answer(&ben, &ben, &kept);
    assert_eq!(
        (first.0, first.1.as_deref()),
        (503, Some("60")),
        "{}",
        first.2
    );
    for who in [&ben, &cat] {
        for space in [&kept, &deleted, &missing] {
            assert_eq!(answer(who, who, space), first, "{space}");
        }
    }
    let forged = answer(&ben, &cat, &kept);
    assert_eq!(forged.0, 401, "{}", forged.2);
    fill(&here, &ben, 1500 - 4);
    assert_eq!(answer(&ben, &ben, &kept).0, 429);
}

#[test]
fn a_forged_notice_is_not_counted_and_an_honest_one_is() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&world);
    let room = ann.space("room");
    let from = |key: &Person| here.tell_of(&word(key, &ann, json!({"iat": before()})), &room, &ben);
    assert_eq!(from(&ben).status, 200);
    fill(&here, &ben, 1497);
    let forger = ben.with_key(Curve::K256, 6);
    for _ in 0..20 {
        assert_eq!(from(&forger).error(), (401, "BadJwtSignature".into()));
    }
    assert_eq!(from(&ben).status, 200);
    assert_eq!(from(&ben).status, 200);
    asks_to_come_back(&from(&ben), 429);
    asks_to_come_back(&from(&forger), 429);
    // It is this issuer's count, and nobody else's.
    let cat = Person::new("cat", "two.test");
    cat.publish(&world);
    let reply = here.tell_of(&word(&cat, &ann, json!({})), &room, &cat);
    assert_eq!(reply.status, 200, "{}", reply.text());
}

#[test]
fn a_crowd_of_strangers_at_a_space_does_not_keep_its_members_out() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let member = Person::new("ben", "two.test");
    let stranger = Person::new("cat", "two.test");
    member.publish(&world);
    stranger.publish(&world);
    let (kept, missing) = (ann.space("kept"), ann.space("missing"));
    let policy = support::by_members(true, true);
    here.server
        .keep_space(&ann, &kept, &policy, &[(&member, true, true)]);
    let from = |person: &Person, space: &str| {
        let token = word(person, &ann, json!({}));
        here.tell_of(&token, space, person)
    };
    for space in [&kept, &missing] {
        let now_ms = here.memory.now_ms();
        for n in 0..599 {
            let mut counts = hold(&here.memory.spaces.writes);
            assert!(counts.count(&format!("did:plc:{n}"), Some(space), now_ms));
        }
        // It is the same whether there is such a space or not.
        assert_eq!(from(&stranger, space).status, 200);
        asks_to_come_back(&from(&stranger, space), 429);
    }
    assert_eq!(from(&member, &kept).status, 200);
    asks_to_come_back(&from(&member, &missing), 429);
}

#[test]
fn word_of_credentials_taken_back_is_taken_from_the_spaces_authority_alone() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let cat = Person::new("cat", "one.test");
    let here = start(&world, "one.test", &[&ann, &cat]);
    let ben = Person::new("ben", "two.test");
    let eve = Person::new("eve", "two.test");
    ben.publish(&world);
    eve.publish(&world);
    let space = ben.space("room");
    let note = json!({"$type": "com.example.note"});
    here.server
        .write(&ann, &space, "com.example.note/one", &note);
    let tell = |by: &Person, aud: &str, more: Json| {
        let token = by.service_token(aud, "com.atproto.space.testRevoked", more);
        here.tell("testRevoked", &token, &json!({"space": space}))
    };
    let told = |to: &Person| tell(&ben, &to.did, json!({}));
    assert_eq!(told(&ann).json(), json!({"hasRepo": true}));
    // Cat has none there, and Ann, who lives here too, has.
    assert_eq!(told(&cat).json(), json!({"hasRepo": true}));
    let token = ben.service_token(&cat.did, "com.atproto.space.testRevoked", json!({}));
    let empty = json!({"space": ben.space("empty")});
    let reply = here.tell("testRevoked", &token, &empty);
    assert_eq!(reply.json(), json!({"hasRepo": false}));
    assert_eq!(
        tell(&eve, &ann.did, json!({})).error(),
        (403, "Forbidden".into())
    );
    for aud in ["did:plc:nobody", "x", &format!("{}#atproto_pds", ann.did)] {
        let reply = tell(&ben, aud, json!({}));
        assert_eq!(reply.error(), (403, "Forbidden".into()), "{aud}");
    }
    let forged = json!({"iss": ben.did, "iat": before()});
    let reply = tell(&eve, &ann.did, forged);
    assert_eq!(reply.error(), (401, "BadJwtSignature".into()));
    let other = ben.service_token(&ann.did, "com.atproto.space.testNotice", json!({}));
    let reply = here.tell("testRevoked", &other, &json!({"space": space}));
    assert_eq!(reply.error(), (401, "BadJwtLexiconMethod".into()));
    // However many notices of the other kind came, these are heard.
    fill(&here, &ben, 1500);
    assert_eq!(told(&ann).status, 200);
}

#[test]
fn a_token_that_is_good_once_is_refused_by_the_name_its_kind_has() {
    let world = World::new();
    let here = start(&world, "one.test", &[]);
    let send = |kind: &str, jti: &str, iat: Json, exp: u64| {
        let body = json!({
            "kind": kind, "issuer": "did:plc:ben", "jti": jti, "iat": iat, "exp": exp,
        });
        here.tell("testOnce", "", &body)
    };
    for (kind, name) in [
        ("delegation", "InvalidDelegationToken"),
        ("attestation", "InvalidClientAttestation"),
    ] {
        let refused = (400, name.to_owned());
        // It was made after this server began, or it may have been used.
        here.set_clock(now() + 10);
        let soon = now() + 60;
        assert_eq!(send(kind, "a", json!(now() + 12), soon).status, 200);
        assert_eq!(send(kind, "a", json!(now() + 12), soon).error(), refused);
        assert_eq!(send(kind, "b", json!(now() - 600), soon).error(), refused);
        assert_eq!(send(kind, "b", json!(null), soon).error(), refused);
        assert_eq!(
            send(kind, "b", json!(now() + 12), now() + 700).error(),
            refused
        );
    }
    for n in 1..128 {
        let reply = send(
            "delegation",
            &format!("c{n}"),
            json!(now() + 12),
            now() + 60,
        );
        assert_eq!(reply.status, 200, "{n}: {}", reply.text());
    }
    asks_to_come_back(&send("delegation", "d", json!(now() + 12), now() + 60), 429);
}

/// The path of a request for a MAC over `covered`.
fn mac_path(space: &str, repo: &str, kind: &str, covered: &str) -> String {
    let covered = form(&[("covered", covered)]).replace('+', "%20");
    format!("com.atproto.space.testWhoReads?space={space}&repo={repo}&mac={kind}&{covered}")
}

#[test]
fn a_reader_with_a_credential_has_to_ask_for_a_mac_and_an_account_may() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let authority = Person::new("ben", "two.test");
    authority.publish(&world);
    let space = authority.space("room");
    let reader = syncer(&authority, &space, json!({}));
    let app = Client::public(4);
    let session = here.server.sign_in(&ann, &app, "atproto");
    let own =
        |headers: &str, path: &str| session.call("GET", &format!("/xrpc/{path}"), headers, "");
    for (mac, kind, other) in [
        (Mac::Commit, "commit", Mac::Record),
        (Mac::Record, "record", Mac::Commit),
    ] {
        let path = mac_path(&space, &ann.did, kind, "a=\"what it says\"");
        for reply in [
            reader.read(&here.server, &ann, &path, Some(mac)),
            own(&reader.accept(mac), &path),
        ] {
            assert_eq!(reply.status, 200, "{}", reply.text());
            let over = reader.check(&reply, &ann, mac);
            assert_eq!(over.as_deref(), Ok("a=\"what it says\""));
            // It is hers and nobody else's.
            assert!(reader.check(&reply, &authority, mac).is_err());
        }
        // Not asked for, or only for what this method has not.
        for asked in [None, Some(other)] {
            let reply = reader.read(&here.server, &ann, &path, asked);
            assert_eq!(reply.error(), (400, "InvalidSpaceMac".into()));
            assert!(reply.text().contains(mac.header()), "{}", reply.text());
            let asked = asked.map(|mac| reader.accept(mac)).unwrap_or_default();
            let reply = own(&asked, &path);
            assert_eq!(reply.status, 200, "{}", reply.text());
            assert_eq!(reply.header("signature"), None);
        }
        // One that is wrong is wrong whoever asks.
        for wrong in ["mac=(", "mac=()", "mac=(\"date\";sf)"] {
            let tag = format!(";tag=\"{}\"", mac.header());
            let line = format!("Accept-Signature: {wrong}{tag}\r\n");
            let headers = reader.headers(&ann.did) + &line;
            let reply = here.server.ask("GET", &path, &headers, "");
            assert_eq!(reply.error(), (400, "InvalidSpaceMac".into()), "{wrong}");
            assert_eq!(own(&line, &path).error(), (400, "InvalidSpaceMac".into()));
        }
    }
}

#[test]
fn an_account_with_no_key_for_it_is_said_to_have_none() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[]);
    let store = here.server.store();
    store
        .create_account(&ann.did, &ann.key, now() * 1_000_000)
        .unwrap();
    let authority = Person::new("ben", "two.test");
    authority.publish(&world);
    let space = authority.space("room");
    let reader = syncer(&authority, &space, json!({}));
    let path = mac_path(&space, &ann.did, "commit", "a=1");
    let reply = reader.read(&here.server, &ann, &path, Some(Mac::Commit));
    assert_eq!(reply.error(), (400, "InvalidSpaceMac".into()));
    assert!(
        reply.text().contains("has no key for spaces yet"),
        "{}",
        reply.text()
    );
}

/// One of the files of `tests/vectors/spaces`.
fn vectors(name: &str) -> Json {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/vectors/spaces/");
    let text = std::fs::read(format!("{folder}{name}")).unwrap();
    serde_json::from_slice(&text).unwrap()
}

/// The account whose repo the vectors read, and the authority of the space
/// they read it in, with the vectors' keys.
fn vector_people() -> (Person, Person) {
    let keys = vectors("keys.json");
    let key = |name: &str, curve| {
        let hex = keys["keys"][name]["private"].as_str().unwrap();
        let byte = u8::from_str_radix(&hex[..2], 16).unwrap();
        assert_eq!(hex, format!("{byte:02x}").repeat(32));
        SigningKey::from_bytes(curve, &[byte; 32]).unwrap()
    };
    let person = |did: &str, host: &str, signs: &str| Person {
        did: keys[did].as_str().unwrap().into(),
        handle: format!("{did}.{host}"),
        host: host.into(),
        key: key(signs, Curve::K256),
        kem: key("kemP256", Curve::P256),
    };
    (
        person("user", "one.test", "userK256"),
        person("authority", "two.test", "authorityK256"),
    )
}

/// The requests this answers otherwise than the vectors have it, and whether
/// it takes them. `solarpds-space` has why each of the first six is so.
const OTHERWISE: [(&str, bool); 7] = [
    ("x=1.0 signed as 1.0, as RFC 9651 has it", true),
    ("x=1.0 signed as 1, as the reference writes it", false),
    (
        "byte sequence parameter without padding, signed with it",
        true,
    ),
    (
        "byte sequence parameter without padding, signed as written",
        false,
    ),
    ("two audiences on one line, signed so", false),
    ("another signature whose base64 is short", false),
    // White space around a header's value is no part of it, and is gone before
    // anyone looks at it.
    ("tab in front", true),
];

#[test]
fn every_request_the_reference_made_is_let_in_or_refused_as_it_would() {
    let (user, authority) = vector_people();
    let world = World::new();
    let here = start(&world, "one.test", &[&user]);
    authority.publish(&world);
    let keys = vectors("keys.json");
    here.set_clock(keys["now"].as_u64().unwrap());
    let space = keys["space"].as_str().unwrap();
    let file = vectors("credential-signature.json");
    let (mut good, mut refused) = (0, 0);
    for case in file["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        // A header that Node gives as a list came on several lines, or on one.
        let headers: String = case["headers"]
            .as_object()
            .unwrap()
            .iter()
            .flat_map(|(name, value)| {
                let lines = value.as_array().cloned().unwrap_or(vec![value.clone()]);
                let line = |value: Json| format!("{name}: {}\r\n", value.as_str().unwrap());
                lines.into_iter().map(line).collect::<Vec<_>>()
            })
            .collect();
        let reply = here.read(&headers, space, &user.did);
        let otherwise = OTHERWISE.iter().find(|(there, _)| *there == name);
        let good_there = case["accepted"] == true || name == "header given as an array";
        if otherwise.map_or(good_there, |(_, good)| *good) {
            assert_eq!(reply.status, 200, "{name}: {}", reply.text());
            good += 1;
        } else {
            // With nothing to say who asks it may be the account itself, whose
            // session has run out.
            let (status, error) = match name {
                "no authorization" => (401, "AuthMissing"),
                "empty authorization" => (400, "InvalidToken"),
                _ => (401, "BadSpaceSignature"),
            };
            assert_eq!(
                reply.error(),
                (status, error.into()),
                "{name}: {}",
                reply.text()
            );
            refused += 1;
        }
    }
    assert_eq!((good, refused), (28, 58));
    assert_eq!(world.asked().len(), 1);
}

#[test]
fn every_mac_the_reference_asked_for_is_answered_or_refused_as_it_would() {
    let (user, authority) = vector_people();
    let world = World::new();
    let here = start(&world, "one.test", &[&user]);
    authority.publish(&world);
    let space = authority.space("room");
    let reader = syncer(&authority, &space, json!({}));
    let app = Client::public(5);
    let session = here.server.sign_in(&user, &app, "atproto");
    let file = vectors("mac.json");
    let kind = |case: &Json| {
        let profile = case["profile"].as_str().unwrap();
        profile.strip_prefix("atproto-space-").unwrap().to_owned()
    };
    let (mut made, mut none, mut refused) = (0, 0, 0);
    for case in file["requests"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let line = match case["accept_signature"].as_str() {
            Some(asked) => format!("Accept-Signature: {asked}\r\n"),
            None => String::new(),
        };
        let path = mac_path(&space, &user.did, &kind(case), "a=1");
        let headers = reader.headers(&user.did) + &line;
        let syncers = here.server.ask("GET", &path, &headers, "");
        let own = session.call("GET", &format!("/xrpc/{path}"), &line, "");
        if case["found"] == true && case["usable"] == true {
            for reply in [syncers, own] {
                assert_eq!(reply.status, 200, "{name}: {}", reply.text());
                assert!(reply.header("signature").is_some(), "{name}");
            }
            made += 1;
        } else if case["accepted"] == true && case["found"] == false {
            assert_eq!(syncers.error(), (400, "InvalidSpaceMac".into()), "{name}");
            assert_eq!((own.status, own.header("signature")), (200, None), "{name}");
            none += 1;
        } else {
            for reply in [syncers, own] {
                assert_eq!(reply.error(), (400, "InvalidSpaceMac".into()), "{name}");
            }
            refused += 1;
        }
    }
    assert_eq!((made, none, refused), (11, 7, 28));

    let answers = file["responses"].as_array().unwrap();
    for case in answers {
        let name = case["name"].as_str().unwrap();
        let headers = case["headers"].as_object().unwrap();
        let covered = headers[case["profile"].as_str().unwrap()].as_str().unwrap();
        let path = mac_path(&space, &user.did, &kind(case), covered);
        let asked = case["accept_signature"].as_str().unwrap();
        let line = format!("Accept-Signature: {asked}\r\n");
        let reply = here
            .server
            .ask("GET", &path, &(reader.headers(&user.did) + &line), "");
        for (header, value) in headers {
            assert_eq!(reply.header(header), value.as_str(), "{name}: {header}");
        }
    }
    assert_eq!(answers.len(), 3);
}

#[path = "review31_truth_caller.rs"]
mod review31_truth_caller;
