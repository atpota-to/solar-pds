//! What `space:` scopes mean, in words.
//!
//! A line says which spaces, and then what the app could do in them. Scopes
//! for the same spaces make one line. An app that could reach the spaces of
//! others is told apart from one that could reach only the person's own, and
//! one that could reach every space there is has a heading to itself.

use super::super::{Actions, ManageOp, SpaceScope};
use super::{Group, combined, cut, doing, list};
use alloc::string::String;
use alloc::vec::Vec;

/// How much of a space's key goes on the page, in characters. Most are a
/// word, or the thirteen letters and numbers of a time.
const MAX_KEY: usize = 40;
/// What a space is. Few people will have heard of one.
const WHAT_ONE_IS: &str = "A space is a place only its members can see into, such as a group \
                           chat, a forum or a shared album.";
/// What it means to let an app into those of every type and every account. It is
/// said as well where the key is given: most types that have one space for each
/// account give it the same key, so that a key leaves out next to nothing.
const EVERY_ONE: &str = "A space is a place only its members can see into, such as a group chat, a \
                         forum or a shared album. This reaches what any app keeps for members \
                         only, and will keep later. Few apps need it.";

/// The spaces a scope is about. They sort in the order they are said: the
/// widest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Spaces<'s> {
    /// Whose they are.
    whose: Whose<'s>,
    /// Their type, if they are of one.
    kind: Option<&'s str>,
    /// Their key, if it is given.
    key: Option<&'s str>,
}

/// Whose spaces they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Whose<'s> {
    /// Anyone's.
    Anyones,
    /// Those of the account with this DID.
    Theirs(&'s str),
    /// Those of whoever signed in.
    Own,
}

