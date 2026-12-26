//! Scopes: how they are written, and what each allows.
//!
//! A scope is one word, such as `repo:app.bsky.feed.post?action=create`: a
//! kind of thing, which one, and what may be done with it. An app asks for a
//! list of them with one space between each, and what it is given is
//! written the same way.
//!
//! - [`check_list`] says whether a list is fit to be read at all, and
//!   [`Scope::parse`] reads each word of it.
//! - [`grant`] writes the list an app is given out of what it asked for.
//! - [`Permissions`] answers whether a list allows something, and the
//!   `needed` functions name the scope that would have.
//! - [`words`] says what a list means to the person who has to decide.
//!
//! A scope is understood whole or not at all: one unknown name or bad value
//! in it and it is [`Scope::Unknown`], which allows nothing. Half of what a
//! scope says could allow more than the whole does.
//!
//! What each scope means follows `@atproto/oauth-scopes` 0.6.0, the library
//! of the reference implementation, and its answers are the test vectors.
//! The server has nothing yet that `account:` and `identity:` would allow.
//! Those are here so that every answer of the reference's can be held against
//! this one's.
//! Where this differs, `tests/scopes.rs` lists the case with its reason.

mod space;
pub mod words;

pub use space::{ManageOp, SpaceNeed, SpaceScope, SpaceTarget, is_space_method, needed_space};
pub(crate) use space::{NAMES as SPACE_NAMES, space_scope};

use crate::include::{Include, sets_asked};
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_http::pairs;
use solarpds_syntax::{Handle, Nsid};

/// The longest list of scopes an app may ask for, in bytes. The longest seen
/// from a real app is 3,169.
pub const MAX_LIST_LEN: usize = 8 * 1024;
/// The most scopes in such a list. The most seen from a real app is 35.
pub const MAX_LIST_SCOPES: usize = 100;
/// The longest list an app is given, in bytes, with its permission sets
/// written out. The longest set seen comes to 6,421.
pub const MAX_GRANTED_LEN: usize = 32 * 1024;

/// Why a list of scopes was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListError {
    /// It is empty, has a character no scope can have, or has something
    /// other than one space between two scopes.
    Malformed,
    /// It is too long, or has too many scopes in it, or too many permission
    /// sets.
    TooLong,
}

impl fmt::Display for ListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ListError::Malformed => "the scope is not a list of scopes with one space between each",
            ListError::TooLong => "the scope asks for more than this server takes in one list",
        })
    }
}

impl core::error::Error for ListError {}

/// Checks that a list from outside is written as RFC 6749 says and is not
/// longer than this server takes. What the scopes in it mean is not looked
/// at: an app may well ask for some this server does not know.
pub fn check_list(list: &str) -> Result<(), ListError> {
    if list.len() > MAX_LIST_LEN || list.split(' ').count() > MAX_LIST_SCOPES {
        return Err(ListError::TooLong);
    }
    let written_well = |scope: &str| {
        !scope.is_empty()
            && scope
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
    };
    if list.split(' ').all(written_well) {
        Ok(())
    } else {
        Err(ListError::Malformed)
    }
}

/// What may be done with a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Making one that was not there.
    Create,
    /// Changing one.
    Update,
    /// Deleting one.
    Delete,
}

impl Action {
    /// Every action, in the order they are written.
    const ALL: [Action; 3] = [Action::Create, Action::Update, Action::Delete];

    /// How a scope names it.
    fn name(self) -> &'static str {
        match self {
            Action::Create => "create",
            Action::Update => "update",
            Action::Delete => "delete",
        }
    }
}

/// Which of the three actions a scope allows, a bit for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actions(u8);

impl Actions {
    /// All three, which is what a scope that names none allows.
    pub(crate) const ALL: Actions = Actions(7);
    /// None of them.
    pub(crate) const NONE: Actions = Actions(0);

    /// Whether `action` is one of these.
    pub fn has(self, action: Action) -> bool {
        self.0 & (1 << action as u8) != 0
    }

    /// One of them alone.
    fn only(action: Action) -> Actions {
        Actions(1 << action as u8)
    }

