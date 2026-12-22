//! What a list of scopes means, in words for the person who has to say yes
//! or no to it.
//!
//! The page these go on is all that stands between an account and an app
//! that asks for too much. So every scope that would be given has a part in
//! some line, and where a short line cannot be exact it says more than the
//! scope gives, never less. Only a long list of methods is cut, and then it
//! says how many more there are: the page has the scopes themselves for
//! whoever wants them all.

use super::{AccountAction, AccountAttr, Action, Actions, IdentityAttr, Scope, is_chat};
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

/// How many methods of one service are named before the rest are counted.
const METHODS_NAMED: usize = 8;
/// How much of an unknown scope's kind goes on the page, in characters.
/// Room for `offline_access`, the longest that is likely.
const MAX_KIND: usize = 16;
/// How much of a media type goes on the page, in characters. Those of office
/// documents are the longest in use, at a little over 70.
const MAX_TYPE: usize = 80;
/// What is said of scopes for things no app can do here yet. An app keeps
/// what it is given for as long as it is signed in, so it is asked all the
/// same.
const NOT_YET: &str = "This server cannot do this for an app yet. An app you allow it now could \
                       once the server can.";

/// A few lines under one heading. All of it is plain text, some of it the
/// app's own, and has to be escaped to go into HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// What the app could do, or for the last group that it could not.
    pub heading: &'static str,
    /// To what, a line for each. There is always at least one.
    pub items: Vec<String>,
    /// What there is to know of them all, if this server has less to give
    /// than they say.
    pub note: Option<&'static str>,
}

