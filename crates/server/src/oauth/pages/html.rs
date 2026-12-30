//! What every page is made of: the one way to write HTML, the one frame it
//! goes in, the one style sheet, and the headers.
//!
//! Nearly everything on these pages was chosen by a stranger: an app's
//! address, the scopes it asks for, what a publisher calls a permission set.
//! So [`Html`] takes text in two ways and no third. [`Html::put`] takes
//! markup, and only what is written in this program's own source.
//! [`Html::say`] takes anything at all and makes it harmless. A stranger's
//! text given to the first is not a mistake to be found later: it does not
//! compile. [`Html::fill`] is the two in turn, and [`Html::words`] and [`Html::lines`] are the
//! second for a text that is read as it was written, as a post is.
//!
//! The frame is a bar at the top, with this server's name, how it is and how full
//! its battery is, and the places one can go to. For the owner of the box it has a
//! column with more of that as well, and the time by their own clock. Nobody else is
//! given either: see [`page`].

use super::places::Let;
use super::power::Said;
use super::{host_of, name_of, power};
use crate::respond::{Body, Response};
use solarpds_drisl::Cid;
use solarpds_store::{Power, PowerState};
use solarpds_syntax::is_unseen;
use std::borrow::Cow;
use std::path::Path;

/// HTML being written.
pub(super) struct Html(String);

/// Whether a character is not written by [`Html::say`]: it is not seen, or it is none at all, and
/// then a feed that has it cannot be read.
pub(super) fn is_left_out(c: char) -> bool {
    is_unseen(c) || matches!(c, '\u{fffe}' | '\u{ffff}')
}

/// The lines of a text, whichever character they end with. Word processors have some of their own.
pub(super) fn lines_of(text: &str) -> impl Iterator<Item = &str> {
    let ends = [
        '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    text.split("\r\n").flat_map(move |part| part.split(ends))
}

/// What the flags of England, Scotland and Wales begin with. The letters after it are not seen.
const BLACK_FLAG: char = '\u{1f3f4}';

/// How many characters after the first belong to the flag that a text begins with. No others are
/// let through: a whole text can be written in letters of that sort, and nobody would see it.
fn flag(text: &str) -> usize {
    let tags = text.chars().skip(1).take(6);
    let tags: String = tags
        .filter_map(|c| char::from_u32(u32::from(c).checked_sub(0xe0000)?))
        .collect();
    match &*tags {
        "gbeng\u{7f}" | "gbsct\u{7f}" | "gbwls\u{7f}" => 6,
        _ => 0,
    }
}

impl Html {
    /// None yet.
    pub(super) const fn new() -> Html {
        Html(String::new())
    }

    /// Adds markup. It must live as long as the program, which text that
    /// came from outside does not.
    ///
    /// It is called from some two hundred places, so it is kept out of each.
    #[inline(never)]
    pub(super) fn put(&mut self, markup: &'static str) -> &mut Html {
        self.0.push_str(markup);
        self
    }

    /// Adds text, to be read as itself between two tags or inside an
    /// attribute's quotation marks. Characters that cannot be seen, or that
    /// turn the text after them around, are left out.
    pub(super) fn say(&mut self, text: &str) -> &mut Html {
        self.harmless(text, false);
        self
    }

    /// Adds a line that somebody wrote, made as harmless. What joins the parts of an emoji or of
    /// a flag, what keeps two letters of some scripts apart or together, and the blank that
    /// pictures in braille are made with stay in it: this is for words that are read, and never
    /// for a handle or an address.
    pub(super) fn words(&mut self, text: &str) -> &mut Html {
        self.harmless(text, true);
        self
    }

    /// The same for a text that may have more lines than one.
    pub(super) fn lines(&mut self, text: &str) -> &mut Html {
        for (n, line) in lines_of(text).enumerate() {
            if n > 0 {
                self.0.push_str("<br>");
            }
            self.words(line);
        }
        self
    }

    fn harmless(&mut self, text: &str, joined: bool) {
        // How many characters more belong to a flag.
        let mut in_flag = 0;
        for (at, c) in text.char_indices() {
            let is_of_flag = in_flag > 0;
            in_flag = match c {
                BLACK_FLAG if joined => flag(text.get(at..).unwrap_or_default()),
                _ => in_flag.saturating_sub(1),
            };
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&#39;"),
                '\u{200c}' | '\u{200d}' | '\u{2800}' if joined => self.0.push(c),
                c if is_of_flag => self.0.push(c),
                // Two words with a tab between them, or an end of a line, are still two.
                c if joined && is_left_out(c) && c.is_whitespace() => self.0.push(' '),
                c if is_left_out(c) => {}
                c => self.0.push(c),
            }
        }
    }

    /// Whether more was written than is to go on one page.
    pub(super) fn is_long(&self) -> bool {
        self.0.len() > 256 * 1024
    }

    /// Adds markup that was written already, as text: a feed has it so.
    pub(super) fn quote(&mut self, other: &Html) -> &mut Html {
        self.words(&other.0)
    }

    /// What tells this from anything else that was written, as an `ETag` has it.
    pub(super) fn tag(&self) -> String {
        format!("\"{}\"", Cid::of_raw(self.0.as_bytes()))
    }

    /// An answer that has what was written as its body, and no header.
    pub(super) fn body(self) -> Body {
        Body::Bytes(self.0.into_bytes())
    }

    /// Adds markup with a value wherever it has the character U+0001, in their
    /// order: the markup as [`Html::put`] does, and each value as [`Html::say`]
    /// does. A line with four of them is one call and not nine.
    pub(super) fn fill(&mut self, markup: &'static str, values: &[&str]) -> &mut Html {
        self.each(markup, values.len(), &|html, n| {
            if let Some(value) = values.get(n) {
                html.say(value);
            }
        });
        self
    }

    /// The same with `value` to write each, which is told how many went before it.
    pub(super) fn each(
        &mut self,
        markup: &'static str,
        values: usize,
        value: &dyn Fn(&mut Html, usize),
    ) {
        let marks = markup.matches(MARK).count();
        debug_assert_eq!(marks, values, "marks and values: {markup}");
        for (n, part) in markup.split(MARK).enumerate() {
            if let Some(n) = n.checked_sub(1) {
                value(self, n);
            }
            self.0.push_str(part);
        }
    }
}

