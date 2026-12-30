//! What somebody changes on the page of their settings and others have to be asked about: a
//! new handle, and an account that is switched on again. The program serves the store as it
//! does for anybody, and the strict PLC directory is on this machine. The rest of the page is
//! tried in the server's own `settings.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod upkeep;

use solarpds_repo::plc::{self, State};
use solarpds_store::{By, Seen, Signed};
use solarpds_testkit::plc::{Answer, How};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use upkeep::{Scene, Server, app_password, nobody, now, until};

/// Somebody at the page, with a password for it.
struct Visitor<'a> {
    server: &'a Server,
    did: &'a str,
    password: String,
}

impl Visitor<'_> {
    fn new<'a>(scene: &Scene, server: &'a Server, did: &'a str) -> Visitor<'a> {
        let store = scene.store();
        let account = store.account(did).unwrap().unwrap();
        let password = store.set_account_password(&account, false, now()).unwrap();
        Visitor {
            server,
            did,
            password,
        }
    }

    /// Sends a form to the page, and gives the status and the text of the answer.
    fn send(&self, more: &str) -> (u16, String) {
        let body = format!("handle={}&password={}{more}", self.did, self.password);
        let mut stream = TcpStream::connect(&self.server.address).unwrap();
        write!(
            stream,
            "POST /account/settings HTTP/1.1\r\nHost: here.test\r\nOrigin: https://here.test\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut got = String::new();
        stream.read_to_string(&mut got).unwrap();
        let (head, _) = got.split_once("\r\n\r\n").unwrap();
        let (_, body) = got.split_once("</head>").unwrap();
        (head[9..12].parse().unwrap(), body.to_owned())
    }

    /// Changes something, by a page opened for that.
    fn change(&self, what: &str, new: &str) -> (u16, String) {
        let (status, page) = self.send("");
        assert_eq!(status, 200, "{page}");
        let (_, ticket) = page.split_once("name=\"ticket\" value=\"").unwrap();
        let ticket = ticket.split_once('"').unwrap().0;
        self.send(&format!("&ticket={ticket}&do={what}&new={new}"))
    }

    #[track_caller]
    fn made(&self, what: &str, new: &str) -> String {
        let (status, page) = self.change(what, new);
        assert_eq!(status, 200, "{page}");
        between(&page, "<p class=\"care\" role=\"status\">")
    }

    #[track_caller]
    fn refused(&self, what: &str, new: &str) -> String {
        let (status, page) = self.change(what, new);
        assert_eq!(status, 400, "{page}");
        between(&page, "<strong>Nothing was changed.</strong> ")
    }
}

#[track_caller]
fn between(page: &str, from: &str) -> String {
    let (_, says) = page.split_once(from).unwrap_or_else(|| panic!("{page}"));
    says.split_once("</p>").unwrap().0.to_owned()
}

fn handle(scene: &Scene, did: &str) -> Option<String> {
    scene.store().account(did).unwrap().unwrap().handle
}

#[test]
fn a_new_handle_goes_to_the_directory_and_comes_back() {
    let scene = Scene::new("settings-handle");
    let did = scene.account("ann.example.org");
    let other = scene.account("bo.example.org");
    // What else its owner has the DID say stays as it is.
    scene.owner_does(&did, |state| {
        state.also_known_as.push("https://ann.example.org".into());
    });
    let args = [
        "plc",
        "change",
        "s.db",
        &did,
        "--handle",
        "eve.example.org",
        "--yes",
    ];
    scene.run(&args).done();
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);

    let before = scene.plc.log(&did).len();
    let says = visitor.refused("handle", "bo.example.org");
    assert_eq!(
        says,
        "another account already has the handle bo.example.org."
    );
    assert_eq!(scene.plc.log(&did).len(), before);

    let says = visitor.made("handle", "%40Ada.Example.Org");
    assert!(
        says.starts_with("Your handle is ada.example.org from now on."),
        "{says}"
    );
    let state = scene.plc.state(&did);
    assert_eq!(
        state.also_known_as,
        ["at://ada.example.org", "https://ann.example.org"]
    );
    assert_eq!(handle(&scene, &did).as_deref(), Some("ada.example.org"));
    server.says(&format!("{did} has its handle as it was asked for"));
    let (status, said) =
        server.get("/xrpc/com.atproto.identity.resolveHandle?handle=ada.example.org");
    assert_eq!((status, said["did"].as_str()), (200, Some(&*did)));

    // The same again sends nothing, and the old one is free.
    let count = scene.plc.log(&did).len();
    assert_eq!(count, before + 1);
    let says = visitor.made("handle", "ada.example.org");
    assert_eq!(says, "Your handle is ada.example.org already.");
    assert_eq!(scene.plc.log(&did).len(), count);
    let their = Visitor::new(&scene, &server, &other);
    their.made("handle", "ann.example.org");
    assert_eq!(handle(&scene, &other).as_deref(), Some("ann.example.org"));
}

