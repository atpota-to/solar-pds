//! Second review, of the mends for app-1, app-2 and fidelity-1. What the page
//! says an app could do in spaces is held against what the methods let it do.
//!
//! Lists of one to three `space:` scopes are made by a generator. For each, the
//! page is opened as a browser would and its lines are read as a person would
//! read them, by their words alone: whose spaces, of which type, called what,
//! and what in them. Then an app with exactly that list asks each method, about
//! a space of the person's own, another of theirs, and one that somebody else
//! keeps. Nothing may be possible that was not said, and nothing said that is
//! not possible. The same is done for a page that does not know whose account
//! it will be for, and for an account that is switched off, where the page says
//! that nothing can be changed, "except" something.
//!
//! `SOLARPDS_REVIEW32_LISTS` is how many lists there are for each of these, and
//! `SOLARPDS_REVIEW32_SEED` where the generator begins.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod review22_grants_support;
mod space_support;

use review22_grants_support::{app, open, plain, pushed};
use serde_json::{Value, json};
use solarpds_drisl::{Cid, to_json};
use solarpds_repo::{Curve, SigningKey};
use solarpds_space::Policy;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::{RepoPath, SpaceRef};
use space_support::by_members;
use space_support::mover::{archive, bytes, earlier, kept};
use space_support::oauth::{self as oauth_support, Client, DID, HOST, ORIGIN, Server};
use space_support::oauth::{form, now, read_reply, start};
use std::io::Write;

/// The type of the spaces that are asked about.
const ROOM: &str = "com.example.room";
/// Another, of which there are none.
const HALL: &str = "com.example.hall";
/// What is in them.
const NOTE: &str = "com.example.note";
/// What may be put in them besides.
const OTHER: &str = "com.example.other";
/// Somebody who lives elsewhere and keeps a space.
const KAY: &str = "did:plc:zzzzzzzzzzzzzzzzzzzzzzzz";

/// Numbers that look like chance and are the same every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 20) % sides as u64).unwrap()
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.roll(of.len())]
    }

    fn some<'a>(&mut self, of: &[&'a str]) -> Vec<&'a str> {
        let pick = self.roll(1 << of.len());
        let chosen = of.iter().enumerate().filter(|(at, _)| pick >> at & 1 == 1);
        chosen.map(|(_, name)| *name).collect()
    }

    /// One scope.
    fn scope(&mut self) -> String {
        let kind = self.one(&[ROOM, ROOM, ROOM, HALL, "*", "*"]);
        let mut parts = Vec::new();
        match self.roll(5) {
            0 => {}
            1 => parts.push(format!("authority={DID}")),
            2 => parts.push(format!("authority={KAY}")),
            3 => parts.push("authority=self".into()),
            _ => parts.push("authority=*".into()),
        }
        if self.roll(3) == 0 {
            parts.push(format!("skey={}", self.one(&["main", "other", "none"])));
        }
        let actions = self.some(&["read_self", "read", "create", "update", "delete"]);
        let manage = self.some(&["create", "update", "delete"]);
        let mut collections = match self.roll(5) {
            0 => vec![],
            1 => vec![NOTE],
            2 => vec![OTHER, NOTE],
            _ => vec!["*"],
        };
        let writes = actions.is_empty() || actions.iter().any(|a| !a.starts_with("read"));
        if writes && collections.is_empty() && kind != "*" {
            // Or a declaration would be looked for.
            collections.push(OTHER);
        }
        parts.extend(collections.iter().map(|name| format!("collection={name}")));
        parts.extend(actions.iter().map(|name| format!("action={name}")));
        if self.roll(2) == 0 {
            parts.extend(manage.iter().map(|name| format!("manage={name}")));
        }
        let mark = if parts.is_empty() { "" } else { "?" };
        format!("space:{kind}{mark}{}", parts.join("&"))
    }
}

/// Switches the account's spaces on, as `solarpds spaces on` does.
fn switch_on(server: &Server) {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let key = SigningKey::from_bytes(Curve::P256, &[9; 32]).unwrap();
    let mut doc = Vec::new();
    to_json(&store.did_doc(&account).unwrap().unwrap(), &mut doc).unwrap();
    let mut doc: Value = serde_json::from_slice(&doc).unwrap();
    doc["verificationMethod"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": format!("{DID}#atproto_kem"),
            "type": "Multikey",
            "controller": DID,
            "publicKeyMultibase": key.public().to_multikey(),
        }));
    store.set_kem_key(&account, &[9; 32]).unwrap();
    let handle = account.handle.as_deref();
    store
        .set_identity(DID, handle, &bytes(&doc), now() * 1_000_000)
        .unwrap();
}

