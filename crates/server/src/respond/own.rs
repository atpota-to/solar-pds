//! What is asked about an account or the server it is on, and so of nobody
//! else.
//!
//! A method this server does not know is passed on, to the AppView if the
//! request names no service. That must not happen to one that is about an
//! account: the body of a `deleteAccount` holds the account's password. The
//! reference answers nearly all of those itself. Here there are fewer, since
//! much of it is done by commands. So the rule goes by the first part of a name,
//! and holds for a method that nobody has thought of yet: what begins with one
//! of [`OURS`] stays, but for the few look-ups in [`LOOKED_UP`].
//!
//! What stays and is not answered here is refused before its body is read, with
//! what to do instead where there is something: this is what an app shows
//! whoever pressed the button.

use super::Failure;
use super::auth::Credentials;
use super::procedure::protected_method;

/// What the names begin with of what is asked of an account's own server.
///
/// The methods under `com.atproto.temp.` are about signing up, for the most
/// part: `checkHandleAvailability` has an email address and a birth date in its
/// query, and `requestPhoneVerification` a telephone number in its body.
const OURS: [&str; 6] = [
    "com.atproto.admin.",
    "com.atproto.identity.",
    "com.atproto.repo.",
    "com.atproto.server.",
    "com.atproto.sync.",
    "com.atproto.temp.",
];

/// Resolving a handle: answered here for a handle hosted here, and passed on
/// for anyone else's.
pub(super) const RESOLVE_HANDLE: &str = "com.atproto.identity.resolveHandle";
/// A record: answered here from a repo hosted here, and passed on for any
/// other, as the reference passes it on.
pub(super) const GET_RECORD: &str = "com.atproto.repo.getRecord";

/// Those that are passed on all the same, as the reference passes them on. Each
/// looks up what is public, of accounts and servers elsewhere, and none has
/// anything secret in it. The reference passes on more, which it has no answer
/// for itself: two for admins, two a server tells a relay, which this one says
/// itself, and all that is under `com.atproto.temp.` but `checkSignupQueue`.
const LOOKED_UP: [&str; 10] = [
    RESOLVE_HANDLE,
    GET_RECORD,
    "com.atproto.identity.refreshIdentity",
    "com.atproto.identity.resolveDid",
    "com.atproto.identity.resolveIdentity",
    "com.atproto.sync.getHostStatus",
    "com.atproto.sync.listHosts",
    "com.atproto.sync.listReposByCollection",
    "com.atproto.temp.dereferenceScope",
    "com.atproto.temp.fetchLabels",
];

/// Whether a method is never passed on, whatever service a request for it
/// names. The part of a name that is a domain name means the same in capitals,
/// and a service may read the rest so too: only the names in [`LOOKED_UP`],
/// exactly as they are written there, get by. What one server tells another of
/// a space, in an account's name, is among those no token is made for, and
/// stays as well.
pub(super) fn stays_here(nsid: &str) -> bool {
    let ours = OURS.iter().any(|start| {
        nsid.get(..start.len())
            .is_some_and(|begins| begins.eq_ignore_ascii_case(start))
    });
    (ours && !LOOKED_UP.contains(&nsid)) || protected_method(nsid)
}

/// The refusal of a method that [`stays_here`] and is not answered here.
///
/// 501 and `MethodNotImplemented`, as for any other method that a server has
/// not. The reference says 400 and "Bad token method" to an app password that
/// asks for one of these. The Bluesky app, as we remember it, takes that to mean
/// that the account's main password is wanted, and there is none that would do it
/// here. Never 401 for that: the reference's client would refresh its session and
/// ask again.
///
/// An app that uses OAuth is told the same: nor is there another way to sign in
/// that would do it. But it hears first of a token or a proof that is no good,
/// and asks again with a good one.
pub(crate) fn not_here(nsid: &str, credentials: &Credentials) -> Failure {
    if let Credentials::Refused(why) = credentials {
        return why.clone();
    }
    let message = match instead(&nsid.to_ascii_lowercase()) {
        Some(instead) => instead.to_owned(),
        None => format!(
            "This server has no method {nsid}, and asks no other: it is about an account or \
             the server it is on"
        ),
    };
    Failure::new(501, "MethodNotImplemented", message)
}

