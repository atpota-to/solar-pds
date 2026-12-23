//! Permission sets: what an `include:` scope stands for.
//!
//! A permission set is a list of scopes under one name, published by
//! whoever has the name: `include:app.bsky.authFullApp` asks for everything
//! Bluesky's own app needs. It is a lexicon document in its publisher's
//! repo, found through the DNS as any lexicon is. Finding it is for the
//! caller. This says where to look ([`dns_name`]), reads what was found
//! ([`PermissionSet::read`]) and writes out the scopes it stands for
//! ([`PermissionSet::expand`]).
//!
//! A publisher can give away only what is its own: a set called
//! `com.example.authBasic` can hold collections, methods and types of space
//! whose names begin `com.example.`, and nothing else.

use crate::scope::{
    Actions, ListError, SPACE_NAMES, Scope, is_nsid, repo_scope, rpc_scope, space_scope, with_aud,
};
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::Value;
use solarpds_syntax::Nsid;

/// The most permission sets one request may ask for. Each can cost a DNS
/// query and two fetches, and a stranger may send a request. Two is the most
/// seen from a real app.
pub const MAX_SETS: usize = 8;
/// The most permissions in one set. The most seen in a real one is 9.
const MAX_PERMISSIONS: usize = 64;
/// The longest list of scopes one set may stand for, in bytes. The longest
/// seen is 6,421, with a service written into each.
const MAX_SET_LEN: usize = 16 * 1024;
/// How much of a set's title goes on the page, in characters and spaces.
const MAX_TITLE: usize = 100;
/// How much of what a set says of itself goes on the page, the same.
const MAX_DETAIL: usize = 500;
/// The longest name the DNS can hold, in characters.
const MAX_DNS_NAME: usize = 253;

/// An `include:` scope, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Include<'a> {
    /// The permission set's name.
    pub nsid: Cow<'a, str>,
    /// The service, as `did#service`, that the set's calls are to be made
    /// to where the set itself leaves it open.
    pub aud: Option<Cow<'a, str>>,
}

/// The permission sets a list of scopes asks for, in the order asked and
/// each once. More than [`MAX_SETS`] is refused.
pub fn sets_asked(list: &str) -> Result<Vec<Include<'_>>, ListError> {
    let mut sets = Vec::new();
    for scope in list.split(' ') {
        if let Scope::Include(include) = Scope::parse(scope)
            && !sets.contains(&include)
        {
            if sets.len() == MAX_SETS {
                return Err(ListError::TooLong);
            }
            sets.push(include);
        }
    }
    Ok(sets)
}

/// The name whose TXT record in the DNS says which account publishes a
/// lexicon: for `app.bsky.feed.post`, `_lexicon.feed.bsky.app`. That name
/// and no other, none above it or below. `None` if `nsid` is not an NSID, or
/// is one so long that no such name can be.
pub fn dns_name(nsid: &str) -> Option<String> {
    let authority = Nsid::new(nsid).ok()?.authority();
    let mut name = String::from("_lexicon");
    for part in authority.rsplit('.') {
        name.push('.');
        name.push_str(part);
    }
    (name.len() <= MAX_DNS_NAME).then_some(name)
}

/// Why a document is not a permission set that can be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetError {
    /// It is not a lexicon document, or is the one for another name.
    WrongDocument,
    /// It is a lexicon document, but not a permission set.
    NotASet,
    /// It holds more than this server takes from one set.
    TooLong,
}

impl fmt::Display for SetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SetError::WrongDocument => "the document is not the lexicon asked for",
            SetError::NotASet => "the lexicon is not a permission set",
            SetError::TooLong => "the permission set is too long",
        })
    }
}

impl core::error::Error for SetError {}

/// A permission set, read. Of its permissions only those that can be given
/// are kept, already written as scopes, so one takes little more memory than
/// what it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionSet {
    /// What its publisher calls it, if it says: text from a stranger, cut
    /// short and with nothing in it but what can be seen.
    pub title: Option<String>,
    /// What its publisher says it is for, the same.
    pub detail: Option<String>,
    permissions: Box<[Permission]>,
}

/// One permission of a set.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Permission {
    /// The scope it stands for, in its normal form. Boxed, so that a cache
    /// does not keep the spare room it was written with.
    scope: Box<str>,
    /// Whether the scope is still without its `aud`, which is the one the
    /// `include:` scope names.
    inherits_aud: bool,
}

