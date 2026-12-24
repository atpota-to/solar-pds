//! `solarpds spaces on`: what has to be so before others can read what an
//! account writes in spaces, seen to.
//!
//! Whoever reads such a repo checks what they are given with the key that the
//! account's DID document names as `#atproto_kem`, of which the other half is
//! kept here. An account that was made before this program knew of spaces has
//! no such key, and its document cannot name it. Nor does that of one that was
//! brought here by other means than `move-in`. Then the key is made, and the
//! account's DID is given it in one more operation, which is signed with the
//! key this store keeps for that.
//!
//! The order is what makes it safe to stop anywhere, and to run it again. The
//! key is on the disk before anybody hears of it. The PLC directory is asked
//! what the DID is before it is sent anything, and is sent nothing if it has
//! the key. The document is kept here last, once the directory has given it
//! back; that is also what tells relays and app views to look again.
//!
//! An account is taken for one that lives here if its DID names the key that
//! its repo is signed with here. Nothing is ever changed for another.

use crate::moving::{handle_free, writes_open};
use crate::{USAGE, account_of, new_kem_key, now_micros, open};
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_store::{Account, Store};

/// The key's name in an operation of a `did:plc`.
const METHOD: &str = "atproto_kem";

/// The public half of an account's key for spaces.
fn public_half(secret: &[u8; 32]) -> Result<PublicKey, String> {
    SigningKey::from_bytes(Curve::P256, secret)
        .map(|key| key.public())
        .map_err(|_| "the key for spaces that the store has is not a key".to_owned())
}

/// The command.
pub(super) fn on(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut directory = plc_directory::DEFAULT;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--plc" => directory = rest.next().ok_or("--plc needs a URL")?,
            _ => plain.push(arg.as_str()),
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    let account = account_of(&store, did)?;
    // Before anything is made or published: what is published has to be kept.
    writes_open(&store, path)?;
    let signing = store
        .signing_key_public(&account)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            format!(
                "the store has no key to sign the repo of {did} with, so the account does not \
                 live here yet: give it one with `solarpds signing-key` first"
            )
        })?;
    if !did.starts_with("did:plc:") {
        return by_its_owner(&store, path, &account);
    }

    let (state, log) = plc_directory::state(directory, did)
        .map_err(|e| format!("{e}. Nothing was changed: run this again once it answers"))?;
    let state = state.ok_or_else(|| {
        format!("{did} has been ended by its owner, for good: nothing can be added to it")
    })?;
    let on = On {
        store: &store,
        account: &account,
        directory,
        signing,
    };
    on.lives_here(&state)?;
    let held = store.kem_key(&account).map_err(|e| e.to_string())?;
    let there = held.is_some_and(|key| public_half(&key).is_ok_and(|key| names(&state, &key)));
    if there {
        if store.spaces_on(&account).map_err(|e| e.to_string())? {
            println!("the spaces of {did} are on already: nothing was changed");
            return Ok(());
        }
        // Published by somebody else, or by an earlier run that got no
        // further.
        on.keep(&state)?;
    } else {
        let state = on.publish(state, &log)?;
        on.keep(&state)?;
    }
    println!("the spaces of {did} are on");
    Ok(())
}

/// Whether a DID names this key as the one its repos in spaces are read with.
fn names(state: &State, key: &PublicKey) -> bool {
    let key = key.to_did_key();
    state
        .verification_methods
        .iter()
        .any(|(name, named)| name == METHOD && *named == key)
}

/// The account's key for spaces, which is made and on the disk by the time it
/// is given.
fn its_key(store: &Store, account: &Account) -> Result<PublicKey, String> {
    let (new, _) = new_kem_key()?;
    let key = store.kem_key_or(account, &new).map_err(|e| {
        format!("the key for spaces could not be kept, so nothing was published: {e}")
    })?;
    public_half(&key)
}

