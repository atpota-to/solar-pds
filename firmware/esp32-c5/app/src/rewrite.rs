//! Puts a text in the place of a file on the card.

use std::io::{self, Write};

/// Puts a text in the place of a file, so that there is all of the old one or all of the new one
/// whenever the power goes. What is left of a try is called `.new`.
pub fn put(path: &str, text: &str) -> io::Result<()> {
    let new = format!("{path}.new");
    let mut file = std::fs::File::create(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&new, path)
}
