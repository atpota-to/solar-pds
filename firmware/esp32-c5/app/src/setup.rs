//! The page that a phone gets while the board is set up, what comes of each of its buttons, and the
//! answers that send a phone there. It knows nothing of the chip or the card, so that a computer can
//! try all of it: `on_a_computer.rs`. What carries it out is in `portal.rs`.

use crate::rewrite;
use crate::settings::Settings;
use crate::which::{self, MOST, Network};
use solarpds_http::{Request, single};
use std::net::Ipv4Addr;

/// The board's address in its own network.
pub const ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 168, 4, 1);

/// An answer to a request.
#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    /// Its status.
    pub status: u16,
    /// Where to go instead, if anywhere.
    pub to: Option<&'static str>,
    /// What is shown, in HTML.
    pub page: String,
}

/// Where the page is, from everywhere.
const PAGE: &str = "http://192.168.4.1/";

/// How the setup stands.
pub struct Setup {
    /// What is in `solarpds.txt`, if there is one.
    text: Option<String>,
    networks: Vec<Network>,
    /// What is wrong with other networks there, or with all of the file.
    wrong: Vec<String>,
    /// Whether the file is such that it must not be changed.
    is_closed: bool,
    /// The names that were seen, the strongest first.
    seen: Vec<String>,
    /// What each button of the page brings along, which no other site can know.
    token: String,
    /// What came of the last one.
    says: String,
    /// Whether somebody is done.
    pub is_done: bool,
}

