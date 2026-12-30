//! Which accounts have a page of their own that anybody can open: none, until somebody
//! switches theirs on.
//!
//! It is a row of `secret` named after the DID, so it goes when the account does, and it is
//! none: a table of its own would keep an older program from opening the store.

use crate::row::{Row, put_value, value};
use crate::{Account, Error, Store};
use solarpds_drisl::Cid;

/// The kind of the row. That it is there is all it says.
const PAGE: &str = "page:";

/// What is in it: an empty map, as rows of this sort are maps.
const NOTHING: [u8; 1] = [0xa0];

impl Store {
    /// Whether an account has its page switched on.
    pub fn has_page(&self, account: &Account) -> Result<bool, Error> {
        Ok(value(&self.conn, &[PAGE, &account.did].concat())?.is_some())
    }

    /// The DIDs whose page is switched on, in order. An account that is switched off itself is
    /// among them, and nobody is to be shown its page.
    pub fn pages(&self) -> Result<Vec<String>, Error> {
        let rows = Row::all(&self.conn, PAGE)?;
        Ok(rows.into_iter().map(|(did, _)| did).collect())
    }

    /// Switches it on or off. This is taken while writes are closed as well: whoever wants a
    /// page gone does not wait for the sun. On a full disk it may not be, since the room that is
    /// kept for one is for commands at the machine.
    pub fn set_page(&self, account: &Account, on: bool) -> Result<(), Error> {
        if on {
            return put_value(&self.conn, &[PAGE, &account.did].concat(), &NOTHING);
        }
        self.ending(|tx| Row::remove(tx, PAGE, &account.did).map(|_| ()))
    }

    /// The keys of the records in one collection that refer to a blob, from the last on, up to
    /// `most` of them.
    pub fn records_with(
        &self,
        account: &Account,
        collection: &str,
        cid: &Cid,
        most: u32,
    ) -> Result<Vec<String>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT rkey FROM record_blob WHERE account = ?1 AND cid = ?2 AND collection = ?3
             ORDER BY rkey DESC LIMIT ?4",
        )?;
        let cid = cid.as_bytes().as_slice();
        let rows = stmt.query_map((account.id, cid, collection, most), |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_on_for_one_account_until_it_is_switched_off_or_the_account_is_gone() {
        let dir = std::env::temp_dir().join(format!("solarpds-{}-page", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("store.db")).unwrap();
        let key = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::P256, &[7; 32]);
        let key = key.unwrap();
        // The name of one begins with that of the other.
        let [ada, bo] = ["did:web:ada.test", "did:web:ada.test.example"].map(|did| {
            store.create_account(did, &key, 1).unwrap();
            store.account(did).unwrap().unwrap()
        });
        assert!(store.pages().unwrap().is_empty());
        store.set_page(&bo, true).unwrap();
        assert!(store.has_page(&bo).unwrap() && !store.has_page(&ada).unwrap());
        for _ in 0..2 {
            store.set_page(&ada, true).unwrap();
        }
        assert_eq!(store.pages().unwrap(), [&*ada.did, &bo.did]);
        // By this name the stores that are out there have it.
        let rows = "SELECT count(*) FROM secret WHERE name = 'page:did:web:ada.test'";
        let count = |sql| store.conn.query_row(sql, [], |row| row.get(0));
        assert_eq!(count(rows), Ok(1_i64));
        for _ in 0..2 {
            store.set_page(&ada, false).unwrap();
        }
        assert_eq!(store.pages().unwrap(), [&*bo.did]);
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
