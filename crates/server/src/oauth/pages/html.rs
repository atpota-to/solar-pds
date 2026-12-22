//! What every page is made of: the one way to write HTML, the one frame it
//! goes in, the one style sheet, and the headers.
//!
//! Nearly everything on these pages was chosen by a stranger: an app's
//! address, the scopes it asks for, what a publisher calls a permission set.
//! So [`Html`] takes text in two ways and no third. [`Html::put`] takes
//! markup, and only what is written in this program's own source.
//! [`Html::say`] takes anything at all and makes it harmless. A stranger's
//! text given to the first is not a mistake to be found later: it does not
//! compile.

use crate::respond::{Body, Response};
use solarpds_oauth::include;
use std::borrow::Cow;

/// HTML being written.
pub(super) struct Html(String);

impl Html {
    /// None yet.
    pub(super) const fn new() -> Html {
        Html(String::new())
    }

    /// Adds markup. It must live as long as the program, which text that
    /// came from outside does not.
    pub(super) fn put(&mut self, markup: &'static str) -> &mut Html {
        self.0.push_str(markup);
        self
    }

    /// Adds text, to be read as itself between two tags or inside an
    /// attribute's quotation marks. Characters that cannot be seen, or that
    /// turn the text after them around, are left out.
    pub(super) fn say(&mut self, text: &str) -> &mut Html {
        for c in text.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&#39;"),
                c if unseen(c) => {}
                c => self.0.push(c),
            }
        }
        self
    }
}

/// Whether a character is not to go on a page: one that is not seen, or that
/// moves what comes after it.
pub(super) fn unseen(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || include::unseen(c)
}

/// The first `most` characters of a text, with a mark if there were more.
pub(super) fn cut(text: &str, most: usize) -> Cow<'_, str> {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}\u{2026}", text.get(..end).unwrap_or_default()).into(),
        None => text.into(),
    }
}

/// The style sheet, which is in every page. Changed by one character, its
/// hash in [`HEADERS`] is wrong and browsers leave it out: a test says what
/// the hash should be.
///
/// Fields are 16 pixels or more, or an iPhone zooms in on them and does not
/// zoom out. Every pair of colours used for words is at least 4.5 to 1, and
/// what marks a field or a button out at least 3 to 1, which the same tests
/// work out. Nothing moves.
const STYLE: &str = "\
:root{color-scheme:light dark;\
--paper:#fffefb;--ink:#1d1c19;--soft:#5a574f;--line:#858176;--wash:#f3f0e7;\
--go:#1d1c19;--go-ink:#ffd84d;--link:#7a4a00;--bad:#9c1f0c;--bad-wash:#fdece7;--care:#fff3c4}\
@media(prefers-color-scheme:dark){:root{\
--paper:#171612;--ink:#efece3;--soft:#b5b1a5;--line:#827e72;--wash:#24221d;\
--go:#ffd84d;--go-ink:#1d1c19;--link:#ffd84d;--bad:#ffa391;--bad-wash:#3a1b15;--care:#3a3110}}\
*{box-sizing:border-box}\
body{margin:0 auto;padding:1rem 1.25rem 3rem;max-width:38rem;background:var(--paper);\
color:var(--ink);font:1rem/1.5 system-ui,sans-serif;overflow-wrap:anywhere}\
header{color:var(--soft);border-bottom:1px solid var(--line);padding-bottom:.75rem}\
h1{font-size:1.25rem;line-height:1.35;margin:1.5rem 0 .75rem;font-weight:600}\
h1 b{display:block;font-size:1.75rem;line-height:1.2;font-weight:700}\
h2{font-size:1.25rem;line-height:1.3;margin:2rem 0 .5rem}\
h3{font-size:1rem;margin:1.25rem 0 .25rem}\
h4{font-size:1rem;font-weight:500;margin:.75rem 0 .25rem}\
p{margin:.5rem 0}\
ul{margin:.25rem 0;padding-left:1.25rem}\
code{font:.875rem/1.5 ui-monospace,monospace}\
a{color:var(--link)}\
.soft{color:var(--soft)}\
.care,.bad,.set{padding:.75rem 1rem;border-radius:.5rem;margin:1rem 0}\
.care{background:var(--care)}\
.bad{background:var(--bad-wash);color:var(--bad)}\
.bad a{color:inherit}\
.set{background:var(--wash)}\
.set h3{margin-top:0}\
.set p,.set blockquote{overflow:hidden}\
blockquote{margin:.5rem 0;padding-left:.75rem;border-left:.25rem solid var(--line)}\
summary{cursor:pointer;padding:.5rem 0;color:var(--soft)}\
details ul{list-style:none;padding:0;margin-bottom:1rem}\
details li{margin:.5rem 0}\
label{display:block;font-weight:600;margin:1rem 0 .25rem}\
input,button{font:inherit;font-size:max(1rem,16px);min-height:3rem;border-radius:.5rem;\
border:2px solid var(--line);color:inherit;background:var(--paper)}\
input{display:block;width:100%;padding:.5rem .75rem}\
input[readonly]{background:var(--wash)}\
input[aria-invalid]{border-color:var(--bad)}\
button{padding:.5rem 1.25rem;font-weight:600;cursor:pointer;border-color:var(--ink)}\
.go{background:var(--go);color:var(--go-ink)}\
.two{display:flex;gap:.75rem;margin:1.5rem 0 1rem}\
.two button{flex:1}\
.apps{list-style:none;padding:0}\
.apps>li{border-top:1px solid var(--line);padding:1rem 0}\
.apps h2{margin:0;font-size:1.125rem}\
:focus-visible{outline:3px solid var(--link);outline-offset:2px}\
footer{margin-top:2.5rem;border-top:1px solid var(--line);padding-top:.75rem}";

