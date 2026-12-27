//! A repo at another server, held against the one here: which records there a
//! move from here would lose, and what is kept here of what that server has.
//!
//! The other server is played twice at once, with the same records: by a store of
//! this program, and by a model of the reference PDS, which gives another answer
//! to `getRepo?since=`. It keeps one row for each block, so a block that it had
//! already is not new in whatever other record it comes up, and a repo that it
//! takes in has a revision of its own there, and not the one in the commit.
//!
//! The last test makes up histories of an account here and at two others, and holds what
//! is said against what was done. `SEEDS` says how many, `FROM` which is the first and
//! `STEPS` how long each is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir, car_of};
use rusqlite::Connection;
use rusqlite::types::Value as Cell;
use solarpds_drisl::{Cid, Encoder, Value};
use solarpds_mst::{MemoryStore, Visit, WalkOptions, walk};
use solarpds_repo::{CarReader, Commit, Curve, SigningKey};
use solarpds_store::{
    Account, Compared, Difference, Differs, Elsewhere, ImportError, ImportOptions, RecordWrite,
    Since, Stand, Store, preferences_digest,
};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const DID: &str = "did:plc:eeeeeeeeeeeeeeeeeeeeeeee";
const NOW: u64 = 1_800_000_000_000_000;

/// The addresses of the other server: as the one that this program runs, and as
/// the reference.
const OURS: &str = "https://ours.test";
const REFERENCE: &str = "https://reference.test";

/// The first is the start of the second's name, and `.` comes before `/`: by path
/// all of the second come first, and by collection all of the first.
const COLLECTIONS: [&str; 3] = [
    "app.bsky.feed",
    "app.bsky.feed.post",
    "app.bsky.graph.follow",
];

const KINDS: [Differs; 6] = [
    Differs::New,
    Differs::Changed,
    Differs::Deleted,
    Differs::Only,
    Differs::Both,
    Differs::OnlyHere,
];

/// What a repo holds, in short: the text of each record by its path.
type Texts = BTreeMap<String, String>;

/// The writes of one commit: the text that each path has from now on, or none.
type Act = (String, Option<String>);

fn put(path: &str, text: &str) -> Act {
    (path.into(), Some(text.into()))
}

fn gone(path: &str) -> Act {
    (path.into(), None)
}

fn split(path: &str) -> (&str, &str) {
    path.split_once('/').unwrap()
}

/// The record at this path that has this text. Two in one collection that have the
/// same text are the same block.
fn record(path: &str, text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .map(2)
        .text("text")
        .text(text)
        .text("$type")
        .text(split(path).0);
    out
}

fn cid(path: &str, text: &str) -> Cid {
    Cid::of_drisl(&record(path, text))
}

fn signing(seed: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[seed; 32]).unwrap()
}

/// How the other server answers when it is asked what is new since a revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    /// It is not asked: it is not known here when both had the same.
    NotAsked,
    /// As this program: every tree node and every record written since.
    Records,
    /// As the reference: every block that it did not have yet.
    Blocks,
    /// The whole repo, whatever it was asked.
    All,
}

/// A repo at the reference PDS.
#[derive(Clone)]
struct Reference {
    did: String,
    commit: Cid,
    /// The revision that it goes by, which is the commit's unless it took the repo in.
    rev: Tid,
    /// The revision in the commit.
    inner: Tid,
    records: BTreeMap<String, (Cid, Vec<u8>)>,
    /// One row for each block, with the revision at which it came.
    blocks: BTreeMap<Cid, (Tid, Vec<u8>)>,
}

impl Reference {
    /// Makes an account that has a repo with nothing in it.
    fn new(did: &str, now: u64) -> Reference {
        let rev = Tid::from_parts(now, 0).unwrap();
        let repo = Repo::from_records(did, BTreeMap::new(), rev);
        let mut made = Reference {
            did: did.into(),
            commit: repo.commit_cid,
            rev,
            inner: rev,
            records: BTreeMap::new(),
            blocks: BTreeMap::new(),
        };
        made.holds(rev, repo.commit_cid, &repo.blocks());
        made
    }

    /// Has these blocks from now on and no others. One that was there keeps its row.
    fn holds(&mut self, rev: Tid, commit: Cid, blocks: &[(Cid, Vec<u8>)]) {
        let before = std::mem::take(&mut self.blocks);
        for (cid, bytes) in blocks {
            let rev = before.get(cid).map_or(rev, |(rev, _)| *rev);
            self.blocks.insert(*cid, (rev, bytes.clone()));
        }
        (self.commit, self.rev) = (commit, rev);
    }

    /// `importRepo`: the commit stays as it is, and what is new comes at a revision
    /// of this server's own time, whatever the last one was.
    fn takes_in(&mut self, car: &[u8], now: u64) {
        let (root, blocks) = read(car);
        let (commit, _) = walked(car);
        self.records = leaves(car);
        let rev = Tid::from_parts(now, 1).unwrap();
        self.inner = commit.rev;
        self.holds(rev, root, &blocks);
    }

    fn writes(&mut self, acts: &[Act], now: u64) {
        let before = self.records.clone();
        for (path, text) in acts {
            match text {
                Some(text) => {
                    let bytes = record(path, text);
                    self.records
                        .insert(path.clone(), (Cid::of_drisl(&bytes), bytes));
                }
                None => {
                    self.records.remove(path);
                }
            }
        }
        if before == self.records {
            return;
        }
        self.inner = Tid::next(Some(self.inner), now, 1).unwrap();
        let repo = Repo::from_records(&self.did, self.records.clone(), self.inner);
        self.holds(self.inner, repo.commit_cid, &repo.blocks());
    }

    /// `getRepo`: the newest first, and a root whatever there is.
    fn repo(&self, since: Option<Tid>) -> Vec<u8> {
        let mut rows: Vec<(Tid, Cid, Vec<u8>)> = self
            .blocks
            .iter()
            .filter(|(_, (rev, _))| since.is_none_or(|since| *rev > since))
            .map(|(cid, (rev, bytes))| (*rev, *cid, bytes.clone()))
            .collect();
        rows.sort_by(|a, b| b.cmp(a));
        let rows: Vec<_> = rows.into_iter().map(|(_, cid, b)| (cid, b)).collect();
        car_of(&self.commit, &rows)
    }

    fn stand(&self) -> Stand {
        Stand {
            commit: self.commit,
            rev: self.rev,
        }
    }
}

/// The root of a CAR file and its blocks.
fn read(car: &[u8]) -> (Cid, Vec<(Cid, Vec<u8>)>) {
    let reader = CarReader::new(car).unwrap();
    let root = reader.roots()[0];
    let blocks = reader
        .map(|block| block.map(|(cid, bytes)| (cid, bytes.to_vec())).unwrap())
        .collect();
    (root, blocks)
}

/// The commit of a whole repo, and each path in it with its record's CID and that of
/// the tree node which names it.
fn walked(car: &[u8]) -> (Commit, BTreeMap<String, (Cid, Cid)>) {
    let (root, blocks) = read(car);
    let mut store = MemoryStore::new();
    for (cid, bytes) in blocks {
        store.put(cid, bytes);
    }
    let commit = Commit::decode(store.bytes(&root).unwrap()).unwrap();
    let mut paths = BTreeMap::new();
    walk(&mut store, &commit.data, WalkOptions::default(), |visit| {
        if let Visit::Node { cid, node, .. } = visit {
            for entry in &node.entries {
                let path = String::from_utf8(entry.key.clone()).unwrap();
                paths.insert(path, (entry.value, *cid));
            }
        }
        true
    })
    .unwrap();
    (commit, paths)
}

/// The records of a whole repo by their paths.
fn leaves(car: &[u8]) -> BTreeMap<String, (Cid, Vec<u8>)> {
    let blocks: BTreeMap<Cid, Vec<u8>> = read(car).1.into_iter().collect();
    let (_, paths) = walked(car);
    let each = paths.into_iter();
    each.map(|(path, (cid, _))| (path, (cid, blocks[&cid].clone())))
        .collect()
}

/// Every row of every table in a store's file.
fn rows(store: &Path) -> BTreeMap<String, Vec<Vec<Cell>>> {
    let conn = Connection::open(store).unwrap();
    let mut names = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let names: Vec<String> = names
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut all = BTreeMap::new();
    for name in names {
        let mut stmt = conn.prepare(&format!("SELECT * FROM {name}")).unwrap();
        let width = stmt.column_count();
        let found: Vec<Vec<Cell>> = stmt
            .query_map([], |row| (0..width).map(|at| row.get(at)).collect())
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        all.insert(name, found);
    }
    all
}

/// What lies beside a store of what is taken in.
fn scratch_files(store: &Path) -> Vec<PathBuf> {
    let name = store.file_name().unwrap().to_str().unwrap();
    std::fs::read_dir(store.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let found = path.file_name().unwrap().to_str().unwrap();
            found.starts_with(&format!("{name}.import"))
        })
        .collect()
}

fn whole(store: &Store, did: &str) -> Vec<u8> {
    let mut out = Vec::new();
    store.export_repo(did, &mut out).unwrap();
    out
}

/// What this program answers to `getRepo?since=`.
fn new_since(store: &Store, account: &Account, since: Tid) -> Vec<u8> {
    let mut export = store.export_start(account, Some(since));
    let mut out = Vec::new();
    while store.export_next(&mut export, &mut out, 64).unwrap() {}
    out
}

/// What a whole repo holds, in short.
fn texts(car: &[u8]) -> Texts {
    let mut texts = Texts::new();
    for (path, (_, bytes)) in leaves(car) {
        let value = Value::decode(&bytes).unwrap();
        let Some(Value::Text(text)) = value.get("text") else {
            panic!("{value:?}");
        };
        texts.insert(path, text.clone());
    }
    texts
}

/// What was found, by path.
type Found = BTreeMap<String, Differs>;

/// Here, and two other servers of which one is dealt with at a time. Each of them is
/// there twice, as the header says.
struct World {
    here: Store,
    there: Store,
    reference: Reference,
    /// The other one of the two, and which one is not that.
    aside: (Store, Reference),
    at: usize,
    did: String,
    /// The time, and by how much the clocks here and there are ahead of it.
    clock: u64,
    ahead: (u64, u64),
    /// How many copies were put back.
    copies: u32,
    /// Where the stores are. The last to go, after them.
    dir: TempDir,
}

impl World {
    /// An account that has these records here and there, which is known here.
    fn new(name: &str, records: &[Act]) -> World {
        let dir = TempDir::new(&format!("elsewhere-{name}"));
        let mut world = World {
            here: Store::open(&dir.file("here.db")).unwrap(),
            there: Store::open(&dir.file("there.db")).unwrap(),
            reference: Reference::new(DID, NOW),
            aside: (
                Store::open(&dir.file("aside.db")).unwrap(),
                Reference::new(DID, NOW),
            ),
            at: 0,
            did: DID.into(),
            clock: NOW,
            ahead: (0, 0),
            copies: 0,
            dir,
        };
        world.begins(DID);
        world.here(records);
        world.send();
        world
    }

    /// Goes on with another account, which has nothing yet at either.
    fn begins(&mut self, did: &str) {
        self.did = did.into();
        self.clock += 1_000_000;
        let (here, there) = (self.clock + self.ahead.0, self.clock + self.ahead.1);
        self.here.create_account(did, &signing(1), here).unwrap();
        for store in [&self.there, &self.aside.0] {
            store.create_account(did, &signing(2), there).unwrap();
        }
        self.reference = Reference::new(did, there);
        self.aside.1 = Reference::new(did, there);
    }

    /// Deals with the other one of the two from now on.
    fn turns(&mut self) {
        std::mem::swap(&mut self.there, &mut self.aside.0);
        std::mem::swap(&mut self.reference, &mut self.aside.1);
        self.at = 1 - self.at;
    }

    /// Where the one that is dealt with is.
    fn address(&self, server: &str) -> String {
        server.replace("//", ["//one.", "//two."][self.at])
    }

    fn tick(&mut self) -> (u64, u64) {
        self.clock += 1_000;
        (self.clock + self.ahead.0, self.clock + self.ahead.1)
    }

    fn who(&self) -> Account {
        self.here.account(&self.did).unwrap().unwrap()
    }

    fn who_there(&self) -> Account {
        self.there.account(&self.did).unwrap().unwrap()
    }

    /// Writes here, in one commit.
    fn here(&mut self, acts: &[Act]) {
        let now = self.tick().0;
        writes(&self.here, &self.did, acts, now);
    }

    /// Writes there, in one commit.
    fn there(&mut self, acts: &[Act]) {
        let now = self.tick().1;
        writes(&self.there, &self.did, acts, now);
        self.reference.writes(acts, now);
    }

    fn stand_there(&self, server: &str) -> Stand {
        if server == REFERENCE {
            return self.reference.stand();
        }
        let who = self.who_there();
        Stand {
            commit: who.commit,
            rev: who.rev,
        }
    }

    fn known(&self, server: &str) -> Elsewhere {
        let address = self.address(server);
        self.here.elsewhere(&self.who(), &address).unwrap()
    }

    /// Asks what can be told by where the repo stands there now, which notes it if all
    /// that is there is known.
    fn stands(&self, server: &str) -> Since {
        let (now, address) = (self.stand_there(server), self.address(server));
        self.here
            .stands_elsewhere(&self.who(), &address, now)
            .unwrap()
    }

    /// The same for both, of which all is known.
    #[track_caller]
    fn note(&self) {
        for server in [OURS, REFERENCE] {
            assert_eq!(self.stands(server), Since::Nothing, "{server}");
        }
    }

    /// Lets go of all that is known of both.
    fn forgets(&self) {
        for server in [OURS, REFERENCE] {
            let address = self.address(server);
            self.here.forget_elsewhere(&self.who(), &address).unwrap();
        }
    }

    /// Notes that the repo is about to be sent there.
    fn sending(&self) {
        for server in [OURS, REFERENCE] {
            self.sending_to(server);
        }
    }

    fn sending_to(&self, server: &str) {
        let address = self.address(server);
        let sent = self.here.sending_elsewhere(&self.who(), &address).unwrap();
        assert_eq!(sent, self.who().commit);
    }

    /// Sends the repo from here in the place of the one there, and leaves the
    /// account there deactivated.
    fn sends(&mut self) {
        self.sending();
        self.arrives();
    }

    /// Puts what is here in the place of what is there.
    fn arrives(&mut self) {
        let now = self.tick().1;
        let car = whole(&self.here, &self.did);
        self.there.deactivate(&self.did, now).unwrap();
        self.there
            .replace_repo(&mut &car[..], &ImportOptions::default())
            .unwrap();
        self.reference.takes_in(&car, now);
    }

    fn activates_there(&mut self) {
        let now = self.tick().1;
        self.there.activate(&self.did, now).unwrap();
    }

    /// Before it is activated there, which makes another commit of it.
    fn send(&mut self) {
        self.sends();
        self.note();
        self.activates_there();
    }

