//! Who may ask what of someone who takes part in a space: every method of
//! theirs asked by every kind of caller, and what those learn who may not.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{NOTE, note, target};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_syntax::SpaceRef;
use space_support::oauth::{Client, Reply, now};
use space_support::syncer::{Mac, Syncer};
use space_support::{Person, Server, Session, World, start};

/// The methods, and how each is asked for something that is there.
const METHODS: [(&str, Ask); 14] = [
    ("createRecord", Ask::Write),
    ("putRecord", Ask::Write),
    ("deleteRecord", Ask::Write),
    ("applyWrites", Ask::Write),
    ("clearRecords", Ask::Write),
    ("getRecord", Ask::Read(Some(Mac::Record))),
    ("listRecords", Ask::Read(None)),
    ("getLatestCommit", Ask::Read(Some(Mac::Commit))),
    ("listRepoOps", Ask::Read(Some(Mac::Commit))),
    ("getRepo", Ask::Read(Some(Mac::Commit))),
    ("listBlobs", Ask::Read(None)),
    ("getBlob", Ask::Read(None)),
    ("listSpaces", Ask::Own),
    ("getDelegationToken", Ask::Own),
];

/// What kind of question a method is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// It changes the repo.
    Write,
    /// It reads the repo, with a MAC of this kind or none.
    Read(Option<Mac>),
    /// It is about the account.
    Own,
}

/// What of `said` a method is answered with.
fn said_of(said: Said, method: &str, ask: Ask) -> (u16, &'static str) {
    let [writes, reads, spaces, token] = said;
    match ask {
        Ask::Write => writes,
        Ask::Read(_) => reads,
        Ask::Own if method == "listSpaces" => spaces,
        Ask::Own => token,
    }
}

/// Ann and Ben, who have an account each on one server and have both written
/// in a space of Kay's, whose host is somewhere else.
struct Scene {
    /// The server.
    server: Server,
    /// The one who is asked about.
    ann: Person,
    /// Another account of the server.
    ben: Person,
    /// The space's authority.
    kay: Person,
    /// Somebody with a space of their own.
    zed: Person,
    /// The space.
    space: String,
    /// The CID of a blob of Ann's in it.
    cid: String,
}

impl Scene {
    /// Sets it up. Ann's repo has one record in the space, at `one`.
    fn new() -> Scene {
        let world = World::new();
        let people = ["ann", "ben"].map(|name| Person::new(name, "home.test"));
        let [ann, ben] = people;
        let [kay, zed] = ["kay", "zed"].map(|name| Person::new(name, "far.test"));
        kay.publish(&world);
        zed.publish(&world);
        let server = start(&world, "home.test", &[&ann, &ben]);
        let space = kay.space("main");
        let scene = Scene {
            server,
            ann,
            ben,
            kay,
            zed,
            space,
            cid: Cid::of_raw(b"a picture").to_string(),
        };
        scene.set_back();
        scene
    }

    /// Puts Ann's repo back as it was, after a write that was let through.
    fn set_back(&self) {
        let store = self.server.store();
        let account = self.server.account(&self.ann);
        let mut file = &b"a picture"[..];
        store
            .upload_blob(&account, &mut file, "image/png", now() * 1_000_000)
            .unwrap();
        let blob = json!({
            "$type": "blob",
            "ref": {"$link": self.cid},
            "mimeType": "image/png",
            "size": 9,
        });
        let record = json!({"$type": NOTE, "text": "one", "picture": blob});
        let path = format!("{NOTE}/one");
        self.server.write(&self.ann, &self.space, &path, &record);
    }

    /// Has Kay take the credential of this id back.
    fn revoke(&self, jti: &str) {
        let now = now() * 1_000_000;
        let store = self.server.store();
        store.space_revoke(&self.space, &[jti], now).unwrap();
    }

