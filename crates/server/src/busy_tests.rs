//! A write that is tried again while another program is writing: that nobody waits with it, and
//! that it is given up some time.

use super::*;
use rusqlite::Connection;
use solarpds_store::Served;
use std::sync::mpsc;

/// A server's store in a file, and another program at the same.
fn both(
    name: &str,
) -> (
    crate::oauth_support::common::TempDir,
    Mutex<App>,
    Connection,
) {
    let dir = crate::oauth_support::common::TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let hostname = "pds.test".to_owned();
    let app = App::new(store, crate::Config { hostname }).unwrap();
    (dir, Mutex::new(app), Connection::open(&path).unwrap())
}

fn served(address: &str) -> Served {
    Served {
        address: address.to_owned(),
        directory: "https://plc.test".to_owned(),
    }
}

#[test]
fn a_write_that_another_program_came_before_is_done_anew_and_nobody_waits_with_it() {
    let (_dir, app, other) = both("busy-anew");
    let (is_held, held) = mpsc::channel();
    let (let_go, until_let_go) = mpsc::channel();
    let mut tries = 0;
    std::thread::scope(|scope| {
        let (app, other) = (&app, Mutex::new(other));
        scope.spawn(move || {
            let other = other.lock().unwrap();
            // Begins only once the write has the server, which is after any look at whether
            // it could be.
            until_let_go.recv().unwrap();
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            is_held.send(()).unwrap();
            until_let_go.recv().unwrap();
            let asked = Instant::now();
            assert_eq!(hold(app).store().served().unwrap(), None);
            assert!(asked.elapsed() < Duration::from_secs(1));
            other.execute_batch("ROLLBACK").unwrap();
        });
        let act = &mut |store: &Store| {
            tries += 1;
            if tries == 1 {
                let_go.send(()).unwrap();
                held.recv().unwrap();
                let_go.send(()).unwrap();
            }
            store.serve_as(&served("https://pds.test"))
        };
        write(app, OWN, act).unwrap();
    });
    assert!(tries > 1);
    let now = hold(&app).store().served().unwrap();
    assert_eq!(now, Some(served("https://pds.test")));
}

#[test]
fn a_write_is_given_up_after_its_time_and_at_once_if_it_is_refused() {
    let (_dir, app, other) = both("busy-given-up");
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();
    let most = Duration::from_millis(200);
    let done = write(&app, most, &mut |store| {
        store.serve_as(&served("https://pds.test"))
    });
    assert!(done.unwrap_err().is_busy());
    assert!(began.elapsed() >= most);

    let mut tries = 0;
    let refused = write::<()>(&app, OWN, &mut |_| {
        tries += 1;
        Err(Error::NoDoor)
    });
    assert!(matches!(refused, Err(Error::NoDoor)));
    assert_eq!(tries, 1);
}