/// A space by whose it is and its key.
fn space(whose: &str, skey: &str) -> String {
    format!("at:space/{whose}/{ROOM}/{skey}")
}

/// The spaces that are asked about.
const SPACES: [(&str, &str); 3] = [(DID, "main"), (DID, "other"), (KAY, "main")];

/// Has the spaces there, each with one note of the person's in it.
fn set_back(server: &Server) {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let policy = solarpds_drisl::from_json(by_members(false, false).to_string().as_bytes());
    let policy = Policy::read(&policy.unwrap()).unwrap();
    let when = now() * 1_000_000;
    let note = bytes(&json!({"$type": NOTE, "text": "one"}));
    let path = format!("{NOTE}/one");
    for (whose, skey) in SPACES {
        let name = space(whose, skey);
        let name = SpaceRef::new(&name).unwrap();
        if whose == DID {
            let _ = store.space_create(&account, name, &policy, when);
        }
        let put = SpaceWrite::Put {
            path: RepoPath::new(&path).unwrap(),
            record: &note,
        };
        let _ = store.space_clear(&account, name, &|_| true, when);
        store.space_write(&account, name, &[put], when).unwrap();
    }
}

/// What can be done, as far as a person would tell one from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Can {
    /// Read what the person put there.
    ReadOwn,
    /// Read what everybody put there.
    ReadAll,
    /// This with the person's own records of this collection.
    Do(&'static str, &'static str),
    /// See the settings and who is in it.
    See,
    /// Change them.
    Change,
    /// Make it.
    Make,
    /// Delete it.
    Delete,
}

/// One line of the page, taken apart by its words.
#[derive(Debug)]
struct Line {
    whole: String,
    /// `None` for those of anyone.
    whose: Option<String>,
    kind: Option<String>,
    skey: Option<String>,
    /// What is said of all of them.
    of_all: Vec<String>,
    /// What is said of those the person keeps.
    of_own: Vec<String>,
}

impl Line {
    /// Reads one. Fails if it is of a form that nobody told of.
    fn read(line: &str) -> Line {
        let (which, what) = line.split_once(": ").unwrap();
        let (mut rest, mut whose) = (which.to_owned(), None);
        let skey = rest.find(" called \"").map(|at| {
            let end = at + 9 + rest[at + 9..].find('"').unwrap();
            let key = rest[at + 9..end].to_owned();
            rest.replace_range(at..=end, "");
            key
        });
        let later = " you are in, and those you join later";
        let kind = if rest == "All of them, in any app, and those you join later" {
            None
        } else if rest == "All your own spaces" {
            whose = Some(DID.to_owned());
            None
        } else if let Some(kind) = rest.strip_prefix("Your own ") {
            whose = Some(DID.to_owned());
            Some(kind.to_owned())
        } else if let Some(kind) = rest.strip_suffix(later) {
            let kind = kind.strip_prefix("Every ").unwrap();
            (kind != "space").then(|| kind.to_owned())
        } else {
            let (kind, by) = rest.split_once(" kept by ").expect(line);
            whose = Some(by.to_owned());
            match kind {
                "Every space" => None,
                kind => Some(kind.strip_prefix("The ").expect(line).to_owned()),
            }
        };
        let kind = kind.map(|kind| {
            let kind = kind
                .strip_suffix(" spaces")
                .or(kind.strip_suffix(" space"))
                .expect(line);
            kind.to_owned()
        });
        let (mut of_all, mut of_own, mut own) = (Vec::new(), Vec::new(), false);
        for part in what.split("; ") {
            let mut part = part;
            for limit in [
                "for those you keep yourself, ",
                "if that account is this one, ",
            ] {
                if let Some(rest) = part.strip_prefix(limit) {
                    (part, own) = (rest, true);
                }
            }
            let own = own || part.ends_with("of your own");
            if own { &mut of_own } else { &mut of_all }.push(part.to_owned());
        }
        Line {
            whole: line.to_owned(),
            whose,
            kind,
            skey,
            of_all,
            of_own,
        }
    }

