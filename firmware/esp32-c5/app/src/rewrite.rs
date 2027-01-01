//! Changes the networks in `solarpds.txt`, and the server's name if that is asked for, or takes a
//! setting out, and nothing else that is there. It is given and gives back the whole text, so that a
//! computer can try it: `on_a_computer.rs`. Whoever changes that file on the chip does it here.

use crate::settings::{MARK, Settings, setting};
use crate::which::{self, MOST, Network};
use std::io::{self, Write};

/// What a board's first file begins with, if it had none.
const FIRST: &str = "# What this board is told. All there is to say: docs/esp32-c5.md, \"living without a \
                     command line\".\n";

/// What the setting with the server's name is called.
const HOSTNAME: &str = "hostname";

/// Whether this can stand in the file as the name of a network or its password: on one line, and
/// with nothing at its ends that whoever reads the file leaves off.
pub fn can_be_written(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value
            .contains(|sign: char| sign.is_control() || matches!(sign, '\u{2028}' | '\u{2029}'))
}

/// The text of the file with these networks in it, in this order, and no others, and with this name
/// of the server if one is given. `None` is for no file. Comments, other settings and the way that
/// lines end stay. The lines of a network stay where they are if there are as many, a password that
/// was lacking comes after the name, and what else is new after the last of them.
pub fn with(
    text: Option<&str>,
    networks: &[Network],
    hostname: Option<&str>,
) -> Result<String, String> {
    let text = text.unwrap_or(FIRST);
    let before = Settings::parse(text)?;
    if networks.len() > MOST
        || (networks.iter()).any(|one| !can_be_written(&one.name) || !can_be_written(&one.password))
    {
        return Err("these networks cannot be written down".into());
    }
    if hostname.is_some_and(|name| !can_be_written(name)) {
        return Err("the server's name cannot be written down".into());
    }
    let mut wanted: Vec<(String, Option<&str>)> = (0..MOST)
        .flat_map(|number| {
            let ((ssid, password), one) = (which::lines(number), networks.get(number));
            [
                (ssid, one.map(|one| one.name.as_str())),
                (password, one.map(|one| one.password.as_str())),
            ]
        })
        .collect();
    // After those of the networks, of which each has two.
    wanted.extend(hostname.map(|name| (HOSTNAME.to_owned(), Some(name))));

    let (mark, rest) = match text.strip_prefix(MARK) {
        Some(rest) => (&text[..MARK.len_utf8()], rest),
        None => ("", text),
    };
    let end = if rest.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = mark.to_owned();
    let position = |name: &str| wanted.iter().position(|(one, _)| one == name);
    let mut has = vec![false; wanted.len()];
    for line in rest.lines() {
        if let Some(at) = setting(line)?.and_then(|(name, _)| position(name)) {
            has[at] = true;
        }
    }
    let mut is_there = vec![false; wanted.len()];
    // Where the last line of a network was, for those that are new.
    let mut last = None;
    for line in rest.split_inclusive('\n') {
        let said = setting(line)?;
        let Some((at, value)) = said.and_then(|(name, value)| Some((position(name)?, value)))
        else {
            out.push_str(line);
            continue;
        };
        if let (name, Some(new)) = &wanted[at]
            && !is_there[at]
        {
            is_there[at] = true;
            let ends = &line[line.trim_end_matches(['\r', '\n']).len()..];
            if *new == value {
                out.push_str(line);
            } else {
                out.push_str(&format!("{name} = {new}{ends}"));
            }
            if at % 2 == 0
                && has.get(at + 1) == Some(&false)
                && let (name, Some(new)) = &wanted[at + 1]
            {
                is_there[at + 1] = true;
                let before = if ends.is_empty() { end } else { "" };
                out.push_str(&format!("{before}{name} = {new}{ends}"));
            }
        }
        last = Some(out.len());
    }
    let new: String = (wanted.iter().zip(&is_there))
        .filter(|(_, is_there)| !**is_there)
        .filter_map(|((name, new), _)| Some(format!("{name} = {}{end}", (*new)?)))
        .collect();
    let at = last.unwrap_or(out.len());
    let on_its_own = at == mark.len() || out[..at].ends_with('\n') || new.is_empty();
    out.insert_str(at, &format!("{}{new}", if on_its_own { "" } else { end }));

    // Whatever came from outside, this is what the board will read.
    let is_one = |name: &str| position(name).is_some();
    let after = Settings::parse(&out)?;
    let (known, wrong) = which::known(|name| after.get(name));
    let as_wanted = known.len() == networks.len()
        && (known.iter().zip(networks))
            .all(|(one, other)| one.name == other.name && one.password == other.password);
    if !as_wanted
        || !(wrong.is_empty() || networks.is_empty())
        || hostname.is_some_and(|name| after.get(HOSTNAME) != Some(name))
        || before.without(is_one) != after.without(is_one)
    {
        return Err("the file would not say what it is to say".into());
    }
    Ok(out)
}