    /// These and one more, by the name a scope gives it. `None` if there is
    /// no such action.
    pub(crate) fn and(self, name: &str) -> Option<Actions> {
        let action = Action::ALL.into_iter().find(|a| a.name() == name)?;
        Some(Actions(self.0 | 1 << action as u8))
    }
}

/// The part of an account that an `account:` scope is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountAttr {
    /// Its email address.
    Email,
    /// Its records as a whole.
    Repo,
    /// Whether it is active.
    Status,
}

/// How far an `account:` scope goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountAction {
    /// Seeing it.
    Read,
    /// Seeing it and changing it.
    Manage,
}

/// The part of an identity that an `identity:` scope is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityAttr {
    /// The handle.
    Handle,
    /// Everything: the handle, the keys, and the server the account is on.
    All,
}

/// The values a scope gives one of its parameters, kept as they were
/// written and read again each time. A server asks what a list allows at
/// every request, and this way it builds nothing to find out.
#[derive(Debug, Clone, Copy)]
pub struct Values<'a> {
    /// The value after the colon, if the parameter is given there.
    after_colon: Option<&'a str>,
    /// The parameter's name, for when it is given after the `?`.
    name: &'static str,
    /// Everything after the `?`.
    query: &'a str,
}

impl<'a> Values<'a> {
    /// Each value, decoded, in the order given.
    pub fn iter(&self) -> impl Iterator<Item = Cow<'a, str>> + use<'a> {
        let name = self.name;
        self.after_colon
            .and_then(unescape)
            .into_iter()
            .chain(pairs(self.query).filter_map(move |pair| {
                let (key, value) = pair.ok()?;
                (key == name).then_some(value)
            }))
    }

    /// Whether one value is `*`, which stands for all, or `wanted` itself.
    fn cover(&self, wanted: &str) -> bool {
        self.iter().any(|value| value == "*" || value == wanted)
    }

    /// Whether there is at least one value and every one is `good`.
    fn all(&self, good: fn(&str) -> bool) -> bool {
        self.iter().next().is_some() && self.iter().all(|value| good(&value))
    }

    /// The value of a parameter that is given at most once: `Err` if it is
    /// given twice, even with the same value.
    fn at_most_one(&self) -> Result<Option<Cow<'a, str>>, ()> {
        let mut values = self.iter();
        let value = values.next();
        if values.next().is_some() {
            return Err(());
        }
        Ok(value)
    }
}

