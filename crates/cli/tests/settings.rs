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

use std::io::{Read, Write};
use std::net::TcpStream;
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
        says.starts_with("The records of this account have not come here yet"),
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
