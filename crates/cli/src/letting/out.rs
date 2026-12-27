//! The `let-out` command: a door through which an account goes to another server.

use super::{Found, MOST_KEYS, Whose, key_given, read, show, shown};
use crate::moving::{server_did, typed};
use crate::plc::our_keys;
use crate::recovering::asking::{UNCHANGED, agrees};
use crate::{USAGE, account_of, now_micros};
use solarpds_server::identity::{changed_by_others, has_its_key, same_address};
use solarpds_server::is_local;
use solarpds_store::{Destination, Here, Terms};
use solarpds_syntax::Handle;
use std::net::IpAddr;

/// The command.
pub fn let_out(args: &[String]) -> Result<(), String> {
    let (mut to, mut in_did, mut drop_keys) = (None, None, Vec::new());
    let (mut code, mut forget, mut yes) = (false, false, false);
    let told = read(args, &mut |flag, value| {
        match flag {
            "--to" => to = Some(server_given(flag, value()?)?),
            "--address-in-did" => in_did = Some(server_given(flag, value()?)?),
            "--drop-key" => drop_keys.push(key_given(flag, value()?)?),
            "--code" => code = true,
            "--forget" => forget = true,
            "--yes" => yes = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    if forget && !told.close {
        return Err("--forget goes with --close".into());
    }
    let more = told.says_more() || in_did.is_some() || !drop_keys.is_empty();
    let address = match to {
        Some(address) if !told.close => address,
        None if told.close && !more && !code => {
            return told.whose()?.close(told.directory, forget);
        }
        // The code alone, for a door that is there.
        None if code && !more && !told.close => return give_code(&told.whose()?),
        _ => return Err(USAGE.into()),
    };
    let whose = told.whose()?;
    if code {
        has_a_code(&whose.did)?;
    }
    let server = server_did(&address)?;
    let terms = |found: &Found<'_>| {
        let mut terms = told.terms(found);
        let before = terms.to.filter(|before| before.address == address);
        terms.to = Some(Destination {
            in_did: in_did
                .clone()
                .or(before.map(|before| before.in_did))
                .unwrap_or_else(|| address.clone()),
            address: address.clone(),
            server: server.clone(),
        });
        if !drop_keys.is_empty() {
            terms.drop_keys.clone_from(&drop_keys);
        }
        may_go(&whose, found, &terms)?;
        let known = whose.store.known(&whose.did).map_err(|e| e.to_string())?;
        let kept = found.now.before.operation.as_deref();
        if let Some(what) = changed_by_others(found.now, &known, kept) {
            println!("{what}.\n{}", goes_along(&whose.did));
            if !yes && !agrees() {
                return Err(UNCHANGED.into());
            }
        }
        Ok(terms)
    };
    whose.open(&told, &terms, &|found, terms| say(&whose, found, terms))?;
    if code { give_code(&whose) } else { Ok(()) }
}

/// The address of a server that was given to a flag, with no slash at its end. Nothing but
/// a host is taken: this goes into a DID, and onto the screen of whoever moves. Without TLS
/// only this machine is, and what is on a home network.
pub(crate) fn server_given(flag: &str, url: &str) -> Result<String, String> {
    let url = url.trim_end_matches('/');
    let (host, with_tls) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(host), _) => (host, true),
        (None, Some(host)) => (host, false),
        (None, None) => ("", false),
    };
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || b".-:[]".contains(&b);
    if host.is_empty() || !host.bytes().all(is_plain) {
        return Err(format!(
            "{flag} is given {url:?}, which is not a server's address: one is https:// and a name"
        ));
    }
    let name = host_of(url);
    if with_tls || name == "localhost" || name.parse::<IpAddr>().is_ok_and(is_local) {
        Ok(url.to_owned())
    } else {
        Err(format!(
            "{flag} is given {url}: whoever is on the way there could read the account and take \
             it. A server elsewhere is asked with https://"
        ))
    }
}

