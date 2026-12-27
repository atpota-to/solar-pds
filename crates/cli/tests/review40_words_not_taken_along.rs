//! She has been here before, and comes home from a server that she knows by another address
//! than the PLC directory has for it. She says what is to become of a space of her own that
//! both servers have something of. Then she is active nowhere: the directory took the
//! operation of her second run and gave no answer, or a copy of the store from while she was
//! away is put back. She runs the same command again, as she is told to.
//!
//! That names the address in the directory's log, and prints a command that `goes on with it`.
//! She makes no mistake, and does what is printed.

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
use review32_leave::{directory_does, pasted, pds_does, printed, straight};
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;

/// She lives here with a note in a space of her own, and has gone to the other server by its
/// door. Gives the door, and her way home by it.
fn away(name: &str, flags: &[&str]) -> (Scene, Pds, String) {
    let scene = Scene::going(name);
    straight(&scene);
    let door = Pds::start(&scene.dir, "other", &scene.directory);
    let host = scene.other.clone();
    door.twist(move |req| Some(pds_does(&host, req)));
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "here", &[]);
    let mut out = scene.out_args();
    out[4] = &door.url;
    out.extend(["--address-in-did", &scene.other.url]);
    scene.run(out, flags).done();
    let home = format!(
        "solarpds move-in here.db --from {} --handle mover.test --password <password> --hostname \
         here.test --plc {}",
        door.url, scene.directory.url
    );
    (scene, door, home)
}

/// She runs this, and then the first command that is printed, until she is active here. Her
/// own space has to have this then, or a sentence before the last run has to have named what
/// was not taken along of what she had said of it.
#[track_caller]
fn has_what_she_chose(scene: &Scene, line: &str, flag: &str, chose: &[&str]) {
    let mut line = line.to_owned();
    let (mut all, mut told) = (String::new(), false);
    for _ in 0..5 {
        let ran = pasted(&scene.dir, &line);
        all.push_str(&format!("$ {line}\n{}\n", ran.said));
        if active(&scene.here(), &scene.did) == Some(true) {
            break;
        }
        let mut words = ran
            .said
            .lines()
            .filter(|it| !it.contains("solarpds move-in"));
        told |= words.any(|it| it.contains(flag));
        line = printed(&ran.said, "solarpds move-in");
    }
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{all}");
    let has = notes(&scene.here(), &scene.did, &scene.own());
    assert!(
        has == chose || told,
        "she has {has:?} here and not {chose:?}, as {flag} asked, and was not told:\n{}",
        all.replace(&scene.did, "<HER>")
            .replace(&scene.other.url, "<THE ONE IN THE LOG>")
    );
}

/// She has deleted the note at the other server and written another. Here the older one is
/// to stay, and the first run says that it does.
#[track_caller]
fn stays(name: &str, flag: &str, more: fn(&str) -> Vec<&str>) {
    let (scene, _door, home) = away(name, &[]);
    let (own, there) = (scene.own(), scene.other.store());
    let one = format!("{NOTE}/one");
    let gone = SpaceWrite::Delete {
        path: RepoPath::new(&one).unwrap(),
        or_nothing: false,
    };
    let who = there.account(&scene.did).unwrap().unwrap();
    there
        .space_write(&who, space(&own), &[gone], now())
        .unwrap()
        .unwrap();
    write(&there, &scene.did, &own, "two", "there", &[]);
    let home = format!("{home} {}", more(&own).join(" "));
    let second = printed(&pasted(&scene.dir, &home).done(), "solarpds move-in");
    let (directory, who) = (scene.directory.clone(), scene.did.clone());
    let before = directory.log(&who).len();
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(if directory.log(&who).len() == before {
            reply
        } else {
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        })
    });
    pasted(&scene.dir, &second).stopped(&["run this same command again"]);
    straight(&scene);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
    has_what_she_chose(&scene, &second, flag, &["one"]);
}

#[test]
fn a_space_that_was_to_stay_as_it_is_here_stays_so() {
    let flag = "--leave-space";
    stays("r40-leave", flag, |own| vec!["--leave-space", own]);
}

#[test]
fn and_so_do_all_of_them_where_none_was_to_come() {
    let flag = "--without-spaces";
    stays("r40-without", flag, |_| vec!["--without-spaces"]);
}

/// She had left the space here and made it anew there, and wants the new one. `docs/power.md`
/// sends her to the first run of the `move-in` that she came by.
#[test]
fn a_space_that_was_to_come_comes() {
    let (scene, _door, home) = away("r40-replace", &["--without-spaces"]);
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let (own, there) = (scene.own(), scene.other.store());
    found(&there, &scene.did, &own, &[&scene.stays], false);
    write(&there, &scene.did, &own, "two", "while away", &[]);
    let home = format!("{home} --replace-space {own}");
    run(&printed(&run(&home), "solarpds move-in"));
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["two"]);
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    has_what_she_chose(&scene, &home, "--replace-space", &["two"]);
}
