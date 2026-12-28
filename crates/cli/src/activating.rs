//! The `activate` command: an account that is here and inactive takes writes again. And
//! `announce`: relays are told once more of one that is active.
//!
//! Whoever writes to an account whose DID names another server writes what nobody reads, and
//! what is in the way when the two are brought together. So the directory is asked first, and
//! an operation that is on its way is settled. [`left_to_do`] is what is said of an account
//! once it is active, for `recover` as well.
//!
//! A store that was put back to a copy has an account as it was before it went elsewhere, and
//! may have it active here again without what it wrote there. The log of its DID shows that it
//! was away ([`was_at`]).

use crate::moving::{typed, without_their_space, writes_open};
use crate::plc::{our_keys, see_to, without_its_handle};
use crate::settling::{halted, settling};
use crate::{USAGE, account_of, now_micros, open};
use solarpds_drisl::Value;
use solarpds_repo::{atproto_key, empty_tree, plc};
use solarpds_server::identity::{
    self, End, Halt, Present, Settling, same_address, to_change, told, unended,
};
use solarpds_store::{Account, Here, Store, Then};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

/// How many of the files that are missing are named, so that what stands above them stays to
/// be seen.
const SHOWN: usize = 10;

/// The command.
pub fn activate(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut is_unasked, mut directory) = (false, None);
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        match arg {
            "--without-asking" => is_unasked = true,
            "--plc" => directory = Some(rest.next().ok_or("--plc needs a URL")?),
            _ => plain.push(arg),
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    let account = account_of(&store, did)?;
    if is_unasked {
        unasked(&store, &account)?;
        println!("{did} is active");
        return spaces_anew(&store, &account, path);
    }

    let settling = settling(&store, directory);
    let before = store.before(did).map_err(|e| e.to_string())?;
    let kept = before.operation;
    if kept.is_some_and(|kept| kept.maker.then() == Then::Arrive) {
        match settling.go_on(did).map_err(|why| halted(did, why))? {
            // Whether the account may be active is seen below, whatever became of it.
            End::Settled(ending) => {
                let (kept, seen) = (&ending.operation, &ending.now.seen);
                println!("{}.", told(did, kept, &ending.settled, seen));
            }
            End::Nothing | End::LetGo(_) => {}
            End::Refused(why) | End::Stays(why) => {
                return Err(format!("{}. {did} is as it was", unended(&why)));
            }
        }
    }
    let unread = |why| match why {
        Halt::Unread(why) => format!(
            "{}. Nothing was changed. Where there is no network, --without-asking goes by what the \
             store knows of the DID",
            unended(&why)
        ),
        why => halted(did, why),
    };
    settling.ready(did).map_err(unread)?;
    let known = store.known(did).map_err(|e| e.to_string())?;
    let has_come = before.account == Here::Active || known.import == Some(account.commit);
    let now = take_up(path, &settling, did).map_err(unread)?;
    println!("{did} is active, and its DID names {}.", server_of(&now));
    if let Some(from) = was_at(&now).filter(|_| !has_come) {
        println!(
            "It was at {from} in the meantime. If this store was put back to a copy from before it \
             came back, what it wrote there is not here: `solarpds bring-posts {} {did} --from \
             {from} --password - --all` brings its public posts.",
            typed(path)
        );
    }
    left_to_do(&store, path, &now, &[])
}

