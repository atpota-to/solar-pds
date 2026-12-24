//! Somebody who came home from one server and has gone on to another. Where she
//! was before she came home is still remembered here, and whatever others here
//! write in her space is told there: that server takes it, as the host it was,
//! and the one she lives at now never hears of it.

use super::round::tests::{HOUR_MS, note, owed, settle, writers};
use crate::oauth::Told;
use crate::space::caller::tests::start;
use crate::space_support::{Person, World, by_members};
use std::sync::Arc;

/// Ann's document, as it names the server at `host`.
fn lives_at(world: &Arc<World>, ann: &Person, host: &str) {
    let mut document = ann.document();
    document["service"][0]["serviceEndpoint"] = format!("https://{host}").into();
    world.put(&ann.at(), document.to_string());
}

/// Ben, who stays here, writes in Ann's space while she is at a server, while
/// she is at home for some minutes, and once she is at a third.
fn told_where_she_is(minutes_at_home: u64) -> (Vec<(String, String)>, String, Vec<u32>) {
    let world = World::new();
    let ann = Person::new("ann", "third.test");
    let third = start(&world, "third.test", &[&ann]);
    let ben = Person::new("ben", "here.test");
    // The same Ann: a name makes the DID and the keys.
    let here = start(
        &world,
        "here.test",
        &[&Person::new("ann", "here.test"), &ben],
    );
    let space = ann.space("a");
    for server in [&third, &here] {
        let members = by_members(true, true);
        server.server.keep_space(&ann, &space, &members, &[]);
    }
    here.server.deactivate(&ann);
    settle(&third);
    settle(&here);
    // Whoever has left is taken for the host by the server she was at, all the
    // same: the reference answers so.
    let old = "https://old.test/xrpc/com.atproto.space.notifyRepoUpdate";
    world.does(old, |_| Told {
        status: 200,
        retry_after: None,
        body: Vec::new(),
    });
    let writes = |text: &str| {
        let path = "com.example.note/one";
        let rev = here.server.write(&ben, &space, path, &note(text));
        settle(&here);
        rev
    };
    lives_at(&world, &ann, "old.test");
    writes("while she is away");
    assert_eq!(world.count_asked(old), 1);

    // She comes home, which another program writes in the store.
    let now = crate::oauth_support::now() * 1_000_000;
    lives_at(&world, &ann, "here.test");
    here.server.store().activate(&ann.did, now).unwrap();
    settle(&here);
    writes("while she is at home");
    assert_eq!(world.count_asked(old), 1);
    here.memory.skip_ms(minutes_at_home * 60_000);

    // And goes on to the third.
    here.server.deactivate(&ann);
    lives_at(&world, &ann, "third.test");
    let rev = writes("once she is elsewhere");
    let heard = writers(&third, &space);
    (heard, format!("{} {rev}", ben.did), owed(&here))
}

fn is_heard(minutes_at_home: u64) {
    let (heard, wrote, owed) = told_where_she_is(minutes_at_home);
    let heard: Vec<String> = heard
        .iter()
        .map(|(who, at)| format!("{who} {at}"))
        .collect();
    assert_eq!(
        heard,
        [wrote],
        "what the server she lives at knows of, and what was written; still owed to it: {owed:?}"
    );
}

#[test]
fn what_others_here_write_is_told_to_where_she_lives_and_not_to_where_she_was_before() {
    is_heard(5);
}

/// After a night at home nothing is remembered.
#[test]
fn what_others_here_write_is_told_to_where_she_lives_after_a_night_at_home() {
    is_heard(8 * HOUR_MS / 60_000);
}