/// Somebody else has changed the DID, and it may not have been its owner. To go on top of
/// that would hide it.
#[test]
fn no_handle_goes_on_top_of_what_somebody_else_did() {
    let scene = Scene::new("settings-others");
    let did = scene.account("ann.example.org");
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    scene.owner_does(&did, |state| state.rotation_keys.push(upkeep::did_key(9)));
    let before = scene.plc.log(&did).len();
    let says = visitor.refused("handle", "ada.example.org");
    assert!(
        says.contains("was changed by an operation that this store knows nothing of"),
        "{says}"
    );
    assert_eq!(scene.plc.log(&did).len(), before);
    assert_eq!(handle(&scene, &did).as_deref(), Some("ann.example.org"));
}

#[test]
fn without_the_directory_nothing_is_changed_and_the_page_says_so() {
    let scene = Scene::new("settings-nobody");
    let did = scene.account("ann.example.org");
    app_password(&scene.store(), &did);
    let server = scene.serve_by(&nobody());
    let visitor = Visitor::new(&scene, &server, &did);
    let says = visitor.refused("handle", "ada.example.org");
    assert!(says.contains(&did), "{says}");
    assert_eq!(handle(&scene, &did).as_deref(), Some("ann.example.org"));
    // It is switched off without anybody being asked, and stays off.
    visitor.made("off", "");
    let says = visitor.refused("on", "");
    assert!(says.contains(&did), "{says}");
    let store = scene.store();
    let account = store.account(&did).unwrap().unwrap();
    assert!(store.account_status(&account).unwrap().is_some());
}

#[test]
fn an_account_is_switched_off_and_on_again_from_the_page() {
    let scene = Scene::new("settings-on");
    let did = scene.account("ann.example.org");
    let password = app_password(&scene.store(), &did);
    let server = scene.serve();
    let (token, _) = server.sign_in(&did, &password);
    assert_eq!(server.post(&did, &token).0, 200);
    let visitor = Visitor::new(&scene, &server, &did);

    visitor.made("off", "");
    assert_ne!(server.post(&did, &token).0, 200);
    let status = || {
        let path = format!("/xrpc/com.atproto.sync.getRepoStatus?did={did}");
        server.get(&path).1["active"].as_bool()
    };
    assert_eq!(status(), Some(false));
    let says = visitor.made("on", "");
    assert!(says.starts_with("The account is switched on."), "{says}");
    assert_eq!(status(), Some(true));
    assert_eq!(server.post(&did, &token).0, 200);

    // Nothing was ever written by this one, and it was never anywhere else.
    let fresh = scene.account("bo.example.org");
    let their = Visitor::new(&scene, &server, &fresh);
    their.made("off", "");
    their.made("on", "");
    // Had it been, its records might still be there.
    their.made("off", "");
    let state = scene.plc.state(&fresh);
    scene.moves_away(&fresh);
    scene.owner_does(&fresh, |now| *now = state);
    let says = their.refused("on", "");
    assert!(
        says.starts_with("The account was at https://there.test in the meantime"),
        "{says}"
    );
    scene.moves_away(&fresh);
    let says = their.refused("on", "");
    assert!(says.contains("names https://there.test, and"), "{says}");
    // One that has records here may have more of them there, and is told so.
    visitor.made("off", "");
    let state = scene.plc.state(&did);
    scene.moves_away(&did);
    scene.owner_does(&did, |now| *now = state);
    let says = visitor.made("on", "");
    assert!(
        says.contains("It was at https://there.test for a time, by what its identity says."),
        "{says}"
    );

    // It lives elsewhere by now, and nobody has noticed here yet.
    visitor.made("off", "");
    scene.moves_away(&did);
    let says = visitor.refused("on", "");
    assert!(says.contains("https://there.test"), "{says}");
    until("the account is known to be away", || {
        status() == Some(false)
    });
}