    /// Makes a copy of the other server, as a backup does.
    fn copies(&self) -> (PathBuf, Reference) {
        let to = self.dir.file(&format!("copy-{}.db", self.at));
        let _ = std::fs::remove_file(&to);
        let conn = Connection::open(self.there.path()).unwrap();
        conn.execute("VACUUM INTO ?1", [to.to_str().unwrap()])
            .unwrap();
        (to, self.reference.clone())
    }

    /// Puts it back to that copy.
    fn puts_back(&mut self, copy: &(PathBuf, Reference)) {
        self.copies += 1;
        let to = self.dir.file(&format!("back-{}.db", self.copies));
        // Into a file that is private, as a store has to be.
        drop(Store::open(&to).unwrap());
        std::fs::write(&to, std::fs::read(&copy.0).unwrap()).unwrap();
        self.there = Store::open(&to).unwrap();
        self.reference = copy.1.clone();
    }

    /// Takes the repo from there in, in the place of the one here, and leaves the
    /// account here deactivated.
    fn receives(&mut self, from: &str) {
        let now = self.tick().0;
        let car = match from {
            REFERENCE => self.reference.repo(None),
            _ => whole(&self.there, &self.did),
        };
        self.here.deactivate(&self.did, now).unwrap();
        self.here
            .replace_repo(&mut &car[..], &ImportOptions::default())
            .unwrap();
    }

    fn activates_here(&mut self) {
        let now = self.tick().0;
        self.here.activate(&self.did, now).unwrap();
    }

    /// Takes the repo from there in, and goes on here with that.
    fn receive(&mut self) {
        self.receives(OURS);
        self.activates_here();
        self.settles();
    }

    /// Holds both against what is here, and keeps what is known then.
    fn settles(&self) {
        for (server, says) in [(OURS, Says::Records), (REFERENCE, Says::Blocks)] {
            if self.stands(server) != Since::Nothing {
                self.compare(says).settle().unwrap();
            }
        }
    }

    /// Which server answers like this.
    fn server(says: Says) -> &'static str {
        match says {
            Says::Blocks => REFERENCE,
            _ => OURS,
        }
    }

    /// The whole repo there, and what is said to be new in it since then.
    fn answers(&self, says: Says, since: Option<Tid>) -> (Vec<u8>, Option<Vec<u8>>) {
        let who = self.who_there();
        match says {
            Says::NotAsked => (whole(&self.there, &self.did), None),
            Says::Records => (
                whole(&self.there, &self.did),
                Some(new_since(&self.there, &who, since.unwrap())),
            ),
            Says::Blocks => (
                self.reference.repo(None),
                Some(self.reference.repo(Some(since.unwrap()))),
            ),
            Says::All => {
                let car = whole(&self.there, &self.did);
                (car.clone(), Some(car))
            }
        }
    }

    /// Holds the repo there against the one here, by what is known here.
    fn compare(&self, says: Says) -> Compared<'_> {
        let server = World::server(says);
        let since = self.known(server).there.map(|it| it.rev);
        let says = match since {
            None if says != Says::All => Says::NotAsked,
            _ => says,
        };
        let (theirs, new) = match server {
            REFERENCE if says == Says::NotAsked => (self.reference.repo(None), None),
            _ => self.answers(says, since),
        };
        let mut new = new.as_deref();
        let new = new.as_mut().map(|new| new as &mut dyn std::io::Read);
        let (who, now) = (self.who(), self.stand_there(server));
        self.here
            .compare_repo(&who, &self.address(server), now, &mut &theirs[..], new)
            .unwrap()
    }

    /// The same, and checks what is so of whatever is found.
    fn found(&self, says: Says) -> Found {
        let server = World::server(says);
        let theirs = match server {
            REFERENCE => self.reference.repo(None),
            _ => whole(&self.there, &self.did),
        };
        let compared = self.compare(says);
        let (there, here) = (leaves(&theirs), leaves(&whole(&self.here, &self.did)));
        assert_eq!(compared.records, there.len() as u64);
        let mut found = Found::new();
        for how in KINDS {
            let some = compared.some(how, None, u32::MAX).unwrap();
            assert_eq!(compared.count(how).unwrap(), some.len() as u64);
            for one in some {
                let path = format!("{}/{}", one.collection, one.rkey);
                let at = |side: &BTreeMap<String, (Cid, Vec<u8>)>| side.get(&path).map(|it| it.0);
                assert_eq!((one.there, one.here), (at(&there), at(&here)), "{path}");
                assert_ne!(one.there, one.here, "{path} does not differ");
                let shape = match how {
                    Differs::New | Differs::Only => one.there.is_some() && one.here.is_none(),
                    Differs::Changed | Differs::Both => one.there.is_some() && one.here.is_some(),
                    Differs::Deleted | Differs::OnlyHere => {
                        one.there.is_none() && one.here.is_some()
                    }
                };
                assert!(shape, "{how:?}: {one:?}");
                if let Some(cid) = one.there {
                    let bytes = compared.record(&cid).unwrap().unwrap();
                    assert_eq!(bytes, there[&path].1);
                }
                let twice = found.insert(path, how);
                assert_eq!(twice, None, "said twice: {one:?}");
            }
        }
        // All of them are named where nothing is known of that server, or it was put back.
        let (is_new, is_back) = self.unsure(server);
        if (is_new || is_back) && !there.is_empty() {
            let mut only_here = here.keys().filter(|path| !there.contains_key(*path));
            assert!(only_here.all(|path| found.contains_key(path)), "{says:?}");
        }
        drop(compared);
        assert!(scratch_files(self.here.path()).is_empty());
        found
    }

    /// What is said to be lost, for it was only ever here, if the repo here gives way to
    /// the one there; and checks what is so of whatever is named.
    fn only_ever_here(&self, says: Says) -> BTreeSet<String> {
        let theirs = match World::server(says) {
            REFERENCE => self.reference.repo(None),
            _ => whole(&self.there, &self.did),
        };
        let (there, here) = (leaves(&theirs), leaves(&whole(&self.here, &self.did)));
        let compared = self.compare(says);
        let (count, some) = compared.only_ever_here(usize::MAX).unwrap();
        assert_eq!(count, some.len() as u64);
        let first = some.first().cloned().into_iter().collect();
        assert_eq!(compared.only_ever_here(1).unwrap(), (count, first));
        let mut names = BTreeSet::new();
        for one in some {
            let path = format!("{}/{}", one.collection, one.rkey);
            let at = |side: &BTreeMap<String, (Cid, Vec<u8>)>| side.get(&path).map(|it| it.0);
            assert_eq!((one.there, one.here), (at(&there), at(&here)), "{path}");
            assert!(one.here.is_some() && one.here != one.there, "{path}");
            assert!(names.insert(path), "said twice: {one:?}");
        }
        names
    }

    /// Whether it is not known where the repo stood there, and whether it stands no later
    /// now than it did.
    fn unsure(&self, server: &str) -> (bool, bool) {
        let (there, now) = (self.known(server).there, self.stand_there(server).rev);
        (there.is_none(), there.is_some_and(|it| it.rev >= now))
    }

    /// Checks that these differ, and in this way, and nothing else.
    #[track_caller]
    fn expect(&self, says: Says, differs: &[(&str, Differs)]) {
        let wanted: Found = differs.iter().map(|(p, how)| ((*p).into(), *how)).collect();
        assert_eq!(self.found(says), wanted, "{says:?}");
    }

    /// The same for both servers that answer what they are asked.
    #[track_caller]
    fn expect_both(&self, differs: &[(&str, Differs)]) {
        self.expect(Says::Records, differs);
        self.expect(Says::Blocks, differs);
    }

    /// Checks that these were only ever here, by either server, and no others.
    #[track_caller]
    fn expect_only_ever_here(&self, wanted: &[&str]) {
        for says in BOTH {
            let named = self.only_ever_here(says);
            assert!(named.iter().eq(wanted), "{says:?}: {named:?}");
        }
    }
}

/// Makes these writes in one commit, each as what it is to what is there.
fn writes(store: &Store, did: &str, acts: &[Act], now: u64) {
    let who = store.account(did).unwrap().unwrap();
    let records: Vec<Option<Vec<u8>>> = acts
        .iter()
        .map(|(path, text)| text.as_ref().map(|text| record(path, text)))
        .collect();
    let writes: Vec<RecordWrite<'_>> = acts
        .iter()
        .zip(&records)
        .map(|((path, _), record)| {
            let (collection, rkey) = split(path);
            let is_there = store.record(&who, collection, rkey).unwrap().is_some();
            match record {
                Some(record) if is_there => RecordWrite::Update {
                    collection,
                    rkey,
                    record,
                },
                Some(record) => RecordWrite::Create {
                    collection,
                    rkey,
                    record,
                },
                None => RecordWrite::Delete { collection, rkey },
            }
        })
        .collect();
    if !writes.is_empty() {
        store.write(did, &writes, now).unwrap();
    }
}

const A: &str = "app.bsky.feed.post/a";
const B: &str = "app.bsky.feed.post/b";
const C: &str = "app.bsky.feed.post/c";
/// In a collection whose name is the start of theirs.
const D: &str = "app.bsky.feed/d";
const E: &str = "app.bsky.graph.follow/e";
/// After all of them.
const F: &str = "app.bsky.graph.follow/f";

// ── What differs, with it known when both had the same ──

/// The commit is another one all the same: the account was signed anew when it was
/// activated there, which only this program does.
#[test]
fn where_nothing_was_written_nothing_differs() {
    let world = World::new("nothing", &[put(A, "one"), put(D, "two")]);
    assert_ne!(world.stand_there(OURS).commit, world.who().commit);
    assert_eq!(world.stand_there(REFERENCE).commit, world.who().commit);
    world.expect_both(&[]);
    world.expect(Says::NotAsked, &[]);
    world.expect(Says::All, &[]);
    // The reference has nothing to give then, not even its commit.
    let since = world.reference.repo(Some(world.reference.rev));
    assert_eq!(read(&since), (world.reference.commit, Vec::new()));
}

#[test]
fn what_was_written_there_since_is_new() {
    let mut world = World::new("new", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(B, "three")]);
    world.there(&[put(E, "four")]);
    world.expect_both(&[(B, Differs::New), (E, Differs::New)]);
    // What was written here meanwhile is nobody's loss.
    world.here(&[put(C, "five")]);
    world.expect_both(&[(B, Differs::New), (E, Differs::New)]);
}

#[test]
fn what_was_changed_there_and_deleted_here_is_new() {
    let mut world = World::new("changed-deleted", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(A, "three")]);
    world.here(&[gone(A)]);
    world.expect_both(&[(A, Differs::New)]);
}

#[test]
fn what_was_changed_there_and_not_here_is_changed() {
    let mut world = World::new("changed", &[put(A, "one"), put(B, "two"), put(D, "two")]);
    world.there(&[put(A, "three")]);
    world.expect_both(&[(A, Differs::Changed)]);
    // Where it says now what another one says, that is in no block that is new to the
    // reference.
    world.there(&[put(A, "two")]);
    world.expect(Says::Records, &[(A, Differs::Changed)]);
    world.expect(Says::Blocks, &[(A, Differs::Both)]);
}

#[test]
fn what_was_deleted_there_and_not_here_is_deleted() {
    let mut world = World::new("deleted", &[put(A, "one"), put(B, "two"), put(D, "two")]);
    world.there(&[gone(A)]);
    world.expect_both(&[(A, Differs::Deleted)]);
    // Unless it was changed or deleted here: then it goes there as it is here.
    world.here(&[put(A, "three")]);
    world.expect_both(&[]);
    world.there(&[gone(B)]);
    world.here(&[gone(B)]);
    world.expect_both(&[]);
}

#[test]
fn what_was_changed_at_both_is_said_to_be() {
    let mut world = World::new("both", &[put(A, "one"), put(B, "two"), put(D, "two")]);
    world.there(&[put(A, "three")]);
    world.here(&[put(A, "four")]);
    // One that was written at both under one key is as well.
    world.there(&[put(C, "five")]);
    world.here(&[put(C, "six")]);
    world.expect_both(&[(A, Differs::Both), (C, Differs::Both)]);
}

#[test]
fn what_was_changed_at_both_to_the_same_is_not_named() {
    let mut world = World::new("alike", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(A, "three"), put(B, "four"), gone(D)]);
    world.here(&[put(B, "four")]);
    world.here(&[put(A, "three"), gone(D)]);
    world.expect_both(&[]);
    world.expect(Says::NotAsked, &[]);
}

#[test]
fn what_was_only_done_here_is_not_named() {
    let both = [put(A, "one"), put(B, "two"), put(D, "two"), put(E, "three")];
    let mut world = World::new("here", &both);
    world.there(&[put(F, "five")]);
    world.here(&[put(A, "six"), gone(B)]);
    world.here(&[put(C, "seven"), gone(D)]);
    world.expect_both(&[(F, Differs::New)]);
}

/// Deleted there and written again as it had been, and deleted here. It was written there
/// all the same, but it has the same name and says the same as one that is known, and so
/// it is taken for that.
#[test]
fn what_was_written_again_there_as_it_was_is_taken_for_what_was_deleted_here() {
    let mut world = World::new("again", &[put(A, "one"), put(D, "two")]);
    world.there(&[gone(A)]);
    world.there(&[put(A, "one")]);
    world.expect_both(&[]);
    world.here(&[gone(A)]);
    world.expect_both(&[]);
}

#[test]
fn what_was_deleted_here_is_not_named_though_others_say_the_same() {
    let both = [put(A, "one"), put(B, "one"), put(D, "one")];
    let mut world = World::new("twin", &both);
    world.there(&[put(F, "two")]);
    world.here(&[gone(A), gone(D)]);
    world.expect_both(&[(F, Differs::New)]);
}

/// Not even one that was deleted here and of which there is a copy.
#[test]
fn where_nothing_was_written_there_nothing_is_named_whatever_was_done_here() {
    let mut world = World::new(
        "quiet",
        &[put(A, "one"), put(B, "one"), put(C, "one"), put(D, "two")],
    );
    world.here(&[gone(A), put(B, "three"), gone(D), put(E, "four")]);
    // The reference still stands at the commit that is known, and is not asked.
    assert_eq!(world.stands(REFERENCE), Since::Nothing);
    let there = world.known(OURS).there.unwrap().rev;
    assert_eq!(world.stands(OURS), Since::Changed(there));
    world.expect(Says::Records, &[]);
    // That is kept, and then it is not asked either.
    world.settles();
    assert_eq!(world.stands(OURS), Since::Nothing);
}

// ── What differs, where nothing is known ──

#[test]
fn where_nothing_is_known_every_record_there_that_is_not_the_same_here_is_named() {
    let mut world = World::new(
        "unknown",
        &[put(A, "one"), put(B, "two"), put(C, "three"), put(D, "two")],
    );
    world.there(&[put(A, "four"), put(E, "five")]);
    world.there(&[gone(C)]);
    world.here(&[put(D, "six"), gone(B)]);
    world.forgets();
    let differs = [
        (A, Differs::Both),
        (B, Differs::Only),
        (C, Differs::OnlyHere),
        (D, Differs::Both),
        (E, Differs::Only),
    ];
    world.expect_both(&differs);
    // Nothing is said by a server that gives something as new to whom nothing is known.
    assert_eq!(world.stands(OURS), Since::Unknown);
}

