//! Rules about who is let in that no other test holds: each of these passes,
//! and fails if the one line it is about is broken.

use super::*;

/// An authority can send word of credentials taken back for a space that nobody
/// here has anything in, and for as many as it likes. It has the room that
/// strangers have for that, as with word of a write, and no more: or it would
/// be free to anybody with a DID.
#[test]
fn word_of_credentials_for_a_space_nobody_here_is_in_is_counted_as_a_strangers() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let here = start(&world, "one.test", &[&ann]);
    let ben = Person::new("ben", "two.test");
    ben.publish(&world);
    let (known, unknown) = (ben.space("known"), ben.space("unknown"));
    let note = json!({"$type": "com.example.note"});
    here.server
        .write(&ann, &known, "com.example.note/one", &note);
    let tell = |space: &str| {
        let token = ben.service_token(&ann.did, "com.atproto.space.testRevoked", json!({}));
        here.tell("testRevoked", &token, &json!({"space": space}))
    };
    for space in [&known, &unknown] {
        let now_ms = here.memory.now_ms();
        for n in 0..600 {
            let mut counts = hold(&here.memory.spaces.revocations);
            assert!(counts.count(&format!("did:plc:{n}"), Some(space), now_ms));
        }
    }
    asks_to_come_back(&tell(&unknown), 429);
    assert_eq!(tell(&known).json(), json!({"hasRepo": true}));
}
