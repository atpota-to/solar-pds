//! That the program has nothing that is only a name: a command, a flag or a way to come to one
//! that says of itself that it is not made yet.

#![allow(clippy::unwrap_used)]

use std::path::Path;

/// Where the sources of the program say that something is not made.
fn left(dir: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            left(&path, found);
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            if line.contains("not made yet") {
                found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
            }
        }
    }
}

#[test]
fn nothing_is_released_that_is_not_made() {
    let mut found = Vec::new();
    left(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.is_empty(), "not made yet:\n{}", found.join("\n"));
}