/// The `announce` command: for relays that have an old handle for an account, or have missed
/// what it wrote.
pub fn announce(args: &[String]) -> Result<(), String> {
    let (mut plain, mut directory) = (Vec::new(), None);
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        match arg {
            "--plc" => directory = Some(rest.next().ok_or("--plc needs a URL")?),
            _ => plain.push(arg),
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    tell_again(&store, path, did, &settling(&store, directory))
}

/// The same, with the DID read in this way.
fn tell_again(store: &Store, path: &str, did: &str, settling: &Settling<'_>) -> Result<(), String> {
    account_of(store, did)?;
    writes_open(store, path)?;
    let mut tell = |now: &Present| {
        may_tell(store, path, now).map_err(Halt::Unfit)?;
        store.tell_again(&now.before, &now.seen, (settling.now)())?;
        Ok(())
    };
    let now = settling
        .ready(did)
        .and_then(|_| settling.acting(did, &mut tell))
        .map_err(|why| format!("relays were told nothing: {}", halted(did, why)))?;
    // Whoever hears of it goes by the handle that the DID has, whatever it is called here.
    let named = now.seen.handle.as_deref();
    println!(
        "Relays are told again that {did} is active, that its repo stands at {}, and to look up its \
         handle, which is {} by its DID. The server on this store sends it to those that read from \
         it, at once if it runs. If no relay has come yet, ask one first, with `solarpds \
         request-crawl <relay> --hostname {}`, and then run this once more.",
        account_of(store, did)?.rev,
        named.unwrap_or("none"),
        identity::address(&server_of(&now)).trim_start_matches("https://"),
    );
    if named.is_none() {
        see_to(&format!(
            "{did} names no handle that can be used, so apps have none to show for it. To give it \
             one: {}",
            to_change(&typed(path), did, "--handle <handle>")
        ));
    }
    without_its_handle(store, path, did, named)
}

/// Refuses an account of which relays would believe nothing that they hear from here. That it
/// has none of this server's rotation keys is nothing to them. By which name the server goes is
/// only known once one has run on this store: until then any that the DID has will do.
fn may_tell(store: &Store, path: &str, now: &Present) -> Result<(), String> {
    let did = &now.before.did;
    if now.before.account != Here::Active {
        return Err(format!(
            "{did} is not active here. If it is to be, this has it so, and tells relays: solarpds \
             activate {} {did}",
            typed(path)
        ));
    }
    is_named(path, now)?;
    let change = to_change(&typed(path), did, "--hostname <name>");
    let Some(server) = now.seen.chain.server() else {
        return Err(format!(
            "{did} names no server, so relays take nothing of the account from any. To have it name \
             this one: {change}"
        ));
    };
    match store.served().map_err(|e| e.to_string())? {
        Some(served) if !same_address(server, &served.address) => Err(format!(
            "{did} names {} as its server, and the one on this store goes by {}. Relays take \
             nothing of the account from there. Whichever is wrong has to change: the --hostname \
             that `solarpds serve` is given, or the DID: {change}",
            server_of(now),
            served.address,
        )),
        _ => Ok(()),
    }
}

/// Has an account active whose DID says that it is here, with the handle and the document
/// that the DID has. For one that is active those are taken over.
pub(crate) fn take_up(
    path: &str,
    settling: &Settling<'_>,
    did: &str,
) -> Result<Box<Present>, Halt> {
    let may = |store: &Store, now: &Present| may_be(store, path, now).map_err(Halt::Unfit);
    Ok(settling.take_up(did, &may)?.0)
}

/// The server that an account was at last between two times that its DID named the key it has
/// here, as it may be shown.
fn was_at(now: &Present) -> Option<String> {
    let ours = now.before.signing.as_ref()?.to_did_key();
    let is_ours = |state: &plc::State| state.signing_key() == Some(ours.as_str());
    let mut states = now.log.iter().filter_map(|op| plc::state_of(op).ok()).rev();
    let away = states.find(|state| !is_ours(state))?;
    let server = away.pds()?;
    states
        .any(|state| is_ours(&state))
        .then(|| solarpds_fetch::printable(server.as_bytes(), 200))
}

/// Has an account active by what the store knows, with nobody asked.
fn unasked(store: &Store, account: &Account) -> Result<(), String> {
    let did = &account.did;
    // Relays check what the repo is signed with against the DID
    // document; one that names another key would refuse it.
    let signing = store
        .signing_key_public(account)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the store holds no signing key for {did}"))?;
    let doc = store
        .did_doc(account)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            format!("the store has no DID document for {did}: give it one with identity first")
        })?;
    let named = Value::decode(&doc).ok().and_then(|doc| atproto_key(&doc));
    if named.as_ref() != Some(&signing) {
        return Err(format!(
            "{did}'s DID document does not name the key the store signs with, \
             did:key:{}; relays would refuse its repo",
            signing.to_multikey()
        ));
    }
    store
        .activate(did, now_micros()?)
        .map_err(|e| e.to_string())
}

/// The server that a DID names, as it may be shown.
pub(crate) fn server_of(now: &Present) -> String {
    let server = now.seen.chain.server().unwrap_or("no server");
    solarpds_fetch::printable(server.as_bytes(), 200)
}

/// What brings an account here whose DID says otherwise.
fn recover(path: &str, did: &str) -> String {
    format!("solarpds recover {} {did} --hostname <name>", typed(path))
}

