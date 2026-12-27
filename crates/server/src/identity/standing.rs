//! How an account stands between this server and another, in words: its door, what is on its
//! way for its DID, and why nothing can be written to it. By what the store has: nobody is
//! asked.

use super::same_address;
use solarpds_repo::datetime;
use solarpds_store::{Door, Error, Operation, Store, Then};

/// What is said of an account that a tool brought and that is active here: the last thing that
/// the tool does is at the other server, and nobody here knows whether it did. Nor is it known
/// here whether it was a `move-out`, which has the account inactive there before it lands.
pub(crate) const LEFT_THERE: &str = "A `move-out` has left nothing to do at the old server. If \
                                     another tool was stopped before it was done, the account may \
                                     be active there too: sign in there, and `goat account \
                                     deactivate`";

/// What there is to say of the door, the operation that is on its way and the writes of a
/// DID, each in a line. Nothing for an account that simply lives here.
pub fn standing(store: &Store, did: &str, now_micros: u64) -> Result<Vec<String>, Error> {
    let before = store.before(did)?;
    let time = store.latest_time(now_micros)?;
    let mut lines = Vec::new();
    lines.extend(before.door.as_ref().map(|door| of_door(door, time)));
    lines.extend(before.operation.as_deref().map(of_operation));
    if let Some(no) = store.no_writes(did, now_micros)? {
        let until = no.until.map(|until| format!(" until {}", datetime(until)));
        lines.push(format!(
            "takes no writes{}: {no}",
            until.as_deref().unwrap_or_default()
        ));
    }
    Ok(lines)
}

/// Where an account that is not active here is, or is going, for a page of the server at this
/// address: in a few words, without a full stop. `None` for one that is only switched off, as
/// far as the store knows.
pub(crate) fn elsewhere(store: &Store, did: &str, here: &str) -> Result<Option<String>, Error> {
    let tell = |before: &str, server: &str, after: &str| {
        let server = solarpds_fetch::printable(server.as_bytes(), 200);
        let host = server.strip_prefix("https://").unwrap_or(&server);
        Some([before, host, after].concat())
    };
    let kept = store.before(did)?.operation;
    if let Some(kept) = kept.filter(|kept| kept.maker.then() == Then::Leave) {
        let to = kept.signed.state().pds().unwrap_or("no server");
        return Ok(tell("On its way to ", to, ""));
    }
    let known = store.known(did)?.chain;
    let server = known.as_ref().and_then(|chain| chain.server());
    let server = server.filter(|server| !same_address(server, here));
    Ok(server.and_then(|server| tell("Lives at ", server, " now")))
}

/// What there is to say of a door.
fn of_door(door: &Door, time: u64) -> String {
    let which = match &door.terms.to {
        Some(to) => format!("a door out to {}", to.address),
        None => "a door in".to_owned(),
    };
    if !door.is_open(time) {
        return format!("{which} is over since {}", datetime(door.end));
    }
    let done = match (door.active, door.signed_in) {
        (Some(active), _) => format!("the account is active here since {}", datetime(active)),
        (None, None) => "nobody has signed in at it".to_owned(),
        (None, Some(at)) => format!("somebody signed in at it on {}", datetime(at)),
    };
    let there = match door.active {
        Some(_) => [". ", LEFT_THERE].concat(),
        None => String::new(),
    };
    let taken = match door.is_out() {
        true => String::new(),
        false => format!(", {} MB have come through it", door.taken / 1_000_000),
    };
    let code = match (door.has_code(), door.code_used) {
        (_, true) => ", and an operation was signed for its code",
        (true, false) => ", and it has a code that is not used",
        (false, false) => "",
    };
    format!(
        "{which} is open until {}: {done}{taken}{code}{there}",
        datetime(door.end)
    )
}

/// What there is to say of an operation that is on its way.
fn of_operation(kept: &Operation) -> String {
    let server = kept.signed.state().pds().unwrap_or("no server");
    let server = solarpds_fetch::printable(server.as_bytes(), 200);
    let who = match kept.is_handed_out() {
        true => "It was handed out, and whoever has it can send it at any time",
        false => "Nobody has seen it in the directory yet",
    };
    let to = match kept.maker.then() {
        Then::Leave => "leave for",
        Then::Arrive => "arrive at",
        Then::Change => "be changed, at",
    };
    format!(
        "an operation of `solarpds {}` is on its way that has the DID {to} {server}. {who}. The \
         same command goes on with it, and `solarpds {}` with `--close` takes it back, unless the \
         directory has taken it",
        kept.maker.name(),
        kept.maker.closed_by()
    )
}
