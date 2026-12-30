//! A page of somebody's own: their profile, their posts and the pictures in them, for anybody
//! who opens the address of their handle, and a feed of the same for whoever would rather be
//! told of new ones than come by.
//!
//! There is none until its owner switches it on, in the settings. All that it shows is public
//! already, by methods that programs ask. The page makes it easy to find, and each who comes
//! by takes something from the battery: so it can be kept for a while, a feed that has not
//! changed is not sent again, and unless the server is awake the page loads no pictures.
//!
//! It is at `/@` and the handle, or the DID, at this server's own name, and at the handle's
//! too if that leads here. Below it are `/feed`, `/post/` and a key, and `/picture/` and a CID.
//!
//! An account can ask apps not to show it to people who are not signed in. That is kept to
//! here as well, whether it was said before the page was switched on or after.
//!
//! Like the front door, this is drawn with the store in hand.

use super::html::{Html, KEEP};
use super::post::{
    DRAWN, MOST, On, Post, SIGNED_IN_ONLY, blob, is_blank, labels, one_line, read, text,
};
use super::{anybodys_own, cut, host_of, name_of, named, tidy};
use crate::respond::{App, Body, Failure, Response, host_name};
use solarpds_drisl::{Cid, Value};
use solarpds_http::{Request, single};
use solarpds_store::{Account, Error, PowerState, Store};
use solarpds_syntax::RecordKey;

/// How many posts a page has, and a feed.
const POSTS: usize = 20;

/// How many records are looked at for one page, and how many bytes of them, about. Of somebody
/// who mostly answers others few are shown, and nobody else is answered meanwhile.
const LOOKED_AT: usize = 500;
const READ: usize = 1024 * 1024;

/// The collection that posts are in.
const POST: &str = "app.bsky.feed.post";

/// How many pages the front door names.
const NAMED: usize = 50;

/// For how long a picture is good, in seconds as a header has it. Under this address there is
/// never another.
const KEEP_PICTURE: &str = "public, max-age=86400, immutable";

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

/// Where an account's page is under whatever handle it has or will have: what a feed reader
/// is given, since nobody tells it of another handle.
fn lasting_path(account: &Account) -> String {
    format!("/@{}", account.did)
}

/// The address of the feed that goes with a page.
fn feed_of(own: &Own) -> String {
    lasting_path(&own.account) + "/feed"
}

/// Why nobody is shown a page that is switched on, if that is so.
const IS_OFF: &str = "The account is off, and is shown to nobody until it is on.";
const FOR_SIGNED_IN: &str = "Your profile asks apps not to show you to people who are not signed in, and this server keeps to that as well. In the Bluesky app that is switched in the settings, under privacy and security.";
const NOT_READ: &str = "Your profile is larger than this server reads for a page, so it cannot tell whether you want to be shown to people who are not signed in.";

/// What an account says of itself, if a page may be made of it, or else why not. Whoever has
/// said nothing has said nothing against it.
fn profile(store: &Store, account: &Account) -> Result<Result<Value, &'static str>, Error> {
    if store.account_status(account)?.is_some() {
        return Ok(Err(IS_OFF));
    }
    let kept = store.record_up_to(account, "app.bsky.actor.profile", "self", MOST)?;
    let Some(kept) = kept else {
        return Ok(Ok(Value::Null));
    };
    let Some(profile) = kept.as_deref().and_then(read) else {
        return Ok(Err(NOT_READ));
    };
    if labels(&profile).any(|label| label == SIGNED_IN_ONLY) {
        return Ok(Err(FOR_SIGNED_IN));
    }
    Ok(Ok(profile))
}

/// Why nobody would be shown the page of an account, for its owner to read, or nothing if
/// anybody would.
pub(super) fn why_unseen(store: &Store, account: &Account) -> Result<Option<&'static str>, Error> {
    Ok(profile(store, account)?.err())
}

/// The page of the account that this names, if there is one for anybody to see.
fn find(store: &Store, name: &str) -> Result<Option<Own>, Error> {
    let Some(account) = named(store, name)? else {
        return Ok(None);
    };
    if !store.has_page(&account)? {
        return Ok(None);
    }
    let Ok(profile) = profile(store, &account)? else {
        return Ok(None);
    };
    let name = match text(profile.get("displayName")).unwrap_or_default() {
        name if is_blank(name) => name_of(&account),
        name => name,
    };
    Ok(Some(Own {
        name: one_line(name, 100),
        account,
        profile,
    }))
}

