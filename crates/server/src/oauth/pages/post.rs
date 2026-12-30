//! A post as anybody reads it on a page of somebody's own, and as it goes into the feed of
//! that page: its words with the links in them, its pictures, and what it leads to.
//!
//! A record is whatever somebody's app has written, or a tool has brought from elsewhere, and
//! it may have been checked against nothing. What is not as it should be is left out, and the
//! rest of the post is shown.

use super::html::{Html, cut, is_left_out, lines_of};
use crate::age::Day;
use solarpds_drisl::{Cid, Value};
use solarpds_lexicon::formats;
use solarpds_repo::datetime;
use solarpds_syntax::{Did, RecordKey, Tid};
use std::borrow::Cow;

/// The label by which an account, or a post, asks not to be shown to whoever is not signed in
/// to an app.
pub(super) const SIGNED_IN_ONLY: &str = "!no-unauthenticated";

/// Kinds of picture that a browser draws and runs nothing in.
pub(super) const DRAWN: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/gif",
    "image/avif",
];

/// The largest record that is read for a page, in bytes. Apps write a few thousand. Read
/// whole, one can take some forty times its size in memory, and only one is read at a time.
pub(super) const MOST: usize = 32 * 1024;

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

/// The CID of a blob, where a record has one. In the network's first months it was a text, and
/// nothing stood beside it but the type.
pub(super) fn blob(value: Option<&Value>) -> Option<Cid> {
    let value = value?;
    match (value.get("ref"), value) {
        (Some(Value::Link(bytes)), _) => Cid::from_bytes(bytes).ok(),
        (None, Value::Map(map)) if map.len() == 2 && map.get("mimeType").is_some() => {
            Cid::parse(text(value.get("cid"))?).ok()
        }
        _ => None,
    }
}

/// Whether there is nothing to see in a text. What says how the character before it is to look,
/// and what holds notes of music together, is nothing alone.
pub(super) fn is_blank(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_whitespace()
            || is_left_out(c)
            || matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{1d173}'..='\u{1d17a}')
    })
}

/// The first `most` characters of a text, in one line.
pub(super) fn one_line(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&line, most).into_owned()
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

