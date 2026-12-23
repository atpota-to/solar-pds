//! Rules about what an app that manages a space is asked, and what may happen
//! meanwhile, that no other test holds: each of these passes, and fails if the
//! one line it is about is broken.

use super::*;
use crate::space::managed::in_query;
use solarpds_syntax::Did;

/// An app chooses its own client id, and that is asked about beside whom it
/// asks for. What it chooses can only be read as that: with `&repo=` in it the
/// app that manages the space would be asked of somebody else.
#[test]
fn a_client_id_says_nothing_else_to_the_app_that_manages_a_space() {
    assert_eq!(
        in_query("https://app.test/a?b=c&repo=did:plc:d+e#f%26 \u{e9}"),
        "https%3A%2F%2Fapp.test%2Fa%3Fb%3Dc%26repo%3Ddid%3Aplc%3Ad%2Be%23f%2526%20%C3%A9"
    );
    assert_eq!(in_query("a-Z.0_9~"), "a-Z.0_9~");
}

/// A writer who was taken out while the app was asked stays out, also when the
/// app has to be asked again because the policy was changed besides: the word
/// that is being judged is older than that.
#[test]
fn a_writer_taken_out_while_an_app_is_asked_twice_stays_out() {
    let cast = cast();
    let space = cast.space("managed", &managed());
    cast.manager_says(|| may(true));
    assert_eq!(cast.tell(&cast.ben, &space, rev(-60)).status, 200);
    let (path, uri) = (cast.home.server.path.clone(), space.clone());
    let (ben, turns) = (cast.ben.did.clone(), Arc::new(AtomicUsize::new(0)));
    let asked = turns.clone();
    cast.manager_says(move || {
        if turns.fetch_add(1, Ordering::SeqCst) == 0 {
            let store = Store::open(&path).unwrap();
            let hosted = store.hosted_space(SpaceRef::new(&uri).unwrap());
            let hosted = hosted.unwrap().unwrap();
            let changed = Policy::Managed {
                app: "did:web:manager.test#access".into(),
                publish_policy: true,
            };
            let at = now() * 1_000_000;
            store.space_update(&hosted, &changed, at).unwrap();
            let ben = Did::new(&ben).unwrap();
            store.space_writer_remove(&hosted, ben, at).unwrap();
        }
        may(true)
    });
    cast.tell(&cast.ben, &space, rev(0));
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    let store = cast.home.server.store();
    let mut there = Vec::new();
    store
        .space_writers(&cast.hosted(&space), None, &mut |writer| {
            there.push((writer.did, writer.removed));
            true
        })
        .unwrap();
    assert!(there.contains(&(cast.ben.did.clone(), true)), "{there:?}");
}
