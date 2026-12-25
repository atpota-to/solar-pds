//! The `number-past` command: has the next event on the firehose numbered past
//! one that a relay has read, so that the relay goes on from there.
//!
//! Events are numbered by the clock. A relay that read some while the clock was
//! ahead, and comes to a new store or to a copy that was put back, has a cursor
//! in the future and is turned away. The server's log says so and names this
//! command, with the number.

use crate::{USAGE, open};
use solarpds_store::NUMBERS_PAST;

/// The `number-past` command.
pub fn number_past(args: &[String]) -> Result<(), String> {
    let [store, event] = args else {
        return Err(USAGE.into());
    };
    let event = event
        .parse()
        .ok()
        .filter(|event| NUMBERS_PAST.contains(event))
        .ok_or_else(|| {
            format!(
                "{event:?} is not a number that events here can be numbered past, and nothing \
                 was changed: give the one from the server's log, from {} to {}",
                NUMBERS_PAST.start(),
                NUMBERS_PAST.end()
            )
        })?;
    let last = open(store, false)?
        .number_past(event)
        .map_err(|e| e.to_string())?;
    if last >= event {
        println!(
            "nothing was changed: the last number given out here is {last}, and the next event \
             comes after it"
        );
        return Ok(());
    }
    println!(
        "the next event here is numbered past {event}: the last number was {last}\n\
         a relay that stood at {event} reads on from there once it has been asked again. `serve \
         --crawl` asks it within twenty minutes of the next write, and `solarpds request-crawl` \
         at once. What was written here before now does not get to it"
    );
    Ok(())
}