/// Refuses an account that its DID does not name here. That is decided by the key and not by
/// the address, which `activate` is not told: whoever has the key is who can write.
fn is_named(path: &str, now: &Present) -> Result<(), String> {
    let did = &now.before.did;
    let recover = recover(path, did);
    if now.is_ended() {
        return Err(format!(
            "{did} has been ended. If that was not you: {recover}"
        ));
    }
    if !now.before.is_named_by(&now.seen) {
        return Err(format!(
            "{did} names {} as its server, and another signing key than the account has here. \
             Nothing was changed. If the account is to be here: {recover}",
            server_of(now)
        ));
    }
    Ok(())
}

/// Refuses an account that is not to be active here.
fn may_be(store: &Store, path: &str, now: &Present) -> Result<(), String> {
    is_named(path, now)?;
    let did = &now.before.did;
    let recover = recover(path, did);
    if let Some(state) = &now.state
        && !our_keys(store)?
            .iter()
            .any(|key| state.rotation_keys.contains(key))
    {
        return Err(format!(
            "{did} lists none of this server's rotation keys, so nothing of it could be changed \
             from here. Whoever has one of those that it lists puts this server's there with \
             `solarpds plc change {} {did} --key <key-file> --recovery-key <the same key>`: {}. If \
             those are none of yours: {recover}",
            typed(path),
            state.rotation_keys.join(", ")
        ));
    }
    if !has_repo(store, now)? {
        return Err(format!(
            "no repo has come for {did}: the one here is empty, and the account was at another \
             server before. With a file of it: {recover} --repo <file.car>. If there is none to be \
             had: {recover} --empty-repo"
        ));
    }
    Ok(())
}

/// Whether an account has a repo here: one that was brought, or that something was written
/// to, or an empty one of an account that began here or was never anywhere else.
pub(crate) fn has_repo(store: &Store, now: &Present) -> Result<bool, String> {
    let before = &now.before;
    let Some(account) = store.account(&before.did).map_err(|e| e.to_string())? else {
        return Ok(false);
    };
    let known = store.known(&before.did).map_err(|e| e.to_string())?;
    let is_waited_for = before.door.as_ref().is_some_and(|door| !door.is_out());
    if before.account == Here::Active || account.data != empty_tree().0 || known.import.is_some() {
        return Ok(true);
    }
    let Some(first) = now.log.first() else {
        // Of a `did:web` nothing says where it was before.
        return Ok(!is_waited_for);
    };
    let first = plc::state_of(first).ok();
    let made_with = first.as_ref().and_then(|state| state.signing_key());
    let signing = before.signing.as_ref().map(|key| key.to_did_key());
    let ours = our_keys(store)?;
    let mut all = now.log.iter().map(plc::rotation_keys);
    Ok(
        signing.as_deref() == made_with
            || all.all(|keys| keys.iter().any(|key| ours.contains(key))),
    )
}

/// Says what somebody has to see to of an account that is active: what [`identity::left_to_do`]
/// has, but for the keys that are `given`, and the blobs that are not here.
pub(crate) fn left_to_do(
    store: &Store,
    path: &str,
    now: &Present,
    given: &[String],
) -> Result<(), String> {
    let did = &now.before.did;
    let account = account_of(store, did)?;
    let typed = typed(path);
    let told = identity::left_to_do(store, &typed, did, now.state.as_ref(), given);
    told.map_err(|e| e.to_string())?.iter().for_each(see_to);
    let missing = store.missing_blobs(&account).map_err(|e| e.to_string())?;
    if !missing.is_empty() {
        println!(
            "{} files that its records name are not here, such as pictures. Whoever has them gives \
             them with `solarpds blobs {typed} {did} <file>...`:",
            missing.len()
        );
        for cid in missing.iter().take(SHOWN) {
            println!("  {cid}");
        }
        if missing.len() > SHOWN {
            println!("  and {} more", missing.len() - SHOWN);
        }
    }
    spaces_anew(store, &account, path)
}

/// Says which of an account's spaces are not here, now that an app may make one of them anew
/// at once.
fn spaces_anew(store: &Store, account: &Account, path: &str) -> Result<(), String> {
    if let Some(said) = without_their_space(store, account, path)? {
        println!("{said}");
    }
    Ok(())
}