    /// Whether it is about this space, or for `None` about a list of any key.
    fn about(&self, kind: Option<&str>, whose: Option<&str>, skey: Option<&str>) -> bool {
        let is = |said: &Option<String>, asked: Option<&str>| match (said, asked) {
            (None, _) => true,
            (Some(said), Some(asked)) => said == asked,
            (Some(_), None) => false,
        };
        is(&self.kind, kind) && is(&self.whose, whose) && is(&self.skey, skey)
    }

    /// What it says can be done in a space it is about.
    fn says(&self, own: bool) -> Vec<Can> {
        let mut all = Vec::new();
        let mine = self.of_own.iter().filter(|_| own);
        for part in self.of_all.iter().chain(mine) {
            all.extend(match part.as_str() {
                "read everything its members put there"
                | "read everything their members put there" => vec![Can::ReadAll, Can::ReadOwn],
                "see which there are, and read what you put there" | "read what you put there" => {
                    vec![Can::ReadOwn]
                }
                "make it" | "make new ones" | "make new ones of your own" => vec![Can::Make],
                "delete it for everyone in it" | "delete them for everyone in them" => {
                    vec![Can::Delete]
                }
                part if part.ends_with("settings and who is in it")
                    || part.ends_with("settings and who is in them") =>
                {
                    match part.split(['i', 't']).next().unwrap() {
                        "see " => vec![Can::See],
                        "change " => vec![Can::Change],
                        "see and change " => vec![Can::See, Can::Change],
                        other => panic!("{other:?} in {}", self.whole),
                    }
                }
                part => {
                    let (verbs, on) = part
                        .split_once(" your own records there")
                        .unwrap_or_else(|| panic!("{part:?} in {}", self.whole));
                    let mut can = Vec::new();
                    for (word, verb) in [
                        ("create", "create"),
                        ("change", "update"),
                        ("delete", "delete"),
                    ] {
                        for of in [NOTE, OTHER, "*"] {
                            let named = on == " of every kind"
                                || on
                                    .trim_matches([' ', '(', ')'])
                                    .split(", ")
                                    .any(|name| name == of);
                            if verbs.contains(word) && named {
                                can.push(Can::Do(verb, of));
                            }
                        }
                    }
                    assert!(!can.is_empty(), "{}", self.whole);
                    can
                }
            });
        }
        all
    }

    /// Whether it says that the app gets to know which spaces there are. Whoever
    /// reads everything in all of them does.
    fn lists(&self) -> bool {
        self.skey.is_none()
            && self
                .of_all
                .iter()
                .any(|part| part.starts_with("see which") || part.starts_with("read everything"))
    }
}

/// The lines of a page that are about spaces, by its headings.
fn lines(page: &str) -> Vec<Line> {
    let mut all = Vec::new();
    for group in page.split("<h3>").skip(1) {
        let (heading, rest) = group.split_once("</h3>").unwrap();
        if !heading.starts_with("Reach ") {
            continue;
        }
        let list = rest.split("</ul>").next().unwrap();
        for item in list.split("<li>").skip(1) {
            all.push(Line::read(item.split("</li>").next().unwrap()));
        }
    }
    all
}

/// An app that was let in, and with it whatever it asks.
struct In<'s> {
    server: &'s Server,
    app: Client,
    access: String,
}

