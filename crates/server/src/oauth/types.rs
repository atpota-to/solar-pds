//! The declarations of types of space, which say what an app that asks to
//! write in spaces of a type would write there.
//!
//! A declaration is a lexicon document in its publisher's repo. It is found
//! by its name and proven to be its publisher's as a permission set is, by
//! the same requests and under the same rules, which are in
//! [`super::sets`].
//!
//! It is read when an app asks, and what it lists is written into what the
//! app is given. So the page can say it, and what the publisher lists later
//! changes nothing for an app that was let in before.

use super::outside::{Cache, Errand, Missing, Trouble};
use super::sets::published;
use solarpds_oauth::space_type::{SpaceType, TypeError};
use std::sync::Arc;

/// The declarations read lately, or why they could not be.
pub(super) type Types = Cache<SpaceType, Trouble>;

/// What is wrong with a type's document.
fn unfit(why: TypeError) -> &'static str {
    match why {
        TypeError::WrongDocument => "its record is not its document",
        TypeError::NotAType => "it is not a type of space",
        TypeError::TooLong => "it lists too much",
    }
}

/// Finds the type called `nsid`, from memory or from where it is kept.
pub(super) fn find(errand: &mut Errand<'_>, nsid: &str) -> Result<Arc<SpaceType>, Missing> {
    let types = &errand.memory().types;
    let read = |document: &_| SpaceType::read(nsid, document).map_err(unfit);
    published(errand, types, nsid, read, SpaceType::size)
}
