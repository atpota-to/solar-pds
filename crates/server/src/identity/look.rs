//! A look at an account's identity: whether the DID still says what this server goes by.

use super::activating::changing;
use super::same_address;
use super::settling::{Halt, Present, Settling, stays, told};
use solarpds_drisl::Value;
use solarpds_repo::plc;
use solarpds_store::{Chain, Error, Here, Known, Maker, Operation, Settled, Then};

/// What a look came to.
#[derive(Debug, Default)]
pub struct Look {
    /// What was on its way before, what became of it, and that in words. If it stays, the
    /// words say what to do.
    pub settled: Option<(Maker, Settled, String)>,
    /// What somebody has to see to, in one line, if there is anything. The store has it as
    /// well.
    pub found: Option<String>,
}

/// What is said of a DID that somebody else changed begins with the DID and this.
const UNKNOWN: &str = " was changed by an operation that this store knows nothing of";

/// What is said of a DID that names another address begins with the DID and this.
const NAMES_IT_AS: &str = " names this server as ";

/// Is in what is said of a DID that somebody else changed if its rotation keys are others.
const KEYS_TOO: &str = ", and it has other rotation keys than before";

/// What is said if the DID was changed by an operation that this store knows nothing of. It
/// may have been sent from here all the same, and let go of. `keys` are the rotation keys that
/// it was to have and those that it has, if they are others: they are named, so that what is
/// changed later does not read as what was found before.
fn by_others(did: &str, keys: Option<(&[String], &[String])>) -> String {
    let (keys, or_else) = match keys {
        Some((was, is)) => {
            let mut told = KEYS_TOO.to_owned();
            for (what, some, others) in [(" (came:", is, was), (" (went:", was, is)] {
                let mut before = what;
                for key in some.iter().filter(|key| !others.contains(key)) {
                    told.push_str(before);
                    told.push(' ');
                    told.push_str(&solarpds_fetch::printable(key.as_bytes(), 200));
                    before = ",";
                }
                if before != what {
                    told.push(')');
                }
            }
            (told, ": solarpds recover")
        }
        // There is nothing to have back, and whoever did it can do it again.
        None => (
            String::new(),
            ", somebody has one of its keys: solarpds plc change --new-keys",
        ),
    };
    format!(
        "{did}{UNKNOWN}{keys}. `solarpds plc look` shows what it is now. If that was not you{or_else}"
    )
}

/// Whether [`changed_by_others`] said that the rotation keys are others.
pub fn has_other_keys(found: &str) -> bool {
    found.contains(KEYS_TOO)
}

/// Whether this could be the operation that took `kept` back, by what it says: what was so
/// before. `prev` is the one before it. Where `kept` was to undo others, those are gone, and
/// what is known of the last of them has to do.
fn says_what_was(kept: &Operation, op: &Value, prev: Option<&Value>) -> bool {
    let (Ok(state), Some(last)) = (plc::state_of(op), kept.followed.links().last()) else {
        return false;
    };
    if last.cid == *kept.signed.prev() {
        return prev.is_some_and(|prev| plc::state_of(prev).as_ref() == Ok(&state));
    }
    let was = &kept.followed;
    (
        state.pds(),
        state.signing_key(),
        state.rotation_keys.as_slice(),
    ) == (was.server(), was.signing_key(), was.rotation_keys())
}

/// Whether anything is in the DID's operations that was not in `before` and is not of the one
/// that was on its way: that one, or the one that took it back, which stands in the same place.
fn is_by_others(now: &Present, before: &Chain, kept: Option<&Operation>) -> bool {
    let mut is_after = false;
    let mut said: Option<&Value> = None;
    now.seen
        .chain
        .links()
        .iter()
        .zip(&now.log)
        .any(|(link, op)| {
            let is_ours = kept.is_some_and(|kept| {
                link.cid == *kept.signed.cid()
                    || is_after
                        && link.place == kept.signed.place()
                        && says_what_was(kept, op, said)
            });
            is_after = kept.is_some_and(|kept| link.cid == *kept.signed.prev());
            said = Some(op);
            !is_ours && !before.links().contains(link)
        })
}

