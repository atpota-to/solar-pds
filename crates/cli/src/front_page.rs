//! The `front-page` command: the line under the server's name on its front page, which
//! whoever runs the server can put in words of their own.

use crate::{USAGE, open};

/// The `front-page` command.
pub fn front_page(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (store, change) = match args.as_slice() {
        [store] => (store, None),
        [store, "--default"] => (store, Some(None)),
        // A flag that is typed wrongly is not to stand on the front page.
        [store, line] if !line.trim().starts_with('-') => (store, Some(Some(*line))),
        _ => return Err(USAGE.into()),
    };
    let store = open(store, false)?;
    let failed = |e: solarpds_store::Error| e.to_string();
    if let Some(line) = change {
        store.set_front_line(line).map_err(failed)?;
    }
    // As it was kept: a shell may have made something else of what was typed.
    println!(
        "the front page says: {}",
        store.front_line().map_err(failed)?
    );
    Ok(())
}
