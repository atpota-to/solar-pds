//! A post as anybody reads it on a page of somebody's own, and as it goes into the feed of
//! that page: its words with the links in them, its pictures, and what it leads to.
//!
//! A record is whatever somebody's app has written, or a tool has brought from elsewhere, and
//! it may have been checked against nothing. What is not as it should be is left out, and the
//! rest of the post is shown.

use super::html::{Html, cut};
use solarpds_drisl::{Cid, Value};
use solarpds_lexicon::formats;
use solarpds_repo::datetime;
use solarpds_syntax::{Did, RecordKey, Tid};
use std::borrow::Cow;

/// The label by which an account, or a post, asks not to be shown to whoever is not signed in
/// to an app.
pub(super) const SIGNED_IN_ONLY: &str = "!no-unauthenticated";

/// The largest record that is read for a page, in bytes. Apps write a few thousand. Read
/// whole, one can take some forty times its size in memory, and only one is read at a time.
const MOST: usize = 32 * 1024;

/// Where posts are shown.
pub(super) struct On<'a> {
    /// What comes before a path: nothing on a page, and this server's address in a feed.
    pub base: &'a str,
    /// The path of the page whose posts they are, such as `/@ada.test`.
    pub at: &'a str,
    /// Whose they are.
    pub did: &'a str,
    /// Whether the browser is to load the pictures at once. If not, each is a link beside the
    /// words that describe it.
    pub loads: bool,
}

/// A post.
pub(super) struct Post {
    /// Its key, which is good in an address.
    pub rkey: String,
    record: Value,
}

/// A text, if this is one.
pub(super) fn text(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// What is in an array, or nothing.
fn all(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(all)) => all,
        _ => &[],
    }
}

fn number(value: Option<&Value>) -> Option<usize> {
    match value {
        Some(Value::Int(number)) => usize::try_from(*number).ok(),
        _ => None,
    }
}

/// The CID of a blob, where a record has one.
pub(super) fn blob(value: Option<&Value>) -> Option<Cid> {
    match value?.get("ref")? {
        Value::Link(bytes) => Cid::from_bytes(bytes).ok(),
        _ => None,
    }
}

/// The labels that somebody gave a record of theirs.
pub(super) fn labels(record: &Value) -> impl Iterator<Item = &str> {
    let values = record.get("labels").and_then(|labels| labels.get("values"));
    all(values)
        .iter()
        .filter_map(|label| text(label.get("val")))
}

/// Reads a record that is no larger than one for a page may be.
pub(super) fn read(bytes: &[u8]) -> Option<Value> {
    (bytes.len() <= MOST)
        .then(|| Value::decode(bytes).ok())
        .flatten()
}

/// An address that a browser may be led to.
fn web(address: &str) -> Option<&str> {
    let is_web = address.starts_with("https://") || address.starts_with("http://");
    (is_web && address.len() <= 2048).then_some(address)
}

/// Where a part of a text leads to, if it is a link or somebody is mentioned there.
fn leads_to(feature: &Value) -> Option<String> {
    match text(feature.get("$type"))? {
        "app.bsky.richtext.facet#link" => web(text(feature.get("uri"))?).map(str::to_owned),
        "app.bsky.richtext.facet#mention" => {
            let did = Did::new(text(feature.get("did"))?).ok()?;
            Some(format!("https://bsky.app/profile/{}", did.as_str()))
        }
        _ => None,
    }
}

/// Where a post that is quoted can be read, by its `at://` address.
fn quoted(uri: &str) -> Option<String> {
    let mut parts = uri.strip_prefix("at://")?.split('/');
    let did = Did::new(parts.next()?).ok()?;
    let is_post = parts.next()? == "app.bsky.feed.post";
    let rkey = RecordKey::new(parts.next()?).ok()?;
    (is_post && parts.next().is_none()).then(|| on_bluesky(did.as_str(), rkey.as_str()))
}

/// Where the Bluesky app has a post.
fn on_bluesky(did: &str, rkey: &str) -> String {
    format!("https://bsky.app/profile/{did}/post/{rkey}")
}

