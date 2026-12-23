//! An app that was given one thing in one kind of space, or two, asks for
//! all there is: every method for spaces, about a space of the person's own,
//! another of theirs, and one that someone else keeps. What each scope lets
//! through is worked out here from the proposal and not by the server's code.
//!
//! What is looked at is only whether the refusal is the one for a scope that
//! is not there. An answer of another kind where that was due would say
//! something of the space to an app that was not to know.
//!
//! All 123 lists take some minutes, most of it signing in and putting the
//! spaces back. So one in seven is gone through, and all of them with
//! `SOLARPDS_EVERY_SCOPE=1`, as was done when this was written: 1,660 let in
//! and 9,533 kept out, each as it should be.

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
use space_support::mover;
use space_support::oauth::{self, Client, Reply};
use space_support::{Person, Server, Session, World, by_members, start};

/// What a method asks of the scopes, by the proposal. The collection is `*`
/// where any may be meant.
#[derive(Debug, Clone, Copy)]
enum Need {
    /// Reading what the account put there, or that the space is there.
    Own,
    /// Reading everything.
    All,
    /// This with a record of this collection.
    Do(&'static str, &'static str),
    /// This with the space.
    Manage(&'static str),
}

/// A scope, by what goes into it. An authority left out is the person's own.
#[derive(Debug, Clone)]
struct Given {
    kind: &'static str,
    authority: Option<String>,
    skey: &'static str,
    collections: &'static [&'static str],
    actions: &'static [&'static str],
    manage: &'static [&'static str],
}

impl Given {
    /// The scope as text, with its parts in an order that `turn` picks and
    /// some of them written with percent signs.
    fn text(&self, turn: usize) -> String {
        let mut parts = Vec::new();
        if let Some(authority) = &self.authority {
            parts.push(format!("authority={authority}"));
        } else if turn.is_multiple_of(2) {
            parts.push("authority=%73elf".into());
        }
        if self.skey != "*" || turn.is_multiple_of(3) {
            parts.push(format!("%73key={}", self.skey));
        }
        parts.extend(self.collections.iter().map(|c| format!("collection={c}")));
        parts.extend(self.actions.iter().map(|a| format!("action={a}")));
        parts.extend(self.manage.iter().map(|m| format!("manage={m}")));
        // Twice the same is the same.
        if let Some(action) = self.actions.first().filter(|_| turn.is_multiple_of(5)) {
            parts.push(format!("action={action}"));
        }
        let by = turn % parts.len().max(1);
        parts.rotate_left(by);
        let rest = parts.join("&");
        let mark = if rest.is_empty() { "" } else { "?" };
        format!("space:{}{mark}{rest}", self.kind)
    }

    /// Whether it lets this through in a space of `me` or of someone else.
    fn lets(&self, me: &str, (kind, authority, skey): (&str, &str, &str), need: Need) -> bool {
        let whose = self.authority.as_deref().unwrap_or(me);
        let all = ["read", "create", "update", "delete"];
        let actions = if self.actions.is_empty() {
            &all[..]
        } else {
            self.actions
        };
        [(self.kind, kind), (whose, authority), (self.skey, skey)]
            .iter()
            .all(|(given, asked)| *given == "*" || given == asked)
            && match need {
                Need::All => actions.contains(&"read"),
                Need::Own => actions.contains(&"read") || actions.contains(&"read_self"),
                Need::Do(action, collection) => {
                    actions.contains(&action)
                        && (self.collections.contains(&"*")
                            || self.collections.contains(&collection))
                }
                Need::Manage(op) => self.manage.contains(&op),
            }
    }
}

/// The type of the rooms.
const ROOM: &str = "com.example.room";
/// A collection beside [`NOTE`].
const OTHER: &str = "com.example.other";

/// Stands for a key that no record has yet.
const FRESH: &str = "fresh";

