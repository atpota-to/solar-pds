//! `space:` scopes: what an app may do in atproto's spaces.
//!
//! A space is a set of records that only its members can read, such as a
//! group chat or a shared album. It has a type, which says what kind of thing
//! it is, an account that keeps it, and a key that tells it from the others
//! of that type the account keeps. A scope names spaces by those three, each
//! one value or `*` for any, and says what may be done in them:
//! `space:com.example.album?authority=*&collection=com.example.photo`.
//!
//! Two things it can leave open are not settled here. `self`, which is what
//! an authority left out means, is the account of whoever signed in, so it is
//! read as that account whenever a question is asked. And a scope that names
//! no collections means the ones its type declares, which are written into it
//! before anyone is asked to agree: see [`crate::space_type`]. Until they
//! are, it lets an app read and not write.

use super::{Action, Actions, Scope, Values, Written, is_did, is_nsid_or_any, tidy};
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use solarpds_syntax::{RecordKey, SpaceRef};

/// What a `space:` scope says of itself, each by its name. The first can
/// also be given after the colon. A permission set has the same names.
pub(crate) const NAMES: [&str; 6] = [
    "spaceType",
    "authority",
    "skey",
    "collection",
    "action",
    "manage",
];

/// How a scope says that an app may read what the account itself put in a
/// space.
const READ_OWN: &str = "read_self";
/// How it says that the app may read what everyone put there.
const READ: &str = "read";

/// What the names of the methods for spaces begin with.
const METHODS: [&str; 4] = [
    "com.atproto.space.",
    "com.atproto.memberspace.",
    "com.atproto.managedspace.",
    "com.atproto.personalspace.",
];

/// Whether this is the name of a method for spaces. Capitals make no
/// difference: another server may not mind them, and a name that is let
/// through for being unknown here must be one that is unknown there.
pub fn is_space_method(lxm: &str) -> bool {
    METHODS.iter().any(|start| {
        lxm.get(..start.len())
            .is_some_and(|there| there.eq_ignore_ascii_case(start))
    })
}

/// What may be done with a space itself: making one, changing its settings
/// and who is in it, and deleting it. A scope names these by the same three
/// words as what may be done with a record.
pub type ManageOp = Action;

/// A `space:` scope, read.
#[derive(Debug, Clone)]
pub struct SpaceScope<'a> {
    /// The type, an NSID, or `*` for every one.
    pub kind: Cow<'a, str>,
    /// The DID of the account that keeps the space, `self` for the one that
    /// signed in, or `*` for any.
    pub authority: Cow<'a, str>,
    /// The key, or `*` for every one.
    pub skey: Cow<'a, str>,
    /// The collections that may be written to, or `*` for every one. There
    /// may be none, and then nothing may be written.
    pub collections: Values<'a>,
    /// Whether it names reading what the account itself put there. That goes
    /// without saying where everything may be read, and can be said all the
    /// same.
    pub reads_own: bool,
    /// Whether everything in the space may be read.
    pub reads: bool,
    /// What may be done with the account's own records in the collections.
    pub writes: Actions,
    /// What may be done with the space itself.
    pub manages: Actions,
}

/// The space something is asked of, or for a list of spaces what it is a list
/// of, with `*` where that is not narrowed down. A list can have spaces with
/// any key in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceTarget<'a> {
    /// The type.
    pub kind: &'a str,
    /// The DID of the account that keeps it.
    pub authority: &'a str,
    /// The key.
    pub skey: &'a str,
}

impl<'a> SpaceTarget<'a> {
    /// What a list of spaces is of, by the type and the authority it is
    /// narrowed to.
    pub fn listed(kind: Option<&'a str>, authority: Option<&'a str>) -> SpaceTarget<'a> {
        SpaceTarget {
            kind: kind.unwrap_or("*"),
            authority: authority.unwrap_or("*"),
            skey: "*",
        }
    }
}

impl<'a> From<SpaceRef<'a>> for SpaceTarget<'a> {
    fn from(space: SpaceRef<'a>) -> SpaceTarget<'a> {
        SpaceTarget {
            kind: space.kind().as_str(),
            authority: space.authority().as_str(),
            skey: space.skey().as_str(),
        }
    }
}

/// What an app wants to do in a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceNeed<'a> {
    /// Read what everyone put there.
    Read,
    /// Read what the account itself put there, or that the space is there.
    ReadSelf,
    /// Do this to a record of the account's in this collection, or in any,
    /// which is `*`.
    Record(Action, &'a str),
    /// Do this to records of the account's in at least one collection, whichever
    /// that is: what an app has to be let do before it is told anything of which
    /// records there are.
    SomeRecords(Action),
    /// Do this with the space itself.
    Manage(ManageOp),
}