impl Setup {
    /// `text` is what the file has, or nothing if there is none, or why it cannot be read.
    pub fn new(
        text: Result<Option<String>, String>,
        seen: impl Iterator<Item = Vec<u8>>,
        token: String,
    ) -> Setup {
        let mut names: Vec<String> = Vec::new();
        for name in seen.filter_map(|name| String::from_utf8(name).ok()) {
            if rewrite::can_be_written(&name) && !names.contains(&name) {
                names.push(name);
            }
        }
        let mut setup = Setup {
            text: None,
            networks: Vec::new(),
            wrong: Vec::new(),
            is_closed: false,
            seen: names,
            token,
            says: String::new(),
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
        put: impl FnOnce(&str) -> Result<(), String>,
    ) -> Answer {
        // A phone that looks whether there is internet asks for something of its maker's, and gets
        // here since all names lead here. So does a site whose name somebody has lead here later.
        let host = asked.header("host").unwrap_or_default();
        if host.strip_suffix(":80").unwrap_or(host) != ADDRESS.to_string() {
            return elsewhere();
        }
        match (asked.method, asked.path) {
            ("GET" | "HEAD", "/") => Answer {
                status: 200,
                to: None,
                page: self.page(),
            },
            ("POST", "/") => match self.act(body, put) {
                Ok(says) => {
                    self.says = says;
                    if self.is_done {
                        return Answer {
                            status: 200,
                            to: None,
                            page: page(
                                "<h1>The board starts again</h1><p>This network is gone in \
                                        a moment. The screen says which one the board joins.</p>",
                            ),
                        };
                    }
                    elsewhere()
                }
                Err(says) => {
                    self.says = says;
                    elsewhere()
                }
            },
            _ => Answer {
                status: 404,
                to: None,
                page: page("<p>There is nothing here.</p>"),
            },
        }
    }

    /// Does what a button of the page is for, and says what came of it.
    fn act(
        &mut self,
        body: &[u8],
        put: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        let body = std::str::from_utf8(body).map_err(|_| "That was not understood.")?;
        let field = |name| {
            let value = single(body, name).map_err(|_| "That was not understood.")?;
            Ok::<_, String>(value.unwrap_or_default().into_owned())
        };
        if field("token")? != self.token {
            return Err("That was from an older page. Nothing was done: try again.".into());
        }
        let does = field("do")?;
        if does == "done" {
            self.is_done = true;
            return Ok(String::new());
        }
        if self.is_closed {
            return Err("Nothing was changed.".into());
        }
        let mut networks: Vec<(String, String)> = (self.networks.iter())
            .map(|one| (one.name.clone(), one.password.clone()))
            .collect();
        // Which one it is about, if it still is where it was when the page was made.
        let which = field("n")?.parse().ok().filter(|n: &usize| {
            let name = networks.get(*n).map(|(name, _)| name);
            name.is_some() && name == field("is").ok().as_ref()
        });
        let says = match (does.as_str(), which) {
            ("add", _) => {
                let typed = field("other")?;
                let name = match typed.trim() {
                    "" => field("name")?,
                    typed => typed.to_owned(),
                };
                let password = field("password")?;
                check(&name, &password)?;
                match networks.iter().position(|(one, _)| *one == name) {
                    Some(n) => {
                        networks[n].1 = password;
                        format!("{name} has another password now.")
                    }
                    None if networks.len() == MOST => {
                        return Err(format!("The board can know {MOST}. Remove one first."));
                    }
                    None => {
                        networks.push((name.clone(), password));
                        format!("{name} was added.")
                    }
                }
            }
            ("up", Some(n)) if n > 0 => {
                networks.swap(n - 1, n);
                format!("{} is tried earlier now.", networks[n - 1].0)
            }
            ("down", Some(n)) if n + 1 < networks.len() => {
                networks.swap(n, n + 1);
                format!("{} is tried later now.", networks[n + 1].0)
            }
            ("remove", Some(n)) => format!("{} was removed.", networks.remove(n).0),
            _ => return Err("Nothing was changed: the list was another one by then.".into()),
        };
        let networks: Vec<Network> = (networks.into_iter())
            .map(|(name, password)| Network { name, password })
            .collect();
        let text = rewrite::with(self.text.as_deref(), &networks)
            .and_then(|text| put(&text).map(|()| text))
            .map_err(|error| format!("Nothing was changed: {error}."))?;
        (self.text, self.networks) = (Some(text), networks);
        self.wrong.clear();
        Ok(says)
    }

    /// The page as it is now. It has the names of the networks, and none of their passwords.
    fn page(&self) -> String {
        let mut out = String::from("<h1>Wi-Fi for this board</h1>");
        if !self.says.is_empty() {
            out += &format!("<p class=says role=status>{}</p>", plain(&self.says));
        }
        for what in &self.wrong {
            out += &format!("<p class=says>{}.</p>", plain(what));
        }
        let token = format!("<input type=hidden name=token value=\"{}\">", self.token);
        let form = format!("<form method=post action=\"/\" autocomplete=off>{token}");
        out += "<h2>What it knows</h2>";
        if self.networks.is_empty() {
            out += "<p>No network yet.</p>";
        } else {
            out += "<p>It tries them from the top.</p><ol>";
        }
        for (n, one) in self.networks.iter().enumerate() {
            let name = plain(&one.name);
            out += &format!(
                "<li><b>{name}</b>{form}<input type=hidden name=n value={n}>\
                 <input type=hidden name=is value=\"{name}\">"
            );
            for (does, word, is_there) in [
                ("up", "Up", n > 0),
                ("down", "Down", n + 1 < self.networks.len()),
                ("remove", "Remove", true),
            ] {
                let off = if is_there { "" } else { " disabled" };
                out += &format!(
                    "<button name=do value={does} aria-label=\"{word}: {name}\"{off}>{word}</button>"
                );
            }
            out += "</form></li>";
        }
        if !self.networks.is_empty() {
            out += "</ol>";
        }
        if !self.is_closed {
            out += &format!("<h2>Add one, or give one a new password</h2>{form}");
            if self.seen.is_empty() {
                out += "<p>The board saw none that it could join.</p>";
            } else {
                out += "<label>What the board saw <select name=name>";
                for name in &self.seen {
                    out += &format!("<option>{}</option>", plain(name));
                }
                out += "</select></label>";
            }
            let as_typed = "autocapitalize=none autocorrect=off spellcheck=false";
            out += &format!(
                "<label>Or another name, as the router has it <input name=other maxlength=32 \
                 {as_typed}></label><label>Its password <input name=password required minlength=8 \
                 maxlength=64 {as_typed}></label><button name=do value=add>Add</button></form>\
                 <p>It needs WPA2 or WPA3 and a password. One that also asks for a user's name cannot \
                 be joined.</p>"
            );
        }
        out += &format!(
            "<h2>Done?</h2><p>What is above is on the card already.</p>{form}\
             <button name=do value=done>Start the board</button></form>"
        );
        page(&out)
    }
}

/// What is wrong with a network that somebody wants, if anything.
fn check(name: &str, password: &str) -> Result<(), String> {
    let why = if name.is_empty() {
        "Which network? It needs a name."
    } else if name.len() > 32 {
        "No network has a name that long: it is 32 bytes at most."
    } else if !rewrite::can_be_written(name) {
        "That name cannot be written down here."
    } else if password.trim() != password {
        "That password begins or ends with a space, which solarpds.txt cannot have. Did the keyboard \
         add it?"
    } else if !which::is_password(password) {
        "That password is too short or too long: it is 8 to 63 signs."
    } else if !rewrite::can_be_written(password) {
        "That password has a sign that cannot be written down here."
    } else {
        return Ok(());
    };
    Err(why.into())
}

/// Sends whoever asked to the page. Apple's devices want something to be shown with it.
fn elsewhere() -> Answer {
    Answer {
        status: 303,
        to: Some(PAGE),
        page: page(&format!(
            "<p><a href=\"{PAGE}\">Wi-Fi for this board</a></p>"
        )),
    }
}

/// What is the same in all pages.
fn page(of: &str) -> String {
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8>\
         <meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <title>Wi-Fi for this board</title><style>{STYLE}</style>{of}</html>"
    )
}

