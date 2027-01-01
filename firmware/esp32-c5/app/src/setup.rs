//! The page that a phone gets while the board is set up, what comes of each of its buttons, and the
//! answers that send a phone there. It knows nothing of the chip or the card, so that a computer can
//! try all of it: `on_a_computer.rs`. What carries it out is in `portal.rs`.

use crate::rewrite;
use crate::settings::Settings;
use crate::which::{self, MOST, Network};
use solarpds_http::{Request, single};
use std::io::{self, ErrorKind};
use std::net::Ipv4Addr;

/// The board's address in its own network: another one each time, out of two random bytes. At an
/// address that others have too, such as 192.168.4.1, a phone may show a page that it has kept from
/// somebody else's network. This one is never longer than twelve signs, which the screen has room
/// for.
pub fn address(random: [u8; 2]) -> Ipv4Addr {
    Ipv4Addr::new(10, 16 + random[0] % 224, random[1], 1)
}

/// An answer to a request.
#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    /// Its status.
    pub status: u16,
    /// Where to go instead, if anywhere.
    pub to: Option<String>,
    /// What is shown, in HTML.
    pub page: String,
}

/// How the setup stands.
pub struct Setup {
    /// What is in `solarpds.txt`, if there is one.
    text: Option<String>,
    networks: Vec<Network>,
    /// What is wrong with other networks there, or with all of the file.
    wrong: Vec<String>,
    /// Whether the file is such that it must not be changed.
    is_closed: bool,
    /// The server's name, if the file had none when this began and a server is to run: then the
    /// page asks for it.
    hostname: Option<String>,
    /// The names that were seen, the strongest first.
    seen: Vec<String>,
    /// Where the page is.
    address: Ipv4Addr,
    /// What each button of the page brings along, which no other site can know.
    token: String,
    /// How often the networks were changed, which a page says of itself: an older one has another
    /// list.
    changes: u32,
    /// How often the page was asked for or used.
    pub uses: u32,
    /// Whether somebody is done.
    pub is_done: bool,
}

/// What somebody chose or typed, which stays in the page until it was taken.
#[derive(Default)]
struct Typed {
    name: String,
    other: String,
    password: String,
    hostname: String,
}

/// A part of the page that something can be wrong with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Name,
    Other,
    Password,
    Hostname,
    None,
}

/// What came of a button: what there is to say, and about what if it was refused.
type Came = Result<String, (Part, String)>;