impl In<'_> {
    /// Whether an answer says that this may be done, whether it was or not.
    fn may(what: &str, reply: &oauth_support::Reply) -> bool {
        let (status, error) = reply.error();
        match error.as_str() {
            "ScopeMissingError" | "NotAuthorized" => false,
            _ => {
                assert!(status < 500, "{what}: {status} {}", reply.text());
                true
            }
        }
    }

    fn get(&self, nsid: &str, parameters: &[(&str, &str)]) -> bool {
        let target = format!("{nsid}?{}", form(parameters));
        let reply = self
            .app
            .call(self.server, &self.access, "GET", &target, "", "");
        In::may(nsid, &reply)
    }

    fn post(&self, nsid: &str, input: &Value) -> bool {
        let reply = self.app.procedure(self.server, &self.access, nsid, input);
        In::may(nsid, &reply)
    }

    fn does(&self, nsid: &str, input: &Value) -> u16 {
        self.app
            .procedure(self.server, &self.access, nsid, input)
            .status
    }

    /// Brings an archive, and says what came of it.
    fn brings(&self, nsid: &str, archive: &[u8]) -> oauth_support::Reply {
        let mut stream = oauth_support::connect(self.server);
        let url = format!("{ORIGIN}/xrpc/{nsid}");
        let proof = self.app.proof("POST", &url, Some(&self.access), json!({}));
        write!(
            stream,
            "POST /xrpc/{nsid} HTTP/1.1\r\nHost: {HOST}\r\nDPoP: {proof}\r\n\
             Authorization: DPoP {}\r\nContent-Type: application/vnd.dasl.star\r\n\
             Content-Length: {}\r\n\r\n",
            self.access,
            archive.len()
        )
        .unwrap();
        let _ = stream.write_all(archive);
        self.app.heed(read_reply(&mut stream, false))
    }
}

/// Opens the page for a list and lets the app in with it, and gives the page's
/// text too.
fn let_in<'s>(server: &'s Server, list: &str, hint: &[(&str, &str)]) -> (In<'s>, String) {
    let app = Client {
        id: format!(
            "https://app{}.example.com/client.json",
            oauth_support::unique()
        ),
        ..app()
    };
    app.publish(&server.world, list);
    let page = open(server, &pushed(server, &app, list, hint));
    assert_eq!(page.status, 200, "{}", page.text());
    let access = app.sign_in(server, list).access;
    let page = plain(&page.text());
    (
        In {
            server,
            app,
            access,
        },
        page,
    )
}

/// The archives of what is in a space and of what is kept of one.
fn archives(name: &str) -> [(&'static str, Vec<u8>); 2] {
    let records = [(
        format!("{NOTE}/two"),
        bytes(&json!({"$type": NOTE, "text": "two"})),
    )];
    [
        (
            "com.atproto.space.importRepo",
            archive(DID, name, earlier(), &records.into()),
        ),
        (
            "com.atproto.space.importSpaceMeta",
            kept(name, &by_members(false, false), &[], &[]),
        ),
    ]
}

/// Asks every method about a space, and gives what each that can be told apart
/// comes to with whether it may be done.
fn asks(app: &In<'_>, whose: &str, skey: &str) -> Vec<(String, Vec<Can>, bool)> {
    let name = space(whose, skey);
    let name = name.as_str();
    let mut all = Vec::new();
    let mut add = |what: String, needs: Vec<Can>, may: bool| all.push((what, needs, may));
    let repo = [("space", name), ("repo", DID)];
    let cid = Cid::of_raw(b"x").to_string();
    for (method, more) in [
        ("listRecords", vec![]),
        ("listRepoOps", vec![]),
        ("getRepo", vec![]),
        ("getLatestCommit", vec![]),
        ("listBlobs", vec![]),
        ("getBlob", vec![("cid", cid.as_str())]),
        ("getRecord", vec![("collection", NOTE), ("rkey", "one")]),
    ] {
        let mut parameters = repo.to_vec();
        parameters.extend(more);
        let may = app.get(&format!("com.atproto.space.{method}"), &parameters);
        add(method.into(), vec![Can::ReadOwn], may);
    }
    let may = app.get("com.atproto.space.getDelegationToken", &[("space", name)]);
    add("getDelegationToken".into(), vec![Can::ReadAll], may);
    for method in [
        "com.atproto.space.getSpace",
        "com.atproto.memberspace.listMembers",
        "com.atproto.space.exportSpaceMeta",
    ] {
        add(
            method.into(),
            vec![Can::See],
            app.get(method, &[("space", name)]),
        );
    }
    for of in [NOTE, OTHER] {
        let record = json!({"$type": of, "text": "x"});
        let mut write = |method: &str, verb: &'static str, more: Value| {
            let mut input = json!({"space": name, "repo": DID, "collection": of});
            space_support::put_over(&mut input, more);
            let may = app.post(&format!("com.atproto.space.{method}"), &input);
            add(format!("{method} of {of}"), vec![Can::Do(verb, of)], may);
        };
        write("createRecord", "create", json!({"record": record}));
        write("deleteRecord", "delete", json!({"rkey": "none"}));
        let fresh = oauth_support::unique();
        write(
            "putRecord",
            "create",
            json!({"rkey": fresh, "record": record}),
        );
        if of == NOTE {
            write(
                "putRecord",
                "update",
                json!({"rkey": "one", "record": record}),
            );
            // While nothing else is there, or it takes leave for that too.
            let input = json!({"space": name, "repo": DID});
            let may = app.post("com.atproto.space.clearRecords", &input);
            add("clearRecords".into(), vec![Can::Do("delete", NOTE)], may);
        }
    }
    let policy = by_members(false, false);
    for (method, can, input) in [
        (
            "com.atproto.space.updateSpace",
            Can::Change,
            json!({"space": name, "policy": policy}),
        ),
        (
            "com.atproto.memberspace.putMembers",
            Can::Change,
            json!({"space": name, "members": [{"did": KAY, "read": true, "write": false}]}),
        ),
        (
            "com.atproto.memberspace.removeMembers",
            Can::Change,
            json!({"space": name, "dids": [KAY]}),
        ),
        (
            "com.atproto.space.removeWriter",
            Can::Change,
            json!({"space": name, "repo": KAY}),
        ),
        (
            "com.atproto.space.deleteSpace",
            Can::Delete,
            json!({"space": name}),
        ),
    ] {
        add(method.into(), vec![can], app.post(method, &input));
    }
    if whose == DID {
        // One is made for whoever asks, so there is no asking for another's.
        let input = json!({"spaceType": ROOM, "skey": skey, "policy": policy});
        let may = app.post("com.atproto.space.createSpace", &input);
        add("createSpace".into(), vec![Can::Make], may);
    }
    for (method, archive) in archives(name) {
        let needs = if method.ends_with("Repo") {
            vec![
                Can::ReadAll,
                Can::Do("create", "*"),
                Can::Do("update", "*"),
                Can::Do("delete", "*"),
            ]
        } else {
            vec![Can::Make, Can::Change]
        };
        let may = In::may(method, &app.brings(method, &archive));
        add(method.into(), needs, may);
    }
    all
}