/// One that does not know what it is asked. What is known here tells all the same which
/// were there before.
#[test]
fn a_server_that_gives_the_whole_repo_as_new_is_seen_through() {
    let mut world = World::new("all", &[put(A, "one"), put(B, "two"), put(D, "two")]);
    world.there(&[put(E, "five"), put(A, "three")]);
    world.here(&[put(D, "six"), gone(B)]);
    let differs = [(A, Differs::Changed), (E, Differs::New)];
    world.expect(Says::All, &differs);
    // One that refuses to say it leaves open why.
    let differs = [(A, Differs::Both), (E, Differs::Only)];
    world.expect(Says::NotAsked, &differs);
}

/// Of a small repo everything can be new, and be given because it is.
#[test]
fn a_server_where_everything_is_new_is_believed() {
    let mut world = World::new("all-new", &[put(A, "one")]);
    world.there(&[put(A, "two"), put(B, "three")]);
    let differs = [(A, Differs::Changed), (B, Differs::New)];
    world.expect_both(&differs);
    world.expect(Says::All, &differs);
    let mut world = World::new("all-new-of-none", &[]);
    world.there(&[put(A, "two"), put(B, "three")]);
    let differs = [(A, Differs::New), (B, Differs::New)];
    world.expect_both(&differs);
    world.expect(Says::All, &differs);
}

// ── The same record at another key ──

/// Its block is not new to the reference, so of that it cannot be told that it was not
/// deleted here.
#[test]
fn a_record_that_was_moved_there_is_named_at_its_new_key() {
    for (name, acts) in [
        ("kept", vec![]),
        ("gone", vec![gone(A)]),
        ("other", vec![put(A, "three")]),
    ] {
        let mut world = World::new(&format!("moved-{name}"), &[put(A, "one"), put(D, "two")]);
        world.there(&[put(B, "one"), gone(A)]);
        world.here(&acts);
        let mut records = vec![(B, Differs::New)];
        let mut blocks = vec![(B, Differs::Only)];
        if acts.is_empty() {
            records.push((A, Differs::Deleted));
            blocks.push((A, Differs::Deleted));
        }
        world.expect(Says::Records, &records);
        world.expect(Says::Blocks, &blocks);
    }
}

#[test]
fn a_record_that_was_changed_there_to_what_another_said_is_named_though_that_one_is_gone() {
    let mut world = World::new("over", &[put(A, "one"), put(B, "two"), put(D, "two")]);
    world.there(&[put(B, "one"), gone(A)]);
    world.here(&[put(B, "three"), gone(A)]);
    world.expect_both(&[(B, Differs::Both)]);
}

/// This program gives the block again for the copy, and that says nothing of the first.
#[test]
fn a_record_that_was_deleted_here_is_not_new_because_a_copy_of_it_was_written_there() {
    let mut world = World::new("copy-of-deleted", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(B, "one")]);
    world.expect(Says::Records, &[(B, Differs::New)]);
    world.expect(Says::Blocks, &[(B, Differs::Only)]);
    world.here(&[gone(A)]);
    world.expect(Says::Records, &[(B, Differs::New)]);
    world.expect(Says::Blocks, &[(B, Differs::Only)]);
}

#[test]
fn a_deletion_there_is_named_though_all_that_is_left_there_is_in_blocks_that_are_new() {
    let mut world = World::new("left-new", &[put(A, "one"), put(C, "two")]);
    world.there(&[put(B, "one"), gone(C)]);
    let differs = [(B, Differs::New), (C, Differs::Deleted)];
    world.expect(Says::Records, &differs);
    let differs = [(B, Differs::Only), (C, Differs::Deleted)];
    world.expect(Says::Blocks, &differs);
}

// ── A repo with nothing in it ──

#[test]
fn of_an_account_that_was_made_anew_there_all_that_it_had_is_only_here() {
    let mut world = World::new("anew", &[put(A, "one"), put(D, "two")]);
    let known = (world.known(OURS), world.known(REFERENCE));
    let (now, rev) = (world.tick().1, world.who().rev);
    let anew = Repo::from_records(DID, BTreeMap::new(), Tid::next(Some(rev), now, 0).unwrap());
    let car = anew.car();
    world.there.deactivate(DID, now).unwrap();
    world
        .there
        .replace_repo(&mut &car[..], &ImportOptions::default())
        .unwrap();
    world.reference = Reference::new(DID, now);
    assert_eq!((world.known(OURS), world.known(REFERENCE)), known);
    for says in [Says::NotAsked, Says::Records, Says::Blocks, Says::All] {
        world.expect(says, &[(A, Differs::OnlyHere), (D, Differs::OnlyHere)]);
    }
}

// ── What is refused ──

/// Everything of a store that a comparison is not to change.
struct Before {
    rows: BTreeMap<String, Vec<Vec<Cell>>>,
    repo: Vec<u8>,
}

impl Before {
    fn of(world: &World) -> Before {
        Before {
            rows: rows(world.here.path()),
            repo: whole(&world.here, DID),
        }
    }

    /// Checks that all is as it was, that nothing is left lying about, and that the
    /// next comparison and the next import work.
    #[track_caller]
    fn check(&self, world: &mut World, what: &str) {
        assert!(scratch_files(world.here.path()).is_empty(), "{what}");
        assert!(rows(world.here.path()) == self.rows, "{what}: a change");
        assert!(whole(&world.here, DID) == self.repo, "{what}: the repo");
        world.expect_both(&[(B, Differs::New)]);
        let who = Repo::build("did:plc:ffffffffffffffffffffffff", 5, 1);
        world
            .here
            .import_repo(&mut &who.car()[..], &ImportOptions::default())
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(scratch_files(world.here.path()).is_empty(), "{what}");
    }
}

/// Has the repo there refused, with an answer or without, and gives the reason.
#[track_caller]
fn refused(name: &str, change: impl FnOnce(&World) -> (Vec<u8>, Option<Vec<u8>>)) -> ImportError {
    let mut world = World::new(name, &[put(A, "one"), put(D, "two")]);
    world.there(&[put(B, "three")]);
    let before = Before::of(&world);
    let (theirs, new) = change(&world);
    let mut new = new.as_deref();
    let new = new.as_mut().map(|new| new as &mut dyn std::io::Read);
    let who = world.who();
    let now = Stand {
        commit: CarReader::new(&theirs[..]).unwrap().roots()[0],
        rev: world.reference.rev,
    };
    let refused = world
        .here
        .compare_repo(&who, REFERENCE, now, &mut &theirs[..], new);
    let Err(why) = refused.map(|it| it.records) else {
        panic!("{name}: it was taken");
    };
    before.check(&mut world, name);
    why
}

/// The repo at the reference, and what is new in it.
fn answers(world: &World) -> (Vec<u8>, Vec<u8>) {
    let since = world.known(REFERENCE).there.unwrap().rev;
    let (theirs, new) = world.answers(Says::Blocks, Some(since));
    (theirs, new.unwrap())
}

#[test]
fn a_repo_that_was_written_to_between_the_two_questions_is_refused() {
    let why = refused("written-between", |world| {
        let (theirs, _) = answers(world);
        let since = world.known(OURS).there.unwrap().rev;
        // The other server's answer is of another commit.
        let (_, new) = world.answers(Says::Records, Some(since));
        (theirs, new)
    });
    assert!(matches!(why, ImportError::Changed), "{why}");
    assert_eq!(why.to_string(), "the repo was written to while it was read");
    // Or both are of another one than where it was said to stand.
    let mut world = World::new("written-after", &[put(A, "one")]);
    let now = world.stand_there(REFERENCE);
    world.there(&[put(B, "two")]);
    let theirs = world.reference.repo(None);
    let who = world.who();
    let refused = world
        .here
        .compare_repo(&who, REFERENCE, now, &mut &theirs[..], None);
    let why = refused.map(|it| it.records);
    assert!(matches!(why, Err(ImportError::Changed)));
}

#[test]
fn the_repo_of_somebody_else_is_refused() {
    let other = Repo::build("did:plc:gggggggggggggggggggggggg", 5, 1);
    let why = refused("somebody", |_| (other.car(), None));
    assert!(
        matches!(&why, ImportError::WrongDid { found } if *found == other.did),
        "{why}"
    );
    let why = refused("somebody-since", |_| (other.car(), Some(other.car())));
    assert!(matches!(why, ImportError::WrongDid { .. }), "{why}");
}

#[test]
fn a_repo_without_its_commit_is_refused() {
    let why = refused("no-commit", |world| {
        let (root, mut blocks) = read(&answers(world).0);
        blocks.retain(|(cid, _)| *cid != root);
        (car_of(&root, &blocks), None)
    });
    assert!(matches!(why, ImportError::MissingCommit(_)), "{why}");
    // It is in what is new, but the repo is the first of the two.
    let why = refused("no-commit-since", |world| {
        let (theirs, new) = answers(world);
        (car_of(&read(&theirs).0, &[]), Some(new))
    });
    assert!(matches!(why, ImportError::MissingCommit(_)), "{why}");
}

#[test]
fn a_repo_that_is_cut_short_or_damaged_is_refused() {
    let why = refused("cut", |world| {
        let (mut theirs, new) = answers(world);
        theirs.truncate(theirs.len() - 1);
        (theirs, Some(new))
    });
    assert!(matches!(why, ImportError::Car(_)), "{why}");
    let why = refused("cut-since", |world| {
        let (theirs, mut new) = answers(world);
        new.truncate(new.len() - 1);
        (theirs, Some(new))
    });
    assert!(matches!(why, ImportError::Car(_)), "{why}");
    let why = refused("damaged-since", |world| {
        let (theirs, mut new) = answers(world);
        *new.last_mut().unwrap() ^= 1;
        (theirs, Some(new))
    });
    assert!(matches!(why, ImportError::HashMismatch(_)), "{why}");
    let why = refused("nothing-since", |world| {
        (answers(world).0, Some(Vec::new()))
    });
    assert!(matches!(why, ImportError::Car(_)), "{why}");
    // One that lacks a tree node, which is seen while its records are listed.
    let why = refused("no-node", |world| {
        let (theirs, new) = answers(world);
        let (root, mut blocks) = read(&theirs);
        let (commit, paths) = walked(&theirs);
        let mut nodes = paths.values().map(|(_, node)| *node);
        let node = nodes.find(|node| *node != commit.data);
        let node = node.unwrap_or(commit.data);
        blocks.retain(|(cid, _)| *cid != node);
        (car_of(&root, &blocks), Some(new))
    });
    assert!(matches!(why, ImportError::Tree(_)), "{why}");
    let why = refused("bad-path", |world| {
        let bytes = record(A, "one");
        let bad = ("no-collection".to_owned(), (Cid::of_drisl(&bytes), bytes));
        let repo = Repo::from_records(DID, BTreeMap::from([bad]), world.reference.rev);
        (repo.car(), None)
    });
    assert!(
        matches!(&why, ImportError::InvalidPath(path) if path == "no-collection"),
        "{why}"
    );
}

// ── What a comparison leaves behind ──

#[test]
fn a_comparison_changes_nothing_and_leaves_nothing_behind() {
    let mut world = World::new("behind", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(B, "three")]);
    let before = Before::of(&world);
    let version = world.here.data_version().unwrap();
    let who = world.who();
    let (theirs, new) = answers(&world);
    let now = world.stand_there(REFERENCE);
    let address = world.address(REFERENCE);
    let compared = world
        .here
        .compare_repo(&who, &address, now, &mut &theirs[..], Some(&mut &new[..]))
        .unwrap();
    let scratch = scratch_files(world.here.path());
    assert_eq!(scratch.len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = scratch[0].metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "others can read it: {mode:o}");
    }
    // A second one meanwhile is refused, and the first is none the worse for it.
    let second = world
        .here
        .compare_repo(&who, &address, now, &mut &theirs[..], None);
    assert!(matches!(
        second.map(|it| it.records),
        Err(ImportError::Store(_))
    ));
    assert_eq!(scratch_files(world.here.path()).len(), 1);
    assert_eq!(compared.count(Differs::New).unwrap(), 1);
    let some = compared.some(Differs::New, None, 9).unwrap();
    assert_eq!(some[0].there, Some(cid(B, "three")));
    drop(compared);
    assert_eq!(world.here.data_version().unwrap(), version);
    before.check(&mut world, "after it");
}

/// Whoever compares goes by what the repo here was then, and so does what is kept of it.
#[test]
fn what_is_written_here_while_a_comparison_is_kept_is_not_in_it() {
    let mut world = World::new("meanwhile", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(A, "three")]);
    let compared = world.compare(Says::Blocks);
    writes(&world.here, DID, &[put(A, "four")], world.clock + 1);
    let some = compared.some(Differs::Changed, None, 9).unwrap();
    assert_eq!(some.len(), 1);
    assert_eq!(some[0].here, Some(cid(A, "one")));
    compared.settle().unwrap();
    drop(compared);
    world.expect_both(&[(A, Differs::Both)]);
}

/// Neither the records nor the blocks of the others in the store are taken for the
/// account's.
#[test]
fn the_others_in_the_store_have_no_part_in_it() {
    const OTHER: &str = "did:plc:hhhhhhhhhhhhhhhhhhhhhhhh";
    let mut world = World::new("others", &[put(A, "one"), put(D, "two")]);
    world.begins(OTHER);
    world.here(&[put(A, "one"), put(B, "three")]);
    world.send();
    world.there(&[put(F, "five")]);
    world.here(&[gone(B)]);
    // The first account has what this one deleted, and at its key.
    writes(&world.here, DID, &[put(B, "three")], world.clock + 5);
    world.expect_both(&[(F, Differs::New)]);
    // Nor what is known of them.
    world.forgets();
    world.expect_both(&[(B, Differs::Only), (F, Differs::Only)]);
    world.did = DID.into();
    assert!(world.known(OURS).there.is_some());
}

// ── What is found, in pages ──

