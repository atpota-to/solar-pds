//! Fourth review, of the mend b656334: a command that is run as root on the store
//! of a server which runs as somebody else puts no picture through a link into a
//! folder that is not the server's.
//!
//! Asked here is where such a command puts a file for every way the folders
//! beside a store can be laid out, with links at each level, and by what was made
//! and not by what the program says. Nothing is to be made in a folder of
//! root's. And whoever may put pictures somewhere is to go on being let.
//!
//! Two are refused who mean no harm: an admin who made the link, to a folder of
//! root's that the server's group may write in; and the server itself where it
//! runs as root on a store that is somebody else's, as in a container that a store
//! was carried into. Whose the link is says too little to let them pass, since one
//! of root's can lead by way of a folder of the server's. They are told what to do,
//! and it helps.
//!
//! All of it needs root. Without it nothing is tried, and that is said.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{TempDir, key};
use solarpds_drisl::Cid;
use solarpds_store::Store;
use solarpds_testkit::run;
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, lchown, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
/// Far enough ahead that opening the store clears nothing.
const START: u64 = 4_000_000_000_000_000;
const PICTURE: &[u8] = b"\x89PNG for the few";
/// Whom the server runs as.
const SERVER: u32 = 12_345;
/// Somebody else.
const OTHER: u32 = 23_456;
/// Says where the store is to the test that stands in for a command.
const AT: &str = "SOLARPDS_REVIEW34_STORE";

/// Stands in for whoever takes in a picture: a command, or the server. It does
/// nothing unless another test here runs it.
#[test]
fn a_command() {
    let Some(at) = std::env::var_os(AT) else {
        return;
    };
    let store = Store::open_existing(Path::new(&at)).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .upload_blob(&account, &mut &PICTURE[..], "image/png", START)
        .unwrap();
}

/// Runs that as `who` in the folder `from`, on the store that is `at` as seen
/// from there. Whether it came to its end, and what it said.
fn takes_in(dir: &TempDir, who: u32, from: &Path, at: &Path) -> (bool, String) {
    // Where the tests are built may be closed to everybody else.
    let this = dir.file("program");
    if !this.exists() {
        // By another program: a file that is open here to be written cannot be
        // run, and a test beside this one may start a program meanwhile, which
        // has it open too until it runs.
        let from = std::env::current_exe().unwrap();
        let copied = Command::new("cp").arg(from).arg(&this).status().unwrap();
        assert!(copied.success());
        fs::set_permissions(&this, Permissions::from_mode(0o755)).unwrap();
    }
    let ran = run::command(&this)
        .args(["--exact", "a_command", "--test-threads=1"])
        .env(AT, at)
        .current_dir(from)
        .uid(who)
        .gid(who)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout).into_owned();
    (ran.status.success(), said)
}

/// A folder of somebody's with this mode.
fn folder(at: &Path, whose: u32, mode: u32) {
    fs::create_dir(at).unwrap();
    chown(at, Some(whose), Some(whose)).unwrap();
    fs::set_permissions(at, Permissions::from_mode(mode)).unwrap();
}

/// A link of the server's.
fn link(to: impl AsRef<Path>, at: &Path) {
    symlink(to, at).unwrap();
    lchown(at, Some(SERVER), Some(SERVER)).unwrap();
}

/// A store that belongs to `whose`, in a folder of theirs, with a folder of
/// root's, one of theirs and one of somebody else's on the way elsewhere. `None`
/// if this is not run as root.
fn laid_out(name: &str, whose: u32) -> Option<(TempDir, PathBuf)> {
    let dir = TempDir::new(name);
    let home = dir.file("home");
    if chown(&dir.0, Some(0), Some(0)).is_err() {
        eprintln!("nothing was tried: only root can give a file to somebody else");
        return None;
    }
    fs::set_permissions(&dir.0, Permissions::from_mode(0o755)).unwrap();
    folder(&home, whose, 0o755);
    folder(&dir.file("roots"), 0, 0o755);
    folder(&dir.file("servers"), SERVER, 0o755);
    folder(&dir.file("others"), OTHER, 0o755);
    let at = home.join("s.db");
    let store = Store::open(&at).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    drop(store);
    chown(&at, Some(whose), Some(whose)).unwrap();
    Some((dir, at))
}

/// Everything there is in a folder and below, with whose it is; no link is
/// followed.
fn all_in(at: &Path) -> Vec<(PathBuf, u32)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(at).unwrap() {
        let path = entry.unwrap().path();
        let meta = fs::symlink_metadata(&path).unwrap();
        found.push((path.clone(), meta.uid()));
        if meta.is_dir() {
            found.extend(all_in(&path));
        }
    }
    found
}

