//! What a DID is to say once its account has gone through a door, by what a tool asks for.
//!
//! Whoever holds a signed operation has the account, so none is signed that somebody else
//! wrote. A request is a wish: it gives the new server's keys, and the handle. The rest is
//! what the DID says now and what the owner said of the door. A wish that goes beyond that is
//! refused, with the command that does it at the machine, and nothing of it is passed over in
//! silence that the tool, or the server it speaks for, would count on.

use crate::identity::{Part, SPACES_METHOD, same_address};
use solarpds_drisl::{Map, Value};
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{self, PDS_KIND, PDS_SERVICE, State};
use solarpds_store::{Destination, Terms};
use solarpds_syntax::Handle;

/// The most rotation keys that a request adds.
const MOST_NEW: usize = 3;

/// The most that a DID has. The directory takes no more.
const MOST_KEYS: usize = 5;

/// What the body of a request says of the DID. Whatever it leaves out it says nothing of.
pub(super) fn of(body: Value) -> Result<State, String> {
    let Value::Map(mut fields) = body else {
        return Err("the body must be a JSON object".into());
    };
    let nothing = [
        ("rotationKeys", Value::Array(Vec::new())),
        ("alsoKnownAs", Value::Array(Vec::new())),
        ("verificationMethods", Value::Map(Map::new())),
        ("services", Value::Map(Map::new())),
    ];
    for (name, nothing) in nothing {
        if matches!(fields.get(name), None | Some(Value::Null)) {
            fields.insert(name.into(), nothing);
        }
    }
    plc::state_of(&Value::Map(fields)).map_err(|e| e.to_string())
}

/// What a wish is held against.
pub(super) struct Leaving<'a> {
    /// The server that the DID names now.
    pub from: Option<&'a str>,
    /// Where the door leads.
    pub to: &'a Destination,
    /// What the owner said of the door.
    pub terms: &'a Terms,
    /// Every key that this server has for the account or signs operations with, as
    /// `did:key`s. None of them goes along.
    pub ours: Vec<String>,
}

/// The new server's part in what is asked for, with nothing in it of this one.
#[derive(Debug)]
pub(super) struct Theirs {
    /// Its address, as it is written there.
    address: String,
    signing: PublicKey,
    spaces: Option<PublicKey>,
    /// The handle, if it is to be another than now.
    handle: Option<String>,
}

impl Theirs {
    /// This part with these rotation keys.
    pub fn with<'a>(&'a self, rotation: &'a [String]) -> Part<'a> {
        Part {
            address: &self.address,
            signing: &self.signing,
            spaces: self.spaces.as_ref(),
            rotation,
            handle: self.handle.as_deref(),
        }
    }
}

/// What somebody else wrote, for a sentence of ours.
fn shown(text: &str) -> String {
    solarpds_fetch::printable(text.as_bytes(), 200)
}

/// A key that a request names.
fn key(text: &str) -> Result<PublicKey, String> {
    PublicKey::from_did_key(text).map_err(|_| {
        format!(
            "the request names {}, which is no key that is known here",
            shown(text)
        )
    })
}

