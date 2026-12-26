//! How a command goes on with the identity of an account: what [`Settling`] needs that a
//! command has, and what it says of how that ended.

use crate::moving::{say, typed};
use crate::now_micros;
use solarpds_server::identity::{End, Halt, Place, Settling, at_its_host, told};
use solarpds_server::plc_directory::DEFAULT;
use solarpds_store::{Maker, Settled, Store};

/// What it takes to go on with an identity by a store that is open here, and by this PLC
/// directory if one is named. A command waits as long as it takes.
pub(crate) fn settling<'a>(store: &'a Store, directory: Option<&'a str>) -> Settling<'a> {
    Settling {
        place: Place::Store(store),
        directory: directory.unwrap_or(DEFAULT),
        read: &at_its_host,
        // The store goes by the latest time that it knows, if this machine has none.
        now: &|| now_micros().unwrap_or(0),
        say: &say,
        pause: &std::thread::sleep,
        until: None,
        answers: None,
    }
}

/// Why an identity could not be gone on with, and whose it is.
pub(crate) fn halted(did: &str, why: Halt) -> String {
    match why {
        Halt::Store(why) => format!("{did}: {why}"),
        why => why.to_string(),
    }
}

/// Says what became of an operation that `--close` was to take back
/// ([`Settling::take_back`]). An error if it is on its way still, or if one of the two commands
/// that move an account had it land: then the move is made, and one step of it is left.
pub(crate) fn taken_back(path: &str, did: &str, end: End) -> Result<(), String> {
    match end {
        End::Nothing => {}
        End::Settled(ending) => {
            let (kept, seen) = (&ending.operation, &ending.now.seen);
            println!("{}", told(did, kept, &ending.settled, seen));
            let is_made = matches!(ending.settled, Settled::Landed(_));
            match kept.maker {
                Maker::MoveOut if is_made => {
                    return Err(format!(
                        "That is too late to call off: {did} has left, and is active at neither \
                         server. The same `solarpds move-out` without --close finishes it. So does \
                         `solarpds activate <store> {did}` at the machine that it went to, if that \
                         is a Solar PDS"
                    ));
                }
                Maker::MoveIn if is_made => {
                    return Err(format!(
                        "That is too late to call off: {did} is active here now, and may be so \
                         still at the server that it came from. The same `solarpds move-in` once \
                         more has it deactivated there"
                    ));
                }
                _ => {}
            }
        }
        End::LetGo(maker) => println!(
            "The operation of `solarpds {}` for {did} is let go of. Whoever has it can still send \
             it. If the account is inactive here and is to go on, `solarpds activate {} {did}` has \
             it active once the DID names its key.",
            maker.name(),
            typed(path)
        ),
        End::Refused(why) | End::Stays(why) => {
            return Err(format!(
                "{why}. So nothing is closed. Try it again later; with --forget as well it is let \
                 go of here, and whoever has it can still send it"
            ));
        }
    }
    Ok(())
}