#[test]
fn what_was_found_comes_in_pages_in_the_order_of_names() {
    let mut world = World::new("pages", &[put(A, "one")]);
    let mut acts = Vec::new();
    for collection in COLLECTIONS {
        for rkey in ["1", "2", "a.b", "a-b", "z", "~"] {
            acts.push(put(&format!("{collection}/{rkey}"), "two"));
        }
    }
    world.there(&acts);
    world.there(&[put(A, "three")]);
    world.forgets();
    let compared = world.compare(Says::Blocks);
    assert_eq!(compared.records, 19);
    let name = |it: &Difference| (it.collection.clone(), it.rkey.clone());
    let mut wanted: Vec<_> = acts
        .iter()
        .map(|(path, _)| split(path))
        .map(|(collection, rkey)| (collection.to_owned(), rkey.to_owned()))
        .collect();
    wanted.sort();
    for limit in [1, 2, 5, 6, 7, 17, 18, 19, u32::MAX] {
        let mut all: Vec<Difference> = Vec::new();
        loop {
            let some = compared.some(Differs::Only, all.last(), limit).unwrap();
            assert!(some.len() as u64 <= u64::from(limit));
            if some.is_empty() {
                break;
            }
            all.extend(some);
        }
        let names: Vec<_> = all.iter().map(name).collect();
        assert_eq!(names, wanted, "{limit} at a time");
    }
    let counts = KINDS.map(|how| compared.count(how).unwrap());
    assert_eq!(counts, [0, 0, 0, 18, 1, 0]);
    assert!(compared.some(Differs::Only, None, 0).unwrap().is_empty());
    assert!(compared.some(Differs::New, None, 9).unwrap().is_empty());
    let both = compared.some(Differs::Both, None, 9).unwrap();
    let one = Difference {
        collection: "app.bsky.feed.post".into(),
        rkey: "a".into(),
        there: Some(cid(A, "three")),
        here: Some(cid(A, "one")),
    };
    assert_eq!(both, [one]);
    // What another kind has is no place in this one, but it has a name to go on from.
    let after = compared.some(Differs::Only, both.first(), 1).unwrap();
    assert_eq!(after[0].rkey, "a-b");
}

/// A server can leave out a block, and then only whoever wants that one is without it.
#[test]
fn a_record_is_given_as_it_is_there_if_the_server_gave_it() {
    let mut world = World::new("bytes", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(B, "three"), put(A, "four")]);
    let who = world.who();
    let (root, mut blocks) = read(&world.reference.repo(None));
    let left_out = cid(B, "three");
    blocks.retain(|(cid, _)| *cid != left_out);
    let theirs = car_of(&root, &blocks);
    let now = world.stand_there(REFERENCE);
    let compared = world
        .here
        .compare_repo(&who, "", now, &mut &theirs[..], None)
        .unwrap();
    assert_eq!(compared.count(Differs::Only).unwrap(), 1);
    assert_eq!(compared.record(&left_out).unwrap(), None);
    let there = compared.record(&cid(A, "four")).unwrap();
    assert_eq!(there, Some(record(A, "four")));
    // Not what is only here.
    assert_eq!(compared.record(&cid(A, "one")).unwrap(), None);
}

// ── What is kept ──

fn stand(text: &str, rev: u64) -> Stand {
    Stand {
        commit: Cid::of_drisl(text.as_bytes()),
        rev: Tid::from_parts(rev, 7).unwrap(),
    }
}

#[test]
fn what_can_be_told_goes_by_where_the_repo_stands_there() {
    let world = World::new("stands", &[put(A, "one")]);
    let who = world.who();
    let ask = |server: &str, now: Stand| world.here.stands_elsewhere(&who, server, now).unwrap();
    let at = |commit: Cid, rev: u64| Stand {
        commit,
        ..stand("", rev)
    };
    const THIRD: &str = "https://third.test";
    // Of a server that nothing is known of.
    assert_eq!(ask(THIRD, stand("other", 9)), Since::Unknown);
    assert_eq!(
        world.here.elsewhere(&who, THIRD).unwrap(),
        Elsewhere::default()
    );
    // It stands at the commit that is here, at whatever revision it says that this is.
    assert_eq!(ask(THIRD, at(who.commit, 100)), Since::Nothing);
    let known = world.here.elsewhere(&who, THIRD).unwrap();
    assert_eq!(known.there, Some(at(who.commit, 100)));
    assert_eq!(ask(THIRD, at(who.commit, 999)), Since::Nothing);
    assert_eq!(ask(THIRD, at(who.commit, 1)), Since::Nothing);
    // At another one, which is later, or is not.
    let since = Since::Changed(stand("", 100).rev);
    assert_eq!(ask(THIRD, stand("other", 101)), since);
    assert_eq!(ask(THIRD, stand("other", 100)), Since::Unknown);
    assert_eq!(ask(THIRD, stand("other", 99)), Since::Unknown);
    assert_eq!(world.here.elsewhere(&who, THIRD).unwrap(), known);
    // A server that has no address is not kept anything of.
    assert_eq!(ask("", at(who.commit, 100)), Since::Nothing);
    assert_eq!(
        world.here.elsewhere(&who, "").unwrap(),
        Elsewhere::default()
    );
    assert_eq!(ask("", stand("other", 101)), Since::Unknown);
}

#[test]
fn what_was_sent_is_known_there_once_the_server_stands_at_it() {
    let mut world = World::new("sent", &[put(A, "one"), put(B, "two")]);
    world.here(&[put(A, "three"), gone(B), put(C, "four")]);
    let known = world.known(OURS);
    world.sending();
    let sent = Some(world.who().commit);
    // It did not arrive, as far as is known: what was known before is still known. But it
    // may have, and then what is not there now was deleted.
    let there = known.there;
    assert_eq!(world.known(OURS), Elsewhere { sent, ..known });
    world.expect_both(&[(C, Differs::OnlyHere)]);
    assert_eq!(world.stands(REFERENCE), Since::Nothing);
    // Now it does, and more is done here before anybody asks.
    world.sending();
    world.arrives();
    world.here(&[gone(C), put(A, "five")]);
    world.note();
    for server in [OURS, REFERENCE] {
        let known = world.known(server);
        assert_eq!(
            (known.there, known.sent),
            (Some(world.stand_there(server)), None)
        );
        assert_ne!(known.there, there);
    }
    world.activates_there();
    world.expect_both(&[]);
    world.there(&[gone(A), put(B, "six")]);
    world.expect_both(&[(B, Differs::New)]);
}

/// It arrived, and was activated and written to by the time that anybody asks again.
#[test]
fn what_was_sent_is_known_though_the_answer_was_lost() {
    let mut world = World::new("lost", &[put(A, "one"), put(B, "two")]);
    world.here(&[put(C, "three"), put(D, "four"), put(A, "five")]);
    world.sends();
    world.activates_there();
    world.there(&[put(E, "six"), gone(B)]);
    world.here(&[gone(C), put(D, "seven")]);
    // What was sent and deleted or changed here since is not taken for what was written
    // there.
    world.expect_both(&[(B, Differs::Deleted), (E, Differs::New)]);
    // Nor by a server that nothing was known of.
    let mut world = World::new("lost-first", &[put(A, "one")]);
    world.forgets();
    world.here(&[put(C, "three")]);
    world.sends();
    world.activates_there();
    world.there(&[put(E, "six")]);
    world.here(&[gone(C), put(A, "seven")]);
    world.expect_both(&[(E, Differs::Only)]);
}

#[test]
fn what_was_taken_in_is_known_there_and_at_no_other_server() {
    for (from, says, other) in [
        (OURS, Says::Records, Says::Blocks),
        (REFERENCE, Says::Blocks, Says::Records),
    ] {
        let mut world = World::new("taken", &[put(A, "one"), put(B, "two")]);
        world.there(&[put(A, "three"), gone(B), put(C, "four")]);
        world.receives(from);
        world.activates_here();
        world.here(&[gone(C), put(A, "five")]);
        // Either has just what came, and it may have come from either.
        world.expect_both(&[]);
        assert_eq!(world.stands(from), Since::Nothing, "{from}");
        assert_eq!(world.known(from).there, Some(world.stand_there(from)));
        world.there(&[put(D, "six")]);
        world.expect(says, &[(D, Differs::New)]);
        // It came from the one, and so it was written at the other as well.
        let differs = [(A, Differs::Both), (C, Differs::New), (D, Differs::New)];
        world.expect(other, &differs);
        // One that was not there before stands where it is said to stand, and nowhere else.
        world.turns();
        let since = world.stands(REFERENCE);
        assert!(matches!(since, Since::Unknown), "{since:?}");
    }
}

/// Brings some of what differs here as [`Compared::brought`] is told of it.
fn brings(world: &World, compared: &Compared<'_>, how: Differs, paths: &[&str]) {
    for one in compared.some(how, None, 99).unwrap() {
        let path = format!("{}/{}", one.collection, one.rkey);
        if !paths.contains(&path.as_str()) {
            continue;
        }
        let text = one.there.map(|cid| {
            let bytes = compared.record(&cid).unwrap().unwrap();
            let value = Value::decode(&bytes).unwrap();
            match value.get("text") {
                Some(Value::Text(text)) => text.clone(),
                _ => panic!("{value:?}"),
            }
        });
        writes(&world.here, &world.did, &[(path, text)], world.clock + 1);
        let before = compared.count(how).unwrap();
        compared.brought(how, &one).unwrap();
        assert_eq!(compared.count(how).unwrap(), before - 1);
    }
}

const BOTH: [Says; 2] = [Says::Records, Says::Blocks];

#[test]
fn once_all_was_brought_nothing_is_left_to_tell() {
    for says in BOTH {
        let mut world = World::new("brought", &[put(A, "one"), put(B, "two"), put(D, "six")]);
        world.there(&[put(A, "three"), put(C, "four")]);
        world.there(&[put(E, "five"), gone(D)]);
        let compared = world.compare(says);
        brings(&world, &compared, Differs::New, &[C, E]);
        brings(&world, &compared, Differs::Changed, &[A]);
        brings(&world, &compared, Differs::Deleted, &[D]);
        compared.settle().unwrap();
        drop(compared);
        let server = World::server(says);
        assert_eq!(world.stands(server), Since::Nothing);
        world.expect(says, &[]);
        // They are deleted or changed here, and one is written there.
        world.here(&[gone(C), put(A, "seven"), gone(B), put(D, "six")]);
        world.there(&[put(F, "eight")]);
        world.expect(says, &[(F, Differs::New)]);
        // And there as well.
        world.there(&[gone(C), put(A, "nine"), gone(E)]);
        world.expect(
            says,
            &[(A, Differs::Both), (E, Differs::Deleted), (F, Differs::New)],
        );
    }
}

#[test]
fn what_was_left_is_told_again_and_what_was_brought_is_not() {
    for says in BOTH {
        let both = [put(A, "one"), put(B, "two"), put(D, "six"), put(F, "ten")];
        let mut world = World::new("left", &both);
        world.there(&[put(A, "three"), put(C, "four"), put(B, "eleven")]);
        world.there(&[put(E, "five"), gone(D), put(F, "twelve")]);
        world.here(&[put(F, "thirteen")]);
        let server = World::server(says);
        let known = world.known(server);
        let compared = world.compare(says);
        brings(&world, &compared, Differs::New, &[C]);
        brings(&world, &compared, Differs::Changed, &[A]);
        compared.settle().unwrap();
        drop(compared);
        // Where it stands there is not kept, or what is left would not be asked about.
        assert_eq!(world.known(server), known);
        let left = [
            (B, Differs::Changed),
            (D, Differs::Deleted),
            (E, Differs::New),
            (F, Differs::Both),
        ];
        world.expect(says, &left);
        // Whatever becomes of what was brought.
        world.here(&[gone(C), put(A, "seven")]);
        world.expect(says, &left);
        world.compare(says).settle().unwrap();
        world.expect(says, &left);
        // It is written there again.
        world.there(&[put(C, "eight"), put("app.bsky.feed/more", "nine")]);
        let more = [(C, Differs::New), ("app.bsky.feed/more", Differs::New)];
        world.expect(says, &[&left[..], &more[..]].concat());
        // The rest is decided here, in an app.
        world.here(&[put(B, "eleven"), gone(D), put(E, "five"), put(F, "twelve")]);
        world.here(&[put(C, "eight"), put("app.bsky.feed/more", "nine")]);
        world.expect(says, &[]);
        world.compare(says).settle().unwrap();
        assert_eq!(world.stands(server), Since::Nothing);
    }
}

/// It was changed there, to what the reference had already, and so it is not said by whom
/// it was. That it had been at both is known all the same, once it is deleted there.
#[test]
fn what_was_left_as_it_is_here_is_still_known_to_have_been_there() {
    let mut world = World::new("left-both", &[put(A, "one"), put(B, "two")]);
    world.there(&[put(A, "two")]);
    world.expect(Says::Blocks, &[(A, Differs::Both)]);
    world.compare(Says::Blocks).settle().unwrap();
    world.expect(Says::Blocks, &[(A, Differs::Both)]);
    world.there(&[gone(A)]);
    world.expect(Says::Blocks, &[(A, Differs::Deleted)]);
}

/// Nothing was known, and why each is only there is not told, nor why one is only here.
/// Those that are left stay so, and those that were brought are known.
#[test]
fn what_is_known_of_some_only_tells_of_those() {
    for says in BOTH {
        let mut world = World::new("some", &[put(A, "one"), put(B, "two"), put(D, "six")]);
        world.there(&[put(C, "four"), put(E, "five")]);
        world.here(&[gone(B)]);
        world.forgets();
        let differs = [(B, Differs::Only), (C, Differs::Only), (E, Differs::Only)];
        world.expect(says, &differs);
        let compared = world.compare(says);
        brings(&world, &compared, Differs::Only, &[C]);
        compared.settle().unwrap();
        drop(compared);
        let server = World::server(says);
        assert_eq!(world.known(server), Elsewhere::default());
        let left = [(B, Differs::Only), (E, Differs::Only)];
        world.expect(says, &left);
        // One that was brought and one that was at both are gone here by now, and two of
        // those that are known were changed or deleted there: the one is seen, and of the
        // other it is not said that it is new.
        world.here(&[gone(C), put(F, "seven")]);
        let left = [&left[..], &[(F, Differs::OnlyHere)]].concat();
        world.expect(says, &left);
        world.there(&[gone(A), put(D, "eight")]);
        let known = [(A, Differs::Deleted), (D, Differs::Both)];
        world.expect(says, &[&left[..], &known[..]].concat());
    }
}

/// It stands earlier than it did, and what it lacks was not deleted.
#[test]
fn a_server_that_was_put_back_to_a_copy_has_not_deleted_what_it_lost() {
    let both = [put(A, "one"), put(B, "two"), put(D, "six")];
    let mut world = World::new("back", &both);
    let copy = world.copies();
    world.here(&[gone(A), put(B, "three"), put(C, "four")]);
    world.send();
    world.puts_back(&copy);
    for says in BOTH {
        assert_eq!(world.stands(World::server(says)), Since::Unknown);
        // Those from before: here they were deleted and changed since.
        let differs = [
            (A, Differs::Only),
            (B, Differs::Both),
            (C, Differs::OnlyHere),
        ];
        world.expect(says, &differs);
    }
}

/// It has been written to since, and stands later than it did. By nothing it can be seen
/// that it was put back, and what it lost looks as if it had been deleted.
#[test]
fn what_a_server_lost_that_was_put_back_and_written_to_is_said_to_be_deleted() {
    let both = [put(A, "one"), put(B, "two"), put(D, "six")];
    let mut world = World::new("back-later", &both);
    let copy = world.copies();
    world.here(&[gone(A), put(B, "three"), put(C, "four")]);
    world.send();
    world.puts_back(&copy);
    world.there(&[put(E, "five")]);
    for says in BOTH {
        let since = world.stands(World::server(says));
        assert!(matches!(since, Since::Changed(_)), "{since:?}");
        let differs = [
            (A, Differs::Only),
            (B, Differs::Both),
            (C, Differs::Deleted),
            (E, Differs::New),
        ];
        world.expect(says, &differs);
    }
}

