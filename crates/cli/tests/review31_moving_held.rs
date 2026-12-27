//! What held: an account with spaces of every kind goes out and comes in with
//! the program killed at random, and with two of them at it at once, and no
//! secret of this store is sent or said.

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

use mover::*;
use review31_moving::Scene;
use solarpds_space::Policy;
use solarpds_store::Store;
use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What is in a space: its policy, its members, and the account's own notes.
type Kept = (
    Option<String>,
    Option<Vec<String>>,
    BTreeMap<String, Vec<u8>>,
);

/// All that an account has in these spaces.
fn all(store: &Store, did: &str, uris: &[String]) -> BTreeMap<String, Kept> {
    let kept = |uri: &String| {
        let hosted = store.hosted_space(space(uri)).unwrap();
        let policy = hosted.and_then(|hosted| hosted.policy().map(|policy| format!("{policy:?}")));
        let records = records(store, did, uri).unwrap_or_default();
        let notes = records
            .into_iter()
            .filter(|(path, _)| path.starts_with(NOTE));
        (policy, members(store, uri), notes.collect())
    };
    uris.iter().map(|uri| (uri.clone(), kept(uri))).collect()
}

/// Makes some spaces of every kind, and gives their names.
fn furnish(store: &Store, did: &str, of_each: usize) -> Vec<String> {
    let mut uris = Vec::new();
    let who = store.account(did).unwrap().unwrap();
    for i in 0..of_each {
        let mut named = |kind: &str| {
            let uri = room(did, &format!("{kind}{i}"));
            uris.push(uri.clone());
            uri
        };
        let personal = named("personal");
        store
            .space_create(&who, space(&personal), &Policy::Personal, now())
            .unwrap();
        write(store, did, &personal, "diary", &format!("p{i}"), &[]);
        let shared = named("shared");
        found(store, did, &shared, &[FAR], i % 2 == 0);
        let picture = format!("picture {i}");
        write(store, did, &shared, "one", "m", &[picture.as_bytes()]);
        let managed = named("managed");
        let policy = Policy::Managed {
            app: format!("{FAR}#app"),
            publish_policy: i % 2 == 0,
        };
        store
            .space_create(&who, space(&managed), &policy, now())
            .unwrap();
        write(store, did, &managed, "move", &format!("g{i}"), &[]);
        found(store, did, &named("empty"), &[FAR], false);
        let gone = named("gone");
        found(store, did, &gone, &[FAR], false);
        write(store, did, &gone, "gone", "gone", &[]);
        let hosted = store.hosted_space(space(&gone)).unwrap().unwrap();
        store.space_delete(&hosted, now()).unwrap();
        let far = room(FAR, &format!("far{i}"));
        write(store, did, &far, "guest", &format!("f{i}"), &[b"for all"]);
        uris.push(far);
    }
    uris
}

/// Runs the program again and again, and kills it a little later each time.
/// Says how often it was killed before it ended by itself.
fn killed_over_and_over(scene: &Scene, args: &[&str], after: &dyn Fn()) -> u64 {
    let mut luck = 0x9e37_79b9_7f4a_7c15_u64;
    for i in 0..40 {
        luck ^= luck << 13;
        luck ^= luck >> 7;
        luck ^= luck << 17;
        let mut child = solarpds(&scene.dir, args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(3 + luck % 40 + i * 12));
        if child.try_wait().unwrap().is_some() {
            return i;
        }
        child.kill().unwrap();
        child.wait().unwrap();
        after();
    }
    40
}

/// The secrets of a store, as they are and as they are written.
fn secrets(store: &Store, did: &str) -> Vec<Vec<u8>> {
    let who = store.account(did).unwrap().unwrap();
    let keys = [
        store.kem_key(&who).unwrap().unwrap().to_vec(),
        store.plc_rotation_key().unwrap().to_bytes().to_vec(),
    ];
    let mut all = Vec::new();
    for key in keys {
        let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
        all.extend([key, hex.into_bytes()]);
    }
    all
}

fn says_none(bytes: &[u8], secrets: &[Vec<u8>]) {
    for secret in secrets {
        assert!(!bytes.windows(secret.len()).any(|part| part == secret));
    }
}

#[test]
fn out_and_in_again_killed_at_random() {
    let scene = Scene::going("held-kills");
    let uris = furnish(&scene.here(), &scene.did, 4);
    let was = all(&scene.here(), &scene.did, &uris);
    let sent = Arc::new(Mutex::new(Vec::new()));
    let keep = sent.clone();
    scene.other.twist(move |req| {
        keep.lock().unwrap().push(req.body.clone());
        None
    });
    let kills = killed_over_and_over(&scene, &scene.out_args(), &|| {
        if scene.directory.log(&scene.did).len() == 1 {
            assert_eq!(all(&scene.here(), &scene.did, &uris), was);
        }
    });
    assert!(kills > 3, "{kills}");
    let said = scene.leave(&[]).done();
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
    assert_eq!(all(&scene.other.store(), &scene.did, &uris), was);
    let secrets = secrets(&scene.here(), &scene.did);
    says_none(said.as_bytes(), &secrets);
    for body in sent.lock().unwrap().iter() {
        says_none(body, &secrets);
    }

    // And home, within the minute.
    killed_over_and_over(&scene, &scene.in_args(), &|| {
        assert_eq!(all(&scene.other.store(), &scene.did, &uris), was);
    });
    let said = scene.copy().done();
    says_none(said.as_bytes(), &secrets);
    let mut last = scene.in_args();
    last.extend(["--token", "12345-ABCDE"]);
    if killed_over_and_over(&scene, &last, &|| ()) == 40 {
        scene.finish().done();
    }
    assert_eq!(scene.directory.log(&scene.did).len(), 3);
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(all(&scene.here(), &scene.did, &uris), was);
}

#[test]
fn two_copies_at_once_make_one() {
    let scene = Scene::coming("held-two");
    let uris = furnish(&scene.other.store(), &scene.did, 4);
    let was = all(&scene.other.store(), &scene.did, &uris);
    let runs: Vec<_> = (0..3)
        .map(|_| {
            solarpds(&scene.dir, &scene.in_args())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for run in runs {
        let ran = Ran::of(&run.wait_with_output().unwrap());
        println!("{} {}", ran.ok, ran.said);
    }
    scene.copy().done();
    scene.finish().done();
    assert_eq!(all(&scene.here(), &scene.did, &uris), was);
    let checked = scene.run(vec!["spaces", "check", "here.db"], &[]).done();
    says(&checked, "everything is whole");
}