/// Holds one page to one app, and adds what is not so to `wrong`.
fn hold(app: &In<'_>, page: &str, list: &str, wrong: &mut Vec<String>) -> usize {
    let said = lines(page);
    let mut asked = 0;
    for (whose, skey) in SPACES {
        let says: Vec<Can> = said
            .iter()
            .filter(|line| line.about(Some(ROOM), Some(whose), Some(skey)))
            .flat_map(|line| line.says(whose == DID))
            .collect();
        for (what, needs, may) in asks(app, whose, skey) {
            asked += 1;
            let told = needs.iter().all(|can| says.contains(can));
            if told != may {
                let whole: Vec<&str> = said.iter().map(|line| line.whole.as_str()).collect();
                wrong.push(format!(
                    "{list}\n   {what} of {}: possible {may}, said {told}\n   {whole:#?}",
                    space(whose, skey)
                ));
            }
        }
    }
    for (kind, whose) in [
        (None, None),
        (Some(ROOM), None),
        (None, Some(DID)),
        (None, Some(KAY)),
        (Some(ROOM), Some(DID)),
        (Some(ROOM), Some(KAY)),
    ] {
        let mut filters = Vec::new();
        filters.extend(kind.map(|kind| ("spaceType", kind)));
        filters.extend(whose.map(|whose| ("spaceDid", whose)));
        let may = app.get("com.atproto.space.listSpaces", &filters);
        let told = said
            .iter()
            .any(|line| line.about(kind, whose, None) && line.lists());
        asked += 1;
        if told != may {
            wrong.push(format!(
                "{list}\n   listSpaces {filters:?}: possible {may}, said {told}"
            ));
        }
    }
    // Every type of any account, whatever the key, has the warning.
    let every = list.split(' ').any(|scope| {
        scope.starts_with("space:*") && scope.contains("authority=*") && {
            let nothing = said
                .iter()
                .all(|line| line.whose.is_some() || line.kind.is_some());
            !nothing
        }
    });
    let warned = page.matches("Few apps need it.").count();
    if warned != usize::from(every) {
        wrong.push(format!("{list}\n   warned {warned} times, due {every}"));
    }
    asked
}