/// A form that was sent twice, as by a double click: nobody is told that a key was stolen, and
/// the next change is made as ever.
#[test]
fn a_handle_that_is_asked_for_twice_at_once_raises_no_alarm() {
    let scene = Scene::new("settings-twice");
    let all = scene.accounts(16);
    let server = scene.serve();
    for (n, did) in (0_u64..).zip(&all) {
        let visitor = Visitor::new(&scene, &server, did);
        visitor.made("handle", "before.example.org");
        scene.slow(Duration::from_millis(15));
        let press = || visitor.change("handle", "after.example.org");
        let answers = std::thread::scope(|scope| {
            let first = scope.spawn(press);
            std::thread::sleep(Duration::from_millis(6 * n));
            let second = scope.spawn(press);
            [first.join().unwrap(), second.join().unwrap()]
        });
        for (status, page) in answers {
            assert_eq!(status, 200, "{n}: {page}");
        }
        assert_eq!(scene.store().known(did).unwrap().found, None, "{n}");
        assert_eq!(scene.plc.log(did).len(), 3, "{n}");
        scene.slow(Duration::ZERO);
        visitor.made("handle", &format!("n{n}.example.org"));
    }
}

/// Has the directory not take what it is sent, and asks for a handle.
fn stuck(scene: &Scene, visitor: &Visitor, name: &str) {
    scene.posts(How::HangsUp);
    let (status, page) = visitor.change("handle", name);
    assert_eq!(status, 400);
    let says = between(&page, "<strong>It is not done yet.</strong> ");
    assert!(says.contains("Press the same again in a minute"), "{says}");
    assert!(!says.contains("solarpds"), "{says}");
    let before = scene.store().before(visitor.did).unwrap();
    assert!(before.operation.is_some());
}

/// That an account has this handle here and at the directory, with nothing on its way.
#[track_caller]
fn is_now(scene: &Scene, did: &str, name: &str) {
    assert_eq!(handle(scene, did).as_deref(), Some(name));
    assert_eq!(scene.plc.state(did).handle(), Some(name));
    assert!(scene.store().before(did).unwrap().operation.is_none());
}

/// Nobody but this server sends it again, so whatever is pressed next does.
#[test]
fn a_handle_that_never_got_there_goes_first_when_another_is_asked_for() {
    let scene = Scene::new("settings-stuck");
    let [did, other] = scene.accounts(2).try_into().unwrap();
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    let their = Visitor::new(&scene, &server, &other);
    stuck(&scene, &visitor, "ada.example.org");
    // Nobody else is given it meanwhile.
    let says = their.refused("handle", "Ada.example.org");
    assert!(
        says.starts_with("another account here has asked for ada.example.org"),
        "{says}"
    );
    server.says(&format!("an operation of {did} that names it is still on"));
    let says = visitor.refused("handle", "eve.example.org");
    assert!(says.contains("has to be over first"), "{says}");
    scene.posts(How::Usual);
    visitor.made("handle", "eve.example.org");
    is_now(&scene, &did, "eve.example.org");
    assert_eq!(scene.plc.log(&did).len(), 3);
    their.made("handle", "ada.example.org");
    is_now(&scene, &other, "ada.example.org");
}

#[test]
fn a_handle_that_never_got_there_is_sent_again_by_the_same_button() {
    let scene = Scene::new("settings-again");
    let did = scene.accounts(1).remove(0);
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    stuck(&scene, &visitor, "ada.example.org");
    scene.posts(How::Usual);
    let says = visitor.made("handle", "ada.example.org");
    assert_eq!(says, "Your handle is ada.example.org already.");
    is_now(&scene, &did, "ada.example.org");
}

/// What the page says goes by what is so then: the first is there by now, or it is kept still.
#[test]
fn a_handle_on_its_way_is_not_nothing() {
    let scene = Scene::new("settings-not-nothing");
    let [did, other] = scene.accounts(2).try_into().unwrap();
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    let not_done = |name: &str| {
        let (status, page) = visitor.change("handle", name);
        assert_eq!(status, 400, "{page}");
        between(&page, "<strong>It is not done yet.</strong> ")
    };
    stuck(&scene, &visitor, "ada.example.org");
    let too_many = "Too many operations within last hour";
    scene.posts(How::Says(Answer::refusal(400, too_many)));
    let says = not_done("ada.example.org");
    assert!(says.contains(too_many), "{says}");
    scene.reads(How::HangsUp);
    let says = not_done("ada.example.org");
    assert!(says.contains("is on its way still"), "{says}");
    scene.reads(How::Usual);

    let their = Visitor::new(&scene, &server, &other);
    stuck(&scene, &their, "eve.example.org");
    scene.posts(How::Usual);
    let says = not_done("eve.example.org");
    assert!(
        says.starts_with("Your handle is ada.example.org now,"),
        "{says}"
    );
    assert!(says.contains("has asked for eve.example.org"), "{says}");
    is_now(&scene, &did, "ada.example.org");
}

