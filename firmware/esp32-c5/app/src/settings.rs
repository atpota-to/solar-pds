//! What the board is told on the card, in `solarpds.txt`: one `name = value` a line. A line
//! that begins with `#` says nothing.

use std::collections::BTreeMap;

/// The settings, by name.
pub struct Settings(BTreeMap<String, String>);

impl Settings {
    /// Reads the file.
    pub fn read(path: &str) -> Result<Settings, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        // Some editors begin a file with a mark that says that it is UTF-8.
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let mut settings = BTreeMap::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // The line itself is not shown: it could be the password.
            let (name, value) = line
                .split_once('=')
                .ok_or_else(|| format!("{path}: a line without a `=`"))?;
            settings.insert(name.trim().to_owned(), value.trim().to_owned());
        }
        Ok(Settings(settings))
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