/// One scope, read. The lists in it are the ones the scope was written
/// with, checked.
#[derive(Debug, Clone)]
pub enum Scope<'a> {
    /// `atproto`: this is a sign-in to an atproto account. Every app has to
    /// ask for it, and by itself it only says which account.
    Atproto,
    /// `transition:generic`: about what an app password allows.
    Generic,
    /// `transition:email`: seeing the account's email address.
    Email,
    /// `transition:chat.bsky`: private messages on Bluesky.
    Chat,
    /// `repo:`: writing records.
    Repo {
        /// The collections, or `*` for every one.
        collections: Values<'a>,
        /// What may be done in them.
        actions: Actions,
    },
    /// `rpc:`: calling another service as the account.
    Rpc {
        /// The methods, or `*` for every one.
        methods: Values<'a>,
        /// The service, as `did#service`, or `*` for any. Never `*` when
        /// the methods are too.
        aud: Cow<'a, str>,
    },
    /// `blob:`: uploading files.
    Blob {
        /// The media types, with `*` for a whole class or for all.
        types: Values<'a>,
    },
    /// `account:`: the account itself.
    Account {
        /// Which part of it.
        attr: AccountAttr,
        /// How far it goes.
        action: AccountAction,
    },
    /// `identity:`: who the account is on the network.
    Identity(IdentityAttr),
    /// `space:`: reading, writing and managing spaces.
    Space(SpaceScope<'a>),
    /// `include:`: a permission set published by someone else, which allows
    /// nothing until it is written out as what it stands for.
    Include(Include<'a>),
    /// Anything else, or one of the above written wrongly, as it was
    /// written. It allows nothing.
    Unknown(&'a str),
}

impl<'a> Scope<'a> {
    /// Reads one scope. What cannot be read is [`Scope::Unknown`], since an
    /// app that asks for something this server does not have is not refused
    /// for it.
    pub fn parse(text: &'a str) -> Scope<'a> {
        match text {
            "atproto" => Scope::Atproto,
            "transition:generic" => Scope::Generic,
            "transition:email" => Scope::Email,
            "transition:chat.bsky" => Scope::Chat,
            _ => Self::parse_parts(text).unwrap_or(Scope::Unknown(text)),
        }
    }

    /// Reads a scope written `kind:value?name=value&name=value`.
    fn parse_parts(text: &'a str) -> Option<Scope<'a>> {
        let (start, query) = text.split_once('?').unwrap_or((text, ""));
        let (kind, after_colon) = match start.split_once(':') {
            Some((kind, value)) => (kind, Some(value)),
            None => (start, None),
        };
        // The parameters each kind has. The first is the one that can also
        // be given after the colon.
        let names: &[&'static str] = match kind {
            "repo" => &["collection", "action"],
            "rpc" => &["lxm", "aud"],
            "blob" => &["accept"],
            "account" => &["attr", "action"],
            "identity" => &["attr"],
            "space" => &space::NAMES,
            "include" => &["nsid", "aud"],
            _ => return None,
        };
        let first = *names.first()?;
        for pair in pairs(query) {
            let (name, _) = pair.ok()?;
            if !names.contains(&&*name) || (name == first && after_colon.is_some()) {
                return None;
            }
        }
        let main = Values {
            after_colon,
            name: first,
            query,
        };
        let other = Values {
            after_colon: None,
            name: names.get(1).copied().unwrap_or_default(),
            query,
        };
        match kind {
            "repo" => {
                let mut actions = Actions::NONE;
                for name in other.iter() {
                    actions = actions.and(&name)?;
                }
                if actions == Actions::NONE {
                    actions = Actions::ALL;
                }
                main.all(is_nsid_or_any).then_some(Scope::Repo {
                    collections: main,
                    actions,
                })
            }
            "rpc" => {
                let aud = other.at_most_one().ok()??;
                let good = if aud == "*" {
                    // Any method of any service would be everything there
                    // is, and no scope can ask for that.
                    main.all(is_nsid)
                } else {
                    main.all(is_nsid_or_any) && is_service(&aud)
                };
                good.then_some(Scope::Rpc { methods: main, aud })
            }
            "blob" => main.all(is_accept).then_some(Scope::Blob { types: main }),
            "account" => {
                let attr = match &*main.at_most_one().ok()?? {
                    "email" => AccountAttr::Email,
                    "repo" => AccountAttr::Repo,
                    "status" => AccountAttr::Status,
                    _ => return None,
                };
                let mut action = AccountAction::Read;
                for name in other.iter() {
                    match &*name {
                        "read" => {}
                        "manage" => action = AccountAction::Manage,
                        _ => return None,
                    }
                }
                Some(Scope::Account { attr, action })
            }
            "identity" => match &*main.at_most_one().ok()?? {
                "handle" => Some(Scope::Identity(IdentityAttr::Handle)),
                "*" => Some(Scope::Identity(IdentityAttr::All)),
                _ => None,
            },
            "space" => SpaceScope::read(main).map(Scope::Space),
            _ => {
                let nsid = main.at_most_one().ok()??;
                let aud = other.at_most_one().ok()?;
                (is_nsid(&nsid) && aud.as_deref().is_none_or(is_service))
                    .then_some(Scope::Include(Include { nsid, aud }))
            }
        }
    }

    /// The scope in its one normal form: lists sorted and with nothing in
    /// them twice, what goes without saying left out. Two scopes that allow
    /// the same thing in the same way are the same text, and reading that
    /// text gives a scope that allows what this one does.
    ///
    /// It is the reference's form, but where that reads back as another scope
    /// or as none, or can write one thing in two ways. An unknown scope is
    /// given back as it was written.
    pub fn canonical(&self) -> String {
        match self {
            Scope::Atproto => "atproto".into(),
            Scope::Generic => "transition:generic".into(),
            Scope::Email => "transition:email".into(),
            Scope::Chat => "transition:chat.bsky".into(),
            Scope::Repo {
                collections,
                actions,
            } => repo_scope(collections.iter().collect(), *actions),
            Scope::Rpc { methods, aud } => rpc_scope(methods.iter().collect(), Some(aud)),
            Scope::Blob { types } => {
                let types = types.iter().map(|t| t.to_ascii_lowercase()).collect();
                blob_scope(types)
            }
            Scope::Account { attr, action } => needed_account(*attr, *action),
            Scope::Identity(attr) => needed_identity(*attr),
            Scope::Space(space) => space.canonical(),
            Scope::Include(include) => {
                let mut out = Written::new("include");
                out.after_colon(&include.nsid);
                if let Some(aud) = &include.aud {
                    out.param("aud", aud);
                }
                out.text
            }
            Scope::Unknown(text) => (*text).into(),
        }
    }
}

/// Undoes the percent encoding of the value after a colon. There, unlike
/// after a `?`, a `+` is a plus: `blob:image/svg+xml`. `None` if it is not
/// validly encoded, or is not text.
fn unescape(text: &str) -> Option<Cow<'_, str>> {
    if !text.contains('%') {
        return Some(Cow::Borrowed(text));
    }
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            // Two digits of four bits each always fit in a byte.
            (high << 4 | low) as u8
        } else {
            byte
        });
    }
    String::from_utf8(out).ok().map(Cow::Owned)
}