/// Whoever has the machine can still give the name to another account by a program of their own,
/// or the directory can have taken it before. The page says who is left without one.
#[test]
fn whoever_is_switched_on_without_a_handle_is_told() {
    let scene = Scene::new("settings-without");
    let [did, other] = scene.accounts(2).try_into().unwrap();
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    stuck(&scene, &visitor, "ada.example.org");
    let args = |did| ["plc", "change", "s.db", did, "--handle", "ada.example.org"];
    let has_asked = [
        "has asked for the handle ada.example.org",
        "`solarpds plc change` with `--close`",
    ];
    scene.run(&args(&other)).stopped(&has_asked);
    let create = ["create-account", "s.db", "--handle", "ada.example.org"];
    let more = ["--hostname", "here.test", "--any-handle"];
    let asked = scene.plc.ledger().all().len();
    scene
        .run(&[&create[..], &more].concat())
        .stopped(&has_asked);
    assert_eq!(scene.plc.ledger().all().len(), asked);
    let names = |state: &mut State| state.also_known_as = vec!["at://ada.example.org".into()];
    scene.owner_does(&other, names);
    scene.posts(How::Usual);
    let their = Visitor::new(&scene, &server, &other);
    their.made("off", "");
    their.made("on", "");
    is_now(&scene, &other, "ada.example.org");
    // Whoever has it can still have it said again, although the first still asks for it.
    scene.run(&args(&other)).done();
    visitor.made("off", "");
    let says = visitor.made("on", "");
    assert!(
        says.contains("says ada.example.org, and another account here has that name"),
        "{says}"
    );
    assert_eq!(handle(&scene, &did), None);
}

/// Two have asked for one name, and the first of them has it: that is what it hears, however
/// long the other's operation stays where it is.
#[test]
fn whoever_has_the_handle_hears_so_while_another_still_asks_for_it() {
    let scene = Scene::new("settings-has-it");
    let [did, other] = scene.accounts(2).try_into().unwrap();
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    stuck(&scene, &visitor, "ada.example.org");
    // It was kept before anybody looked at what others had asked for.
    let (store, log) = (scene.store(), scene.plc.log(&other));
    let (seen, state) = Seen::checked(&other, &log).unwrap();
    let mut state = state.unwrap();
    state.also_known_as = vec!["at://ada.example.org".into()];
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let ours = store.plc_rotation_key().unwrap();
    let theirs = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    let theirs = Signed::checked(&log, &theirs).unwrap();
    let before = store.before(&other).unwrap();
    let by = By::PlcChange;
    let kept = store.keep(&before, &seen, &theirs, by, &scene.plc.url, now());
    kept.unwrap();
    scene.posts(How::Usual);
    for _ in 0..2 {
        let says = visitor.made("handle", "ada.example.org");
        assert_eq!(says, "Your handle is ada.example.org already.");
    }
    is_now(&scene, &did, "ada.example.org");
}