/// What somebody has to see to, the worst first. `address` is this server's.
pub fn finding(
    now: &Present,
    known: &Known,
    kept: Option<&Operation>,
    address: &str,
) -> Option<String> {
    let did = now.before.did.as_str();
    let server = now.seen.chain.server();
    let is_address = server.is_some_and(|server| same_address(server, address));
    let server = solarpds_fetch::printable(server.unwrap_or("no server").as_bytes(), 200);
    let is_active = now.before.account == Here::Active;
    if now.before.account == Here::No {
        return is_address.then(|| {
            format!("{did} names this server, and its account was deleted here: solarpds recover")
        });
    }
    if now.before.signing.is_none() {
        return is_address.then(|| {
            format!(
                "{did} names this server, which has no key for it, so nothing can be written to it \
                 anywhere: solarpds recover"
            )
        });
    }
    if now.is_ended() && is_active {
        return Some(format!(
            "{did} has been ended. If that was not you, a key above the one that did it can undo it \
             for 72 hours: solarpds recover"
        ));
    }
    // One of our own that has landed, and cannot be settled while writes are closed.
    let is_ours = |kept: &Operation| {
        let last = now.seen.chain.links().last();
        last.is_some_and(|last| last.cid == *kept.signed.cid())
    };
    if now.before.operation.as_deref().is_some_and(is_ours) {
        return None;
    }
    if !now.before.is_named_by(&now.seen) {
        // One that left is as it should be.
        return is_active.then(|| {
            format!(
                "{did} names another key than the one here, at {server}, so nothing can be written to \
                 it here. If you moved it: solarpds deactivate. If not: solarpds recover"
            )
        });
    }
    // Something that is on its way has it so, and is told of by itself.
    let is_out = now.before.operation.as_ref();
    if !is_active && is_out.is_none_or(|kept| kept.maker.then() == Then::Change) {
        return Some(format!(
            "{did} names this server, where its account is not active. If this store was put back to \
             a copy from before it came here, the same move as then brings what is missing. If not: \
             solarpds activate"
        ));
    }
    let changed = changed_by_others(now, known, kept);
    if is_address || address.is_empty() {
        return changed;
    }
    let moved = format!(
        "{did}{NAMES_IT_AS}{server}, and here it is {address}: {}",
        changing(did, "--hostname")
    );
    // Whoever has changed something may have changed the address too, and then to change that
    // back is not all that helps.
    Some(changed.map_or_else(|| moved.clone(), |changed| format!("{changed}. {moved}")))
}

/// What somebody has to see to if a DID was changed by an operation that this store knows
/// nothing of, as far as it knew the DID before. That is so until the DID changes again:
/// nobody is there to see what each look finds. That it has other rotation keys than it is to
/// have is so for an account that is active here until somebody has said that these are right
/// ([`Store::keys_are_right`](solarpds_store::Store::keys_are_right)).
pub fn changed_by_others(now: &Present, known: &Known, kept: Option<&Operation>) -> Option<String> {
    let did = &now.before.did;
    let (known_as, is) = (known.chain.as_ref()?, &now.seen.chain);
    let is_active = now.before.account == Here::Active;
    let are_wanted = |keys: &[String]| keys.is_empty() || keys == is.rotation_keys();
    // Of one that has landed and is not settled yet the store does not know it.
    let has_other_keys = !are_wanted(&known.keys)
        && !kept.is_some_and(|kept| are_wanted(&kept.signed.state().rotation_keys));
    let told = |has_other_keys: bool| {
        by_others(
            did,
            has_other_keys.then_some((known.keys.as_slice(), is.rotation_keys())),
        )
    };
    if has_other_keys && is_active {
        return Some(told(true));
    }
    if known_as == is {
        let found = known.found.as_ref()?;
        // Without what [`finding`] puts behind it, which is found anew.
        let moved = [". ", did, NAMES_IT_AS].concat();
        let found = found.split_once(&moved).map_or(found.as_str(), |it| it.0);
        let is_it = found.starts_with(&[did, UNKNOWN].concat());
        return is_it.then(|| found.to_owned());
    }
    // An account that has come from elsewhere: a tool or its old server had that done, and what
    // was done to the DID while it was there is nothing that this store was to know.
    if !is_active && known_as.server() != is.server() && known_as.signing_key() != is.signing_key()
    {
        return None;
    }
    is_by_others(now, known_as, kept).then(|| told(has_other_keys))
}

/// What the command that made an operation would have said is left to do, had it not been cut
/// off before it knew that this landed. Run again, it finds nothing to do by itself.
fn left_by(kept: &Operation) -> &'static str {
    match kept.maker {
        Maker::MoveOut | Maker::MoveIn => {
            ". If that command did not come to its end, run it again: there is a step left at the \
             other server"
        }
        _ if kept.new_key.is_some() => {
            ". The account has new keys: restart the server, which goes by the old secrets for its \
             sessions until then, and make a copy of the store, since none from before can bring \
             the account back"
        }
        _ => "",
    }
}

