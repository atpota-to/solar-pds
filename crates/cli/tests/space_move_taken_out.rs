//! Who is on a space's list of writers once its keeper has moved, where somebody was
//! taken off it before that: by the real `move-in` and `move-out`, between this server
//! and one that says in its archive of a space who was taken out, as this one does.
//!
//! Whoever was taken out stays out until they write again, wherever the space goes and
//! wherever they live: here, at the other server, or at a third. And whoever has written
//! again, or has never been taken out, is on the list, also if they wrote while the space
//! was on its way. What another server says that is not one of these is in
//! `review34_word_out_again.rs` and `review34_keep_taken_out_there.rs`.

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
use review31_moving::{Scene, writer_at};
use serde_json::json;
use solarpds_space::Policy;
use solarpds_store::Store;
use solarpds_store::space::{Outcome, Owed, SpaceError};
use solarpds_syntax::{Did, Tid};
use std::path::{Path, PathBuf};

const META: &str = "com.atproto.space.exportSpaceMeta";
const MINUTE: u64 = 60 * 1_000_000;

/// Where somebody lives who writes in the space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lives {
    Here,
    There,
    Elsewhere,
}

const ANYWHERE: [Lives; 3] = [Lives::Here, Lives::There, Lives::Elsewhere];

/// The two servers and a third, with somebody who is taken out of a space that is kept
/// at one of the two, and somebody who is not.
struct Town {
    scene: Scene,
    /// The space.
    own: String,
    /// Who is taken out.
    rude: String,
    /// The store of the server that they live at.
    home: PathBuf,
    /// Those of all three.
    all: [PathBuf; 3],
}

impl Town {
    /// The keeper is `at` the one or the other server, and has made the space. Anybody
    /// may write in it, or nobody but who is on its list if that is `listed`.
    fn new(name: &str, at: Lives, lives: Lives, listed: bool) -> Town {
        let name = format!("out-{name}-{lives:?}-{listed}");
        let (scene, keeps) = match at {
            Lives::Here => (Scene::going(&name), "here.db"),
            _ => (Scene::coming(&name), "other.db"),
        };
        let third = Pds::start(&scene.dir, "third", &scene.directory);
        let (db, host) = match lives {
            Lives::Here => ("here.db", "here.test"),
            Lives::There => ("other.db", "other.test"),
            Lives::Elsewhere => ("third.db", "third.test"),
        };
        let rude = make_account(&scene.dir, db, "rude.test", host, &scene.directory);
        let own = scene.own();
        let store = Store::open_existing(&scene.dir.file(keeps)).unwrap();
        let who = store.account(&scene.did).unwrap().unwrap();
        let rule = json!({"$type": "com.atproto.memberspace.policy", "publicWrite": !listed});
        let rule = solarpds_drisl::from_json(rule.to_string().as_bytes()).unwrap();
        store
            .space_create(&who, space(&own), &Policy::read(&rule).unwrap(), now())
            .unwrap();
        if listed {
            enrol(&store, &own, &[&rude, &scene.stays]);
        }
        write(&store, &scene.did, &own, "mine", "welcome", &[]);
        Town {
            own,
            rude,
            home: scene.dir.file(db),
            all: [
                scene.dir.file("here.db"),
                scene.other.db.clone(),
                third.db.clone(),
            ],
            scene,
        }
    }

    fn there(&self) -> Store {
        self.scene.other.store()
    }

    /// The store of the server that the directory names for the keeper.
    fn host(&self) -> Store {
        if self.scene.directory.endpoint(&self.scene.did) == "https://here.test" {
            self.scene.here()
        } else {
            self.there()
        }
    }

    /// The one who is taken out writes, and gives where their repo is by then. Nobody is
    /// told of it yet.
    fn writes(&self, key: &str) -> Tid {
        writes(&self.home, &self.rude, &self.own, key)
    }