/// The host in a server's address, without a port and without the brackets of an IPv6
/// address.
pub(crate) fn host_of(address: &str) -> &str {
    let host = address.split_once("://").map_or(address, |(_, host)| host);
    let host = host.split_once('/').map_or(host, |(host, _)| host);
    match host.strip_prefix('[').and_then(|v6| v6.split_once(']')) {
        Some((v6, _)) => v6,
        None => host.split_once(':').map_or(host, |(host, _)| host),
    }
}

/// Whether a handle is the name of a server or one below it.
pub(crate) fn is_below(handle: &str, host: &str) -> bool {
    let (handle, host) = (handle.to_ascii_lowercase(), host.to_ascii_lowercase());
    handle
        .strip_suffix(host.as_str())
        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
}

/// What is said to whoever has an account leave that somebody else has changed the DID of.
pub(crate) fn goes_along(did: &str) -> String {
    format!(
        "To go on takes that to be right: it goes along with {did}, and nothing at the new server \
         tells of it."
    )
}

/// Refuses an account that cannot go through a door, or would come to harm by it.
fn may_go(whose: &Whose<'_>, found: &Found<'_>, terms: &Terms) -> Result<(), String> {
    let (did, state, account) = (
        &whose.did,
        found.state,
        account_of(&whose.store, &whose.did)?,
    );
    if found.now.before.account != Here::Active && found.now.before.operation.is_none() {
        return Err(format!(
            "{did} is not active here, so it does not go from here"
        ));
    }
    let us = state.pds().unwrap_or_default();
    if !has_its_key(&whose.store, &account, state)? {
        return Err(format!(
            "{did} names {}, and another key than this store has: this server cannot let it go",
            shown(state.pds(), "no server")
        ));
    }
    let our_did = format!("did:web:{}", host_of(us));
    if let Some(to) = &terms.to
        && (same_address(&to.address, us)
            || same_address(&to.in_did, us)
            || to.server.eq_ignore_ascii_case(&our_did))
    {
        return Err(format!("{} is this server", to.address));
    }

    let keys = &state.rotation_keys;
    if let Some(key) = terms.drop_keys.iter().find(|key| !keys.contains(key)) {
        return Err(format!("--drop-key {key}: {did} has no such rotation key"));
    }
    let ours = our_keys(&whose.store)?;
    let place = keys.iter().position(|key| ours.contains(key));
    // A `did:web` has none, and its owner alone can change it.
    if place.is_none() && !is_web(did) {
        return Err(format!(
            "{did} lists no rotation key of this server's, which cannot sign for it then"
        ));
    }
    let stays = |key: &&String| !terms.drop_keys.contains(key);
    // Without one, whoever has the pass and the code has the account for good.
    if place.is_some_and(|place| !keys.iter().take(place).any(|key| stays(&key))) {
        return Err(format!(
            "{did} has no rotation key above this server's, and whoever has the pass and the code \
             would have the account for good: nobody could take it back. Make a key of your own \
             with `solarpds plc key <key-file>` and put it there with `solarpds plc change {} {did} \
             --recovery-key <did:key>`. `solarpds move-out` does without one",
            typed(whose.path)
        ));
    }
    let left = keys.iter().filter(stays).count();
    if left > MOST_KEYS {
        return Err(format!(
            "{did} has {left} rotation keys, and the directory takes {MOST_KEYS}: --drop-key takes \
             one out"
        ));
    }

    if terms.handle.is_none()
        && let Some(handle) = state
            .handle()
            .filter(|handle| is_below(handle, host_of(us)))
    {
        return Err(format!(
            "the handle {} belongs to this server and does not go along: give the one that the \
             account is to have with --handle",
            shown(Some(handle), "")
        ));
    }
    let missing = whose.store.missing_blobs(&account);
    let missing = missing.map_err(|e| e.to_string())?.len();
    if missing > 0 && !terms.leave_missing_blobs {
        return Err(format!(
            "{missing} of the blobs that the account's records name are not here, and would be \
             missing there: --leave-missing-blobs lets it go without them"
        ));
    }
    Ok(())
}