impl Setup {
    /// `text` is what the file has, or nothing if there is none, or why it cannot be read.
    pub fn new(
        text: Result<Option<String>, String>,
        seen: impl Iterator<Item = Vec<u8>>,
        address: Ipv4Addr,
        token: String,
    ) -> Setup {
        let mut names: Vec<String> = Vec::new();
        for name in seen.filter_map(|name| String::from_utf8(name).ok()) {
            if rewrite::can_be_written(&name)
                && !name.contains(is_unseen_sign)
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
        let mut setup = Setup {
            text: None,
            networks: Vec::new(),
            wrong: Vec::new(),
            is_closed: false,
            hostname: None,
            seen: names,
            address,
            token,
            changes: 0,
            uses: 0,
            is_done: false,
        };
        let settings = text.and_then(|text| {
            let settings = Settings::parse(text.as_deref().unwrap_or_default())?;
            setup.text = text;
            Ok(settings)
        });
        match settings {
            Ok(settings) => {
                let (known, wrong) = which::known(|name| settings.get(name));
                setup.networks = known;
                // That there is none yet is seen without that.
                let wrong = wrong
                    .iter()
                    .filter(|what| !what.ends_with("do not say `ssid`"));
                setup.wrong = wrong.map(|what| format!("Passed over: {what}")).collect();
                let lacks = settings.get("hostname").is_none()
                    && settings.get("job").is_none_or(|job| job == "serve");
                setup.hostname = lacks.then(String::new);
            }
            Err(error) => {
                setup.wrong.push(format!(
                    "solarpds.txt cannot be changed here ({error}). Put it right on a computer"
                ));
                setup.is_closed = true;
            }
        }
        setup
    }

    /// Answers a request. `put` writes the file, and nothing counts before that is done.
    pub fn answer(
        &mut self,
        asked: &Request<'_>,
        body: &[u8],
        put: impl FnOnce(&str) -> io::Result<()>,
    ) -> Answer {
        // A phone that looks whether there is internet asks for something of its maker's, and gets
        // here since all names lead here. So does a site whose name somebody has lead here later.
        let host = asked.header("host").unwrap_or_default();
        if host.strip_suffix(":80").unwrap_or(host) != self.address.to_string() {
            return self.elsewhere();
        }
        let shown = |page| Answer {
            status: 200,
            to: None,
            page,
        };
        match (asked.method, asked.path) {
            ("GET" | "HEAD", "/") => {
                self.uses += 1;
                shown(self.page(&Typed::default(), None))
            }
            ("POST", "/") => {
                let Some(fields) = Fields::read(body).filter(|one| one.token == self.token) else {
                    return self.elsewhere();
                };
                self.uses += 1;
                let mut typed = fields.typed;
                let came = self.act(&fields.does, fields.changes, &mut typed, put);
                shown(if self.is_done {
                    done()
                } else {
                    self.page(&typed, Some(&came))
                })
            }
            _ => Answer {
                status: 404,
                to: None,
                page: page(TITLE, "<p>There is nothing here.</p>"),
            },
        }
    }

    /// Does what a button of the page is for, and says what came of it. What was typed is taken out
    /// of `typed` if it was of use.
    fn act(
        &mut self,
        does: &str,
        changes: Option<u32>,
        typed: &mut Typed,
        put: impl FnOnce(&str) -> io::Result<()>,
    ) -> Came {
        let nothing = |says: &str| (Part::None, says.to_owned());
        let is_done = does == "done";
        if self.is_closed {
            self.is_done = is_done;
            return Err(nothing("The file cannot be changed here."));
        }
        let mut networks: Vec<(String, String)> = (self.networks.iter())
            .map(|one| (one.name.clone(), one.password.clone()))
            .collect();
        let mut hostname = None;
        let says = if is_done || does == "add" {
            let mut says = Vec::new();
            if !is_done || typed.has_network() {
                says.push(typed.network(&mut networks)?);
            }
            if let Some(is) = &self.hostname
                && typed.hostname.trim() != is
            {
                let name = typed.hostname()?;
                says.push(format!("The server's name is {name} now."));
                hostname = Some(name);
            }
            says.join(" ")
        } else {
            let gone = || nothing("The list was another one by then. This is how it is now.");
            let (does, n) = does.split_once('-').ok_or_else(gone)?;
            let n: usize = n.parse().map_err(|_| gone())?;
            if changes != Some(self.changes) || n >= networks.len() {
                return Err(gone());
            }
            let name = networks[n].0.clone();
            match does {
                "up" if n > 0 => {
                    networks.swap(n - 1, n);
                    format!("{name} is tried earlier now.")
                }
                "down" if n + 1 < networks.len() => {
                    networks.swap(n, n + 1);
                    format!("{name} is tried later now.")
                }
                "remove" => {
                    networks.remove(n);
                    format!("{name} was removed.")
                }
                _ => return Err(gone()),
            }
        };
        let is_as_it_was = hostname.is_none()
            && networks.len() == self.networks.len()
            && (networks.iter().zip(&self.networks))
                .all(|(new, old)| new.0 == old.name && new.1 == old.password);
        if !is_as_it_was {
            let networks: Vec<Network> = (networks.into_iter())
                .map(|(name, password)| Network { name, password })
                .collect();
            let text = rewrite::with(self.text.as_deref(), &networks, hostname.as_deref())
                .map_err(|error| (Part::None, format!("{error}.")))?;
            put(&text).map_err(|error| nothing(of_the_card(error.kind())))?;
            (self.text, self.networks) = (Some(text), networks);
            self.changes += 1;
            self.wrong.clear();
            if hostname.is_some() {
                self.hostname = hostname;
            }
        }
        if is_done || does == "add" {
            *typed = Typed::default();
        }
        if is_done {
            if self.networks.is_empty() {
                let says = "The board knows no network yet, so it has nothing to start with. Add one \
                            first.";
                return Err((Part::Name, says.into()));
            }
            if self.hostname.as_ref().is_some_and(String::is_empty) {
                let says = "The board cannot start without the server's name. If you do not know it \
                            yet, press the button on the board to end this: the networks are kept.";
                return Err((Part::Hostname, says.into()));
            }
            self.is_done = true;
        }
        Ok(says)
    }

    /// The page as it is now, with what was typed and what came of it. It has the names of the
    /// networks, and none of the passwords that the board knows.
    fn page(&self, typed: &Typed, came: Option<&Came>) -> String {
        let (about, says) = match came {
            None => (Part::None, String::new()),
            Some(Ok(says)) => (Part::None, says.clone()),
            // There is no list if nothing was seen.
            Some(Err((Part::Name, says))) if self.seen.is_empty() => {
                (Part::Other, format!("Not done: {says}"))
            }
            Some(Err((about, says))) => (*about, format!("Not done: {says}")),
        };
        let mut out = format!("<h1>{TITLE}</h1>");
        if !says.is_empty() {
            // Whoever has the page read to them hears this first: it has the focus, and is in the
            // title.
            out += &format!(
                "<p class=says id=says tabindex=-1 autofocus>{}</p>",
                plain(&says)
            );
        }
        for what in &self.wrong {
            out += &format!("<p class=says>{}.</p>", plain(what));
        }
        out += &format!(
            "<form method=post action=\"/\" autocomplete=off>\
             <input type=hidden name=token value=\"{}\">\
             <input type=hidden name=changes value={}>",
            self.token, self.changes
        );
        // What goes with a field that was refused.
        let bad = |part| match about == part {
            true => " aria-invalid=true aria-describedby=says",
            false => "",
        };
        let as_typed = "autocapitalize=none autocorrect=off spellcheck=false";
        if !self.is_closed {
            out += "<h2>Add a network, or give one a new password</h2>";
            if self.seen.is_empty() {
                out += "<p>The board saw none that it could join.</p>";
            } else {
                out += &format!(
                    "<label>What the board saw <select name=name{}>\
                     <option value=\"\">Choose one</option>",
                    bad(Part::Name)
                );
                for name in &self.seen {
                    let chosen = if *name == typed.name { " selected" } else { "" };
                    let name = plain(name);
                    out += &format!("<option value=\"{name}\"{chosen}>{name}</option>");
                }
                out += "</select></label>";
            }
            out += &format!(
                "<label>Or another name, as the router has it <input name=other maxlength=32 \
                 value=\"{}\" {as_typed}{}></label>\
                 <label>Its password <input name=password minlength=8 maxlength=64 value=\"{}\" \
                 {as_typed}{}></label><button name=do value=add>Add</button>\
                 <p>It needs WPA2 or WPA3 and a password. One that also asks for a user's name cannot \
                 be joined.</p>",
                plain(&typed.other),
                bad(Part::Other),
                plain(&typed.password),
                bad(Part::Password),
            );
        }
        out += "<h2>What it knows</h2>";
        out += if self.networks.is_empty() {
            "<p>No network yet.</p>"
        } else {
            "<p>It tries them from the top. They are on the card already.</p><ol>"
        };
        for (n, one) in self.networks.iter().enumerate() {
            let name = plain(&one.name);
            out += &format!("<li><b>{name}</b><br>");
            for (does, word, is_there) in [
                ("up", "Up", n > 0),
                ("down", "Down", n + 1 < self.networks.len()),
                ("remove", "Remove", true),
            ] {
                let off = if is_there { "" } else { " disabled" };
                out += &format!(
                    "<button name=do value={does}-{n} formnovalidate \
                     aria-label=\"{word}: {name}\"{off}>{word}</button>"
                );
            }
            out += "</li>";
        }
        if !self.networks.is_empty() {
            out += "</ol>";
        }
        if let Some(hostname) = &self.hostname {
            let is = [&typed.hostname, hostname];
            let is = is.into_iter().find(|name| !name.is_empty());
            out += &format!(
                "<h2>The server's name</h2><p>The name under which the world asks for this server, \
                 such as pds.example.com. Whatever passes requests on to the board answers to it. \
                 Each account on the board says that it lives there, so take one that you will keep.\
                 </p><label>Its name, without https:// <input name=hostname maxlength=253 \
                 inputmode=url value=\"{}\" {as_typed}{}></label>",
                plain(is.map_or("", String::as_str)),
                bad(Part::Hostname),
            );
        }
        out += "<h2>Done?</h2><p>What you typed above is kept as well.</p>\
                <button name=do value=done>Start the board</button></form>\
                <p>This closes ten minutes after you last used it, and after an hour in any case. \
                Then the board starts by itself, with what is on the card.</p>";
        let title = match says.is_empty() {
            true => TITLE.to_owned(),
            false => format!("{says} {TITLE}"),
        };
        page(&title, &out)
    }

    /// Sends whoever asked to the page. Apple's devices want something to be shown with it.
    fn elsewhere(&self) -> Answer {
        let to = format!("http://{}/", self.address);
        Answer {
            status: 303,
            page: page(TITLE, &format!("<p><a href=\"{to}\">{TITLE}</a></p>")),
            to: Some(to),
        }
    }
}

impl Typed {
    /// Whether there is anything about a network.
    fn has_network(&self) -> bool {
        !(self.name.is_empty() && self.other.trim().is_empty() && self.password.is_empty())
    }