    /// Every server does what it owes, and the one that the keeper is at asks as it does
    /// when an account has become active there.
    fn settle(&self) {
        let stores = self
            .all
            .clone()
            .map(|db| Store::open_existing(&db).unwrap());
        let host = self.host();
        for _ in 0..3 {
            stores.iter().for_each(|at| tells(at, &host, None));
        }
        let mut asked = host.space_members_unheard(7, 64).unwrap();
        for listed in [true, false] {
            asked.extend(
                host.space_writers_elsewhere(listed, None, now(), 1000)
                    .unwrap(),
            );
        }
        for one in asked {
            let lives = |at: &&Store| active(at, &one.did) == Some(true);
            let Some(at) = stores.iter().find(lives) else {
                continue;
            };
            let who = at.account(&one.did).unwrap().unwrap();
            let head = at.space_head(&who, space(&one.space)).unwrap();
            let Some(head) = head.filter(|head| Some(head.rev) > one.repo_rev) else {
                continue;
            };
            let hosted = host.hosted_space(space(&one.space)).unwrap().unwrap();
            let who = Did::new(&one.did).unwrap();
            match host.space_wrote(&hosted, None, who, head.rev, &head.data, now()) {
                Ok(_) | Err(SpaceError::MayNotWrite) => {}
                Err(why) => panic!("{why}"),
            }
        }
        for at in &stores {
            assert_eq!(at.space_owed(10).unwrap(), []);
        }
    }

    /// The keeper takes them out where they are, or finds that they were not on the list.
    #[track_caller]
    fn takes_out(&self) {
        take_out(&self.host(), &self.own, &self.rude, now());
    }

    /// At which revision the one who is taken out is a writer where the keeper is.
    fn is_in(&self) -> Option<Tid> {
        writer_at(&self.host(), &self.own, &self.rude)
    }

    /// Moves the keeper here.
    fn moves_in(&self, more: &[&str]) -> String {
        let mut said = self.scene.run(self.scene.in_args(), more).done();
        self.settle();
        let more = [more, &["--token", "12345-ABCDE"]].concat();
        said += &self.scene.run(self.scene.in_args(), &more).done();
        self.settle();
        assert_eq!(active(&self.scene.here(), &self.scene.did), Some(true));
        said
    }

    /// Moves the keeper to the other server.
    fn moves_out(&self, more: &[&str]) -> String {
        let said = self.scene.leave(more).done();
        self.settle();
        assert_eq!(active(&self.there(), &self.scene.did), Some(true));
        said
    }
}

/// Somebody writes in a space, and gives where their repo is by then.
fn writes(home: &Path, who: &str, uri: &str, key: &str) -> Tid {
    let home = Store::open_existing(home).unwrap();
    write(&home, who, uri, key, "a word", &[]);
    let account = home.account(who).unwrap().unwrap();
    home.space_head(&account, space(uri)).unwrap().unwrap().rev
}

/// Takes somebody off a space's list of writers, by a clock that says that it is `at`.
#[track_caller]
fn take_out(store: &Store, uri: &str, who: &str, at: u64) {
    let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
    let step = store.space_writer_remove(&hosted, Did::new(who).unwrap(), at);
    assert!(step.unwrap().is_some(), "they were not on it");
}

/// One server does what it owes: it judges what is for itself, and brings the rest to
/// `host`, which takes it if the space's keeper is active there. Of all of them, or of
/// one alone.
fn tells(at: &Store, host: &Store, of: Option<&str>) {
    for owed in at.space_owed(1000).unwrap() {
        let (Owed::Judge {
            space: uri,
            did,
            rev,
            data,
            ..
        }
        | Owed::Repo {
            space: uri,
            did,
            rev,
            data,
            ..
        }) = &owed
        else {
            continue;
        };
        let to = match &owed {
            Owed::Judge { .. } => at,
            _ => host,
        };
        let keeper = space(uri).authority().as_str().to_owned();
        if of.is_some_and(|of| of != did) || active(to, &keeper) != Some(true) {
            continue;
        }
        let hosted = to.hosted_space(space(uri)).unwrap().unwrap();
        let who = Did::new(did).unwrap();
        let outcome = match to.space_wrote(&hosted, None, who, *rev, data, now()) {
            Err(SpaceError::MayNotWrite) => Outcome::Refused,
            taken => {
                taken.unwrap();
                Outcome::Told
            }
        };
        at.space_outcome(&owed, outcome, now()).unwrap();
    }
}

// ── They write again while the space is on its way ──

