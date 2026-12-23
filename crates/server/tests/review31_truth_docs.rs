//! What the documents say of spaces, held against the server they are of.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solarpds_oauth::scope::Scope;
use std::path::Path;

/// Whoever decides by `docs/` whether this server is of use to them, or what
/// an app that asks for spaces will get, is told that there are none.
#[test]
fn no_document_says_that_there_are_no_spaces() {
    assert!(
        matches!(Scope::parse("space:*?authority=*"), Scope::Space(_)),
        "the server does not know what a space is"
    );
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let mut wrong = Vec::new();
    for (file, says) in [
        ("oauth.md", "Spaces are not in this server"),
        ("oauth.md", "`space:` permissions are not here"),
        ("build-plan.md", "`space:` permissions are not there"),
    ] {
        let text = std::fs::read_to_string(docs.join(file)).unwrap();
        // The lines of a paragraph end anywhere.
        let text: Vec<&str> = text
            .split(['\n', ' ', '>'])
            .filter(|w| !w.is_empty())
            .collect();
        if text.join(" ").contains(says) {
            wrong.push(format!("docs/{file}: {says}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