/// Says what an app could do in spaces with these scopes: first in every one
/// there is, then in those of others, then in the account's own. Those that
/// give nothing are in the second list, by the spaces they are about.
///
/// `me` is the account's DID, where it is known whose account it is. A
/// scope can name an account's own spaces by its DID as well.
pub(super) fn describe(scopes: &[&SpaceScope<'_>], me: Option<&str>) -> (Vec<Group>, Vec<String>) {
    let mut every = Vec::new();
    let mut shared = Vec::new();
    let mut own = Vec::new();
    let mut nothing = Vec::new();
    let mut about: Vec<_> = scopes
        .iter()
        .map(|scope| (Spaces::of(scope, me), *scope))
        .collect();
    about.sort_by(|a, b| a.0.cmp(&b.0));
    for same in about.chunk_by(|a, b| a.0 == b.0) {
        let Some((spaces, _)) = same.first() else {
            continue;
        };
        let mut line = spaces.which();
        let what = spaces.what(same, me.is_some());
        if what.is_empty() {
            nothing.push(line);
            continue;
        }
        line.push_str(": ");
        line.push_str(&what.join("; "));
        match spaces {
            Spaces {
                whose: Whose::Anyones,
                kind: None,
                ..
            } => every.push(line),
            Spaces {
                whose: Whose::Own, ..
            } => own.push(line),
            _ => shared.push(line),
        }
    }
    let mut groups: Vec<Group> = [
        ("Reach every space you are in", every),
        ("Reach spaces you share with others", shared),
        ("Reach your own spaces", own),
    ]
    .into_iter()
    .filter(|(_, items)| !items.is_empty())
    .map(|(heading, items)| Group {
        heading,
        items,
        note: None,
        grave: false,
    })
    .collect();
    // Said once, where it is first of use.
    if let Some(first) = groups.first_mut() {
        first.grave = first.heading == "Reach every space you are in";
        first.note = Some(if first.grave { EVERY_ONE } else { WHAT_ONE_IS });
    }
    (groups, nothing)
}

impl<'s> Spaces<'s> {
    /// Those a scope is about.
    fn of(scope: &'s SpaceScope<'_>, me: Option<&str>) -> Spaces<'s> {
        let some = |text: &'s str| (text != "*").then_some(text);
        Spaces {
            whose: match &*scope.authority {
                "self" => Whose::Own,
                "*" => Whose::Anyones,
                did if Some(did) == me => Whose::Own,
                did => Whose::Theirs(did),
            },
            kind: some(&scope.kind),
            key: some(&scope.skey),
        }
    }

    /// Whether they can only be one.
    fn is_one(&self) -> bool {
        self.whose != Whose::Anyones && self.kind.is_some() && self.key.is_some()
    }

    /// Says which they are.
    fn which(&self) -> String {
        let mut line = String::from(match (self.whose, self.kind, self.key) {
            (Whose::Anyones, None, None) => {
                return "All of them, in any app, and those you join later".into();
            }
            (Whose::Own, None, _) => "All your own spaces",
            (Whose::Own, Some(_), _) => "Your own ",
            (Whose::Theirs(_), Some(_), _) => "The ",
            (_, None, _) => "Every space",
            (_, Some(_), _) => "Every ",
        });
        if let Some(kind) = self.kind {
            line.push_str(kind);
            line.push_str(match (self.whose, self.key) {
                (Whose::Anyones, _) | (_, Some(_)) => " space",
                (_, None) => " spaces",
            });
        }
        if let Some(key) = self.key {
            // A key has no quotation mark in it, and no space.
            line.push_str(" called \"");
            line.push_str(&cut(key, MAX_KEY));
            line.push('"');
        }
        match self.whose {
            Whose::Own => {}
            Whose::Anyones => line.push_str(" you are in, and those you join later"),
            Whose::Theirs(did) => {
                line.push_str(" kept by ");
                line.push_str(did.strip_prefix("did:web:").unwrap_or(did));
            }
        }
        line
    }

    /// Says what the scopes let an app do there, a few words for each. There
    /// are none if that is nothing. `known` is whether it is known whose account
    /// it is.
    fn what(&self, scopes: &[(Spaces<'_>, &SpaceScope<'_>)], known: bool) -> Vec<String> {
        let one = self.is_one();
        let scopes = || scopes.iter().map(|(_, scope)| *scope);
        let mut what: Vec<String> = Vec::new();
        if scopes().any(|scope| scope.reads) {
            what.push(if one {
                "read everything its members put there".into()
            } else {
                "read everything their members put there".into()
            });
        } else if scopes().any(|scope| scope.reads_own) {
            what.push(if self.key.is_some() {
                "read what you put there".into()
            } else {
                "see which there are, and read what you put there".into()
            });
        }

        let writes = combined(
            scopes()
                .flat_map(|scope| scope.collections.iter().map(|name| (name, scope.writes)))
                .collect(),
        );
        for some in (1..=Actions::ALL.0).rev() {
            let names: Vec<&str> = writes
                .iter()
                .filter(|(_, actions)| actions.0 == some)
                .map(|(name, _)| &**name)
                .collect();
            if names.is_empty() {
                continue;
            }
            let mut line = String::from(doing(Actions(some)));
            line.push_str(" your own records there");
            if names.first() == Some(&"*") {
                line.push_str(" of every kind");
            } else {
                line.push_str(" (");
                list(&mut line, &names);
                line.push(')');
            }
            what.push(line);
        }

        // Any leave to read in a space also shows an app the policy of one that
        // the account keeps itself, and who is in it, whether or not that is
        // told to those who are. Of another account's it gets to know what
        // anybody in it does and no more. Once it is known whose account this
        // is, a DID that is still given as one is another's.
        let another = known && matches!(self.whose, Whose::Theirs(_));
        let sees = !another && scopes().any(|scope| scope.reads || scope.reads_own);
        let may = |op| scopes().any(|scope| scope.manages.has(op));
        let settings = match (sees, may(ManageOp::Update)) {
            (true, true) => "see and change ",
            (true, false) => "see ",
            (false, true) => "change ",
            (false, false) => "",
        };
        let make = match self.whose {
            _ if one => "make it",
            Whose::Anyones => "make new ones of your own",
            _ => "make new ones",
        };
        let (of_them, delete) = if one {
            (
                "its settings and who is in it",
                "delete it for everyone in it",
            )
        } else {
            (
                "their settings and who is in them",
                "delete them for everyone in them",
            )
        };
        // Nobody can do this but with a space of the account's own, and those it
        // makes are its own.
        let (mut if_own, from) = match self.whose {
            Whose::Own => ("", 0),
            Whose::Anyones => ("for those you keep yourself, ", 1),
            Whose::Theirs(_) => ("if that account is this one, ", 0),
        };
        for (at, (given, start, end)) in [
            (may(ManageOp::Create), make, ""),
            (!settings.is_empty(), settings, of_them),
            (may(ManageOp::Delete), delete, ""),
        ]
        .into_iter()
        .enumerate()
        {
            if given {
                let mut line = String::new();
                if at >= from {
                    line.push_str(core::mem::take(&mut if_own));
                }
                line.push_str(start);
                line.push_str(end);
                what.push(line);
            }
        }
        what
    }
}