/// Somebody was taken out at the other server, and the keeper moves in here. Right after
/// that server has given its list for the last time they write again, and it takes that.
/// `says` is how it says who was taken out.
fn writes_on_the_way(lives: Lives, listed: bool, says: Says) {
    let town = Town::new(&format!("way-{says:?}"), Lives::There, lives, listed);
    town.scene.other.says(says);
    town.writes("one");
    town.settle();
    town.takes_out();
    town.scene.copy().done();
    town.settle();
    assert_eq!(town.is_in(), None);

    let (other, directory) = (town.scene.other.clone(), town.scene.directory.clone());
    let (did, home) = (town.scene.did.clone(), town.home.clone());
    let (rude, own) = (town.rude.clone(), town.own.clone());
    let wrote = std::sync::Arc::new(std::sync::Mutex::new(None));
    let at = wrote.clone();
    town.scene.other.twist(move |req| {
        // Not before the directory names the new server.
        if at.lock().unwrap().is_some() || req.nsid != META || directory.log(&did).len() < 2 {
            return None;
        }
        let answer = other.answer(req);
        let rev = writes(&home, &rude, &own, "two");
        let there = other.store();
        tells(&Store::open_existing(&home).unwrap(), &there, Some(&rude));
        // The keeper is active here by then, so nobody else is told of what is written here.
        let is_told = (lives != Lives::Here).then_some(rev);
        assert_eq!(writer_at(&there, &own, &rude), is_told, "at the old one");
        *at.lock().unwrap() = Some(rev);
        Some(answer)
    });
    town.scene.finish().done();
    let rev = *wrote.lock().unwrap();
    assert!(rev.is_some(), "they did not write meanwhile");
    town.settle();
    assert_eq!(active(&town.scene.here(), &town.scene.did), Some(true));
    assert_eq!(
        town.is_in(),
        rev,
        "{lives:?}, {says:?}: they were let in again at the old server, and nobody here hears of it"
    );
}

#[test]
fn who_lives_here_and_writes_again_while_the_space_is_on_its_way_is_on_the_list() {
    for says in [Says::InTheArchive, Says::ToFollowers, Says::Nowhere] {
        writes_on_the_way(Lives::Here, true, says);
        writes_on_the_way(Lives::Here, false, says);
    }
}

#[test]
fn who_lives_there_and_writes_again_while_the_space_is_on_its_way_is_on_the_list() {
    for says in [Says::Nowhere, Says::ToFollowers, Says::InTheArchive] {
        writes_on_the_way(Lives::There, true, says);
    }
}

#[test]
fn who_lives_elsewhere_and_writes_again_while_the_space_is_on_its_way_is_on_the_list() {
    for says in [Says::Nowhere, Says::ToFollowers, Says::InTheArchive] {
        writes_on_the_way(Lives::Elsewhere, true, says);
    }
}

// ── Out here, away and home again ──

/// Somebody is taken out here. The keeper goes to the other server and comes home. They
/// are out at both, and are let in by what they write next: at the other server if they
/// write `there`, and else at home.
fn away_and_home(lives: Lives, listed: bool, there: bool) {
    let town = Town::new(&format!("away-{there}"), Lives::Here, lives, listed);
    town.writes("one");
    town.settle();
    town.takes_out();
    town.moves_out(&[]);
    assert_eq!(town.is_in(), None, "{lives:?}: at the other server");
    let mut wrote = None;
    if there {
        wrote = Some(town.writes("two"));
        town.settle();
        assert_eq!(town.is_in(), wrote, "{lives:?}: at the other server");
    }
    town.moves_in(&[]);
    assert_eq!(town.is_in(), wrote, "{lives:?}: at home");
    let last = town.writes("three");
    town.settle();
    assert_eq!(town.is_in(), Some(last), "{lives:?}: at home, once more");
}

#[test]
fn who_was_taken_out_here_is_out_there_and_at_home_until_they_write_again() {
    for lives in ANYWHERE {
        away_and_home(lives, true, false);
        away_and_home(lives, false, false);
    }
}

#[test]
fn who_was_taken_out_here_and_let_in_again_there_is_in_at_home() {
    for lives in ANYWHERE {
        away_and_home(lives, true, true);
        away_and_home(lives, false, true);
    }
}

// ── Out twice ──