/// Whether this is the name of a collection, a method or a set.
pub(crate) fn is_nsid(text: &str) -> bool {
    Nsid::new(text).is_ok()
}

/// The same, or `*` for every one of them. There is nothing in between:
/// `app.bsky.*` is not a scope.
fn is_nsid_or_any(text: &str) -> bool {
    text == "*" || is_nsid(text)
}

/// Whether this names a service in a DID's document, as in
/// `did:web:api.bsky.app#bsky_appview`.
fn is_service(text: &str) -> bool {
    text.split_once('#')
        .is_some_and(|(did, service)| is_did(did) && !service.is_empty() && is_fragment(service))
}

/// Whether this is a DID as atproto uses them. There are two kinds, and a
/// `did:web` has to be a plain host name. The reference also takes hosts no
/// account and no service can be at, such as an address or a name with no
/// dot.
fn is_did(did: &str) -> bool {
    if let Some(host) = did.strip_prefix("did:web:") {
        // A port is for trying things out on one machine only.
        host.strip_prefix("localhost").is_some_and(|port| {
            port.is_empty()
                || port.strip_prefix("%3A").is_some_and(|port| {
                    // Reading it as a number alone would let a `+` in.
                    port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
                })
        }) || Handle::new(host).is_ok()
    } else {
        did.strip_prefix("did:plc:").is_some_and(|id| {
            id.len() == 24 && id.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
        })
    }
}

/// Whether every character is one RFC 3986 lets follow a `#`.
fn is_fragment(text: &str) -> bool {
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        let good = if byte == b'%' {
            bytes.next().is_some_and(|b| b.is_ascii_hexdigit())
                && bytes.next().is_some_and(|b| b.is_ascii_hexdigit())
        } else {
            byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&byte)
        };
        if !good {
            return false;
        }
    }
    true
}

/// Whether this has the shape of a media type: two parts with one slash
/// between them, in ASCII with no spaces. The reference takes characters
/// outside ASCII too, which no media type has and which could make the
/// page say something other than what is granted.
fn is_media_type(text: &str) -> bool {
    text.split_once('/')
        .is_some_and(|(class, rest)| !class.is_empty() && !rest.is_empty() && !rest.contains('/'))
        && text.bytes().all(|b| b.is_ascii_graphic())
}

/// Whether this is a media type a `blob:` scope can name: one type, a class
/// such as `image/*`, or `*/*` for all.
fn is_accept(text: &str) -> bool {
    is_media_type(text) && (!text.contains('*') || text.ends_with("/*"))
}