/// Where the picture is, if whoever the server runs as can read it there.
fn read_by_the_server(folder: &Path) -> bool {
    let read = Command::new("cat")
        .arg(folder.join(Cid::of_raw(PICTURE).to_string()))
        .uid(SERVER)
        .gid(SERVER)
        .output()
        .unwrap();
    read.status.success() && read.stdout == PICTURE
}

/// What stands beside the store, as whoever has it can lay it out.
type Layout = fn(&TempDir, &Path);

/// The name of the folder of blobs, of the store at `at`.
fn blobs(at: &Path) -> PathBuf {
    let mut name = at.as_os_str().to_owned();
    name.push(".blobs");
    PathBuf::from(name)
}

/// Ways to lay it out so that the picture has a place that is the server's.
const WELL: [(&str, Layout); 6] = [
    ("nothing is there", |_, _| {}),
    ("the account's folder is a link", |dir, at| {
        folder(&blobs(at), SERVER, 0o755);
        link(dir.file("servers"), &blobs(at).join(DID));
    }),
    (
        "it is a link to a link, and goes by where it is",
        |dir, at| {
            folder(&blobs(at), SERVER, 0o755);
            link("../../way", &blobs(at).join(DID));
            // This one is root's.
            symlink("servers", dir.file("way")).unwrap();
        },
    ),
    (
        "the folder of blobs is a link to one of the server's",
        |dir, at| {
            link(dir.file("servers"), &blobs(at));
        },
    ),
    ("it is a link to a disk that is root's", |dir, at| {
        link(dir.file("roots"), &blobs(at));
    }),
    ("both are links", |dir, at| {
        folder(&dir.file("disk"), SERVER, 0o755);
        link(dir.file("disk"), &blobs(at));
        link("../servers", &dir.file("disk").join(DID));
    }),
];

/// Ways by which root would be led away.
const LED_AWAY: [(&str, Layout); 6] = [
    ("the account's folder is a link", |dir, at| {
        folder(&blobs(at), SERVER, 0o755);
        link(dir.file("roots"), &blobs(at).join(DID));
    }),
    (
        "it is a link to a link, and goes by where it is",
        |dir, at| {
            folder(&blobs(at), SERVER, 0o755);
            link("../way", &blobs(at).join(DID));
            link("../roots/", &dir.file("home/way"));
        },
    ),
    ("the folder of blobs is a link as well", |dir, at| {
        link(dir.file("servers"), &blobs(at));
        link(dir.file("roots"), &dir.file("servers").join(DID));
    }),
    ("it goes round by a folder of the server's", |_, at| {
        folder(&blobs(at), SERVER, 0o755);
        link("../../servers/../roots", &blobs(at).join(DID));
    }),
    ("it leads to somebody else's", |dir, at| {
        folder(&blobs(at), SERVER, 0o755);
        link(dir.file("others"), &blobs(at).join(DID));
    }),
    (
        "root made it, and it leads by way of a folder of the server's",
        |dir, at| {
            folder(&blobs(at), SERVER, 0o755);
            symlink(dir.file("servers/pictures"), blobs(at).join(DID)).unwrap();
            link("../roots", &dir.file("servers/pictures"));
        },
    ),
];

/// The same store by the names it can be given: where from, and how.
fn names(dir: &TempDir, at: &Path) -> Vec<(PathBuf, PathBuf)> {
    vec![
        (PathBuf::from("/"), at.to_owned()),
        (at.parent().unwrap().to_owned(), "s.db".into()),
        (dir.file("servers"), "../home/./s.db".into()),
    ]
}

#[test]
fn whatever_root_brings_can_be_read_where_a_link_leads_to_a_folder_of_the_servers() {
    for (n, (what, lays_out)) in WELL.into_iter().enumerate() {
        for way in 0..3 {
            let name = format!("review34-doors-well-{n}-{way}");
            let Some((dir, at)) = laid_out(&name, SERVER) else {
                return;
            };
            lays_out(&dir, &at);
            let (from, by) = names(&dir, &at).swap_remove(way);
            let (went, said) = takes_in(&dir, 0, &from, &by);
            assert!(went, "{what}, {way}: {said}");
            assert!(read_by_the_server(&blobs(&at).join(DID)), "{what}, {way}");
        }
    }
}

