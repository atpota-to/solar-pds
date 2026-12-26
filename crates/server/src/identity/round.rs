//! A look at all accounts, one after the other: as a server starts and once a day while it
//! runs, and before a store that wakes takes writes.

use super::settling::{Halt, Settling};
use super::standing::standing;
use crate::plc_directory::DEFAULT;
use solarpds_fetch::printable;
use solarpds_store::{Error, Served, Settled, Store};
use std::time::{Duration, Instant};

/// After how much waiting for nothing the others are not asked for: the directory is away, or
/// this machine is not on the network.
const ENOUGH: Duration = Duration::from_secs(25);

/// The longest that is waited for one of them.
pub const EACH: Duration = Duration::from_secs(10);

/// Whether a name is one of those that are kept for tests and examples, at which nothing on
/// the internet ever is.
fn is_for_tests(name: &str) -> bool {
    let mut parts = name.rsplit('.');
    matches!(
        (parts.next(), parts.next()),
        (Some("test" | "example" | "invalid" | "localhost"), _)
            | (Some("com" | "net" | "org"), Some("example"))
    )
}

/// Whether anybody is asked about the accounts of a server that goes by this.
///
/// No DID that is meant to work names a server with a name for tests, and the public
/// directory has nothing to say of its accounts. Such a server is on somebody's desk, and
/// asks only a directory that is given to it.
pub fn is_asked(served: &Served) -> bool {
    let name = served.address.rsplit('/').next().unwrap_or_default();
    served.directory != DEFAULT || !is_for_tests(name)
}

/// Whom a round is about: every account, and every DID whose account was deleted here.
pub fn everybody(store: &Store) -> Result<Vec<String>, Error> {
    let mut all = store.account_dids()?;
    all.extend(store.deleted_accounts()?.into_iter().map(|(did, _)| did));
    all.retain(|did| {
        did.strip_prefix("did:web:")
            .is_none_or(|name| !is_for_tests(name))
    });
    Ok(all)
}

/// Says of every account what is out or keeps writes from it, by what the store has.
pub fn say_standing(store: &Store, now_micros: u64, say: &dyn Fn(&str)) {
    let doors = store.doors().unwrap_or_default();
    let mut all = store.account_dids().unwrap_or_default();
    // Those that somebody is let in as are not here yet.
    all.extend(doors.into_iter().map(|(did, _)| did));
    all.sort_unstable();
    all.dedup();
    for did in all {
        match standing(store, &did, now_micros) {
            Ok(lines) => lines.iter().for_each(|line| say(&format!("{did}: {line}"))),
            Err(why) => say(&format!("{did}: {why}")),
        }
    }
}

impl Settling<'_> {
    /// Looks at each of these DIDs ([`Settling::look`]) and says what somebody has to see to,
    /// and what became of an operation that was on its way. Gives those that could not be
    /// read, with why the last could not. `address` is this server's.
    pub fn round(&self, dids: Vec<String>, address: &str) -> (Vec<String>, Option<String>) {
        let mut left = Vec::new();
        let (mut why, mut lost) = (None, Duration::ZERO);
        for did in dids {
            if lost >= ENOUGH {
                left.push(did);
                continue;
            }
            let began = Instant::now();
            let each = began + EACH;
            let one = Settling {
                until: Some(self.until.map_or(each, |until| until.min(each))),
                ..*self
            };
            match one.look(&did, address) {
                Ok(look) => {
                    if let Some((_, settled, told)) = look.settled
                        && !matches!(settled, Settled::Waits)
                    {
                        (self.say)(&told);
                    }
                    if let Some(found) = look.found {
                        (self.say)(&found);
                    }
                }
                Err(halt) => {
                    lost += began.elapsed();
                    let words = match halt {
                        Halt::Store(why) => format!("{did}: {why}"),
                        why => why.to_string(),
                    };
                    why = Some(printable(words.as_bytes(), 400));
                    left.push(did);
                }
            }
        }
        (left, why)
    }
}
