//! The `copy` command: a whole copy of the store in another folder, which a server may be
//! running on meanwhile. `serve --copy-to` makes the same once a day. See docs/power.md.

use crate::{USAGE, now_micros, with_cache};
use solarpds_store::Store;
use std::path::{Path, PathBuf};

/// Makes a copy, and says what came of it.
pub fn copy(args: &[String]) -> Result<(), String> {
    let [store, folder] = args else {
        return Err(USAGE.into());
    };
    // What others have left there is left for whoever opens it next.
    let store = with_cache(Store::open_untidied(Path::new(store)))?;
    let copies = store.copies().map_err(|e| e.to_string())?;
    let copying = copies.begin(Path::new(folder)).map_err(|e| e.to_string())?;
    let made = copying.run(now_micros()?).map_err(|e| e.to_string())?;
    let files = match made.files {
        0 => "No picture or video was new.".to_owned(),
        1 => "One picture or video was new.".to_owned(),
        new => format!("{new} pictures and videos were new."),
    };
    let path = made.path.display();
    println!(
        "the store is copied to {path}, which has {} bytes, and to {path}.blobs. {files}",
        made.bytes
    );
    let but = solarpds_server::shortcomings(&made);
    for but in &but {
        crate::note(format_args!("{but}"));
    }
    match made.damaged.is_empty() {
        true => Ok(()),
        false => Err("not everything could be copied".into()),
    }
}

/// The folder that a server is to copy to, by a path that stays good wherever it goes. It need
/// not be there yet: a disk may be mounted later.
pub fn whole(folder: &str) -> Result<PathBuf, String> {
    std::path::absolute(folder).map_err(|e| format!("--copy-to {folder:?}: {e}"))
}