    /// The revision Ann's repo in the space is at.
    fn rev(&self) -> String {
        let account = self.server.account(&self.ann);
        let space = SpaceRef::new(&self.space).unwrap();
        let head = self.server.store().space_head(&account, space).unwrap();
        head.unwrap().rev.to_string()
    }

    /// Asks something of Ann's with these header lines, in this space.
    fn ask_in(&self, space: &str, method: &str, ask: Ask, by: &By<'_>) -> Reply {
        let more: &[(&str, &str)] = match method {
            "getRecord" => &[("collection", NOTE), ("rkey", "one")],
            "getBlob" => &[("cid", &self.cid)],
            _ => &[],
        };
        let did = self.ann.did.as_str();
        let (http, target, body) = match ask {
            Ask::Write => {
                let mut input = json!({"space": space, "repo": did});
                let rest = match method {
                    "createRecord" => json!({"collection": NOTE, "record": note("new")}),
                    "putRecord" => {
                        json!({"collection": NOTE, "rkey": "one", "record": note("over")})
                    }
                    "deleteRecord" => json!({"collection": NOTE, "rkey": "one"}),
                    "applyWrites" => json!({"writes": [{
                        "$type": "com.atproto.space.applyWrites#delete",
                        "collection": NOTE,
                        "rkey": "one",
                    }]}),
                    _ => json!({}),
                };
                space_support::put_over(&mut input, rest);
                let target = format!("com.atproto.space.{method}");
                ("POST", target, input.to_string())
            }
            Ask::Read(_) => {
                let mut all = vec![("space", space), ("repo", did)];
                all.extend_from_slice(more);
                ("GET", target(method, &all), String::new())
            }
            Ask::Own => {
                let all: &[(&str, &str)] = match method {
                    "getDelegationToken" => &[("space", space)],
                    _ => &[("spaceType", "com.example.room")],
                };
                ("GET", target(method, all), String::new())
            }
        };
        let kind = match ask {
            Ask::Write => "Content-Type: application/json\r\n",
            _ => "",
        };
        match by {
            By::App(session) => {
                let path = format!("/xrpc/{target}");
                session.call(http, &path, kind, &body)
            }
            By::Headers(lines) => self
                .server
                .ask(http, &target, &format!("{lines}{kind}"), &body),
            By::Syncer(syncer, audience) => {
                let mut lines = syncer.headers(audience);
                if let Ask::Read(Some(mac)) = ask {
                    lines += &syncer.accept(mac);
                }
                self.server
                    .ask(http, &target, &format!("{lines}{kind}"), &body)
            }
        }
    }

    /// The same in the space Ann wrote in.
    fn ask(&self, method: &str, ask: Ask, by: &By<'_>) -> Reply {
        self.ask_in(&self.space, method, ask, by)
    }
}

/// How somebody shows who they are.
enum By<'a> {
    /// By an app someone is signed in to.
    App(Session<'a>),
    /// By these header lines.
    Headers(String),
    /// By a credential, shown to this audience.
    Syncer(Box<Syncer>, String),
}