impl Post {
    /// Reads a post of the account `did`, if it is one for its page: no reply to somebody else,
    /// which would stand there without what it answers, and none that is for whoever is signed
    /// in to an app alone.
    pub(super) fn read(did: &str, rkey: &str, bytes: &[u8]) -> Option<Post> {
        let record = read(bytes)?;
        let is_own = |part: &str| {
            let uri = text(record.get("reply")?.get(part)?.get("uri"))?;
            let rest = uri.strip_prefix("at://")?.strip_prefix(did)?;
            Some(rest.starts_with('/'))
        };
        let is_reply = record
            .get("reply")
            .is_some_and(|reply| *reply != Value::Null);
        if is_reply
            && !["root", "parent"]
                .map(is_own)
                .iter()
                .all(|is| *is == Some(true))
        {
            return None;
        }
        if labels(&record).any(|label| label == SIGNED_IN_ONLY) {
            return None;
        }
        let rkey = RecordKey::new(rkey).ok()?.as_str().to_owned();
        Some(Post { rkey, record })
    }

    /// When it was written, by what it says itself or else by its key.
    pub(super) fn written(&self) -> String {
        match text(self.record.get("createdAt")).filter(|at| formats::datetime(at)) {
            Some(at) => at.to_owned(),
            None => datetime(Tid::parse(&self.rkey).map_or(0, Tid::timestamp_micros)),
        }
    }

    /// The day of that, as people write one.
    fn day(&self) -> String {
        let written = self.written();
        let part = |from: usize, to: usize| written.get(from..to).unwrap_or_default();
        let month = part(5, 7).parse::<usize>().unwrap_or(1).saturating_sub(1);
        let names = "JanFebMarAprMayJunJulAugSepOctNovDec";
        let name = names.get(month * 3..month * 3 + 3).unwrap_or_default();
        let day = part(8, 10).trim_start_matches('0');
        format!("{day}\u{a0}{name}\u{a0}{}", part(0, 4))
    }