const STYLE: &str = "body{font:1rem/1.5 system-ui,sans-serif;max-width:32rem;margin:0 auto;\
     padding:1rem;background:#f2f0e9;color:#141414}h1{font-size:1.5rem}h2{font-size:1.15rem;\
     margin:2rem 0 0}ol{padding-left:1.5rem}li{margin:1rem 0}b{overflow-wrap:anywhere}\
     label{display:block;margin:1rem 0}input,select{box-sizing:border-box;width:100%;\
     font:inherit;padding:.6rem;border:1px solid #141414;border-radius:.4rem;background:#fff;\
     color:inherit}button{font:inherit;padding:.6rem 1rem;margin:.3rem .5rem .3rem 0;\
     border:1px solid #141414;border-radius:.4rem;background:#ffd21f;color:#141414}\
     button:disabled{opacity:.4}.says{padding:.6rem 1rem;border-left:.3rem solid #141414;\
     background:#fff}";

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

/// The answer to a question about a name in the DNS: every name has the board's address. So the
/// phone asks the board whatever it asks. `None` if it is no question.
pub fn named(question: &[u8]) -> Option<Vec<u8>> {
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
        out.extend(ADDRESS.octets());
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

    fn setup(text: Option<&str>) -> Setup {
        let seen = ["Home", "Next door", "Home", " odd", "", "<i>"];
        let seen = (seen.map(|name| name.as_bytes().to_vec()).into_iter())
            .chain([b"\xff\xfe".to_vec(), b"a\nhostname = x".to_vec()]);
        Setup::new(Ok(text.map(str::to_owned)), seen, TOKEN.into())
    }

    /// What is asked, as it comes from the phone, and what was written to the card by it.
    fn ask(setup: &mut Setup, head: &str, body: &str) -> (Answer, Option<String>) {
        let head = format!("{head}\r\ncontent-length: {}\r\n\r\n", body.len());
        let (asked, _) = solarpds_http::parse(head.as_bytes(), 8192)
            .unwrap()
            .unwrap();
        let mut written = None;
        let answer = setup.answer(&asked, body.as_bytes(), |text| {
            written = Some(text.to_owned());
            Ok(())
        });
        (answer, written)
    }

    const HERE: &str = "HTTP/1.1\r\nhost: 192.168.4.1";

    fn press(setup: &mut Setup, body: &str) -> Option<String> {
        let (answer, written) = ask(
            setup,
            &format!("POST / {HERE}"),
            &format!("token={TOKEN}&{body}"),
        );
        assert_eq!((answer.status, answer.to), (303, Some(PAGE)), "{body}");
        written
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
        assert!(page.contains("<option>Home</option><option>Next door</option><option>&lt;i&gt;"));
        assert_eq!(page.matches("<option>").count(), 3);
        assert!(!page.contains("secret"), "{page}");
        for says in ["No network yet", "saw none"] {
            assert!(look(&mut Setup::new(Ok(None), [].into_iter(), TOKEN.into())).contains(says));
        }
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
                "do=remove&n=1&is=%3Cb%3E%22Phone%22%26",
                "ssid2 = <b>\"Phone\"&\npassword2 = phone secret\nssid3 = Next door\npassword3 = a \
                 =+#\u{e9} secret\nssid4 = Hidden\npassword4 = 12345678\n",
                "ssid2 = Next door\npassword2 = a =+#\u{e9} secret\nssid3 = Hidden\n\
                 password3 = 12345678\n",
                "&lt;b&gt;&quot;Phone&quot;&amp; was removed.",
            ),
            (
                "do=up&n=2&is=Hidden",
                "ssid2 = Next door\npassword2 = a =+#\u{e9} secret\nssid3 = Hidden\n\
                 password3 = 12345678\n",
                "ssid2 = Hidden\npassword2 = 12345678\nssid3 = Next door\n\
                 password3 = a =+#\u{e9} secret\n",
                "Hidden is tried earlier now.",
            ),
            (
                "do=down&n=0&is=Home",
                "ssid = Home\npassword = new secret\nssid2 = Hidden\npassword2 = 12345678\n",
                "ssid = Hidden\npassword = 12345678\nssid2 = Home\npassword2 = new secret\n",
                "Home is tried later now.",
            ),
        ] {
            assert!(text.contains(was), "{body}: {text}");
            text = text.replace(was, is);
            assert_eq!(press(&mut setup, body).as_ref(), Some(&text), "{body}");
            let page = look(&mut setup);
            assert!(page.contains(says), "{body}: {page}");
            assert!(!page.contains("secret") && !page.contains("12345678"));
        }
        assert!(!setup.is_done);
        let done = format!("token={TOKEN}&do=done");
        let (answer, written) = ask(&mut setup, &format!("POST / {HERE}"), &done);
        assert_eq!((answer.status, written, setup.is_done), (200, None, true));
    }

    #[test]
    fn what_is_refused_changes_nothing() {
        let mut setup = setup(Some(FILE));
        for (body, says) in [
            ("do=add&name=Home&password=short", "too short"),
            ("do=add&name=Home&password=12345678+", "ends with a space"),
            ("do=add&name=&other=++&password=12345678", "needs a name"),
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
            ("do=up&n=0&is=Home", "another one by then"),
            (
                "do=down&n=1&is=%3Cb%3E%22Phone%22%26",
                "another one by then",
            ),
            ("do=remove&n=1&is=Home", "another one by then"),
            ("do=remove&n=7&is=Home", "another one by then"),
            ("do=remove&is=Home", "another one by then"),
            ("do=what&n=0&is=Home", "another one by then"),
            (
                "do=add&do=done&name=Home&password=12345678",
                "not understood",
            ),
            ("do=add&name=%FF&password=12345678", "not understood"),
        ] {
            assert_eq!(press(&mut setup, body), None, "{body}");
            let page = look(&mut setup);
            assert!(page.contains(says), "{body}: {page}");
        }
        for name in ["3", "4", "5"] {
            assert!(
                press(
                    &mut setup,
                    &format!("do=add&other={name}&password=12345678")
                )
                .is_some()
            );
        }
        assert_eq!(press(&mut setup, "do=add&other=6&password=12345678"), None);
        assert!(look(&mut setup).contains("Remove one first"));
        // One that it knows gets another password all the same.
        assert!(press(&mut setup, "do=add&other=5&password=123456789").is_some());
        assert!(!setup.is_done);
    }

    /// Another site that a phone has open can send a form here, and does not have the token.
    #[test]
    fn who_does_not_come_from_the_page() {
        let mut setup = setup(Some(FILE));
        let add = "do=add&other=Evil&password=12345678";
        for (head, body) in [
            (format!("POST / {HERE}"), add.to_owned()),
            (format!("POST / {HERE}"), format!("token=&{add}")),
            (format!("POST / {HERE}"), format!("token=0&{add}")),
            (format!("POST / {HERE}"), "do=done".to_owned()),
            // By a name that somebody has lead here.
            (
                "POST / HTTP/1.1\r\nhost: evil.example".to_owned(),
                format!("token={TOKEN}&{add}"),
            ),
        ] {
            let (answer, written) = ask(&mut setup, &head, &body);
            assert_eq!((answer.status, written), (303, None), "{head} {body}");
            assert!(!answer.page.contains(TOKEN) && !setup.is_done);
        }
        assert_eq!(setup.networks.len(), 2);
        // What phones ask for to find out whether there is internet.
        for (path, host) in [
            ("/hotspot-detect.html", "captive.apple.com"),
            ("/generate_204", "connectivitycheck.gstatic.com"),
            ("/connecttest.txt", "www.msftconnecttest.com"),
            ("/", "192.168.4.1:8080"),
        ] {
            let (answer, _) = ask(
                &mut setup,
                &format!("GET {path} HTTP/1.1\r\nhost: {host}"),
                "",
            );
            assert_eq!((answer.status, answer.to), (303, Some(PAGE)), "{host}");
            assert!(!answer.page.contains("Home"));
        }
        let (answer, _) = ask(&mut setup, &format!("GET /favicon.ico {HERE}"), "");
        assert_eq!(answer.status, 404);
    }

    #[test]
    fn a_file_that_is_wrong() {
        let mut lacks = setup(Some("ssid = Home\nssid2 = B\npassword2 = a secret\n"));
        assert!(look(&mut lacks).contains("`ssid` and no `password`"));
        let text = press(&mut lacks, "do=add&other=C&password=12345678").unwrap();
        assert_eq!(
            text,
            "ssid = B\npassword = a secret\nssid2 = C\npassword2 = 12345678\n"
        );
        assert!(!look(&mut lacks).contains("Passed over"));
        let odd = Setup::new(Err("not UTF-8".into()), [].into_iter(), TOKEN.into());
        for mut closed in [setup(Some("ssid Home\n")), odd] {
            assert!(look(&mut closed).contains("Put it right on a computer"));
            assert!(!look(&mut closed).contains("value=add"));
            assert_eq!(press(&mut closed, "do=add&other=C&password=12345678"), None);
        }
        // What the card does not take did not happen.
        let mut full = setup(Some(FILE));
        let body = format!("token={TOKEN}&do=remove&n=0&is=Home");
        let head = format!("POST / {HERE}\r\n\r\n");
        let (asked, _) = solarpds_http::parse(head.as_bytes(), 8192)
            .unwrap()
            .unwrap();
        full.answer(&asked, body.as_bytes(), |_| Err("the card is full".into()));
        let page = look(&mut full);
        assert!(
            page.contains("Nothing was changed: the card is full.") && page.contains("<b>Home</b>")
        );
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
        let answer = named(&question(1)).unwrap();
        assert_eq!(
            answer[..12],
            [0xab, 0xcd, 0x85, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]
        );
        assert_eq!(answer[12..29], question(1)[12..]);
        assert_eq!(
            answer[29..],
            [0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 192, 168, 4, 1]
        );
        let none = named(&question(28)).unwrap();
        assert_eq!((none[7], none.len()), (0, question(28).len()));
        for cut in 0..question(1).len() {
            assert_eq!(named(&question(1)[..cut]), None, "{cut}");
        }
        assert_eq!(named(&answer), None);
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
