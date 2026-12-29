//! The line that stands under the server's name on its front page: the usual one, or one
//! that whoever runs the server has given it.

use crate::row::{Row, put_value, value};
use crate::{Error, Store};
use solarpds_syntax::is_unseen;

/// What the front page says until it is given a line. It is true of every server, whatever
/// it runs on.
pub const USUAL_LINE: &str = "A personal data server for atproto.";

/// How long a line may be, in characters.
const MOST: usize = 300;

/// The name of the row, which is the line itself. It is in `secret` and is none: a table of
/// its own would keep an older program from opening the store.
const LINE: &str = "front-page";

impl Store {
    /// What the front page says.
    pub fn front_line(&self) -> Result<String, Error> {
        let own = value(&self.conn, LINE)?.and_then(|own| String::from_utf8(own).ok());
        Ok(own.unwrap_or_else(|| USUAL_LINE.to_owned()))
    }

    /// Gives it a line of its own, without the spaces at the ends, or the usual one back. A
    /// server that runs on the store shows it from the next page on, and it is taken while
    /// writes are closed as well.
    ///
    /// Characters that cannot be seen are refused and not left out: somebody typed them, and
    /// what they had typed would come out as something else.
    pub fn set_front_line(&self, line: Option<&str>) -> Result<(), Error> {
        let Some(line) = line.map(str::trim) else {
            Row::remove(&self.conn, LINE, "")?;
            return Ok(());
        };
        if !(1..=MOST).contains(&line.chars().count()) || line.contains(is_unseen) {
            return Err(Error::BadLine);
        }
        put_value(&self.conn, LINE, line.as_bytes())
    }
}