/// Whether `accept`, from a scope, takes in the media type `mime`. Media
/// types are the same in capitals.
fn accepts(accept: &str, mime: &str) -> bool {
    match accept.strip_suffix('*') {
        Some("*/") => true,
        Some(class) => mime
            .get(..class.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(class)),
        None => accept.eq_ignore_ascii_case(mime),
    }
}

/// Whether a method belongs to Bluesky's private messages. All but the last
/// part of a method's name is a domain name, which is the same in capitals.
fn is_chat(method: &str) -> bool {
    method
        .get(..10)
        .is_some_and(|start| start.eq_ignore_ascii_case("chat.bsky."))
}

/// A scope being written.
struct Written {
    text: String,
    /// Whether there is a `?` in it yet.
    has_params: bool,
}

impl Written {
    /// A scope of this kind, with nothing said about it yet.
    fn new(kind: &str) -> Written {
        Written {
            text: kind.into(),
            has_params: false,
        }
    }

    /// Adds the value that goes after the colon.
    fn after_colon(&mut self, value: &str) {
        self.text.push(':');
        // These stand for themselves here and are escaped after a `?`, and
        // `+` the same, which after a `?` would be read back as a space.
        self.escaped(value, b"!~'()+");
    }

    /// Adds a parameter.
    fn param(&mut self, name: &str, value: &str) {
        self.text.push(if self.has_params { '&' } else { '?' });
        self.has_params = true;
        self.text.push_str(name);
        self.text.push('=');
        self.escaped(value, b"");
    }

    /// Adds each of these actions to a parameter.
    fn actions(&mut self, name: &str, actions: Actions) {
        for action in Action::ALL {
            if actions.has(action) {
                self.param(name, action.name());
            }
        }
    }

    /// Adds a parameter that can have several values: after the colon if
    /// there is one, by name if there are more.
    fn list<T: AsRef<str>>(&mut self, name: &str, values: &[T]) {
        if let [value] = values {
            self.after_colon(value.as_ref());
        } else {
            for value in values {
                self.param(name, value.as_ref());
            }
        }
    }

    /// Adds a value, with every character escaped that is not a letter, a
    /// digit, one that means nothing in a scope, or one of `also`.
    fn escaped(&mut self, value: &str, also: &[u8]) {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.*:/,@".contains(&byte) || also.contains(&byte) {
                self.text.push(char::from(byte));
            } else {
                self.text.push('%');
                for digit in [byte >> 4, byte & 15] {
                    let digit = HEX.get(usize::from(digit)).copied().unwrap_or(b'0');
                    self.text.push(char::from(digit));
                }
            }
        }
    }
}

/// Sorts a list of collections or methods and takes out what is there
/// twice. If `*` is among them, that is all it says.
fn tidy(names: &mut Vec<Cow<'_, str>>) {
    names.sort_unstable();
    names.dedup();
    if names.iter().any(|name| name == "*") {
        names.retain(|name| name == "*");
    }
}

/// Writes a `repo:` scope in its normal form.
pub(crate) fn repo_scope(mut collections: Vec<Cow<'_, str>>, actions: Actions) -> String {
    tidy(&mut collections);
    let mut out = Written::new("repo");
    out.list("collection", &collections);
    if actions != Actions::ALL {
        out.actions("action", actions);
    }
    out.text
}

/// Writes an `rpc:` scope in its normal form. `aud` is left out only for a
/// permission set, whose services are not known until it is used: see
/// [`with_aud`].
pub(crate) fn rpc_scope(mut methods: Vec<Cow<'_, str>>, aud: Option<&str>) -> String {
    tidy(&mut methods);
    let mut out = Written::new("rpc");
    out.list("lxm", &methods);
    if let Some(aud) = aud {
        out.param("aud", aud);
    }
    out.text
}

/// The `rpc:` scope that [`rpc_scope`] wrote without an `aud`, with this one.
pub(crate) fn with_aud(scope: &str, aud: &str) -> String {
    let mut out = Written {
        text: scope.into(),
        has_params: scope.contains('?'),
    };
    out.param("aud", aud);
    out.text
}