impl Own {
    /// The CID of their picture, if it may be shown. That an account says it is run by a program
    /// is no warning.
    fn face(&self) -> Option<Cid> {
        let is_warned = labels(&self.profile).any(|label| label != "bot");
        blob(self.profile.get("avatar")).filter(|_| !is_warned)
    }

    /// The post with this key, if it is one for the page.
    fn post(&self, store: &Store, key: &str) -> Result<Option<Post>, Error> {
        Ok(self.post_and_size(store, key)?.1)
    }

    /// The same, and how many bytes were read for it.
    fn post_and_size(&self, store: &Store, key: &str) -> Result<(usize, Option<Post>), Error> {
        let kept = store.record_up_to(&self.account, POST, key, MOST)?;
        let kept = kept.flatten().unwrap_or_default();
        Ok((kept.len(), Post::read(&self.account.did, key, &kept)))
    }

    /// Whether a picture is on the page, or would be further down. The posts that have it are
    /// looked at from the newest on, and no more of them than for a page: of somebody who has
    /// answered five hundred others with the same picture since, it is taken for hidden.
    fn shows(&self, store: &Store, cid: &Cid) -> Result<bool, Error> {
        if self.face().as_ref() == Some(cid) {
            return Ok(true);
        }
        let mut had = 0;
        for key in store.records_with(&self.account, POST, cid, LOOKED_AT)? {
            let (size, post) = self.post_and_size(store, &key)?;
            if post.is_some_and(|post| !post.is_warned()) {
                return Ok(true);
            }
            had += size;
            if had >= READ {
                break;
            }
        }
        Ok(false)
    }
}

/// The pages that there are, for the front door: the path of each, whose it is, and the handle.
pub(super) fn pages(store: &Store) -> Result<Vec<(String, String, String)>, Error> {
    let mut pages = Vec::new();
    for did in store.pages()? {
        if pages.len() == NAMED {
            break;
        }
        if let Some(own) = find(store, &did)? {
            let handle = name_of(&own.account).to_owned();
            pages.push((path_of(&own.account), own.name, handle));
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
    let (mut shown, mut had, mut goes_on) = (0, 0, true);
    let mut last = String::new();
    let looked = store.list_records(account, POST, before, true, LOOKED_AT, |rkey, _, bytes| {
        last.clear();
        last.push_str(rkey);
        had += bytes.len();
        goes_on = had < READ;
        if let Some(post) = Post::read(&account.did, rkey, bytes) {
            shown += 1;
            goes_on &= each(&post) && shown < POSTS;
        }
        goes_on
    })?;
    let is_more = !goes_on || looked == LOOKED_AT;
    Ok((shown, is_more.then_some(last)))
}

/// Answers whoever asks for a page of somebody's own or for what belongs to one, by its path, or
/// `at_root` by the name alone that this server was asked by. Nothing, if there is no such page:
/// whether there is such an account is not said.
pub(crate) fn own(
    app: &App,
    request: &Request<'_>,
    at_root: bool,
) -> Result<Option<Response>, Failure> {
    let store = app.store();
    let origin = app.oauth().origin.as_str();
    // At the server's own name the front door is, whoever has that as a handle.
    let host = host_name(request).filter(|host| !host.eq_ignore_ascii_case(host_of(origin)));
    let (name, rest) = if at_root {
        (host.unwrap_or_default(), "")
    } else {
        let path = request.path;
        let named = path.strip_prefix("/@").or(path.strip_prefix("/%40"));
        let named = named.unwrap_or_default();
        named.split_once('/').unwrap_or((named, ""))
    };
    let mut found = find(store, &tidy(name))?;
    if found.is_none() && name.contains('%') {
        // Some programs write the colons of a DID so. A DID can have a `%3A` of its own, which
        // is why it was looked for as it stands.
        let name = ["n=", name].concat();
        let name = single(&name, "n").ok().flatten().unwrap_or_default();
        found = find(store, &tidy(&name))?;
    }
    let Some(own) = found else {
        return Ok(None);
    };
    // A handle says whose words are at that address, so nobody else's are.
    let there = host.map(|host| named(store, &tidy(host))).transpose()?;
    if there
        .flatten()
        .is_some_and(|there| there.did != own.account.did)
    {
        return Ok(None);
    }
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
            let post = own.post(store, key)?;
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
    if let Some(face) = own.face().filter(|_| on.loads) {
        html.fill(
            "<img src=\"\u{1}/picture/\u{1}\" alt=\"\">",
            &[&at, &face.to_string()],
        );
    }
    html.put("<div><h1 dir=\"auto\" lang=\"\">")
        .words(&own.name)
        .fill(
            "</h1><code>@\u{1}</code></div></div>",
            &[name_of(&own.account)],
        );
    let about = text(own.profile.get("description")).unwrap_or_default();
    if before.is_none() && !is_blank(about) {
        html.put("<p dir=\"auto\" lang=\"\">")
            .lines(&cut(about, 2560))
            .put("</p>");
    }
    html.fill(
        "<p class=\"r\"><a href=\"\u{1}\">Follow in a feed reader</a><a href=\"https://bsky.app/profile/\u{1}\">On Bluesky</a></p>",
        &[&feed_of(own), did],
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
            (Some(_), None) => {
                "<p>The newest are answers to others, or posts that are not shown here.</p>"
            }
            (Some(_), Some(_)) => {
                "<p>The next ones are answers to others, or posts that are not shown here.</p>"
            }
            (None, Some(_)) => "<p>There is nothing older to show here.</p>",
            (None, None) => "<p>There are no posts to show here.</p>",
        });
    }
    if let Some(key) = more {
        html.fill(
            "<p><a class=\"b\" href=\"\u{1}?before=\u{1}\">Older posts</a></p>",
            &[&at, &key],
        );
    }
    Ok(anybodys_own(app, &own.name, &feed_of(own), html))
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
    html.fill("<h1 dir=\"auto\" lang=\"\"><a href=\"\u{1}\">", &[&at])
        .words(&own.name)
        .fill("</a></h1><code>@\u{1}</code>", &[name_of(&own.account)]);
    article(&mut html, post, &on);
    let title = format!("{}: {}", own.name, post.title());
    anybodys_own(app, &title, &feed_of(own), html)
}