#[cfg(test)]
impl Html {
    /// What was written.
    pub(super) fn text(&self) -> &str {
        &self.0
    }
}

/// What stands in markup where a value goes, for [`Html::fill`].
const MARK: char = '\u{1}';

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
///
/// Headings are in capitals, so nothing goes in one that is to be compared
/// letter by letter, as the name of an app is. Those are in an `h1`, an `h3`
/// or a list.
const STYLE: &str = "\
:root{color-scheme:light dark;\
--paper:#f2f0e9;--ink:#141414;--soft:#55524a;--line:#141414;--hair:#bdb9ac;--wash:#e6e3d8;\
--go:#141414;--go-ink:#f2f0e9;--link:#141414;--bad:#9c1f0c;--bad-wash:#fbe5de;--care:#fff0b3}\
@media(prefers-color-scheme:dark){:root{\
--paper:#141412;--ink:#eceae2;--soft:#aeaa9e;--line:#8c887c;--hair:#45433b;--wash:#24231f;\
--go:#eceae2;--go-ink:#141412;--link:#ffd21f;--bad:#ffa391;--bad-wash:#3a1b15;--care:#3a3110}\
svg{fill-opacity:.4}}\
*{box-sizing:border-box;min-width:0;--l:1px solid var(--line)}\
body{margin:0;background:var(--paper);color:var(--ink);font:1rem/1.5 system-ui,sans-serif;overflow-wrap:break-word}\
header,code,pre,label,h2,thead,footer,.r b{font:.8125rem/1.5 ui-monospace,monospace}\
header,.r,.m{display:flex;gap:0 1rem}\
header{flex-wrap:wrap;align-items:center;padding:.3rem 1rem;border-bottom:var(--l)}\
time{margin-left:auto;padding:.4rem 0}\
main,aside{padding:1rem 1rem 2rem;max-width:42rem}\
h1,.n{font-size:1.75rem;line-height:1.2;font-weight:600}\
h1{margin:1.25rem 0 .75rem}\
h2,label,thead,header mark{font-weight:700;text-transform:uppercase;letter-spacing:.06em}\
h2{border-top:var(--l);margin:2rem 0 .75rem;padding-top:.6rem}\
li h2{all:unset;font-weight:600}\
h3,h4{font-size:1rem;margin:1rem 0 0}\
p{margin:.5rem 0}\
ul,ol{margin:.25rem 0;padding-left:1.25rem}\
ul{list-style:square}\
pre,blockquote{margin:.75rem 0;padding-left:.75rem;border-left:.25rem solid var(--line);white-space:pre-wrap}\
pre *{display:inline-block}\
pre,.n{-webkit-user-select:all;user-select:all}\
a{color:inherit;padding:.8rem 0}\
.soft,footer,summary,thead{color:var(--soft)}\
mark{background:#ffd21f;color:#141414;padding:0 .4em}\
.care,.bad,.set,.shut{padding:.6rem .875rem;margin:1rem 0;border:1px solid}\
.care{background:var(--care)}\
.bad{background:var(--bad-wash);color:var(--bad)}\
.set{background:var(--wash);border:0}\
.set h3{margin:0}\
.set p,.set blockquote{overflow:hidden}\
summary{cursor:pointer;padding:.65rem 0}\
label{display:block;margin-top:1.25rem}\
input{width:100%;max-width:24rem;padding:.6rem;font:inherit;font-size:max(1rem,16px);border:var(--l)}\
label.k{display:flex;gap:.6rem;align-items:center;font:inherit;text-transform:none;letter-spacing:0}\
.k input{width:1.25rem;height:1.25rem;margin:0;flex:none}\
input[aria-invalid]{border:2px solid var(--bad)}\
button{all:unset;box-sizing:border-box;display:inline-block;padding:.65rem 0;text-decoration:underline;cursor:pointer}\
.go,.b,.go+button{border:1px solid;padding:.6rem 1rem;margin:.5rem .75rem .5rem 0;font-weight:600;text-decoration:none}\
.go,.shut,[aria-current]{background:var(--go);color:var(--go-ink)}\
.f{list-style:none;padding:0}\
td,th,.f>li{padding:.5rem 0;border-bottom:1px solid var(--hair);text-align:left}\
.g>li{display:grid}\
.r{flex-wrap:wrap;justify-content:space-between;align-items:baseline}\
.r b{flex:none}\
.m{gap:1px;margin:.3rem 0}\
.m *{flex:1;height:.875rem;border:1px solid}\
.m b{background:var(--ink)}\
.m u{background:#ffd21f}\
mark,.m{forced-color-adjust:none}\
header .m{display:none}\
table{width:100%;border-collapse:collapse;overflow-wrap:anywhere}\
nav{display:grid;border-top:var(--l)}\
nav *{padding:.65rem 1rem}\
nav h2,aside h2{border:0;margin:0}\
footer{border-top:1px solid;margin-top:2.5rem;padding-top:.75rem}\
:focus-visible{outline:3px solid var(--link);outline-offset:2px}\
@media(min-width:70rem){\
body{display:grid;grid-template:auto 1fr/13rem 1fr 19rem;min-height:100vh}\
header{grid-column:1/4}\
header a{padding:.5rem 0}\
header .m{display:flex;width:9rem}\
time+a:not(:focus){position:absolute;left:-99rem}\
nav{grid-area:2/1;align-content:start;padding:.8rem 0;border:0;border-right:var(--l)}\
nav *{padding:.2rem 1rem}\
main{grid-area:2/2;padding:1rem 3rem;max-width:46rem}\
aside{border-left:var(--l);padding-top:.6rem}\
.g>li{grid-template-columns:8rem 1fr auto;gap:0 1rem}\
.g button{padding:0}\
}";

