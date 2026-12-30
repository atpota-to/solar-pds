//! What is kept of the authenticator app that somebody signs in with beside their password:
//! the key that its codes are made from, and when the last one that was used was good.
//!
//! It is a row of `secret` named after the DID, so it goes when the account does. Nobody has
//! one until they switch the codes on.

use crate::row::{Row, put_value, value};
use crate::{Account, Error, Store};

/// The kind of the row. It has the key, and the step of the last code in eight bytes.
pub(crate) const CODES: &str = "codes:";

/// The authenticator app of an account.
#[derive(Clone, PartialEq, Eq)]
pub struct Codes {
    /// The key that the app has as well.
    pub key: [u8; 20],
    /// The step of the last code that was used. Neither it nor one before it is good again.
    pub used: u64,
}

impl Store {
    /// The authenticator app of an account, if it signs in with one.
    pub fn codes(&self, account: &Account) -> Result<Option<Codes>, Error> {
        let Some(kept) = value(&self.conn, &[CODES, &account.did].concat())? else {
            return Ok(None);
        };
        let read = || {
            let (key, used) = kept.split_first_chunk()?;
            let used = u64::from_be_bytes(used.try_into().ok()?);
            Some(Codes { key: *key, used })
        };
        // Taken for none, it would let somebody in without a code.
        read().map(Some).ok_or(Error::Corrupt(
            "what is kept of an account's sign-in codes is malformed. A new password takes it \
             away: `solarpds password`",
        ))
    }

    /// Whether any account here signs in with codes.
    pub fn any_codes(&self) -> Result<bool, Error> {
        Ok(!Row::all(&self.conn, CODES)?.is_empty())
    }

    /// Has an account sign in with this app from now on, or with none.
    pub fn set_codes(&self, account: &Account, codes: Option<&Codes>) -> Result<(), Error> {
        match codes {
            Some(codes) => {
                self.check_private()?;
                self.put_codes(account, codes)
            }
            None => self.ending(|tx| Row::remove(tx, CODES, &account.did).map(|_| ())),
        }
    }

    /// Has the code of this step, and all before it, be good no more.
    pub fn code_used(&self, account: &Account, step: u64) -> Result<(), Error> {
        match self.codes(account)? {
            Some(codes) if codes.used < step => self.put_codes(
                account,
                &Codes {
                    used: step,
                    ..codes
                },
            ),
            _ => Ok(()),
        }
    }

    fn put_codes(&self, account: &Account, codes: &Codes) -> Result<(), Error> {
        let name = [CODES, &account.did].concat();
        let value = [&codes.key[..], &codes.used.to_be_bytes()].concat();
        self.ending(|tx| put_value(tx, &name, &value))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::PasswordShape;

    /// A store with two accounts, and whatever a test does with it.
    fn with(name: &str, test: impl FnOnce(&Store, [Account; 2])) {
        let dir = std::env::temp_dir().join(format!("solarpds-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("store.db")).unwrap();
        let key = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::P256, &[7; 32]);
        let key = key.unwrap();
        let accounts = ["did:web:ada.test", "did:web:bo.test"].map(|did| {
            store.create_account(did, &key, 1).unwrap();
            store.account(did).unwrap().unwrap()
        });
        test(&store, accounts);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn codes_are_kept_for_one_account_and_a_used_one_is_not_good_again() {
        with("codes-kept", |store, [ada, bo]| {
            assert!(!store.any_codes().unwrap());
            assert!(store.codes(&ada).unwrap().is_none());
            // Nobody has codes because one was used that somebody took away meanwhile.
            store.code_used(&ada, 5).unwrap();
            assert!(store.codes(&ada).unwrap().is_none());

            let key = [3; 20];
            let codes = Codes { key, used: 7 };
            store.set_codes(&ada, Some(&codes)).unwrap();
            assert!(store.any_codes().unwrap());
            assert!(store.codes(&bo).unwrap().is_none());
            for (used, is) in [(6, 7), (8, 8), (8, 8), (7, 8), (u64::MAX, u64::MAX)] {
                store.code_used(&ada, used).unwrap();
                assert!(store.codes(&ada).unwrap() == Some(Codes { key, used: is }));
            }
            store.set_codes(&ada, None).unwrap();
            assert!(store.codes(&ada).unwrap().is_none());
            assert!(!store.any_codes().unwrap());
        });
    }

    #[test]
    fn a_password_made_at_the_machine_takes_them_away_and_no_other_does() {
        with("codes-password", |store, [ada, bo]| {
            let codes = Codes {
                key: [3; 20],
                used: 7,
            };
            for account in [&ada, &bo] {
                store.set_codes(account, Some(&codes)).unwrap();
            }
            let new = crate::account_password(&[1; 13]);
            assert_eq!(crate::password_shape(&new), Some(PasswordShape::Account));
            store.set_account_password_to(&ada, &new, true, 2).unwrap();
            assert!(store.codes(&ada).unwrap().is_some());
            store.set_account_password(&ada, true, 3).unwrap();
            assert!(store.codes(&ada).unwrap().is_none());
            assert!(store.codes(&bo).unwrap().is_some());
        });
    }

    #[test]
    fn what_does_not_read_is_not_taken_for_no_codes() {
        with("codes-broken", |store, [ada, _]| {
            for broken in [&[][..], &[1; 19], &[1; 27], &[1; 29]] {
                put_value(&store.conn, "codes:did:web:ada.test", broken).unwrap();
                let Err(Error::Corrupt(why)) = store.codes(&ada) else {
                    panic!("read as something");
                };
                assert!(why.contains("solarpds password"));
                assert!(store.any_codes().unwrap());
            }
            store.set_account_password(&ada, true, 3).unwrap();
            assert!(store.codes(&ada).unwrap().is_none());
        });
    }
}