/// Writes a `blob:` scope in its normal form, from media types in lowercase.
fn blob_scope(mut types: Vec<String>) -> String {
    types.sort_unstable();
    types.dedup();
    let has = |wanted: &str| types.binary_search_by(|t| t.as_str().cmp(wanted)).is_ok();
    // `image/png` goes without saying beside `image/*`, and everything does
    // beside `*/*`.
    let all = has("*/*");
    let kept: Vec<&str> = types
        .iter()
        .map(String::as_str)
        .filter(|t| {
            if all || t.ends_with("/*") {
                return !all || *t == "*/*";
            }
            let mut class = String::from(t.split('/').next().unwrap_or_default());
            class.push_str("/*");
            !has(&class)
        })
        .collect();
    let mut out = Written::new("blob");
    out.list("accept", &kept);
    out.text
}

/// The scope that would have allowed doing `action` in `collection`, for an
/// answer that says what was missing. Like the four below, it is the
/// narrowest that would have done, in its normal form, as the reference
/// names it.
pub fn needed_repo(action: Action, collection: &str) -> String {
    repo_scope(
        Vec::from([Cow::Borrowed(collection)]),
        Actions::only(action),
    )
}

/// The scope that would have allowed uploading a file of type `mime`.
pub fn needed_blob(mime: &str) -> String {
    blob_scope(Vec::from([mime.to_ascii_lowercase()]))
}

/// The scope that would have allowed calling `lxm` at `aud`.
pub fn needed_rpc(aud: &str, lxm: &str) -> String {
    rpc_scope(Vec::from([Cow::Borrowed(lxm)]), Some(aud))
}

/// The scope that would have allowed this with the account.
pub fn needed_account(attr: AccountAttr, action: AccountAction) -> String {
    let mut out = Written::new("account");
    out.after_colon(match attr {
        AccountAttr::Email => "email",
        AccountAttr::Repo => "repo",
        AccountAttr::Status => "status",
    });
    if action == AccountAction::Manage {
        out.param("action", "manage");
    }
    out.text
}

/// The scope that would have allowed this with the identity.
pub fn needed_identity(attr: IdentityAttr) -> String {
    match attr {
        IdentityAttr::Handle => "identity:handle".into(),
        IdentityAttr::All => "identity:*".into(),
    }
}

/// The list an app is given: what it asked for, in its order and word for
/// word, each once, with what each permission set stands for in the place of
/// its `include:`, and without what this server does not know. Some apps
/// compare this with what they asked for, letter by letter, so none is
/// rewritten, moved, or left out because another says the same.
///
/// `asked` is a list [`check_list`] has passed. `sets` holds what
/// [`crate::include::PermissionSet::expand`] gave for each set that
/// [`sets_asked`] finds in it, in that order. A set that is not in `sets` is
/// not given.
pub fn grant(asked: &str, sets: &[String]) -> Result<String, ListError> {
    let mut out = String::new();
    let mut add = |scopes: &str| {
        if out.len() + 1 + scopes.len() > MAX_GRANTED_LEN {
            return Err(ListError::TooLong);
        }
        if !out.is_empty() && !scopes.is_empty() {
            out.push(' ');
        }
        out.push_str(scopes);
        Ok(())
    };
    // Each set is wanted once, so the next one wanted is met where it is
    // first asked for, and one met again is not the next.
    let wanted = sets_asked(asked)?;
    let mut next = 0;
    for (at, scope) in asked.split(' ').enumerate() {
        match Scope::parse(scope) {
            Scope::Unknown(_) => {}
            Scope::Include(include) => {
                if wanted.get(next) == Some(&include) {
                    add(sets.get(next).map_or("", String::as_str))?;
                    next += 1;
                }
            }
            _ => {
                if !asked.split(' ').take(at).any(|before| before == scope) {
                    add(scope)?;
                }
            }
        }
    }
    Ok(out)
}