/// The headers of every answer to a person's browser, the ones that send it
/// on to an app among them.
///
/// The policy lets a page have its own style sheet and nothing else: no
/// script, no picture, no frame, nothing from anywhere. It says nothing of
/// where the form may go, since browsers hold that against wherever the form
/// is sent on to, which is the app. A page that sends nobody on to one has
/// that in a policy of its own beside this one: see [`page`].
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
const HEADERS: [(&str, &str); 9] = [
    (
        "content-security-policy",
        "default-src 'none'; style-src 'sha256-ru1A9xtigwDsrd906cB2dWHtZGPXCS+TN11691vX7BE='; \
         frame-ancestors 'none'; base-uri 'none'",
    ),
    ("x-frame-options", "DENY"),
    ("document-policy", "force-load-at-top"),
    ("referrer-policy", "strict-origin"),
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-resource-policy", "same-origin"),
    ("cache-control", "no-store"),
    ("pragma", "no-cache"),
    ("x-robots-tag", "noindex"),
];

/// What a page of somebody's own has beside [`STYLE`], in a sheet of its own.
const OWN_STYLE: &str = "\
article{border-top:1px solid var(--hair);padding:.75rem 0}\
main time{margin:0;padding:0}\
.p{display:flex;flex-wrap:wrap;gap:.5rem}\
.p a{padding:0}\
img{display:block;max-width:100%;height:auto;max-height:36rem;object-fit:contain;object-position:0 0}\
.me{display:flex;gap:1rem;align-items:center;margin:1rem 0}\
.me img{flex:none;width:5rem;height:5rem;object-fit:cover}\
.me h1{margin:0}\
";

/// The policy of a page of somebody's own, which has that sheet as well, and pictures from
/// this server.
const OWN_POLICY: &str = "default-src 'none'; \
     style-src 'sha256-ru1A9xtigwDsrd906cB2dWHtZGPXCS+TN11691vX7BE=' \
     'sha256-AA2/M3DFWwKWBXH2PldcJccIvfepqwmWdHXAY5EabWE='; img-src 'self'; frame-ancestors 'none'; base-uri 'none'";