/// Says what follows for whoever opened it.
fn say(whose: &Whose<'_>, found: &Found<'_>, terms: &Terms) -> Result<(), String> {
    let ours = our_keys(&whose.store)?;
    let mut above = true;
    show(&whose.did, found.state, &mut |key| {
        if ours.contains(key) {
            above = false;
            "this server's: the new one's takes its place"
        } else if terms.drop_keys.contains(key) {
            "it goes, as you say"
        } else if above {
            "it stays, and can take the account back. Is this yours?"
        } else {
            "it stays, below the new server's"
        }
    });
    let present = found.state.handle();
    let present = present.filter(|handle| Handle::new(handle).is_ok());
    let handle = terms.handle.as_deref().or(present);
    if let Some(to) = &terms.to {
        println!(
            "\nThe door leads to {}, which says that it is {}, and to no other server. The DID will \
             name {}, and the handle will be {}.",
            to.address,
            to.server,
            to.in_did,
            handle.unwrap_or("the one that the tool gives")
        );
    }
    println!(
        "From the first time that somebody signs in with the pass, nothing can be written to the \
         account here until it has gone or the door is closed. What it has in spaces stays behind: \
         `solarpds move-out` takes that along.\n\
         The pass alone lets a tool read everything of the account and make it at the new server. \
         Choose another password there."
    );
    // What a tool brought there then has not got what came since.
    let earlier = found.now.before.door.as_ref();
    let used = earlier.filter(|_| found.door.is_none());
    if let Some(used) = used.and_then(|door| door.signed_in)
        && account_of(&whose.store, &whose.did)?.rev.timestamp_micros() > used
    {
        println!(
            "Somebody signed in at an earlier door, and something was written to the account since. \
             Whatever was copied then is not all: the repo has to be copied again."
        );
    }
    let to = terms.to.as_ref().map_or("", |to| to.address.as_str());
    how(whose, found, to, [present, handle]);
    println!("To close it: {} --close", whose.command("let-out"));
    Ok(())
}

/// Gives whole lines to copy for each of the tools that can take an account away.
fn how(whose: &Whose<'_>, found: &Found<'_>, to: &str, handles: [Option<&str>; 2]) {
    let did = &whose.did;
    let again = whose.command("let-out");
    let [present, handle] = handles;
    let present = present.unwrap_or(did);
    let handle = handle.unwrap_or("'<handle>'");
    let pass = found.pass.as_deref().unwrap_or("'<the pass from before>'");
    let is_web = is_web(did);
    let (first, code) = match is_web {
        true => (String::new(), "none"),
        false => (format!("  {again} --code\n"), "'<the code>'"),
    };
    println!(
        "\nThis server has to be running, as `solarpds serve`. With goat, line by line:\n{first}  \
         goat account login -u {did} -p {pass}\n  \
         goat account migrate --pds-host {to} --new-handle {handle} --new-password '<another \
         password>' --new-email '<your mail>' --plc-token {code}\n\
         A new server that asks for an invite code gets it with --invite-code.\n\
         With PDS MOOver: the handle is {present}, the password {pass}, the new server {to} and the \
         new handle {handle}. The other fields are for the new server.\n\
         To another Solar PDS: `solarpds move-out` goes without this door, which is closed first."
    );
    if is_web {
        println!(
            "Nothing is signed for a did:web, so the tool stops there, once all is copied, with the \
             document that you have to publish. After that:\n  \
             goat account login -u {did} -p '<the other password>' --pds-host {to}\n  \
             goat account activate\n  \
             goat account login -u {did} -p {pass} --pds-host {}\n  \
             goat account deactivate\n",
            shown(found.state.pds(), "")
        );
        return;
    }
    println!(
        "Where a tool tells you to look into your mail: none comes, and `{again} --code` prints the \
         code. Each code ends the one before it, also one that you have typed already.\n\
         Once the operation is signed, sign in here with {did} and not with the handle. What \
         apps do with the account stops here then, and goes on at the new server.\n"
    );
}