impl Settling<'_> {
    /// Refuses to go on with what somebody has `agreed` to if somebody else has changed the DID
    /// since, and writes that down, so that whoever does the same again is told and asked. What
    /// was on its way by then is nobody else's.
    pub fn is_as_agreed(&self, agreed: &Present, now: &Present) -> Result<(), String> {
        let did = &now.before.did;
        let kept = agreed.before.operation.as_deref();
        if !is_by_others(now, &agreed.seen.chain, kept) {
            return Ok(());
        }
        // Nor is what another command here did meanwhile: the store knows that, and has nothing to
        // say of it. One that asks nothing may have gone over somebody else's key by that, so the
        // keys have to be those that the owner chose. If something was on its way the store knows
        // it from this very run, which settled that.
        let known = self.place.store().known(did).map_err(|e| e.to_string())?;
        let is_known = known.chain.as_ref() == Some(&now.seen.chain)
            && known.found.is_none()
            && changed_by_others(now, &known, None).is_none();
        if is_known && kept.is_none() {
            return Ok(());
        }
        let noted = self.note_others(now, &agreed.seen.chain, kept);
        noted.map_err(|e| e.to_string())?;
        Err(format!(
            "{did} was changed by somebody else at this moment. Nothing more was sent: run this \
             again"
        ))
    }

    /// Writes down that somebody else changed the DID since it `was` so, if they did, and gives
    /// that: what was read is known from then on, and no look finds it any more. `kept` is what
    /// was on its way.
    pub(super) fn note_others(
        &self,
        now: &Present,
        was: &Chain,
        kept: Option<&Operation>,
    ) -> Result<Option<String>, Halt> {
        self.place.write(&mut |store| {
            let known = Known {
                chain: Some(was.clone()),
                ..store.known(&now.before.did)?
            };
            let found = changed_by_others(now, &known, kept);
            if found.is_some() {
                store.looked(&now.before, &now.seen, found.as_deref(), (self.now)())?;
            }
            Ok(found)
        })
    }

    /// Looks at the DID of an account: settles what is on its way, unless writes are closed,
    /// holds what the DID says against what there is here, and writes down what somebody has
    /// to see to. `address` is this server's, with its `https://`, or nothing where nobody
    /// knows that. Of an account that was deleted here it is asked whether its DID names
    /// this server.
    ///
    /// What is known of the DID after this decides whether the account takes writes. Only an
    /// answer counts: if the DID cannot be read, or the answer is older than one before,
    /// nothing is written down.
    pub fn look(&self, did: &str, address: &str) -> Result<Look, Halt> {
        let is_any = self.place.store().before(did)?.operation.is_some();
        let (mut look, mut noted) = (Look::default(), Ok(None));
        if is_any {
            match self.settle_knowing(did) {
                // They are opened after a look, and then it is settled.
                Err(Halt::Store(Error::WritesClosed)) => {}
                Err(why) => return Err(why),
                Ok((settled, mut now, known)) => {
                    let kept = now.before.operation.take();
                    look.settled = kept.as_ref().map(|kept| {
                        let mut told = told(did, kept, &settled, &now.seen);
                        if matches!(settled, Settled::Landed(_)) {
                            told.push_str(left_by(kept));
                        }
                        (kept.maker, settled, told)
                    });
                    // What was read for that is known from here on. What somebody else had done
                    // by then is written down now, and the next answer finds that.
                    if let Some(was) = &known.chain {
                        now.before = self.place.store().before(did)?;
                        noted = self.note_others(&now, was, kept.as_deref());
                    }
                }
            }
        }
        let look_again = &mut |now: &Present| {
            look.found = self.place.write(&mut |store| {
                // What a command, or somebody at a page, has done meanwhile is known by now.
                let (known, kept) = (store.known(did)?, now.before.operation.as_deref());
                let found = finding(now, &known, kept, address);
                store.looked(&now.before, &now.seen, found.as_deref(), (self.now)())?;
                Ok(found)
            })?;
            Ok(())
        };
        let looked = noted.and_then(|_| self.acting(did, look_again));
        if looked.is_err()
            && let Some((_, settled, told)) = &look.settled
            && !stays(settled)
        {
            // The store has nothing of it any more, so no other look can say it.
            (self.say)(told);
        }
        looked.map(|_| look)
    }
}