/// For how long whoever has a page of somebody's own, or its feed, need not ask again, in
/// seconds as a header has it. Each time that nobody asks is power that stays in the battery.
pub(super) const KEEP: &str = "public, max-age=300";

/// Who looks at a page.
pub(super) enum Who<'a> {
    /// Anybody: nothing on it may be of an account but what its owner has switched on for
    /// everybody, nor of the box but its state and how full its battery is.
    Nobody,
    /// Somebody who has just shown who they are.
    Account(&'a Let),
}

/// What goes round a page.
pub(super) struct Frame<'a> {
    /// Where this server is: `https://` and its name.
    pub origin: &'a str,
    /// What the browser and a screen reader say the page is.
    pub title: &'a str,
    /// The address of the place that this is, which is marked among the others,
    /// or nothing if it is none of them.
    pub here: &'static str,
    /// The power state and how full the battery is, or `None` if they could not be read
    /// just now. The page is shown all the same.
    pub power: Option<&'a Power>,
    /// Whether the clock is known to be ahead, which closes writes too.
    pub ahead: bool,
    /// Who looks at it.
    pub who: Who<'a>,
    /// The time, and for the owner what was read of the battery and the panel.
    pub now: &'a power::Now,
    /// Whether it has the places one can go to, the line at its foot and how full the
    /// battery is. The page that asks whether an app is let in has none of them: nothing
    /// there leads away from the question.
    pub places: bool,
    /// The address of the feed that goes with it, for a page of somebody's own. That has
    /// pictures, and may be kept for a while by whoever got it.
    pub feed: Option<&'a str>,
}

/// A whole page. `main` is all that is in the frame.
///
/// When the sun shines on the panel says where this server stands, and the zone does
/// so too. So the figures in [`Frame::now`] are looked at here only if the owner of
/// the box is the one who looks. The time is by UTC for everybody else. How full the
/// battery is comes with [`Frame::power`], and is for all.
///
/// Where there are places, a form can only be sent to this server. Where there are
/// none, the answer to it sends the browser on to an app.
pub(super) fn page(status: u16, frame: &Frame<'_>, main: Html) -> Response {
    let host = host_of(frame.origin);
    let owners = matches!(frame.who, Who::Account(who) if who.owner);
    let mut html = Html::new();
    html.put("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>");
    match frame.feed {
        Some(_) => html.words(frame.title),
        None => html.say(frame.title),
    };
    html.fill(" (\u{1})</title><style>", &[host])
        .put(STYLE)
        .put("</style>");
    if let Some(feed) = frame.feed {
        html.fill(
            "<link rel=\"alternate\" type=\"application/atom+xml\" href=\"\u{1}\"><style>",
            &[feed],
        )
        .put(OWN_STYLE)
        .put("</style>");
    }
    html.put("</head><body><header>");
    match frame.who {
        // With the server's own name: at the address of a handle there may be a page of
        // somebody's own.
        Who::Nobody => html.fill("<a href=\"\u{1}/\">\u{1}</a>", &[frame.origin, host]),
        // The front door knows nobody, and only the password leads back from it.
        Who::Account(_) => html.fill("<span>\u{1}</span>", &[host]),
    };
    if let Some(power) = frame.power {
        let state = power.state.name().replace('-', " ");
        html.fill("<mark>\u{1}</mark>", &[&state]);
        if frame.ahead || !power.state.writes_open() {
            html.put("<span>writes closed</span>");
        }
        if frame.places {
            power::bar(&mut html, power, frame.now.micros);
        }
    }
    let zone = frame.now.zone().filter(|_| owners);
    let wall = frame.now.wall(zone);
    power::tell(
        &mut html,
        "<time>\u{1} <strong>\u{1}</strong> \u{1}</time>",
        &[Said::Day(wall), Said::Clock(wall), Said::Zone(zone)],
    );
    if frame.places {
        html.put("<a href=\"#places\">Places</a>");
    }
    html.put("</header><main>").0.push_str(&main.0);
    if frame.feed.is_some() {
        html.put("<footer>Solar PDS. This page: no script, no cookies.</footer>");
    } else if frame.places {
        html.put("<footer>Solar PDS. This page: one request, no script, no cookies.</footer>");
    }
    html.put("</main>");
    if owners {
        power::side(&mut html, frame.now);
    }
    if frame.places {
        places(&mut html, frame);
    }
    html.put("</body></html>");
    let mut response = bare(status, html.0.into_bytes());
    if frame.feed.is_some() {
        response.headers.retain(|(name, _)| *name != "pragma");
        for (name, value) in &mut response.headers {
            match *name {
                "content-security-policy" => *value = OWN_POLICY.into(),
                "cache-control" => *value = KEEP.into(),
                _ => {}
            }
        }
    }
    if frame.places {
        response
            .headers
            .push(("content-security-policy", "form-action 'self'".into()));
    }
    response
        .headers
        .push(("content-type", "text/html; charset=utf-8".into()));
    if let Some(seconds) = crate::oauth::wait(status) {
        response.headers.push(("retry-after", seconds.into()));
    }
    response
}