/// Where app passwords are dealt with, for whoever may not do it from where they are. An app
/// password may list and revoke them, and make none: a stolen one could make itself a
/// successor.
pub(super) const APP_PASSWORDS: &str = "App passwords are made, listed and revoked at \
     /account/passwords on this server, in a browser, or with `solarpds app-password` on the \
     machine it runs on";

/// What to say of a method whose work is done another way here, or not at all.
/// Its name is in lowercase.
fn instead(nsid: &str) -> Option<&'static str> {
    Some(match nsid {
        "com.atproto.server.createapppassword"
        | "com.atproto.server.listapppasswords"
        | "com.atproto.server.revokeapppassword" => APP_PASSWORDS,
        "com.atproto.server.requestpasswordreset"
        | "com.atproto.server.resetpassword"
        | "com.atproto.admin.updateaccountpassword" => {
            "An app password is made at /account/passwords on this server, in a browser, or \
             with `solarpds app-password` on the machine it runs on. Another account password is \
             made at /account/settings by whoever has the present one, or on the machine with \
             `solarpds password`"
        }
        "com.atproto.server.activateaccount"
        | "com.atproto.server.deactivateaccount"
        | "com.atproto.admin.updatesubjectstatus" => {
            "Accounts are switched on and off on this server's own page /account/settings, or on \
             the machine it runs on with `solarpds activate` and `solarpds deactivate`"
        }
        "com.atproto.server.requestaccountdelete"
        | "com.atproto.server.deleteaccount"
        | "com.atproto.admin.deleteaccount" => {
            "Accounts are deleted on the machine this server runs on, with `solarpds \
             delete-account`, once they have moved away or been stopped with `solarpds deactivate`"
        }
        "com.atproto.identity.updatehandle" | "com.atproto.admin.updateaccounthandle" => {
            "Handles are changed on this server's own page /account/settings, or on the machine \
             it runs on with `solarpds plc change`, or for a did:web with `solarpds identity` \
             once its document has another"
        }
        "com.atproto.server.createaccount" => {
            "Accounts are made on the machine this server runs on, with `solarpds \
             create-account`, or brought from another server with `solarpds move-in`, or by any \
             other tool once `solarpds let-in` has let it in"
        }
        "com.atproto.identity.getrecommendeddidcredentials"
        | "com.atproto.identity.requestplcoperationsignature"
        | "com.atproto.identity.signplcoperation"
        | "com.atproto.identity.submitplcoperation"
        | "com.atproto.repo.importrepo"
        | "com.atproto.repo.listmissingblobs"
        | "com.atproto.server.checkaccountstatus"
        | "com.atproto.server.reservekemkey"
        | "com.atproto.server.reservesigningkey" => {
            "Accounts are moved on the machine this server runs on, here with `solarpds \
             move-in` and away with `solarpds move-out`, or by any other tool once `solarpds \
             let-in` or `solarpds let-out` has let it"
        }
        "com.atproto.server.confirmemail"
        | "com.atproto.server.requestemailconfirmation"
        | "com.atproto.server.requestemailupdate"
        | "com.atproto.server.updateemail"
        | "com.atproto.admin.sendemail"
        | "com.atproto.admin.updateaccountemail" => {
            "This server keeps no email address and sends no email"
        }
        "com.atproto.server.createinvitecode"
        | "com.atproto.server.createinvitecodes"
        | "com.atproto.server.getaccountinvitecodes"
        | "com.atproto.admin.disableaccountinvites"
        | "com.atproto.admin.disableinvitecodes"
        | "com.atproto.admin.enableaccountinvites"
        | "com.atproto.admin.getinvitecodes" => {
            "This server has no invite codes: accounts are made on the machine it runs on, with \
             `solarpds create-account`"
        }
        "com.atproto.sync.notifyofupdate" | "com.atproto.sync.requestcrawl" => {
            "This server asks relays to read it itself: with `solarpds serve --crawl`, or once \
             with `solarpds request-crawl`, on the machine it runs on"
        }
        "com.atproto.space.notifycredentialsrevoked"
        | "com.atproto.space.notifyrepoupdate"
        | "com.atproto.space.notifyspaceupdate" => {
            "This server tells other servers itself what happens in a space, and passes this on \
             for nobody"
        }
        _ if nsid.starts_with("com.atproto.admin.") => {
            "This server answers no admin methods: whoever runs it uses the `solarpds` command \
             on its machine"
        }
        _ => return None,
    })
}