/// The headers of every answer to a person's browser, the ones that send it
/// on to an app among them.
///
/// The policy lets a page have its own style sheet and nothing else: no
/// script, no picture, no frame, nothing from anywhere. It says nothing of
/// where the form may go, since browsers hold that against wherever the form
/// is sent on to, which is the app.
///
/// `strict-origin` tells whoever a page leads to the name of this server and
/// not the page's address, which has a whole request in it. Told nothing at
/// all, a browser would hide from this server too where its own form came
/// from; and told to send the address to this server alone, it would send up
/// to four kilobytes of it back in a header, which with the request the page
/// was for is more than some proxies pass.
///
/// The app writes the address, and could end it in `#password`. The document
/// policy has a browser that knows it open the page at its top all the same,
/// where it says who is asking and what for.
const HEADERS: [(&str, &str); 10] = [
    (
        "content-security-policy",
        "default-src 'none'; style-src 'sha256-R6HR0dzVpyij6QdqbmzMK/6amB3QsBE3M2t129JK8r0='; \
         frame-ancestors 'none'; base-uri 'none'",
    ),
    ("x-frame-options", "DENY"),
    ("document-policy", "force-load-at-top"),
    ("referrer-policy", "strict-origin"),
    ("x-content-type-options", "nosniff"),
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-resource-policy", "same-origin"),
    ("cache-control", "no-store"),
    ("pragma", "no-cache"),
    ("x-robots-tag", "noindex"),
];

/// A whole page. `host` is this server's name, `title` what the browser and
/// a screen reader say the page is, and `main` all that is on it.
pub(super) fn page(status: u16, host: &str, title: &str, main: Html) -> Response {
    let mut html = Html::new();
    html.put("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>")
        .say(title)
        .put(" (")
        .say(host)
        .put(")</title><style>")
        .put(STYLE)
        .put("</style></head><body><header>")
        .say(host)
        .put("</header><main>");
    html.0.push_str(&main.0);
    html.put("</main></body></html>");
    let mut response = bare(status, html.0.into_bytes());
    response
        .headers
        .push(("content-type", "text/html; charset=utf-8".into()));
    if let Some(seconds) = crate::oauth::wait(status) {
        response.headers.push(("retry-after", seconds.into()));
    }
    response
}

/// Sends the browser on to `url`, which has been checked to be fit for a
/// header. With 303 it asks for that address and does not post the form,
/// which has a password in it, a second time.
pub(super) fn go_to(url: String) -> Response {
    let mut response = bare(303, Vec::new());
    response.headers.push(("location", url.into()));
    response
}

