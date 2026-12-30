//! A page of somebody's own: their profile, their posts and the pictures in them, for anybody
//! who opens the address of their handle, and a feed of the same for whoever would rather be
//! told of new ones than come by.
//!
//! There is none until its owner switches it on, in the settings. All that it shows is public
//! already, by methods that programs ask. The page makes it easy to find, and each who comes
//! by takes something from the battery: so it can be kept for a while, a feed that has not
//! changed is not sent again, and while the server saves power the page loads no pictures.
//!
//! It is at `/@` and the handle, or the DID, at this server's own name, and at the handle's
//! too if that leads here. Below it are `/feed`, `/post/` and a key, and `/picture/` and a CID.
//!
//! An account can ask apps not to show it to people who are not signed in. That is kept to
//! here as well, whether it was said before the page was switched on or after.
//!
//! Like the front door, this is drawn with the store in hand.

use super::html::{Html, KEEP};
use super::post::{On, Post, SIGNED_IN_ONLY, blob, labels, read, text};
use super::{anybodys_own, cut, host_of, name_of, named, tidy};
use crate::respond::{App, Body, Failure, Response};
use solarpds_drisl::{Cid, Value};
use solarpds_http::{Request, single};
use solarpds_store::{Account, Error, PowerState, Store};
use solarpds_syntax::RecordKey;

/// How many posts a page has, and a feed.
const POSTS: usize = 20;

/// How many records are looked at for one page. Of somebody who mostly answers others, few are
/// shown.
const LOOKED_AT: usize = 200;

/// How many pages the front door names.
const NAMED: usize = 50;

/// For how long a picture is good, in seconds as a header has it. Under this address there is
/// never another.
const KEEP_PICTURE: &str = "public, max-age=86400, immutable";

/// Kinds of picture that a browser draws and runs nothing in.
const DRAWN: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/gif",
    "image/avif",
];

/// Whose page it is.
pub(super) struct Own {
    account: Account,
    /// What they are called there.
    name: String,
    profile: Value,
}

/// The path of an account's page.
pub(super) fn path_of(account: &Account) -> String {
    format!("/@{}", name_of(account))
}

/// What an account says of itself, or nothing.
fn profile(store: &Store, account: &Account) -> Result<Value, Error> {
    let kept = store.record(account, "app.bsky.actor.profile", "self")?;
    Ok(kept
        .and_then(|kept| read(&kept.bytes))
        .unwrap_or(Value::Null))
}

/// Whether an account asks apps not to show it to people who are not signed in.
pub(super) fn is_for_signed_in(store: &Store, account: &Account) -> Result<bool, Error> {
    Ok(labels(&profile(store, account)?).any(|label| label == SIGNED_IN_ONLY))
}

/// The page of the account that this names, if there is one for anybody to see.
fn find(store: &Store, name: &str) -> Result<Option<Own>, Error> {
    let Some(account) = named(store, name)? else {
        return Ok(None);
    };
    if !store.has_page(&account)? || store.account_status(&account)?.is_some() {
        return Ok(None);
    }
    let profile = profile(store, &account)?;
    if labels(&profile).any(|label| label == SIGNED_IN_ONLY) {
        return Ok(None);
    }
    let name = text(profile.get("displayName")).unwrap_or_default();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = match &*name {
        "" => name_of(&account),
        name => name,
    };
    Ok(Some(Own {
        name: cut(name, 100).into_owned(),
        account,
        profile,
    }))
}

/// The pages that there are, for the front door: the path of each, and whose it is.
pub(super) fn pages(store: &Store) -> Result<Vec<(String, String)>, Error> {
    let mut pages = Vec::new();
    for did in store.pages()?.into_iter().take(NAMED) {
        if let Some(own) = find(store, &did)? {
            pages.push((path_of(&own.account), own.name));
        }
    }
    Ok(pages)
}

/// Hands the posts of an account to `each`, from the newest on or from the one before this key,
/// until there are enough or `each` says so. Gives back how many there were, and the key to go
/// on from if there may be more.
///
/// They are read one at a time: all of a page at once could be more than a small box has room
/// for.
fn posts(
    store: &Store,
    account: &Account,
    before: Option<&str>,
    mut each: impl FnMut(&Post) -> bool,
) -> Result<(usize, Option<String>), Error> {
    let (mut shown, mut goes_on) = (0, true);
    let mut last = String::new();
    let kind = "app.bsky.feed.post";
    let looked = store.list_records(account, kind, before, true, LOOKED_AT, |rkey, _, bytes| {
        last.clear();
        last.push_str(rkey);
        if let Some(post) = Post::read(&account.did, rkey, bytes) {
            shown += 1;
            goes_on = each(&post) && shown < POSTS;
        }
        goes_on
    })?;
    let is_more = !goes_on || looked == LOOKED_AT;
    Ok((shown, is_more.then_some(last)))
}

