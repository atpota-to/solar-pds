//! Somebody comes here for the first time, and makes one mistake on the way: in the address,
//! in the name or in the password, or the server that she comes from does not answer for a
//! while. Another account here is active nowhere, by the name that she has or by another. She
//! does what `move-in` prints, as it is printed.
//!
//! At the end she is active here and nowhere else, and nothing of the other has changed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod mover;
mod review31_moving;
mod review32_leave;

use mover::*;
use review31_moving::Scene;
use review32_leave::{pasted, pds_does, printed, straight};
use serde_json::json;
use solarpds_repo::plc;
use std::sync::{Arc, Mutex};

const ADDRESS: &str = "mover@example.com";
const SECOND: &str = " --token '<code>'";

/// What the server that she comes from does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    Up,
    Asleep,
    Gone,
}

/// What she does wrong at first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrong {
    Nothing,
    Address,
    NoSuchAddress,
    Name,
    Password,
}

struct World {
    scene: Scene,
    /// Another server, which knows nobody.
    third: Pds,
    /// The address that she knows her server by.
    door: Pds,
    is: Arc<Mutex<Is>>,
}

impl World {
    fn new(name: &str, others_name: &str, is_news: bool, behind: bool) -> World {
        let scene = Scene::coming(&format!("r39-{name}"));
        straight(&scene);
        let third = Pds::start(&scene.dir, "third", &scene.directory);
        let door = Pds::start(&scene.dir, "other", &scene.directory);
        if !behind {
            // The directory has the address that she knows.
            publish(&scene, &scene.did, |state| {
                state.services[0].1.endpoint = door.url.clone();
            });
        }
        let own = scene.own();
        found(&scene.other.store(), &scene.did, &own, &[], false);
        write(&scene.other.store(), &scene.did, &own, "one", "x", &[]);
        // The other one: active nowhere, and the store may not know that it has come.
        let line = format!("solarpds deactivate here.db {}", scene.stays);
        pasted(&scene.dir, &line).done();
        publish(&scene, &scene.stays, |state| {
            state.also_known_as = vec![format!("at://{others_name}")];
        });
        if is_news {
            let mut state = scene.directory.state(&scene.stays);
            state.services[0].1.endpoint = "https://where.it.was".to_owned();
            let mut doc = Vec::new();
            assert!(plc::document(&scene.stays, &state).encode(&mut doc));
            let here = scene.here();
            here.set_identity(&scene.stays, Some("stays.test"), &doc, now())
                .unwrap();
        }
        let is = Arc::new(Mutex::new(Is::Up));
        let (at, did, host) = (is.clone(), scene.did.clone(), scene.other.clone());
        door.twist(move |req| {
            if *at.lock().unwrap() != Is::Up {
                return Some(Reply::of(502, "text/plain", b"bad".to_vec()));
            }
            if req.nsid != "com.atproto.server.createSession" {
                return Some(pds_does(&host, req));
            }
            let asked: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let name = asked["identifier"].as_str().unwrap();
            let known = ["mover.test", ADDRESS, &did].contains(&name);
            Some(if known && asked["password"] == "the-password" {
                Reply::json(&json!({"did": did, "accessJwt": did, "refreshJwt": "refresh"}))
            } else {
                let words = "Invalid identifier or password";
                Reply::error(401, "AuthenticationRequired", words)
            })
        });
        World {
            scene,
            third,
            door,
            is,
        }
    }

    fn line(&self, from: &str, name: &str) -> String {
        format!(
            "solarpds move-in here.db --from {from} --handle {name} --password <password> \
             --hostname here.test --plc {}",
            self.scene.directory.url
        )
    }

    fn other_one(&self) -> (Option<bool>, Option<String>, Option<Vec<u8>>) {
        let here = self.scene.here();
        let account = here.account(&self.scene.stays).unwrap().unwrap();
        let doc = here.did_doc(&account).unwrap();
        (active(&here, &self.scene.stays), account.handle, doc)
    }
}

/// An operation by the rotation key of the store that made the account.
fn publish(scene: &Scene, did: &str, change: impl FnOnce(&mut plc::State)) {
    let mut state = scene.directory.state(did);
    change(&mut state);
    let prev = plc::cid(scene.directory.log(did).last().unwrap()).unwrap();
    let key = if did == scene.did {
        scene.other.store().plc_rotation_key().unwrap()
    } else {
        scene.here().plc_rotation_key().unwrap()
    };
    let op = plc::sign(&state.operation(Some(&prev)), &key).unwrap();
    scene.directory.take(did, op);
    plc::check_log(did, &scene.directory.log(did)).unwrap();
}