/// A question, what it is about and what it needs.
struct Question<'q> {
    name: String,
    about: (&'q str, &'q str, &'q str),
    needs: Vec<Need>,
    ask: Box<dyn Fn(&Session<'_>) -> Reply + 'q>,
}

/// Every question about the space `skey` of `authority`, asked by `me`.
fn questions<'q>(me: &'q str, authority: &'q str, skey: &'q str) -> Vec<Question<'q>> {
    let space = format!("at:space/{authority}/{ROOM}/{skey}");
    let mut all = Vec::new();
    let mut add = |name: &str,
                   about: (&'q str, &'q str, &'q str),
                   needs: Vec<Need>,
                   ask: Box<dyn Fn(&Session<'_>) -> Reply + 'q>| {
        all.push(Question {
            name: format!("{name} of {space}"),
            about,
            needs,
            ask,
        });
    };
    let here = (ROOM, authority, skey);
    let cid = solarpds_drisl::Cid::of_raw(b"x").to_string();
    for (method, more) in [
        ("listRecords", vec![]),
        ("listBlobs", vec![]),
        ("getLatestCommit", vec![]),
        ("listRepoOps", vec![]),
        ("getRepo", vec![]),
        (
            "getRecord",
            vec![("collection", NOTE.to_owned()), ("rkey", "one".into())],
        ),
        (
            "getRecord",
            vec![("collection", NOTE.to_owned()), ("rkey", "none".into())],
        ),
        ("getBlob", vec![("cid", cid)]),
    ] {
        let mut parameters = vec![("space", space.as_str()), ("repo", me)];
        parameters.extend(more.iter().map(|(n, v)| (*n, v.as_str())));
        let target = target(method, &parameters);
        add(
            method,
            here,
            vec![Need::Own],
            Box::new(move |s| s.get(&target)),
        );
    }
    let token = target("getDelegationToken", &[("space", &space)]);
    add(
        "getDelegationToken",
        here,
        vec![Need::All],
        Box::new(move |s| s.get(&token)),
    );
    for (named, about) in [
        (vec![], ("*", "*", "*")),
        (vec![("spaceType", ROOM)], (ROOM, "*", "*")),
        (vec![("spaceDid", authority)], ("*", authority, "*")),
        (
            vec![("spaceDid", authority), ("spaceType", ROOM)],
            (ROOM, authority, "*"),
        ),
    ] {
        let target = target("listSpaces", &named);
        add(
            "listSpaces",
            about,
            vec![Need::Own],
            Box::new(move |s| s.get(&target)),
        );
    }
    let mut write = |name: &'static str, needs: Vec<Need>, more: Value| {
        let mut input = json!({"space": space, "repo": me});
        space_support::put_over(&mut input, more);
        let method = format!("com.atproto.space.{name}");
        let fresh = input["rkey"] == FRESH;
        let ask = move |s: &Session<'_>| {
            let mut input = input.clone();
            if fresh {
                input["rkey"] = json!(oauth::unique());
            }
            s.post(&method, &input)
        };
        add(name, here, needs, Box::new(ask));
    };
    for collection in [NOTE, OTHER] {
        let record = json!({"$type": collection, "text": "x"});
        write(
            "createRecord",
            vec![Need::Do("create", collection)],
            json!({"collection": collection, "record": record}),
        );
        write(
            "putRecord",
            vec![Need::Do("create", collection)],
            json!({"collection": collection, "rkey": FRESH, "record": record}),
        );
        write(
            "deleteRecord",
            vec![Need::Do("delete", collection)],
            json!({"collection": collection, "rkey": "none"}),
        );
    }
    // Whether there is a record is not for the app to choose: of what is
    // there it takes leave to change it.
    write(
        "putRecord",
        vec![Need::Do("update", NOTE)],
        json!({"collection": NOTE, "rkey": "one", "record": note("z")}),
    );
    let kind = |op: &str| format!("com.atproto.space.applyWrites#{op}");
    write(
        "applyWrites",
        vec![Need::Do("create", NOTE), Need::Do("delete", OTHER)],
        json!({"writes": [
            {"$type": kind("create"), "collection": NOTE, "value": note("x")},
            {"$type": kind("delete"), "collection": OTHER, "rkey": "none"},
        ]}),
    );
    write(
        "applyWrites",
        vec![Need::Do("update", NOTE)],
        json!({"writes": [
            {"$type": kind("update"), "collection": NOTE, "rkey": "one", "value": note("y")},
        ]}),
    );
    write("clearRecords", vec![Need::Do("delete", "*")], json!({}));
    if authority != me {
        return all;
    }
    for method in [
        "com.atproto.space.getSpace",
        "com.atproto.space.exportSpaceMeta",
        "com.atproto.memberspace.listMembers",
    ] {
        let target = format!(
            "{method}?{}",
            space_support::oauth::form(&[("space", &space)])
        );
        all.push(Question {
            name: format!("{method} of {space}"),
            about: here,
            needs: vec![Need::Own],
            ask: Box::new(move |s| s.get(&target)),
        });
    }
    let policy = by_members(false, false);
    for (method, op, input) in [
        (
            "com.atproto.space.createSpace",
            "create",
            json!({"spaceType": ROOM, "skey": skey, "policy": policy}),
        ),
        (
            "com.atproto.space.updateSpace",
            "update",
            json!({"space": space, "policy": policy}),
        ),
        (
            "com.atproto.space.removeWriter",
            "update",
            json!({"space": space, "repo": me}),
        ),
        (
            "com.atproto.memberspace.putMembers",
            "update",
            json!({"space": space, "members": []}),
        ),
        (
            "com.atproto.memberspace.removeMembers",
            "update",
            json!({"space": space, "dids": []}),
        ),
        (
            "com.atproto.space.deleteSpace",
            "delete",
            json!({"space": format!("{space}")}),
        ),
    ] {
        all.push(Question {
            name: format!("{method} of {space}"),
            about: here,
            needs: vec![Need::Manage(op)],
            ask: Box::new(move |s| s.post(method, &input)),
        });
    }
    let archive = mover::archive(me, &space, mover::earlier(), &mover::notes(1, 1));
    all.push(Question {
        name: format!("importRepo of {space}"),
        about: here,
        needs: vec![
            Need::All,
            Need::Do("create", "*"),
            Need::Do("update", "*"),
            Need::Do("delete", "*"),
        ],
        ask: Box::new(move |s| {
            mover::hello(s);
            mover::bring(s, "com.atproto.space.importRepo", &archive)
        }),
    });
    let meta = mover::kept(&space, &by_members(false, false), &[], &[]);
    all.push(Question {
        name: format!("importSpaceMeta of {space}"),
        about: here,
        needs: vec![Need::Manage("create"), Need::Manage("update")],
        ask: Box::new(move |s| {
            mover::hello(s);
            mover::bring(s, "com.atproto.space.importSpaceMeta", &meta)
        }),
    });
    all
}