/// An operation of this server's outranks one by a key below its own, and would undo that.
#[test]
fn a_handle_on_its_way_undoes_nothing_that_was_done_since() {
    let scene = Scene::new("settings-undoes");
    let server = scene.serve();
    for is_off in [false, true] {
        let did = scene.account(&format!("ann.{is_off}.example.org"));
        scene.owner_does(&did, |state| state.rotation_keys.push(upkeep::did_key(9)));
        let (path, eve) = ("s.db", format!("eve.{is_off}.example.org"));
        let args = ["plc", "change", path, &did, "--handle", &eve, "--yes"];
        scene.run(&args).done();
        let visitor = Visitor::new(&scene, &server, &did);
        stuck(&scene, &visitor, "ada.example.org");
        if is_off {
            visitor.made("off", "");
        }
        // Its owner has moved it with that key.
        let mut state = scene.plc.state(&did);
        state.services[0].1.endpoint = "https://there.test".into();
        let prev = plc::cid(scene.plc.log(&did).last().unwrap()).unwrap();
        let op = plc::sign(&state.operation(Some(&prev)), &upkeep::key(9)).unwrap();
        scene.plc.take(&did, &op);
        scene.posts(How::Usual);

        let refused = |what: &str, new: &str| {
            let says = visitor.refused(what, new);
            assert!(says.starts_with("somebody has changed did:plc:"), "{says}");
            assert_eq!(scene.plc.state(&did).pds(), Some("https://there.test"));
        };
        match is_off {
            true => refused("on", ""),
            false => {
                refused("handle", "ada.example.org");
                refused("handle", "cat.example.org");
            }
        }
        // It is taken back at the machine, and what the owner did stays.
        scene.run(&["plc", "change", path, &did, "--close"]).done();
        assert_eq!(scene.plc.state(&did).pds(), Some("https://there.test"));
        assert!(scene.store().before(&did).unwrap().operation.is_none());
    }
}

/// No other handle can be asked for while the account is off, so switching it on goes on with
/// what is on its way.
#[test]
fn an_account_is_switched_on_again_with_a_handle_on_its_way() {
    let scene = Scene::new("settings-off-stuck");
    let did = scene.accounts(1).remove(0);
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    stuck(&scene, &visitor, "ada.example.org");
    visitor.made("off", "");
    let says = visitor.refused("on", "");
    assert!(says.contains("has to be over first"), "{says}");
    scene.posts(How::Usual);
    visitor.made("on", "");
    is_now(&scene, &did, "ada.example.org");
}

/// What the directory said a moment ago is not gone by.
#[test]
fn a_handle_is_not_put_on_top_of_what_was_done_since_the_last_one() {
    let scene = Scene::new("settings-since");
    let did = scene.account("ann.example.org");
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    visitor.made("handle", "ada.example.org");
    let log = scene.plc.log(&did);
    // By this server's own key, so that the directory would take the next operation.
    let ours = scene.store().plc_rotation_key().unwrap();
    let mut state = scene.plc.state(&did);
    state.also_known_as.push("https://else.example.org".into());
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    scene.plc.take(&did, &op);
    let says = visitor.refused("handle", "eve.example.org");
    assert!(says.contains("knows nothing of"), "{says}");
    assert_eq!(scene.plc.log(&did).len(), log.len() + 1);
}

#[test]
fn of_two_accounts_that_ask_for_one_handle_at_once_one_is_told_that_it_has_it() {
    let scene = Scene::new("settings-both");
    let all = scene.accounts(24);
    let server = scene.serve();
    scene.slow(Duration::from_millis(15));
    for (n, two) in (0_u64..).zip(all.chunks_exact(2)) {
        let name = format!("both{n}.example.org");
        let [one, other] = [0, 1].map(|n| Visitor::new(&scene, &server, &two[n]));
        let answers = std::thread::scope(|scope| {
            let first = scope.spawn(|| one.change("handle", &name));
            std::thread::sleep(Duration::from_millis(5 * n));
            let second = scope.spawn(|| other.change("handle", &name));
            [first.join().unwrap(), second.join().unwrap()]
        });
        let made = answers.iter().filter(|(status, _)| *status == 200).count();
        assert_eq!(made, 1, "{n}");
        for (did, (status, page)) in two.iter().zip(answers) {
            let has_it = handle(&scene, did).as_deref() == Some(&*name);
            assert_eq!(status == 200, has_it, "{n}: {page}");
            let says = [
                "another account already has the handle",
                "another account here was given that name",
                "another account here has asked for",
            ];
            let is_said = says.iter().any(|says| page.contains(says));
            assert!(has_it || is_said, "{n}: {page}");
        }
    }
}

/// Nothing of it can be missing: it was never anywhere else.
#[test]
fn an_empty_account_of_a_server_that_changed_its_name_is_switched_on_again() {
    let scene = Scene::new("settings-renamed");
    let did = scene.accounts(1).remove(0);
    let goes_by = |name: &str| {
        scene.owner_does(&did, |state| state.services[0].1.endpoint = name.into());
    };
    goes_by("https://old.test");
    goes_by("https://here.test");
    let server = scene.serve();
    let visitor = Visitor::new(&scene, &server, &did);
    visitor.made("off", "");
    visitor.made("on", "");
}