/// She does as she is told, and knows her DID when she sees it. Gives what was wrong at the
/// end, if anything was, and all that was said.
fn goes(world: &World, first: bool, is: Is, name: &str, wrong: Wrong) -> Vec<String> {
    let scene = &world.scene;
    let before = world.other_one();
    *world.is.lock().unwrap() = Is::Up;
    let right = world.line(&world.door.url, name);
    let mut all = vec![];
    let sh = |line: &str, good: bool, all: &mut Vec<String>| {
        let ran = pasted(
            &scene.dir,
            &line
                .replace("--password - ", "--password <password> ")
                .replace("<password>", if good { "the-password" } else { "wrong" }),
        );
        all.push(format!("$ {line}\n{}", ran.said));
        ran
    };
    if !first {
        sh(&right, true, &mut all).done();
    }
    *world.is.lock().unwrap() = is;
    let from = match wrong {
        Wrong::Address => world.third.url.as_str(),
        Wrong::NoSuchAddress => "http://127.0.0.1:9",
        _ => &world.door.url,
    };
    let called = if wrong == Wrong::Name {
        "not-known.test"
    } else {
        name
    };
    let token = if first { "" } else { SECOND };
    let mut line = world.line(from, called) + token;
    let mut good = wrong != Wrong::Password;
    for _ in 0..10 {
        let ran = sh(&line, good, &mut all);
        if world.other_one() != before {
            all.push("the other one has changed".to_owned());
            return all;
        }
        let said = ran.said;
        if active(&scene.here(), &scene.did) == Some(true) {
            if active(&scene.other.store(), &scene.did) != Some(false) {
                all.push("active at two".to_owned());
                return all;
            }
            return vec![];
        }
        let next = if ran.ok {
            printed(&said, "solarpds move-in")
        } else if said.contains(&scene.stays) && said.contains("solarpds activate") {
            printed(&said, "solarpds activate")
        } else if said.contains("this says what to do") || said.contains("is gone for good, this") {
            printed(&said, "solarpds move-in")
        } else {
            // Her own mistake, or it was asleep.
            if *world.is.lock().unwrap() == Is::Asleep {
                *world.is.lock().unwrap() = Is::Up;
            }
            good = true;
            right.clone() + token
        };
        if *world.is.lock().unwrap() == Is::Gone && next == line {
            // Nothing can be had from there, and nothing of hers has moved.
            return vec![];
        }
        line = next;
    }
    all.push("ten runs".to_owned());
    all
}

fn everything(others_name: &str) {
    let mut faults = Vec::new();
    let mut n = 0;
    for behind in [false, true] {
        for is_news in [false, true] {
            for first in [true, false] {
                for is in [Is::Up, Is::Asleep, Is::Gone] {
                    for name in ["mover.test", ADDRESS] {
                        for wrong in [
                            Wrong::Nothing,
                            Wrong::Address,
                            Wrong::NoSuchAddress,
                            Wrong::Name,
                            Wrong::Password,
                        ] {
                            n += 1;
                            let title = format!("n{n}-{others_name}");
                            let world = World::new(&title, others_name, is_news, behind);
                            let all = goes(&world, first, is, name, wrong);
                            if !all.is_empty() {
                                let said = all
                                    .join("\n")
                                    .replace(&world.scene.stays, "<THE OTHER>")
                                    .replace(&world.scene.did, "<HER>")
                                    .replace(&world.door.url, "<DOOR>")
                                    .replace(&world.scene.directory.url, "<PLC>");
                                faults.push(format!(
                                    "== behind {behind}, news {is_news}, first {first}, {is:?}, \
                                     {name}, {wrong:?}:\n{said}"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{} of {n}\n{}", faults.len(), faults[0]);
}

#[test]
fn whoever_comes_while_another_is_active_nowhere_ends_here_and_changes_nothing_of_theirs() {
    everything("stays.test");
}

#[test]
fn nor_does_whoever_goes_by_the_name_of_the_other_and_knows_her_own_did() {
    everything("mover.test");
}
