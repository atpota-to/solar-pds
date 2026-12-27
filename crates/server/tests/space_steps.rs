//! Someone who keeps a copy of a space and listens to it, from the day they
//! ask to be told until the space is gone, with everything in between that
//! moves the space on: what its authority does, what is written by somebody
//! with an account beside hers, and what another server brings word of.
//!
//! The listener believes nothing but what it hears. If a step were left out,
//! told twice, or told without the one before it, its copy would come to
//! differ from the list that the space's host gives, or it would read all of it
//! again for nothing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{Own, target};
use serde_json::{Value, json};
use solarpds_server::Told;
use space_support::oauth::Client;
use space_support::syncer::Syncer;
use space_support::{Person, Server, World, patience, start, until};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The scope of an app that looks after a space and writes in it.
const ALL: &str =
    "atproto space:*?authority=*&collection=*&manage=create&manage=update&manage=delete";

/// Where the listener is.
const READER: &str = "https://reader.test";

/// What a step is called that is somebody's write.
const WROTE: &str = "com.atproto.space.defs#repoWrite";
/// What the word is called that there is no such space any more.
const DELETED: &str = "com.atproto.space.notifySpaceUpdate#spaceDeleted";

/// What it is told with, by which it knows who tells it.
const SECRET: &str = "a secret";

/// What the listener has been told and not looked at yet.
#[derive(Default)]
struct Mailbox {
    /// The bodies, in the order they came in.
    letters: Mutex<Vec<Value>>,
    /// Whether the word that a space was deleted is kept waiting for its answer.
    holds_up: Mutex<bool>,
    /// Rung when it is not any more.
    let_go: Condvar,
}

/// The listener, with its copy of the space's list of writers.
struct Follower<'a> {
    /// Its keys and its credential.
    syncer: Syncer,
    /// The space.
    space: String,
    /// Whose it is.
    authority: &'a Person,
    /// Her server.
    host: &'a Server,
    /// What came in.
    mailbox: Arc<Mailbox>,
    /// The revision it has seen the space at.
    at: Option<String>,
    /// Whose repo stands where, by what it has heard.
    copy: BTreeMap<String, Value>,
}