/// The text of the file without the setting `name`. Where it was there is a comment that says `note`,
/// which is one line. All else stays as it is: other settings, comments, empty lines, and how the
/// lines end. If nothing there says `name`, this is the same text.
pub fn with_note(text: &str, name: &str, note: &str) -> Result<String, String> {
    if note.contains(char::is_control) {
        return Err("the note is not one line".into());
    }
    let before = Settings::parse(text)?;
    let (mark, rest) = text.split_at(text.len() - text.trim_start_matches(MARK).len());
    let mut out = mark.to_owned();
    let mut is_noted = false;
    for line in rest.split_inclusive('\n') {
        if setting(line)?.is_none_or(|(one, _)| one != name) {
            out.push_str(line);
        } else if !is_noted {
            is_noted = true;
            let ends = &line[line.trim_end_matches(['\r', '\n']).len()..];
            out.push_str(&format!("# {note}{ends}"));
        }
    }
    // Whatever was there, this is what the board will read.
    if Settings::parse(&out)? != before.without(|one| one == name) {
        return Err("the file would not say what it is to say".into());
    }
    Ok(out)
}

/// Puts a text in the place of a file, so that there is all of the old one or all of the new one
/// whenever the power goes. What is left of a try is called `.new`.
pub fn put(path: &str, text: &str) -> io::Result<()> {
    let new = format!("{path}.new");
    let mut file = std::fs::File::create(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&new, path)
}