/// Answers whoever asks for a page of somebody's own or for what belongs to one. `host` is the
/// name that this server was asked by, if it was asked for what is at the root of that. Nothing,
/// if there is no such page: whether there is such an account is not said.
pub(crate) fn own(
    app: &App,
    request: &Request<'_>,
    host: Option<&str>,
) -> Result<Option<Response>, Failure> {
    let store = app.store();
    let origin = app.oauth().origin.as_str();
    let (name, rest) = match host {
        // There the front door is, whoever has that name as a handle.
        Some(host) if host.eq_ignore_ascii_case(host_of(origin)) => return Ok(None),
        Some(host) => (host, ""),
        None => {
            let path = request.path;
            let named = path.strip_prefix("/@").or(path.strip_prefix("/%40"));
            let named = named.unwrap_or_default();
            named.split_once('/').unwrap_or((named, ""))
        }
    };
    let Some(own) = find(store, &tidy(name))? else {
        return Ok(None);
    };
    let (kind, which) = rest.split_once('/').unwrap_or((rest, ""));
    match (kind, which) {
        ("", "") => {
            let before = request
                .query
                .and_then(|query| single(query, "before").ok().flatten());
            let before = before.as_deref().filter(|key| RecordKey::new(key).is_ok());
            Ok(Some(shown(app, &own, before)?))
        }
        ("feed", "") => Ok(Some(feed(origin, store, request, &own)?)),
        ("post", key) if RecordKey::new(key).is_ok() => {
            let kept = store.record(&own.account, "app.bsky.feed.post", key)?;
            let post = kept.and_then(|kept| Post::read(&own.account.did, key, &kept.bytes));
            Ok(post.map(|post| one(app, &own, &post)))
        }
        ("picture", cid) => match Cid::parse(cid) {
            Ok(cid) => picture(store, request, &own, &cid),
            Err(_) => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Whether pictures are loaded: only while the server is awake.
fn loads(app: &App) -> bool {
    let power = app.store().power();
    power.is_ok_and(|power| power.state == PowerState::Awake)
}

/// Writes a post on a page.
fn article(html: &mut Html, post: &Post, on: &On<'_>) {
    html.put("<article>");
    post.write(html, on);
    post.when(html, on);
    html.put("</article>");
}

/// The page itself.
fn shown(app: &App, own: &Own, before: Option<&str>) -> Result<Response, Error> {
    let at = path_of(&own.account);
    let did = own.account.did.as_str();
    let on = On {
        base: "",
        at: &at,
        did,
        loads: loads(app),
    };
    let mut html = Html::new();
    html.put("<div class=\"me\">");
    let is_warned = labels(&own.profile).next().is_some();
    if let Some(face) = blob(own.profile.get("avatar")).filter(|_| on.loads && !is_warned) {
        html.fill(
            "<img src=\"\u{1}/picture/\u{1}\" alt=\"\">",
            &[&at, &face.to_string()],
        );
    }
    html.put("<div><h1 dir=\"auto\">").words(&own.name).fill(
        "</h1><code>@\u{1}</code></div></div>",
        &[name_of(&own.account)],
    );
    let about = text(own.profile.get("description")).unwrap_or_default();
    if before.is_none() && !about.is_empty() {
        html.put("<p dir=\"auto\">")
            .lines(&cut(about, 2560))
            .put("</p>");
    }
    html.fill(
        "<p class=\"r\"><a href=\"\u{1}/feed\">Follow in a feed reader</a><a href=\"https://bsky.app/profile/\u{1}\">On Bluesky</a></p>",
        &[&at, did],
    );
    if !on.loads {
        html.put(
            "<p class=\"set\">This server is saving power, so no picture is loaded by itself.</p>",
        );
    }
    let (shown, more) = posts(app.store(), &own.account, before, |post| {
        article(&mut html, post, &on);
        !html.is_long()
    })?;
    if shown == 0 {
        html.put(match (&more, before) {
            (Some(_), _) => "<p>Only answers to others are here, which are not shown.</p>",
            (None, Some(_)) => "<p>There is nothing older.</p>",
            (None, None) => "<p>There are no posts yet.</p>",
        });
    }
    if let Some(key) = more {
        html.fill(
            "<p><a class=\"b\" href=\"\u{1}?before=\u{1}\">Older posts</a></p>",
            &[&at, &key],
        );
    }
    Ok(anybodys_own(app, &own.name, &format!("{at}/feed"), html))
}

/// A page with one post, which is what others can link to.
fn one(app: &App, own: &Own, post: &Post) -> Response {
    let at = path_of(&own.account);
    let on = On {
        base: "",
        at: &at,
        did: &own.account.did,
        loads: loads(app),
    };
    let mut html = Html::new();
    html.fill("<p><a href=\"\u{1}\">", &[&at])
        .words(&own.name)
        .put("</a></p>");
    article(&mut html, post, &on);
    let title = format!("{}: {}", own.name, post.title());
    anybodys_own(app, &title, &format!("{at}/feed"), html)
}

/// Whether whoever asks has what goes by this tag already.
fn is_had(request: &Request<'_>, tag: &str) -> bool {
    request.header("if-none-match").is_some_and(|had| {
        had.split(',')
            .any(|had| had.trim().trim_start_matches("W/") == tag)
    })
}

/// The feed, as Atom has one (RFC 4287).
///
/// What names a post in it is its address by the DID, which stays when the handle changes: by
/// another name, a reader would take all of them for new.
fn feed(origin: &str, store: &Store, request: &Request<'_>, own: &Own) -> Result<Response, Error> {
    // It changes with the records, with the handle, and with the program that writes it.
    let tag = format!(
        "\"{}-{}-{}\"",
        own.account.rev,
        name_of(&own.account),
        env!("CARGO_PKG_VERSION")
    );
    let headers = vec![
        ("content-type", "application/atom+xml; charset=utf-8".into()),
        ("cache-control", KEEP.into()),
        ("etag", tag.clone().into()),
        ("x-robots-tag", "noindex".into()),
    ];
    if is_had(request, &tag) {
        return Ok(Response {
            status: 304,
            headers,
            body: Body::Bytes(Vec::new()),
        });
    }
    let at = path_of(&own.account);
    let did = own.account.did.as_str();
    let on = On {
        base: origin,
        at: &at,
        did,
        loads: true,
    };
    let mut xml = Html::new();
    xml.put("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>")
        .words(&own.name)
        .put("</title><author><name>")
        .words(&own.name)
        .fill(
            "</name></author><id>\u{1}/@\u{1}</id><link href=\"\u{1}\u{1}\"/><link rel=\"self\" type=\"application/atom+xml\" href=\"\u{1}\u{1}/feed\"/>",
            &[origin, did, origin, &at, origin, &at],
        );
    let mut newest = None;
    posts(store, &own.account, None, |post| {
        let written = post.written();
        let mut html = Html::new();
        post.write(&mut html, &on);
        xml.put("<entry><title>")
            .words(&post.title())
            .fill(
                "</title><id>\u{1}/@\u{1}/post/\u{1}</id><link href=\"\u{1}\u{1}/post/\u{1}\"/><published>\u{1}</published><updated>\u{1}</updated><content type=\"html\">",
                &[
                    origin, did, &post.rkey, origin, &at, &post.rkey, &written, &written,
                ],
            )
            .quote(&html)
            .put("</content></entry>");
        newest.get_or_insert(written);
        !xml.is_long()
    })?;
    // In what order these come says nothing, and only now is it known.
    let newest =
        newest.unwrap_or_else(|| solarpds_repo::datetime(own.account.rev.timestamp_micros()));
    xml.fill("<updated>\u{1}</updated></feed>\n", &[&newest]);
    Ok(Response {
        status: 200,
        headers,
        body: xml.body(),
    })
}

/// A picture of the account, to be looked at and not kept as a file. Others may show it, as a
/// feed reader does.
fn picture(
    store: &Store,
    request: &Request<'_>,
    own: &Own,
    cid: &Cid,
) -> Result<Option<Response>, Failure> {
    let Some(blob) = store.blob(&own.account, cid)? else {
        return Ok(None);
    };
    let Some(kind) = DRAWN.into_iter().find(|kind| *kind == blob.mime) else {
        return Ok(None);
    };
    let tag = format!("\"{cid}\"");
    let is_had = is_had(request, &tag);
    Ok(Some(Response {
        status: if is_had { 304 } else { 200 },
        headers: vec![
            ("content-type", kind.into()),
            ("cache-control", KEEP_PICTURE.into()),
            ("etag", tag.into()),
            ("cross-origin-resource-policy", "cross-origin".into()),
            ("x-robots-tag", "noindex".into()),
            (
                "content-security-policy",
                "default-src 'none'; sandbox".into(),
            ),
        ],
        body: if is_had {
            Body::Bytes(Vec::new())
        } else {
            Body::Blob(blob.path, blob.size)
        },
    }))
}