/// For a DID that only its owner can change, such as a `did:web`: what the
/// document has to say.
fn by_its_owner(store: &Store, path: &str, account: &Account) -> Result<(), String> {
    let did = &account.did;
    if store.spaces_on(account).map_err(|e| e.to_string())? {
        println!("the spaces of {did} are on already: nothing was changed");
        return Ok(());
    }
    let key = its_key(store, account)?.to_multikey();
    println!(
        "The DID document of {did} is its owner's to change. For its spaces to be on, it has to \
         have this in its \"verificationMethod\", beside the keys that are there, or in the place \
         of one with the same id:"
    );
    println!();
    println!("    {{");
    println!("      \"id\": \"{did}#{METHOD}\",");
    println!("      \"type\": \"Multikey\",");
    println!("      \"controller\": \"{did}\",");
    println!("      \"publicKeyMultibase\": \"{key}\"");
    println!("    }}");
    println!();
    let place = match did.strip_prefix("did:web:") {
        Some(host) if !host.contains([':', '%']) => {
            format!("https://{host}/.well-known/did.json")
        }
        _ => "it".to_owned(),
    };
    println!("Once it is published, save {place} to a file and give the store the new document:");
    println!();
    println!("    solarpds identity {path} <the file>");
    println!();
    Err(format!(
        "the spaces of {did} are not on yet: its DID document has to name the key above first"
    ))
}

/// Switching on the spaces of an account with a `did:plc`.
struct On<'a> {
    store: &'a Store,
    account: &'a Account,
    /// The PLC directory's address.
    directory: &'a str,
    /// The public half of the key the account's repo is signed with here.
    signing: PublicKey,
}