/// An address that a browser may be led to. A character of it that is not seen, such as the one
/// that keeps two letters of Persian apart, is written by its bytes, as a browser does itself:
/// without it the address would be another.
fn web(address: &str) -> Option<String> {
    let is_web = address.starts_with("https://") || address.starts_with("http://");
    if !is_web || address.len() > 2048 {
        return None;
    }
    let mut written = String::with_capacity(address.len());
    for c in address.chars() {
        if !is_left_out(c) {
            written.push(c);
        } else if !c.is_control() {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                written.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    Some(written)
}

/// Where a part of a text leads to, if it is a link or somebody is mentioned there.
fn leads_to(feature: &Value) -> Option<String> {
    match text(feature.get("$type"))? {
        "app.bsky.richtext.facet#link" => web(text(feature.get("uri"))?),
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

    /// Whether what goes with it is not to be shown without asking.
    pub(super) fn is_warned(&self) -> bool {
        labels(&self.record).next().is_some()
    }

    /// The language that it is in, if it says one, or nothing.
    fn language(&self) -> &str {
        match all(self.record.get("langs")) {
            [Value::Text(one)] if formats::language(one) => one,
            _ => "",
        }
    }

    /// When it was written, by what it says itself or else by its key. Apps may write a 30th of
    /// February, and a feed reader need not know what to make of one.
    pub(super) fn written(&self) -> String {
        let is_day = |at: &str| at.get(..10).and_then(Day::parse).is_some();
        match text(self.record.get("createdAt")).filter(|at| formats::datetime(at) && is_day(at)) {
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
        match lines_of(words).find(|line| !is_blank(line)) {
            Some(line) => one_line(line, 80).into(),
            None => "A post without words".into(),
        }
    }

    /// Writes all that is shown of it, without the line that says when it was written.
    pub(super) fn write(&self, html: &mut Html, on: &On<'_>) {
        let words = text(self.record.get("text")).unwrap_or_default();
        if !is_blank(words) {
            html.fill("<p dir=\"auto\" lang=\"\u{1}\">", &[self.language()]);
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
        match other.map(|other| text(other.get("uri")).and_then(quoted)) {
            Some(Some(quoted)) => {
                html.fill(
                    "<p><a href=\"\u{1}\">The post that this one quotes</a></p>",
                    &[&quoted],
                );
            }
            // A feed, a list, or whatever there will be.
            Some(None) => self.shares(html, on),
            None => {}
        }
    }

    /// Writes where to see what goes with it, if this server cannot show that.
    fn shares(&self, html: &mut Html, on: &On<'_>) {
        html.fill(
            "<p><a href=\"\u{1}\">What this post shares, on Bluesky</a></p>",
            &[&on_bluesky(on.did, &self.rkey)],
        );
    }

    /// Writes what the post says of something that goes with it, on a line of its own.
    fn says(&self, html: &mut Html, says: &str, most: usize) {
        if !is_blank(says) {
            html.fill("<br><span dir=\"auto\" lang=\"\u{1}\">", &[self.language()])
                .lines(&cut(says, most))
                .put("</span>");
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
        if kind.is_empty() {
            return;
        }
        if self.is_warned() {
            html.put("<p class=\"set\">What goes with this post has a content warning, and is not shown here.</p>");
            return;
        }
        let alt = |of: &Value| text(of.get("alt")).unwrap_or_default().to_owned();
        let elsewhere = |html: &mut Html, what: &'static str, says: &str| {
            html.fill(
                "<p class=\"set\"><a href=\"\u{1}\">",
                &[&on_bluesky(on.did, &self.rkey)],
            )
            .put(what)
            .put(", on Bluesky</a>");
            self.says(html, says, 1000);
            html.put("</p>");
        };
        let pictures = match kind {
            "app.bsky.embed.images" => all(media.get("images")),
            "app.bsky.embed.gallery" => all(media.get("items")),
            "app.bsky.embed.video" => return elsewhere(html, "A video", &alt(media)),
            "app.bsky.embed.external" => return self.card(html, media),
            _ => return self.shares(html, on),
        };
        let mut is_open = false;
        for picture in pictures {
            let image = picture.get("image");
            let Some(cid) = blob(image).map(|cid| cid.to_string()) else {
                continue;
            };
            let kind = image.and_then(|image| text(image.get("mimeType")));
            let is_drawn = kind.is_some_and(|kind| DRAWN.contains(&kind));
            if is_open && !is_drawn {
                html.put("</div>");
                is_open = false;
            }
            let alt = alt(picture);
            if !is_drawn {
                elsewhere(html, "A picture", &alt);
                continue;
            }
            if !on.loads {
                html.fill(
                    "<p class=\"set\"><a href=\"\u{1}\u{1}/picture/\u{1}\">A picture</a>, which is not loaded, to save power.",
                    &[on.base, on.at, &cid],
                );
                self.says(html, &alt, 1000);
                html.put("</p>");
                continue;
            }
            if !is_open {
                html.put("<div class=\"p\">");
                is_open = true;
            }
            let (alt, language) = if is_blank(&alt) {
                ("A picture without a description".into(), "en")
            } else {
                (one_line(&alt, 1000), self.language())
            };
            html.fill(
                "<a href=\"\u{1}\u{1}/picture/\u{1}\"><img src=\"\u{1}\u{1}/picture/\u{1}\" lang=\"\u{1}\" alt=\"",
                &[on.base, on.at, &cid, on.base, on.at, &cid, language],
            )
            .words(&alt)
            .put("\" loading=\"lazy\"");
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
        if is_open {
            html.put("</div>");
        }
    }

    /// Writes a link with what is said of it.
    fn card(&self, html: &mut Html, media: &Value) {
        let Some(link) = media.get("external") else {
            return;
        };
        let Some(address) = text(link.get("uri")).and_then(web) else {
            return;
        };
        let says = |name| text(link.get(name)).unwrap_or_default();
        let title = match says("title") {
            title if is_blank(title) => &address,
            title => title,
        };
        html.fill(
            "<p class=\"set\"><a href=\"\u{1}\" dir=\"auto\" lang=\"\u{1}\">",
            &[&address, self.language()],
        )
        .words(&one_line(title, 300))
        .put("</a>");
        self.says(html, says("description"), 500);
        html.put("</p>");
    }
}
