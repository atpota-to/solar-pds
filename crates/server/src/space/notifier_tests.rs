//! The life of the thread that tells other servers: that it is there when
//! there is something to tell and not when there is nothing, whatever
//! happens as it comes and goes. What it tells is made up here.

use super::*;
use crate::oauth_support::TempDir;
use crate::respond::Config;
use solarpds_store::Store;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// A server with an empty store, in a folder that goes when the test ends.
struct Here {
    /// The folder.
    _dir: TempDir,
    /// The server.
    app: Arc<Mutex<App>>,
}

impl Here {
    /// One for the test of this name.
    fn new(name: &str) -> Here {
        let dir = TempDir::new(&format!("notifier-{name}"));
        let store = Store::open(&dir.file("s.db")).unwrap();
        let hostname = "pds.test".into();
        let app = App::new(store, Config { hostname }).unwrap();
        let app = Arc::new(Mutex::new(app));
        Here { _dir: dir, app }
    }

    /// Its notifier, which does this each time round.
    fn notifier(
        &self,
        round: impl Fn(Office<'_>) -> Option<Instant> + Send + Sync + 'static,
    ) -> Notifier {
        let memory = hold(&self.app).oauth().clone();
        Notifier::with(self.app.clone(), memory, Box::new(round))
    }
}

/// How long anything here is waited for before it counts as never coming.
const LONG: Duration = Duration::from_secs(20);

/// Waits until something is so.
fn until(what: &str, so: impl Fn() -> bool) {
    let began = Instant::now();
    while !so() {
        assert!(began.elapsed() < LONG, "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Whether the thread is there.
fn running(notifier: &Notifier) -> bool {
    notifier.state().running
}

/// Waits until the thread has gone.
fn gone(notifier: &Notifier) {
    until("the thread does not end", || !running(notifier));
}

/// A count of its own for a round to keep.
fn count() -> (Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    (count.clone(), count)
}

#[test]
fn there_is_no_thread_while_there_is_nothing_to_tell() {
    let here = Here::new("nothing");
    let (rounds, own) = count();
    let notifier = here.notifier(move |_| {
        own.fetch_add(1, Ordering::SeqCst);
        None
    });
    assert!(!running(&notifier));
    for n in 1..=3 {
        notifier.poke();
        gone(&notifier);
        // One look at the store for each, and it does not come back by
        // itself.
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(rounds.load(Ordering::SeqCst), n);
        assert!(!running(&notifier));
    }
    // The one a server is given does the same over a store that has nothing.
    let memory = hold(&here.app).oauth().clone();
    let notifier = Notifier::new(here.app.clone(), memory);
    notifier.poke();
    gone(&notifier);
}

#[test]
fn of_a_thousand_pokes_from_eight_threads_none_is_lost() {
    let here = Here::new("thousand");
    // What there is to tell, and whether anyone is telling it.
    let owed = Arc::new(AtomicUsize::new(0));
    let telling = Arc::new(AtomicBool::new(false));
    let (rounds, own) = count();
    let notifier = here.notifier({
        let owed = owed.clone();
        move |office| {
            assert!(!telling.swap(true, Ordering::SeqCst), "there are two");
            // It takes the store, and tells whatever there is. Then there is
            // nothing left, and it is about to end each time.
            drop(office.app());
            owed.store(0, Ordering::SeqCst);
            own.fetch_add(1, Ordering::SeqCst);
            telling.store(false, Ordering::SeqCst);
            None
        }
    });
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let (notifier, owed) = (&notifier, &owed);
            scope.spawn(move || {
                for n in 0..125 {
                    owed.fetch_add(1, Ordering::SeqCst);
                    notifier.poke();
                    // Now and then it is let go to its end, so that pokes
                    // come at every moment of its coming and going.
                    if n % 5 == thread % 5 {
                        std::thread::sleep(Duration::from_micros(150));
                    }
                }
            });
        }
    });
    gone(&notifier);
    assert_eq!(owed.load(Ordering::SeqCst), 0);
    let state = notifier.state();
    assert_eq!((state.pokes, state.seen), (1000, 1000));
    assert!(rounds.load(Ordering::SeqCst) > 1);
}

#[test]
fn a_handler_pokes_with_the_store_in_hand_and_is_not_held_up() {
    let here = Here::new("held");
    let (rounds, own) = count();
    let notifier = here.notifier(move |office| {
        drop(office.app());
        own.fetch_add(1, Ordering::SeqCst);
        None
    });
    let store = hold(&here.app);
    let began = Instant::now();
    // The first starts the thread, which waits for the store. The others
    // find it waiting.
    for _ in 0..100 {
        notifier.poke();
        std::thread::sleep(Duration::from_micros(100));
    }
    assert!(began.elapsed() < LONG / 2);
    assert!(running(&notifier));
    assert_eq!(rounds.load(Ordering::SeqCst), 0);
    drop(store);
    gone(&notifier);
    assert!(rounds.load(Ordering::SeqCst) >= 1);
}

#[test]
fn a_defect_in_one_round_does_not_end_it_for_good() {
    let here = Here::new("panic");
    let inside = Arc::new(AtomicBool::new(false));
    let go = Arc::new(AtomicBool::new(false));
    let (rounds, own) = count();
    let notifier = here.notifier({
        let (inside, go) = (inside.clone(), go.clone());
        move |_| {
            let round = own.fetch_add(1, Ordering::SeqCst);
            inside.store(true, Ordering::SeqCst);
            until("nobody says go", || go.swap(false, Ordering::SeqCst));
            assert!(round > 1, "as a defect would");
            None
        }
    });
    let one_more = |rounds_before: usize| {
        until("no round begins", || inside.swap(false, Ordering::SeqCst));
        assert_eq!(rounds.load(Ordering::SeqCst), rounds_before + 1);
    };
    // Nobody pokes while the first goes wrong: there is no second, which
    // would most likely go wrong the same way, for ever.
    notifier.poke();
    one_more(0);
    go.store(true, Ordering::SeqCst);
    gone(&notifier);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(rounds.load(Ordering::SeqCst), 1);
    // The next poke starts it again, and one that comes while that goes
    // wrong is not lost.
    notifier.poke();
    one_more(1);
    notifier.poke();
    go.store(true, Ordering::SeqCst);
    one_more(2);
    go.store(true, Ordering::SeqCst);
    gone(&notifier);
    assert_eq!(rounds.load(Ordering::SeqCst), 3);
}

#[test]
fn it_waits_for_what_is_due_later_and_a_poke_cuts_that_short() {
    let here = Here::new("later");
    let (rounds, own) = count();
    let began = Instant::now();
    let soon = Duration::from_millis(80);
    let notifier = here.notifier(move |_| match own.fetch_add(1, Ordering::SeqCst) {
        0 => Some(began + soon),
        1 => Some(Instant::now() + LONG * 100),
        _ => None,
    });
    let rounds = || rounds.load(Ordering::SeqCst);
    notifier.poke();
    until("it is not tried again", || rounds() == 2);
    assert!(began.elapsed() >= soon);
    // The next is a long way off.
    std::thread::sleep(soon);
    assert_eq!(rounds(), 2);
    assert!(running(&notifier));
    notifier.poke();
    until("a poke does not wake it", || rounds() == 3);
    gone(&notifier);
}

#[test]
fn who_waits_for_the_first_try_waits_for_one_that_began_after_the_poke() {
    let here = Here::new("wait");
    let inside = Arc::new(AtomicUsize::new(0));
    let go = Arc::new(AtomicUsize::new(0));
    let notifier = here.notifier({
        let (inside, go) = (inside.clone(), go.clone());
        move |_| {
            let round = inside.fetch_add(1, Ordering::SeqCst) + 1;
            until("nobody says go", || go.load(Ordering::SeqCst) >= round);
            None
        }
    });
    let inside = || inside.load(Ordering::SeqCst);
    notifier.poke();
    until("it does not start", || inside() == 1);
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| notifier.poke_and_wait(LONG));
        until("it does not poke", || notifier.state().pokes == 2);
        // The one under way may have looked before there was anything.
        go.store(1, Ordering::SeqCst);
        until("there is no second round", || inside() == 2);
        std::thread::sleep(Duration::from_millis(20));
        assert!(!waits.is_finished());
        go.store(2, Ordering::SeqCst);
        waits.join().unwrap();
    });
    gone(&notifier);
    // It is not waited for longer than was said.
    let most = Duration::from_millis(50);
    let began = Instant::now();
    notifier.poke_and_wait(most);
    assert!(began.elapsed() >= most && began.elapsed() < LONG / 2);
    go.store(usize::MAX, Ordering::SeqCst);
    gone(&notifier);
}

#[test]
fn who_waits_for_a_round_that_goes_wrong_is_let_go() {
    let here = Here::new("wait-panic");
    let notifier = here.notifier(|_| panic!("as a defect would"));
    let began = Instant::now();
    notifier.poke_and_wait(LONG);
    assert!(began.elapsed() < LONG / 2);
}