/// What an app may do: the list of scopes it was given, and the questions a
/// server has for it.
///
/// Making one costs nothing. A question reads the scopes of its own kind,
/// and keeps nothing.
#[derive(Debug, Clone)]
pub struct Permissions(String);

impl Permissions {
    /// The permissions a list gives, as [`grant`] wrote it.
    pub fn new(granted: String) -> Permissions {
        Permissions(granted)
    }

    /// The list itself.
    pub fn granted(&self) -> &str {
        &self.0
    }

    /// Whether one of the scopes `allows` it, of those of this kind and the
    /// three `transition:` ones.
    fn any(&self, kind: &str, allows: impl Fn(Scope<'_>) -> bool) -> bool {
        self.0
            .split(' ')
            .filter(|scope| scope.starts_with(kind) || scope.starts_with("transition:"))
            .any(|scope| allows(Scope::parse(scope)))
    }

    /// Whether it may do `action` to a record in `collection`.
    pub fn repo(&self, action: Action, collection: &str) -> bool {
        self.any("repo", |scope| match scope {
            Scope::Generic => true,
            Scope::Repo {
                collections,
                actions,
            } => actions.has(action) && collections.cover(collection),
            _ => false,
        })
    }

    /// Whether it may do anything to the records of any collection, so that an
    /// app which may not can be turned away before its request is read.
    pub fn any_repo(&self) -> bool {
        self.any("repo", |scope| {
            matches!(scope, Scope::Generic | Scope::Repo { .. })
        })
    }

    /// Whether it may upload a file of type `mime`, given without its
    /// parameters: `text/plain`, not `text/plain; charset=utf-8`.
    pub fn blob(&self, mime: &str) -> bool {
        self.any("blob", |scope| match scope {
            Scope::Generic => true,
            Scope::Blob { types } => {
                is_media_type(mime)
                    && !mime.contains('*')
                    && types.iter().any(|accept| accepts(&accept, mime))
            }
            _ => false,
        })
    }

    /// Whether it may call the method `lxm` as the account at `aud`, a
    /// service as `did#service`. For a token good for any method of a
    /// service, `lxm` is `*`. A DID alone is a service only to a scope that
    /// takes any.
    ///
    /// `transition:generic` does not reach private messages, which have a
    /// scope of their own, nor `com.atproto.server.createAccount`. That is
    /// how an account begins to move to another server. The specification
    /// keeps moving out of what this scope allows, and an app password
    /// needs to be a privileged one to do it. The reference allows it.
    /// Nor does it reach spaces, on this server or on another: whoever agreed
    /// to it was told nothing of them. The reference allows that too.
    pub fn rpc(&self, aud: &str, lxm: &str) -> bool {
        // Any method of the service that has the messages is the messages.
        let did = aud.split('#').next().unwrap_or_default();
        let messages =
            is_chat(lxm) || (lxm == "*" && did.eq_ignore_ascii_case("did:web:api.bsky.chat"));
        self.any("rpc", |scope| match scope {
            Scope::Generic => {
                !messages
                    && !is_space_method(lxm)
                    && !lxm.eq_ignore_ascii_case("com.atproto.server.createAccount")
            }
            Scope::Chat => messages,
            Scope::Rpc {
                methods,
                aud: service,
            } => (service == "*" || service == aud) && methods.cover(lxm),
            _ => false,
        })
    }

    /// Whether it may see or change this part of the account.
    pub fn account(&self, attr: AccountAttr, action: AccountAction) -> bool {
        let reading = action == AccountAction::Read;
        self.any("account", |scope| match scope {
            Scope::Email => attr == AccountAttr::Email && reading,
            Scope::Account {
                attr: about,
                action,
            } => about == attr && (reading || action == AccountAction::Manage),
            _ => false,
        })
    }

    /// Whether it may do this in a space, or see a list of these spaces. The
    /// session is of `account`, a DID, which is who `self` is in a scope.
    ///
    /// Only a `space:` scope allows it. What is in a space is for its
    /// members, and nobody who let an app write posts, or do about what an
    /// app password does, was told that it would reach there.
    pub fn space<'s>(
        &self,
        account: &str,
        space: impl Into<SpaceTarget<'s>>,
        need: SpaceNeed<'_>,
    ) -> bool {
        let space = space.into();
        self.any("space", |scope| match scope {
            Scope::Space(scope) => scope.allows(account, space, need),
            _ => false,
        })
    }