/// What becomes of a question: what is answered to the five that write, to
/// the seven that read, to `listSpaces` and to `getDelegationToken`.
type Said = [(u16, &'static str); 4];

/// An answer that is no refusal.
const GOOD: (u16, &str) = (200, "");
/// What an app is told that the person did not let do it.
const LACKS: (u16, &str) = (403, "ScopeMissingError");

/// Every kind of caller, what they are called and what each is told.
fn callers(scene: &Scene) -> Vec<(&'static str, By<'_>, Said)> {
    let app = |person: &Person, scope: &str| {
        // Each signs in to an app of its own, which lives as long as the
        // tests do.
        static SEED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
        let seed = SEED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let app: &'static Client = Box::leak(Box::new(Client::public(seed)));
        By::App(scene.server.sign_in(person, app, scope))
    };
    let syncer = |seed: u8, space: &str, more: Value| {
        let mut syncer = Syncer::new(seed);
        syncer.forge(&scene.kay, space, more);
        Box::new(syncer)
    };
    let ann = scene.ann.did.clone();
    let good = syncer(1, &scene.space, json!({}));
    let room = "space:com.example.room?authority=*";
    let missing = (401, "AuthMissing");
    let mut all = vec![
        (
            "her own app that may do all there is",
            app(&scene.ann, home::EVERYTHING),
            [GOOD; 4],
        ),
        (
            "her own app that may only read all of it",
            app(&scene.ann, &format!("atproto {room}&action=read")),
            [LACKS, GOOD, GOOD, GOOD],
        ),
        (
            "her own app that may only read what is hers",
            app(&scene.ann, &format!("atproto {room}&action=read_self")),
            [LACKS, GOOD, GOOD, LACKS],
        ),
        (
            "her own app that may only write",
            app(
                &scene.ann,
                &format!(
                    "atproto {room}&collection={NOTE}&action=create&action=update&action=delete"
                ),
            ),
            [GOOD, LACKS, LACKS, LACKS],
        ),
        (
            "her own app that was let into another kind of space",
            app(
                &scene.ann,
                "atproto space:com.example.hall?authority=*&collection=*",
            ),
            [LACKS; 4],
        ),
        (
            "her own app that was let into her own spaces and not Kay's",
            app(&scene.ann, "atproto space:*?collection=*"),
            [LACKS; 4],
        ),
        (
            "her own app that may do all there is outside of spaces",
            app(
                &scene.ann,
                "atproto transition:generic transition:chat.bsky repo:* blob:*/* rpc:*?aud=*",
            ),
            [LACKS; 4],
        ),
        (
            "another's app",
            app(&scene.ben, home::EVERYTHING),
            [(403, "Forbidden"), (400, "RepoNotFound"), GOOD, GOOD],
        ),
        (
            "an app password of hers",
            By::Headers(scene.server.app_password(&scene.ann)),
            [(400, "InvalidToken"); 4],
        ),
        ("nobody", By::Headers(String::new()), [missing; 4]),
        (
            "someone with a token that is none",
            By::Headers("Authorization: Bearer x.y.z\r\n".into()),
            [(400, "InvalidToken"); 4],
        ),
    ];
    // Whoever has a credential reads, and cannot write or ask for her: there
    // it is not even a token.
    let token = (400, "InvalidToken");
    let other = scene.kay.space("other");
    for (what, by, reads) in [
        ("a credential", By::Syncer(good, ann.clone()), GOOD),
        (
            "a credential for another space",
            By::Syncer(syncer(2, &other, json!({})), ann.clone()),
            (400, "InvalidCredential"),
        ),
        (
            "a credential that Kay took back",
            {
                let jti = json!({"jti": "taken back"});
                let revoked = syncer(9, &scene.space, jti);
                scene.revoke("taken back");
                By::Syncer(revoked, ann.clone())
            },
            (401, "CredentialRevoked"),
        ),
        (
            "a credential shown to another",
            By::Syncer(syncer(3, &scene.space, json!({})), scene.ben.did.clone()),
            (401, "BadSpaceAudience"),
        ),
        (
            "a credential that has run out",
            By::Syncer(
                syncer(
                    4,
                    &scene.space,
                    json!({"iat": now() - 900, "exp": now() - 300}),
                ),
                ann.clone(),
            ),
            (401, "JwtExpired"),
        ),
        (
            "a credential that somebody else signed",
            {
                let mut forged = Syncer::new(5);
                forged.forge(
                    &scene.zed,
                    &scene.space,
                    json!({"iss": scene.kay.did, "iat": now() - 60}),
                );
                By::Syncer(Box::new(forged), ann.clone())
            },
            (401, "BadJwtSignature"),
        ),
        (
            "a credential of someone's whose space it is not",
            {
                let mut theirs = Syncer::new(6);
                theirs.forge(&scene.zed, &scene.space, json!({}));
                By::Syncer(Box::new(theirs), ann.clone())
            },
            (401, "BadJwtIss"),
        ),
        (
            "a credential whose key they do not have",
            {
                let mut stolen = Syncer::new(7);
                stolen.credential = syncer(8, &scene.space, json!({})).credential;
                By::Syncer(Box::new(stolen), ann.clone())
            },
            (401, "BadSpaceSignature"),
        ),
    ] {
        all.push((what, by, [token, reads, token, token]));
    }
    all
}

#[test]
fn each_method_is_answered_to_whom_it_is_for_and_to_nobody_else() {
    let scene = Scene::new();
    let mut seen = 0;
    let mut wrong = Vec::new();
    for (what, by, said) in callers(&scene) {
        for (method, ask) in METHODS {
            let before = scene.rev();
            let reply = scene.ask(method, ask, &by);
            let got = match reply.status {
                200 => (200, String::new()),
                _ => reply.error(),
            };
            let want = said_of(said, method, ask);
            if (got.0, &*got.1) != want {
                wrong.push(format!("{method} by {what}: {got:?} and not {want:?}"));
            }
            let changed = scene.rev() != before;
            if changed != (ask == Ask::Write && got.0 == 200) {
                wrong.push(format!("{method} by {what}: changed: {changed}"));
            }
            if changed {
                scene.set_back();
            }
            seen += 1;
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(seen, METHODS.len() * 19);
}

#[test]
fn an_app_is_told_to_the_word_which_scope_it_lacks() {
    // An app reads there what to ask the person for, so the words are part of
    // the protocol.
    let scene = Scene::new();
    let client = Client::public(1);
    let by = By::App(scene.server.sign_in(&scene.ann, &client, "atproto"));
    let of = |rest: &str| {
        let kay = &scene.kay.did;
        format!("space:com.example.room?authority={kay}&skey=main&{rest}")
    };
    let writes = |action: &str| of(&format!("collection={NOTE}&action={action}"));
    for (method, ask) in METHODS {
        let scope = match (method, ask) {
            ("createRecord", _) => writes("create"),
            // There is one there, and so it would be changed.
            ("putRecord", _) => writes("update"),
            (_, Ask::Write) => writes("delete"),
            ("listSpaces", _) => "space:com.example.room?authority=*&action=read_self".into(),
            ("getDelegationToken", _) => of("action=read"),
            _ => of("action=read_self"),
        };
        let refused = scene.ask(method, ask, &by);
        assert_eq!(refused.error(), (403, "ScopeMissingError".into()));
        assert_eq!(
            refused.json()["message"],
            format!("Missing required scope \"{scope}\""),
            "{method}"
        );
    }
    // A list of every space takes a scope for every space.
    let By::App(session) = &by else { panic!() };
    let all = session.call("GET", "/xrpc/com.atproto.space.listSpaces", "", "");
    assert_eq!(
        all.json()["message"],
        "Missing required scope \"space:*?authority=*&action=read_self\""
    );
}

/// An answer with every name of a space and of an account in it made one.
fn without(reply: &Reply, names: &[&str]) -> (u16, String) {
    let mut text = reply.text();
    for name in names {
        text = text.replace(name, "...");
    }
    (reply.status, text)
}

#[test]
fn whoever_may_not_ask_cannot_tell_who_wrote_in_which_space() {
    let scene = Scene::new();
    // Ann wrote in one of these and not in the other.
    let never = scene.kay.space("nain");
    // To put a record is to make it or to change it, and her own app is told
    // which of the two it was not let do, as the reference has it.
    let names = [
        "action=create",
        "action=update",
        scene.space.as_str(),
        &never,
        "/main",
        "/nain",
        "=main",
        "=nain",
    ];
    let mut asked = 0;
    for (what, by, said) in callers(&scene) {
        for (method, ask) in METHODS {
            if said_of(said, method, ask).0 == 200 {
                continue;
            }
            // Where there is nothing to clear there is nothing to be let do, as
            // the reference has it too.
            if method == "clearRecords" && said_of(said, method, ask) == LACKS {
                continue;
            }
            let answers = [&scene.space, &never].map(|space| {
                let reply = scene.ask_in(space, method, ask, &by);
                assert_ne!(reply.status, 200, "{method} by {what}");
                without(&reply, &names)
            });
            // A credential is for one of the two, and is no good for the
            // other: that is all its bearer learns.
            let for_one = matches!(by, By::Syncer(..)) && matches!(ask, Ask::Read(_));
            if for_one {
                assert!(answers[1].1.contains("not scoped") || answers[0] == answers[1]);
            } else {
                assert_eq!(answers[0], answers[1], "{method} by {what}");
            }
            asked += 1;
        }
    }
    assert!(asked > 150, "{asked}");

    // A credential that is no good says no more of a repo that is there than
    // of one that is not: of Ann, who wrote in the space, and of Ben, who has
    // an account here and did not.
    let ask = |of: &Person, seed: u8, by: &Person, more: Value| {
        let mut syncer = Syncer::new(seed);
        syncer.forge(by, &scene.space, more);
        let all = [("space", scene.space.as_str()), ("repo", &of.did)];
        let latest = target("getLatestCommit", &all);
        let reply = syncer.read(&scene.server, of, &latest, Some(Mac::Commit));
        without(&reply, &[&scene.ann.did, &scene.ben.did])
    };
    for (seed, by, more) in [
        (
            30,
            &scene.zed,
            json!({"iss": scene.kay.did, "iat": now() - 60}),
        ),
        (31, &scene.zed, json!({})),
        (
            32,
            &scene.kay,
            json!({"iat": now() - 900, "exp": now() - 300}),
        ),
        (33, &scene.kay, json!({"sub": never})),
    ] {
        let [ann, ben] = [&scene.ann, &scene.ben].map(|of| ask(of, seed, by, more.clone()));
        assert_eq!(ann, ben, "{more}");
        assert_ne!(ann.0, 200, "{more}");
    }
    // One that is good is told, since the space's authority says it may know.
    let good = |of: &Person| ask(of, 34, &scene.kay, json!({})).0;
    assert_eq!((good(&scene.ann), good(&scene.ben)), (200, 400));
}

#[test]
fn a_credential_stops_the_moment_it_is_taken_back_or_the_account_goes_to_sleep() {
    let scene = Scene::new();
    let mut syncer = Syncer::new(1);
    syncer.forge(&scene.kay, &scene.space, json!({"jti": "one"}));
    let one = By::Syncer(Box::new(syncer), scene.ann.did.clone());
    let mut syncer = Syncer::new(2);
    syncer.forge(&scene.kay, &scene.space, json!({"jti": "two"}));
    let two = By::Syncer(Box::new(syncer), scene.ann.did.clone());
    let client = Client::public(1);
    let own = By::App(scene.server.sign_in(&scene.ann, &client, home::EVERYTHING));
    let reads = || {
        METHODS
            .into_iter()
            .filter(|(_, ask)| matches!(ask, Ask::Read(_)))
    };
    for (method, ask) in reads() {
        assert_eq!(scene.ask(method, ask, &one).status, 200, "{method}");
    }
    // It was good a moment ago, and the server has not forgotten that.
    scene.revoke("one");
    for (method, ask) in reads() {
        let refused = scene.ask(method, ask, &one);
        assert_eq!(
            refused.error(),
            (401, "CredentialRevoked".into()),
            "{method}"
        );
        assert_eq!(scene.ask(method, ask, &two).status, 200, "{method}");
    }
    scene.server.deactivate(&scene.ann);
    for (method, ask) in reads() {
        let refused = scene.ask(method, ask, &two);
        assert_eq!(refused.error(), (400, "RepoDeactivated".into()), "{method}");
        assert_eq!(scene.ask(method, ask, &own).status, 200, "{method}");
    }
}