/// An answer with the headers that all have.
fn bare(status: u16, body: Vec<u8>) -> Response {
    Response {
        status,
        headers: HEADERS
            .iter()
            .map(|(name, value)| (*name, (*value).into()))
            .collect(),
        body: Body::Bytes(body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solarpds_repo::token::base64url;

    /// The page's bytes as text.
    fn text(response: &Response) -> &str {
        match &response.body {
            Body::Bytes(body) => std::str::from_utf8(body).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_policy_has_the_hash_of_the_style_sheet() {
        let hash = base64url(&solarpds_drisl::sha256(STYLE.as_bytes()))
            .replace('-', "+")
            .replace('_', "/");
        let (_, policy) = HEADERS[0];
        assert!(
            policy.contains(&format!("style-src 'sha256-{hash}='")),
            "the style sheet has changed: its hash is now sha256-{hash}="
        );
        // Between the tags there is the style sheet and nothing more, since
        // the hash is of all that is there.
        let page = page(200, "pds.test", "A page", Html::new());
        assert!(text(&page).contains(&format!("<style>{STYLE}</style>")));
    }

    #[test]
    fn what_is_said_cannot_become_markup() {
        let mut html = Html::new();
        html.put("<p title=\"")
            .say("\" onclick='x()' <b>&amp;</b>")
            .put("\">");
        assert_eq!(
            html.0,
            "<p title=\"&quot; onclick=&#39;x()&#39; &lt;b&gt;&amp;amp;&lt;/b&gt;\">"
        );
    }

    #[test]
    fn what_cannot_be_seen_is_left_out_of_what_is_said() {
        let mut html = Html::new();
        html.say("a\u{0}b\n\u{202e}c\u{2066}\u{200b}\u{85}\u{feff}\u{e0041}d caf\u{e9} \u{65e5}");
        assert_eq!(html.0, "abcd caf\u{e9} \u{65e5}");
    }

    #[test]
    fn accents_piled_on_what_others_say_are_cut_off_where_it_ends() {
        // Browsers draw them above one another for as far as they go, over
        // whatever is there: with a hundred, over who is asking.
        assert!(STYLE.contains(".set p,.set blockquote{overflow:hidden}"));
    }

    #[test]
    fn a_long_text_is_cut_between_two_characters() {
        assert_eq!(cut("\u{e9}\u{e9}\u{e9}", 2), "\u{e9}\u{e9}\u{2026}");
        assert_eq!(cut("\u{e9}\u{e9}", 2), "\u{e9}\u{e9}");
        assert_eq!(cut("", 0), "");
    }

    /// How bright a colour is, by WCAG 2.
    fn luminance(colour: &str) -> f64 {
        let part = |at: usize| {
            let part = f64::from(u8::from_str_radix(&colour[at..at + 2], 16).unwrap()) / 255.0;
            if part <= 0.040_45 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
    }

    #[test]
    fn every_word_and_every_edge_can_be_seen_in_light_and_in_dark() {
        let schemes: Vec<&str> = STYLE.split(":root{").skip(1).collect();
        assert_eq!(schemes.len(), 2);
        for scheme in schemes {
            let colour = |name: &str| {
                let at = scheme.find(&format!("--{name}:")).expect(name) + name.len() + 3;
                luminance(&scheme[at..at + 7])
            };
            let ratio = |a: &str, b: &str| {
                let (a, b) = (colour(a), colour(b));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            for (words, on) in [
                ("ink", "paper"),
                ("ink", "wash"),
                ("ink", "care"),
                ("soft", "paper"),
                ("soft", "wash"),
                ("link", "paper"),
                ("bad", "bad-wash"),
                ("go-ink", "go"),
            ] {
                assert!(ratio(words, on) >= 4.5, "{words} on {on}: {scheme}");
            }
            for edge in ["line", "bad", "go", "link"] {
                assert!(ratio(edge, "paper") >= 3.0, "{edge}: {scheme}");
            }
        }
    }
}
