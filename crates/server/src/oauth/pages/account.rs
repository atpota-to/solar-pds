//! The account itself: who it is, whether it is on, its records as a file, and the way to
//! what can be changed of it, which is on [a page of its own](super::settings).

use super::html::{Html, crumbs};
use super::own::{is_for_signed_in, path_of};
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

    if !is_off && store.has_page(account)? && !is_for_signed_in(store, account)? {
        let at = path_of(account);
        html.fill(
            "<h2>Your page</h2><p>Anybody can read your posts at <a href=\"\u{1}\">\u{1}\u{1}</a>. It is switched off in the settings.</p>",
            &[&at, host_of(origin), &at],
        );
    }

    html.put(
        "<h2>Changes</h2><p>The account password, sign-in codes, and what else can be changed.</p>",
    );
    go(&mut html, "/account", who, |html| {
        html.put("<p><button class=\"b\" formaction=\"/account/settings\">Settings</button></p>");
    });

    // Whoever is alone here is most likely whose box it is, and may not know that there
    // is more to see.
    if store.owner()?.is_none() && only_account(store)?.is_some() {
        html.put("<h2>Power</h2><p>This server can show its owner what it draws, hour by hour, and how the machine is. Nobody is named as the owner. Whoever runs it types:</p>");
        named_by(&mut html, me);
    }
    let title = format!("Account of {me}");
    theirs(office, store, who, 200, &title, "/account", html)
}