impl PermissionSet {
    /// Reads the set called `nsid` out of the record that holds its lexicon
    /// document.
    ///
    /// A permission that is not wholly understood is left out and the others
    /// stand, as the specification asks: one with a name or a value this
    /// does not know, one that names anything outside the set's own names,
    /// one for a kind of thing a set cannot give. The reference refuses the
    /// whole document over some of these; it gives nothing this does not.
    pub fn read(nsid: &str, document: &Value) -> Result<PermissionSet, SetError> {
        let main = lexicon(nsid, document).ok_or(SetError::WrongDocument)?;
        // The set's own names are those that begin as its name does, up to
        // and with the last dot.
        let own = nsid
            .rfind('.')
            .and_then(|dot| nsid.get(..=dot))
            .ok_or(SetError::WrongDocument)?;
        let set = main
            .filter(|main| text(main, "type") == Some("permission-set"))
            .ok_or(SetError::NotASet)?;
        let Some(Value::Array(listed)) = set.get("permissions") else {
            return Err(SetError::NotASet);
        };
        if listed.len() > MAX_PERMISSIONS {
            return Err(SetError::TooLong);
        }
        let permissions: Box<[Permission]> = listed
            .iter()
            .filter_map(|permission| Permission::read(own, permission))
            .collect();
        if permissions.iter().map(|p| p.scope.len() + 1).sum::<usize>() > MAX_SET_LEN {
            return Err(SetError::TooLong);
        }
        Ok(PermissionSet {
            title: text(set, "title").and_then(|t| shown(t, MAX_TITLE)),
            detail: text(set, "detail").and_then(|t| shown(t, MAX_DETAIL)),
            permissions,
        })
    }

    /// The scopes the set stands for when it is asked for with this `aud`,
    /// as a list with a space between each. It is empty if the set gives
    /// nothing, which is not an error. Permissions that need an `aud` when
    /// there is none are left out.
    pub fn expand(&self, aud: Option<&str>) -> Result<String, SetError> {
        let mut out = String::new();
        for permission in &self.permissions {
            let scope = match (permission.inherits_aud, aud) {
                (false, _) => Cow::Borrowed(&*permission.scope),
                (true, Some(aud)) => Cow::Owned(with_aud(&permission.scope, aud)),
                (true, None) => continue,
            };
            // Asked again here: an `aud` can be long, and goes in many times.
            if out.len() + 1 + scope.len() > MAX_SET_LEN {
                return Err(SetError::TooLong);
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&scope);
        }
        Ok(out)
    }

    /// About how many bytes of memory the set takes, for a cache to count.
    pub fn size(&self) -> usize {
        let words = [&self.title, &self.detail]
            .into_iter()
            .flatten()
            .map(String::len)
            .sum::<usize>();
        let scopes = self
            .permissions
            .iter()
            .map(|p| p.scope.len() + size_of::<Permission>())
            .sum::<usize>();
        size_of::<PermissionSet>() + words + scopes
    }
}

impl Permission {
    /// Reads one permission of a set whose own names begin with `own`.
    /// `None` if it cannot be given.
    fn read(own: &str, permission: &Value) -> Option<Permission> {
        let Value::Map(map) = permission else {
            return None;
        };
        // What it gives, and the names it may say it by.
        let resource = text(permission, "resource")?;
        let names: &[&str] = match resource {
            "repo" => &["collection", "action"],
            "rpc" => &["lxm", "aud", "inheritAud"],
            "space" => &SPACE_NAMES,
            _ => return None,
        };
        let understood = text(permission, "type") == Some("permission")
            && map
                .keys()
                .map(|key| key.0.as_str())
                .all(|key| key == "type" || key == "resource" || names.contains(&key));
        if !understood {
            return None;
        }
        if resource == "space" {
            return Some(Permission {
                scope: Permission::space(own, permission)?.into(),
                inherits_aud: false,
            });
        }
        // `*` would be everyone's names, and is not an NSID.
        let names = texts(permission.get(names.first()?)?)?;
        if !names
            .iter()
            .all(|name| name.starts_with(own) && is_nsid(name))
        {
            return None;
        }
        if resource == "repo" {
            let actions = match permission.get("action") {
                None => Actions::ALL,
                Some(listed) => texts(listed)?
                    .iter()
                    .try_fold(Actions::NONE, |actions, name| actions.and(name))?,
            };
            return Some(Permission {
                scope: repo_scope(names, actions).into(),
                inherits_aud: false,
            });
        }
        // A set can say "any service" or "the one the app names". It cannot
        // name one itself: the app's own list would not show which.
        let aud = match (permission.get("aud"), permission.get("inheritAud")) {
            (Some(Value::Text(any)), None) if any == "*" => Some("*"),
            (None, Some(Value::Bool(true))) => None,
            _ => return None,
        };
        Some(Permission {
            scope: rpc_scope(names, aud).into(),
            inherits_aud: aud.is_none(),
        })
    }