/// What was written there after the copy was made and brought here is known, and one that
/// was not is gone.
#[test]
fn a_server_that_was_put_back_to_where_it_stood_when_that_was_kept_has_nothing_new() {
    let mut world = World::new("back-same", &[put(A, "one"), put(B, "two")]);
    let stood = [OURS, REFERENCE].map(|server| world.stand_there(server));
    world.settles();
    let copy = world.copies();
    world.there(&[put(C, "three"), gone(A)]);
    world.puts_back(&copy);
    assert_eq!([OURS, REFERENCE].map(|it| world.stand_there(it)), stood);
    world.note();
    world.expect_both(&[]);
}

fn has_table(store: &Store) -> bool {
    rows(store.path()).contains_key("elsewhere")
}

#[test]
fn what_is_known_of_a_server_is_kept_for_each_and_forgotten_for_each() {
    const OTHER: &str = "did:plc:hhhhhhhhhhhhhhhhhhhhhhhh";
    let dir = TempDir::new("elsewhere-kept");
    let store = Store::open(&dir.file("a.db")).unwrap();
    for did in [DID, OTHER] {
        store.create_account(did, &signing(1), NOW).unwrap();
        writes(&store, did, &[put(A, "one")], NOW + 1);
    }
    let [who, other] = [DID, OTHER].map(|did| store.account(did).unwrap().unwrap());
    let nothing = Elsewhere::default();
    assert_eq!(store.elsewhere(&who, OURS).unwrap(), nothing);
    assert!(!has_table(&store), "reading made it");
    // For a server without an address nothing is written either.
    assert_eq!(store.sending_elsewhere(&who, "").unwrap(), who.commit);
    store.same_preferences_elsewhere(&who, "", None).unwrap();
    store.forget_elsewhere(&who, "").unwrap();
    assert!(!has_table(&store));

    let there = Stand {
        commit: who.commit,
        ..stand("", 7)
    };
    let digest = Some(Cid::of_drisl(b"preferences"));
    let ask = store.stands_elsewhere(&who, OURS, there).unwrap();
    assert_eq!(ask, Since::Nothing);
    store
        .same_preferences_elsewhere(&who, OURS, digest)
        .unwrap();
    assert_eq!(store.sending_elsewhere(&who, OURS).unwrap(), who.commit);
    let all = Elsewhere {
        there: Some(there),
        sent: Some(who.commit),
        preferences: digest,
        given: None,
    };
    assert_eq!(store.elsewhere(&who, OURS).unwrap(), all);
    assert_eq!(store.elsewhere(&who, REFERENCE).unwrap(), nothing);
    assert_eq!(store.elsewhere(&other, OURS).unwrap(), nothing);
    store.sending_elsewhere(&who, REFERENCE).unwrap();
    store
        .same_preferences_elsewhere(&other, OURS, digest)
        .unwrap();
    drop(store);

    let store = Store::open_existing(&dir.file("a.db")).unwrap();
    assert_eq!(store.elsewhere(&who, OURS).unwrap(), all);
    store.same_preferences_elsewhere(&who, OURS, None).unwrap();
    let without = Elsewhere {
        preferences: None,
        ..all
    };
    assert_eq!(store.elsewhere(&who, OURS).unwrap(), without);
    store.forget_elsewhere(&who, OURS).unwrap();
    assert_eq!(store.elsewhere(&who, OURS).unwrap(), nothing);
    let sent = Some(who.commit);
    assert_eq!(store.elsewhere(&who, REFERENCE).unwrap().sent, sent);
    assert_eq!(store.elsewhere(&other, OURS).unwrap().preferences, digest);
}

/// A revision that no commit here can follow is not kept, and nothing is told by the
/// commit alone then: that is no worse than knowing nothing.
#[test]
fn a_revision_that_is_out_of_range_is_kept_as_none() {
    let world = World::new("range", &[put(A, "one")]);
    let now = Stand {
        commit: world.who().commit,
        rev: Tid::parse("jzzzzzzzzzzzz").unwrap(),
    };
    let ask = |now| world.here.stands_elsewhere(&world.who(), "far", now);
    assert_eq!(ask(now).unwrap(), Since::Nothing);
    let known = world.here.elsewhere(&world.who(), "far").unwrap();
    assert_eq!(known, Elsewhere::default());
    assert_eq!(ask(stand("other", NOW)).unwrap(), Since::Unknown);
}

/// An account that is active, and a repo that turns out to be damaged once the one here
/// is already gone.
#[test]
fn a_repo_that_is_refused_changes_neither_records_nor_what_is_known() {
    let mut world = World::new("refused", &[put(A, "one"), put(B, "two")]);
    world.there(&[put(C, "three"), put(B, "four")]);
    let car = whole(&world.there, DID);
    let options = ImportOptions::default();
    let before = rows(world.here.path());
    let active = world.here.replace_repo(&mut &car[..], &options);
    assert!(matches!(active, Err(ImportError::AccountExists(_))));
    assert!(rows(world.here.path()) == before);
    world.here.deactivate(DID, world.clock).unwrap();
    let before = rows(world.here.path());
    let (root, mut blocks) = read(&car);
    blocks.retain(|(it, _)| *it != cid(C, "three"));
    let damaged = car_of(&root, &blocks);
    let refused = world.here.replace_repo(&mut &damaged[..], &options);
    assert!(matches!(refused, Err(ImportError::MissingRecord { .. })));
    assert!(rows(world.here.path()) == before);
    assert!(scratch_files(world.here.path()).is_empty());
    world.here.replace_repo(&mut &car[..], &options).unwrap();
}

/// From one server home and on to another and home again, and then to the first.
#[test]
fn what_was_done_at_a_second_server_is_not_said_to_be_the_first_ones() {
    let mut both = vec![
        put(A, "one"),
        put(B, "two"),
        put(C, "three"),
        put(D, "four"),
    ];
    both.push(put(E, "five"));
    let mut world = World::new("second", &both);
    // On to the second, where one is changed, one deleted and one written.
    world.here(&[put("app.bsky.feed/here", "six")]);
    world.turns();
    world.send();
    world.there(&[put(A, "seven"), gone(B)]);
    world.there(&[put("app.bsky.feed/two", "eight")]);
    world.receive();
    world.here(&[put(E, "nine"), put("app.bsky.feed/home", "ten")]);
    // The second has not been written to since, nor has the first.
    world.note();
    world.turns();
    assert_eq!(world.stands(REFERENCE), Since::Nothing);
    world.expect(Says::Records, &[]);
    // One that was changed here, one that was changed at the second, one that was deleted
    // there, two of which nobody else did anything, and a new one.
    world.there(&[put(E, "eleven"), put(A, "twelve"), put(C, "thirteen")]);
    world.there(&[gone(D), put(F, "fourteen")]);
    world.there(&[put(B, "fifteen")]);
    let differs = [
        (A, Differs::Both),
        (B, Differs::New),
        (C, Differs::Changed),
        (D, Differs::Deleted),
        (E, Differs::Both),
        (F, Differs::New),
    ];
    world.expect_both(&differs);
    // It says the same once the account has been to the second and back once more.
    world.turns();
    world.send();
    world.there(&[put("app.bsky.feed/more", "sixteen")]);
    world.receive();
    world.turns();
    world.expect_both(&differs);
}

// ── What was here once, and is not known any more ──

/// A known limit. What was sent there or taken in from there is kept until something is
/// sent or taken in again, and what was brought once all of it was. Whoever was cut off
/// before that could be noted, and then goes on with another one, has nothing left to say
/// that a record had been here. If it was deleted or changed here since, it is taken for
/// one that was written there, and comes back if it is brought. To keep all that was ever
/// here would mend that, and would then pass over records that were written there: one
/// that comes back can be deleted again, and one that is missed is lost.
#[test]
fn what_was_deleted_here_is_said_to_be_new_there_if_that_it_was_here_was_never_noted() {
    let both = [put(A, "one"), put(D, "two")];
    let differs = [(A, Differs::Changed), (C, Differs::New)];
    // It was sent and arrived, nobody was told, and another one did not arrive.
    let mut world = World::new("twice", &both);
    world.here(&[put(C, "three"), put(A, "four")]);
    world.sends();
    world.activates_there();
    world.here(&[gone(C), put(A, "one")]);
    world.expect_both(&[]);
    world.sending();
    world.expect_both(&differs);

    // It was taken in from there, and then another repo from elsewhere.
    let mut world = World::new("in-twice", &both);
    world.there(&[put(C, "three"), put(A, "four")]);
    world.receives(OURS);
    world.activates_here();
    world.here(&[gone(C), put(A, "one")]);
    world.expect_both(&[]);
    world.turns();
    world.send();
    world.receive();
    world.turns();
    world.expect_both(&differs);

    // It was brought, and that was cut off.
    for says in BOTH {
        let mut world = World::new("cut-off", &both);
        world.there(&[put(C, "three"), put(A, "four")]);
        let compared = world.compare(says);
        brings(&world, &compared, Differs::New, &[C]);
        brings(&world, &compared, Differs::Changed, &[A]);
        drop(compared);
        world.expect(says, &[]);
        world.here(&[gone(C), put(A, "one")]);
        world.expect(says, &differs);
    }
}

/// It was sent and arrived, nobody was told, and then it was deleted there. That it was
/// there is not known, but it may have been.
#[test]
fn what_was_sent_and_deleted_there_is_told_though_the_answer_was_lost() {
    let mut world = World::new("sent-deleted", &[put(A, "one")]);
    world.here(&[put(C, "three")]);
    world.sends();
    world.activates_there();
    world.there(&[gone(C)]);
    world.here(&[put(D, "four")]);
    world.expect_both(&[(C, Differs::OnlyHere)]);
    // A known limit: if nothing is left there, it is taken for never having arrived.
    world.there(&[gone(A)]);
    world.expect_both(&[(A, Differs::OnlyHere)]);
    // It says nothing of what is there, and so all of that can be kept as known.
    for says in BOTH {
        world.compare(says).settle().unwrap();
        world.expect(says, &[]);
    }
    world.note();
}

/// The server said that it took it, and did not say where it stands with that. So it is
/// known what was there, and what became of it.
#[test]
fn what_was_sent_and_taken_is_known_there_though_not_where_it_stands() {
    let mut world = World::new("sent-taken", &[put(A, "one"), put(B, "two")]);
    world.forgets();
    world.here(&[put(C, "three"), put(D, "four")]);
    world.sends();
    for server in [OURS, REFERENCE] {
        let address = world.address(server);
        let who = world.who();
        world.here.arrived_elsewhere(&who, &address).unwrap();
        assert_eq!(world.known(server).there, None);
    }
    world.activates_there();
    world.there(&[gone(C), put(A, "five")]);
    // It is known to have been there, and is not said to have been only here.
    world.expect_only_ever_here(&[]);
    world.expect_both(&[(A, Differs::Both), (C, Differs::Deleted)]);
    world.here(&[put(E, "six")]);
    world.expect_only_ever_here(&[E]);
    // What nothing was ever sent to has taken nothing.
    let who = world.who();
    world
        .here
        .arrived_elsewhere(&who, "https://none.test")
        .unwrap();
    assert_eq!(
        world
            .here
            .elsewhere(&who, "https://none.test")
            .unwrap()
            .sent,
        None
    );
}

/// The first move there did not arrive. That the account has nothing there says nothing of
/// what is here.
#[test]
fn what_was_sent_to_a_new_account_and_did_not_arrive_is_nothing_to_name() {
    let mut world = World::new("sent-never", &[]);
    world.forgets();
    world.here(&[put(A, "one"), put(C, "three")]);
    world.sending();
    world.expect_both(&[]);
}

/// A known limit. What was brought before that was noted is not kept as what that server
/// had, and so it is taken for what was written here.
#[test]
fn what_was_brought_and_deleted_there_is_not_told_if_that_was_never_noted() {
    for says in BOTH {
        let mut world = World::new("brought-deleted", &[put(A, "one")]);
        world.there(&[put(C, "three")]);
        brings(&world, &world.compare(says), Differs::New, &[C]);
        world.there(&[gone(C)]);
        world.expect(says, &[]);
    }
}

// ── A repo that was taken in, and nobody knows from where ──

/// It is later than what is known of this server, and so it may have come from there. Then
/// what it had was here, and what is not there any more may have been deleted there.
#[test]
fn a_later_repo_that_was_taken_in_may_have_come_from_there() {
    let mut world = World::new("later", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(B, "three"), put(C, "four")]);
    world.receives(OURS);
    world.activates_here();
    world.here(&[gone(B), put(F, "five")]);
    world.there(&[gone(C), gone(D), put(E, "six")]);
    let differs = [
        (C, Differs::OnlyHere),
        (D, Differs::Deleted),
        (E, Differs::New),
    ];
    world.expect_both(&differs);
}

/// One from before what is known of this server says no more than that does: what it had
/// and that has not was written there since.
#[test]
fn an_earlier_repo_that_was_taken_in_says_nothing_of_what_came_after() {
    let mut world = World::new("earlier", &[put(A, "one"), put(D, "two")]);
    world.there(&[put(B, "three"), put(A, "four")]);
    world.receives(OURS);
    world.activates_here();
    world.here(&[gone(B), put(A, "five")]);
    world.send();
    world.there(&[put(B, "three"), put(A, "four")]);
    world.expect_both(&[(A, Differs::Changed), (B, Differs::New)]);
}

/// It came from another server, and once that is known it says nothing of this one. It is
/// known by asking where that one stands, also if it stood there before.
#[test]
fn a_repo_that_is_known_to_have_come_from_another_server_says_nothing_of_this_one() {
    for stood_there in [false, true] {
        let mut world = World::new("came-from", &[put(A, "one"), put(D, "two")]);
        world.turns();
        world.send();
        world.there(&[put(B, "three"), put(C, "four")]);
        world.receives(OURS);
        if stood_there {
            assert_eq!(world.stands(OURS), Since::Nothing);
            world.receives(OURS);
        }
        world.activates_here();
        world.here(&[gone(B)]);
        world.turns();
        world.there(&[put(B, "three")]);
        // As far as is known it may have been this one's.
        world.expect_both(&[(C, Differs::OnlyHere)]);
        world.turns();
        assert_eq!(world.stands(OURS), Since::Nothing);
        world.turns();
        world.expect_both(&[(B, Differs::New)]);
    }
}

/// As a profile that is changed back.
#[test]
fn what_was_put_back_there_to_what_it_was_before_is_told() {
    const PROFILE: &str = "app.bsky.actor.profile/self";
    let both = [put(PROFILE, "one"), put(C, "two"), put(D, "three")];
    let mut world = World::new("profile", &both);
    world.there(&[put(A, "four")]);
    world.receive();
    world.here(&[put(PROFILE, "five"), gone(C)]);
    world.send();
    world.there(&[put(PROFILE, "one"), put(C, "two")]);
    world.expect_both(&[(PROFILE, Differs::Changed), (C, Differs::New)]);
    // A known limit. If nothing is known of this server, the repo that was taken in may
    // have been its last, and then both were changed here.
    world.forgets();
    world.expect_both(&[]);
}