    /// Its first words, for a list of titles.
    pub(super) fn title(&self) -> Cow<'_, str> {
        let words = text(self.record.get("text")).unwrap_or_default();
        match words.lines().map(str::trim).find(|line| !line.is_empty()) {
            Some(line) => cut(line, 80),
            None => "A post without words".into(),
        }
    }

    /// Writes all that is shown of it, without the line that says when it was written.
    pub(super) fn write(&self, html: &mut Html, on: &On<'_>) {
        let words = text(self.record.get("text")).unwrap_or_default();
        if !words.is_empty() {
            html.put("<p dir=\"auto\">");
            self.words(html, words);
            html.put("</p>");
        }
        let Some(embed) = self.record.get("embed") else {
            return;
        };
        let kind = text(embed.get("$type")).unwrap_or_default();
        let (media, other) = match kind {
            "app.bsky.embed.record" => (None, embed.get("record")),
            "app.bsky.embed.recordWithMedia" => {
                let other = embed.get("record").and_then(|record| record.get("record"));
                (embed.get("media"), other)
            }
            _ => (Some(embed), None),
        };
        if let Some(media) = media {
            self.media(html, on, media);
        }
        if let Some(other) = other.and_then(|other| quoted(text(other.get("uri"))?)) {
            html.fill(
                "<p><a href=\"\u{1}\">The post that this one quotes</a></p>",
                &[&other],
            );
        }
    }

    /// Writes when it was written, which leads to it alone, and a way to it in the app that
    /// most people read it in.
    pub(super) fn when(&self, html: &mut Html, on: &On<'_>) {
        html.fill(
            "<p class=\"r\"><a href=\"\u{1}/post/\u{1}\"><time datetime=\"\u{1}\">\u{1}</time></a><a href=\"\u{1}\">On Bluesky</a></p>",
            &[
                on.at,
                &self.rkey,
                &self.written(),
                &self.day(),
                &on_bluesky(on.did, &self.rkey),
            ],
        );
    }

    /// Writes its words with the links in them. Where one begins and ends is counted in bytes,
    /// and one that is not between two characters, or begins inside another, is left out.
    fn words(&self, html: &mut Html, words: &str) {
        let facets = all(self.record.get("facets")).iter();
        let mut links: Vec<(usize, usize, String)> = facets
            .filter_map(|facet| {
                let index = facet.get("index")?;
                let from = number(index.get("byteStart"))?;
                let to = number(index.get("byteEnd"))?;
                let leads = all(facet.get("features")).iter().find_map(leads_to)?;
                (from < to).then_some((from, to, leads))
            })
            .collect();
        links.sort();
        let mut at = 0;
        for (from, to, leads) in links {
            let (Some(before), Some(link)) = (words.get(at..from), words.get(from..to)) else {
                continue;
            };
            html.lines(before)
                .fill("<a href=\"\u{1}\">", &[&leads])
                .lines(link)
                .put("</a>");
            at = to;
        }
        html.lines(words.get(at..).unwrap_or_default());
    }

    /// Writes what goes with the words: pictures, a link with what is said of it, or a video,
    /// which is too large to be sent from here to whoever comes by.
    fn media(&self, html: &mut Html, on: &On<'_>, media: &Value) {
        let kind = text(media.get("$type")).unwrap_or_default();
        let pictures = match kind {
            "app.bsky.embed.images" => all(media.get("images")),
            "app.bsky.embed.gallery" => all(media.get("items")),
            "app.bsky.embed.external" | "app.bsky.embed.video" => &[],
            _ => return,
        };
        if labels(&self.record).next().is_some() {
            html.put("<p class=\"set\">What goes with this post has a content warning, and is not shown here.</p>");
            return;
        }
        if kind == "app.bsky.embed.video" {
            let says = text(media.get("alt")).unwrap_or_default();
            html.fill(
                "<p class=\"set\"><a href=\"\u{1}\">A video, on Bluesky</a><br>\u{1}</p>",
                &[&on_bluesky(on.did, &self.rkey), &cut(says, 1000)],
            );
        }
        if let Some(link) = media.get("external")
            && let Some(address) = text(link.get("uri")).and_then(web)
        {
            let says = |name| text(link.get(name)).unwrap_or_default();
            let title = match says("title") {
                "" => address,
                title => title,
            };
            html.fill(
                "<p class=\"set\"><a href=\"\u{1}\">\u{1}</a><br>\u{1}</p>",
                &[address, &cut(title, 300), &cut(says("description"), 500)],
            );
        }
        let pictures = pictures.iter().filter_map(|picture| {
            let says = text(picture.get("alt")).unwrap_or_default();
            Some((picture, blob(picture.get("image"))?, cut(says, 1000)))
        });
        if !on.loads {
            for (_, cid, says) in pictures {
                html.fill(
                    "<p class=\"set\"><a href=\"\u{1}\u{1}/picture/\u{1}\">A picture</a>, which is not loaded, to save power.<br>\u{1}</p>",
                    &[on.base, on.at, &cid.to_string(), &says],
                );
            }
            return;
        }
        html.put("<div class=\"p\">");
        for (picture, cid, says) in pictures {
            let cid = cid.to_string();
            let says = match &*says {
                "" => "A picture without a description",
                says => says,
            };
            html.fill(
                "<a href=\"\u{1}\u{1}/picture/\u{1}\"><img src=\"\u{1}\u{1}/picture/\u{1}\" alt=\"\u{1}\" loading=\"lazy\"",
                &[on.base, on.at, &cid, on.base, on.at, &cid, says],
            );
            // With these the words below do not jump once it has come.
            let size = |name| {
                let size = number(picture.get("aspectRatio")?.get(name))?;
                (1..=20_000).contains(&size).then(|| size.to_string())
            };
            if let (Some(width), Some(height)) = (size("width"), size("height")) {
                html.fill(" width=\"\u{1}\" height=\"\u{1}\"", &[&width, &height]);
            }
            html.put("></a>");
        }
        html.put("</div>");
    }
}