/// Whether whoever asks has what goes by this tag already.
fn is_had(request: &Request<'_>, tag: &str) -> bool {
    request.header_joined("if-none-match").is_some_and(|had| {
        let mut had = had.split(',').map(str::trim);
        had.any(|had| had == "*" || had.trim_start_matches("W/") == tag)
    })
}

/// The feed, as Atom has one (RFC 4287).
///
/// Everything in it that belongs to this server is at an address by the DID, which stays when the
/// handle changes. A reader would take all posts for new ones under other names, and it keeps
/// what it has fetched for years.
///
/// It is written each time and sent only to whoever does not have the same already: what is
/// saved is the sending. The pictures are in it whatever the state of the power, since a link
/// that was written on a dark day would stay one.
fn feed(origin: &str, store: &Store, request: &Request<'_>, own: &Own) -> Result<Response, Error> {
    let at = lasting_path(&own.account);
    let on = On {
        base: origin,
        at: &at,
        did: &own.account.did,
        loads: true,
    };
    let mut xml = Html::new();
    xml.put("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>")
        .words(&own.name)
        .put("</title><author><name>")
        .words(&own.name)
        .fill(
            "</name></author><id>\u{1}\u{1}</id><link href=\"\u{1}\u{1}\"/><link rel=\"self\" type=\"application/atom+xml\" href=\"\u{1}\u{1}/feed\"/>",
            &[origin, &at, origin, &path_of(&own.account), origin, &at],
        );
    let mut newest = None;
    posts(store, &own.account, None, |post| {
        let written = post.written();
        let mut html = Html::new();
        post.write(&mut html, &on);
        xml.put("<entry><title>")
            .words(&post.title())
            .fill(
                "</title><id>\u{1}\u{1}/post/\u{1}</id><link href=\"\u{1}\u{1}/post/\u{1}\"/><published>\u{1}</published><updated>\u{1}</updated><content type=\"html\">",
                &[
                    origin, &at, &post.rkey, origin, &at, &post.rkey, &written, &written,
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
    let tag = xml.tag();
    let is_had = is_had(request, &tag);
    Ok(Response {
        status: if is_had { 304 } else { 200 },
        headers: vec![
            ("content-type", "application/atom+xml; charset=utf-8".into()),
            ("cache-control", KEEP.into()),
            ("etag", tag.into()),
            ("x-robots-tag", "noindex".into()),
        ],
        body: if is_had {
            Body::Bytes(Vec::new())
        } else {
            xml.body()
        },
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
    if !own.shows(store, cid)? {
        return Ok(None);
    }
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