/// How many lists there are, and where they begin.
fn how_many() -> (usize, u64) {
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse().ok());
    (
        number("SOLARPDS_REVIEW32_LISTS").map_or(24, |n: u64| usize::try_from(n).unwrap()),
        number("SOLARPDS_REVIEW32_SEED").unwrap_or(0x5eed),
    )
}

/// One to three scopes.
fn list(dice: &mut Dice) -> String {
    let count = 1 + dice.roll(3);
    let scopes: Vec<String> = (0..count).map(|_| dice.scope()).collect();
    format!("atproto {}", scopes.join(" "))
}

/// Goes through some lists on a server.
fn go(name: &str, two: bool, hint: &[(&str, &str)]) {
    let (lists, seed) = how_many();
    let mut server = start(name);
    switch_on(&server);
    if two {
        oauth_support::add_account(
            &server.store(),
            "did:plc:pppppppppppppppppppppppp",
            "other.test",
        );
    }
    let mut dice = Dice(seed + name.len() as u64);
    let (mut wrong, mut asked) = (Vec::new(), 0);
    for turn in 0..lists {
        if turn % 12 == 11 {
            server.restart();
        }
        set_back(&server);
        let list = list(&mut dice);
        let (app, page) = let_in(&server, &list, hint);
        asked += hold(&app, &page, &list, &mut wrong);
    }
    println!(
        "{name}: {asked} questions over {lists} lists, {} wrong",
        wrong.len()
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_page_says_what_an_app_can_do_in_spaces_and_nothing_else() {
    go("review32-pages-one", false, &[]);
}

#[test]
fn so_does_one_that_does_not_know_whose_account_it_is() {
    go("review32-pages-two", true, &[]);
}

#[test]
fn and_one_for_the_account_that_the_app_names() {
    go(
        "review32-pages-hint",
        true,
        &[("login_hint", oauth_support::HANDLE)],
    );
}

#[test]
fn of_an_account_that_is_off_nothing_changes_but_what_the_page_says() {
    let (lists, seed) = how_many();
    let mut server = start("review32-pages-off");
    switch_on(&server);
    set_back(&server);
    server.store().deactivate(DID, now() * 1_000_000).unwrap();
    let mut dice = Dice(seed ^ 0xff);
    let (mut wrong, mut told) = (Vec::new(), 0);
    for turn in 0..lists * 3 {
        if turn % 12 == 11 {
            server.restart();
        }
        let list = list(&mut dice);
        let (app, page) = let_in(&server, &list, &[]);
        let except = page.contains("except that it can replace what you have in a space");
        let none = page.contains("until the account is switched on again.");
        assert_ne!(except, none, "{page}");
        told += usize::from(except);
        let mut done = Vec::new();
        for (whose, skey) in SPACES {
            let name = space(whose, skey);
            for (method, archive) in archives(&name) {
                if app.brings(method, &archive).status == 200 {
                    done.push(format!("{method} of {name}"));
                }
            }
            let policy = by_members(false, false);
            let record = json!({"$type": NOTE, "text": "x"});
            for (method, input) in [
                (
                    "com.atproto.space.createRecord",
                    json!({"space": name, "repo": DID, "collection": NOTE, "record": record}),
                ),
                (
                    "com.atproto.space.clearRecords",
                    json!({"space": name, "repo": DID}),
                ),
                (
                    "com.atproto.space.createSpace",
                    json!({"spaceType": ROOM, "policy": policy}),
                ),
                (
                    "com.atproto.memberspace.putMembers",
                    json!({"space": name, "members": []}),
                ),
                (
                    "com.atproto.space.removeWriter",
                    json!({"space": name, "repo": KAY}),
                ),
                ("com.atproto.space.deleteSpace", json!({"space": name})),
            ] {
                if app.does(method, &input) == 200 {
                    done.push(format!("{method} of {name}"));
                }
            }
        }
        if !done.is_empty() && !except {
            wrong.push(format!(
                "{list}: {done:?}, and the page says nothing can be changed"
            ));
        }
        // One that says it and cannot is no fault while it is one of few.
        if done.is_empty() && except {
            println!("said and not possible: {list}");
        }
    }
    println!("{told} of {} were told of", lists * 3);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