/// Writes where on this server a page is: its name, and what the page is called in a word
/// or two.
pub(super) fn crumbs(html: &mut Html, origin: &str, here: &str) {
    html.fill(
        "<p><code>\u{1} / <b>\u{1}</b></code></p>",
        &[host_of(origin), here],
    );
}

/// Writes why nothing can be written to this server just now, on black at the head of a
/// page, if that is so: the state it is in, or its clock. A server that is thrifty takes
/// writes, and has a quiet line that says what that is.
pub(super) fn closed(html: &mut Html, power: &Power, ahead: bool) {
    // The clock is said first. It is what somebody has to put right.
    let why = if ahead {
        "The clock of this server is wrong.</strong> Writes are closed until it is right: another server says it is more than five minutes ahead. Everything can be read"
    } else {
        match power.state {
            PowerState::Awake => return,
            PowerState::Thrifty => {
                html.put("<p class=\"set\"><strong>Thrifty.</strong> To save power, whole accounts and videos are sent out one at a time. Reading and writing go on as always.</p>");
                return;
            }
            PowerState::WindingDown => {
                "Winding down.</strong> Writes are closed. The store is being put in order so that the power can go. Everything can still be read"
            }
            PowerState::Asleep => {
                "Asleep.</strong> Writes are closed. The store is in order, and the power can go. Until it does, everything can still be read"
            }
            PowerState::Waking => {
                "Waking.</strong> Writes are closed until the clock and the store have been checked. Everything can be read"
            }
        }
    };
    html.put("<p class=\"shut\"><strong>")
        .put(why)
        .put(", and apps can be let in and signed out.</p>");
}

/// Begins a line for somebody to type on the machine this server is on: the program, what
/// it is to do, and where the store is. The caller writes what comes after, and `</pre>`.
///
/// `store` is where the store is, and is given for the owner of the box alone. Nobody else
/// is told where anything is on it, and has a line to send to whoever runs it.
pub(super) fn typed<'a>(
    html: &'a mut Html,
    command: &'static str,
    store: Option<&Path>,
) -> &'a mut Html {
    html.put("<pre>");
    let store = match store {
        Some(path) => {
            let path = path.to_string_lossy();
            if path.starts_with("/var/lib/solarpds/") {
                // Where the service has it, which runs as somebody of its own.
                html.put("sudo -u solarpds ");
            }
            crate::quoted(&path)
        }
        None => "<store>".into(),
    };
    html.put("solarpds ").put(command).put(" ").say(&store)
}

/// The day of a time in microseconds, by UTC, such as `2 Dec 2026`. Its parts stay on one
/// line.
pub(super) fn day(micros: u64) -> String {
    let mut date = Vec::new();
    solarpds_http::http_date(micros / 1_000_000, &mut date);
    let day = String::from_utf8_lossy(date.get(5..16).unwrap_or_default());
    day.trim_start_matches('0').replace(' ', "\u{a0}")
}