/// Somebody is taken out at the other server, writes again, and is taken out again:
/// there as well, or `here`, where the keeper has moved meanwhile. It is what they had
/// written by the second time that lets them in nowhere.
fn out_twice(lives: Lives, listed: bool, here: bool) {
    let town = Town::new(&format!("twice-{here}"), Lives::There, lives, listed);
    town.writes("one");
    town.settle();
    town.takes_out();
    if here {
        town.moves_in(&[]);
        assert_eq!(town.is_in(), None, "{lives:?}: here, after once");
    }
    let again = town.writes("two");
    town.settle();
    assert_eq!(town.is_in(), Some(again), "{lives:?}: again");
    town.takes_out();
    if !here {
        town.moves_in(&[]);
        assert_eq!(town.is_in(), None, "{lives:?}: here, after twice");
    }
    town.moves_out(&[]);
    assert_eq!(town.is_in(), None, "{lives:?}: there, after twice");
    town.moves_in(&[]);
    assert_eq!(town.is_in(), None, "{lives:?}: here, at the end");
    let last = town.writes("three");
    town.settle();
    assert_eq!(town.is_in(), Some(last), "{lives:?}: a third time");
}

#[test]
fn who_was_taken_out_twice_there_is_let_in_by_nothing_of_before() {
    for lives in ANYWHERE {
        out_twice(lives, true, false);
        out_twice(lives, false, false);
    }
}

#[test]
fn who_was_taken_out_there_and_then_here_is_let_in_by_nothing_of_before() {
    for lives in ANYWHERE {
        out_twice(lives, true, true);
        out_twice(lives, false, true);
    }
}

// ── The space is at both ──

/// The space has been at the other server, which has it still, with somebody on its list
/// who is taken out here afterwards. It stays here when the keeper goes there again, so
/// nobody tells that server of it. `docs/spaces.md` says of a space that stayed here
/// that whoever was taken off its list here is still off it when it comes home.
#[test]
fn who_was_taken_out_here_is_out_when_a_space_that_stayed_here_comes_home() {
    for lives in ANYWHERE {
        let town = Town::new("stayed", Lives::Here, lives, false);
        town.writes("one");
        town.settle();
        town.moves_out(&[]);
        town.moves_in(&[]);
        assert!(town.is_in().is_some());
        town.takes_out();
        town.moves_out(&["--leave-space", &town.own]);
        let said = town.moves_in(&[]);
        assert_eq!(
            town.is_in(),
            None,
            "{lives:?}: they have written nothing since they were taken out here:\n{said}"
        );
    }
}

/// The space is at both servers. Somebody is taken out at the other one, and the keeper
/// comes home without the space, where nobody hears of that. When they go back there with
/// what is here of it, that server still knows better.
#[test]
fn who_was_taken_out_there_is_out_there_when_an_older_list_comes() {
    for lives in ANYWHERE {
        let town = Town::new("older", Lives::Here, lives, false);
        town.writes("one");
        town.settle();
        town.moves_out(&[]);
        town.moves_in(&[]);
        assert!(town.is_in().is_some());
        let leave = ["--leave-space", &town.own];
        town.moves_out(&leave);
        assert!(town.is_in().is_some());
        town.takes_out();
        town.moves_in(&leave);
        let said = town.moves_out(&[]);
        assert_eq!(
            town.is_in(),
            None,
            "{lives:?}: they have written nothing since they were taken out there:\n{said}"
        );
    }
}

/// The space is at both, and somebody is taken out here. Then the keeper writes in it at
/// the other server and not here, so what that server has of it is the later of the two,
/// and `move-out` leaves it as it is there. That they were taken out here is not in it,
/// and is said.
#[test]
fn who_was_taken_out_here_is_named_when_what_is_there_stays() {
    for lives in ANYWHERE {
        let town = Town::new("theirs", Lives::Here, lives, false);
        town.writes("one");
        town.settle();
        town.moves_out(&[]);
        town.moves_in(&[]);
        town.takes_out();
        let leave = ["--leave-space", &town.own];
        town.moves_out(&leave);
        write(
            &town.there(),
            &town.scene.did,
            &town.own,
            "more",
            "news",
            &[],
        );
        town.settle();
        town.moves_in(&leave);
        assert_eq!(town.is_in(), None, "{lives:?}: here");
        let said = town.moves_out(&[]);
        let who = &town.rude;
        assert!(
            town.is_in().is_none()
                || said.contains(&format!(
                    "is to be taken off there as well then:\n  {who}\n"
                )),
            "{lives:?}: they have written nothing since they were taken out here:\n{said}"
        );
    }
}

