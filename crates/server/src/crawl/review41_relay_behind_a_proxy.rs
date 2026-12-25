//! Review 41: a relay that says yes for days and cannot read, since the proxy in
//! front of the server passes no WebSocket on.
//!
//! Bluesky's relay looks at `describeServer` before it says yes, and at nothing
//! else. So where the proxy passes ordinary requests on and WebSockets not, as
//! nginx does until it is told to, every ask gets a yes and none means anything:
//! the relay dials for some minutes and gives the server up without having read
//! one event (`seq` is -1, `status` is `offline`). When this was reviewed the
//! server counted the yeses. After two it took what was written before as told, and
//! once the proxy was put right the relay was told of what came after the last yes
//! but one, and of nothing before: the account and all posts of the days before were
//! left out. It had a cursor from then on, so that starting the server again changed
//! nothing.
//!
//! Seen with Bluesky's relay code in a closed network, with 20 minutes made 5: two
//! posts, three asks with a yes each, the relay has given up, the proxy is put
//! right, a third post. The relay got the third and a fourth, and never the first
//! two, also after the server was started again. If the proxy is put right while the
//! relay still dials and within a minute of an ask, it gets them all.
//!
//! A relay without a cursor has read nothing here, whatever it said before. So it
//! begins with the oldest event that is kept, and the yeses are not counted.

#![allow(clippy::unwrap_used)]

use super::*;
use crate::oauth_support::TempDir;
use crate::respond::Config;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{RecordWrite, Store};

const MINUTE: Duration = Duration::from_secs(60);
const MADE: u64 = 1_790_000_000_000_000;
const DID: &str = "did:plc:cccccccccccccccccccccccc";

#[test]
fn a_relay_that_said_yes_and_could_not_read_is_told_of_all_that_is_kept() {
    let dir = TempDir::new("review41-proxy");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap();
    store.create_account(DID, &key, MADE).unwrap();
    let hostname = "pds.test".into();
    let app = Mutex::new(App::new(store, Config { hostname }).unwrap());
    let mut crawl = Crawl::new("pds.test", vec!["relay.test".into()], Box::new(|_| Ok(())));
    // Everything that is to be asked by this time, and what a relay is told that
    // comes then and has no cursor: how many events.
    let mut told_at = |now: Duration| {
        while crawl.turn(&app, &|| now) == Some(Duration::ZERO) {}
        let app = hold(&app);
        let after = expected(&app, now).unwrap_or(i64::MAX);
        app.store().events_after(after, 100).unwrap().len()
    };
    let post = |rkey| {
        let create = RecordWrite::Create {
            collection: "com.example.note",
            rkey,
            record: b"\xa1e$typepcom.example.note",
        };
        let app = hold(&app);
        app.store().write(DID, &[create], MADE).unwrap();
        app.store().events_after(0, 100).unwrap().len()
    };
    // The server starts, and somebody posts. The relay says yes each time, and
    // reads nothing.
    let mut kept = post("first");
    assert_eq!(told_at(Duration::ZERO), kept);
    kept = post("second").max(kept);
    assert_eq!(told_at(20 * MINUTE), kept);
    told_at(40 * MINUTE);
    // Now the proxy is right, and the next post has the relay asked. It comes, as
    // at first, without a cursor.
    kept = post("third").max(kept);
    let told = told_at(60 * MINUTE);
    assert_eq!(
        told, kept,
        "of {kept} events the relay has read none, and it is told of {told}"
    );
}
