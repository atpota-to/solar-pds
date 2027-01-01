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
            .map_err(|error| error.to_string())
            .and_then(|text| Settings::parse(&text))
            .map_err(|error| format!("{path}: {error}"))
    }

    /// Takes them from what is in the file.
    pub fn parse(text: &str) -> Result<Settings, String> {
        // Some editors begin a file with a mark that says that it is UTF-8.
        let text = text.strip_prefix(MARK).unwrap_or(text);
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