impl<'a> Follower<'a> {
    /// One that asks to be told, sent by whoever is signed in to `app`.
    fn new(host: &'a Server, authority: &'a Person, app: &Own<'_>) -> Follower<'a> {
        let mailbox = Arc::new(Mailbox::default());
        let world = &host.world;
        let says = |status: u16, body: Value| Told {
            status,
            retry_after: None,
            body: body.to_string().into_bytes(),
        };
        let confirm = format!("{READER}/xrpc/com.atproto.space.confirmRegistration");
        world.does(&confirm, move |asked| {
            says(200, json!({"challenge": asked.json["challenge"]}))
        });
        let theirs = mailbox.clone();
        let update = format!("{READER}/xrpc/com.atproto.space.notifySpaceUpdate");
        world.does(&update, move |asked| {
            theirs.letters.lock().unwrap().push(asked.json.clone());
            if asked.json["update"]["$type"] == DELETED {
                let held = theirs.holds_up.lock().unwrap();
                drop(theirs.let_go.wait_while(held, |held| *held).unwrap());
            }
            says(200, json!({}))
        });
        let mut follower = Follower {
            syncer: Syncer::new(7),
            space: app.space.clone(),
            authority,
            host,
            mailbox,
            at: None,
            copy: BTreeMap::new(),
        };
        follower.at = follower.asks(app);
        follower
    }

    /// Asks for a credential and to be told, and gives the revision that the
    /// space is said to be at.
    fn asks(&mut self, app: &Own<'_>) -> Option<String> {
        let began = Instant::now();
        loop {
            let token = app
                .session
                .get(&target("getDelegationToken", &[("space", &self.space)]));
            assert_eq!(token.status, 200, "{}", token.text());
            let more = json!({
                "delegationToken": token.json()["token"],
                "notify": {"endpoint": READER, "token": SECRET},
            });
            let given = self.syncer.authorize(self.host, &self.space, more);
            // A token from the second in which the server started may have been
            // used before that, for all it knows. Another is asked for then.
            if given.error().1 == "InvalidDelegationToken" && began.elapsed() < patience() {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            assert_eq!(given.status, 200, "{}", given.text());
            return given.json()["spaceRev"].as_str().map(str::to_owned);
        }
    }

    /// Waits for as many letters as this and takes them, with no more than the
    /// update of each once it is seen to be from the space's host and for this
    /// registration.
    fn letters(&self, n: usize) -> Vec<Value> {
        let letters = &self.mailbox.letters;
        until("the listener does not hear of a step", || {
            letters.lock().unwrap().len() >= n
        });
        let all = std::mem::take(&mut *letters.lock().unwrap());
        all.into_iter()
            .map(|letter| {
                let update = letter["update"].clone();
                let whole = json!({"space": self.space, "token": SECRET, "update": update});
                assert_eq!(letter, whole);
                update
            })
            .collect()
    }

    /// Waits for these steps and no others, in this order, each from where the
    /// last one left the space. Then what it has heard is what there is.
    fn hears(&mut self, steps: &[Value]) {
        let heard = self.letters(steps.len());
        for (mut update, step) in heard.iter().cloned().zip(steps) {
            let mut take = |name: &str| {
                let rev = update.as_object_mut().unwrap().remove(name);
                rev.map(|rev| rev.as_str().unwrap().to_owned())
            };
            let (rev, before) = (take("spaceRev"), take("prevSpaceRev"));
            assert_eq!(before, self.at, "a step was missed: {heard:#?}");
            assert!(rev > before, "the space went back: {heard:#?}");
            assert_eq!(update, *step, "{heard:#?}");
            self.moves_to(rev, step);
        }
        assert_eq!(heard.len(), steps.len(), "{heard:#?}");
        self.has_all();
    }

    /// Takes one step in its copy.
    fn moves_to(&mut self, rev: Option<String>, step: &Value) {
        self.at = rev;
        let repo = step["repo"].as_str().unwrap().to_owned();
        if step["$type"] == WROTE {
            self.copy.insert(repo, step.clone());
        } else {
            self.copy.remove(&repo);
        }
    }

    /// The space's list of writers after a revision, those that were taken out
    /// included, each with the revision of the space it is there with.
    fn listed(&self, after: Option<&str>) -> Vec<(String, Value)> {
        let mut more = vec![("space", self.space.as_str())];
        more.extend(after.map(|after| ("cursor", after)));
        let list = target("listWriters", &more);
        let list = self.syncer.read_host(self.host, self.authority, &list);
        assert_eq!(list.status, 200, "{}", list.text());
        let list = list.json()["repos"].as_array().unwrap().clone();
        list.into_iter()
            .map(|mut writer| {
                let rev = writer.as_object_mut().unwrap().remove("spaceRev").unwrap();
                (rev.as_str().unwrap().to_owned(), writer)
            })
            .collect()
    }

    /// Holds that there is nothing that it has not heard, and that its copy is
    /// what the host has.
    fn has_all(&self) {
        assert_eq!(self.listed(self.at.as_deref()), []);
        let there = self.listed(None).into_iter().map(|(_, writer)| writer);
        let there: Vec<Value> = there.filter(|writer| writer["$type"] == WROTE).collect();
        assert_eq!(there.len(), self.copy.len());
        for writer in there {
            assert_eq!(self.copy[writer["repo"].as_str().unwrap()], writer);
        }
    }
}

/// The step that somebody's last commit was.
fn wrote(own: &Own<'_>) -> Value {
    let commit = own.commit();
    json!({
        "$type": WROTE,
        "repo": own.did,
        "repoRev": commit["rev"],
        "data": commit["data"],
    })
}

/// The step that somebody was taken out with.
fn removed(own: &Own<'_>) -> Value {
    json!({"$type": "com.atproto.space.defs#repoRemoved", "repo": own.did})
}

/// A list of members that is published with the policy, in a space where
/// everybody may write or only they may.
fn policy(public_write: bool) -> Value {
    json!({
        "$type": "com.atproto.memberspace.policy",
        "publicRead": false,
        "publicWrite": public_write,
        "publishPolicy": true,
        "publishMembers": true,
    })
}

/// Has the authority do something, which she may.
fn does(own: &Own<'_>, method: &str, more: Value) {
    let mut input = json!({"space": own.space});
    space_support::put_over(&mut input, more);
    let done = own.session.post(&format!("com.atproto.{method}"), &input);
    assert_eq!(done.status, 200, "{method}: {}", done.text());
}

#[test]
fn a_listener_hears_every_step_of_a_space_in_order_and_what_each_came_after() {
    let world = World::new();
    let [ann, ben] = ["ann", "ben"].map(|name| Person::new(name, "home.test"));
    let kay = Person::new("kay", "away.test");
    let home = start(&world, "home.test", &[&ann, &ben]);
    let away = start(&world, "away.test", &[&kay]);
    let apps = [1, 2, 3].map(Client::public);
    let space = ann.space("club");
    let ann_own = Own::with(&home, &ann, &apps[0], &space, ALL);
    let ben_own = Own::of(&home, &ben, &apps[1], &space);
    let kay_own = Own::of(&away, &kay, &apps[2], &space);
    let create = |policy: Value| {
        let input = json!({"spaceType": "com.example.room", "skey": "club", "policy": policy});
        ann_own
            .session
            .post("com.atproto.space.createSpace", &input)
    };

    // The space has its first writer as soon as it is there, since its policy
    // is published. Whoever asks to be told is told where it is.
    let made = create(policy(false));
    assert_eq!(made.json(), json!({"space": space}));
    let mut follower = Follower::new(&home, &ann, &ann_own);
    assert!(follower.at.is_some());
    follower.copy.insert(ann.did.clone(), wrote(&ann_own));
    follower.has_all();

    // It is deleted, and made again before the listener has said that it heard
    // of that.
    *follower.mailbox.holds_up.lock().unwrap() = true;
    does(&ann_own, "space.deleteSpace", json!({}));
    let gone = json!({"$type": DELETED});
    assert_eq!(follower.letters(1), std::slice::from_ref(&gone));
    assert_eq!(create(policy(false)).json(), json!({"space": space}));
    let again = wrote(&ann_own);
    *follower.mailbox.holds_up.lock().unwrap() = false;
    follower.mailbox.let_go.notify_all();
    // It is still told. The deletion emptied the list of writers, which was a
    // step too, and what comes next says that it came after that one.
    let mut heard = follower.letters(1);
    assert_eq!(heard.len(), 1, "{heard:#?}");
    let first = heard[0].as_object_mut().unwrap();
    let rev = first
        .remove("spaceRev")
        .unwrap()
        .as_str()
        .map(str::to_owned);
    let before = first.remove("prevSpaceRev").unwrap();
    let before = before.as_str().map(str::to_owned);
    assert!(follower.at < before && before < rev, "{before:?}, {rev:?}");
    assert_eq!(heard[0], again);
    // So it asks what it has missed, as it would after any gap.
    assert_eq!(
        follower.listed(follower.at.as_deref()),
        [(rev.clone().unwrap(), again.clone())]
    );
    follower.moves_to(rev, &again);
    follower.has_all();
    assert_eq!(follower.asks(&ann_own), follower.at);

    // Everybody may write now: somebody with an account beside hers does, and
    // somebody whose own server brings word of it.
    let changed = json!({"policy": policy(true)});
    does(&ann_own, "space.updateSpace", changed);
    let mut steps = vec![wrote(&ann_own)];
    ben_own.put("one", "from beside her");
    steps.push(wrote(&ben_own));
    kay_own.put("one", "from elsewhere");
    steps.push(wrote(&kay_own));
    follower.hears(&steps);

    // The list of members is published, and so putting two on it is a write of
    // hers. Kay is taken out of the writers, though not off the list.
    let member = |own: &Own<'_>| json!({"did": own.did, "read": true, "write": true});
    let members = json!({"members": [member(&kay_own), member(&ben_own)]});
    does(&ann_own, "memberspace.putMembers", members);
    let steps = [wrote(&ann_own), removed(&kay_own)];
    does(&ann_own, "space.removeWriter", json!({"repo": kay.did}));
    follower.hears(&steps);

    // Both write again, and she is back with that.
    ben_own.put("two", "from beside her");
    let steps = [wrote(&ben_own), {
        kay_own.put("two", "from elsewhere");
        wrote(&kay_own)
    }];
    follower.hears(&steps);

    // Both are taken off the list, and out of the writers with that, in the
    // order they are named. All three steps are of one change.
    let dids = json!({"dids": [kay.did, ben.did]});
    does(&ann_own, "memberspace.removeMembers", dids.clone());
    follower.hears(&[removed(&kay_own), removed(&ben_own), wrote(&ann_own)]);

    // What changes nothing is no step, and nobody hears of it.
    does(&ann_own, "memberspace.removeMembers", dids);
    does(&ann_own, "space.removeWriter", json!({"repo": ben.did}));
    let refused = create(policy(false));
    assert_eq!(refused.error(), (400, "SpaceAlreadyExists".into()));
    assert_eq!(follower.asks(&ann_own), follower.at);
    follower.has_all();

    // The last it hears is that the space is gone.
    does(&ann_own, "space.deleteSpace", json!({}));
    assert_eq!(follower.letters(1), [gone]);
    until("it is told and told again", || {
        home.store().space_owed(9).unwrap().is_empty()
    });
    assert!(follower.mailbox.letters.lock().unwrap().is_empty());
    let credential = json!({"notify": {"endpoint": READER, "token": SECRET}});
    let refused = follower.syncer.authorize(&home, &space, credential);
    assert_eq!(refused.error(), (400, "SpaceDeleted".into()));
}