// ── A copy that does not say when it was made ──

/// The account comes here by `move-in` without its spaces, and an app brings the space:
/// it fetches the archive at the other server, `meanwhile` happens, it gives it to this
/// one, and the move is finished.
fn brought_by_an_app(town: &Town, meanwhile: impl FnOnce()) {
    let scene = &town.scene;
    let without = ["--without-spaces"];
    scene.run(scene.in_args(), &without).done();
    let there = town.there();
    let hosted = there.hosted_space(space(&town.own)).unwrap().unwrap();
    let mut archive = Vec::new();
    there.space_meta_export(&hosted, &mut archive).unwrap();
    meanwhile();
    let here = scene.here();
    let who = here.account(&scene.did).unwrap().unwrap();
    here.space_meta_import(&who, space(&town.own), &mut &archive[..], now())
        .unwrap();
    let finish = [&without[..], &["--token", "12345-ABCDE"]].concat();
    scene.run(scene.in_args(), &finish).done();
    town.settle();
    assert_eq!(active(&here, &scene.did), Some(true));
}

/// Somebody here writes, and their server is slow to say so. Then somebody else is taken
/// out at the other server, and an app fetches the archive. Only after that the other
/// server hears of the first, and takes it. They were never taken out by anybody.
#[test]
fn whose_word_was_on_its_way_when_another_was_taken_out_is_on_the_list() {
    let town = Town::new("slow-word", Lives::There, Lives::There, false);
    town.writes("one");
    town.settle();
    let here = town.scene.dir.file("here.db");
    let rev = writes(&here, &town.scene.stays, &town.own, "hello");
    town.takes_out();
    brought_by_an_app(&town, || town.settle());
    let here = town.scene.here();
    assert_eq!(writer_at(&here, &town.own, &town.scene.stays), Some(rev));
    assert_eq!(town.is_in(), None);
}

/// The other server's clock is four minutes ahead when it takes somebody out. They write
/// again while an app has the archive, and are let in there.
#[test]
fn who_was_taken_out_by_a_clock_that_is_ahead_and_writes_again_is_on_the_list() {
    let town = Town::new("ahead", Lives::There, Lives::Here, false);
    town.writes("one");
    town.settle();
    take_out(&town.there(), &town.own, &town.rude, now() + 4 * MINUTE);
    let mut rev = None;
    brought_by_an_app(&town, || {
        rev = Some(town.writes("two"));
        town.settle();
        assert_eq!(town.is_in(), rev, "at the old server");
    });
    assert_eq!(town.is_in(), rev);
}

/// Somebody else here has written before them, of which the old server has not heard yet.
/// So all that was written here from then on is judged here.
fn something_is_owed(says: Says) {
    let town = Town::new(&format!("owed-{says:?}"), Lives::There, Lives::Here, false);
    town.scene.other.says(says);
    let here = town.scene.dir.file("here.db");
    let owed = writes(&here, &town.scene.stays, &town.own, "hello");
    let wrote = town.writes("one");
    tells(&town.scene.here(), &town.there(), Some(&town.rude));
    town.takes_out();
    // The server here is stopped for the whole of the move.
    town.scene.copy().done();
    town.scene.finish().done();
    town.settle();
    let here = town.scene.here();
    assert_eq!(writer_at(&here, &town.own, &town.scene.stays), Some(owed));
    let back = (says == Says::Nowhere).then_some(wrote);
    assert_eq!(town.is_in(), back, "{says:?}");
}

#[test]
fn who_was_taken_out_is_not_back_if_something_was_still_owed_to_the_old_server() {
    something_is_owed(Says::InTheArchive);
}

#[test]
fn who_was_taken_out_at_the_reference_is_not_back_if_something_was_still_owed_to_it() {
    something_is_owed(Says::ToFollowers);
}

#[test]
fn who_was_taken_out_is_back_if_something_was_owed_to_a_server_that_does_not_say_so() {
    something_is_owed(Says::Nowhere);
}