#[cfg(test)]
mod tests {
    use super::super::describe;
    use crate::scope::Scope;
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;

    /// An account.
    const DID: &str = "did:plc:abcdefghijklmnopqrstuvwx";

    /// The page's lines for a list, each group as `heading: item | item`.
    fn lines(list: &str) -> Vec<String> {
        for_account(list, None)
    }

    /// The same, for a page that is for this account.
    fn for_account(list: &str, me: Option<&str>) -> Vec<String> {
        let scopes: Vec<Scope<'_>> = list.split(' ').map(Scope::parse).collect();
        describe(&scopes, me)
            .into_iter()
            .map(|group| format!("{}: {}", group.heading, group.items.join(" | ")))
            .collect()
    }

    /// The one line of a list that comes to one, without its heading.
    fn line(scope: &str) -> String {
        let mut all = lines(scope);
        assert_eq!(all.len(), 1, "{all:?}");
        let line = all.remove(0);
        assert!(!line.contains(" | "), "{line}");
        line.split_once(": ").unwrap().1.into()
    }

    #[test]
    fn a_line_says_whose_spaces_of_which_type_and_called_what() {
        for (scope, heading, which) in [
            (
                "space:*?authority=*",
                "Reach every space you are in",
                "All of them, in any app, and those you join later",
            ),
            (
                "space:*?authority=*&skey=main",
                "Reach every space you are in",
                "Every space called \"main\" you are in, and those you join later",
            ),
            (
                "space:a.b.c?authority=*",
                "Reach spaces you share with others",
                "Every a.b.c space you are in, and those you join later",
            ),
            (
                "space:a.b.c?authority=*&skey=main",
                "Reach spaces you share with others",
                "Every a.b.c space called \"main\" you are in, and those you join later",
            ),
            (
                "space:a.b.c?authority=did:web:example.com",
                "Reach spaces you share with others",
                "The a.b.c spaces kept by example.com",
            ),
            (
                "space:a.b.c?authority=did:plc:abcdefghijklmnopqrstuvwx&skey=main",
                "Reach spaces you share with others",
                "The a.b.c space called \"main\" kept by did:plc:abcdefghijklmnopqrstuvwx",
            ),
            (
                "space:*?authority=did:web:example.com",
                "Reach spaces you share with others",
                "Every space kept by example.com",
            ),
            (
                "space:a.b.c",
                "Reach your own spaces",
                "Your own a.b.c spaces",
            ),
            (
                "space:a.b.c?skey=main",
                "Reach your own spaces",
                "Your own a.b.c space called \"main\"",
            ),
            ("space:*", "Reach your own spaces", "All your own spaces"),
        ] {
            let line = lines(scope).remove(0);
            let start = format!("{heading}: {which}: read everything ");
            assert!(line.starts_with(&start), "{scope}: {line}");
        }
    }