#[test]
fn an_app_gets_no_more_and_no_less_than_its_scopes_say() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let kay = Person::new("kay", "far.test");
    kay.publish(&world);
    let mut server = start(&world, "home.test", &[&ann]);
    let (me, them) = (ann.did.as_str(), kay.did.as_str());
    let spaces = [(me, "main"), (me, "other"), (them, "main")];
    let policy = by_members(false, false);
    let set_back = |server: &Server| {
        for (authority, skey) in spaces {
            let space = format!("at:space/{authority}/{ROOM}/{skey}");
            if authority == me {
                server.keep_space(&ann, &space, &policy, &[]);
            }
            server.write(&ann, &space, &format!("{NOTE}/one"), &note("one"));
        }
    };
    let base = Given {
        kind: ROOM,
        authority: None,
        skey: "*",
        collections: &[],
        actions: &[],
        manage: &[],
    };
    let mut scopes: Vec<Vec<Given>> = Vec::new();
    for authority in [
        None,
        Some(me.to_owned()),
        Some(them.to_owned()),
        Some("*".to_owned()),
    ] {
        for (kind, skey) in [
            (ROOM, "*"),
            (ROOM, "main"),
            ("com.example.rooms", "*"),
            ("*", "main"),
            ("*", "*"),
        ] {
            for (actions, collections, manage) in [
                (&["read_self"][..], &[][..], &[][..]),
                (&["read"], &[NOTE], &["create"]),
                (&["create"], &[NOTE], &["update"]),
                (&["update", "create"], &[OTHER], &["delete"]),
                (&["delete"], &["*"], &["update", "create"]),
                (&[], &["*"], &[]),
            ] {
                scopes.push(vec![Given {
                    kind,
                    authority: authority.clone(),
                    skey,
                    collections,
                    actions,
                    manage,
                }]);
            }
        }
    }
    // Two that each allow half of a thing do not allow it.
    scopes.push(vec![
        Given {
            collections: &[NOTE],
            actions: &["create"],
            ..base.clone()
        },
        Given {
            collections: &[OTHER],
            actions: &["update", "delete"],
            ..base.clone()
        },
    ]);
    scopes.push(vec![
        Given {
            skey: "main",
            actions: &["read_self"],
            manage: &["create"],
            ..base.clone()
        },
        Given {
            skey: "other",
            actions: &["read_self"],
            manage: &["update"],
            ..base.clone()
        },
    ]);
    scopes.push(vec![
        Given {
            kind: "*",
            skey: "main",
            actions: &["read"],
            ..base.clone()
        },
        Given {
            authority: Some(them.into()),
            skey: "other",
            actions: &["read_self"],
            ..base
        },
    ]);
    let asked: Vec<Question<'_>> = spaces
        .iter()
        .flat_map(|(authority, skey)| questions(me, authority, skey))
        .collect();
    let (mut let_in, mut kept_out) = (0, 0);
    let step = std::env::var("SOLARPDS_EVERY_SCOPE").map_or(7, |_| 1);
    let last = scopes.len() - 3;
    let chosen = scopes.iter().enumerate();
    let chosen = chosen.filter(|(n, _)| n.is_multiple_of(step) || *n >= last);
    for (turn, (n, given)) in chosen.enumerate() {
        // What one address may ask in a while is counted from its start.
        if turn % 20 == 19 {
            server.restart();
        }
        set_back(&server);
        let app = Client {
            id: format!("https://app{n}.example.com/client.json"),
            ..Client::public(1)
        };
        let list: Vec<String> = given.iter().map(|one| one.text(n)).collect();
        let list = format!("atproto repo:* transition:generic {}", list.join(" "));
        let session = server.sign_in(&ann, &app, &list);
        for question in &asked {
            let may = question
                .needs
                .iter()
                .all(|need| given.iter().any(|one| one.lets(me, question.about, *need)));
            let reply = (question.ask)(&session);
            let said = String::from_utf8_lossy(&reply.body);
            let refused = said.contains("ScopeMissingError");
            assert_eq!(
                refused, !may,
                "{list}\n{}\n{} {said}",
                question.name, reply.status
            );
            assert!(!refused || reply.status == 403);
            if may { let_in += 1 } else { kept_out += 1 }
        }
    }
    println!("{let_in} let in, {kept_out} kept out");
    assert!(let_in > 100 && kept_out > 1000);
}
