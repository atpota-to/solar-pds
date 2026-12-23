//! Someone chats from another server in a space here which an app manages.
//! Each word of theirs has the app asked, and what one network may have asked
//! in five minutes is thirty turns.

use super::round::tests::{CHECK, HOME, asked_at, note, says, settle, two, writers};
use serde_json::json;

/// What a write is called.
const PATH: &str = "com.example.note/one";

/// How many of the lines that Ben writes, one every `every` seconds for five
/// minutes, Ann's server has not heard of by the time he writes the next, in
/// a space that is left to an app or in one with a list.
fn unheard(is_managed: bool, every: u64) -> (usize, usize) {
    let two = two();
    let space = if is_managed {
        let space = two.ann.space("managed");
        let policy = json!({
            "$type": "com.atproto.managedspace.policy",
            "managingApp": "did:web:manager.test#access",
        });
        two.home.server.keep_space(&two.ann, &space, &policy, &[]);
        let document = json!({
            "id": "did:web:manager.test",
            "service": [{
                "id": "#access",
                "type": "SpaceManager",
                "serviceEndpoint": "https://manager.test",
            }],
        });
        two.world.put(
            "https://manager.test/.well-known/did.json",
            document.to_string(),
        );
        // It is there, answers at once, and says yes to everybody.
        two.world
            .does(CHECK, |_| says(200, json!({"read": true, "write": true})));
        space
    } else {
        two.space.clone()
    };
    let (mut all, mut late) = (0, 0);
    for n in 0..300 / every {
        let rev = two
            .away
            .server
            .write(&two.ben, &space, PATH, &note(&format!("line {n}")));
        settle(&two.away);
        for here in [&two.home, &two.away] {
            here.memory.skip_ms(every * 1000);
        }
        settle(&two.away);
        all += 1;
        let heard = writers(&two.home, &space).contains(&(two.ben.did.clone(), rev));
        late += usize::from(!heard);
    }
    let told = asked_at(&two.world, HOME).len();
    eprintln!("managed: {is_managed}, {all} lines, {late} late, {told} notices");
    (all, late)
}

#[test]
fn whoever_chats_from_another_server_is_heard_in_a_space_with_a_list() {
    assert_eq!(unheard(false, 6), (50, 0));
}

#[test]
fn whoever_chats_from_another_server_is_heard_in_a_space_an_app_manages() {
    assert_eq!(unheard(true, 6), (50, 0));
}