/// A profile that was changed here, and a server that was put back to a copy from long before
/// that. The one that it has was here once, so nothing is lost if it goes, and it does lack
/// the one that is here.
#[test]
fn what_a_server_that_was_put_back_has_as_it_was_here_before_is_seen_to_be_older() {
    const PROFILE: &str = "app.bsky.actor.profile/self";
    let mut world = World::new("profile-back", &[put(PROFILE, "one"), put(D, "two")]);
    let copy = world.copies();
    world.there(&[put(A, "three")]);
    world.receive();
    world.here(&[put(PROFILE, "four"), gone(A)]);
    world.send();
    world.puts_back(&copy);
    world.expect_both(&[]);
    for says in BOTH {
        let compared = world.compare(says);
        let (count, some) = compared.not_as_here(5).unwrap();
        let named: Vec<&str> = some.iter().map(|it| it.rkey.as_str()).collect();
        assert_eq!((count, named), (1, vec!["self"]), "{says:?}");
        assert_eq!(compared.not_as_here(0).unwrap(), (1, Vec::new()));
    }
}

// ── What was only ever here ──

#[test]
fn what_was_written_here_and_was_at_no_other_server_is_named_before_it_is_lost() {
    let mut world = World::new("ever", &[put(A, "one"), put(B, "two"), put(D, "six")]);
    world.expect_only_ever_here(&[]);
    world.here(&[put(C, "three"), put(A, "four"), gone(B)]);
    // What was deleted there was there, and what was written there is not lost.
    world.there(&[gone(D), put(E, "five")]);
    world.expect_only_ever_here(&[A, C]);
    // What is there as it is here is not lost either.
    world.there(&[put(C, "three")]);
    world.expect_only_ever_here(&[A]);
    // Whatever another server had is not only here, nor is what came from there.
    world.turns();
    world.send();
    world.there(&[put(F, "seven")]);
    world.receive();
    world.turns();
    world.expect_only_ever_here(&[]);
    world.here(&[put(B, "eight"), put(F, "nine")]);
    world.expect_only_ever_here(&[B, F]);
}

/// Then it cannot be told of any, and nobody is held up for what they moved long ago.
#[test]
fn where_nothing_is_known_of_any_server_nothing_is_said_to_have_been_only_here() {
    let mut world = World::new("ever-unknown", &[put(A, "one")]);
    world.here(&[put(C, "three")]);
    world.expect_only_ever_here(&[C]);
    world.forgets();
    world.expect_only_ever_here(&[]);
}

/// Whoever was about to send it was cut off, and it is still nowhere else.
#[test]
fn what_was_to_be_sent_and_did_not_arrive_is_only_here() {
    let mut world = World::new("ever-sent", &[put(A, "one")]);
    world.here(&[put(C, "three")]);
    world.sending();
    world.expect_only_ever_here(&[C]);
}

/// A known limit. It was changed here and changed back, and nothing tells that from what
/// it was when another server had the same.
#[test]
fn what_was_put_back_here_to_what_it_was_before_is_not_said_to_be_only_here() {
    let mut world = World::new("ever-back", &[put(A, "one")]);
    world.turns();
    world.here(&[put(A, "two")]);
    world.send();
    world.here(&[put(A, "one")]);
    world.expect_only_ever_here(&[]);
}

// ── Who follows the account ──

/// The blocks of a repo that somebody who has another one lacks, after what is given here
/// as new since the revision of that.
fn lacking(world: &World, had: &BTreeSet<Cid>, since: Tid) -> Vec<Cid> {
    let new = new_since(&world.here, &world.who(), since);
    let new: BTreeSet<Cid> = read(&new).1.into_iter().map(|it| it.0).collect();
    let all = read(&whole(&world.here, &world.did)).1.into_iter();
    all.map(|(cid, _)| cid)
        .filter(|cid| !had.contains(cid) && !new.contains(cid))
        .collect()
}

fn blocks(store: &Store, did: &str) -> BTreeSet<Cid> {
    let blocks = read(&whole(store, did)).1.into_iter();
    blocks.map(|(cid, _)| cid).collect()
}

#[test]
fn whoever_follows_the_account_here_is_given_all_that_a_repo_that_was_taken_in_has() {
    let mut world = World::new("follows", &[put(A, "one"), put(B, "two"), put(D, "two")]);
    world.here(&[put(C, "three")]);
    world.send();
    let had = (blocks(&world.here, DID), world.who().rev);
    world.there(&[put(B, "three"), gone(D)]);
    world.there(&[put(E, "four"), put(A, "five")]);
    world.receive();
    assert_eq!(lacking(&world, &had.0, had.1), []);
}

/// Somebody who followed the account to the other server has the repo as it was there,
/// and asks by a revision of that. What was written there after it and is here from
/// before it is what they lack: one that was written at both, or one that was deleted
/// there and written again as it had been.
#[test]
fn whoever_followed_the_account_there_is_given_what_they_lack_here() {
    let mut world = World::new("followed", &[put(A, "one"), put(B, "two")]);
    world.there(&[gone(A)]);
    let had = (blocks(&world.there, DID), world.who_there().rev);
    world.there(&[put(A, "one")]);
    world.receive();
    assert!(had.1 < world.who().rev);
    assert_eq!(lacking(&world, &had.0, had.1), [], "since {}", had.1);
}

#[test]
fn whoever_followed_the_account_there_is_given_what_was_written_at_both() {
    let mut world = World::new("followed-both", &[put(A, "one")]);
    world.here(&[put(C, "three")]);
    world.there(&[put(B, "two")]);
    let had = (blocks(&world.there, DID), world.who_there().rev);
    world.there(&[put(C, "three")]);
    world.receive();
    assert!(had.1 < world.who().rev);
    assert_eq!(lacking(&world, &had.0, had.1), [], "since {}", had.1);
}

/// They are named where it cannot be told which of the two it was, and nowhere else.
#[test]
fn what_is_only_here_is_named_where_nothing_is_known() {
    let mut world = World::new("only-here", &[put(A, "one"), put(B, "two"), put(D, "two")]);
    world.here(&[put(C, "three")]);
    world.there(&[gone(A), put(E, "four")]);
    let every = [Says::NotAsked, Says::All, Says::Records, Says::Blocks];
    let only_here = |world: &World, says| -> Vec<String> {
        let mut found = world.found(says);
        found.retain(|_, how| *how == Differs::OnlyHere);
        found.into_keys().collect()
    };
    for says in every {
        assert!(only_here(&world, says).is_empty(), "{says:?}");
    }
    world.forgets();
    for says in every {
        // The one that was deleted there, and the one that was written here.
        assert_eq!(only_here(&world, says), [A, C], "{says:?}");
    }
    world.there(&[gone(B), gone(D), gone(E)]);
    for says in every {
        world.expect(says, &[]);
    }
}

/// What is taken in in the place of another repo is noted, for the server that it came
/// from. A repo that is taken in for an account that had none is not.
#[test]
fn a_store_that_never_moved_an_account_has_no_table_for_it() {
    let dir = TempDir::new("elsewhere-never");
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    store.create_account(DID, &signing(1), NOW).unwrap();
    writes(&store, DID, &[put(A, "one")], NOW + 1);
    let who = store.account(DID).unwrap().unwrap();
    let car = whole(&store, DID);
    let now = Stand {
        commit: who.commit,
        rev: who.rev,
    };
    let compare = |store: &Store| {
        let compared = store.compare_repo(&who, OURS, now, &mut &car[..], None);
        assert_eq!(compared.unwrap().records, 1);
        assert_eq!(store.elsewhere(&who, OURS).unwrap(), Elsewhere::default());
        assert!(!has_table(store));
    };
    compare(&store);
    let other = Repo::build("did:plc:ffffffffffffffffffffffff", 5, 1);
    let options = ImportOptions::default();
    store.import_repo(&mut &other.car()[..], &options).unwrap();
    assert!(!has_table(&store));
    drop(store);
    // As a command opens one, which has to be there.
    let mut store = Store::open_existing(&dir.file("a.db")).unwrap();
    compare(&store);
    assert!(scratch_files(store.path()).is_empty());
    store.deactivate(DID, NOW + 2).unwrap();
    store.replace_repo(&mut &car[..], &options).unwrap();
    assert!(has_table(&store));
}

// ── Preferences ──

fn preferences(json: &str) -> Vec<Value> {
    let Value::Array(list) = solarpds_drisl::from_json(json.as_bytes()).unwrap() else {
        panic!("{json}");
    };
    list
}

#[test]
fn preferences_that_say_the_same_have_one_digest_in_whatever_order() {
    let digest = |json: &str| preferences_digest(&preferences(json));
    let one = r#"{"$type":"app.bsky.actor.defs#adultContentPref","enabled":true}"#;
    // The order of the names in one says nothing either.
    let same = r#"{"enabled":true,"$type":"app.bsky.actor.defs#adultContentPref"}"#;
    let two = r#"{"$type":"app.bsky.actor.defs#mutedWordsPref","items":["a","b"]}"#;
    let other = r#"{"$type":"app.bsky.actor.defs#mutedWordsPref","items":["b","a"]}"#;
    let age = r#"{"$type":"app.bsky.actor.defs#declaredAgePref","isOverAge13":true}"#;
    let older = r#"{"$type":"app.bsky.actor.defs#declaredAgePref","isOverAge13":false}"#;
    let within =
        r#"{"$type":"app.test.pref","it":{"$type":"app.bsky.actor.defs#declaredAgePref"}}"#;

    let both = digest(&format!("[{one},{two}]")).unwrap();
    for list in [
        format!("[{two},{one}]"),
        format!("[{two},{same}]"),
        format!("[{age},{two},{one}]"),
        format!("[{two},{older},{one},{age}]"),
    ] {
        assert_eq!(digest(&list), Some(both), "{list}");
    }
    for list in [
        format!("[{one}]"),
        format!("[{two}]"),
        format!("[{one},{other}]"),
        format!("[{one},{two},{within}]"),
        format!("[[{one},{two}]]"),
    ] {
        assert!(digest(&list).is_some_and(|it| it != both), "{list}");
    }
    for list in [
        "[]".to_owned(),
        format!("[{age}]"),
        format!("[{age},{older}]"),
    ] {
        assert_eq!(digest(&list), None, "{list}");
    }
}

/// The preferences that are brought home with an account are what the server that it came
/// from has, whichever that was. Those that are set here are not, whether or not the
/// account is active by then.
#[test]
fn preferences_that_were_brought_are_known_until_both_have_the_same() {
    let dir = TempDir::new("elsewhere-given");
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    store.create_account(DID, &signing(1), NOW).unwrap();
    let who = store.account(DID).unwrap().unwrap();
    let car = whole(&store, DID);
    let encoded = |json: &str| {
        let list = preferences(json);
        let mut bytes = Vec::new();
        Value::Array(list.clone()).encode(&mut bytes);
        (bytes, preferences_digest(&list))
    };
    let sets = |store: &Store, json: &str| {
        let (bytes, digest) = encoded(json);
        store.set_preferences(&who, &bytes).unwrap();
        digest
    };
    let brings = |store: &Store, json: &str| {
        let (bytes, digest) = encoded(json);
        store.bring_preferences(&who, &bytes).unwrap();
        assert_eq!(store.preferences(&who).unwrap(), Some(bytes));
        digest
    };
    let known = |store: &Store| ["", OURS, REFERENCE].map(|it| store.elsewhere(&who, it).unwrap());
    let given = |given| Elsewhere {
        given,
        ..Elsewhere::default()
    };
    let one = r#"[{"$type":"app.test.pref","it":1}]"#;
    let two = r#"[{"$type":"app.test.pref","it":2}]"#;
    let age = r#"[{"$type":"app.bsky.actor.defs#declaredAgePref","isOverAge13":true}]"#;
    // Its owner set them.
    sets(&store, one);
    store.deactivate(DID, NOW + 1).unwrap();
    sets(&store, two);
    assert!(!has_table(&store));
    brings(&store, one);
    let last = brings(&store, two);
    assert!(last.is_some());
    assert_eq!(known(&store), [(); 3].map(|()| given(last)));
    sets(&store, one);
    assert_eq!(known(&store), [(); 3].map(|()| given(last)));
    // Whatever comes with them, and whatever the owner changes later.
    let options = ImportOptions::default();
    store.replace_repo(&mut &car[..], &options).unwrap();
    store.activate(DID, NOW + 2).unwrap();
    let first = sets(&store, one);
    store.forget_elsewhere(&who, OURS).unwrap();
    store.same_preferences_elsewhere(&who, "", first).unwrap();
    assert_eq!(known(&store).map(|it| it.given), [last; 3]);
    // One server has the same as is here, and then it is no news to any.
    store.same_preferences_elsewhere(&who, OURS, first).unwrap();
    assert_eq!(known(&store).map(|it| it.given), [None; 3]);
    assert_eq!(known(&store).map(|it| it.preferences), [None, first, None]);
    // Nothing that is kept by its owner is nothing.
    store.deactivate(DID, NOW + 3).unwrap();
    assert_eq!(brings(&store, two), last);
    assert_eq!(brings(&store, age), None);
    assert_eq!(known(&store).map(|it| it.given), [None; 3]);
}

// ── Histories ──

/// Few keys and fewer texts, so that the same comes up at several of them.
const RKEYS: [&str; 5] = ["a", "b", "c", "d", "self"];
const TEXTS: [&str; 3] = ["one", "two", "three"];

/// A record as it was written once: its text, and which of all writings that was. It
/// keeps that wherever it is taken.
type Written = (String, u64);

/// What a side has in truth.
type Side = BTreeMap<String, Written>;

/// Records by name and text, which is all that a mark tells of one.
type Names = BTreeSet<(String, String)>;

fn names(side: &Side) -> Names {
    let each = side.iter();
    each.map(|(path, (text, _))| (path.clone(), text.clone()))
        .collect()
}

/// Why it is not kept of a record that was at both that it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    /// It was sent there and arrived, and nobody was told.
    Sent,
    /// It was taken in here from there, and that was not noted.
    TakenIn,
    /// It was brought here from there, and that was cut off.
    CutOff,
    /// It is there again since that server was put back, or is not there for that.
    PutBack,
}

/// What is at one of the two others in truth, and what was.
#[derive(Default)]
struct Truth {
    has: Side,
    /// By name and text what it ever had, with the writing that this was at first.
    been: BTreeMap<(String, String), u64>,
    /// What somebody deleted there, and every writing that somebody changed or deleted
    /// there since both had the same at that path.
    gone: BTreeSet<String>,
    over: BTreeMap<u64, String>,
    /// What it had once and has not since it was put back.
    lost: BTreeSet<String>,
    /// What of `over` is not told again: it was told when all else was known, or it was gone
    /// here as well for that. It can be here again from the other server.
    told: BTreeSet<u64>,
    /// A copy of it, and what of the above there was then.
    copy: Option<Backup>,
    /// What is to be known here of it: what both had, and what was last sent.
    had: Names,
    sent: Names,
    /// Which writings were at both and are not in `had`.
    unkept: BTreeSet<(u64, Why)>,
    /// Whether something arrived there and nobody was told, and whether it was put back
    /// and where it stands since was never noted.
    has_arrived: bool,
    was_put_back: bool,
}

