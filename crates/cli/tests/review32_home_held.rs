//! What held of coming home: every way of naming spaces with `--leave-space` and
//! `--replace-space`, the commands that are printed, pasted into a shell, and the
//! advice that is given about a move that was never finished.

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
mod review32_home;

use mover::*;
use review31_moving::Scene;
use review32_home::*;
use solarpds_testkit::run;
use std::process::Command;

/// Runs a printed command with a shell in the scene's folder.
fn typed_in(scene: &Scene, line: &str) -> Ran {
    let line = line
        .trim()
        .strip_prefix("solarpds")
        .unwrap()
        .replace("--password -", "--password the-password")
        .replace("<code>", "12345")
        .replace("<file>", "kept.star");
    println!("$ solarpds{line}");
    let ran = Ran::of(
        &Command::new("sh")
            .current_dir(&scene.dir.0)
            .args([
                "-c",
                &format!("{}{line}", run::typed(env!("CARGO_BIN_EXE_solarpds"))),
            ])
            .output()
            .unwrap(),
    );
    // `activate` is printed with the directory that it has to ask, and asks none yet.
    match line.split_once(" --plc") {
        Some((asks_nobody, _)) if ran.said.contains("activate --plc is not made yet") => {
            typed_in(scene, &format!("solarpds{asks_nobody}"))
        }
        _ => ran,
    }
}

/// The commands between backticks.
fn quoted(said: &str) -> Vec<String> {
    said.split('`')
        .skip(1)
        .step_by(2)
        .filter(|line| line.starts_with("solarpds"))
        .map(str::to_owned)
        .collect()
}

/// Puts the store in a folder with an awkward name.
fn awkward(scene: &Scene) -> String {
    let folder = "it's a $HOME & \"y\" -- *";
    std::fs::create_dir(scene.dir.file(folder)).unwrap();
    for entry in std::fs::read_dir(&scene.dir.0).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.starts_with("here.db") {
            std::fs::rename(scene.dir.file(&name), scene.dir.file(folder).join(&name)).unwrap();
        }
    }
    format!("{folder}/here.db")
}

#[test]
fn what_is_printed_can_be_pasted_with_an_awkward_path() {
    let scene = Scene::going("awkward");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "first", "x", &[]);
    scene.leave(&["--without-spaces"]).done();
    write(&scene.other.store(), &scene.did, &far, "new", "x", &[]);
    let path = awkward(&scene);
    let mut args = scene.in_args();
    args[1] = &path;
    let asked = scene.run(args.clone(), &[]);
    assert!(!asked.ok);
    for line in quoted(&asked.said) {
        if line.starts_with("solarpds password") {
            continue;
        }
        typed_in(&scene, &line).done();
        assert!(scene.dir.file("kept.star").metadata().unwrap().len() > 0);
    }
    let copied = scene.run(args, &["--leave-space", &far]).done();
    let second = copied
        .lines()
        .find(|line| line.starts_with("  solarpds move-in"))
        .unwrap()
        .to_owned();
    typed_in(&scene, &second).done();
    // A move that stops says how to stay, or to go on.
    let mut out = scene.out_args();
    out[1] = &path;
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.repo.importRepo")
            .then(|| Reply::error(500, "InternalServerError", "no"))
    });
    let store = solarpds_store::Store::open_existing(&scene.dir.file(&path)).unwrap();
    store.deactivate(&scene.did, now()).unwrap();
    drop(store);
    let stopped = scene.run(out, &[]);
    assert!(!stopped.ok);
    let lines = quoted(&stopped.said);
    assert!(!lines.is_empty(), "{}", stopped.said);
    for line in lines {
        typed_in(&scene, &line).done();
    }
}

/// A move out that was never finished can be finished first, and need not be: it
/// is known what went along, so whoever comes home from it is asked nothing.
#[test]
fn an_unfinished_move_out_can_be_run_again_first_as_is_said() {
    for again_first in [true, false] {
        let scene = Scene::going(&format!("unfinished-{again_first}"));
        let own = scene.own();
        let here = scene.here();
        found(&here, &scene.did, &own, &[FAR, &scene.stays], false);
        write(&here, &scene.did, &own, "first", "x", &[]);
        write(&here, &scene.stays, &own, "guest", "x", &[]);
        drop(here);
        // It does so, and its answer is lost.
        let other = scene.other.clone();
        scene.other.twist(move |req| {
            (req.nsid == "com.atproto.server.activateAccount").then(|| {
                other.answer(req);
                Reply::error(500, "InternalServerError", "no")
            })
        });
        assert!(!scene.leave(&[]).ok);
        scene.other.straight();
        write(&scene.other.store(), &scene.did, &own, "new", "x", &[]);
        if again_first {
            scene.leave(&[]).done();
        }
        assert_eq!(members(&scene.here(), &own).is_none(), again_first);
        let said = scene.copy().done();
        assert!(!said.contains("--replace-space"), "{said}");
        scene.finish().done();
        assert_eq!(notes(&scene.here(), &scene.did, &own), ["first", "new"]);
        assert_eq!(members(&scene.here(), &own).unwrap().len(), 2);
        // Who had written in it here is still known to have.
        let hosted = scene.here().hosted_space(space(&own)).unwrap().unwrap();
        let mut writers = Vec::new();
        scene
            .here()
            .space_writers(&hosted, None, &mut |writer| {
                writers.push(writer.did.to_owned());
                true
            })
            .unwrap();
        assert!(writers.contains(&scene.stays), "{writers:?}");
    }
}