    #[test]
    fn a_line_says_what_can_be_read_written_and_managed_there() {
        for (scope, what) in [
            (
                "space:a.b.c",
                "read everything their members put there; see their settings and who is in them",
            ),
            (
                "space:a.b.c?skey=x",
                "read everything its members put there; see its settings and who is in it",
            ),
            (
                "space:a.b.c?action=read_self",
                "see which there are, and read what you put there; see their settings and who is \
                 in them",
            ),
            (
                "space:a.b.c?skey=x&action=read_self",
                "read what you put there; see its settings and who is in it",
            ),
            (
                "space:a.b.c?collection=x.y.z&collection=a.b.d&action=create",
                "create your own records there (a.b.d, x.y.z)",
            ),
            (
                "space:a.b.c?collection=*",
                "read everything their members put there; create, change and delete your own \
                 records there of every kind; see their settings and who is in them",
            ),
            (
                "space:a.b.c?action=read_self&manage=create&manage=update&manage=delete",
                "see which there are, and read what you put there; make new ones; see and change \
                 their settings and who is in them; delete them for everyone in them",
            ),
            (
                "space:a.b.c?skey=x&manage=update",
                "read everything its members put there; see and change its settings and who is in \
                 it",
            ),
            (
                "space:a.b.c?skey=x&action=read_self&manage=delete&manage=create",
                "read what you put there; make it; see its settings and who is in it; delete it \
                 for everyone in it",
            ),
            // What only writes or manages is shown nothing.
            (
                "space:a.b.c?collection=a.b.d&action=create&manage=create&manage=update",
                "create your own records there (a.b.d); make new ones; change their settings and \
                 who is in them",
            ),
            (
                "space:a.b.c?skey=x&action=create&manage=delete",
                "delete it for everyone in it",
            ),
        ] {
            let line = line(scope);
            let (_, said) = line.split_once(": ").unwrap();
            assert_eq!(said, what, "{scope}");
        }
    }

    #[test]
    fn only_of_a_space_the_account_keeps_is_it_said_that_it_is_managed_or_who_is_in_it() {
        assert_eq!(
            line("space:a.b.c?authority=*&action=read"),
            "Every a.b.c space you are in, and those you join later: read everything their members \
             put there; for those you keep yourself, see their settings and who is in them"
        );
        assert_eq!(
            line("space:a.b.c?authority=*&action=read_self&manage=update&manage=delete"),
            "Every a.b.c space you are in, and those you join later: see which there are, and \
             read what you put there; for those you keep yourself, see and change their settings \
             and who is in them; delete them for everyone in them"
        );
        assert_eq!(
            line("space:*?authority=*&skey=x&action=read_self&manage=create&manage=delete"),
            "Every space called \"x\" you are in, and those you join later: read what you put \
             there; make new ones of your own; for those you keep yourself, see their settings \
             and who is in them; delete them for everyone in them"
        );
        assert_eq!(
            line("space:a.b.c?authority=*&collection=a.b.d&action=create&manage=delete"),
            "Every a.b.c space you are in, and those you join later: create your own records \
             there (a.b.d); for those you keep yourself, delete them for everyone in them"
        );
    }

    #[test]
    fn of_a_named_account_it_is_said_unless_it_is_known_to_be_another() {
        let reads = format!("space:a.b.c?authority={DID}&skey=x&action=read");
        let manages = format!("space:a.b.c?authority={DID}&action=read_self&manage=update");
        // Whose account it is is not known before somebody has signed in.
        assert_eq!(
            line(&reads),
            format!(
                "The a.b.c space called \"x\" kept by {DID}: read everything its members put \
                 there; if that account is this one, see its settings and who is in it"
            )
        );
        assert_eq!(
            line(&manages),
            format!(
                "The a.b.c spaces kept by {DID}: see which there are, and read what you put \
                 there; if that account is this one, see and change their settings and who is in \
                 them"
            )
        );
        // On a page for that account they are its own.
        assert_eq!(
            for_account(&manages, Some(DID)),
            [
                "Reach your own spaces: Your own a.b.c spaces: see which there are, and read what \
                 you put there; see and change their settings and who is in them"
            ]
        );
        // On one for another, nothing of who is in them is shown to the app.
        let other = Some("did:plc:zzzzzzzzzzzzzzzzzzzzzzzz");
        assert_eq!(
            for_account(&reads, other),
            [format!(
                "Reach spaces you share with others: The a.b.c space called \"x\" kept by {DID}: \
                 read everything its members put there"
            )]
        );
        assert_eq!(
            for_account(&manages, other),
            [format!(
                "Reach spaces you share with others: The a.b.c spaces kept by {DID}: see which \
                 there are, and read what you put there; if that account is this one, change their \
                 settings and who is in them"
            )]
        );
    }