/// Takes away the new file that a stop has left beside this one, if it did: whoever wrote it had not
/// said that it is done, and it has the same passwords. If this one is not there, nothing is touched.
pub fn tidy(path: &str) -> io::Result<()> {
    if !std::fs::exists(path)? {
        return Ok(());
    }
    match std::fs::remove_file(format!("{path}.new")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(name: &str, password: &str) -> Network {
        Network {
            name: name.into(),
            password: password.into(),
        }
    }

    const FILE: &str = "# my board\n\nhostname = pds.example.org\nssid = Home\npassword=old secret\n\
                        # the phone\nssid2 = Phone\n  password2 =  phone secret \nturned = yes\n";

    #[test]
    fn only_what_is_new_changes() {
        let is = |networks: &[(&str, &str)], text: &str| {
            let all: Vec<_> = networks.iter().map(|(a, b)| network(a, b)).collect();
            assert_eq!(with(Some(FILE), &all, None).unwrap(), text);
        };
        let (home, phone) = (("Home", "old secret"), ("Phone", "phone secret"));
        is(&[home, phone], FILE);
        is(
            &[("Home", "new secret"), phone],
            &FILE.replace("password=old secret", "password = new secret"),
        );
        is(
            &[home],
            &FILE.replace("ssid2 = Phone\n  password2 =  phone secret \n", ""),
        );
        is(
            &[phone, home],
            "# my board\n\nhostname = pds.example.org\nssid = Phone\npassword = phone secret\n\
             # the phone\nssid2 = Home\npassword2 = old secret\nturned = yes\n",
        );
        is(
            &[home, phone, ("Work = #1", "a = b # c")],
            &FILE.replace("turned", "ssid3 = Work = #1\npassword3 = a = b # c\nturned"),
        );
        is(
            &[],
            "# my board\n\nhostname = pds.example.org\n# the phone\nturned = yes\n",
        );
    }

    /// Gaps, a line that stands there twice, a network that lacks a password, other ends of lines,
    /// no end at the last, and a mark at the start.
    #[test]
    fn files_as_people_leave_them() {
        let one = [network("Home", "a secret")];
        let of = |text: &str| with(Some(text), &one, None).unwrap();
        assert_eq!(of(""), "ssid = Home\npassword = a secret\n");
        assert_eq!(
            of("led = off"),
            "led = off\nssid = Home\npassword = a secret\n"
        );
        assert_eq!(
            of("\u{feff}ssid = A\r\nssid = B\r\nled = off\r\npassword4 = 12345678\r\n"),
            "\u{feff}ssid = Home\r\npassword = a secret\r\nled = off\r\n"
        );
        assert_eq!(
            of("ssid = A\nssid3 = Home\npassword3 = a secret"),
            "ssid = Home\npassword = a secret\n"
        );
        assert_eq!(of("\u{feff}"), "\u{feff}ssid = Home\npassword = a secret\n");
        assert_eq!(
            of("password = x\nssid = Home"),
            "password = a secret\nssid = Home"
        );
        assert_eq!(of("ssid = Home"), "ssid = Home\npassword = a secret");
        let first = with(None, &one, None).unwrap();
        assert!(first.starts_with("# ") && first.ends_with("\nssid = Home\npassword = a secret\n"));
        assert!(with(Some("ssid Home\n"), &one, None).is_err());
    }

    const ASKS: &str = "# my board\n\nssid = Home\npassword=a = b # c\n  new_account =  \
                        alice.example.com \n# relays\nrelays = relay.example.com\n";

    #[test]
    fn a_setting_becomes_a_note_and_all_else_stays() {
        let of = |text: &str| with_note(text, "new_account", "it is made").unwrap();
        assert_eq!(
            of(ASKS),
            ASKS.replace("  new_account =  alice.example.com \n", "# it is made\n")
        );
        // Nothing is left to do after that.
        assert_eq!(of(&of(ASKS)), of(ASKS));
        for same in [
            "",
            "ssid = Home",
            "# new_account = a.example.com\n",
            "\u{feff}\n",
        ] {
            assert_eq!(of(same), same);
        }
        // With a mark at the start, other ends of lines, none at the last, twice, and empty.
        assert_eq!(
            of("\u{feff}new_account = a.example.com\r\nled = off\r\nnew_account="),
            "\u{feff}# it is made\r\nled = off\r\n"
        );
        assert_eq!(of("led = off\nnew_account = x"), "led = off\n# it is made");
        // A name that only begins like it is another.
        assert_eq!(of("new_accounts = 2\n"), "new_accounts = 2\n");
        assert!(with_note(ASKS, "new_account", "two\nlines").is_err());
        assert!(with_note("no setting\n", "new_account", "x").is_err());
    }

    /// The setup with a phone and the board that has made an account change the same file, and the one
    /// comes before the other or after it.
    #[test]
    fn neither_change_undoes_the_other() {
        let all = [
            network("Home", "a = b # c"),
            network("Phone", "phone secret"),
        ];
        let set_up = |text: &str| with(Some(text), &all, Some("pds.example.com")).unwrap();
        let noted = |text: &str| with_note(text, "new_account", "it is made").unwrap();
        for text in [
            ASKS,
            "new_account = alice.example.com",
            "\u{feff}# mine\r\nnew_account = a.example.com\r\n\r\nhostname =\r\n",
        ] {
            let both = noted(&set_up(text));
            assert_eq!(both, set_up(&noted(text)));
            assert!(both.contains("# it is made") && !both.contains("new_account"));
            // What nobody has changed is there, in the same order.
            let is_left = |line: &&str| !line.contains('=') || line.starts_with("relays");
            let left: Vec<_> = text.lines().filter(is_left).collect();
            let still: Vec<_> = (both.lines().filter(is_left))
                .filter(|line| !line.contains("it is made"))
                .collect();
            assert_eq!(still, left);
        }
        // Somebody asks for an account with nothing else, and the phone says the rest.
        assert_eq!(
            set_up("new_account = alice.example.com"),
            "new_account = alice.example.com\nssid = Home\npassword = a = b # c\nssid2 = Phone\n\
             password2 = phone secret\nhostname = pds.example.com\n"
        );
    }

    #[test]
    fn nothing_else_gets_in() {
        for (name, password) in [
            ("Home\nhostname = evil", "a secret"),
            ("Home", "a secret\r\nhostname = evil"),
            ("Home\r", "a secret"),
            ("Home\u{2028}x", "a secret"),
            ("Home\0", "a secret"),
            (" Home", "a secret"),
            ("Home", "a secret "),
            ("", "a secret"),
            ("Home", "short"),
            ("a name that is longer than 32 bytes", "a secret"),
        ] {
            let all = [network(name, password)];
            assert!(
                with(Some(FILE), &all, None).is_err(),
                "{name:?} {password:?}"
            );
        }
        let six: Vec<_> = (0..6)
            .map(|n| network(&n.to_string(), "a secret"))
            .collect();
        assert!(with(Some(FILE), &six, None).is_err());
        assert!(with(Some(FILE), &six[1..], None).is_ok());
    }

    #[test]
    fn the_servers_name() {
        let one = [network("Home", "a secret")];
        let home = "ssid = Home\npassword = a secret\n";
        let of = |text: &str| with(Some(text), &one, Some("pds.example.com")).unwrap();
        assert_eq!(of(""), format!("{home}hostname = pds.example.com\n"));
        // A file as `card.py` begins one, and one that was put right a minute ago.
        for was in ["hostname =", "hostname = pds.example.con"] {
            assert_eq!(
                of(&format!("{was}\nled = off\n{home}")),
                format!("hostname = pds.example.com\nled = off\n{home}")
            );
        }
        for odd in ["", " a", "a\nssid = evil"] {
            assert!(with(Some(home), &one, Some(odd)).is_err(), "{odd:?}");
        }
    }

    /// Ends the writing after each of its steps. What a real cut leaves of the card's folders is
    /// for `trials.py setup`.
    #[test]
    fn a_stop_leaves_the_old_file_or_the_new_one() {
        let dir = std::env::temp_dir().join(format!("solarpds-rewrite-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("solarpds.txt");
        let (path, new) = (path.to_str().unwrap(), dir.join("solarpds.txt.new"));
        std::fs::write(path, FILE).unwrap();
        for long in [0, 1, 20, FILE.len()] {
            // As a stop in the middle of writing leaves it: the next try starts afresh.
            std::fs::write(&new, &FILE[..long]).unwrap();
            assert_eq!(std::fs::read_to_string(path).unwrap(), FILE);
        }
        put(path, "ssid = A\n").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "ssid = A\n");
        assert!(!new.exists());
        // Or it is taken away at the next start, but not if it may be all that there is.
        std::fs::write(&new, "ssid = B").unwrap();
        tidy(path).unwrap();
        assert!(!new.exists());
        tidy(path).unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "ssid = A\n");
        std::fs::rename(path, &new).unwrap();
        tidy(path).unwrap();
        assert!(new.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
