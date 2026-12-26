//! What the review31_moving tests share: this server and another, someone who
//! moves between them, and someone who stays here.

#![allow(dead_code)]

use crate::common::TempDir;
use crate::mover::{Directory, FAR, Pds, Ran, make_account, room, solarpds, space};
use solarpds_store::Store;
use solarpds_store::space::Owed;
use solarpds_syntax::Tid;

/// This server's store and another server, with the directory both go by.
pub struct Scene {
    pub dir: TempDir,
    pub directory: Directory,
    /// The other server.
    pub other: Pds,
    /// Who moves.
    pub did: String,
    /// Who has an account here, and stays.
    pub stays: String,
}

impl Scene {
    /// Whoever moves is at the other server, and is to come here.
    pub fn coming(name: &str) -> Scene {
        Scene::new(name, "other.db", "other.test")
    }

    /// Whoever moves is here, and is to go to the other server.
    pub fn going(name: &str) -> Scene {
        Scene::new(name, "here.db", "here.test")
    }

    fn new(name: &str, db: &str, host: &str) -> Scene {
        let dir = TempDir::new(&format!("r31-{name}"));
        let directory = Directory::start();
        let other = Pds::start(&dir, "other", &directory);
        drop(Store::open(&dir.file("here.db")).unwrap());
        let did = make_account(&dir, db, "mover.test", host, &directory);
        let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
        Scene {
            dir,
            directory,
            other,
            did,
            stays,
        }
    }

    pub fn here(&self) -> Store {
        Store::open_existing(&self.dir.file("here.db")).unwrap()
    }

    /// A space whose authority is the one who moves.
    pub fn own(&self) -> String {
        room(&self.did, "own")
    }

    /// A space whose authority is somebody on a third server.
    pub fn far(&self) -> String {
        room(FAR, "far")
    }

    /// What `move-out` is given.
    pub fn out_args(&self) -> Vec<&str> {
        vec![
            "move-out",
            "--yes",
            "here.db",
            &self.did,
            "--to",
            &self.other.url,
            "--password",
            "the-password",
            "--plc",
            &self.directory.url,
        ]
    }

    /// What `move-in` is given.
    pub fn in_args(&self) -> Vec<&str> {
        vec![
            "move-in",
            "here.db",
            "--from",
            &self.other.url,
            "--handle",
            "mover.test",
            "--password",
            "the-password",
            "--hostname",
            "here.test",
            "--plc",
            &self.directory.url,
        ]
    }

    /// The same with the DID of the one who moves for the name.
    pub fn did_args(&self) -> Vec<&str> {
        let mut args = self.in_args();
        args[5] = &self.did;
        args
    }

    /// The first run by the name, which the old server does not take: it says which DID to
    /// give and does nothing. Then the same with the DID, which is given back.
    #[track_caller]
    pub fn copy_by_did(&self) -> Ran {
        self.gives_did(&self.copy());
        self.run(self.did_args(), &[])
    }

    /// The same with the second run.
    #[track_caller]
    pub fn finish_by_did(&self) -> Ran {
        self.gives_did(&self.finish());
        self.run(self.did_args(), &["--token", "12345-ABCDE"])
    }

    /// Whoever cannot be asked at the old server is not known by a name.
    #[track_caller]
    fn gives_did(&self, by_name: &Ran) {
        assert!(!by_name.ok, "{}", by_name.said);
        let give = format!("run this same command again with --handle {}", self.did);
        assert!(by_name.said.contains(&give), "{}", by_name.said);
        assert!(!by_name.said.contains("`solarpds "), "{}", by_name.said);
        let account = self.here().account(&self.did).unwrap().unwrap();
        let status = self.here().account_status(&account).unwrap();
        assert!(status.is_some(), "{}", by_name.said);
    }

    /// Runs `move-out`.
    pub fn leave(&self, more: &[&str]) -> Ran {
        self.run(self.out_args(), more)
    }

    /// The first run of `move-in`.
    pub fn copy(&self) -> Ran {
        self.run(self.in_args(), &[])
    }

    /// The second.
    pub fn finish(&self) -> Ran {
        self.run(self.in_args(), &["--token", "12345-ABCDE"])
    }

    /// Runs the program.
    pub fn run<'a>(&self, mut args: Vec<&'a str>, more: &[&'a str]) -> Ran {
        args.extend(more);
        Ran::of(&solarpds(&self.dir, &args).output().unwrap())
    }
}

/// Of whose repos, and in which spaces, a store is still to tell a host
/// elsewhere.
pub fn owed_elsewhere(store: &Store) -> Vec<(String, String)> {
    let owed = store.space_owed(1000).unwrap();
    owed.into_iter()
        .filter_map(|owed| match owed {
            Owed::Repo { space, did, .. } => Some((did, space)),
            _ => None,
        })
        .collect()
}

/// At which revision somebody's repo is in a space's set of writers.
pub fn writer_at(store: &Store, uri: &str, who: &str) -> Option<Tid> {
    let hosted = store.hosted_space(space(uri)).unwrap()?;
    let mut at = None;
    store
        .space_writers(&hosted, None, &mut |writer| {
            if writer.did == who && !writer.removed {
                at = Some(writer.repo_rev);
            }
            true
        })
        .unwrap();
    at
}