    /// Whether it may write anything in any space.
    pub fn any_space_writing(&self) -> bool {
        self.any("space", |scope| match scope {
            Scope::Space(scope) => scope.gives_writing(),
            _ => false,
        })
    }

    /// Whether it may change this part of the account's identity.
    pub fn identity(&self, attr: IdentityAttr) -> bool {
        self.any("identity", |scope| match scope {
            Scope::Identity(about) => about == attr || about == IdentityAttr::All,
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_is_a_did_atproto_uses_and_a_name_in_its_document() {
        for good in [
            "did:web:example.com#svc",
            "did:web:example.com#a~b%41",
            "did:web:localhost#svc",
            "did:web:localhost%3A8080#svc",
            "did:web:localhost%3A65535#svc",
            "did:plc:abcdefghijklmnopqrstuvwx#atproto_labeler",
        ] {
            assert!(is_service(good), "{good}");
        }
        for bad in [
            "",
            "*",
            "#svc",
            "did:web:example.com",
            "did:web:example.com#",
            "did:web:example.com#a#b",
            "did:web:example.com#a b",
            "did:web:example.com#%4",
            "did:web:example.com#%4g",
            "did:web:example.com:path#svc",
            "did:web:example.com%3A443#svc",
            "did:web:example#svc",
            "did:web:10.0.0.1#svc",
            "did:web:localhost%3A#svc",
            "did:web:localhost%3Ax#svc",
            "did:web:localhost%3A+80#svc",
            "did:web:localhost%3A65536#svc",
            "did:web:localhost:80#svc",
            "did:plc:abcdefghijklmnopqrstuvw#svc",
            "did:plc:abcdefghijklmnopqrstuvw1#svc",
            "did:key:zabc#svc",
        ] {
            assert!(!is_service(bad), "{bad}");
        }
    }

    #[test]
    fn a_class_of_file_takes_in_its_own_types_and_no_others() {
        for (accept, mime, taken) in [
            ("*/*", "video/mp4", true),
            ("image/*", "image/png", true),
            ("image/*", "IMAGE/png", true),
            ("image/*", "imagery/png", false),
            ("image/*", "video/mp4", false),
            ("image/*", "im", false),
            ("image/*", "imag\u{e9}/x", false),
            ("image/png", "image/png", true),
            ("image/png", "image/pngx", false),
        ] {
            assert_eq!(accepts(accept, mime), taken, "{accept} {mime}");
        }
        for bad in [
            "*", "*/png", "im*/png", "image/p*", "image/**", "image", "a/b/c", "/", "a /b",
        ] {
            assert!(!is_accept(bad), "{bad}");
        }
    }

    #[test]
    fn a_question_that_is_a_pattern_is_not_answered_as_one() {
        let may = Permissions::new("atproto blob:image/* repo:a.b.c rpc:a.b.c?aud=*".into());
        assert!(!may.blob("image/*"));
        assert!(!may.blob("*/*"));
        assert!(!may.blob("image/png/x"));
        assert!(!may.repo(Action::Create, "*"));
        assert!(!may.rpc("did:web:example.com#svc", "*"));
        assert!(!may.rpc("*", "a.b.d"));
    }

    #[test]
    fn an_empty_list_allows_nothing() {
        for list in [
            "",
            " ",
            "atproto",
            "repo",
            "repo:",
            "transition:",
            "transition:other",
        ] {
            let may = Permissions::new(list.into());
            assert!(!may.repo(Action::Create, "a.b.c"), "{list:?}");
            assert!(!may.blob("image/png"), "{list:?}");
            assert!(!may.rpc("did:web:example.com", "a.b.c"), "{list:?}");
            assert!(
                !may.account(AccountAttr::Email, AccountAction::Read),
                "{list:?}"
            );
            assert!(!may.identity(IdentityAttr::Handle), "{list:?}");
        }
    }
}