    /// The scope of a permission for spaces, or `None` if it cannot be given.
    /// Only their type has to be the set's own. Who keeps them is anybody, and
    /// what is written there can be anyone's kind of record: that is what
    /// spaces are for.
    fn space(own: &str, permission: &Value) -> Option<String> {
        let mut parameters = Vec::new();
        for name in SPACE_NAMES {
            let Some(value) = permission.get(name) else {
                continue;
            };
            match (name, value) {
                ("collection" | "action" | "manage", listed) => {
                    parameters.extend(texts(listed)?.into_iter().map(|value| (name, value)));
                }
                (_, Value::Text(value)) => parameters.push((name, Cow::Borrowed(value.as_str()))),
                _ => return None,
            }
        }
        // That leaves `*` out as well.
        if !text(permission, "spaceType")?.starts_with(own) {
            return None;
        }
        let parameters: Vec<(&str, &str)> = parameters
            .iter()
            .map(|(name, value)| (*name, &**value))
            .collect();
        space_scope(&parameters)
    }
}

/// The main definition of the lexicon document for `nsid` in this record, if
/// it has one. `None` if the record is not that document.
pub(crate) fn lexicon<'v>(nsid: &str, record: &'v Value) -> Option<Option<&'v Value>> {
    (text(record, "$type") == Some("com.atproto.lexicon.schema")
        && record.get("lexicon") == Some(&Value::Int(1))
        && text(record, "id") == Some(nsid))
    .then(|| record.get("defs").and_then(|defs| defs.get("main")))
}

/// The text at `key`, if there is any.
pub(crate) fn text<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    match value.get(key) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// The texts in a list. `None` if it is not a list, is empty, or holds
/// anything else.
fn texts(value: &Value) -> Option<Vec<Cow<'_, str>>> {
    let Value::Array(items) = value else {
        return None;
    };
    if items.is_empty() {
        return None;
    }
    items
        .iter()
        .map(|item| match item {
            Value::Text(text) => Some(Cow::Borrowed(text.as_str())),
            _ => None,
        })
        .collect()
}