/// What is asked of one space.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asked {
    Nothing,
    Leave,
    Replace,
}

/// Three spaces, each with something here and something else there: one of the
/// account's own, one of somebody who stays here, one of somebody far away. Each
/// is named in every way, and with `--without-spaces` too.
#[test]
fn each_space_is_done_with_as_it_was_named_and_no_other() {
    let ways = [Asked::Nothing, Asked::Leave, Asked::Replace];
    for n in 0..27 {
        let asked = [ways[n % 3], ways[n / 3 % 3], ways[n / 9]];
        let scene = Scene::going(&format!("named-{n}"));
        let (own, far, theirs) = (scene.own(), scene.far(), room(&scene.stays, "theirs"));
        let here = scene.here();
        found(&here, &scene.did, &own, &[FAR], false);
        found(&here, &scene.stays, &theirs, &[&scene.did], false);
        write(&here, &scene.stays, &theirs, "guest", "x", &[]);
        write(&here, &scene.stays, &own, "guest", "x", &[]);
        for uri in [&own, &theirs, &far] {
            write(&here, &scene.did, uri, "here", "x", &[b"one"]);
        }
        drop(here);
        scene.leave(&["--without-spaces"]).done();
        let there = scene.other.store();
        found(&there, &scene.did, &own, &[FAR, &scene.stays], false);
        for uri in [&own, &theirs, &far] {
            write(&there, &scene.did, uri, "there", "x", &[b"one", b"two"]);
        }
        drop(there);
        let uris = [&own, &theirs, &far];
        let mut more = Vec::new();
        for (uri, asked) in uris.iter().zip(asked) {
            match asked {
                Asked::Nothing => {}
                Asked::Leave => more.extend(["--leave-space", uri.as_str()]),
                Asked::Replace => more.extend(["--replace-space", uri.as_str()]),
            }
        }
        // Two runs with the same words, so that the second changes nothing more.
        for _ in 0..2 {
            let ran = scene.run(scene.in_args(), &more);
            assert_eq!(ran.ok, !asked.contains(&Asked::Nothing), "{}", ran.said);
            let here = scene.here();
            for (uri, asked) in uris.iter().zip(asked) {
                let is = notes(&here, &scene.did, uri);
                let wants = if asked == Asked::Replace {
                    "there"
                } else {
                    "here"
                };
                assert_eq!(is, [wants], "{uri} {asked:?}: {}", ran.said);
            }
            let mut in_it = members(&here, &own).unwrap();
            in_it.sort();
            let mut wants = vec![FAR.to_owned()];
            if asked[0] == Asked::Replace {
                wants.push(scene.stays.clone());
            }
            wants.sort();
            assert_eq!(in_it, wants);
            assert_eq!(members(&here, &theirs), Some(vec![scene.did.clone()]));
            assert_eq!(notes(&here, &scene.stays, &theirs), ["guest"]);
            assert_eq!(notes(&here, &scene.stays, &own), ["guest"]);
        }
        if !asked.contains(&Asked::Nothing) {
            let left: Vec<&str> = uris
                .iter()
                .zip(asked)
                .filter(|(_, asked)| *asked == Asked::Leave)
                .flat_map(|(uri, _)| ["--leave-space", uri.as_str()])
                .collect();
            scene
                .run(scene.in_args(), &[&left[..], &TOKEN].concat())
                .done();
            Ran::of(
                &solarpds(&scene.dir, &["spaces", "check", "here.db"])
                    .output()
                    .unwrap(),
            )
            .done();
        }
    }
}

/// What cannot be meant is refused, and what somebody else has here stays.
#[test]
fn words_that_cannot_be_meant_are_refused_and_change_nothing_of_others() {
    let scene = Scene::going("not-meant");
    let (own, far) = (scene.own(), scene.far());
    let theirs = room(&scene.stays, "theirs");
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    found(&here, &scene.stays, &theirs, &[FAR], false);
    write(&here, &scene.stays, &theirs, "guest", "x", &[]);
    write(&here, &scene.did, &far, "here", "x", &[]);
    drop(here);
    scene.leave(&["--without-spaces"]).done();
    write(&scene.other.store(), &scene.did, &far, "there", "x", &[]);
    let unknown = room(FAR, "unknown");
    let of_theirs = format!("{own}x");
    let words: [(&[&str], bool); 7] = [
        (&["--leave-space", &far, "--replace-space", &far], false),
        (&["--without-spaces", "--replace-space", &far], false),
        (&["--replace-space", &far, "--leave-space", &unknown], false),
        (&["--leave-space", &far, "--replace-space", &unknown], false),
        (
            &["--leave-space", &far, "--replace-space", &of_theirs],
            false,
        ),
        // Of these two, one says the same twice, and the account has nothing in
        // the space that the other names.
        (&["--without-spaces", "--leave-space", &far], true),
        (&["--leave-space", &far, "--replace-space", &theirs], true),
    ];
    for (more, taken) in words {
        let ran = scene.run(scene.in_args(), more);
        assert_eq!(ran.ok, taken, "{more:?}: {}", ran.said);
        let here = scene.here();
        assert_eq!(members(&here, &own), Some(vec![FAR.to_owned()]));
        assert_eq!(members(&here, &theirs), Some(vec![FAR.to_owned()]));
        assert_eq!(notes(&here, &scene.stays, &theirs), ["guest"]);
    }
}
