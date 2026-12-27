//! The MAC by which a repo's own server answers for it.
//!
//! What someone wrote in a space is not signed by them, so that nobody can
//! prove to others what was said there. Whoever reads it from the writer's
//! server can still tell that it is the writer's: they ask for a MAC with a
//! key share, and only someone with the writer's `#atproto_kem` key can make
//! the one that belongs to it.
//!
//! A reader with a credential has to ask for one, on each of the four methods
//! that have it. An answer without one would be good for nothing, and whoever
//! forgot to ask learns it here and not when they come to check. The account
//! itself may ask or not.

use super::caller::Reader;
use super::{Call, Failure, Office};
use crate::respond::{Response, internal, named};
use solarpds_space::{KemKey, MacRequest, Profile};
use solarpds_store::Error;

/// A MAC that was asked for, with the key to make it.
///
/// Every request comes with a key share of its own, so the key is not kept:
/// it is worked out once and gone with the answer.
pub(crate) struct Mac {
    /// How it was asked for.
    request: MacRequest,
    /// Its key.
    key: [u8; 32],
}

/// It has a key in it, which is not to be written anywhere.
impl std::fmt::Debug for Mac {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mac").finish_non_exhaustive()
    }
}

/// The MAC a request asks for, over what `profile` says, or `None` if it asks
/// for none and need not.
///
/// It is to be asked once the reader is known and before their repo is looked
/// for, so that a request which asks for it wrongly is refused alike whether
/// there is one or not. The store has to be free: it is taken for the key and
/// let go for the sum, which takes as long as checking a signature.
pub(crate) fn mac(
    office: Office<'_>,
    call: &Call,
    reader: &Reader<'_>,
    profile: Profile,
) -> Result<Option<Mac>, Failure> {
    let refused = |why: String| named("InvalidSpaceMac", why);
    let asked = call.headers.accept_signature.as_deref().unwrap_or_default();
    let found = MacRequest::find(asked, profile).map_err(|why| refused(why.to_string()))?;
    let Some(request) = found else {
        return match reader {
            Reader::Account(_) => Ok(None),
            Reader::Syncer(_) => Err(refused(format!(
                "A MAC must be requested with tag \"{}\"",
                profile.header().to_ascii_lowercase()
            ))),
        };
    };
    let account = reader.account();
    let key = office.app().store().kem_key(account)?.ok_or_else(|| {
        refused(format!(
            "{} has no key for spaces yet, so this server cannot answer for what they wrote in \
             one. Whoever runs it can make that key with `solarpds spaces on`.",
            account.did
        ))
    })?;
    let key = KemKey::from_bytes(&key)
        .ok_or_else(|| internal(Error::Corrupt("a stored KEM key is not a P-256 key")))?;
    // A share that was read is a point on the curve.
    let key = key
        .export(&request.key_share)
        .ok_or_else(|| refused("The keyid of a MAC must be a P-256 key as a did:key.".into()))?;
    Ok(Some(Mac { request, key }))
}

impl Mac {
    /// Puts the MAC on an answer, over `covered`: the header of the commit or
    /// of the record the answer has, from the same look at the store.
    pub(crate) fn sign(&self, response: &mut Response, covered: String) {
        let made = self.request.answer(&self.key, covered);
        let (name, covered) = made.covered;
        response.headers.extend([
            (name, covered.into()),
            ("signature-input", made.signature_input.into()),
            ("signature", made.signature.into()),
        ]);
    }
}