    #[test]
    fn scopes_for_the_same_spaces_make_one_line_with_all_they_give() {
        let list = "space:a.b.c?collection=a.b.d&action=create \
                    space:a.b.c?action=read_self&manage=create space:a.b.c?skey=x&action=read \
                    space?spaceType=a.b.c&collection=a.b.d&collection=a.b.e&action=delete \
                    space:a.b.c?authority=self&collection=a.b.f&action=create";
        assert_eq!(
            lines(list),
            [
                "Reach your own spaces: Your own a.b.c spaces: see which there are, and read what \
                 you put there; create and delete your own records there (a.b.d); delete your own \
                 records there (a.b.e); create your own records there (a.b.f); make new ones; see \
                 their settings and who is in them | Your own a.b.c space called \"x\": read \
                 everything its members put there; see its settings and who is in it"
            ]
        );
        // What may be done with every kind of record is not said again of one.
        assert_eq!(
            line(
                "space:a.b.c?collection=*&action=create space:a.b.c?collection=a.b.d&action=create"
            ),
            "Your own a.b.c spaces: create your own records there of every kind"
        );
    }

    #[test]
    fn a_scope_that_gives_nothing_is_not_said_to_give_something() {
        for scope in [
            "space:a.b.c?action=create",
            "space:a.b.c?action=update&action=delete&skey=x",
        ] {
            assert!(
                lines(scope)[0].starts_with(
                    "Asked for, but gives nothing the way it is written: Your own a.b.c space"
                ),
                "{scope}"
            );
        }
        // It could still list and manage them.
        assert!(!lines("space:a.b.c?action=create&manage=create")[0].contains("create"));
        // Beside one that gives something it has nothing to add.
        assert_eq!(
            line("space:a.b.c?action=create space:a.b.c?action=read"),
            "Your own a.b.c spaces: read everything their members put there; see their settings \
             and who is in them"
        );
    }

    #[test]
    fn every_space_is_a_warning_and_what_one_is_is_said_once() {
        let groups = |list: &str| {
            let scopes: Vec<Scope<'_>> = list.split(' ').map(Scope::parse).collect();
            describe(&scopes, None)
        };
        let all = groups("space:a.b.c space:*?authority=* space:a.b.c?authority=* repo:*");
        let graves: Vec<bool> = all.iter().map(|group| group.grave).collect();
        assert_eq!(graves, [true, false, false, false]);
        let notes: Vec<bool> = all.iter().map(|group| group.note.is_some()).collect();
        assert_eq!(notes, [true, false, false, false]);
        assert!(all[0].note.unwrap().ends_with("Few apps need it."));
        // A key narrows it by next to nothing. A type does, and so does whose
        // they are.
        for (list, grave) in [
            ("space:*?authority=*&skey=x", true),
            ("space:a.b.c?authority=*", false),
            ("space:*?authority=did:web:example.com", false),
            ("space:*", false),
        ] {
            let groups = groups(list);
            assert_eq!((groups.len(), groups[0].grave), (1, grave), "{list}");
            assert!(groups[0].note.unwrap().starts_with("A space is a place"));
        }
    }

    #[test]
    fn long_keys_and_long_lists_are_cut_with_a_word_that_they_were() {
        let long = line(&format!("space:a.b.c?skey={}", "k".repeat(512)));
        assert!(
            long.contains(&format!("called \"{}\u{2026}\"", "k".repeat(40))),
            "{long}"
        );
        let many: Vec<String> = (10..30).map(|n| format!("collection=a.b.c{n}")).collect();
        let many = line(&format!("space:a.b.c?{}&action=create", many.join("&")));
        assert!(many.ends_with("a.b.c16, a.b.c17 and 12 more)"), "{many}");
    }
}
