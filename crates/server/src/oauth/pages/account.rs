//! The account itself: who it is, whether it is on, its records as a file, and how the few
//! things are done that no page does.
//!
//! What cannot be taken back, or lets somebody in, is done on the machine this server is
//! on. Whoever finds the page open somewhere cannot do it then, and neither can whoever
//! has the password and nothing else. So the page has the line to type, whole for the
//! owner of the box. Anybody else has it with a gap where the store is, and sends it to
//! whoever runs the server.

use super::html::{Html, crumbs, typed};
use super::places::{Age, Let, Place, go, named_by, visit};
use super::{Stop, host_of, how_it_is, name_of, only_account, theirs};
use crate::oauth::{Call, Office};
use crate::respond::Response;
use solarpds_store::Store;

/// Shows the account.
pub(in crate::oauth) fn account(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let place = (Place::Account, Age::TenMinutes);
    visit(office, call, body, place, &|store, _, who| {
        shown(office, store, who)
    })
}

/// The page.
fn shown(office: Office<'_>, store: &Store, who: &Let) -> Result<Response, Stop> {
    let origin = &office.memory.origin;
    let account = &who.account;
    let (did, me) = (&*account.did, name_of(account));
    let is_off = store.account_status(account)?.is_some();
    let (status, can_switch) = how_it_is(store, did, !is_off, origin)?;
    let more = match (is_off, can_switch) {
        (true, true) => ". Relays have been told, and no record can be written.",
        (true, false) => ". No record can be written here.",
        _ if status == "Active" => "",
        _ => ".",
    };
    let mut html = Html::new();
    crumbs(&mut html, origin, "account");
    html.fill(
        "<h1>Account</h1><ul class=\"f g\"><li><b>Handle</b><span>\u{1}</span></li><li><b>DID</b><code>\u{1}</code></li>",
        &[account.handle.as_deref().unwrap_or("None yet"), did],
    );
    if can_switch {
        let here = [host_of(origin)];
        html.fill("<li><b>Hosted on</b><span>\u{1}</span></li>", &here);
    }
    let status = [&*status, more];
    html.fill(
        "<li><b>Status</b><span>\u{1}\u{1}</span></li></ul>",
        &status,
    );
    if !is_off {
        // Nobody is given the records of an account that is off. A DID can have a per
        // cent sign in it, and the browser would take what follows it for a character.
        html.fill(
            "<h2>Your records</h2><p>Every record in your account, signed, as one file that other servers and tools can read. Pictures and videos are not in it.</p><p><a href=\"/xrpc/com.atproto.sync.getRepo?did=\u{1}\" download=\"\u{1}.car\">Download the records</a></p>",
            &[&did.replace('%', "%25"), me],
        );
    }

    // Where the store is, is told to nobody but the owner of the box.
    let at = who.owner.then(|| store.path());
    html.put("<h2>At the command line</h2><p>")
        .put(if who.owner {
            "These are done on the server itself, so that whoever finds this page open cannot do them."
        } else {
            "These are done by whoever runs this server. Send them the line."
        })
        .put("</p><ul class=\"f\"><li><details><summary>A new account password</summary>");
    typed(&mut html, "password", at).fill(
        " \u{1}</pre><p>It prints the new one once. The old one stops working, and every app you let in is signed out; <code>--keep-sessions</code> leaves them signed in.</p><p><strong>App passwords go on.</strong> If somebody else had the old password, revoke the ones you do not know.</p></details></li>",
        &[did],
    );
    if can_switch {
        html.fill(
            "<li><details><summary>Switch the account \u{1}</summary>",
            &[if is_off { "on" } else { "off" }],
        );
        typed(
            &mut html,
            if is_off { "activate" } else { "deactivate" },
            at,
        )
        .fill(" \u{1}</pre><p>", &[did])
        .put(if is_off {
            "Relays are told, and records can be written again. An account that lives on another server by now stays off."
        } else {
            "Relays are told, and apps stop showing what you wrote. Nothing is deleted. No record can be written until the account is switched on again."
        })
        .put("</p></details></li>");
    }
    html.put("</ul>");

    // Whoever is alone here is most likely whose box it is, and may not know that there
    // is more to see.
    if store.owner()?.is_none() && only_account(store)?.is_some() {
        html.put("<h2>Power</h2><p>This server can show its owner what it draws, and how full its battery is, if it has one. Nobody is named as the owner. Whoever runs it types:</p>");
        named_by(&mut html, me);
    }
    go(&mut html, "/account", who, |_| {});
    let title = format!("Account of {me}");
    theirs(office, store, who, 200, &title, "/account", html)
}
