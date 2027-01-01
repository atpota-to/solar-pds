//! What the board is told on the card, in `solarpds.txt`: one `name = value` a line. A line
//! that begins with `#` says nothing.

use std::collections::BTreeMap;

/// What a file can begin with to say that it is UTF-8.
pub const MARK: char = '\u{feff}';

/// What a line says: a name and a value, or nothing.
pub fn setting(line: &str) -> Result<Option<(&str, &str)>, String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    // The line itself is not shown: it could be the password.
    let (name, value) = line.split_once('=').ok_or("a line without a `=`")?;
    Ok(Some((name.trim(), value.trim())))
}

/// The settings, by name. They have no way to be shown, since passwords are among them.
#[derive(PartialEq)]
pub struct Settings(BTreeMap<String, String>);

impl Settings {
    /// Reads the file.
    pub fn read(path: &str) -> Result<Settings, String> {
        std::fs::read_to_string(path)
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::InvalidData => "this is no plain text in UTF-8".to_owned(),
                _ => error.to_string(),
            })
            .and_then(|text| Settings::parse(&text))
            .map_err(|error| format!("{path}: {error}"))
    }

    /// Takes them from what is in the file.
    pub fn parse(text: &str) -> Result<Settings, String> {
        // Some editors begin a file with a mark that says that it is UTF-8.
        let text = text.strip_prefix(MARK).unwrap_or(text);
        // What an editor makes that was not told otherwise. Every line that it shows is right.
        if text.starts_with("{\\rtf") {
            return Err("this is rich text, and has to be saved as plain text".into());
        }
        let mut settings = BTreeMap::new();
        for line in text.lines() {
            if let Some((name, value)) = setting(line)? {
                settings.insert(name.to_owned(), value.to_owned());
            }
        }
        Ok(Settings(settings))
    }

    /// These without the ones of some names.
    pub fn without(mut self, is_one: impl Fn(&str) -> bool) -> Settings {
        self.0.retain(|name, _| !is_one(name));
        self
    }

    /// The setting `name`, if it is there and is not empty.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .get(name)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    }

    /// The words of the setting `name`: none if it is not there.
    pub fn list(&self, name: &str) -> impl Iterator<Item = &str> {
        self.get(name).unwrap_or_default().split_whitespace()
    }

    /// The setting `name` as a number, if it is there.
    pub fn number(&self, name: &str) -> Result<Option<u32>, String> {
        self.get(name)
            .map(|value| {
                value
                    .parse()
                    .map_err(|_| format!("`{name}` is not a number"))
            })
            .transpose()
    }

    /// The setting `name`, which has to be there.
    pub fn need(&self, name: &str) -> Result<&str, String> {
        self.get(name)
            .ok_or_else(|| format!("the settings do not say `{name}`"))
    }
}

/// What some setting is called in the file that would be `name` if only its letters counted, such as
/// `New Account` for `new_account`.
pub fn nearly<'a>(settings: &'a Settings, name: &str) -> Option<&'a str> {
    let letters = |name: &str| {
        let letters = name.chars().filter(char::is_ascii_alphanumeric);
        letters.collect::<String>().to_ascii_lowercase()
    };
    let mut all = settings.0.keys();
    all.find(|one| *one != name && letters(one) == letters(name))
        .map(String::as_str)
}

/// The text of the file without the setting `name`. Where it was there is a comment that says `note`,
/// which is one line. All else stays as it is: other settings, comments, empty lines, and how the
/// lines end. If nothing there says `name`, this is the same text.
///
/// `rewrite::put` puts it in the place of the file.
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

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# my board\n\nssid = Home\npassword=a = b # c\n  new_account =  \
                        alice.example.com \n# relays\nrelays = relay.example.com\n";

    #[test]
    fn a_setting_becomes_a_note_and_all_else_stays() {
        let of = |text: &str| with_note(text, "new_account", "it is made").unwrap();
        assert_eq!(
            of(FILE),
            FILE.replace("  new_account =  alice.example.com \n", "# it is made\n")
        );
        // Nothing is left to do after that.
        assert_eq!(of(&of(FILE)), of(FILE));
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
        assert!(with_note(FILE, "new_account", "two\nlines").is_err());
        assert!(with_note("no setting\n", "new_account", "x").is_err());
    }

    #[test]
    fn a_name_that_is_nearly_right_is_found() {
        let of = |text: &str| {
            let settings = Settings::parse(text).unwrap();
            nearly(&settings, "new_account").map(str::to_owned)
        };
        for name in ["New Account", "new-account", "NEW_ACCOUNT", "newaccount"] {
            assert_eq!(of(&format!("ssid = a\n{name} = b")).as_deref(), Some(name));
        }
        assert_eq!(
            of("new_account = a\nnew_accounts = b\nssid = new account"),
            None
        );
    }

    #[test]
    fn a_mark_is_passed_over_and_rich_text_is_named() {
        let marked = Settings::parse("\u{feff}ssid = Home\r\npassword = x\r\n").unwrap();
        assert_eq!(
            (marked.get("ssid"), marked.get("password")),
            (Some("Home"), Some("x"))
        );
        assert!(Settings::parse("\u{feff}# mine\nssid = Home\n").is_ok());
        let why = Settings::parse("{\\rtf1\\ansi\n\\f0 ssid = Home\\\n}")
            .err()
            .unwrap();
        assert!(why.contains("rich text"), "{why}");
        let path = std::env::temp_dir().join(format!("solarpds-utf16-{}", std::process::id()));
        std::fs::write(&path, [0xff, 0xfe, b's', 0, b'=', 0]).unwrap();
        let why = Settings::read(path.to_str().unwrap()).err().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(why.ends_with("this is no plain text in UTF-8"), "{why}");
    }
}