/// Says what an app could do with these scopes: whose account it is first,
/// then the gravest.
///
/// What it asked for and would not be given has a group of its own at the
/// end. That is where a permission set goes too, since an `include:` scope
/// itself gives nothing: take those out first, and describe each by itself
/// with the scopes it stands for. Only the kind of each is said there. The
/// rest of an unknown scope can be anything its app cared to write.
pub fn describe(scopes: &[Scope<'_>]) -> Vec<Group> {
    let mut who = Vec::new();
    let mut nearly_all = Vec::new();
    let mut files = Vec::new();
    let mut email = Vec::new();
    let mut account = Vec::new();
    let mut identity = Vec::new();
    let mut not_given = Vec::new();
    // Collections with what may be done in each, and services with the
    // methods that may be called there.
    let mut records: Vec<(Cow<'_, str>, Actions)> = Vec::new();
    let mut calls: Vec<(Cow<'_, str>, Cow<'_, str>)> = Vec::new();
    let mut chat = false;
    let mut preferences = false;
    for scope in scopes {
        match scope {
            Scope::Atproto => add(
                &mut who,
                "Your handle and your account's permanent id, which are public",
            ),
            Scope::Generic => {
                for line in [
                    "Create, change and delete anything in it: posts, likes, follows, your \
                     profile, and what every other app keeps there",
                    "Upload files of any kind",
                    "Read and change your private preferences",
                    "Act as you at nearly any other service, Bluesky among them",
                ] {
                    add(&mut nearly_all, line);
                }
            }
            Scope::Email => add(&mut email, "See it"),
            Scope::Chat => chat = true,
            Scope::Repo {
                collections,
                actions,
            } => records.extend(collections.iter().map(|name| (name, *actions))),
            Scope::Rpc { methods, aud } => {
                for method in methods.iter() {
                    // "Any method" of the service the messages are on is
                    // the messages, though it does not say so.
                    let did = aud.split('#').next().unwrap_or_default();
                    chat |= is_chat(&method)
                        || (method == "*" && did.eq_ignore_ascii_case("did:web:api.bsky.chat"));
                    // The preferences are kept here, and private. Said only by
                    // the name of the method, they could be among those cut.
                    if [
                        "*",
                        "app.bsky.actor.getPreferences",
                        "app.bsky.actor.putPreferences",
                    ]
                    .contains(&&*method)
                        && ["*", "did:web:api.bsky.app#bsky_appview"].contains(&&**aud)
                    {
                        preferences = true;
                    }
                    calls.push((Cow::Borrowed(aud), method));
                }
            }
            Scope::Blob { types } => {
                for accept in types.iter() {
                    add(&mut files, &file_type(&accept.to_ascii_lowercase()));
                }
            }
            Scope::Account { attr, action } => match (attr, action) {
                (AccountAttr::Email, AccountAction::Read) => add(&mut email, "See it"),
                (AccountAttr::Email, AccountAction::Manage) => {
                    add(&mut email, "See it and change it")
                }
                (AccountAttr::Repo, AccountAction::Read) => {
                    add(&mut account, "See the state of its records")
                }
                (AccountAttr::Repo, AccountAction::Manage) => add(
                    &mut account,
                    "Replace everything in it with records from elsewhere",
                ),
                (AccountAttr::Status, AccountAction::Read) => {
                    add(&mut account, "See whether it is active")
                }
                (AccountAttr::Status, AccountAction::Manage) => {
                    add(&mut account, "Switch it off and on")
                }
            },
            Scope::Identity(IdentityAttr::Handle) => add(&mut identity, "Your handle"),
            Scope::Identity(IdentityAttr::All) => add(
                &mut identity,
                "All of it: your handle, your keys, and which server your account is on. An app \
                 with this could take your account from you for good",
            ),
            Scope::Include(_) => add(&mut not_given, "include"),
            Scope::Unknown(text) => add(&mut not_given, &kind(text)),
        }
    }
    let mut messages = Vec::new();
    if chat {
        add(&mut messages, "Your private messages on Bluesky");
    }
    let mut private = Vec::new();
    if preferences && nearly_all.is_empty() {
        add(
            &mut private,
            "Those of the Bluesky app, such as the words you mute, which are kept on this server",
        );
    }
    // Said already, and more, and a list of a few kinds of record after it
    // would read as if it were only those.
    if !nearly_all.is_empty() {
        records.clear();
        files.clear();
    }
    [
        ("Know which account is yours", who, None),
        ("Change who you are on the network", identity, Some(NOT_YET)),
        (
            "Do nearly everything in your account that an app password can",
            nearly_all,
            None,
        ),
        ("Reach the account itself", account, Some(NOT_YET)),
        (
            "Reach your email address",
            email,
            Some("This server keeps no email address."),
        ),
        ("Read and send private messages", messages, None),
        ("Reach your private preferences", private, None),
        ("Write to your account", describe_records(records), None),
        ("Upload files", files, None),
        (
            "Act as you at other services, and see what only you can see there",
            describe_calls(calls),
            None,
        ),
        (
            "Asked for, but not given, since this server does not have it or cannot read it",
            not_given,
            None,
        ),
    ]
    .into_iter()
    .filter(|(_, items, _)| !items.is_empty())
    .map(|(heading, items, note)| Group {
        heading,
        items,
        note,
    })
    .collect()
}

/// Adds a line that is not there yet. The lists this is used for are short,
/// or come from what an app asked for, which is.
fn add(items: &mut Vec<String>, line: &str) {
    if !items.iter().any(|item| item == line) {
        items.push(line.into());
    }
}

/// The kind of a scope this server does not know: what comes before the
/// first `:` or `?`, which is whatever the app wrote too.
fn kind(scope: &str) -> String {
    match scope.split([':', '?']).next() {
        Some("") | None => "\u{2026}".into(),
        Some(kind) => cut(kind, MAX_KIND),
    }
}

/// The first `most` characters of an app's own words, with a mark if there
/// were more.
fn cut(words: &str, most: usize) -> String {
    let mut out: String = words.chars().take(most).collect();
    if out.len() < words.len() {
        out.push('\u{2026}');
    }
    out
}

/// A line for each collection, with everything that may be done in it
/// whichever scopes said so.
fn describe_records(mut records: Vec<(Cow<'_, str>, Actions)>) -> Vec<String> {
    records.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut lines = Vec::new();
    let mut in_all = Actions::NONE;
    for same in records.chunk_by(|a, b| a.0 == b.0) {
        let Some((collection, _)) = same.first() else {
            continue;
        };
        let actions = same
            .iter()
            .fold(Actions::NONE, |all, (_, some)| Actions(all.0 | some.0));
        // `*` sorts before any name, so what may be done everywhere is
        // known by the time the others come, and is not said again.
        if collection == "*" {
            in_all = actions;
        } else if Action::ALL
            .into_iter()
            .all(|action| in_all.has(action) || !actions.has(action))
        {
            continue;
        }
        let mut line = String::from(match actions.0 {
            1 => "Create ",
            2 => "Change ",
            3 => "Create and change ",
            4 => "Delete ",
            5 => "Create and delete ",
            6 => "Change and delete ",
            _ => "Create, change and delete ",
        });
        match &**collection {
            "*" => line.push_str("records of every kind, whichever app they belong to"),
            "app.bsky.actor.profile" => line.push_str("your Bluesky profile"),
            "app.bsky.feed.like" => line.push_str("likes on Bluesky"),
            "app.bsky.feed.post" => line.push_str("posts on Bluesky"),
            "app.bsky.feed.repost" => line.push_str("reposts on Bluesky"),
            "app.bsky.graph.block" => line.push_str("blocks on Bluesky"),
            "app.bsky.graph.follow" => line.push_str("follows on Bluesky"),
            "app.bsky.graph.list" => line.push_str("lists on Bluesky"),
            other => {
                line.push_str(other);
                line.push_str(" records");
            }
        }
        lines.push(line);
    }
    lines
}

/// What a media type is, in a word if there is one.
fn file_type(accept: &str) -> String {
    match accept {
        "*/*" => "Files of any kind".into(),
        "image/*" => "Pictures".into(),
        "video/*" => "Videos".into(),
        "audio/*" => "Sound".into(),
        other => {
            let mut line = String::from("Files of type ");
            line.push_str(&cut(other, MAX_TYPE));
            line
        }
    }
}

/// A line for each service, with the methods that may be called there.
fn describe_calls(mut calls: Vec<(Cow<'_, str>, Cow<'_, str>)>) -> Vec<String> {
    calls.sort_unstable();
    calls.dedup();
    let mut lines = Vec::new();
    for same in calls.chunk_by(|a, b| a.0 == b.0) {
        let Some((aud, first)) = same.first() else {
            continue;
        };
        let mut line = String::from("At ");
        let did = aud.split('#').next().unwrap_or_default();
        match did.strip_prefix("did:web:") {
            _ if did == "*" => line.push_str("any service at all"),
            Some("api.bsky.app") => line.push_str("Bluesky (api.bsky.app)"),
            Some("api.bsky.chat") => line.push_str("Bluesky's private messages (api.bsky.chat)"),
            Some(host) => line.push_str(host),
            None => line.push_str(did),
        }
        line.push_str(": ");
        if first == "*" {
            line.push_str("everything it offers");
        } else {
            for (at, (_, method)) in same.iter().take(METHODS_NAMED).enumerate() {
                if at > 0 {
                    line.push_str(", ");
                }
                line.push_str(method);
            }
            let more = same.len().saturating_sub(METHODS_NAMED);
            if more > 0 {
                line.push_str(" and ");
                line.push_str(&alloc::string::ToString::to_string(&more));
                line.push_str(" more");
            }
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page's lines for a list, each group as `heading: item; item`.
    fn lines(list: &str) -> Vec<String> {
        let scopes: Vec<Scope<'_>> = list.split(' ').map(Scope::parse).collect();
        describe(&scopes)
            .into_iter()
            .map(|group| alloc::format!("{}: {}", group.heading, group.items.join("; ")))
            .collect()
    }

    #[test]
    fn signing_in_alone_says_so_and_no_more() {
        assert_eq!(
            lines("atproto"),
            [
                "Know which account is yours: Your handle and your account's permanent id, \
                 which are public"
            ]
        );
    }

    #[test]
    fn nearly_everything_is_said_to_be_nearly_everything() {
        let all = lines("atproto transition:generic repo:a.b.c blob:image/* transition:chat.bsky");
        // The two that it takes in are not said again as if they were all.
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(
            all[1].starts_with("Do nearly everything in your account that an app password can")
        );
        assert!(all[1].contains("delete anything in it"));
        assert!(all[2].contains("private messages"));
    }

    #[test]
    fn records_are_said_by_collection_whichever_scopes_they_came_from() {
        assert_eq!(
            lines(
                "repo:app.bsky.feed.post?action=create repo:com.example.thing \
                 repo?collection=app.bsky.feed.post&collection=app.bsky.feed.like&action=delete"
            ),
            ["Write to your account: Delete likes on Bluesky; \
                 Create and delete posts on Bluesky; \
                 Create, change and delete com.example.thing records"]
        );
        // What may be done everywhere goes without saying in one place.
        assert_eq!(
            lines("repo:a.b.c?action=create repo:a.b.d repo:*?action=create&action=update"),
            [
                "Write to your account: Create and change records of every kind, whichever app \
                 they belong to; Create, change and delete a.b.d records"
            ]
        );
    }

    #[test]
    fn services_are_said_one_by_one() {
        assert_eq!(
            lines(
                "rpc:a.b.d?aud=did:web:example.com%23x rpc:a.b.c?aud=did:web:example.com%23x \
                 rpc:a.b.c?aud=* rpc:*?aud=did:web:api.bsky.app%23bsky_appview"
            ),
            [
                "Reach your private preferences: Those of the Bluesky app, such as the words you \
                 mute, which are kept on this server",
                "Act as you at other services, and see what only you can see there: \
                 At any service at all: a.b.c; \
                 At Bluesky (api.bsky.app): everything it offers; \
                 At example.com: a.b.c, a.b.d"
            ]
        );
        let many: Vec<String> = (10..30).map(|n| alloc::format!("lxm=a.b.c{n}")).collect();
        let line = lines(&alloc::format!("rpc?{}&aud=*", many.join("&"))).remove(0);
        assert!(line.contains("a.b.c10, a.b.c11"), "{line}");
        assert!(line.ends_with("a.b.c17 and 12 more"), "{line}");
    }

    #[test]
    fn preferences_are_named_however_they_are_asked_for_and_only_then() {
        let said = |list: &str| {
            let is = |line: &String| line.starts_with("Reach your private preferences");
            lines(list).iter().filter(|line| is(line)).count()
        };
        for list in [
            "rpc:app.bsky.actor.getPreferences?aud=*",
            "rpc:app.bsky.actor.putPreferences?aud=did:web:api.bsky.app%23bsky_appview",
            "rpc:*?aud=did:web:api.bsky.app%23bsky_appview",
        ] {
            assert_eq!(said(list), 1, "{list}");
        }
        for list in [
            "transition:generic rpc:app.bsky.actor.getPreferences?aud=*",
            "rpc:*?aud=did:web:example.com%23x",
            "rpc:app.bsky.actor.getPreferences?aud=did:web:example.com%23x",
            "rpc:app.bsky.actor.getProfile?aud=*",
        ] {
            assert_eq!(said(list), 0, "{list}");
        }
    }

    #[test]
    fn private_messages_are_named_however_they_are_asked_for() {
        for list in [
            "transition:chat.bsky",
            "rpc:chat.bsky.convo.getLog?aud=*",
            "rpc:Chat.bsky.convo.getLog?aud=did:web:example.com%23x",
            "rpc:*?aud=did:web:api.bsky.chat%23bsky_chat",
            "rpc:*?aud=did:web:API.bsky.chat%23x",
        ] {
            assert!(
                lines(list)[0].starts_with("Read and send private messages"),
                "{list}"
            );
        }
        for list in ["transition:generic", "rpc:*?aud=did:web:api.bsky.app%23x"] {
            let lines = lines(list);
            assert!(!lines.iter().any(|l| l.contains("messages")), "{lines:?}");
        }
    }

    #[test]
    fn what_could_cost_the_account_comes_before_all_but_its_name() {
        let lines = lines(
            "atproto transition:generic account:email account:repo?action=manage \
             transition:email account:status identity:handle identity:*",
        );
        assert_eq!(lines.len(), 5, "{lines:?}");
        assert!(lines[1].starts_with("Change who you are on the network: Your handle; All of it"));
        assert!(lines[1].contains("take your account from you"));
        assert_eq!(
            lines[3],
            "Reach the account itself: Replace everything in it with records from elsewhere; \
             See whether it is active"
        );
        assert_eq!(lines[4], "Reach your email address: See it");
    }

    /// An app asks for these as it would of any server, and no method here
    /// takes them.
    #[test]
    fn what_this_server_cannot_do_yet_is_said_to_be_so() {
        let scopes = "atproto transition:generic account:email?action=manage account:status \
                      identity:handle transition:chat.bsky repo:a.b.c blob:*/* rpc:a.b.c?aud=* x"
            .split(' ')
            .map(Scope::parse)
            .collect::<Vec<_>>();
        let noted: Vec<_> = describe(&scopes)
            .into_iter()
            .filter_map(|group| Some((group.heading, group.note?)))
            .collect();
        assert_eq!(
            noted,
            [
                ("Change who you are on the network", NOT_YET),
                ("Reach the account itself", NOT_YET),
                (
                    "Reach your email address",
                    "This server keeps no email address."
                ),
            ]
        );
    }

    /// An app can write what it likes in a scope that is not one, so the page
    /// says what kind it is of and not the rest.
    #[test]
    fn what_will_not_be_given_is_said_by_its_kind() {
        assert_eq!(
            lines(
                "blob?accept=Image/*&accept=text/x blob:*/* space:a.b.c?skey=%41 space:a.b.d \
                 repo:Checked_by_your_server space?x openid"
            ),
            [
                "Upload files: Pictures; Files of type text/x; Files of any kind",
                "Asked for, but not given, since this server does not have it or cannot read it: \
                 space; repo; openid"
            ]
        );
        assert_eq!(
            lines("This-app-is-safe,and-your-server-says-so :x"),
            [
                "Asked for, but not given, since this server does not have it or cannot read it: \
                 This-app-is-safe\u{2026}; \u{2026}"
            ]
        );
    }

    #[test]
    fn a_kind_of_file_is_named_in_a_line_of_its_own_and_no_longer() {
        let long = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
        assert_eq!(
            lines(&alloc::format!("blob:{long}")),
            [alloc::format!("Upload files: Files of type {long}")]
        );
        let line = lines(&alloc::format!("blob:a/{}", "b".repeat(8000))).remove(0);
        assert!(line.len() < 120, "{} characters", line.len());
        assert!(line.ends_with("bb\u{2026}"));
    }

    /// Each scope that gives anything leaves a line behind, whatever else is
    /// on the list, unless another line says as much and more.
    #[test]
    fn nothing_that_is_given_goes_unsaid() {
        let all = [
            "atproto",
            "transition:generic",
            "transition:email",
            "transition:chat.bsky",
            "repo:*",
            "repo:a.b.c?action=update",
            "rpc:*?aud=did:plc:abcdefghijklmnopqrstuvwx%23x",
            "rpc:a.b.c?aud=*",
            "blob:audio/*",
            "blob:video/*",
            "account:email",
            "account:email?action=manage",
            "account:repo",
            "account:repo?action=manage",
            "account:status",
            "account:status?action=manage",
            "identity:handle",
            "identity:*",
        ];
        let items = |scopes: &[&str]| -> Vec<String> {
            let scopes: Vec<_> = scopes.iter().map(|s| Scope::parse(s)).collect();
            describe(&scopes)
                .into_iter()
                .inspect(|group| assert!(!group.heading.starts_with("Asked for")))
                .flat_map(|group| group.items)
                .collect()
        };
        for scope in all {
            let alone = items(&[scope]);
            assert!(!alone.is_empty(), "{scope}");
            for other in all {
                let covered = match other {
                    "transition:generic" => scope.starts_with("repo") || scope.starts_with("blob"),
                    "repo:*" => scope.starts_with("repo"),
                    _ => false,
                };
                for both in [items(&[scope, other]), items(&[other, scope])] {
                    assert!(
                        covered || alone.iter().all(|item| both.contains(item)),
                        "{scope} beside {other}: {both:?}"
                    );
                }
            }
        }
    }
}