#[test]
fn root_makes_nothing_in_a_folder_that_is_not_the_servers_however_it_is_led_there() {
    for (n, (what, lays_out)) in LED_AWAY.into_iter().enumerate() {
        for way in 0..3 {
            let name = format!("review34-doors-led-{n}-{way}");
            let Some((dir, at)) = laid_out(&name, SERVER) else {
                return;
            };
            lays_out(&dir, &at);
            let (from, by) = names(&dir, &at).swap_remove(way);
            let (went, said) = takes_in(&dir, 0, &from, &by);
            assert!(!went, "{what}, {way}");
            assert!(said.contains("is a link to a folder"), "{what}: {said}");
            assert_eq!(all_in(&dir.file("roots")), [], "{what}, {way}");
            assert_eq!(all_in(&dir.file("others")), [], "{what}, {way}");
        }
    }
}

/// The store itself is given by a link, as `/srv/s.db` to a larger disk. The
/// pictures are beside that name, and the owner is the store's and not the
/// link's.
#[test]
fn a_store_that_is_given_by_a_link_is_whose_the_store_is() {
    for led_away in [false, true] {
        let name = format!("review34-doors-store-link-{led_away}");
        let Some((dir, at)) = laid_out(&name, SERVER) else {
            return;
        };
        let given = dir.file("given.db");
        symlink(&at, &given).unwrap();
        folder(&blobs(&given), SERVER, 0o755);
        let to = if led_away { "roots" } else { "servers" };
        link(dir.file(to), &blobs(&given).join(DID));
        let (went, said) = takes_in(&dir, 0, Path::new("/"), &given);
        assert_eq!(went, !led_away, "{said}");
        assert_eq!(all_in(&dir.file("roots")), []);
        assert_eq!(read_by_the_server(&dir.file("servers")), !led_away);
    }
}

/// What is said to whoever is refused, for them to go on with. That it helps as
/// well to give the folder away is only in `docs/store.md`: where the server's
/// user chose the folder, that is what they are after.
const WAY_ON: &str = "run this as whoever has the store";

/// An admin has put one account's pictures on another disk: the folder there is
/// root's, and those of the server's group may write in it, so the server keeps
/// its pictures there. The link is root's own, and no doing of the server's. A
/// command that is run as root is refused all the same. It comes to its end if it
/// is run as it is told to be, or if the server's user is given the folder.
#[test]
fn root_is_told_what_to_do_where_a_link_of_its_own_leads_to_a_folder_of_its_own() {
    for given in [false, true] {
        let Some((dir, at)) = laid_out(&format!("review34-doors-admins-{given}"), SERVER) else {
            return;
        };
        let disk = dir.file("disk");
        folder(&disk, 0, 0o770);
        chown(&disk, Some(0), Some(SERVER)).unwrap();
        folder(&blobs(&at), 0, 0o755);
        symlink(&disk, blobs(&at).join(DID)).unwrap();
        let (went, said) = takes_in(&dir, 0, Path::new("/"), &at);
        assert!(!went && said.contains(WAY_ON), "{said}");
        assert_eq!(all_in(&disk), []);
        let who = if given {
            chown(&disk, Some(SERVER), Some(SERVER)).unwrap();
            0
        } else {
            SERVER
        };
        let (went, said) = takes_in(&dir, who, Path::new("/"), &at);
        assert!(went, "{given}: {said}");
        assert!(read_by_the_server(&disk), "{given}");
    }
}

/// In a container the server may run as root, on a store that was carried there
/// and is still whose it was. It goes through a link to a folder of theirs, and to
/// any other once it runs as them or the folder is theirs.
#[test]
fn a_server_that_runs_as_root_on_a_store_of_somebody_elses_is_told_what_to_do_about_a_link() {
    let Some((dir, at)) = laid_out("review34-doors-container", OTHER) else {
        return;
    };
    let disk = dir.file("roots");
    folder(&blobs(&at), OTHER, 0o755);
    symlink(&disk, blobs(&at).join(DID)).unwrap();
    let (went, said) = takes_in(&dir, 0, Path::new("/"), &at);
    assert!(!went && said.contains(WAY_ON), "{said}");
    assert_eq!(all_in(&disk), []);
    chown(&disk, Some(OTHER), Some(OTHER)).unwrap();
    let (went, said) = takes_in(&dir, 0, Path::new("/"), &at);
    assert!(went, "{said}");
    let whose: Vec<u32> = all_in(&disk).into_iter().map(|(_, whose)| whose).collect();
    assert_eq!(whose, [OTHER]);
}