// ── What the old server says, and does not ──

/// The old server answers like this when it is asked for the list of those who write.
fn lists(town: &Town, how: impl Fn() -> Reply + Send + 'static) {
    town.scene
        .other
        .twist(move |req| (req.nsid == "com.atproto.space.listWriters").then(&how));
}

/// A list that does not come is no reason not to move, whatever the old server or
/// something before it says: it is asked a few times, and then that is said.
#[test]
fn a_list_that_never_comes_does_not_stop_the_move() {
    std::thread::scope(|scope| {
        // The last is a page with an answer that says that all is well.
        for status in [400, 403, 429, 500, 502, 200] {
            scope.spawn(move || {
                let name = format!("ever-{status}");
                let town = Town::new(&name, Lives::There, Lives::Here, false);
                town.scene.other.says(Says::ToFollowers);
                town.writes("one");
                town.settle();
                lists(&town, move || {
                    Reply::of(status, "text/html", b"<html>no</html>".to_vec())
                });
                let said = town.moves_in(&[]);
                let why = match status {
                    200 => "listWriters with JSON that could not be read".to_owned(),
                    _ => format!("listWriters: {status}"),
                };
                assert_eq!(said.matches(&why).count(), 2, "{said}");
            });
        }
    });
}

/// A server that is busy for a moment is asked again.
#[test]
fn a_server_that_is_busy_once_is_asked_again() {
    for method in ["listWriters", "authorizeSpaceSync"] {
        let town = Town::new(&format!("busy-{method}"), Lives::There, Lives::Here, false);
        town.scene.other.says(Says::ToFollowers);
        town.writes("one");
        town.settle();
        town.takes_out();
        let nsid = format!("com.atproto.space.{method}");
        let mut times = 0;
        town.scene.other.twist(move |req| {
            times += u32::from(req.nsid == nsid);
            (req.nsid == nsid && times == 1)
                .then(|| Reply::error(429, "RateLimitExceeded", "Rate Limit Exceeded"))
        });
        let said = town.moves_in(&[]);
        assert!(!said.contains("did not say whether"), "{said}");
        assert_eq!(town.is_in(), None);
    }
}

/// So is one that is busy when it is asked for the token that the list needs in a space
/// for members, which it refuses without one as if there were no such space. If it stays
/// so, that is why, and not the refusal.
#[test]
fn a_server_that_is_busy_once_is_asked_again_for_the_token_too() {
    std::thread::scope(|scope| {
        for how_often in [1, 9] {
            scope.spawn(move || {
                let name = format!("token-{how_often}");
                let town = Town::new(&name, Lives::There, Lives::Here, true);
                town.scene.other.says(Says::ToFollowers);
                // Something is owed to it from before, so all from then on is judged here.
                let here = town.scene.dir.file("here.db");
                writes(&here, &town.scene.stays, &town.own, "hello");
                town.writes("one");
                tells(&town.scene.here(), &town.there(), Some(&town.rude));
                town.takes_out();
                let mut said = String::new();
                for run in ["the copy", "the end"] {
                    let mut left = how_often;
                    town.scene.other.twist(move |req| {
                        let busy = req.nsid == "com.atproto.space.getDelegationToken" && left > 0;
                        busy.then(|| {
                            left -= 1;
                            Reply::error(429, "RateLimitExceeded", "Rate Limit Exceeded")
                        })
                    });
                    said += &match run {
                        "the copy" => town.scene.copy().done(),
                        _ => town.scene.finish().done(),
                    };
                }
                town.settle();
                let why = "getDelegationToken: 429 RateLimitExceeded";
                let times = if how_often == 1 { 0 } else { 2 };
                assert_eq!(said.matches(why).count(), times, "{said}");
                assert_eq!(said.matches("did not say whether").count(), times, "{said}");
                assert_eq!(town.is_in().is_some(), how_often != 1, "{said}");
            });
        }
    });
}

/// An archive that names nobody says that nobody was taken out, and then nothing is said
/// of a list that does not come.
#[test]
fn an_archive_that_names_nobody_says_so() {
    let town = Town::new("nobody", Lives::There, Lives::Here, false);
    town.writes("one");
    town.settle();
    lists(&town, || Reply::error(403, "AppNotAllowed", "Not this app"));
    let said = town.moves_in(&[]);
    assert!(!said.contains("did not say whether"), "{said}");
}