/// Writes the places one can go to from a page.
///
/// For somebody who is signed in each is a button of the one form that
/// [`go`](super::places::go) puts on every page of theirs, since what stands for their
/// password goes along, and no address may have that in it. For anybody else they are
/// links, with this server's own name: the page may have been opened at the address of
/// somebody's handle, and a form that is sent from there is refused.
fn places(html: &mut Html, frame: &Frame<'_>) {
    html.put("<nav id=\"places\"><h2>Places</h2>");
    let mut place = |at: &'static str, word: &'static str| {
        if at == frame.here {
            html.put("<b aria-current=\"page\">").put(word).put("</b>");
            return;
        }
        match frame.who {
            Who::Nobody => html
                .fill("<a href=\"\u{1}", &[frame.origin])
                .put(at)
                .put("\">")
                .put(word)
                .put("</a>"),
            Who::Account(_) => html
                .put("<button form=\"f\" formaction=\"")
                .put(at)
                .put("\">")
                .put(word)
                .put("</button>"),
        };
    };
    let Who::Account(who) = frame.who else {
        place("/", "Front door");
        place("/account", "Sign in");
        html.put("<p class=\"soft\">Not signed in.</p></nav>");
        return;
    };
    place("/account", "Account");
    place("/account/apps", "Apps");
    place("/account/passwords", "App passwords");
    place("/account/settings", "Settings");
    if who.owner {
        place("/power", "Power");
        place("/box", "The box");
    }
    html.fill("<p class=\"soft\">Signed in as<br>\u{1}</p><p class=\"soft\">To sign out, close this tab. On a machine others use, close the browser.</p></nav>", &[name_of(&who.account)]);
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
    use solarpds_drisl::Cid;
    use solarpds_repo::token::base64url;
    use solarpds_store::readings::{LastReading, Reading};
    use solarpds_store::{Account, PowerState};
    use solarpds_syntax::Tid;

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
        let hash = base64url(&solarpds_drisl::sha256(OWN_STYLE.as_bytes()));
        let hash = hash.replace('-', "+").replace('_', "/");
        let own = policy.replacen("=';", &format!("=' 'sha256-{hash}='; img-src 'self';"), 1);
        assert_eq!(OWN_POLICY, own, "the hash of the other is sha256-{hash}=");
        // Between the tags there is the style sheet and nothing more, since
        // the hash is of all that is there.
        let page = text(&drawn(Who::Nobody, &|_| {})).to_owned();
        assert!(page.contains(&format!("<style>{STYLE}</style>")));
    }

    /// The box of these tests: a reading of seven minutes ago, by a clock that is an
    /// hour ahead of UTC.
    fn now() -> power::Now {
        let micros = 1_798_292_520_000_000;
        power::Now {
            micros,
            last: Some(LastReading {
                at_micros: micros - 420_000_000,
                reading: Reading {
                    battery: Some(65),
                    zone: Some(3_600),
                    ..Reading::default()
                },
            }),
            ..power::Now::at(micros)
        }
    }

    /// A page in its frame, as it is for whoever looks, or as `otherwise` has it.
    fn drawn(who: Who<'_>, otherwise: &dyn Fn(&mut Frame<'_>)) -> Response {
        let power = Power {
            state: PowerState::Awake,
            retry_after: None,
            since_micros: 0,
            set_this_boot: false,
            // Another charge than the owner's reading has, which is not to be the one that
            // stands in the bar.
            battery: Some((64, 1_798_292_100_000_000)),
        };
        let mut frame = Frame {
            origin: "https://pds.test",
            title: "A <page>",
            here: "",
            power: Some(&power),
            ahead: false,
            who,
            now: &now(),
            places: true,
            feed: None,
        };
        otherwise(&mut frame);
        let mut main = Html::new();
        main.put("<p>All of it.</p>");
        page(200, &frame, main)
    }

    /// Somebody who is signed in.
    fn somebody(owner: bool) -> Let {
        let cid = Cid::of_raw(b"x");
        let account = Account {
            id: 1,
            did: "did:web:ada.test".into(),
            commit: cid,
            rev: Tid::from_parts(1, 0).unwrap(),
            data: cid,
            handle: Some("ada.<i>.test".into()),
        };
        Let {
            account,
            ticket: "the ticket".into(),
            owner,
        }
    }

    #[test]
    fn anybody_gets_a_page_with_ways_in_and_nothing_of_the_box_but_its_charge() {
        let page = drawn(Who::Nobody, &|_| {});
        let page = text(&page);
        assert!(page.contains("<title>A &lt;page&gt; (pds.test)</title>"));
        let (_, body) = page.split_once("</style></head><body>").unwrap();
        let cells = "<b></b>".repeat(13) + &"<i></i>".repeat(7);
        let meter = format!("<span class=\"m\" aria-hidden=\"true\">{cells}</span>");
        assert_eq!(
            body.replace(&meter, "[meter]"),
            "<header><a href=\"https://pds.test/\">pds.test</a><mark>awake</mark>[meter]<span>battery \
             64%</span><time>Sat\u{a0}26\u{a0}Dec <strong>13:42</strong> UTC</time><a href=\"#places\">Places</a></header><main>\
             <p>All of it.</p><footer>Solar PDS. This page: one request, no script, no \
             cookies.</footer></main><nav id=\"places\"><h2>Places</h2>\
             <a href=\"https://pds.test/\">Front door</a>\
             <a href=\"https://pds.test/account\">Sign in</a>\
             <p class=\"soft\">Not signed in.</p></nav></body></html>"
        );
    }

    #[test]
    fn who_is_signed_in_goes_about_by_buttons_and_only_the_owner_to_the_box() {
        let [owner, other] = [true, false].map(somebody);
        let page = |who| {
            let page = drawn(Who::Account(who), &|frame| frame.here = "/account/apps");
            text(&page).to_owned()
        };
        let (owners, others) = (page(&owner), page(&other));
        for page in [&owners, &others] {
            assert!(page.contains("<b aria-current=\"page\">Apps</b>"), "{page}");
            assert!(!page.contains("formaction=\"/account/apps\""), "{page}");
            for (at, word) in [
                ("/account", "Account"),
                ("/account/passwords", "App passwords"),
            ] {
                let button = format!("<button form=\"f\" formaction=\"{at}\">{word}</button>");
                assert!(page.contains(&button), "{button}: {page}");
            }
            assert!(page.contains("Signed in as<br>ada.&lt;i&gt;.test</p>"));
            // The front door knows nobody, and there is no way back from it but the
            // password.
            assert!(
                page.contains("<header><span>pds.test</span><mark>"),
                "{page}"
            );
            assert!(!page.contains("href=\"/\""), "{page}");
            // It is in a form, where it has to be, and not said on the way there.
            assert!(!page.contains("the ticket"));
        }
        for at in ["\"/power\"", "\"/box\""] {
            assert!(owners.contains(at) && !others.contains(at), "{at}");
        }
        // The clock on the wall is for the owner alone: how far it is from UTC says the longitude.
        assert!(owners.contains("<strong>14:42</strong> UTC+1</time>"));
        assert!(others.contains("<strong>13:42</strong> UTC</time>"));
    }

    #[test]
    fn the_bar_says_when_writes_are_closed_and_nothing_that_is_not_known() {
        let closed = "<span>writes closed</span>";
        let ahead = drawn(Who::Nobody, &|frame| frame.ahead = true);
        assert!(text(&ahead).contains(&format!("<mark>awake</mark>{closed}")));
        let unread = drawn(Who::Nobody, &|frame| frame.power = None);
        assert!(!text(&unread).contains("<mark>"));
        for (state, says) in [
            (PowerState::Thrifty, "<mark>thrifty</mark><time>"),
            (PowerState::Asleep, "<mark>asleep</mark><span>"),
            (PowerState::WindingDown, "<mark>winding down</mark><span>"),
        ] {
            let power = Power {
                state,
                retry_after: None,
                since_micros: 0,
                set_this_boot: false,
                battery: None,
            };
            let now = power::Now::at(0);
            let frame = Frame {
                origin: "https://pds.test",
                title: "",
                here: "",
                power: Some(&power),
                ahead: false,
                who: Who::Nobody,
                now: &now,
                places: true,
                feed: None,
            };
            let page = page(200, &frame, Html::new());
            assert!(text(&page).contains(says), "{says}");
        }
    }

    #[test]
    fn a_form_stays_here_but_on_the_page_that_sends_people_on() {
        let policies = |places: bool| {
            let page = drawn(Who::Nobody, &|frame| frame.places = places);
            let policies = page.headers.iter();
            let policies = policies.filter(|(name, _)| *name == "content-security-policy");
            let policies: Vec<String> = policies.map(|(_, value)| value.to_string()).collect();
            (policies, text(&page).to_owned())
        };
        let (with, _) = policies(true);
        assert_eq!(with, [HEADERS[0].1, "form-action 'self'"]);
        let (without, page) = policies(false);
        assert_eq!(without, [HEADERS[0].1]);
        for part in ["<nav", "#places", "<footer>", "battery", "64%"] {
            assert!(!page.contains(part), "{part}");
        }
    }

    #[test]
    fn a_line_is_filled_in_with_what_is_harmless() {
        let mut html = Html::new();
        html.fill("<a href=\"\u{1}\">\u{1}</a>", &["\"x", "<b>\u{1}\u{202e}"])
            .fill("\u{1}\u{1}", &["", "1"])
            .fill("<hr>", &[]);
        assert_eq!(html.0, "<a href=\"&quot;x\">&lt;b&gt;</a>1<hr>");
    }

    #[test]
    #[should_panic(expected = "marks and values")]
    fn a_line_with_a_value_too_few_is_found_by_whatever_test_draws_it() {
        Html::new().fill("\u{1} of \u{1}", &["one"]);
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
    fn what_is_read_keeps_its_lines_and_its_joined_emoji_and_nothing_else() {
        let written =
            "\u{1f469}\u{200d}\u{1f33e}\u{fe0f} \u{202e}<b>\u{200b}\r\n\u{ffff}'\u{1}\u{fffe}";
        let mut html = Html::new();
        html.lines(written);
        let kept = "\u{1f469}\u{200d}\u{1f33e}\u{fe0f} &lt;b&gt;";
        assert_eq!(html.0, format!("{kept}<br>&#39;"));
        // In a feed it is text. There is no line in a name, and what were two words are still two.
        let mut feed = Html::new();
        feed.quote(&html).words("a\nb");
        assert_eq!(
            feed.0,
            format!("{}&lt;br&gt;&amp;#39;a b", kept.replace('&', "&amp;"))
        );
    }

    #[test]
    fn a_day_is_written_as_people_write_one() {
        assert_eq!(day(1_798_000_000_000_000), "23\u{a0}Dec\u{a0}2026");
        assert_eq!(day(0), "1\u{a0}Jan\u{a0}1970");
    }

    #[test]
    fn a_line_to_type_is_whole_for_the_owner_and_names_no_place_to_anybody_else() {
        let line = |store: Option<&str>| {
            let mut html = Html::new();
            typed(&mut html, "accounts", store.map(Path::new)).put("</pre>");
            html.0
        };
        for (store, says) in [
            (
                Some("/var/lib/solarpds/store.db"),
                "sudo -u solarpds solarpds accounts /var/lib/solarpds/store.db",
            ),
            (Some("s.db"), "solarpds accounts s.db"),
            (
                Some("/my disk/<it's>.db"),
                "solarpds accounts &#39;/my disk/&lt;it&#39;\\&#39;&#39;s&gt;.db&#39;",
            ),
            (None, "solarpds accounts &lt;store&gt;"),
        ] {
            assert_eq!(line(store), format!("<pre>{says}</pre>"));
        }
    }

    #[test]
    fn a_page_begins_with_why_nothing_can_be_written() {
        for (state, ahead, says) in [
            (PowerState::Awake, false, ""),
            (
                PowerState::Awake,
                true,
                "The clock of this server is wrong.",
            ),
            (
                PowerState::Asleep,
                true,
                "The clock of this server is wrong.",
            ),
            (PowerState::Asleep, false, "Asleep."),
            (PowerState::WindingDown, false, "Winding down."),
            (PowerState::Waking, false, "Waking."),
        ] {
            let power = Power {
                state,
                retry_after: None,
                since_micros: 0,
                set_this_boot: false,
                battery: None,
            };
            let mut html = Html::new();
            closed(&mut html, &power, ahead);
            if says.is_empty() {
                assert_eq!(html.0, "", "{state:?}");
                continue;
            }
            let begins = format!("<p class=\"shut\"><strong>{says}</strong> Writes are closed");
            assert!(html.0.starts_with(&begins), "{}", html.0);
            assert!(
                html.0
                    .ends_with(" read, and apps can be let in and signed out.</p>")
            );
        }
    }

    #[test]
    fn a_page_says_what_thrifty_is_and_that_writes_are_open() {
        let power = Power {
            state: PowerState::Thrifty,
            retry_after: None,
            since_micros: 0,
            set_this_boot: false,
            battery: None,
        };
        let mut html = Html::new();
        closed(&mut html, &power, false);
        assert_eq!(
            html.0,
            "<p class=\"set\"><strong>Thrifty.</strong> To save power, whole accounts and videos \
             are sent out one at a time. Reading and writing go on as always.</p>"
        );
        // A clock that is wrong closes them all the same.
        let mut html = Html::new();
        closed(&mut html, &power, true);
        assert!(html.0.contains("The clock") && !html.0.contains("Thrifty"));
    }

    #[test]
    fn a_place_is_named_without_a_way_out_of_it() {
        let mut html = Html::new();
        crumbs(&mut html, "https://pds.test", "app <passwords>");
        let says = "<p><code>pds.test / <b>app &lt;passwords&gt;</b></code></p>";
        assert_eq!(html.0, says);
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
        // The line of what is drawn, where it crosses the bars of the sun. They are of the
        // same yellow by day and by night, and let the paper through as the sheet has it.
        for scheme in STYLE.split(":root{").skip(1) {
            let colour = |name: &str| {
                let at = scheme.find(&format!("--{name}:")).unwrap() + name.len() + 3;
                scheme[at..at + 7].to_owned()
            };
            let (_, opacity) = scheme.split_once("svg{fill-opacity:").unwrap_or(("", "1}"));
            let opacity: f64 = opacity.split('}').next().unwrap().parse().unwrap();
            let bar: String = [1, 3, 5]
                .map(|at| {
                    let part =
                        |of: &str| f64::from(u8::from_str_radix(&of[at..at + 2], 16).unwrap());
                    let mixed =
                        part("#ffd21f") * opacity + part(&colour("paper")) * (1.0 - opacity);
                    format!("{:02x}", mixed.round() as u8)
                })
                .concat();
            let (bar, line) = (luminance(&format!("#{bar}")), luminance(&colour("ink")));
            let ratio = (bar.max(line) + 0.05) / (bar.min(line) + 0.05);
            assert!(ratio >= 4.5, "{ratio}: {scheme}");
        }
        // The state, which is on yellow by day and by night.
        let (_, mark) = STYLE.split_once("mark{background:").unwrap();
        let (on, words) = mark.split_once(";color:").unwrap();
        assert!((luminance(on) + 0.05) / (luminance(words) + 0.05) >= 4.5);
    }
}