    /// Puts the network that was typed among the others, and says what came of it.
    fn network(&mut self, networks: &mut Vec<(String, String)>) -> Came {
        let other = self.other.trim();
        let (part, name) = match other {
            "" => (Part::Name, self.name.clone()),
            other => (Part::Other, other.to_owned()),
        };
        if name.is_empty() {
            return Err((part, "Which network? Choose one, or type its name.".into()));
        }
        if name.len() > 32 {
            let why = "No network has a name that long: it is 32 bytes at most.";
            return Err((part, why.into()));
        }
        if !rewrite::can_be_written(&name) {
            return Err((part, "That name cannot be written down here.".into()));
        }
        let password = &mut self.password;
        let why = if password.is_empty() {
            "the board needs its password"
        } else if password.trim() != password {
            *password = password.trim().to_owned();
            "the password began or ended with a space, which solarpds.txt cannot have. Did the \
             keyboard add it? It is gone now: press the button again if that is right"
        } else if !which::is_password(password) {
            "the password is too short or too long: it is 8 to 63 signs"
        } else if !rewrite::can_be_written(password) {
            "the password has a sign that cannot be written down here"
        } else {
            ""
        };
        if !why.is_empty() {
            return Err((Part::Password, format!("{name}: {why}.")));
        }
        let password = password.clone();
        let is_full = networks.len() == MOST;
        Ok(match networks.iter_mut().find(|(one, _)| *one == name) {
            Some(one) => {
                one.1 = password;
                format!("{name} has another password now.")
            }
            None if is_full => {
                let why = format!("{name}: the board can know {MOST}. Remove one first.");
                return Err((Part::None, why));
            }
            None => {
                networks.push((name.clone(), password));
                format!("{name} was added.")
            }
        })
    }

