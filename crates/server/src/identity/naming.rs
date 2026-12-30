//! Another handle for an account that is here, as its owner asks for it on a page of this
//! server. For whoever is at the machine there is `solarpds plc change --handle`, which can
//! give several things at once and says yes to more.
//!
//! What is sent goes by [`Settling::carry_out`], as that command's does, so either goes on
//! with what the other has begun. Here nobody is asked anything, so whatever somebody would
//! have to say yes to is refused: a change that goes on top of one that somebody else made,
//! one that would undo that, and one in the place of another that is on its way.

use super::{
    End, Halt, Led, Names, Present, Settling, canonical, changed_by_others, is_at, is_below,
    key_of_ours, led, same_address, to_change, told, unended,
};
use crate::oauth::{Outside, Trouble, Wanted};
use crate::plc_directory::DEFAULT;
use solarpds_repo::plc;
use solarpds_store::{By, Error, Maker};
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
fn is_free(settling: &Settling<'_>, did: &str, handle: &str) -> Result<(), Halt> {
    let store = settling.place.store();
    let others = store.account_by_handle(handle)?;
    if others.is_some_and(|other| other.did != did) {
        return Err(Error::HandleTaken(handle.to_owned()).into());
    }
    for (whose, operation) in store.operations()? {
        let names = operation.as_ref().and_then(|op| op.signed.state().handle());
        if whose != did && names.is_some_and(|name| name.eq_ignore_ascii_case(handle)) {
            // That may be so for as long as nobody does anything about it.
            let closed_by = operation.as_ref().map_or("", |op| op.maker.closed_by());
            (settling.say)(&format!(
                "{did} asked for the handle {handle}, and an operation of {whose} that names it is \
                 still on its way. If nothing comes of that, `solarpds {closed_by}` with `--close` \
                 takes it back"
            ));
            return Err(Halt::Unfit(format!(
                "another account here has asked for {handle}, and the PLC directory has not taken \
                 that yet. Whoever runs this server can see in its log which one"
            )));
        }
    }
    Ok(())
}

/// An account with nothing on its way, for something that is asked for on a page: what
/// [`Settling::ready`] gives. A change of `plc change` or of a page that is on its way still
/// goes first: the directory may never have had it, and nobody else sends it again.
///
/// But not if it would undo what somebody else has done with the DID since: see
/// [`Settling::go_on_unasked`].
///
/// If what is on its way gives the account this very handle and stays there, that is the inner
/// error: it is what was asked for, and not in its way.
pub(crate) fn ready_after(
    settling: &Settling<'_>,
    did: &str,
    handle: Option<&str>,
) -> Result<Result<Box<Present>, String>, Halt> {
    // Somebody else may have done something since the answer that is remembered.
    settling.ask_anew();
    match settling.ready(did) {
        Err(Halt::Store(Error::OnItsWay(Maker::PlcChange))) => {}
        now => return now.map(Ok),
    }
    let kept = settling.place.store().before(did)?.operation;
    let names = kept.as_ref().and_then(|kept| kept.signed.state().handle());
    match settling.go_on_unasked(did)? {
        End::Stays(why) if handle.is_some() && names == handle => Ok(Err(why)),
        End::Stays(why) => Err(Halt::Unfit(format!(
            "what was asked for before is still on its way to the PLC directory and has to be over \
             first ({}). Do this again in a minute",
            unended(&why)
        ))),
        end => {
            if let End::Settled(ending) = end {
                let told = told(did, &ending.operation, &ending.settled, &ending.now.seen);
                (settling.say)(&told);
            }
            settling.ready(did).map(Ok)
        }
    }
}

/// Gives an account that is here this handle, by an operation that this server signs. That it
/// may have it is for [`may_be_named`]. `address` is this server's.
pub(crate) fn renamed(
    settling: &Settling<'_>,
    did: &str,
    handle: &str,
    address: &str,
) -> Result<End, Halt> {
    if !did.starts_with("did:plc:") {
        return Err(Halt::Unfit(
            "the handle of this account is in the document that you publish for its DID".into(),
        ));
    }
    let now = match ready_after(settling, did, Some(handle))? {
        Ok(now) => now,
        Err(why) => return Ok(End::Stays(why)),
    };
    let has_it = {
        let account = settling.place.store().account(did)?;
        let here = account.and_then(|account| account.handle);
        let there = now.state.as_ref().and_then(|state| state.handle());
        [here.as_deref(), there].map(|name| name == Some(handle)) == [true; 2]
    };
    // It is not in the way of an account that has it that another asks for it as well.
    if !has_it {
        is_free(settling, did, handle)?;
    }
    {
        let store = settling.place.store();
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
        // Asked again: others may have been waited for since.
        is_free(settling, did, handle).map_err(|e| e.to_string())?;
        let key = key_of_ours(&settling.place.store(), &state.rotation_keys);
        let key = key.map_err(|e| e.to_string())?;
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