/// Whether nothing is signed for a DID, as it has no operations.
fn is_web(did: &str) -> bool {
    did.starts_with("did:web:")
}

/// Refuses a code for a DID that nothing is signed for.
fn has_a_code(did: &str) -> Result<(), String> {
    if is_web(did) {
        return Err(format!(
            "nothing is signed for {did}, so there is no code: a tool that wants one gets any word"
        ));
    }
    Ok(())
}

/// Makes the code for the signature, and shows it this once.
fn give_code(whose: &Whose<'_>) -> Result<(), String> {
    has_a_code(&whose.did)?;
    let code = whose.store.new_door_code(&whose.did, now_micros()?);
    let code = code.map_err(|e| format!("{}: {e}", whose.did))?;
    println!(
        "The code, which is shown this once: {code}\n\
         One that was made before is no good any more.\n\
         Whoever has this and the pass has the account for good, wherever they take it. You have \
         72 hours to take it back with your recovery key: solarpds recover. Send it by another way \
         than the pass."
    );
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::letting::by_document;
    use solarpds_repo::plc;
    use solarpds_server::identity::Present;
    use solarpds_store::{DOOR_BYTES, Keys, Seen, Store};

    const DID: &str = "did:web:me.test";

    /// What its owner alone can change needs nobody's rotation key, and all else holds.
    #[test]
    fn a_did_web_goes_out_without_a_rotation_key_and_gets_no_code() {
        let dir = std::env::temp_dir().join(format!("solarpds-out-web-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("s.db")).unwrap();
        let keys = Keys::draw().unwrap();
        let mut state = plc::State {
            rotation_keys: Vec::new(),
            verification_methods: vec![("atproto".into(), keys.signing.public().to_did_key())],
            also_known_as: vec!["at://me.test".into()],
            services: vec![(
                plc::PDS_SERVICE.into(),
                plc::Service {
                    kind: plc::PDS_KIND.into(),
                    endpoint: "https://here.test".into(),
                },
            )],
        };
        store
            .create_account_with_kem(DID, &keys.signing, &keys.kem, 1)
            .unwrap();
        let whose = Whose {
            path: "s.db",
            store: crate::ToEnd(store),
            did: DID.into(),
        };
        let terms = |address: &str| Terms {
            to: Some(Destination {
                address: address.into(),
                in_did: address.into(),
                server: "did:web:new.test".into(),
            }),
            handle: None,
            directory: String::new(),
            recovery_keys: Vec::new(),
            drop_keys: Vec::new(),
            leave_missing_blobs: false,
            replace_posts: false,
            most: DOOR_BYTES,
        };
        let may_go = |state: &plc::State, terms: &Terms| {
            let document = plc::document(DID, state);
            let now = Present {
                before: whose.store.before(DID).unwrap(),
                seen: Seen::of_document(&document, state.pds(), state.handle()).unwrap(),
                log: Vec::new(),
                state: None,
                directory: String::new(),
            };
            let document = by_document(&now);
            may_go(
                &whose,
                &Found::of(&now, &document, &whose.store).unwrap(),
                terms,
            )
        };
        assert_eq!(may_go(&state, &terms("https://new.test")), Ok(()));
        let here = may_go(&state, &terms("https://here.test"));
        assert!(here.unwrap_err().contains("is this server"));
        let other = Keys::draw().unwrap().signing;
        state.verification_methods[0].1 = other.public().to_did_key();
        let gone = may_go(&state, &terms("https://new.test"));
        assert!(
            gone.unwrap_err()
                .contains("another key than this store has")
        );
        assert!(give_code(&whose).unwrap_err().contains("there is no code"));
        drop(whose);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