impl Leaving<'_> {
    /// The new server's part, if the wish is for the server that the door leads to, and by
    /// the handle that the door is for.
    pub fn theirs(&self, wish: &State) -> Result<Theirs, String> {
        let to = &self.to.in_did;
        let mut services = wish.services.iter();
        let address = match services.find(|(name, _)| name == PDS_SERVICE) {
            None => to,
            Some((_, service)) if !same_address(&service.endpoint, to) => {
                return Err(self.another(&shown(&service.endpoint)));
            }
            Some((_, service)) if service.kind != PDS_KIND => {
                return Err(format!(
                    "the request names {to} as {}, and not as a server that has accounts",
                    shown(&service.kind)
                ));
            }
            Some((_, service)) => &service.endpoint,
        };
        let theirs = "the request does not name the key that the new server has for the account, \
                      as `atproto`: com.atproto.identity.getRecommendedDidCredentials there gives it";
        let signing = wish.signing_key().ok_or(theirs)?;
        if self.is_ours(signing) {
            return Err(theirs.into());
        }
        // The new server may know nothing of spaces, and a tool send what the DID had.
        let mut methods = wish.verification_methods.iter();
        let spaces = methods.find(|(name, key)| name == SPACES_METHOD && !self.is_ours(key));
        let asked = wish.handle().filter(|asked| Handle::new(asked).is_ok());
        let handle = match (self.terms.handle.as_deref(), asked) {
            (Some(handle), Some(asked)) if !handle.eq_ignore_ascii_case(asked) => {
                return Err(format!(
                    "this door is for {handle}: give the tool that one, or run `solarpds let-out \
                     ... --to {} --handle {asked}`",
                    self.to.address
                ));
            }
            (given, asked) => given.or(asked).map(str::to_ascii_lowercase),
        };
        Ok(Theirs {
            address: address.clone(),
            signing: key(signing)?,
            spaces: spaces.map(|(_, spaces)| key(spaces)).transpose()?,
            handle,
        })
    }

    fn is_ours(&self, key: &str) -> bool {
        self.ours.iter().any(|ours| ours == key)
    }

    /// The refusal of a wish for another address than the door leads to.
    fn another(&self, asked: &str) -> String {
        let is_here = |from| same_address(from, asked);
        if self.from.is_some_and(is_here) {
            return "the request leaves the account at this server. Whatever else is to change in \
                    its DID, such as a rotation key of your own, is done at the machine: `solarpds \
                    plc change ... --recovery-key`"
                .into();
        }
        let Destination {
            address, in_did, ..
        } = self.to;
        format!(
            "this door leads to {in_did}, and the request names {asked}. If that is another name \
             of the same server, `solarpds let-out ... --to {address} --address-in-did` is given \
             it. If it is another server, close this door and open one to that"
        )
    }

    /// The rotation keys that the DID is to have: those that it has, in their order, with the
    /// new ones of the wish in the place of ours.
    ///
    /// Whoever holds one can undo for 72 hours what one below it did, so nobody's is put
    /// above the owner's, nor left out without the owner's word.
    fn rotation(&self, now: &State, wish: &State) -> Result<Vec<String>, String> {
        let there = &now.rotation_keys;
        let mut new: Vec<String> = Vec::new();
        for asked in &wish.rotation_keys {
            if self.is_ours(asked) {
                return Err(format!(
                    "the request leaves {asked} in, which is this server's: that one does not go \
                     along"
                ));
            }
            key(asked)?;
            if !there.contains(asked) && !new.contains(asked) {
                new.push(asked.clone());
            }
        }
        if new.len() > MOST_NEW {
            return Err(format!(
                "the request adds {} rotation keys, and {MOST_NEW} at most are taken. Others are \
                 added at the machine before: `solarpds plc change ... --recovery-key`",
                new.len()
            ));
        }
        let place = there.iter().position(|key| self.is_ours(key));
        let place = place.ok_or("the DID lists no rotation key of this server's any more")?;
        let stays = |key: &&String| !self.is_ours(key) && !self.terms.drop_keys.contains(key);
        let (above, below) = there.split_at(place);
        let mut keys: Vec<String> = above.iter().filter(stays).cloned().collect();
        let above = keys.len();
        if above == 0 {
            return Err(
                "the DID has no rotation key above this server's any more, and nobody could take \
                 the account back: `solarpds plc change ... --recovery-key`"
                    .into(),
            );
        }
        keys.append(&mut new);
        keys.extend(below.iter().filter(stays).cloned());
        if keys.len() > MOST_KEYS {
            return Err(format!(
                "the DID would have {} rotation keys, and the directory takes {MOST_KEYS}: \
                 `solarpds let-out ... --to {} --drop-key` takes one out",
                keys.len(),
                self.to.address
            ));
        }
        // Its own order is good as well, if whoever stood above this server still stands
        // above all others. There are tools that hold what they get against what they asked.
        let mut asked: Vec<&String> = Vec::new();
        for key in &wish.rotation_keys {
            if !asked.contains(&key) {
                asked.push(key);
            }
        }
        let is_above = |key: &&String| keys.iter().take(above).any(|above| above == *key);
        if asked.len() == keys.len()
            && keys.iter().all(|key| asked.contains(&key))
            && asked.iter().take(above).all(is_above)
        {
            return Ok(asked.into_iter().cloned().collect());
        }
        Ok(keys)
    }

    /// What the DID is to say.
    pub fn state(&self, now: &State, wish: &State) -> Result<State, String> {
        let theirs = self.theirs(wish)?;
        let rotation = self.rotation(now, wish)?;
        let mut state = theirs.with(&rotation).put_in(now);
        // As the new server writes it, which may hold that against its own letter by letter.
        let mut services = state.services.iter_mut();
        if let Some((_, service)) = services.find(|(name, _)| name == PDS_SERVICE) {
            service.endpoint = theirs.address;
        }
        Ok(state)
    }
}