impl<'a> SpaceScope<'a> {
    /// Reads the parameters of a scope whose type is `kind` and whose names
    /// have been found to be [`NAMES`]. `None` if one value is not good.
    pub(super) fn read(kind: Values<'a>) -> Option<SpaceScope<'a>> {
        let named = |name| Values {
            after_colon: None,
            name,
            query: kind.query,
        };
        // At most one value, and what it is if there is none.
        let one = |values: Values<'a>, good: fn(&str) -> bool, left_out: Option<&'static str>| {
            match values.at_most_one().ok()? {
                Some(value) => good(&value).then_some(value),
                None => left_out.map(Cow::Borrowed),
            }
        };
        let mut scope = SpaceScope {
            kind: one(kind, is_nsid_or_any, None)?,
            authority: one(named("authority"), is_authority, Some("self"))?,
            skey: one(named("skey"), is_key, Some("*"))?,
            collections: named("collection"),
            reads_own: false,
            reads: false,
            writes: Actions::NONE,
            manages: Actions::NONE,
        };
        if !scope.collections.iter().all(|name| is_nsid_or_any(&name)) {
            return None;
        }
        let mut says_what = false;
        for name in named("action").iter() {
            says_what = true;
            match &*name {
                READ_OWN => scope.reads_own = true,
                READ => scope.reads = true,
                name => scope.writes = scope.writes.and(name)?,
            }
        }
        if !says_what {
            scope.reads = true;
            scope.writes = Actions::ALL;
        }
        for name in named("manage").iter() {
            scope.manages = scope.manages.and(&name)?;
        }
        Some(scope)
    }

    /// The type whose declared collections have to be written into this scope
    /// before it says what it gives: it lets an app write, does not say to
    /// which collections, and is for one type.
    pub fn undeclared(&self) -> Option<&str> {
        let open = self.writes != Actions::NONE && self.collections.iter().next().is_none();
        (open && self.kind != "*").then_some(&*self.kind)
    }

    /// Whether it gives an app anything. One that lets it write, and names no
    /// collection to write to, does not.
    pub fn gives(&self) -> bool {
        self.reads || self.reads_own || self.manages != Actions::NONE || self.gives_writing()
    }

    /// Whether it lets an app write anything.
    pub(super) fn gives_writing(&self) -> bool {
        self.writes != Actions::NONE && self.collections.iter().next().is_some()
    }

    /// The scope in its normal form with these collections and no others.
    pub(crate) fn with(&self, mut collections: Vec<Cow<'_, str>>) -> String {
        tidy(&mut collections);
        let mut out = Written::new("space");
        out.after_colon(&self.kind);
        if self.authority != "self" {
            out.param("authority", &self.authority);
        }
        if self.skey != "*" {
            out.param("skey", &self.skey);
        }
        for collection in &collections {
            out.param("collection", collection);
        }
        if self.reads_own || !self.reads || self.writes != Actions::ALL {
            for (said, name) in [(self.reads_own, READ_OWN), (self.reads, READ)] {
                if said {
                    out.param("action", name);
                }
            }
            out.actions("action", self.writes);
        }
        out.actions("manage", self.manages);
        out.text
    }

    /// The scope in its normal form.
    pub(super) fn canonical(&self) -> String {
        self.with(self.collections.iter().collect())
    }

    /// Whether it lets an app that `account` signed in to do this there. One
    /// scope has to answer the whole question: two that each allow half of it
    /// do not allow it.
    pub(super) fn allows(
        &self,
        account: &str,
        space: SpaceTarget<'_>,
        need: SpaceNeed<'_>,
    ) -> bool {
        let is = |given: &str, wanted: &str| given == "*" || given == wanted;
        let authority = match &*self.authority {
            "self" => account,
            other => other,
        };
        is(&self.kind, space.kind)
            && is(authority, space.authority)
            && is(&self.skey, space.skey)
            && match need {
                SpaceNeed::Read => self.reads,
                SpaceNeed::ReadSelf => self.reads || self.reads_own,
                SpaceNeed::Record(action, collection) => {
                    self.writes.has(action) && self.collections.cover(collection)
                }
                SpaceNeed::SomeRecords(action) => {
                    self.writes.has(action) && self.collections.iter().next().is_some()
                }
                SpaceNeed::Manage(op) => self.manages.has(op),
            }
    }
}

/// The scope with these parameters in its normal form, or `None` if they do
/// not make one. A permission set gives them apart, and what is good in it is
/// what is good in a scope.
pub(crate) fn space_scope(parameters: &[(&str, &str)]) -> Option<String> {
    let mut written = Written::new("space");
    for (name, value) in parameters {
        written.param(name, value);
    }
    match Scope::parse(&written.text) {
        Scope::Space(space) => Some(space.canonical()),
        _ => None,
    }
}

/// Whether this can keep a space, or stands for whoever does.
///
/// The reference takes a DID of any kind. This takes the two that an account
/// can have, written as an account's is: no space can be kept by another, so
/// a scope for one would be a line on the page about something that is not
/// there.
fn is_authority(text: &str) -> bool {
    text == "*" || text == "self" || is_did(text)
}

/// Whether this is the key of a space, which is written as a record's is, or
/// `*` for every one.
fn is_key(text: &str) -> bool {
    text == "*" || RecordKey::new(text).is_ok()
}

/// The scope that would have allowed this. Like the reference's it is the
/// narrowest: one that is only needed to manage a space also lets an app read
/// what the account put there, since a scope cannot say that it lets an app
/// read nothing. Where any collection would do it is the one for all of them,
/// which is also enough for whatever there turns out to be.
pub fn needed_space<'a>(space: impl Into<SpaceTarget<'a>>, need: SpaceNeed<'_>) -> String {
    let space = space.into();
    let mut scope = SpaceScope {
        kind: space.kind.into(),
        authority: space.authority.into(),
        skey: space.skey.into(),
        collections: Values {
            after_colon: None,
            name: "collection",
            query: "",
        },
        reads_own: false,
        reads: false,
        writes: Actions::NONE,
        manages: Actions::NONE,
    };
    let mut collections = Vec::new();
    match need {
        SpaceNeed::Read => scope.reads = true,
        SpaceNeed::ReadSelf => scope.reads_own = true,
        SpaceNeed::Record(action, collection) => {
            scope.writes = Actions::only(action);
            collections.push(Cow::Borrowed(collection));
        }
        SpaceNeed::SomeRecords(action) => {
            scope.writes = Actions::only(action);
            collections.push(Cow::Borrowed("*"));
        }
        SpaceNeed::Manage(op) => {
            scope.reads_own = true;
            scope.manages = Actions::only(op);
        }
    }
    scope.with(collections)
}
