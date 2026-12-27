//! What `recover` brings besides the DID: the repo from a file, and the files that its
//! records name from a folder.

use super::Wish;
use crate::moving::typed;
use crate::{CLOCK_LEEWAY_MICROS, account_of, add_file, now_micros};
use solarpds_drisl::Cid;
use solarpds_repo::{CarReader, Commit, PublicKey};
use solarpds_server::identity::{Present, keys_before};
use solarpds_store::{BlobAdded, Here, ImportOptions, Store};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// How much of a file is read to find the commit in. Whoever writes one has it first.
const HEAD: u64 = 64 * 1024;

/// The commit that a file with a repo is of, and its CID.
pub(super) fn commit_in(file: &str) -> Result<(Cid, Commit), String> {
    let mut head = Vec::new();
    let read = File::open(file).and_then(|file| file.take(HEAD).read_to_end(&mut head));
    read.map_err(|e| format!("{file}: {e}"))?;
    let car = CarReader::new(&head).map_err(|e| format!("{file}: {e}"))?;
    let root = car.roots().first().copied();
    // What comes after the commit may be cut off here.
    let mut blocks = car.map_while(Result::ok);
    let block = blocks.find(|block| Some(block.0) == root);
    block
        .and_then(|block| Some((block.0, Commit::decode(block.1).ok()?)))
        .ok_or_else(|| format!("{file} does not begin with the commit of a repo"))
}

impl Wish<'_> {
    /// Refuses where there is no repo, where the one in the file is another account's, and
    /// where it would take the place of a newer one.
    pub(super) fn check_repo(&self, store: &Store, has_repo: bool) -> Result<(), String> {
        let did = self.did;
        if self.is_empty && has_repo {
            return Err(format!(
                "{did} has a repo here, and keeps it: leave out --empty-repo"
            ));
        }
        let Some(file) = self.repo else {
            return if has_repo || self.is_empty {
                Ok(())
            } else {
                Err(format!(
                    "there is no repo of {did} here. Give a file of it with --repo. One may be had \
                     from:\n  \
                     - a backup that you or somebody for you has made, as a file that ends in .car\n  \
                     - an older copy of a store that had the account: `solarpds export <store> {did} \
                     <file.car>`\n  \
                     - the server that the DID names, for as long as it answers, at \
                     /xrpc/com.atproto.sync.getRepo?did={did}\n\
                     If there is none, --empty-repo begins with nothing: posts, follows and likes \
                     are gone then. Nothing was changed"
                ))
            };
        };
        let (_, commit) = commit_in(file)?;
        if commit.did != did {
            return Err(format!(
                "{file} has the repo of {}, not of {did}",
                commit.did
            ));
        }
        let account = store.account(did).map_err(|e| e.to_string())?;
        match account {
            Some(account) if has_repo && account.rev > commit.rev => Err(format!(
                "the repo that {did} has here is newer than the one in {file}: {} and {}. Leave out \
                 --repo to keep it",
                account.rev, commit.rev
            )),
            _ => Ok(()),
        }
    }

    /// Takes in the repo from the file, or an empty one.
    pub(super) fn bring_repo(&self, store: &mut Store, now: &Present) -> Result<(), String> {
        let did = self.did;
        if store.before(did).map_err(|e| e.to_string())?.account == Here::Active {
            // Nobody is to write to it while the repo changes under them.
            let done = store.deactivate(did, now_micros()?);
            done.map_err(|e| e.to_string())?;
        }
        let account = account_of(store, did)?;
        let ours = store.signing_key_public(&account);
        let mut keys = keys_before(&now.log, usize::MAX);
        // Of a `did:web` there is only the one that its document has now.
        let named = now.seen.chain.signing_key();
        keys.extend(named.and_then(|key| PublicKey::from_did_key(key).ok()));
        keys.extend(ours.map_err(|e| e.to_string())?);
        let (key, before) = keys.split_first().ok_or("nobody has signed a repo of it")?;
        let options = ImportOptions {
            expect_did: Some(did),
            key: Some(key),
            keys_before: before,
            latest_rev_micros: Some(now_micros()?.saturating_add(CLOCK_LEEWAY_MICROS)),
            deactivated: true,
        };
        let mut nothing = Vec::new();
        let (mut file, mut empty);
        let input: &mut dyn Read = if let Some(name) = self.repo {
            file = File::open(name).map_err(|e| format!("{name}: {e}"))?;
            &mut file
        } else {
            // The one that the account was made with: so it counts as one that was brought.
            let done = store.export_repo(did, &mut nothing);
            done.map_err(|e| e.to_string())?;
            empty = nothing.as_slice();
            &mut empty
        };
        let report = store.replace_repo(input, &options).map_err(|e| {
            let file = self.repo.unwrap_or("the empty repo");
            format!("{file}: {e}. Nothing was sent, and the account is not active here")
        })?;
        if self.repo.is_some() {
            println!(
                "{} records have come, as the repo was at its revision {}.",
                report.records, report.account.rev
            );
        }
        Ok(())
    }

    /// Takes in every file in a folder that a record of the account names. The folder may be a
    /// copy of the one beside a store, which has one for each account.
    pub(super) fn bring_blobs(&self, store: &Store, folder: &str) -> Result<(), String> {
        let account = account_of(store, self.did)?;
        let own = Path::new(folder).join(self.did);
        let from = if own.is_dir() {
            &own
        } else {
            Path::new(folder)
        };
        let entries = std::fs::read_dir(from).map_err(|e| format!("{folder}: {e}"))?;
        let (mut came, mut there, mut others, mut failed) = (0, 0, 0, 0);
        for entry in entries {
            let path = entry.map_err(|e| format!("{folder}: {e}"))?.path();
            if !path.is_file() {
                continue;
            }
            // In such a copy a file goes by its CID, and those of spaces are there as well, which
            // came with no repo.
            let cid = path
                .file_name()
                .and_then(|name| Cid::parse(name.to_str()?).ok());
            if cid.is_some_and(|cid| matches!(store.blob_needed(&account, &cid), Ok(false))) {
                others += 1;
                continue;
            }
            let name = path.to_string_lossy();
            match add_file(store, &account, &path, None) {
                Ok(BlobAdded::AlreadyHere(_)) => there += 1,
                Ok(BlobAdded::Added(info)) => match store.blob_needed(&account, &info.cid) {
                    Ok(true) => came += 1,
                    // It goes by itself in an hour.
                    _ => others += 1,
                },
                Err(why) => {
                    failed += 1;
                    eprintln!("solarpds: {name}: {why}");
                }
            }
        }
        println!(
            "Of the files in {folder}, {came} have come that records name, {there} were here \
             already, and {others} are named by none."
        );
        if failed > 0 {
            return Err(format!(
                "{failed} files were not taken. `solarpds blobs {} {} <file>...` takes single ones",
                typed(self.path),
                self.did
            ));
        }
        Ok(())
    }
}