    /// The server's name that was typed, if it is one: as `card.py` has it.
    fn hostname(&self) -> Result<String, (Part, String)> {
        let name = self.hostname.trim();
        let is_sign = |sign: char| sign.is_ascii_alphanumeric() || matches!(sign, '.' | '-');
        if !name.is_empty() && name.chars().all(is_sign) {
            return Ok(name.to_owned());
        }
        let why = "The server's name is one like pds.example.com, without https:// and with nothing \
                   after it.";
        Err((Part::Hostname, why.into()))
    }
}

/// What a button sends.
struct Fields {
    token: String,
    does: String,
    changes: Option<u32>,
    typed: Typed,
}

impl Fields {
    /// None if it is nothing that the page sends.
    fn read(body: &[u8]) -> Option<Fields> {
        let body = std::str::from_utf8(body).ok()?;
        let field = |name| Some(single(body, name).ok()?.unwrap_or_default().into_owned());
        Some(Fields {
            token: field("token")?,
            does: field("do")?,
            changes: field("changes")?.parse().ok(),
            typed: Typed {
                name: field("name")?,
                other: field("other")?,
                password: field("password")?,
                hostname: field("hostname")?,
            },
        })
    }
}

/// Signs that are not seen, or that have others be read the other way round. A network with one in
/// its name can look just like another in the list.
fn is_unseen_sign(sign: char) -> bool {
    matches!(sign, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// What to do about a card that did not take the file.
fn of_the_card(why: ErrorKind) -> &'static str {
    match why {
        ErrorKind::ReadOnlyFilesystem => {
            "The card takes no writes. Try another one, or change solarpds.txt on a computer."
        }
        ErrorKind::StorageFull => "The card is full.",
        _ => "The card did not take it. Try again, and then another card.",
    }
}

const TITLE: &str = "Wi-Fi for this board";

/// What is shown at the end.
fn done() -> String {
    page(
        "The board starts again",
        "<h1>The board starts again</h1><p>Its screen says which network it joins. That can take a \
         minute. The network that this phone is in now is gone in a moment.</p>\
         <p>If the screen says <b>wrong password?</b>, hold the button on the board for five seconds, \
         until it says <b>let go</b>, and come back. The code is a new one then. If the phone says \
         that the password of Solar is wrong, have it forget Solar first.</p>",
    )
}

/// What is the same in all pages.
fn page(title: &str, of: &str) -> String {
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8>\
         <meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <title>{}</title><style>{STYLE}</style>{of}</html>",
        plain(title)
    )
}

/// The colours are those of the server's own pages, `oauth/pages/html.rs`.
const STYLE: &str = ":root{color-scheme:light dark;--paper:#f2f0e9;--ink:#141414;--line:#141414;\
     --field:#fff;--bad:#9c1f0c}@media(prefers-color-scheme:dark){:root{--paper:#141412;\
     --ink:#eceae2;--line:#8c887c;--field:#24231f;--bad:#ffa391}}\
     body{font:1rem/1.5 system-ui,sans-serif;max-width:32rem;margin:0 auto;\
     padding:1rem;background:var(--paper);color:var(--ink)}h1{font-size:1.5rem}\
     h2{font-size:1.15rem;margin:2rem 0 0}ol{padding-left:1.5rem}li{margin:1rem 0}\
     b{overflow-wrap:anywhere}label{display:block;margin:1rem 0}\
     input,select{box-sizing:border-box;width:100%;font:inherit;padding:.6rem;\
     border:1px solid var(--line);border-radius:.4rem;background:var(--field);color:inherit}\
     [aria-invalid]{border:3px solid var(--bad)}\
     button{font:inherit;padding:.6rem 1rem;margin:.3rem .5rem .3rem 0;\
     border:1px solid #141414;border-radius:.4rem;background:#ffd21f;color:#141414}\
     button:disabled{opacity:.4}.says{padding:.6rem 1rem;border-left:.3rem solid var(--line);\
     background:var(--field);overflow-wrap:anywhere}";

/// A text as it can stand in HTML, also between quotes.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for sign in text.chars() {
        match sign {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\'' => out += "&#39;",
            _ => out.push(sign),
        }
    }
    out
}

