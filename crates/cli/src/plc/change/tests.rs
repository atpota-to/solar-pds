//! `plc change` where it asks somebody else than the PLC directory: whether this server is to
//! be found by its new name, and whose a handle is by the public names. Neither is asked
//! outside by a test.

use super::{Wish, World, may_have, present};
use crate::creating::Names;
use crate::store_common::TempDir;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::Settling;
use solarpds_server::plc_directory::DEFAULT;
use solarpds_store::Store;
use solarpds_testkit::plc::Directory;
use std::cell::RefCell;

const HOST: &str = "old.test";

/// Names that all have this one record, or that nobody can be asked for.
struct Says(Result<&'static str, &'static str>);

impl Names for Says {
    fn texts(&self, _: &str) -> Result<Vec<String>, String> {
        self.0
            .map(|did| vec![format!("did={did}")])
            .map_err(str::to_owned)
    }

    fn page(&self, _: &str) -> Result<Option<(u16, Vec<u8>)>, String> {
        self.0.map(|_| None).map_err(str::to_owned)
    }
}

/// A store at `old.test`, whose accounts have DIDs at a directory.
struct Scene {
    dir: TempDir,
    directory: Directory,
    /// What the server was asked for, and whether it is there.
    asked: RefCell<Vec<String>>,
}

impl Scene {
    fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("change-{name}"));
        drop(Store::open(&dir.file("s.db")).unwrap());
        Scene {
            dir,
            directory: Directory::start(),
            asked: RefCell::default(),
        }
    }

    fn store(&self) -> Store {
        Store::open_existing(&self.dir.file("s.db")).unwrap()
    }

    /// Makes an account with this handle, and a key of its owner's above the store's.
    fn account(&self, handle: &str) -> String {
        let store = self.store();
        let signing = SigningKey::from_bytes(Curve::K256, &[handle.len() as u8; 32]).unwrap();
        let owner = SigningKey::from_bytes(Curve::K256, &[1; 32]).unwrap();
        let ours = store.plc_rotation_key().unwrap();
        let keys = [&owner, &ours].map(|key| key.public().to_did_key());
        let state = State::new(
            keys.to_vec(),
            &signing.public(),
            handle,
            &format!("https://{HOST}"),
        );
        let op = plc::sign(&state.operation(None), &ours).unwrap();
        let did = plc::did_for_genesis(&op).unwrap();
        self.directory.take(&did, &op);
        store.create_account(&did, &signing, 1).unwrap();
        let mut document = Vec::new();
        assert!(plc::document(&did, &state).encode(&mut document));
        store
            .set_identity(&did, Some(handle), &document, 1)
            .unwrap();
        did
    }

    /// Runs the command for all accounts, with a server that says this of itself.
    fn run(&self, wish: Wish<'_>, server: Result<(), &str>) -> Result<(), String> {
        let path = self.dir.file("s.db");
        let path = path.to_str().unwrap();
        let mut plain = vec![path];
        plain.extend(&wish.plain);
        let wish = Wish {
            plain,
            directory: Some(&self.directory.url),
            ..wish
        };
        wish.run(&World {
            names: &Says(Err("nobody is to be asked")),
            server: &|address, did| {
                self.asked.borrow_mut().push(format!("{address} {did}"));
                server.map_err(str::to_owned)
            },
            agrees: &|| panic!("nothing is to be asked"),
            pause: &|_| {},
        })
    }

    /// The server and the first handle of a DID.
    fn says(&self, did: &str) -> (String, String) {
        let state = self.directory.state(did);
        let text = |text: Option<&str>| text.unwrap().to_owned();
        (text(state.pds()), text(state.handle()))
    }
}

/// The accounts would be at an address where nobody is.
#[test]
fn a_new_name_under_which_the_server_is_not_there_yet_is_refused() {
    let scene = Scene::new("nowhere");
    let did = scene.account("ann.example.com");
    let wish = || Wish {
        hostname: Some("new.test"),
        ..Wish::default()
    };
    let said = scene.run(wish(), Err("nobody is there")).unwrap_err();
    assert!(
        said.contains("https://new.test yet: nobody is there."),
        "{said}"
    );
    assert!(said.contains("Nothing was sent"), "{said}");
    assert!(
        said.contains("have new.test lead to this machine"),
        "{said}"
    );
    assert_eq!(scene.asked.take(), [format!("https://new.test {did}")]);
    assert_eq!(scene.directory.log(&did).len(), 1);

    scene.run(wish(), Ok(())).unwrap();
    let named = ("https://new.test".to_owned(), "ann.example.com".to_owned());
    assert_eq!(scene.says(&did), named);
    // The same once more finds it done, and asks nobody whether the server is there.
    scene.asked.take();
    scene.run(wish(), Err("nobody is there")).unwrap();
    assert!(scene.asked.take().is_empty());
    assert_eq!(scene.directory.log(&did).len(), 2);
}

/// A name for the server is a handle for those who have one below it, and that goes with the
/// name. Nobody is left without, and nothing is sent for the others before that is settled.
#[test]
fn handles_below_the_old_name_need_another_along_with_the_new_one() {
    let scene = Scene::new("handles");
    let ann = scene.account("ann.old.test");
    let own = scene.account("old.test");
    let eve = scene.account("eve.example.com");
    let all = Wish {
        hostname: Some("new.test"),
        ..Wish::default()
    };
    let said = scene.run(all, Ok(())).unwrap_err();
    for (did, handle) in [(&ann, "ann.new.test"), (&own, "new.test")] {
        let command = format!("{did} --hostname new.test --handle {handle}");
        assert!(said.contains(&command), "{command}: {said}");
    }
    assert!(!said.contains(&eve), "{said}");
    for did in [&ann, &own, &eve] {
        assert_eq!(scene.directory.log(did).len(), 1);
    }

    // What it says to do does it, one after the other, and then the rest goes together.
    for (did, handle) in [(&ann, "ann.new.test"), (&own, "new.test")] {
        let one = Wish {
            plain: vec![did],
            hostname: Some("new.test"),
            handle: Some(handle.to_owned()),
            ..Wish::default()
        };
        scene.run(one, Ok(())).unwrap();
        let named = ("https://new.test".to_owned(), handle.to_owned());
        assert_eq!(scene.says(did), named);
        let account = scene.store().account(did).unwrap().unwrap();
        assert_eq!(account.handle.as_deref(), Some(handle));
    }
    let all = Wish {
        hostname: Some("new.test"),
        ..Wish::default()
    };
    scene.run(all, Ok(())).unwrap();
    assert_eq!(scene.says(&eve).0, "https://new.test");
    assert_eq!(scene.directory.log(&ann).len(), 2);
}

/// Everybody would see a handle that is somebody else's as not valid.
#[test]
fn a_handle_that_the_public_names_give_to_somebody_else_is_refused() {
    let scene = Scene::new("whose");
    let did = scene.account("ann.example.com");
    let store = scene.store();
    let settling = Settling {
        directory: &scene.directory.url,
        pause: &|_| {},
        ..crate::settling::settling(&store, None)
    };
    let mut now = present(&settling, &did, |_| true).unwrap();
    let whose = |now: &_, names: &Says| may_have(&store, names, now, "new.example.com", HOST);
    let theirs = Says(Ok("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"));
    // Another directory knows nothing of public names.
    whose(&now, &theirs).unwrap();
    now.directory = DEFAULT.to_owned();
    let said = whose(&now, &theirs).unwrap_err();
    assert!(
        said.contains("leads to did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"),
        "{said}"
    );
    // Whoever cannot find that out goes on, and is told so.
    whose(&now, &Says(Err("no answer"))).unwrap();
}