impl On<'_> {
    /// Whether the DID says that the account lives here.
    fn lives_here(&self, state: &State) -> Result<(), String> {
        let (did, ours) = (&self.account.did, self.signing.to_did_key());
        match state.signing_key() {
            Some(named) if named == ours => Ok(()),
            named => Err(format!(
                "nothing was changed: {did} names {} as the key its repo is signed with, and here \
                 it is signed with {ours}. The account has moved to another server, or has not \
                 finished moving to this one. The server it lives on is where its spaces are \
                 switched on",
                named.map_or("no key".to_owned(), |named| {
                    solarpds_fetch::printable(named.as_bytes(), 200)
                })
            )),
        }
    }

    /// Gives the DID the key, in an operation after the last of `log`, and
    /// gives what the directory then says the DID is.
    fn publish(&self, state: State, log: &[Value]) -> Result<State, String> {
        let did = &self.account.did;
        // Seen to first, since what is published has to be kept.
        self.handle(&state)?;
        let key = its_key(self.store, self.account)?;
        let rotation = self.store.plc_rotation_key().map_err(|e| e.to_string())?;
        let ours = rotation.public().to_did_key();
        if !state.rotation_keys.contains(&ours) {
            return Err(self.by_a_key_of_its_owner(&state, &key, &ours));
        }
        let last = log
            .last()
            .and_then(plc::cid)
            .ok_or("the DID's last operation could not be read")?;
        let wanted = state.with_method(METHOD, &key);
        let op = plc::sign(&wanted.operation(Some(&last)), &rotation)
            .ok_or("the operation could not be signed")?;
        // As the directory will check it, before it is asked to.
        let mut chain = log.to_vec();
        chain.push(op.clone());
        let made = plc::check_log(did, &chain)
            .map_err(|e| format!("the operation for {did} does not follow its chain: {e}"))?;
        if !made.is_some_and(|made| names(&made, &key)) {
            return Err(format!(
                "the operation for {did} does not say what it should"
            ));
        }

        let sent = plc_directory::submit(self.directory, did, &op);
        if let Err(SubmitError::NotSent(why)) = &sent {
            return Err(format!(
                "{why}. {}: run this again once the directory answers",
                self.not_published()
            ));
        }
        // What the directory answered is not what counts. It may have taken the
        // operation and its answer been lost, or have refused it because the
        // same was done a moment ago.
        let now = plc_directory::state(self.directory, did);
        if let Ok((Some(now), _)) = &now
            && names(now, &key)
        {
            self.lives_here(now)?;
            println!(
                "the PLC directory has the key for spaces, {}",
                key.to_did_key()
            );
            return Ok(now.clone());
        }
        let moved_on = matches!(&now, Ok((_, now)) if now.last().and_then(plc::cid) != Some(last));
        Err(match sent {
            Err(e @ SubmitError::Refused(_)) if moved_on => format!(
                "{e}. {did} was changed by somebody else at the same time, and nothing of that was \
                 touched: run this again"
            ),
            Err(e @ (SubmitError::Refused(_) | SubmitError::NotSent(_))) => {
                format!("{e}. {}", self.not_published())
            }
            Err(e @ SubmitError::Unknown(_)) => format!(
                "{e}. Whether it was taken is not known: run this again in a few minutes. If it \
                 was, nothing more is sent"
            ),
            Ok(()) => format!(
                "the PLC directory took the operation that gives {did} its key for spaces, and {}. \
                 Run this again in a few minutes: nothing more is sent once the directory shows \
                 the key",
                match now {
                    Ok(_) => "does not show it yet".to_owned(),
                    Err(e) => format!("could not be asked for it since: {e}"),
                }
            ),
        })
    }

    /// Says that the directory did not take the operation. The key was kept before
    /// that was sent, and stays: the next run must not make another, in case this
    /// one was taken after all.
    fn not_published(&self) -> String {
        format!(
            "Nothing was published, and {} is for others as it was. The key made for its spaces is \
             kept here, and the next run publishes that one",
            self.account.did
        )
    }

    /// What to publish, for a DID that this store's key cannot sign for.
    fn by_a_key_of_its_owner(&self, state: &State, key: &PublicKey, ours: &str) -> String {
        let did = &self.account.did;
        println!(
            "This server cannot change {did}: the key it signs such changes with, {ours}, is not \
             among the DID's rotation keys. Whoever holds one of these has to do it:"
        );
        println!();
        for key in &state.rotation_keys {
            // The directory's words, checked for no more than being text.
            println!("    {}", solarpds_fetch::printable(key.as_bytes(), 200));
        }
        println!();
        println!(
            "with one more operation, the same as the last but for this in its \
             \"verificationMethods\", beside the keys that are there, or in the place of one with \
             the same name:"
        );
        println!();
        println!("    \"{METHOD}\": \"{}\"", key.to_did_key());
        println!();
        println!("Then run this again: it finds the key in the PLC directory, and does the rest.");
        println!();
        format!("the spaces of {did} are not on yet: its DID has to name the key above first")
    }

    /// The handle to keep with the document: the one the account has, if the
    /// document gives it at all, and otherwise the document's.
    fn handle(&self, state: &State) -> Result<Option<String>, String> {
        let had = self.account.handle.as_deref();
        let given = |handle: &str| {
            state
                .also_known_as
                .iter()
                .filter_map(|name| name.strip_prefix("at://"))
                .any(|name| name.eq_ignore_ascii_case(handle))
        };
        let handle = match (had, state.handle()) {
            (Some(had), Some(_)) if given(had) => Some(had),
            (_, Some(named)) => Some(named),
            (had, None) => had,
        };
        handle_free(self.store, handle, &self.account.did)?;
        Ok(handle.map(str::to_owned))
    }

    /// Keeps the document that a DID's state makes, with which the account's
    /// spaces are on.
    fn keep(&self, state: &State) -> Result<(), String> {
        let did = &self.account.did;
        let handle = self.handle(state).map_err(|e| {
            format!(
                "the PLC directory has the key for spaces, and the store cannot keep the new DID \
                 document as long as {e}. Run this again once that is settled"
            )
        })?;
        let mut document = Vec::new();
        if !plc::document(did, state).encode(&mut document) {
            return Err("the DID document could not be written".into());
        }
        self.store
            .set_identity(did, handle.as_deref(), &document, now_micros()?)
            .map_err(|e| {
                format!(
                    "the PLC directory has the key for spaces, and the store could not keep the \
                     new DID document: {e}. Run this again: nothing more is sent to the directory"
                )
            })
    }
}
