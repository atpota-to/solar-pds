//! What the last server on this store went by: its own address, and the PLC directory that it
//! asks. Whoever wakes the store goes by the same.

use crate::row::Row;
use crate::{Error, Store};

/// The name of the row.
const SERVED: &str = "served";

/// What a server goes by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    /// Its address, with `https://`.
    pub address: String,
    /// The address of the PLC directory.
    pub directory: String,
}

impl Store {
    /// What the last server on this store went by, if one has run on it that says so.
    pub fn served(&self) -> Result<Option<Served>, Error> {
        Row::read_as(&self.conn, SERVED, "", |row| {
            row.whole(Served {
                address: row.text("address")?,
                directory: row.text("directory")?,
            })
        })
    }

    /// Notes what the server on this store goes by. Nothing is written if that is known.
    pub fn serve_as(&self, served: &Served) -> Result<(), Error> {
        if matches!(self.served(), Ok(Some(known)) if known == *served) {
            return Ok(());
        }
        let tx = self.beginning()?;
        let mut row = Row::default();
        row.put_text("address", Some(&served.address));
        row.put_text("directory", Some(&served.directory));
        row.write(&tx, SERVED, "")?;
        tx.commit()?;
        Ok(())
    }
}
