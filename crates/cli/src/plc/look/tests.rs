//! What `plc look` tells whoever has an account that goes by another handle here than its DID
//! names. The rest of it is held by tests/plc_key_and_look.rs, which runs the program: that has a
//! PLC directory of its own to ask, and no host of a `did:web`.

use super::another_handle;

#[test]
fn what_gives_an_account_one_handle_is_something_that_can_be_done() {
    let (plc, web) = ("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", "did:web:me.example.com");
    let (old, new) = (Some("old.example.com"), Some("new.example.com"));
    let said = |did, here, named| another_handle("s.db", did, here, named);
    assert_eq!(
        said(plc, old, new),
        format!(
            "here its handle is old.example.com: `solarpds plc change s.db {plc} --handle \
             <handle>` gives both the same"
        )
    );
    // `plc change` is not for this one, and its document says what it is to say already.
    assert_eq!(
        said(web, None, new),
        format!(
            "here its handle is none: `solarpds announce s.db {web}` takes over the one in its \
             document"
        )
    );
    assert_eq!(
        said(web, old, None),
        "here its handle is old.example.com: its document names none, and its owner can publish \
         another"
    );
}