/// That somebody is known to be out is not that the old server said who is.
#[test]
fn it_is_said_that_no_list_came_though_somebody_is_known_to_be_out() {
    let town = Town::new("hush", Lives::There, Lives::Here, false);
    town.scene.other.says(Says::ToFollowers);
    town.writes("one");
    town.settle();
    town.takes_out();
    town.scene.copy().done();
    lists(&town, || Reply::error(403, "AppNotAllowed", "Not this app"));
    let said = town.scene.finish().done();
    assert!(said.contains("did not say whether"), "{said}");
    town.settle();
    assert_eq!(town.is_in(), None);
}

/// With `--leave-space` as well whoever was taken out here is named.
#[test]
fn who_was_taken_out_here_is_named_when_the_space_is_left() {
    let town = Town::new("left", Lives::Here, Lives::There, false);
    town.writes("one");
    town.settle();
    town.moves_out(&[]);
    town.moves_in(&[]);
    town.takes_out();
    let said = town.moves_out(&["--leave-space", &town.own]);
    assert!(said.contains(&town.rude), "{said}");
}

/// All of them are: they are to be taken off there, and nothing else says who they are.
#[test]
fn all_who_were_taken_out_here_are_named_when_the_space_is_left() {
    let town = Town::new("left-all", Lives::Here, Lives::Here, false);
    town.moves_out(&[]);
    town.moves_in(&[]);
    let here = town.scene.here();
    let hosted = here.hosted_space(space(&town.own)).unwrap().unwrap();
    let mut all = Vec::new();
    for letter in b'a'..b'g' {
        let who = format!("did:plc:{}", String::from_utf8(vec![letter; 24]).unwrap());
        let rev = Tid::from_parts(now(), 0).unwrap();
        let step = here.space_wrote(&hosted, None, Did::new(&who).unwrap(), rev, &[1; 32], now());
        step.unwrap().unwrap();
        take_out(&here, &town.own, &who, now());
        all.push(who);
    }
    let said = town.moves_out(&["--leave-space", &town.own]);
    for who in all {
        assert!(said.contains(&format!("\n  {who}\n")), "{who}: {said}");
    }
}

/// Of a list at a server that has no such space nothing is said.
#[test]
fn nobody_is_to_be_taken_off_a_list_that_there_is_not() {
    let town = Town::new("left-none", Lives::Here, Lives::Here, false);
    // It knows the account from before, and not the space.
    town.moves_out(&["--without-spaces"]);
    town.moves_in(&["--without-spaces"]);
    town.writes("one");
    town.settle();
    town.takes_out();
    assert!(
        town.there()
            .hosted_space(space(&town.own))
            .unwrap()
            .is_none()
    );
    let said = town.moves_out(&["--leave-space", &town.own]);
    assert!(!said.contains("taken off"), "{said}");
}

// ── Who was refused here, and not taken out ──

/// What is here of the space is left, and the other server has it by a rule of its own.
/// Somebody whom the rule here did not let write is told of there all the same.
#[test]
fn who_was_refused_here_is_told_of_where_the_rule_is_another() {
    for without in [false, true] {
        let town = Town::new(&format!("rule-{without}"), Lives::There, Lives::Here, false);
        town.moves_in(&[]);
        let here = town.scene.here();
        let hosted = here.hosted_space(space(&town.own)).unwrap().unwrap();
        let rule = json!({"$type": "com.atproto.memberspace.policy"});
        let rule = solarpds_drisl::from_json(rule.to_string().as_bytes()).unwrap();
        let rule = Policy::read(&rule).unwrap();
        here.space_update(&hosted, &rule, now()).unwrap();
        let home = town.scene.dir.file("here.db");
        let rev = writes(&home, &town.scene.stays, &town.own, "hello");
        town.settle();
        assert_eq!(writer_at(&here, &town.own, &town.scene.stays), None);
        let said = match without {
            true => town.moves_out(&["--without-spaces"]),
            false => town.moves_out(&["--leave-space", &town.own]),
        };
        let there = writer_at(&town.there(), &town.own, &town.scene.stays);
        assert_eq!(there, Some(rev), "{said}");
    }
}