type Backup = (
    (PathBuf, Reference),
    Side,
    BTreeSet<String>,
    BTreeMap<u64, String>,
);

/// What whoever sends the repo to a server hears of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// That it arrived, and where it stands there.
    Told,
    /// That it arrived.
    Taken,
    /// Nothing, though it did.
    Untold,
    /// Nothing, and it did not.
    Lost,
}

/// What stands in the way of telling what was done at a server.
struct Doubts {
    /// It is not known where the repo stood there.
    is_new: bool,
    /// It stands no later than it did.
    is_back: bool,
    /// One that nobody knows the server of was taken in here, and is later than that.
    is_later: bool,
}

impl Truth {
    fn has_been(&mut self) {
        for (path, (text, writing)) in &self.has {
            let name = (path.clone(), text.clone());
            self.been.entry(name).or_insert(*writing);
        }
    }

    /// Notes of these that they were at both, and that this is not kept.
    fn not_kept(&mut self, side: &Side, why: Why) {
        for (path, (text, writing)) in side {
            if !self.had.contains(&(path.clone(), text.clone())) {
                self.unkept.insert((*writing, why));
            }
        }
    }

    /// Notes that this is kept of what it has.
    fn keeps(&mut self, had: Names) {
        for (path, (text, writing)) in &self.has {
            if had.contains(&(path.clone(), text.clone())) {
                self.unkept.retain(|(it, _)| it != writing);
                self.over.retain(|_, it| it != path);
            }
        }
        self.had = had;
    }

    /// Whether a record that is here and not there is to be named without a reason.
    /// `came` is whether it was in the repo that was last taken in.
    fn is_open(&self, name: &(String, String), came: bool, doubts: &Doubts) -> bool {
        let was_there = !doubts.is_back && self.had.contains(name);
        let may_have_come = doubts.is_later && came;
        if self.has.is_empty() {
            // What was sent there is taken not to have arrived.
            was_there || may_have_come
        } else {
            let may_have_been = self.sent.contains(name) || may_have_come;
            !was_there && (may_have_been || doubts.is_new || doubts.is_back)
        }
    }

    /// Whether it is known here that it has had this record, or may have.
    fn knows(&self, name: &(String, String)) -> bool {
        self.had.contains(name) || self.sent.contains(name)
    }

    fn has_marks(&self) -> bool {
        !self.had.is_empty() || !self.sent.is_empty()
    }

    fn is_unkept(&self, writing: u64, why: Why) -> bool {
        self.unkept.contains(&(writing, why))
    }
}

/// What was said that is not so, and what was not said, by kind: how often, and the
/// shortest history that shows it.
type Wrong = BTreeMap<&'static str, (u64, Vec<String>)>;

struct History {
    world: World,
    here: Side,
    /// Every writing that was ever here, and every one that was ever at another server.
    been: BTreeSet<u64>,
    abroad: BTreeSet<u64>,
    /// What was last taken in, and its commit, with its revision until it is known which
    /// server that came from.
    taken_in: Names,
    came: Option<(Cid, Option<Tid>)>,
    /// Which server that was in truth.
    came_from: usize,
    /// Of each of the two others, and whether it is asked as the reference. It is one or
    /// the other for the whole of a history: what is known of the one is not of the other.
    truths: [Truth; 2],
    is_reference: [bool; 2],
    writings: u64,
    rng: Rng,
    log: Vec<String>,
    /// What is not to be, and what is known to be and is only counted.
    wrong: Wrong,
    known: Wrong,
    /// How many comparisons there were, and what they named.
    named: BTreeMap<String, u64>,
}

impl History {
    /// Begins another one, with an account of its own in the same stores.
    fn begins(&mut self, seed: u64) {
        self.rng = Rng::new(seed);
        self.truths = Default::default();
        self.is_reference = [self.rng.chance(1, 2), self.rng.chance(1, 2)];
        (self.here, self.been, self.abroad) = Default::default();
        (self.taken_in, self.came) = Default::default();
        // The clocks are some way apart, and either can be the one ahead.
        const AHEAD: [u64; 5] = [0, 0, 2_500, 40_000, 90_000_000];
        self.world.ahead = (AHEAD[self.rng.index(5)], AHEAD[self.rng.index(5)]);
        self.log = vec![format!(
            "seed {seed}, clocks {:?}, as the reference {:?}",
            self.world.ahead, self.is_reference
        )];
        let digit = |at: u32| b"234567abcdefghijklmnopqrstuvwxyz"[(seed >> (at * 5)) as usize & 31];
        let name: String = (0..12).map(|at| char::from(digit(at))).collect();
        self.world.begins(&format!("did:plc:{name}222222222222"));
        let mut first = Texts::new();
        for _ in 0..self.rng.below(8) {
            first.insert(self.path(), self.text());
        }
        let first: Vec<Act> = first.into_iter().map(|(p, text)| (p, Some(text))).collect();
        self.acts(true, &first);
        self.goes(Sent::Told);
    }

    fn path(&mut self) -> String {
        let collection = COLLECTIONS[self.rng.index(COLLECTIONS.len())];
        format!("{collection}/{}", RKEYS[self.rng.index(RKEYS.len())])
    }

    fn text(&mut self) -> String {
        TEXTS[self.rng.index(TEXTS.len())].into()
    }

    fn asked(&self) -> (&'static str, Says) {
        if self.is_reference[self.world.at] {
            (REFERENCE, Says::Blocks)
        } else {
            (OURS, Says::Records)
        }
    }

    fn truth(&mut self) -> &mut Truth {
        &mut self.truths[self.world.at]
    }

    /// Notes what is here by now, and what is there.
    fn is_here(&mut self) {
        self.been.extend(self.here.values().map(|it| it.1));
        let there = &self.truths[self.world.at].has;
        self.abroad.extend(there.values().map(|it| it.1));
    }

    /// Makes one commit, here or there.
    fn acts(&mut self, here: bool, acts: &[Act]) {
        if acts.is_empty() {
            return;
        }
        let word = if here { "here" } else { "there" };
        self.log.push(format!("{word}: {acts:?}"));
        if here {
            self.world.here(acts);
        } else {
            self.world.there(acts);
        }
        let truth = &mut self.truths[self.world.at];
        let side = if here { &mut self.here } else { &mut truth.has };
        for (path, text) in acts {
            // To write what is there already is to do nothing.
            if side.get(path).map(|it| &it.0) == text.as_ref() {
                continue;
            }
            self.writings += 1;
            let before = match text {
                Some(text) => side.insert(path.clone(), (text.clone(), self.writings)),
                None => side.remove(path),
            };
            if !here {
                truth.lost.remove(path);
                truth.gone.remove(path);
                truth.over.extend(before.map(|it| (it.1, path.clone())));
                if text.is_none() {
                    truth.gone.insert(path.clone());
                }
            }
        }
        truth.has_been();
        self.is_here();
    }

    /// Goes on with the other server.
    fn turns(&mut self) {
        self.world.turns();
        self.log
            .push(format!("── with server {}", self.world.at + 1));
    }

    /// Writes something, here or there: a few records in one commit, or one that is
    /// deleted, moved or copied.
    fn writes(&mut self, here: bool) {
        let side = if here {
            self.here.clone()
        } else {
            self.truth().has.clone()
        };
        let one = (!side.is_empty()).then(|| {
            let at = self.rng.index(side.len());
            let (path, (text, _)) = side.iter().nth(at).unwrap();
            (path.clone(), text.clone())
        });
        let kind = self.rng.below(10);
        match (kind, one) {
            (4 | 5, Some((path, _))) => self.acts(here, &[gone(&path)]),
            (6..=8, Some((path, text))) => {
                let rkey = RKEYS[self.rng.index(RKEYS.len())];
                let to = format!("{}/{rkey}", split(&path).0);
                if to == path {
                    return;
                }
                let (made, gone) = (put(&to, &text), gone(&path));
                match self.rng.below(4) {
                    0 => self.acts(here, &[made]),
                    1 => self.acts(here, &[made, gone]),
                    2 => {
                        self.acts(here, &[made]);
                        self.acts(here, &[gone]);
                    }
                    _ => {
                        self.acts(here, &[gone]);
                        self.acts(here, &[made]);
                    }
                }
            }
            _ => {
                let mut acts: BTreeMap<String, Option<String>> = BTreeMap::new();
                for _ in 0..=self.rng.below(3) {
                    let (path, text) = (self.path(), self.text());
                    let is_gone = side.contains_key(&path) && self.rng.chance(1, 4);
                    acts.insert(path, (!is_gone).then_some(text));
                }
                let acts: Vec<Act> = acts.into_iter().collect();
                self.acts(here, &acts);
            }
        }
    }

    /// The repo goes there in the place of what is there.
    fn goes(&mut self, what: Sent) {
        self.log.push(
            match what {
                Sent::Told => "sent there",
                Sent::Taken => "sent there and taken, and not said where it stands",
                Sent::Untold => "sent there, and nobody is told that it arrived",
                Sent::Lost => "sent there, and it does not arrive",
            }
            .into(),
        );
        self.world.sending_to(self.asked().0);
        self.truth().sent = names(&self.here);
        if what == Sent::Lost {
            return;
        }
        self.world.arrives();
        let has = self.here.clone();
        let truth = self.truth();
        truth.not_kept(&has, Why::Sent);
        truth.has = has;
        truth.gone.clear();
        truth.over.clear();
        truth.lost.clear();
        truth.has_been();
        truth.has_arrived = true;
        self.is_here();
        let server = self.asked().0;
        if matches!(what, Sent::Told | Sent::Taken) {
            let (who, address) = (self.world.who(), self.world.address(server));
            self.world.here.arrived_elsewhere(&who, &address).unwrap();
            let truth = self.truth();
            truth.has_arrived = false;
            truth.keeps(names(&truth.has));
        }
        if what == Sent::Told {
            assert_eq!(self.stands(server), Since::Nothing);
        }
        self.world.activates_there();
    }

    /// The repo there comes here.
    fn comes(&mut self, is_told: bool) {
        let (from, _) = self.asked();
        let after = if is_told {
            ""
        } else {
            ", and that is not noted"
        };
        self.log.push(format!("taken in here{after}"));
        self.world.receives(from);
        let rev = match from {
            REFERENCE => self.world.reference.inner,
            _ => self.world.stand_there(from).rev,
        };
        self.came = Some((self.world.stand_there(from).commit, Some(rev)));
        self.came_from = self.world.at;
        self.here = self.truth().has.clone();
        self.is_here();
        self.taken_in = names(&self.here);
        let has = self.here.clone();
        let truth = self.truth();
        truth.not_kept(&has, Why::TakenIn);
        truth.told.extend(truth.over.keys());
        if is_told {
            assert_eq!(self.stands(from), Since::Nothing);
        }
        self.world.activates_here();
    }

    /// Looks as a move does before it sends anything: what is known is kept if there is
    /// nothing to say.
    fn looks(&mut self) {
        self.log.push("looked at".into());
        let (server, says) = self.asked();
        if self.stands(server) == Since::Nothing {
            return;
        }
        let compared = self.world.compare(says);
        if KINDS.map(|how| compared.count(how).unwrap()) == [0; 6] {
            settles(&compared, &mut self.truths[self.world.at], &self.here);
        }
    }

    /// Asks where it stands, which notes what it can, and checks that this is what
    /// [`History::compares`] took it for.
    fn stands(&mut self, server: &str) -> Since {
        let is_known = self.is_known(server);
        let there = self.world.known(server).there.map(|it| it.commit);
        let since = self.world.stands(server);
        assert_eq!(since == Since::Nothing, is_known, "{server}");
        if is_known {
            let now = self.world.stand_there(server).commit;
            if let Some((commit, rev)) = &mut self.came
                && *commit == now
            {
                *rev = None;
            }
            let is_as_it_was = there == Some(now);
            let truth = self.truth();
            truth.has_arrived = false;
            if !is_as_it_was {
                truth.was_put_back = false;
                truth.keeps(names(&truth.has));
                truth.sent.clear();
            }
        }
        since
    }

    /// What there is to doubt of what is known of the server that is dealt with.
    fn doubts(&self) -> Doubts {
        let server = self.asked().0;
        let (is_new, is_back) = self.world.unsure(server);
        let stood = self.world.known(server).there.map(|it| it.rev);
        let came = self.came.and_then(|(_, rev)| rev);
        Doubts {
            is_new,
            is_back,
            is_later: !is_new && !is_back && came > stood,
        }
    }

    /// Whether it stands at a commit that is known.
    fn is_known(&self, server: &str) -> bool {
        let (world, now) = (&self.world, self.world.stand_there(server).commit);
        let (known, who) = (world.known(server), world.who());
        let taken_in = world.here.elsewhere(&who, "").unwrap().sent;
        let there = known.there.map(|it| it.commit);
        [there, known.sent, taken_in, Some(who.commit)].contains(&Some(now))
    }

    /// Brings here what is there and not here, as the command does, and with `everything`
    /// also what may have been deleted here. Sometimes it is cut off, and sometimes what
    /// the owner is to decide is decided for what is there.
    fn brings(&mut self) {
        let (server, says) = self.asked();
        let everything = self.rng.chance(1, 3);
        let decides = self.rng.chance(1, 4);
        let mut left = if self.rng.chance(1, 4) {
            self.rng.below(4)
        } else {
            u64::MAX
        };
        self.log.push(format!(
            "brought here{}{}{}",
            if everything { ", all of it" } else { "" },
            if decides { ", and as it is there" } else { "" },
            if left == u64::MAX {
                ""
            } else {
                ", and cut off"
            }
        ));
        if self.stands(server) == Since::Nothing {
            return;
        }
        let now = self.world.tick().0;
        let compared = self.world.compare(says);
        let mut kinds = vec![Differs::New, Differs::Changed];
        if everything {
            kinds.push(Differs::Only);
        }
        if decides {
            kinds.extend([Differs::Both, Differs::Deleted]);
        }
        let truth = &mut self.truths[self.world.at];
        let mut brought = Side::new();
        for how in kinds {
            for one in compared.some(how, None, u32::MAX).unwrap() {
                if left == 0 {
                    // What was brought last is here, and not even that was noted.
                    break;
                }
                left -= 1;
                let path = format!("{}/{}", one.collection, one.rkey);
                let written = truth.has.get(&path).cloned();
                let text = written.as_ref().map(|it| it.0.clone());
                writes(
                    &self.world.here,
                    &self.world.did,
                    &[(path.clone(), text)],
                    now,
                );
                match written {
                    Some(written) => {
                        self.been.insert(written.1);
                        brought.insert(path.clone(), written.clone());
                        self.here.insert(path, written);
                    }
                    None => {
                        truth.told.extend(self.here.remove(&path).map(|it| it.1));
                    }
                }
                compared.brought(how, &one).unwrap();
            }
        }
        if left == 0 {
            truth.not_kept(&brought, Why::CutOff);
            return;
        }
        settles(&compared, truth, &self.here);
    }