/// Whether a character is drawn as nothing, or changes how those after it
/// are drawn. White space and control characters are not among them.
pub fn unseen(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// A stranger's words as they may go on the page: at most `most` characters,
/// spaces and all, on one line, and without those that cannot be seen or
/// that change how the rest is read, such as the ones that turn text around.
/// The page has to set them off as someone else's by more than quotation
/// marks: there are too many characters that look like one to take them all
/// out. `None` if nothing is left.
pub(crate) fn shown(text: &str, most: usize) -> Option<String> {
    let mut out = String::new();
    let mut left = most;
    let mut gap = false;
    for c in text.chars().filter(|c| !unseen(*c)) {
        if c.is_whitespace() || c.is_control() {
            gap = !out.is_empty();
            continue;
        }
        let taken = 1 + usize::from(gap);
        if left < taken {
            out.push('\u{2026}');
            break;
        }
        left -= taken;
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(c);
    }
    out.shrink_to_fit();
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solarpds_drisl::from_json;

    /// The document for `com.example.auth` with `main` as its definition.
    fn read(main: &str) -> Result<PermissionSet, SetError> {
        let mut json = String::from(
            r#"{"$type":"com.atproto.lexicon.schema","lexicon":1,"id":"com.example.auth","defs":{"main":"#,
        );
        json.push_str(main);
        json.push_str("}}");
        PermissionSet::read("com.example.auth", &from_json(json.as_bytes()).unwrap())
    }

    #[test]
    fn a_document_has_to_be_the_one_asked_for() {
        let good = r#"{"$type":"com.atproto.lexicon.schema","lexicon":1,"id":"com.example.auth","defs":{"main":{"type":"permission-set","permissions":[]}}}"#;
        let read = |nsid: &str, json: &str| {
            PermissionSet::read(nsid, &from_json(json.as_bytes()).unwrap()).map(|_| ())
        };
        assert_eq!(read("com.example.auth", good), Ok(()));
        for (from, to, why) in [
            (
                "com.example.auth",
                "com.example.Auth",
                SetError::WrongDocument,
            ),
            ("\"lexicon\":1", "\"lexicon\":2", SetError::WrongDocument),
            ("\"lexicon\":1,", "", SetError::WrongDocument),
            ("lexicon.schema", "lexicon.other", SetError::WrongDocument),
            ("permission-set", "record", SetError::NotASet),
            ("main", "other", SetError::NotASet),
            ("[]", "{}", SetError::NotASet),
            (",\"permissions\":[]", "", SetError::NotASet),
        ] {
            assert_eq!(
                read("com.example.auth", &good.replace(from, to)),
                Err(why),
                "{to}"
            );
        }
        assert_eq!(
            read("com.example.other", good),
            Err(SetError::WrongDocument)
        );
        for json in ["[]", "null", "{}", "\"x\""] {
            assert_eq!(read("com.example.auth", json), Err(SetError::WrongDocument));
        }
    }

    #[test]
    fn a_permission_that_is_not_understood_leaves_the_others_standing() {
        let set = read(
            r#"{"type":"permission-set","permissions":[
                7, null, [], "repo", {},
                {"resource":"repo","collection":["com.example.a"]},
                {"type":"other","resource":"repo","collection":["com.example.a"]},
                {"type":"permission","resource":7,"collection":["com.example.a"]},
                {"type":"permission","resource":"repo","collection":["com.example.a",7]},
                {"type":"permission","resource":"repo","collection":["com.example."]},
                {"type":"permission","resource":"repo","collection":["com.example"]},
                {"type":"permission","resource":"repo","collection":["com.example.*"]},
                {"type":"permission","resource":"repo","collection":["com.example.a"],"action":null},
                {"type":"permission","resource":"repo","collection":["com.example.a"],"action":"create"},
                {"type":"permission","resource":"repo","lxm":["com.example.a"]},
                {"type":"permission","resource":"rpc","lxm":["com.example.a"],"aud":null,"inheritAud":true},
                {"type":"permission","resource":"rpc","lxm":["com.example.a"],"aud":"*","inheritAud":null},
                {"type":"permission","resource":"repo","collection":["com.example.b"],"action":["delete","delete"]}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            set.expand(Some("did:web:example.com#svc")).unwrap(),
            "repo:com.example.b?action=delete"
        );
    }

    #[test]
    fn a_publishers_words_are_made_fit_for_the_page() {
        for (given, kept) in [
            ("Basic access", Some("Basic access")),
            ("  Two\n\nlines \t of it ", Some("Two lines of it")),
            ("Safe\u{202e}evil\u{2066}\u{200b}", Some("Safeevil")),
            ("a\u{0}b", Some("a b")),
            (" \u{200b}\n", None),
            // Letters that are drawn as nothing at all.
            ("\u{3164}\u{115f}\u{2800} \u{34f}", None),
            // Quotation marks are as good as any other.
            (
                "The app's \u{201c}own\u{201d}",
                Some("The app's \u{201c}own\u{201d}"),
            ),
            ("", None),
        ] {
            assert_eq!(shown(given, 100).as_deref(), kept, "{given:?}");
        }
        assert_eq!(shown("caf\u{e9} au lait", 4).unwrap(), "caf\u{e9}\u{2026}");
        assert_eq!(shown("abcd", 4).unwrap(), "abcd");
        assert_eq!(shown("abcd ", 4).unwrap(), "abcd");
        // The spaces count as well.
        assert_eq!(shown("a b c d", 5).unwrap(), "a b c\u{2026}");
        assert_eq!(shown("a b c d", 4).unwrap(), "a b\u{2026}");
        // Neither is needed, and one of the wrong kind is as good as none.
        let set = read(
            r#"{"type":"permission-set","permissions":[],"title":7,"title:lang":{"fr":"Oui"}}"#,
        )
        .unwrap();
        assert_eq!((set.title, set.detail), (None, None));
    }

    #[test]
    fn a_set_takes_about_its_own_length_of_memory() {
        let set = read(
            r#"{"type":"permission-set","title":"T","permissions":[
                {"type":"permission","resource":"rpc","lxm":["com.example.a"],"inheritAud":true}]}"#,
        )
        .unwrap();
        assert!(set.size() > "Trpc:com.example.a".len());
        assert!(set.size() < 300);
    }
}
