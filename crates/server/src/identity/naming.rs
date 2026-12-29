//! Another handle for an account that is here, as its owner asks for it on a page of this
//! server. For whoever is at the machine there is `solarpds plc change --handle`, which can
//! give several things at once and says yes to more.
//!
//! What is sent goes by [`Settling::carry_out`], as that command's does, so either goes on
//! with what the other has begun. Here nobody is asked anything, so whatever somebody would
//! have to say yes to is refused: a change that goes on top of one that somebody else made,
//! and one in the place of another that is on its way.

use super::{
    End, Halt, Led, Names, Settling, canonical, changed_by_others, is_at, is_below, key_of_ours,
    led, same_address, to_change, unended,
};
use crate::oauth::{Outside, Trouble, Wanted};
use crate::plc_directory::DEFAULT;
use solarpds_repo::plc;
use solarpds_store::{By, Error, Maker, Store};
use std::time::Instant;

/// Names asked as whatever a stranger names is, until this moment.
pub(crate) struct Asked<'a> {
    /// The way to other servers.
    pub outside: &'a dyn Outside,
    /// For how long.
    pub until: Instant,
}

impl Names for Asked<'_> {
    fn texts(&self, name: &str) -> Result<Vec<String>, String> {
        self.outside.texts(name, self.until).map_err(said)
    }

    fn page(&self, url: &str) -> Result<Option<(u16, Vec<u8>)>, String> {
        match self.outside.get(url, Wanted::Handle, self.until) {
            Ok(body) => Ok(Some((200, body))),
            Err(Trouble::Status(status)) => Ok(Some((status, Vec::new()))),
            Err(why) => Err(said(why)),
        }
    }
}

/// Why something could not be asked.
fn said(why: Trouble) -> String {
    match why {
        Trouble::Unreachable(why) => why,
        Trouble::Status(status) => format!("the answer is {status}"),
        Trouble::Unfit(why) => why.to_owned(),
    }
}

/// Refuses a handle that others would not find to be this account's: it has to lead there
/// already, or be this server's to give. `host` is this server's name.
///
/// The names of another directory than the public one are of another world, and are not looked
/// up.
pub(crate) fn may_be_named(
    names: &dyn Names,
    directory: &str,
    did: &str,
    handle: &str,
    host: &str,
) -> Result<(), String> {
    if is_below(handle, host) || !same_address(directory, DEFAULT) {
        return Ok(());
    }
    let why = match led(names, handle, host) {
        Led::To(whom, _) if whom == did => return Ok(()),
        Led::To(whom, says) => {
            return Err(format!(
                "{handle} leads to {whom}: {says} says so. If the handle is yours, have it lead \
                 to {did} first"
            ));
        }
        Led::Nowhere => String::new(),
        // A domain that has no website, as a new one may not, cannot be asked for its page.
        Led::Unknown(why) => format!(", as far as could be found out ({why})"),
    };
    Err(format!(
        "{handle} leads to nobody yet{why}. Where its domain is looked after, add a DNS TXT \
         record by the name _atproto.{handle} that says did={did} and do this again once it is \
         there, which can take some minutes"
    ))
}

/// Refuses a handle that another account here has, or is about to have: the operation that
/// names it is on its way.
fn is_free(store: &Store, did: &str, handle: &str) -> Result<(), Error> {
    let others = store.account_by_handle(handle)?;
    let mut is_taken = others.is_some_and(|other| other.did != did);
    for (whose, operation) in store.operations()? {
        let names = operation.as_ref().and_then(|op| op.signed.state().handle());
        is_taken |= whose != did && names.is_some_and(|name| name.eq_ignore_ascii_case(handle));
    }
    match is_taken {
        true => Err(Error::HandleTaken(handle.to_owned())),
        false => Ok(()),
    }
}

/// Gives an account that is here this handle, by an operation that this server signs. That it
/// may have it is for [`may_be_named`]. `address` is this server's.
///
/// What was asked for before and is still on its way goes first, whatever it is: the directory
/// may never have had it, and nobody else sends it again.
pub(crate) fn renamed(
    settling: &Settling<'_>,
    did: &str,
    handle: &str,
    address: &str,
) -> Result<End, Halt> {
    // Somebody else may have done something since the answer that is remembered.
    settling.ask_anew();
    let now = match settling.ready(did) {
        Err(Halt::Store(Error::OnItsWay(Maker::PlcChange))) => {
            let before = settling.place.store().before(did)?.operation;
            let is_it = before.is_some_and(|kept| kept.signed.state().handle() == Some(handle));
            match settling.go_on(did)? {
                End::Stays(why) if is_it => return Ok(End::Stays(why)),
                End::Stays(why) => {
                    return Err(Halt::Unfit(format!(
                        "what was asked for before is still on its way to the PLC directory and \
                         has to be over first ({}). Do this again in a minute",
                        unended(&why)
                    )));
                }
                _ => settling.ready(did),
            }
        }
        now => now,
    }?;
    {
        let store = settling.place.store();
        if !did.starts_with("did:plc:") {
            return Err(Halt::Unfit(
                "the handle of this account is in the document that you publish for its DID".into(),
            ));
        }
        is_free(&store, did, handle)?;
        is_at(&store, &now, address)?.map_err(Halt::Unfit)?;
        let known = store.known(did)?;
        let kept = now.before.operation.as_deref();
        if let Some(found) = changed_by_others(&now, &known, kept) {
            let change = to_change("<store>", did, &format!("--handle {handle}"));
            return Err(Halt::Unfit(format!(
                "{found}. A new handle would go on top of that, and nothing would tell of it any \
                 more, so somebody has to look at it first. If it was you, whoever runs this \
                 server gives you the handle: {change}"
            )));
        }
    }
    settling.carry_out(did, By::PlcChange, &mut |now| {
        let Some(state) = &now.state else {
            return Err(format!("{did} has been ended"));
        };
        let mut wanted = state.clone();
        let names = &mut wanted.also_known_as;
        let name = format!("at://{handle}");
        match names.iter_mut().find(|name| name.starts_with("at://")) {
            Some(first) => *first = name,
            None => names.insert(0, name),
        }
        if canonical(&wanted) == canonical(state) {
            return Ok(None);
        }
        let key = {
            let store = settling.place.store();
            // Asked again: others may have been waited for since.
            is_free(&store, did, handle).map_err(|e| e.to_string())?;
            key_of_ours(&store, &state.rotation_keys).map_err(|e| e.to_string())?
        };
        let key = key.ok_or("this server has no say in this DID any more")?;
        let prev = now.log.last().and_then(plc::cid);
        let prev = prev.ok_or("the DID's last operation could not be read")?;
        let operation = plc::sign(&wanted.operation(Some(&prev)), &key)
            .ok_or("the operation could not be signed")?;
        // Of two for the same place only one can land, and which is not for this to say.
        let is_other = |kept| plc::cid(&kept) != plc::cid(&operation);
        if now.kept_by(Maker::PlcChange).is_some_and(is_other) {
            return Err(
                "another change of this identity is on its way. Do this again in some minutes"
                    .into(),
            );
        }
        Ok(Some(operation))
    })
}