/// The answer to a question about a name in the DNS: every name has this address, the board's. So the
/// phone asks the board whatever it asks. `None` if it is no question.
pub fn named(question: &[u8], address: Ipv4Addr) -> Option<Vec<u8>> {
    let (head, rest) = question.split_at_checked(12)?;
    // A question of the usual kind, and one at a time.
    if head[2] & 0xf8 != 0 || head[4..6] != [0, 1] {
        return None;
    }
    let mut at = 0;
    loop {
        match *rest.get(at)? {
            0 => break,
            long @ 1..=63 => at += 1 + usize::from(long),
            _ => return None,
        }
    }
    let asked = rest.get(..at + 5)?;
    // An address of four bytes, on the internet. There is nothing else here.
    let is_address = asked[at + 1..] == [0, 1, 0, 1];
    let mut out = head[..2].to_vec();
    out.extend([
        0x84 | head[2] & 1,
        0x80,
        0,
        1,
        0,
        u8::from(is_address),
        0,
        0,
        0,
        0,
    ]);
    out.extend(asked);
    if is_address {
        // The name from above, the kind, for how long it holds, which is not at all, and how long
        // the address is.
        out.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4]);
        out.extend(address.octets());
    }
    Some(out)
}

/// The signs that the password of the board's network is made of: 32, and none that could be taken
/// for another.
const SIGNS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// A password of nine signs, from as many random bytes. There is no room for more in a code that
/// the screen can show, and that makes one of 2^45.
pub fn password(random: [u8; 9]) -> String {
    let sign = |byte: u8| char::from(SIGNS[usize::from(byte % 32)]);
    random.map(sign).iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "f00dfeedf00dfeed";
    const FILE: &str = "hostname = pds.example.org\nssid = Home\npassword = old secret\n\
                        ssid2 = <b>\"Phone\"&\npassword2 = phone secret\n";
    const ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 200, 30, 1);

    fn of(text: Result<Option<&str>, &str>, seen: &[&[u8]]) -> Setup {
        let text = text.map(|text| text.map(str::to_owned));
        let seen = seen.iter().map(|name| name.to_vec());
        Setup::new(text.map_err(str::to_owned), seen, ADDRESS, TOKEN.into())
    }

    fn setup(text: Option<&str>) -> Setup {
        let (odd, two, same) = (b"\xff\xfe", b"a\nhostname = x", "Ho\u{200b}me".as_bytes());
        let seen: [&[u8]; 9] = [
            b"Home",
            b"Next door",
            b"Home",
            b" odd",
            b"",
            b"<i>",
            odd,
            two,
            same,
        ];
        of(Ok(text), &seen)
    }

    /// What is asked, as it comes from the phone, and what was written to the card by it.
    fn ask(setup: &mut Setup, head: &str, body: &str) -> (Answer, Option<String>) {
        let mut written = None;
        let answer = with(setup, head, body, |text| {
            written = Some(text.to_owned());
            Ok(())
        });
        (answer, written)
    }

    fn with(
        setup: &mut Setup,
        head: &str,
        body: &str,
        put: impl FnOnce(&str) -> io::Result<()>,
    ) -> Answer {
        let head = format!("{head}\r\ncontent-length: {}\r\n\r\n", body.len());
        let (asked, _) = solarpds_http::parse(head.as_bytes(), 8192)
            .unwrap()
            .unwrap();
        setup.answer(&asked, body.as_bytes(), put)
    }

    const HERE: &str = "HTTP/1.1\r\nhost: 10.200.30.1";

    /// Presses a button of the page that there is now: what the page is then, and what was written.
    fn press(setup: &mut Setup, body: &str) -> (String, Option<String>) {
        let body = format!("token={TOKEN}&changes={}&{body}", setup.changes);
        let (answer, written) = ask(setup, &format!("POST / {HERE}"), &body);
        assert_eq!((answer.status, answer.to), (200, None), "{body}");
        (answer.page, written)
    }

    fn look(setup: &mut Setup) -> String {
        let (answer, written) = ask(setup, &format!("GET / {HERE}"), "");
        assert_eq!((answer.status, answer.to, written), (200, None, None));
        answer.page
    }

    #[test]
    fn the_page_has_names_and_no_passwords() {
        let mut setup = setup(Some(FILE));
        let page = look(&mut setup);
        assert!(page.contains("<b>Home</b>"));
        assert!(page.contains("<b>&lt;b&gt;&quot;Phone&quot;&amp;</b>"));
        // Nothing is chosen before somebody does, and what looks like another name is not there.
        assert!(page.contains(
            "<option value=\"\">Choose one</option><option value=\"Home\">Home</option>\
             <option value=\"Next door\">Next door</option><option value=\"&lt;i&gt;\">"
        ));
        assert_eq!(page.matches("<option ").count(), 4);
        assert!(
            !page.contains("secret") && !page.contains("name=hostname"),
            "{page}"
        );
        // All of it is one form, or what was typed in one would be lost with the button of another.
        assert_eq!(page.matches("<form ").count(), 1);
        for says in ["No network yet", "saw none"] {
            assert!(look(&mut of(Ok(None), &[])).contains(says));
        }
        // A browser makes one space of two in what it shows, and sends the value.
        let page = look(&mut of(Ok(None), &[b"two  spaces"]));
        assert!(page.contains("<option value=\"two  spaces\">"));
    }

    #[test]
    fn the_buttons() {
        let mut setup = setup(Some(FILE));
        let mut text = FILE.to_owned();
        for (body, was, is, says) in [
            (
                "do=add&name=Next+door&other=&password=a%20%3D%2B%23%C3%A9+secret",
                "password2 = phone secret\n",
                "password2 = phone secret\nssid3 = Next door\npassword3 = a =+#\u{e9} secret\n",
                "Next door was added.",
            ),
            (
                "do=add&name=Next+door&other=+Hidden+&password=12345678",
                "\u{e9} secret\n",
                "\u{e9} secret\nssid4 = Hidden\npassword4 = 12345678\n",
                "Hidden was added.",
            ),
            (
                "do=add&name=Home&other=&password=new+secret",
                "old secret",
                "new secret",
                "Home has another password now.",
            ),
            (
                "do=remove-1",
                "ssid2 = <b>\"Phone\"&\npassword2 = phone secret\nssid3 = Next door\npassword3 = a \
                 =+#\u{e9} secret\nssid4 = Hidden\npassword4 = 12345678\n",
                "ssid2 = Next door\npassword2 = a =+#\u{e9} secret\nssid3 = Hidden\n\
                 password3 = 12345678\n",
                "&lt;b&gt;&quot;Phone&quot;&amp; was removed.",
            ),
            (
                "do=up-2",
                "ssid2 = Next door\npassword2 = a =+#\u{e9} secret\nssid3 = Hidden\n\
                 password3 = 12345678\n",
                "ssid2 = Hidden\npassword2 = 12345678\nssid3 = Next door\n\
                 password3 = a =+#\u{e9} secret\n",
                "Hidden is tried earlier now.",
            ),
            (
                "do=down-0",
                "ssid = Home\npassword = new secret\nssid2 = Hidden\npassword2 = 12345678\n",
                "ssid = Hidden\npassword = 12345678\nssid2 = Home\npassword2 = new secret\n",
                "Home is tried later now.",
            ),
        ] {
            assert!(text.contains(was), "{body}: {text}");
            text = text.replace(was, is);
            let (page, written) = press(&mut setup, body);
            assert_eq!(written.as_ref(), Some(&text), "{body}");
            // It is said on the page, and first of all in its title.
            assert!(page.contains(&format!(">{says}</p>")), "{body}: {page}");
            assert!(page.contains(&format!("<title>{says} ")), "{body}: {page}");
            assert!(!page.contains("secret") && !page.contains("12345678"));
            assert!(!page.contains(" selected") && !page.contains("aria-invalid=true"));
        }
        assert!(!setup.is_done);
        let (page, written) = press(&mut setup, "do=done&name=&other=&password=");
        assert_eq!((written, setup.is_done), (None, true));
        assert!(page.contains("wrong password?") && page.contains("five seconds"));
    }

    /// Whatever somebody typed is still there after a refusal, and after another button.
    #[test]
    fn what_was_typed_is_not_lost() {
        let mut setup = setup(Some(FILE));
        let (page, written) = press(&mut setup, "do=add&name=Next+door&password=short");
        assert_eq!(written, None);
        for has in [
            ">Not done: Next door: the password is too short",
            "<option value=\"Next door\" selected>",
            "name=password minlength=8 maxlength=64 value=\"short\"",
            "autocorrect=off spellcheck=false aria-invalid=true aria-describedby=says",
        ] {
            assert!(page.contains(has), "{has}: {page}");
        }
        assert_eq!(page.matches("aria-invalid=true").count(), 1);
        let (page, written) = press(&mut setup, "do=remove-1&other=Hi%22dden&password=%3Cshort");
        assert!(written.is_some());
        assert!(page.contains("value=\"Hi&quot;dden\"") && page.contains("value=\"&lt;short\""));
        // The space that a keyboard puts there is taken off, and that is said.
        let (page, written) = press(&mut setup, "do=done&name=Next+door&password=12345678+");
        assert_eq!((written, setup.is_done), (None, false));
        assert!(page.contains("ended with a space") && page.contains("value=\"12345678\""));
        // What was typed and not added is added by the last button.
        let (_, written) = press(&mut setup, "do=done&name=Next+door&password=12345678");
        assert_eq!(
            written.unwrap(),
            "hostname = pds.example.org\nssid = Home\npassword = old secret\nssid2 = Next door\n\
             password2 = 12345678\n"
        );
        assert!(setup.is_done);
    }

    /// Without a network the setup would only open again, and without a name no server starts.
    #[test]
    fn what_the_board_cannot_start_without() {
        let mut setup = setup(None);
        let page = look(&mut setup);
        assert!(page.contains("name=hostname") && page.contains("such as pds.example.com"));
        let (page, _) = press(&mut setup, "do=done&hostname=");
        assert!(
            page.contains("knows no network yet") && !setup.is_done,
            "{page}"
        );
        // The network is good and kept, the name is not.
        let home = "name=Home&password=12345678";
        for odd in [
            "https%3A%2F%2Fpds.example.com",
            "pds.example.com%2F",
            "a+b",
            "a%0Ab",
        ] {
            let (page, written) = press(&mut setup, &format!("do=done&{home}&hostname={odd}"));
            assert_eq!((written, setup.is_done), (None, false), "{odd}");
            assert!(
                page.contains("without https:// and with nothing"),
                "{odd}: {page}"
            );
            assert!(page.contains("value=\"12345678\""), "{odd}: {page}");
        }
        let (page, written) = press(&mut setup, &format!("do=done&{home}&hostname="));
        assert!(
            written
                .unwrap()
                .ends_with("ssid = Home\npassword = 12345678\n")
        );
        assert!(page.contains("cannot start without the server") && !setup.is_done);
        // It can be put right while this is open, and sent again with the next thing.
        for name in ["pds.example.con", "+pds.example.com+"] {
            let (page, written) = press(
                &mut setup,
                &format!("do=add&other=B&password=12345678&hostname={name}"),
            );
            let name = name.trim_matches('+');
            assert!(written.unwrap().ends_with(&format!("hostname = {name}\n")));
            assert!(page.contains(&format!("maxlength=253 inputmode=url value=\"{name}\"")));
        }
        let (_, written) = press(&mut setup, "do=done&hostname=pds.example.com");
        assert_eq!((written, setup.is_done), (None, true));
        // Other jobs need none.
        assert!(!look(&mut of(Ok(Some("job = look\n")), &[])).contains("name=hostname"));
    }

    #[test]
    fn what_is_refused_changes_nothing() {
        let mut setup = setup(Some(FILE));
        for (body, says) in [
            (
                "do=add&name=Home&password=short",
                "Home: the password is too",
            ),
            ("do=add&name=Home&password=", "Home: the board needs its"),
            ("do=add&name=&other=++&password=12345678", "Which network?"),
            ("do=done&name=&password=12345678", "Which network?"),
            ("do=done&name=Home", "Home: the board needs its"),
            (
                "do=add&name=a%0Ahostname+%3D+b&password=12345678",
                "That name",
            ),
            (
                "do=add&name=Home&password=12345678%0D%0Ahostname+%3D+b",
                "has a sign",
            ),
            ("do=add&name=Home&password=12345678%E2%80%A8b", "has a sign"),
            (
                "do=add&other=123456789012345678901234567890123&password=12345678",
                "32 bytes",
            ),
            ("do=up-0", "another one by then"),
            ("do=down-1", "another one by then"),
            ("do=remove-7", "another one by then"),
            ("do=remove", "another one by then"),
            ("do=what-0", "another one by then"),
        ] {
            let (page, written) = press(&mut setup, body);
            assert_eq!(written, None, "{body}");
            assert!(page.contains(says), "{body}: {page}");
            assert!(page.contains(">Not done: "), "{body}: {page}");
        }
        // A page from before the last change has another list.
        let old = format!("token={TOKEN}&changes=7&do=remove-0");
        let (answer, written) = ask(&mut setup, &format!("POST / {HERE}"), &old);
        assert!(written.is_none() && answer.page.contains("another one by then"));
        for name in ["3", "4", "5"] {
            let add = format!("do=add&other={name}&password=12345678");
            assert!(press(&mut setup, &add).1.is_some());
        }
        let (page, written) = press(&mut setup, "do=add&other=6&password=12345678");
        assert!(written.is_none() && page.contains("6: the board can know 5. Remove one first"));
        // One that it knows gets another password all the same.
        let (_, written) = press(&mut setup, "do=add&other=5&password=123456789");
        assert!(written.is_some() && !setup.is_done);
    }

    /// Another site that a phone has open can send a form here, and does not have the token.
    #[test]
    fn who_does_not_come_from_the_page() {
        let mut setup = setup(Some(FILE));
        let to = Some("http://10.200.30.1/".to_owned());
        let add = "do=add&other=Evil&password=12345678";
        for (head, body) in [
            (format!("POST / {HERE}"), add.to_owned()),
            (format!("POST / {HERE}"), format!("token=&{add}")),
            (format!("POST / {HERE}"), format!("token=0&{add}")),
            (format!("POST / {HERE}"), "do=done".to_owned()),
            (
                format!("POST / {HERE}"),
                format!("token={TOKEN}&other=%FF&do=add"),
            ),
            (
                format!("POST / {HERE}"),
                format!("token={TOKEN}&do=done&{add}"),
            ),
            // By a name that somebody has lead here.
            (
                "POST / HTTP/1.1\r\nhost: evil.example".to_owned(),
                format!("token={TOKEN}&{add}"),
            ),
        ] {
            let (answer, written) = ask(&mut setup, &head, &body);
            assert_eq!((answer.status, written), (303, None), "{head} {body}");
            assert_eq!(answer.to, to);
            assert!(!answer.page.contains(TOKEN) && !setup.is_done);
        }
        assert_eq!(setup.networks.len(), 2);
        // What phones ask for to find out whether there is internet.
        for (path, host) in [
            ("/hotspot-detect.html", "captive.apple.com"),
            ("/generate_204", "connectivitycheck.gstatic.com"),
            ("/connecttest.txt", "www.msftconnecttest.com"),
            ("/", "10.200.30.1:8080"),
            ("/", "192.168.4.1"),
        ] {
            let (answer, _) = ask(
                &mut setup,
                &format!("GET {path} HTTP/1.1\r\nhost: {host}"),
                "",
            );
            assert_eq!((answer.status, &answer.to), (303, &to), "{host}");
            assert!(!answer.page.contains("Home"));
        }
        let (answer, _) = ask(&mut setup, &format!("GET /favicon.ico {HERE}"), "");
        assert_eq!(answer.status, 404);
        // None of that is a use of the page, which would keep it open.
        assert_eq!(setup.uses, 0);
        look(&mut setup);
        press(&mut setup, "do=add");
        assert_eq!(setup.uses, 2);
    }

    #[test]
    fn a_file_that_is_wrong() {
        let mut lacks = setup(Some("ssid = Home\nssid2 = B\npassword2 = a secret\n"));
        assert!(look(&mut lacks).contains("`ssid` and no `password`"));
        let (page, text) = press(&mut lacks, "do=add&other=C&password=12345678");
        assert_eq!(
            text.unwrap(),
            "ssid = B\npassword = a secret\nssid2 = C\npassword2 = 12345678\n"
        );
        assert!(!page.contains("Passed over"));
        for mut closed in [setup(Some("ssid Home\n")), of(Err("not UTF-8"), &[])] {
            let page = look(&mut closed);
            assert!(page.contains("Put it right on a computer"));
            assert!(!page.contains("value=add"));
            let (_, written) = press(&mut closed, "do=add&other=C&password=12345678");
            assert!(written.is_none() && !closed.is_done);
            press(&mut closed, "do=done");
            assert!(closed.is_done);
        }
        // What the card does not take did not happen, and what was typed is still there.
        for (kind, says) in [
            (
                ErrorKind::ReadOnlyFilesystem,
                "Not done: The card takes no writes.",
            ),
            (ErrorKind::StorageFull, "Not done: The card is full."),
            (ErrorKind::Other, "Not done: The card did not take it."),
        ] {
            let mut full = setup(Some(FILE));
            for (body, has) in [
                ("remove-0", "<b>Home</b>"),
                ("done&other=C&password=12345678", "value=\"12345678\""),
            ] {
                let body = format!("token={TOKEN}&changes=0&do={body}");
                let answer = with(&mut full, &format!("POST / {HERE}"), &body, |_| {
                    Err(kind.into())
                });
                assert!(answer.page.contains(says), "{}", answer.page);
                assert!(answer.page.contains(has) && !full.is_done);
            }
        }
    }

    #[test]
    fn the_address_is_short_and_nobody_elses() {
        assert_eq!(address([0, 0]).to_string(), "10.16.0.1");
        for all in 0..=u16::MAX {
            let address = address(all.to_be_bytes());
            assert!(address.is_private() && address.to_string().len() <= 12);
            assert!((16..240).contains(&address.octets()[1]));
        }
    }

    #[test]
    fn every_name_leads_here() {
        // What `dig +noedns example.org` sends, and the same about an address of sixteen bytes.
        let question = |kind: u8| {
            let mut all = vec![0xab, 0xcd, 1, 0x20, 0, 1, 0, 0, 0, 0, 0, 0];
            all.extend(b"\x07example\x03org\0\0");
            all.extend([kind, 0, 1]);
            all
        };
        let answer = named(&question(1), ADDRESS).unwrap();
        assert_eq!(
            answer[..12],
            [0xab, 0xcd, 0x85, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]
        );
        assert_eq!(answer[12..29], question(1)[12..]);
        assert_eq!(
            answer[29..],
            [0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 10, 200, 30, 1]
        );
        let none = named(&question(28), ADDRESS).unwrap();
        assert_eq!((none[7], none.len()), (0, question(28).len()));
        for cut in 0..question(1).len() {
            assert_eq!(named(&question(1)[..cut], ADDRESS), None, "{cut}");
        }
        assert_eq!(named(&answer, ADDRESS), None);
    }

    #[test]
    fn the_password_is_one_that_a_phone_takes() {
        assert_eq!(password([0, 31, 32, 255, 8, 9, 10, 11, 12]), "a9a9ijkmn");
        assert!(which::is_password(&password([7; 9])));
        let mut signs = SIGNS.to_vec();
        signs.dedup();
        assert_eq!(signs.len(), 32);
        assert!(!signs.iter().any(|sign| b"lo01".contains(sign)));
    }
}
