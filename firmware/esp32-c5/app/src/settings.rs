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

#[cfg(test)]
mod tests {
    use super::*;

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