    /// The other server is copied, or put back to the copy that there is.
    fn backs_up(&mut self) {
        let truth = &mut self.truths[self.world.at];
        let Some((stood, has, gone, over)) = truth.copy.take() else {
            let copy = self.world.copies();
            let (has, gone) = (truth.has.clone(), truth.gone.clone());
            truth.copy = Some((copy, has, gone, truth.over.clone()));
            self.log.push("a copy is made there".into());
            return;
        };
        self.log.push("put back to the copy there".into());
        self.world.puts_back(&stood);
        truth.was_put_back = true;
        let before = std::mem::replace(&mut truth.has, has);
        let has = names(&truth.has);
        for (path, (text, writing)) in &before {
            if !has.contains(&(path.clone(), text.clone())) {
                truth.unkept.insert((*writing, Why::PutBack));
            }
        }
        let before_that = std::mem::replace(&mut truth.gone, gone);
        let after = std::mem::replace(&mut truth.over, over);
        let deleted = after.keys().chain(truth.over.keys());
        truth.unkept.extend(deleted.map(|it| (*it, Why::PutBack)));
        for path in before.into_keys().chain(before_that) {
            if !truth.has.contains_key(&path) {
                truth.lost.insert(path);
            }
        }
        let mut again = truth.has.clone();
        again.retain(|_, (_, writing)| self.been.contains(writing));
        truth.not_kept(&again, Why::PutBack);
    }

    /// Checks that the two have what they ought to have by the writes that were made.
    fn ends(&self) {
        let short = |side: &Side| -> Texts {
            let each = side.iter();
            each.map(|(path, (text, _))| (path.clone(), text.clone()))
                .collect()
        };
        let (world, log) = (&self.world, self.log.join("\n  "));
        let here = texts(&whole(&world.here, &world.did));
        assert_eq!(here, short(&self.here), "here: {log}");
        let there = short(&self.truths[world.at].has);
        let ours = texts(&whole(&world.there, &world.did));
        assert_eq!(ours, there, "there: {log}");
        assert_eq!(texts(&world.reference.repo(None)), there, "{log}");
    }

    /// Asks as a move would, and checks what comes of it. Nothing is noted by that.
    fn compares(&mut self) {
        let (server, says) = self.asked();
        let mut all = Vec::new();
        if self.is_known(server) {
            *self.named.entry("nothing since".into()).or_default() += 1;
            let truth = &self.truths[self.world.at];
            for (path, (text, writing)) in &truth.has {
                let name = (path.clone(), text.clone());
                let is_known = truth.knows(&name) || self.taken_in.contains(&name);
                let is_here = self.here.get(path).is_some_and(|it| it.0 == *text);
                if !is_here && !is_known && !self.been.contains(writing) {
                    all.push((true, "nothing since, and it is not known", path.clone()));
                }
            }
        } else {
            *self.named.entry(format!("asked as {says:?}")).or_default() += 1;
            let found = self.world.found(says);
            for how in found.values() {
                *self.named.entry(format!("{how:?}")).or_default() += 1;
            }
            for (is_wrong, what, path) in self.faults(&found) {
                let how = found.get(&path);
                all.push((is_wrong, what, format!("{path} is said to be {how:?}")));
            }
        }
        // As a move does that is about to put what is there in the place of what is here.
        let named = self.world.only_ever_here(says);
        *self.named.entry("only ever here".into()).or_default() += named.len() as u64;
        for (is_wrong, what, path) in self.losses(&named) {
            all.push((is_wrong, what, format!("{path}, and named are {named:?}")));
        }
        for (is_wrong, what, words) in all {
            let to = if is_wrong {
                &mut self.wrong
            } else {
                &mut self.known
            };
            let (times, shortest) = to.entry(what).or_default();
            *times += 1;
            if shortest.is_empty() || self.log.len() + 1 < shortest.len() {
                *shortest = self.log.clone();
                shortest.push(words);
            }
        }
    }

    /// What is not as it is to be in what is said to have been only ever here: whatever
    /// was at no other server is to be named, unless nothing is kept of any.
    fn losses(&self, named: &BTreeSet<String>) -> Vec<(bool, &'static str, String)> {
        let mut losses = Vec::new();
        let there = &self.truths[self.world.at].has;
        for (path, (text, writing)) in &self.here {
            if there.get(path).is_some_and(|it| it.0 == *text) {
                continue;
            }
            let name = (path.clone(), text.clone());
            let any = |is: &dyn Fn(&Truth) -> bool| self.truths.iter().any(is);
            let is_unkept = |why| any(&|it| it.is_unkept(*writing, why));
            let what = match (named.contains(path), self.abroad.contains(writing)) {
                (true, false) | (false, true) => continue,
                (true, true) if is_unkept(Why::Sent) => {
                    (false, "only ever here, and was there: sent, untold")
                }
                (true, true) if is_unkept(Why::CutOff) => {
                    (false, "only ever here, and was there: brought, and cut off")
                }
                (true, true) if is_unkept(Why::PutBack) => {
                    (false, "only ever here, and was there: that was put back")
                }
                (true, true) if any(&|it| it.told.contains(writing)) => {
                    (false, "only ever here, and was there: deleted, and told")
                }
                (true, true) => (true, "only ever here, and was there"),
                (false, false) if any(&|it| it.been.contains_key(&name)) => {
                    (false, "lost: the same had been at another server before")
                }
                (false, false) if !any(&|it| it.has_marks()) && self.taken_in.is_empty() => {
                    (false, "lost: the others are only known to have had nothing")
                }
                (false, false) => (true, "lost, and it was never anywhere else"),
            };
            losses.push((what.0, what.1, path.clone()));
        }
        losses
    }

    /// What is not as it is to be in what was found, by its path. The first says whether it
    /// is a fault, or a limit that is known.
    fn faults(&self, found: &Found) -> Vec<(bool, &'static str, String)> {
        let truth = &self.truths[self.world.at];
        let doubts = self.doubts();
        // What was taken in is known of a server only if it can have come from there.
        let may_have_come = doubts.is_new || doubts.is_back || doubts.is_later;
        let is_another = self.came_from != self.world.at;
        let mut faults = Vec::new();
        let paths: BTreeSet<&String> = self.here.keys().chain(truth.has.keys()).collect();
        for path in paths {
            let how = found.get(path).copied();
            let name = |text: &String| (path.clone(), text.clone());
            let what = match (self.here.get(path), truth.has.get(path)) {
                (here, Some((text, writing))) if here.map(|it| &it.0) != Some(text) => {
                    let was_here = self.been.contains(writing);
                    let came = self.taken_in.contains(&name(text));
                    let is_known = truth.knows(&name(text)) || (may_have_come && came);
                    let is_unkept = |why| truth.is_unkept(*writing, why);
                    let is_sure = matches!(how, Some(Differs::New | Differs::Changed));
                    let was_there = here.is_none_or(|it| truth.had.contains(&name(&it.0)));
                    match how {
                        None if was_here && is_known => continue,
                        // The same name and the same text are the same record to whoever
                        // looks at marks.
                        None if is_known && truth.been[&name(text)] != *writing => (
                            false,
                            "passed over: written there again as it had been there",
                        ),
                        None if is_known => {
                            (false, "passed over: written there as it had been here")
                        }
                        None => (true, "a silent loss"),
                        Some(_) if is_known => (true, "it is named, and it is known"),
                        Some(Differs::Changed) if !was_there => (
                            true,
                            "said to be changed there only, and what is here never was",
                        ),
                        Some(_) if !was_here => continue,
                        // What is known of it no longer was let go of by another repo that
                        // was sent or taken in since.
                        Some(_) if is_unkept(Why::Sent) => match is_sure {
                            true => (false, "new, and was here: sent, untold, and sent again"),
                            false => (false, "asked: sent, untold, and sent again"),
                        },
                        Some(_) if is_unkept(Why::TakenIn) && is_another => match is_sure {
                            true => (false, "new, and was here: taken in, and another since"),
                            false => (false, "asked: taken in, and another since"),
                        },
                        Some(_) if is_unkept(Why::CutOff) => match is_sure {
                            true => (false, "new, and was here: brought, and cut off"),
                            false => (false, "asked: brought, and cut off"),
                        },
                        Some(_) if is_unkept(Why::PutBack) || truth.was_put_back => match is_sure {
                            true => (false, "new, and was here: that was put back"),
                            false => (false, "asked: it is there since that was put back"),
                        },
                        Some(_) => (true, "said to be written there, and it was here"),
                    }
                }
                (Some((text, writing)), None) => {
                    // As it is here, or after it had been changed there.
                    let is_gone = truth.gone.contains(path);
                    let was_deleted = is_gone && truth.over.contains_key(writing);
                    let came = self.taken_in.contains(&name(text));
                    let is_open = truth.is_open(&name(text), came, &doubts);
                    let is_unkept = |why| truth.is_unkept(*writing, why);
                    match how {
                        Some(Differs::OnlyHere) if is_open => continue,
                        Some(Differs::OnlyHere) => (true, "only here, and why is known"),
                        _ if is_open => (true, "only here, and that is not said"),
                        Some(_) if !truth.had.contains(&name(text)) => {
                            (true, "said to be deleted there, and it never was there")
                        }
                        Some(_) if doubts.is_back => {
                            (true, "said to be deleted by one that was put back")
                        }
                        Some(_) if is_gone => continue,
                        Some(_) if truth.lost.contains(path) => {
                            (false, "said to be deleted: lost when that was put back")
                        }
                        Some(_) if truth.has_arrived => (
                            false,
                            "said to be deleted: it went by what was sent, untold",
                        ),
                        Some(_) => (true, "said to be deleted there, and nobody did"),
                        None if !was_deleted => continue,
                        None if truth.told.contains(writing) => continue,
                        None if is_unkept(Why::TakenIn) && is_another => (
                            false,
                            "a deletion that is not told: taken in, and another since",
                        ),
                        None if is_unkept(Why::CutOff) => {
                            (false, "a deletion that is not told: brought, and cut off")
                        }
                        None if is_unkept(Why::PutBack) || truth.was_put_back => {
                            (false, "a deletion that is not told: that was put back")
                        }
                        // Or the account was only made there now.
                        None if doubts.is_new && truth.has.is_empty() => (
                            false,
                            "a deletion that is not told: nothing was known, or is left",
                        ),
                        // What was sent once and not told of is let go of by the next that is
                        // sent, and counts for nothing if there is nothing there.
                        None if is_unkept(Why::Sent) => (
                            false,
                            "a deletion that is not told: sent, untold, and sent again or all gone",
                        ),
                        None => (true, "a deletion that is not told"),
                    }
                }
                _ => continue,
            };
            faults.push((what.0, what.1, path.clone()));
        }
        faults
    }
}

/// Keeps what is known by now, and notes in the truth what that is to be.
fn settles(compared: &Compared<'_>, truth: &mut Truth, here: &Side) {
    let mut left = Found::new();
    for how in KINDS {
        for one in compared.some(how, None, u32::MAX).unwrap() {
            left.insert(format!("{}/{}", one.collection, one.rkey), how);
        }
    }
    compared.settle().unwrap();
    // Of what is only here nothing is left to tell once that was said.
    left.retain(|_, how| *how != Differs::OnlyHere);
    let mut had = truth.has.clone();
    had.retain(|path, _| !left.contains_key(path));
    let mut had = names(&had);
    // What is here and was there stays known to have been, whatever is there by now.
    for path in left.keys() {
        let name = here.get(path).map(|it| (path.clone(), it.0.clone()));
        had.extend(name.filter(|name| truth.had.contains(name)));
    }
    let over = truth.over.iter();
    let told = over.filter(|(_, path)| left.is_empty() || !here.contains_key(*path));
    truth.told.extend(told.map(|(writing, _)| *writing));
    if left.is_empty() {
        truth.was_put_back = false;
        truth.sent.clear();
        truth.has_arrived = false;
    }
    truth.keeps(had);
}

/// Whatever is done here and at two others, with repos that go and come, answers that are
/// lost and copies that are put back:
///
/// - What was written there and was never here is named. It is passed over only if it has
///   the name and the text of one that is known.
/// - What was here and was deleted or changed is not said to be new or changed there.
/// - Nothing is said to be deleted there that never was there, and what was deleted there
///   is named, for that or as only here.
/// - That nothing was written there since is only said if all that is there is known.
/// - What was written here and was at no other server is named before a repo from there
///   takes its place, unless nothing is known of any.
///
/// What is not so in a state that is a known limit is counted and shown, each by its own
/// state, and all else fails. The tests above have most of them, and say why.
#[test]
fn whatever_was_done_no_record_there_is_lost_in_silence() {
    let number = |name: &str, or: u64| std::env::var(name).map_or(or, |n| n.parse().unwrap());
    let (seeds, from, steps) = (number("SEEDS", 15), number("FROM", 0), number("STEPS", 20));
    let mut history = History {
        world: World::new("histories", &[]),
        here: Side::new(),
        been: BTreeSet::new(),
        abroad: BTreeSet::new(),
        taken_in: Names::new(),
        came: None,
        came_from: 0,
        truths: Default::default(),
        is_reference: [false; 2],
        writings: 0,
        rng: Rng::new(0),
        log: Vec::new(),
        wrong: Wrong::new(),
        known: Wrong::new(),
        named: BTreeMap::new(),
    };
    for seed in from..from + seeds {
        history.begins(seed);
        for _ in 0..steps {
            if history.rng.chance(1, 5) {
                history.turns();
            }
            match history.rng.below(28) {
                0..=7 => history.writes(false),
                8..=15 => history.writes(true),
                step @ 16..=20 => {
                    // A move looks first, unless it is told not to.
                    if history.rng.chance(1, 2) {
                        history.looks();
                    }
                    history.goes(match step {
                        20 => Sent::Lost,
                        18 | 19 => Sent::Untold,
                        17 => Sent::Taken,
                        _ => Sent::Told,
                    });
                }
                21 | 22 => history.comes(true),
                23 => history.comes(false),
                24 | 25 => history.brings(),
                26 => history.looks(),
                _ => history.backs_up(),
            }
            history.compares();
        }
        history.ends();
        history.turns();
        history.compares();
        history.ends();
    }
    eprintln!("{seeds} histories from {from} on: {:?}", history.named);
    let show = |all: &Wrong| {
        for (what, (times, shortest)) in all {
            eprintln!("{what}: {times} times, as in\n  {}", shortest.join("\n  "));
        }
    };
    show(&history.known);
    eprintln!("── and what is wrong:");
    show(&history.wrong);
    assert!(history.wrong.is_empty(), "what is wrong is said above");
}
